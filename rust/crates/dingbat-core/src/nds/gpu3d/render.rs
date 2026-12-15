//! Port of src/dingbat/nds/gpu3d/render.nim.
//!
//! The `{.push quirky.}` pragma is dropped; the `{.push checks: off.}`
//! region keeps Rust's index checks (an index Nim would read out of bounds
//! panics). `when defined(r3dprof)` profiling is dropped. Texture and
//! palette page pointers are `RenderPage`s, read through a `View` (with the
//! Vram); `PolyCtx.tc` is an index into the texel pool (-1 = nil).
//!
//! Not in the Nim: a frame can be drawn as several bands of rows on worker
//! threads (`Raster`). The drawing procs take a `View` (read by all) and a
//! `Band` (that band's rows of the buffers, and a texel cache). A texel
//! cache only remembers what `texel_uv` returns for texture memory that has
//! not changed since (`Vram.tex_gen` moves with every remap and every write
//! a texture or palette page can see), so each worker can keep its own.
//!
//! GBATEK "DS 3D Display Control", "Texture Formats/Coordinates/Blending",
//! "Toon, Edge, Fog, Alpha-Blending, Anti-Aliasing", "Rear-Plane". Pixel
//! format (also the 3D line's): bits 0-5 red, 8-13 green, 16-21 blue (6-bit),
//! 24-28 alpha (0..31, 0 transparent). Z-buffer depth is linear in screen
//! space, W-buffer depth interpolates as the other attributes (Assumed).
//! Edge, chain, anti-aliasing and edge-marking rules with the probes that pin
//! them: docs/nds/3d-edges.md; the line budget: docs/nds/3d-timing.md
//! "Limits". The picture does not depend on the budget.

use crate::nds::geometry::{MAX_POLYS, floor_div};
use crate::nds::*;

pub const NO_ID: u8 = 0xFF;
pub const FLAG_FOG: u8 = 1;
pub const FLAG_EDGE: u8 = 2;
pub const FLAG_STENCIL: u8 = 4;
pub const ROLE_LEFT: u8 = 8;
pub const ROLE_RIGHT: u8 = 16;
pub const ROLE_TOP: u8 = 32;
pub const ROLE_BOTTOM: u8 = 64;
// Line budget (GBATEK "DS 3D Overview"): 355 dots x 6 cycles a display line;
// a 48-line cache filled from line 214, 49 lines before line 0.
pub const LINE_BUS_CYCLES: i64 = 2130;
pub const CACHE_LINES: usize = 48;
pub const RENDER_LEAD: usize = 49;

/// What every row of a frame reads and none writes: the register file and
/// the texture and palette pages.
pub struct View<'a> {
    pub vram: &'a Vram,
    pub regs: &'a [u32; 40],
    pub tex_pages: &'a [RenderPage; 32],
    pub pal_pages: &'a [RenderPage; 8],
    pub zero_page: &'a [u8],
    pub mixed: &'a [Vec<u8>],
}

/// A texel cache (`tc_*` of a renderer, or a worker's own).
#[derive(Default)]
pub struct TexCache {
    pub tgen: u64,
    pub pool: Vec<u32>,
    pub used: usize,
    pub index: HashMap<u64, usize>,
}

pub struct TcRef<'a> {
    pub tgen: &'a mut u64,
    pub pool: &'a mut Vec<u32>,
    pub used: &'a mut usize,
    pub index: &'a mut HashMap<u64, usize>,
}

impl TexCache {
    pub fn by_ref(&mut self) -> TcRef<'_> {
        TcRef { tgen: &mut self.tgen, pool: &mut self.pool, used: &mut self.used, index: &mut self.index }
    }
}

/// Rows `y0..y1` of a frame: those rows of the pixel buffers (and, at S = 1,
/// of the line costs), and the texel cache its spans fill. A row's dots
/// depend only on that row, so bands can be drawn in any order or at once.
pub struct Band<'a> {
    pub y0: isize,
    pub y1: isize,
    pub color: &'a mut [u32],
    pub px: &'a mut [Px],
    pub line_cost: &'a mut [i32],
    pub tc: TcRef<'a>,
}

/// The renderer's parts as one band of the whole frame, the rest read-only.
fn whole<'a, const S: usize>(r: &'a mut RendererOf<S>, vram: &'a Vram) -> (View<'a>, &'a [i64], Band<'a>) {
    let RendererOf {
        color,
        px,
        regs,
        tex_pages,
        pal_pages,
        zero_page,
        mixed,
        order,
        line_cost,
        tc_gen,
        tc_pool,
        tc_used,
        tc_index,
        ..
    } = r;
    (
        View { vram, regs, tex_pages, pal_pages, zero_page, mixed },
        order,
        Band {
            y0: 0,
            y1: (H * S) as isize,
            color,
            px,
            line_cost,
            tc: TcRef { tgen: tc_gen, pool: tc_pool, used: tc_used, index: tc_index },
        },
    )
}

pub fn new_renderer() -> Renderer {
    let mut result = Renderer { zero_page: vec![0u8; 0x4000], ..Default::default() };
    result.order = Vec::with_capacity(MAX_POLYS);
    result
}

pub fn new_renderer_hd<const S: usize>() -> RendererOf<S> {
    let mut result = RendererOf::<S> { zero_page: vec![0u8; 0x4000], ..Default::default() };
    result.order = Vec::with_capacity(MAX_POLYS);
    result
}

// ---------------------------------------------------------------------------
// Register file

#[inline(always)]
pub fn rg16(regs: &[u32; 40], offset: usize) -> u32 {
    (regs[(offset - 0x320) >> 2] >> (8 * ((offset - 0x320) & 2))) & 0xFFFFu32
}

#[inline(always)]
pub fn rg8(regs: &[u32; 40], offset: usize) -> u32 {
    (regs[(offset - 0x320) >> 2] >> (8 * ((offset - 0x320) & 3))) & 0xFFu32
}

/// 5-bit colour to the 6-bit internal value: x*2 + (x+31)/32 (GBATEK)
#[inline(always)]
pub fn expand6(c5: u32) -> u32 {
    c5 * 2 + c5.div_ceil(32)
}

#[inline]
pub fn rgb6(c15: u32) -> u32 {
    expand6(c15 & 31) | (expand6((c15 >> 5) & 31) << 8) | (expand6((c15 >> 10) & 31) << 16)
}

#[inline(always)]
pub fn ch(c: u32, i: u32) -> i32 {
    ((c >> (8 * i)) & 0x3F) as i32
}
#[inline(always)]
pub fn pack(r: i32, g: i32, b: i32, a: i32) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | ((a as u32) << 24)
}

// ---------------------------------------------------------------------------
// Texture memory

pub fn page_ptr<const S: usize>(r: &mut RendererOf<S>, vram: &Vram, reg: VramRegion, page: usize) -> RenderPage {
    let mask = vram.page_banks(reg, page);
    if mask == 0 {
        return RenderPage::Zero;
    }
    if (mask & (mask - 1)) == 0 {
        for &b in VramBank::ALL {
            if (mask & (1u16 << b.ord())) != 0 {
                return RenderPage::Vram(
                    (vram.bank_ptr(b) + ((page * 0x4000) & (vram::BANK_SIZE[b as usize] - 1))) as u32,
                );
            }
        }
    }
    let mut buf = vec![0u8; 0x4000];
    for &b in VramBank::ALL {
        if (mask & (1u16 << b.ord())) != 0 {
            let src = vram.bank_ptr(b);
            let base = (page * 0x4000) & (vram::BANK_SIZE[b as usize] - 1);
            for i in 0..0x4000usize {
                buf[i] |= vram.mem[src + base + i];
            }
        }
    }
    r.mixed.push(buf);
    RenderPage::Mixed((r.mixed.len() - 1) as u32)
}

pub fn build_pages<const S: usize>(r: &mut RendererOf<S>, vram: &Vram) {
    r.mixed.clear();
    let zero = RenderPage::Zero;
    for p in 0..32 {
        r.tex_pages[p] = page_ptr(r, vram, VramRegion::Texture, p);
    }
    for p in 0..8 {
        r.pal_pages[p] = if p < 6 { page_ptr(r, vram, VramRegion::TexPal, p) } else { zero };
    }
}

#[inline(always)]
fn page_byte(r: &View, pg: RenderPage, i: usize) -> u8 {
    match pg {
        RenderPage::Zero => r.zero_page[i],
        RenderPage::Vram(o) => r.vram.mem[o as usize + i],
        RenderPage::Mixed(k) => r.mixed[k as usize][i],
    }
}

#[inline(always)]
pub fn tex8(r: &View, a: usize) -> u32 {
    page_byte(r, r.tex_pages[(a >> 14) & 31], a & 0x3FFF) as u32
}
#[inline(always)]
pub fn tex16(r: &View, a: usize) -> u32 {
    tex8(r, a) | (tex8(r, a + 1) << 8)
}
#[inline(always)]
pub fn pal16(r: &View, a: usize) -> u32 {
    (page_byte(r, r.pal_pages[(a >> 14) & 7], a & 0x3FFF) as u32)
        | ((page_byte(r, r.pal_pages[((a + 1) >> 14) & 7], (a + 1) & 0x3FFF) as u32) << 8)
}

#[inline(always)]
pub fn wrap_coord(c: isize, size: usize, repeat: bool, fmask: usize) -> usize {
    if !repeat {
        return if c < 0 {
            0
        } else if c > size as isize - 1 {
            size - 1
        } else {
            c as usize
        };
    }
    let m = c as usize & (size - 1);
    if (c as usize & size) != 0 { m ^ fmask } else { m }
}

pub fn mix5(c0: u32, c1: u32, k0: u32, k1: u32, sh: u32) -> u32 {
    let mut result = 0u32;
    for i in 0..3 {
        let a = (c0 >> (5 * i)) & 31;
        let b = (c1 >> (5 * i)) & 31;
        result |= ((a * k0 + b * k1) >> sh) << (5 * i);
    }
    result
}

pub fn texel_uv(r: &View, tex: u32, pltt: u32, u: usize, v: usize) -> u32 {
    let sw = 8usize << ((tex >> 20) & 7);
    let base = (tex & 0xFFFF) as usize * 8;
    let pbase = pltt as usize * 16;
    let zero_clear = (tex & 0x2000_0000u32) != 0;
    let i = v * sw + u;
    match (tex >> 26) & 7 {
        1 => {
            let b = tex8(r, base + i);
            let a = (b >> 5) * 4 + (b >> 6);
            rgb6(pal16(r, pbase + (b & 31) as usize * 2)) | (a << 24)
        }
        2 => {
            let idx = (tex8(r, base + (i >> 2)) >> ((i & 3) * 2)) & 3;
            if idx == 0 && zero_clear {
                0u32
            } else {
                rgb6(pal16(r, pltt as usize * 8 + idx as usize * 2)) | (31u32 << 24)
            }
        }
        3 => {
            let idx = (tex8(r, base + (i >> 1)) >> ((i & 1) * 4)) & 15;
            if idx == 0 && zero_clear { 0u32 } else { rgb6(pal16(r, pbase + idx as usize * 2)) | (31u32 << 24) }
        }
        4 => {
            let idx = tex8(r, base + i);
            if idx == 0 && zero_clear { 0u32 } else { rgb6(pal16(r, pbase + idx as usize * 2)) | (31u32 << 24) }
        }
        5 => {
            let blk = base + ((v >> 2) * (sw >> 2) + (u >> 2)) * 4;
            let bits = (tex8(r, blk + (v & 3)) >> ((u & 3) * 2)) & 3;
            let slot = (blk >> 17) & 3;
            let ia = 0x20000 + ((blk & 0x1FFFF) >> 1) + (if slot == 2 { 0x10000 } else { 0 });
            let info = tex16(r, ia);
            let pa = pbase + (info & 0x3FFF) as usize * 4;
            let c0 = pal16(r, pa);
            let c1 = pal16(r, pa + 2);
            let c = match info >> 14 {
                0 => {
                    if bits == 3 {
                        0x8000u32
                    } else {
                        pal16(r, pa + bits as usize * 2)
                    }
                }
                1 => match bits {
                    0 => c0,
                    1 => c1,
                    2 => mix5(c0, c1, 1, 1, 1),
                    _ => 0x8000u32,
                },
                2 => pal16(r, pa + bits as usize * 2),
                _ => match bits {
                    0 => c0,
                    1 => c1,
                    2 => mix5(c0, c1, 5, 3, 3),
                    _ => mix5(c0, c1, 3, 5, 3),
                },
            };
            if c == 0x8000u32 { 0u32 } else { rgb6(c & 0x7FFF) | (31u32 << 24) }
        }
        6 => {
            let b = tex8(r, base + i);
            rgb6(pal16(r, pbase + (b & 7) as usize * 2)) | ((b >> 3) << 24)
        }
        7 => {
            // A transparent texel keeps its colour: wire-frames show it
            // (3d_lines, docs/dev/oracles.md).
            let c = tex16(r, base + i * 2);
            rgb6(c) | (if (c & 0x8000) == 0 { 0u32 } else { 31u32 << 24 })
        }
        _ => 0u32,
    }
}

pub const NOT_DECODED: u32 = 0xFFFF_FFFF;
pub const TC_POOL: usize = 1 << 20;
pub const TC_MAX_TEX: usize = 1 << 18;

/// The texel buffer for this texture: its first index in `tc_pool` (None: too
/// large to cache). A texel depends only on TEXIMAGE_PARAM, PLTT_BASE (paletted
/// formats), (u, v) and the slot banks, which no CPU address reaches, so
/// `tex_gen` covers them (docs/nds/perf.md "3D frame reuse").
pub fn tex_cached(r: &mut TcRef, vram: &Vram, tex: u32, pltt: u32) -> Option<usize> {
    if *r.tgen != vram.tex_gen {
        *r.tgen = vram.tex_gen;
        r.index.clear();
        *r.used = 0;
    }
    let n = (8usize << ((tex >> 20) & 7)) * (8usize << ((tex >> 23) & 7));
    if n > TC_MAX_TEX {
        return None;
    }
    let fmt = (tex >> 26) & 7;
    let key = (((tex & 0x3FF0_FFFFu32) as u64) << 16) | (if fmt == 7 { 0u32 } else { pltt & 0x1FFF }) as u64;
    if let Some(&at) = r.index.get(&key) {
        return Some(at);
    }
    if r.pool.is_empty() {
        *r.pool = vec![0u32; TC_POOL];
    }
    if *r.used + n > TC_POOL {
        r.index.clear();
        *r.used = 0;
    }
    let at = *r.used;
    *r.used += n;
    for i in at..at + n {
        r.pool[i] = NOT_DECODED;
    }
    r.index.insert(key, at);
    Some(at)
}

#[inline(always)]
pub fn tex_at(r: &View, tc: &mut TcRef, c: &PolyCtx, s: i64, t: i64) -> u32 {
    let u = wrap_coord((s >> 4) as isize, c.sw, c.rep_s, c.fmask_s);
    let v = wrap_coord((t >> 4) as isize, c.th, c.rep_t, c.fmask_t);
    let Some(at) = c.tc else {
        return texel_uv(r, c.tex, c.pltt, u, v);
    };
    let i = at + v * c.sw + u;
    let mut result = tc.pool[i];
    if result == NOT_DECODED {
        result = texel_uv(r, c.tex, c.pltt, u, v);
        tc.pool[i] = result;
    }
    result
}

// ---------------------------------------------------------------------------
// Rear plane

pub fn clear<const S: usize>(r: &View, b: &mut Band, disp3dcnt: u32) {
    let cc = r.regs[(0x350 - 0x320) >> 2];
    let id = ((cc >> 24) & 0x3F) as u8;
    let s = S;
    if (disp3dcnt & 0x4000) != 0 {
        let ofs = rg16(r.regs, 0x356);
        for y in b.y0 as usize..b.y1 as usize {
            let yy = (y / s + ((ofs >> 8) & 0xFF) as usize) & 0xFF;
            for x in 0..W * s {
                let xx = (x / s + (ofs & 0xFF) as usize) & 0xFF;
                let c = tex16(r, 0x40000 + (yy * 256 + xx) * 2);
                let d = tex16(r, 0x60000 + (yy * 256 + xx) * 2);
                let i = (y - b.y0 as usize) * W * s + x;
                b.color[i] = rgb6(c) | (if (c & 0x8000) != 0 { 31u32 << 24 } else { 0 });
                let d15 = d & 0x7FFF;
                b.px[i].depth = d15 * 0x200 + ((d15 + 1) / 0x8000) * 0x1FF;
                b.px[i].opaque_id = id;
                b.px[i].trans_id = NO_ID;
                b.px[i].aacov = 31;
                b.px[i].below = b.color[i];
                b.px[i].below_depth = b.px[i].depth;
                b.px[i].flags = if (d & 0x8000) != 0 { FLAG_FOG } else { 0 };
            }
        }
    } else {
        let c = rgb6(cc) | (((cc >> 16) & 31) << 24);
        let d15 = rg16(r.regs, 0x354) & 0x7FFF;
        let d = d15 * 0x200 + ((d15 + 1) / 0x8000) * 0x1FF;
        let f = if (cc & 0x8000) != 0 { FLAG_FOG } else { 0u8 };
        for i in 0..b.color.len() {
            b.color[i] = c;
            b.px[i].depth = d;
            b.px[i].opaque_id = id;
            b.px[i].trans_id = NO_ID;
            b.px[i].aacov = 31;
            b.px[i].below = c;
            b.px[i].below_depth = d;
            b.px[i].flags = f;
        }
    }
}

// ---------------------------------------------------------------------------
// Rasterisation

// Edge x on row y is x0 << 18 + slope * (y - y0), minus 1 when x decreases,
// slope = dx * floor(2^18 / dy) or exactly +-1.0 at 45 degrees (3d_probe_tri*,
// docs/nds/3d-edges.md "Edge rules").
pub const XSHIFT: i64 = 18;
pub const XHALF: i64 = 1i64 << (XSHIFT - 1);

pub fn make_edge(sx: &[i32], sy: &[i32], a: usize, b: usize) -> Edge {
    let mut a = a;
    let mut b = b;
    let fwd = sy[a] < sy[b];
    if !fwd {
        core::mem::swap(&mut a, &mut b);
    }
    let (au, bu) = (a, b);
    let mut result =
        Edge { x0: sx[au], y0: sy[au], x1: sx[bu], y1: sy[bu], a: a as i32, b: b as i32, ..Default::default() };
    let dx = (sx[bu] - sx[au]) as i64;
    let dy = (sy[bu] - sy[au]) as i64;
    result.slope = if dx.abs() == dy {
        if dx > 0 { 1i64 << XSHIFT } else { -(1i64 << XSHIFT) }
    } else {
        dx * ((1i64 << XSHIFT) / dy)
    };
    result.xmaj = dx.abs() > dy;
    result.amaj = dx.abs() >= dy;
    result.dec = dx < 0;
    result.vert = dx == 0;
    result
}

impl Chain {
    pub fn advance(&mut self, sx: &[i32], sy: &[i32], n: usize, y: isize) -> bool {
        let mut guard = 0;
        while sy[self.nxt] as isize <= y && guard < n {
            self.cur = self.nxt;
            self.nxt = (self.nxt + self.dir) % n;
            guard += 1;
        }
        if sy[self.nxt] as isize <= y {
            return false;
        }
        let key = self.cur * 16 + self.nxt;
        if self.built != Some(key) {
            self.e = make_edge(sx, sy, self.cur, self.nxt);
            self.built = Some(key);
        }
        true
    }
}

/// The turn of the first three vertices, the determinant of their clip-space
/// (x, y, w): positive anticlockwise. Clip space is Assumed: polyrastertest's
/// second-vertex tests turn on vertices that land on one screen line, so it is
/// not the screen position. Only the sign is used.
pub fn facing(verts: &[Vertex], first: usize, n: usize) -> f64 {
    if n < 3 {
        return 0.0;
    }
    let a = &verts[first];
    let b = &verts[first + 1];
    let c = &verts[first + 2];
    let m0 = b.y as i64 * c.w as i64 - c.y as i64 * b.w as i64;
    let m1 = b.x as i64 * c.w as i64 - c.x as i64 * b.w as i64;
    let m2 = b.x as i64 * c.y as i64 - c.x as i64 * b.y as i64;
    a.x as f64 * m0 as f64 - a.y as f64 * m1 as f64 + a.w as f64 * m2 as f64
}

impl Edge {
    #[inline(always)]
    pub fn edge_x(&self, y: isize) -> i64 {
        ((self.x0 as i64) << XSHIFT) + self.slope * (y as i64 - self.y0 as i64) - (if self.dec { 1i64 } else { 0i64 })
    }

    #[inline]
    pub fn edge_run(&self, y: isize, right: bool) -> Run {
        if self.vert {
            return if right {
                Run { s: self.x0 - 1, e: self.x0, vert: true, ..Default::default() }
            } else {
                Run { s: self.x0, e: self.x0 + 1, vert: true, ..Default::default() }
            };
        }
        let xa = self.edge_x(y);
        if self.xmaj {
            // The run's far end steps the slope without its low 9 bits: a dot
            // whose centre x(y + 1) passes by less than (slope mod 512) / 2^18
            // is left out (hardware line captures, 4 x 49601 exact;
            // 3d_probe_hwline).
            let st = self.slope.abs() & !511i64;
            let xb = if self.dec { xa - st } else { xa + st };
            Run {
                s: ((core::cmp::min(xa, xb) + XHALF) >> XSHIFT) as i32,
                e: ((core::cmp::max(xa, xb) + XHALF) >> XSHIFT) as i32,
                xmaj: true,
                inc: !self.dec,
                ..Default::default()
            }
        } else {
            let p = (xa >> XSHIFT) as i32;
            Run { s: p, e: p + 1, inc: !self.dec, ..Default::default() }
        }
    }
}

// Interpolation (3d_probe_lerp / _persp / _persp_tex): colours carry 9 bits.
// Equal w: floor(a + (b - a) * n / d). Else a perspective factor
// f = floor(n * w0 * 2^P / (n * w0 + (d - n) * w1)), P = 9 along edges and 8
// across spans, as a + ((b - a) * f >> P).
#[inline]
pub fn lin(a: i64, b: i64, n: i64, d: i64) -> i64 {
    a + floor_div((b - a) * n, d)
}

/// The divisor is 0 only where both w are 0 (the eye point); the factor is
/// then 0, as on arm64, so every host agrees and wasm does not trap. Hardware
/// unknown (Assumed).
#[inline(always)]
pub fn pfac(n: i64, d: i64, w0: i64, w1: i64, prec: i64) -> i64 {
    let num = n * w0;
    let den = num + (d - n) * w1;
    if den == 0 { 0i64 } else { (num << prec) / den }
}

impl Edge {
    #[inline]
    pub fn edge_end(&self, va: &[VAttr], y: isize, x: i32) -> EndAttr {
        let va_a = &va[self.a as usize];
        let va_b = &va[self.b as usize];
        let n = y as i64 - self.y0 as i64;
        let d = (self.y1 - self.y0) as i64;
        let mut result = EndAttr::default();
        result.x = x;
        let nn = n << 38;
        let fl = nn / d;
        let fc = fl + (if fl * d != nn { 1i64 } else { 0i64 });
        let li = |a: i64, b: i64| -> i64 {
            let dd = b - a;
            a + ((dd * (if dd >= 0 { fc } else { fl })) >> 38)
        };
        result.z = li(va_a.z, va_b.z);
        if va_a.w == va_b.w {
            for k in 0..3 {
                result.c[k] = li(va_a.c[k], va_b.c[k]);
            }
            result.s = li(va_a.s, va_b.s);
            result.t = li(va_a.t, va_b.t);
            result.w = va_a.w;
        } else {
            let f = pfac(n, d, va_a.w, va_b.w, 9);
            for k in 0..3 {
                result.c[k] = va_a.c[k] + (((va_b.c[k] - va_a.c[k]) * f) >> 9);
            }
            result.s = va_a.s + (((va_b.s - va_a.s) * f) >> 9);
            result.t = va_a.t + (((va_b.t - va_a.t) * f) >> 9);
            result.w = va_a.w + (((va_b.w - va_a.w) * f) >> 9);
        }
        result
    }
}

#[inline(always)]
pub fn blend_texel(r: &View, c: &PolyCtx, textured: bool, mode: u32, vr: i32, vg: i32, vb: i32, tx: u32) -> u32 {
    let av = c.alpha;
    let (tr, tg, tb, ta): (i32, i32, i32, i32);
    if textured {
        tr = ch(tx, 0);
        tg = ch(tx, 1);
        tb = ch(tx, 2);
        ta = (tx >> 24) as i32;
    } else {
        tr = 63;
        tg = 63;
        tb = 63;
        ta = 31;
    }
    // GBATEK "DS 3D Texture Blending"
    match mode {
        1 => {
            if !textured || ta == 0 {
                return pack(vr, vg, vb, av);
            }
            if ta == 31 {
                return pack(tr, tg, tb, av);
            }
            // 5-bit texel alpha over 32, not GBATEK's (Rt*At + Rv*(63-At))/64
            // (3d_blendmodes, docs/dev/oracles.md)
            pack((tr * ta + vr * (31 - ta)) >> 5, (tg * ta + vg * (31 - ta)) >> 5, (tb * ta + vb * (31 - ta)) >> 5, av)
        }
        2 => {
            let sc = rgb6(rg16(r.regs, 0x380 + (vr >> 1) as usize * 2));
            let sr = ch(sc, 0);
            let sg = ch(sc, 1);
            let sb = ch(sc, 2);
            let (rr, gg, bb): (i32, i32, i32);
            if c.highlight {
                // the texel modulated by the vertex red as a grey, plus the
                // table colour; GBATEK modulates by the table colour
                // (3d_highlight, docs/dev/oracles.md)
                rr = core::cmp::min(63, (((tr + 1) * (vr + 1) - 1) >> 6) + sr);
                gg = core::cmp::min(63, (((tg + 1) * (vr + 1) - 1) >> 6) + sg);
                bb = core::cmp::min(63, (((tb + 1) * (vr + 1) - 1) >> 6) + sb);
            } else {
                rr = ((tr + 1) * (sr + 1) - 1) >> 6;
                gg = ((tg + 1) * (sg + 1) - 1) >> 6;
                bb = ((tb + 1) * (sb + 1) - 1) >> 6;
            }
            pack(rr, gg, bb, ((ta + 1) * (av + 1) - 1) >> 5)
        }
        _ => pack(
            ((tr + 1) * (vr + 1) - 1) >> 6,
            ((tg + 1) * (vg + 1) - 1) >> 6,
            ((tb + 1) * (vb + 1) - 1) >> 6,
            ((ta + 1) * (av + 1) - 1) >> 5,
        ),
    }
}

impl EndAttr {
    #[inline]
    pub fn span_step(&self, right: &EndAttr) -> SpanStep {
        let len = (right.x - self.x) as i64;
        let d = core::cmp::max(1i64, len);
        let c9 = |e: &EndAttr| -> bool {
            (0i64..=511i64).contains(&e.c[0]) && (0i64..=511i64).contains(&e.c[1]) && (0i64..=511i64).contains(&e.c[2])
        };
        let zw = |e: &EndAttr| -> bool { (0i64..=0xFF_FFFFi64).contains(&e.z) && (1i64..=0xFF_FFFFi64).contains(&e.w) };
        SpanStep {
            d,
            q: (1i64 << 38) / d,
            rr: (1i64 << 38) % d,
            n: -2,
            len,
            zk: (1i64 << 18) / d,
            eqw: self.w == right.w,
            inr: c9(self) && c9(right) && zw(self) && zw(right),
            ..Default::default()
        }
    }
}

impl SpanStep {
    #[inline(always)]
    pub fn step_to(&mut self, n: i64) {
        if n == self.n + 1 {
            self.f += self.q;
            self.acc += self.rr;
            if self.acc >= self.d {
                self.acc -= self.d;
                self.f += 1;
            }
        } else if n != self.n {
            let nn = n << 38;
            self.f = nn / self.d;
            self.acc = nn - self.f * self.d;
        }
        self.n = n;
    }
}

pub const K_SIMPLE: u32 = 1;
pub const K_TEX: u32 = 2;
pub const K_UNTEX: u32 = 4;
pub const K_EQW: u32 = 8;
pub const K_PERSP: u32 = 16;
pub const K_AA: u32 = 32;
pub const K_NOAA: u32 = 64;
pub const K_WBUF: u32 = 128;
pub const K_ZBUF: u32 = 256;
pub const K_INR: u32 = 512;
/// As K_SIMPLE, but the polygon is in toon/highlight mode (2).
pub const K_TOON: u32 = 1024;

#[inline(always)]
pub fn kf(k: u32, yes: u32, no: u32, dyn_: bool) -> bool {
    if (k & yes) != 0 {
        true
    } else if (k & no) != 0 {
        false
    } else {
        dyn_
    }
}

#[inline(always)]
pub fn plot_k<const K: u32>(
    p: &mut Px,
    col: &mut u32,
    tc: &mut TcRef,
    vw: &View,
    c: &PolyCtx,
    x: isize,
    left: &EndAttr,
    right: &EndAttr,
    sp: &mut SpanStep,
    edge: bool,
    cov: i32,
    role: u8,
) {
    // no wire-frame, edge-mark overlap rule or equal-depth test
    let simple = (K & (K_SIMPLE | K_TOON)) != 0;
    let textured = kf(K, K_TEX, K_UNTEX, c.textured);
    let aa = kf(K, K_AA, K_NOAA, c.aa);
    let mode = if (K & K_SIMPLE) != 0 {
        0u32
    } else if (K & K_TOON) != 0 {
        2u32
    } else {
        c.mode
    };
    let d = sp.len;
    let n = (x - left.x as isize) as i64;
    let eqw = kf(K, K_EQW, K_PERSP, sp.eqw);
    let (mut fl, mut fc, mut f8, z, w): (i64, i64, i64, i64, i64);
    fl = 0;
    fc = 0;
    f8 = 0;
    if d <= 0 {
        z = left.z;
        w = left.w;
    } else {
        if (K & K_PERSP) == 0 {
            sp.step_to(n);
            fl = sp.f;
            fc = fl + (if sp.acc != 0 { 1i64 } else { 0i64 });
        }
        let dz = right.z - left.z;
        // An 18-bit reciprocal of the span length lands just short of the
        // exact depth: a later polygon wins the tie where its depth rises
        // along the span (3d_probe_zinterp_x; 16..30 bits fit, 18 Assumed).
        z = left.z + ((dz * n * sp.zk) >> 18);
        if eqw {
            w = left.w;
        } else {
            f8 = pfac(n, d, left.w, right.w, 8);
            w = left.w + (((right.w - left.w) * f8) >> 8);
        }
    }
    let at = move |a: i64, b: i64| -> i64 {
        if d <= 0 {
            a
        } else if eqw {
            let dd = b - a;
            a + ((dd * (if dd >= 0 { fc } else { fl })) >> 38)
        } else {
            a + (((b - a) * f8) >> 8)
        }
    };
    let dv = if kf(K, K_WBUF, K_ZBUF, c.wbuffer) { w } else { z };
    let dval = if (K & K_INR) != 0 { dv as u32 } else { core::cmp::max(0i64, core::cmp::min(dv, 0xFF_FFFFi64)) as u32 };
    let old = p.depth;
    let mut pass =
        if !simple && (c.attr & 0x4000) != 0 { (dval as i64 - old as i64).abs() <= 0x200 } else { dval < old };
    // Edge marking without AA: where edges of two opaque same-ID polygons
    // overlap, left beats right and top beats bottom, whatever the depth or
    // order (polyrastertest 38-43; docs/nds/3d-edges.md "Overlapping edges
    // with edge marking").
    if !simple && c.curse && role != 0 && p.opaque_id == c.id && p.trans_id == NO_ID {
        let was = p.flags;
        if (role == ROLE_LEFT && (was & ROLE_RIGHT) != 0) || (role == ROLE_TOP && (was & ROLE_BOTTOM) != 0) {
            pass = true;
        } else if (role == ROLE_RIGHT && (was & ROLE_LEFT) != 0) || (role == ROLE_BOTTOM && (was & ROLE_TOP) != 0) {
            pass = false;
        }
    }
    // Shadow volumes (GBATEK "DS 3D Shadow Polygons"; 3d_shadow): the mask
    // (ID 0) flags dots where its back side is hidden, i.e. inside the volume;
    // the shadow (ID > 0) draws only on flagged dots, clearing the flag, and
    // not on its own polygon ID. A shadow with no mask draws nothing.
    if mode == 3 {
        if c.id == 0 {
            if !pass {
                p.flags |= FLAG_STENCIL;
            }
            return;
        }
        if (p.flags & FLAG_STENCIL) == 0 {
            return;
        }
        p.flags &= !FLAG_STENCIL;
        if !pass || p.opaque_id == c.id {
            return;
        }
    // With anti-aliasing a dot keeps the top layer and the nearest one behind
    // it, which a partly covered top mixes over at the end: a hidden dot still
    // lands behind when nearer than that layer, opaque replacing, translucent
    // blending, in any order (3d_aa, 3d_probe_aa2/_aa3).
    } else if !pass && (!aa || (p.aacov >= 31 && (p.flags & FLAG_EDGE) == 0) || dval >= p.below_depth) {
        return;
    }
    let c6 = |a: i64, b: i64| -> i32 {
        if (K & K_INR) != 0 {
            (at(a, b) >> 3) as i32
        } else {
            core::cmp::max(0i64, core::cmp::min(at(a, b) >> 3, 63i64)) as i32
        }
    };
    let vr = c6(left.c[0], right.c[0]);
    let vg = c6(left.c[1], right.c[1]);
    let vb = c6(left.c[2], right.c[2]);
    let mut tx = 0u32;
    if textured {
        tx = tex_at(vw, tc, c, at(left.s, right.s), at(left.t, right.t));
    }
    let mut px = blend_texel(vw, c, textured, mode, vr, vg, vb, tx);
    // wire-frames draw at alpha 31 (GBATEK), even transparent texels (3d_lines)
    if !simple && c.wire {
        px |= 31u32 << 24;
    }
    let a = (px >> 24) as i32;
    if a <= c.aref {
        return;
    }
    let blend = c.blend;
    let blend_into = |dst: u32| -> u32 {
        let o = dst;
        let oa = (o >> 24) as i32;
        if blend && oa != 0 {
            let mixc = |k: u32| -> i32 { (ch(px, k) * (a + 1) + ch(o, k) * (31 - a)) >> 5 };
            pack(mixc(0), mixc(1), mixc(2), core::cmp::max(a, oa))
        } else {
            px
        }
    };
    if !pass {
        if a == 31 {
            p.below = px;
            p.below_depth = dval;
        } else {
            p.below = blend_into(p.below);
            if (c.attr & 0x800) != 0 {
                p.below_depth = dval;
            }
        }
        return;
    }
    if a == 31 && mode != 3 {
        p.below = *col;
        p.below_depth = p.depth;
        p.aacov = cov as u8;
        *col = px;
        p.depth = dval;
        p.opaque_id = c.id;
        p.trans_id = NO_ID;
        p.flags = (if c.fog { FLAG_FOG } else { 0u8 }) | (if edge { FLAG_EDGE | role } else { 0u8 });
    } else {
        if p.trans_id == c.id {
            return;
        }
        *col = blend_into(*col);
        // over a partly covered edge dot it tints the layer behind too
        // (3d_probe_aa3: anti-aliasing still applies under translucency)
        if aa && (p.aacov < 31 || (p.flags & FLAG_EDGE) != 0) {
            p.below = blend_into(p.below);
        }
        if (c.attr & 0x800) != 0 {
            p.depth = dval;
        }
        p.trans_id = c.id;
        if !c.fog {
            p.flags &= !FLAG_FOG;
        }
    }
}

/// `go!(K)` with K the facts that hold for this polygon and span (`generic`
/// when the polygon is neither K_SIMPLE nor K_TOON, or with `kin` = K_INR when
/// the span is not in range).
macro_rules! by_kind {
    ($c:expr, $sp:expr, $kin:expr, $generic:expr, $go:ident) => {
        if $c.wire || $c.curse || ($c.mode != 0 && $c.mode != 2) || ($c.attr & 0x4000) != 0 || ($kin != 0 && !$sp.inr) {
            $generic
        } else if $c.mode == 0 {
            by_kind!(@tex $c, $sp, K_SIMPLE | $kin, $go)
        } else {
            by_kind!(@tex $c, $sp, K_TOON | $kin, $go)
        }
    };
    (@tex $c:expr, $sp:expr, $b:expr, $go:ident) => {
        if $c.textured {
            by_kind!(@w $c, $sp, $b | K_TEX, $go)
        } else {
            by_kind!(@w $c, $sp, $b | K_UNTEX, $go)
        }
    };
    (@w $c:expr, $sp:expr, $b:expr, $go:ident) => {
        if $sp.eqw {
            by_kind!(@aa $c, $b | K_EQW, $go)
        } else {
            by_kind!(@aa $c, $b | K_PERSP, $go)
        }
    };
    (@aa $c:expr, $b:expr, $go:ident) => {
        if $c.aa {
            if $c.wbuffer { $go!($b | K_AA | K_WBUF) } else { $go!($b | K_AA | K_ZBUF) }
        } else {
            if $c.wbuffer { $go!($b | K_NOAA | K_WBUF) } else { $go!($b | K_NOAA | K_ZBUF) }
        }
    };
}

pub fn plot<const S: usize>(
    r: &mut Band,
    vw: &View,
    c: &PolyCtx,
    x: isize,
    y: isize,
    left: &EndAttr,
    right: &EndAttr,
    sp: &mut SpanStep,
    edge: bool,
    cov: i32,
    role: u8,
) {
    let i = ((y - r.y0) * (W * S) as isize + x) as usize;
    let (p, col, tc) = (&mut r.px[i], &mut r.color[i], &mut r.tc);
    macro_rules! go {
        ($k:expr) => {
            plot_k::<{ $k }>(p, col, tc, vw, c, x, left, right, sp, edge, cov, role)
        };
    }
    by_kind!(c, sp, 0, go!(0), go);
}

pub fn fill_k<const S: usize, const K: u32>(
    r: &mut Band,
    vw: &View,
    c: &PolyCtx,
    y: isize,
    x0: isize,
    x1: isize,
    left: &EndAttr,
    right: &EndAttr,
    sp: &mut SpanStep,
    edge: bool,
    role: u8,
) {
    let cl = c.clone();
    let ll = left.clone();
    let rl = right.clone();
    let mut st = sp.clone();
    // the row's dots as slices: one range check for the span, none per dot
    let at = ((y - r.y0) * (W * S) as isize) as usize;
    let (a, b) = (at + x0 as usize, at + x1 as usize);
    let (px, color, tc) = (&mut r.px[a..b], &mut r.color[a..b], &mut r.tc);
    let mut x = x0;
    for (p, col) in px.iter_mut().zip(color.iter_mut()) {
        plot_k::<K>(p, col, tc, vw, &cl, x, &ll, &rl, &mut st, edge, 31, role);
        x += 1;
    }
    *sp = st;
}

pub fn fill<const S: usize>(
    r: &mut Band,
    vw: &View,
    c: &PolyCtx,
    y: isize,
    x0: isize,
    x1: isize,
    left: &EndAttr,
    right: &EndAttr,
    sp: &mut SpanStep,
    edge: bool,
    role: u8,
) {
    if x0 >= x1 {
        return;
    }
    macro_rules! go {
        ($k:expr) => {
            fill_k::<S, { $k }>(r, vw, c, y, x0, x1, left, right, sp, edge, role)
        };
    }
    by_kind!(c, sp, K_INR, go!(0), go);
}

impl Edge {
    /// Anti-aliasing coverage (0..31) of dot x on row y (3d_probe_aa,
    /// 3d_probe_aa4). y-major edges: where the edge crosses the row's middle
    /// within the dot, right edges floor(32 * covered), left ones
    /// 31 - floor(32 * uncovered). x-major edges: a 10-bit height h at the
    /// dot's centre from the run's exact left end, at
    /// floor((2^28 - 1) dy / (|dx| 2^18)) per dot; left edges h, right ones
    /// 1023 - h measured from the left run's end (`lend`) where they overlap;
    /// coverage h >> 5.
    pub fn aa_cov(&self, y: isize, x: isize, right: bool, lend: i32) -> i32 {
        if self.vert {
            return 31;
        }
        if !self.xmaj {
            let xm = (self.edge_x(y) + self.edge_x(y + 1)) / 2 - ((x as i64) << XSHIFT);
            let num = (if right { xm } else { (1i64 << XSHIFT) - xm }).clamp(0i64, 1i64 << XSHIFT);
            if right {
                return core::cmp::min(31i64, (32 * num) >> XSHIFT) as i32;
            }
            return (31 - ((32 * ((1i64 << XSHIFT) - num)) >> XSHIFT)).clamp(0i64, 31i64) as i32;
        }
        let inc = (((1i64 << 28) - 1) * (self.y1 - self.y0) as i64) / (((self.x1 - self.x0) as i64).abs() << XSHIFT);
        let mut start = core::cmp::min(self.edge_x(y), self.edge_x(y + 1));
        if right {
            start = core::cmp::max(start, (lend as i64) << XSHIFT);
        }
        let h = ((((x as i64) << XSHIFT) + XHALF - start) * inc) >> XSHIFT;
        let v = if right { 1023 - h } else { h };
        (v >> 5).clamp(0i64, 31i64) as i32
    }
}

#[inline]
pub fn charge<const S: usize>(r: &mut Band, y: isize, x0: isize, x1: isize) {
    if S == 1 {
        let w = core::cmp::max(0, core::cmp::min(W as isize, x1) - core::cmp::max(0, x0));
        r.line_cost[(y - r.y0) as usize] += (RENDER_POLY_CYCLES + w / RENDER_DOTS_PER_CYCLE) as i32;
    }
}

pub fn draw_polygon<const S: usize, const P: bool>(
    r: &mut Band,
    vw: &View,
    poly: &Polygon,
    verts: &[Vertex],
    disp3dcnt: u32,
    wbuffer: bool,
) {
    let ws = (W * S) as isize;
    let hs = (H * S) as isize;
    if poly.count < 1 || poly.count > 16 {
        return;
    }
    let n = poly.count as usize;
    // a band that is not the whole frame passes over polygons outside its
    // rows (the whole frame keeps the Nim's texel cache calls)
    if r.y0 != 0 || r.y1 != hs {
        let (mut top, mut bottom) = (i32::MAX, i32::MIN);
        for v in &verts[poly.first as usize..poly.first as usize + n] {
            top = core::cmp::min(top, v.sy);
            bottom = core::cmp::max(bottom, v.sy);
        }
        let end = if top == bottom { top as isize + 1 } else { bottom as isize };
        if end <= r.y0 || top as isize >= r.y1 {
            return;
        }
    }
    let mut sx = [0i32; 16];
    let mut sy = [0i32; 16];
    let mut va: [VAttr; 16] = Default::default();
    let mut ymin = i32::MAX;
    let mut ymax = i32::MIN;
    for i in 0..n {
        let v = &verts[poly.first as usize + i];
        sx[i] = v.sx;
        sy[i] = v.sy;
        ymin = core::cmp::min(ymin, v.sy);
        ymax = core::cmp::max(ymax, v.sy);
        // 9-bit colour: the 6-bit expansion (GBATEK, COLOR) times 8 plus 7,
        // zero staying zero
        let c9 = |c5: i32| -> i64 { if c5 == 0 { 0i64 } else { c5 as i64 * 16 + 15 } };
        va[i] = VAttr { c: [c9(v.r), c9(v.g), c9(v.b)], s: v.s as i64, t: v.t as i64, z: v.z24 as i64, w: v.w as i64 };
    }
    let fmt = (poly.tex >> 26) & 7;
    let alpha = ((poly.attr >> 16) & 31) as i32;
    let wire = alpha == 0;
    let mut c = PolyCtx {
        attr: poly.attr,
        tex: poly.tex,
        pltt: poly.pltt,
        id: ((poly.attr >> 24) & 0x3F) as u8,
        alpha: if wire { 31i32 } else { alpha },
        mode: (poly.attr >> 4) & 3,
        textured: (disp3dcnt & 1) != 0 && fmt != 0,
        fog: (poly.attr & 0x8000) != 0,
        wbuffer,
        highlight: (disp3dcnt & 2) != 0,
        blend: (disp3dcnt & 8) != 0,
        aref: if (disp3dcnt & 4) != 0 { (rg8(vw.regs, 0x340) & 31) as i32 } else { 0i32 },
        aa: (disp3dcnt & 0x10) != 0,
        wire,
        curse: (disp3dcnt & 0x30) == 0x20 && !poly.translucent && ((poly.attr >> 4) & 3) != 3,
        ..Default::default()
    };
    if c.textured {
        c.sw = 8usize << ((poly.tex >> 20) & 7);
        c.th = 8usize << ((poly.tex >> 23) & 7);
        c.rep_s = (poly.tex & 0x10000) != 0;
        c.rep_t = (poly.tex & 0x20000) != 0;
        c.fmask_s = if (poly.tex & 0x40000) != 0 { c.sw - 1 } else { 0 };
        c.fmask_t = if (poly.tex & 0x80000) != 0 { c.th - 1 } else { 0 };
        if P {
            c.tc = tex_cached(&mut r.tc, vw.vram, poly.tex, poly.pltt);
        }
    }
    // vertices on at most two dots make a line segment, always drawn whole
    // (GBATEK "Polygon Definitions by Vertices")
    let mut line = true;
    {
        let mut o: Option<usize> = None;
        for i in 1..n {
            if sx[i] != sx[0] || sy[i] != sy[0] {
                match o {
                    None => o = Some(i),
                    Some(o) => {
                        if sx[i] != sx[o] || sy[i] != sy[o] {
                            line = false;
                        }
                    }
                }
            }
        }
    }
    // GBATEK "Polygon Size": only opaque polygons without edge marking or
    // anti-aliasing leave out their bottom/right edges
    let full = wire || line || (disp3dcnt & 0x30) != 0 || (poly.translucent && c.blend);
    // AA covers edges of opaque polygons, lines and wire-frames too (GBATEK's
    // "accidentally" dirty lines; 3d_aa), not translucent ones
    let aa = (disp3dcnt & 0x10) != 0 && !poly.translucent;
    // One row: from the leftmost to the rightmost of the first vertex and its
    // two neighbours, right end excluded (polyrastertest's horizontal lines,
    // clipped too).
    if ymin == ymax {
        if ymin < 0 || ymin as isize >= hs || (ymin as isize) < r.y0 || ymin as isize >= r.y1 {
            return;
        }
        let mut li = 0usize;
        let mut ri = 0usize;
        for i in [1 % n, n - 1] {
            if sx[i] < sx[li] {
                li = i;
            }
            if sx[i] > sx[ri] {
                ri = i;
            }
        }
        let left = EndAttr { x: sx[li], c: va[li].c, s: va[li].s, t: va[li].t, z: va[li].z, w: va[li].w };
        let right = EndAttr { x: sx[ri], c: va[ri].c, s: va[ri].s, t: va[ri].t, z: va[ri].z, w: va[ri].w };
        let mut sp = left.span_step(&right);
        charge::<S>(r, ymin as isize, sx[li] as isize, core::cmp::max(sx[ri] as isize, sx[li] as isize + 1));
        if !P {
            return;
        }
        fill::<S>(
            r,
            vw,
            &c,
            ymin as isize,
            core::cmp::max(0, sx[li] as isize),
            core::cmp::min(ws, core::cmp::max(sx[ri] as isize, sx[li] as isize + 1)),
            &left,
            &right,
            &mut sp,
            true,
            0,
        );
        return;
    }
    // Two chains walk down from the top vertex, forward and backward in vertex
    // order; the facing picks the forward one as left when anticlockwise or
    // collinear (docs/nds/3d-edges.md "Chains, facing and swapped rows").
    let fwd_left = facing(verts, poly.first as usize, n) >= 0.0;
    let mut top = 0usize;
    for i in 1..n {
        if sy[i] < sy[top] {
            top = i;
        }
    }
    let mut chains = [
        Chain { cur: top, nxt: (top + 1) % n, dir: 1, built: None, ..Default::default() },
        Chain { cur: top, nxt: (top + n - 1) % n, dir: n - 1, built: None, ..Default::default() },
    ];
    let mut flat_bottom = false;
    {
        let mut bx = -1i32;
        for i in 0..n {
            if sy[i] == ymax {
                if bx < 0 {
                    bx = sx[i];
                } else if sx[i] != bx {
                    flat_bottom = true;
                }
            }
        }
    }
    // A band can start the chains at its own first row: below ymax a chain
    // stops at the first vertex past y (it never laps the polygon), so its
    // place at y does not depend on the rows walked before. Rows above 0
    // were never walked.
    let rows =
        core::cmp::max(core::cmp::max(0, ymin as isize), r.y0)..core::cmp::min(core::cmp::min(hs, ymax as isize), r.y1);
    for y in rows {
        let mut ok = true;
        for k in 0..2 {
            if !chains[k].advance(&sx, &sy, n, y) {
                ok = false;
            }
        }
        if !ok {
            continue;
        }
        let le0 = chains[if fwd_left { 0 } else { 1 }].e.clone();
        let re0 = chains[if fwd_left { 1 } else { 0 }].e.clone();
        let rfull = full || (le0.x0 == re0.x0 && le0.y0 == re0.y0 && le0.x1 == re0.x1 && le0.y1 == re0.y1);
        let rim = y == ymin as isize || y == ymax as isize - 1;
        let last_flat = flat_bottom && y == ymax as isize - 1;
        let xl = le0.edge_x(y);
        let xr = re0.edge_x(y);
        // A swapped row (docs/nds/3d-edges.md "Chains, facing and swapped
        // rows"): the right fill rule takes a non-x-major right edge when the
        // left one is vertical, as the hardware checks the wrong side.
        if xl > xr || (xl == xr && le0.slope > re0.slope) {
            let pl = re0.clone();
            let pr = le0.clone();
            let mut lr = pl.edge_run(y, true);
            if pl.vert && lr.s < 0 {
                lr = Run { s: 0, e: 1, vert: true, ..Default::default() };
            }
            let rr = pr.edge_run(y, false);
            let lfill = rfull || !(pl.xmaj && !pl.dec);
            let rfill = if pr.xmaj { rfull || !pr.dec } else { rfull || pl.vert };
            let xs: i32 = if lfill { if pl.xmaj { lr.e - 1 } else { lr.s } } else { lr.e };
            let xe: i32 = if rfill { rr.s } else { rr.s - 1 };
            if xs <= xe + 1 {
                charge::<S>(r, y, xs as isize, xe as isize + 1);
                if !P {
                    continue;
                }
                let el = pl.edge_end(&va, y, xs);
                let er = pr.edge_end(&va, y, xe + 1);
                let mut sp = el.span_step(&er);
                // AA in a swapped row: a vertical edge gets coverage 0; the
                // left x-major edge keeps its run's first dot's coverage
                // (polyrastertest 56, 3d_probe_swap_aa).
                macro_rules! edge_dot {
                    ($x:expr, $e:expr, $right:expr, $cx:expr) => {{
                        let x: i32 = $x;
                        if x >= 0 && (x as isize) < ws {
                            let cv = if !aa {
                                31i32
                            } else if $e.vert {
                                0i32
                            } else {
                                $e.aa_cov(y, $cx as isize, $right, 0)
                            };
                            plot::<S>(r, vw, &c, x as isize, y, &el, &er, &mut sp, true, cv, 0);
                        }
                    }};
                }
                let lcx: i32 = if pl.xmaj { lr.s } else { xs };
                if xs > xe {
                    if lfill {
                        edge_dot!(xs, pl, false, lcx);
                    }
                    if rfill {
                        edge_dot!(xe, pr, true, xe);
                    }
                } else if wire && y != ymin as isize && !last_flat {
                    if lfill {
                        edge_dot!(xs, pl, false, lcx);
                    }
                    if rfill && xe != xs {
                        edge_dot!(xe, pr, true, xe);
                    }
                } else {
                    if lfill {
                        edge_dot!(xs, pl, false, lcx);
                    }
                    let a: i32 = if lfill { xs + 1 } else { xs };
                    let b: i32 = if rfill && !(lfill && xe == xs) { xe - 1 } else { xe };
                    fill::<S>(
                        r,
                        vw,
                        &c,
                        y,
                        core::cmp::max(0, a as isize),
                        core::cmp::min(ws - 1, b as isize) + 1,
                        &el,
                        &er,
                        &mut sp,
                        rim,
                        0,
                    );
                    if rfill && !(lfill && xe == xs) {
                        edge_dot!(xe, pr, true, xe);
                    }
                }
                continue;
            }
        }
        let le = le0;
        let re = re0;
        let left = le.edge_run(y, false);
        let right = re.edge_run(y, true);
        charge::<S>(r, y, left.s as isize, right.e as isize);
        if !P {
            continue;
        }
        let yl = if le.amaj && le.dec { y + 1 } else { y };
        let yr = if re.amaj && !re.dec && !re.vert { y + 1 } else { y };
        let el = le.edge_end(&va, yl, left.s);
        let er = re.edge_end(&va, yr, right.e);
        let mut sp = el.span_step(&er);
        let lrole = if left.xmaj { if left.inc { ROLE_BOTTOM } else { ROLE_TOP } } else { ROLE_LEFT };
        let rrole = if right.xmaj { if right.inc { ROLE_TOP } else { ROLE_BOTTOM } } else { ROLE_RIGHT };
        let mrole = if y == ymin as isize {
            ROLE_TOP
        } else if y == ymax as isize - 1 {
            ROLE_BOTTOM
        } else {
            0u8
        };
        if wire && y != ymin as isize && !last_flat {
            for x in core::cmp::max(0, left.s as isize)..core::cmp::min(ws, left.e as isize) {
                let cv = if aa { le.aa_cov(y, x, false, 0) } else { 31i32 };
                plot::<S>(r, vw, &c, x, y, &el, &er, &mut sp, true, cv, lrole);
            }
            for x in core::cmp::max(0, core::cmp::max(right.s, left.e) as isize)..core::cmp::min(ws, right.e as isize) {
                let cv = if aa { re.aa_cov(y, x, true, left.e) } else { 31i32 };
                plot::<S>(r, vw, &c, x, y, &el, &er, &mut sp, true, cv, rrole);
            }
            continue;
        }
        // Not full size: the left run unless a bottom x-major edge, the right
        // run only as a top x-major edge or vertical; above a flat bottom both
        // x-major runs (3d_probe_tri, 3d_probe_tri_flat).
        let ldraw = rfull || !(left.xmaj && left.inc) || last_flat;
        let rdraw = rfull || (right.xmaj && right.inc) || right.vert || (last_flat && right.xmaj);
        if aa {
            for x in core::cmp::max(0, left.s as isize)..core::cmp::min(ws, left.e as isize) {
                let cv = le.aa_cov(y, x, false, 0);
                plot::<S>(r, vw, &c, x, y, &el, &er, &mut sp, true, cv, lrole);
            }
            fill::<S>(
                r,
                vw,
                &c,
                y,
                core::cmp::max(0, left.e as isize),
                core::cmp::min(ws, right.s as isize),
                &el,
                &er,
                &mut sp,
                rim,
                mrole,
            );
            for x in core::cmp::max(0, core::cmp::max(right.s, left.e) as isize)..core::cmp::min(ws, right.e as isize) {
                let cv = re.aa_cov(y, x, true, left.e);
                plot::<S>(r, vw, &c, x, y, &el, &er, &mut sp, true, cv, rrole);
            }
            continue;
        }
        if ldraw {
            for x in core::cmp::max(0, left.s as isize)..core::cmp::min(ws, left.e as isize) {
                plot::<S>(r, vw, &c, x, y, &el, &er, &mut sp, true, 31, lrole);
            }
        }
        fill::<S>(
            r,
            vw,
            &c,
            y,
            core::cmp::max(0, left.e as isize),
            core::cmp::min(ws, right.s as isize),
            &el,
            &er,
            &mut sp,
            rim,
            mrole,
        );
        if rdraw {
            for x in core::cmp::max(0, core::cmp::max(right.s, left.e) as isize)..core::cmp::min(ws, right.e as isize) {
                plot::<S>(r, vw, &c, x, y, &el, &er, &mut sp, true, 31, rrole);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Post passes

/// `color`: rows `y0..` of the frame; `px`: the whole frame's (a dot's
/// neighbours may be in the rows of another band).
pub fn edge_mark<const S: usize>(r: &View, color: &mut [u32], px: &[Px], y0: isize, aa: bool) {
    let cc = r.regs[(0x350 - 0x320) >> 2];
    let clear_id = ((cc >> 24) & 0x3F) as u8;
    let d15 = rg16(r.regs, 0x354) & 0x7FFF;
    let clear_depth = d15 * 0x200 + ((d15 + 1) / 0x8000) * 0x1FF;
    let ws = (W * S) as isize;
    let hs = (H * S) as isize;
    let y1 = y0 + color.len() as isize / ws;
    let base = (y0 * ws) as usize;
    let mut marked: Vec<i32> = Vec::new();
    for y in y0..y1 {
        for x in 0..ws {
            let i = (y * ws + x) as usize;
            if (px[i].flags & FLAG_EDGE) == 0 {
                continue;
            }
            let id = px[i].opaque_id;
            let d = px[i].depth;
            let differs = |xx: isize, yy: isize| -> bool {
                if xx < 0 || xx >= ws || yy < 0 || yy >= hs {
                    id != clear_id && d < clear_depth
                } else {
                    id != px[(yy * ws + xx) as usize].opaque_id && d < px[(yy * ws + xx) as usize].depth
                }
            };
            if differs(x - 1, y) || differs(x + 1, y) || differs(x, y - 1) || differs(x, y + 1) {
                marked.push(i as i32);
            }
        }
    }
    for &i in &marked {
        let i = i as usize;
        let ci = i - base;
        let ec = rgb6(rg16(r.regs, 0x330 + (px[i].opaque_id >> 3) as usize * 2));
        // With AA the edge colour goes on at about half strength over the
        // layer behind the dot (GBATEK; 3d_probe_aa_edge: alpha 16,
        // 3d_probe_aa3_edge: that layer, not the polygon's colour); over a
        // transparent rear plane it stays the edge colour at alpha 16 for the
        // 2D side to blend (3d_probe_aa_rear_edge).
        if aa {
            let o = px[i].below;
            let mixe = |k: u32| -> i32 { (ch(ec, k) * 17 + ch(o, k) * 15) >> 5 };
            color[ci] = if (o >> 24) == 0 {
                ec | (16u32 << 24)
            } else {
                pack(mixe(0), mixe(1), mixe(2), 0) | (color[ci] & 0xFF00_0000u32)
            };
        } else {
            color[ci] = ec | (color[ci] & 0xFF00_0000u32);
        }
    }
}

/// Opaque edge dots with partial coverage mix over the nearest opaque colour
/// behind them whatever their neighbours' IDs, so a mesh shows no seams
/// (3d_probe_aa / _aa_edge pin the coverage, _aa2 / _aa3 the layer). No
/// coverage leaves the colour beneath; over a transparent rear plane the
/// coverage becomes the dot's alpha for the 2D side to blend
/// (3d_probe_aa_rear*). `color` and `px`: the same rows.
pub fn anti_alias(color: &mut [u32], px: &[Px]) {
    for i in 0..color.len() {
        let cov = px[i].aacov as i32;
        if cov >= 31 {
            continue;
        }
        let o = px[i].below;
        let p = color[i];
        let mixa = |k: u32| -> i32 { (ch(p, k) * (cov + 1) + ch(o, k) * (31 - cov)) >> 5 };
        color[i] = if cov == 0 {
            o
        } else if (o >> 24) == 0 {
            (p & 0x00FF_FFFFu32) | ((cov as u32) << 24)
        } else {
            pack(mixa(0), mixa(1), mixa(2), 31)
        };
    }
}

/// `color` and `px`: the same rows.
pub fn fog(r: &View, color: &mut [u32], px: &[Px], disp3dcnt: u32) {
    let fc = r.regs[(0x358 - 0x320) >> 2];
    let fr = expand6(fc & 31) as i32;
    let fg = expand6((fc >> 5) & 31) as i32;
    let fb = expand6((fc >> 10) & 31) as i32;
    let fa = ((fc >> 16) & 31) as i32;
    let alpha_only = (disp3dcnt & 0x40) != 0;
    let shift = ((disp3dcnt >> 8) & 15) as isize;
    let step: isize = 0x400 >> shift;
    let offset = (rg16(r.regs, 0x35C) & 0x7FFF) as isize;
    let mut table = [0i32; 32];
    for k in 0..32 {
        table[k] = (rg8(r.regs, 0x360 + k) & 0x7F) as i32;
    }
    for i in 0..color.len() {
        if (px[i].flags & FLAG_FOG) == 0 {
            continue;
        }
        let d = (px[i].depth >> 9) as isize;
        let mut dens: i32;
        if step == 0 {
            dens = if d < offset + step { table[0] } else { table[31] };
        } else {
            let k = (d - offset) / step - 1;
            if k < 0 {
                dens = table[0];
            } else if k >= 31 {
                dens = table[31];
            } else {
                let frac = (d - offset) - (k + 1) * step;
                dens = ((table[k as usize] as isize * (step - frac) + table[(k + 1) as usize] as isize * frac) / step)
                    as i32;
            }
        }
        if dens >= 127 {
            dens = 128;
        }
        let o = color[i];
        let oa = (o >> 24) as i32;
        let na = (fa * dens + oa * (128 - dens)) >> 7;
        if alpha_only {
            color[i] = (o & 0x00FF_FFFFu32) | ((na as u32) << 24);
        } else {
            let mixc = |k: u32, fcc: i32| -> i32 { (fcc * dens + ch(o, k) * (128 - dens)) >> 7 };
            color[i] = pack(mixc(0, fr), mixc(1, fg), mixc(2, fb), na);
        }
    }
}

/// Replays the line costs against the display (docs/nds/3d-timing.md
/// "Limits"). Generic over S (Nim: `Renderer` only): `render_frame_body`'s
/// `when S == 1: r.budget()` cannot narrow the type in Rust.
pub fn budget<const S: usize>(r: &mut RendererOf<S>) {
    let mut done = [0i64; H];
    let mut t = 0i64;
    for k in 0..H {
        let mut start = t;
        if k >= CACHE_LINES {
            start = core::cmp::max(start, (RENDER_LEAD + k - CACHE_LINES) as i64 * LINE_BUS_CYCLES);
        }
        t = start + r.line_cost[k] as i64;
        done[k] = t;
    }
    let mut fewest = CACHE_LINES as isize;
    let mut k = 0;
    r.underflow = false;
    for j in 0..H {
        let shown = (RENDER_LEAD + j) as i64 * LINE_BUS_CYCLES;
        while k < H && done[k] <= shown {
            k += 1;
        }
        if k <= j {
            r.underflow = true;
        }
        fewest = core::cmp::min(
            fewest,
            if k >= H { CACHE_LINES as isize } else { core::cmp::min(k as isize - j as isize, CACHE_LINES as isize) },
        );
    }
    r.rdlines = (fewest - 2).clamp(0, 46) as u32;
}

/// Pages, line costs and polygon order for a frame (before any band).
fn prepare<const S: usize>(r: &mut RendererOf<S>, vram: &Vram, polys: &[Polygon], swap_param: u32) {
    build_pages(r, vram);
    if S == 1 {
        for y in 0..H {
            r.line_cost[y] = 0;
        }
    }
    let key = |i: usize| -> i64 {
        ((polys[i].ymax as i64 + 0x400) << 40) | ((polys[i].ymin as i64 + 0x400) << 20) | i as i64
    };
    r.order.clear();
    for i in 0..polys.len() {
        if !polys[i].translucent {
            r.order.push(key(i));
        }
    }
    let n_opaque = r.order.len();
    let manual = (swap_param & 1) != 0;
    for i in 0..polys.len() {
        if polys[i].translucent {
            r.order.push(if manual { i as i64 } else { key(i) });
        }
    }
    r.order[..n_opaque].sort();
    if !manual {
        r.order[n_opaque..].sort();
    }
}

/// A band's rows: clear, every polygon in order, then the post passes that
/// read only the band's own dots (edge marking reads its neighbours':
/// `finish_band`, once every band is drawn).
fn draw_band<const S: usize>(
    vw: &View,
    b: &mut Band,
    order: &[i64],
    polys: &[Polygon],
    verts: &[Vertex],
    disp3dcnt: u32,
    swap_param: u32,
) {
    let wbuffer = (swap_param & 2) != 0;
    clear::<S>(vw, b, disp3dcnt);
    for &k in order {
        draw_polygon::<S, true>(b, vw, &polys[(k & 0xFFFFF) as usize], verts, disp3dcnt, wbuffer);
    }
    if (disp3dcnt & 0x10) != 0 {
        anti_alias(b.color, b.px);
    }
    if (disp3dcnt & 0x20) == 0 && (disp3dcnt & 0x80) != 0 {
        fog(vw, b.color, b.px, disp3dcnt);
    }
}

/// Edge marking then fog for the rows of `color` from `y0`; `px` is the
/// whole frame's.
fn finish_band<const S: usize>(vw: &View, color: &mut [u32], px: &[Px], y0: usize, disp3dcnt: u32) {
    edge_mark::<S>(vw, color, px, y0 as isize, (disp3dcnt & 0x10) != 0);
    if (disp3dcnt & 0x80) != 0 {
        let a = y0 * W * S;
        fog(vw, color, &px[a..a + color.len()], disp3dcnt);
    }
}

pub fn render_frame_body<const S: usize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    polys: &[Polygon],
    verts: &[Vertex],
    disp3dcnt: u32,
    swap_param: u32,
) {
    prepare(r, vram, polys, swap_param);
    {
        let (vw, order, mut b) = whole(r, vram);
        draw_band::<S>(&vw, &mut b, order, polys, verts, disp3dcnt, swap_param);
        if (disp3dcnt & 0x20) != 0 {
            finish_band::<S>(&vw, b.color, b.px, 0, disp3dcnt);
        }
    }
    if S == 1 {
        budget(r);
    }
}

/// The most threads a frame is drawn on.
pub const MAX_RASTER_THREADS: usize = 8;

/// Bands per thread: more than one, so a thread that finishes early (fewer
/// polygons in its rows, or a faster core) takes another.
pub const BANDS_PER_THREAD: usize = 4;

/// The rasteriser's threads (not in the Nim). `threads` <= 1 draws the whole
/// frame on the caller's thread and makes none. More cuts each frame into
/// bands of rows, drawn that many at once: by the caller's thread and
/// scoped threads that end before `render_frame` returns, so none outlives a
/// frame (a save state or a dropped machine never meets one). The threads
/// past the caller's fill texel caches of their own, kept here.
pub struct Raster {
    pub threads: usize,
    pub caches: Vec<TexCache>,
}

impl Default for Raster {
    fn default() -> Self {
        Raster { threads: 1, caches: Vec::new() }
    }
}

/// A copy starts with empty texel caches (they only save decoding).
impl Clone for Raster {
    fn clone(&self) -> Self {
        Raster { threads: self.threads, caches: Vec::new() }
    }
}

impl Raster {
    /// 1 on the web targets, which have no threads.
    pub fn set_threads(&mut self, n: usize) {
        self.threads = if cfg!(target_family = "wasm") { 1 } else { n.clamp(1, MAX_RASTER_THREADS) };
        self.caches.truncate(self.threads - 1);
    }
}

#[cfg(not(target_family = "wasm"))]
impl TcRef<'_> {
    fn reborrow(&mut self) -> TcRef<'_> {
        TcRef { tgen: &mut *self.tgen, pool: &mut *self.pool, used: &mut *self.used, index: &mut *self.index }
    }
}

/// `f(worker, item)` for every item, on as many threads as workers (the
/// caller's and scoped ones), each taking the next item when it is free.
/// Which thread does which item varies; the items must not depend on it.
#[cfg(not(target_family = "wasm"))]
fn share_out<W: Send, T: Send>(workers: Vec<W>, items: Vec<T>, f: impl Fn(&mut W, T) + Sync) {
    let queue = std::sync::Mutex::new(items.into_iter());
    let next = || queue.lock().unwrap().next();
    let (next, f) = (&next, &f);
    std::thread::scope(|s| {
        let mut ws = workers.into_iter();
        let mut mine = ws.next().unwrap();
        for mut w in ws {
            s.spawn(move || {
                while let Some(t) = next() {
                    f(&mut w, t);
                }
            });
        }
        while let Some(t) = next() {
            f(&mut mine, t);
        }
    });
}

#[cfg(not(target_family = "wasm"))]
fn render_bands<const S: usize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    polys: &[Polygon],
    verts: &[Vertex],
    disp3dcnt: u32,
    swap_param: u32,
    raster: &mut Raster,
) {
    prepare(r, vram, polys, swap_param);
    let n = raster.threads;
    let nb = n * BANDS_PER_THREAD;
    let row = W * S;
    let cut = |k: usize| -> usize { H * S * k / nb };
    raster.caches.resize_with(n - 1, TexCache::default);
    {
        let RendererOf {
            color,
            px,
            regs,
            tex_pages,
            pal_pages,
            zero_page,
            mixed,
            order,
            line_cost,
            tc_gen,
            tc_pool,
            tc_used,
            tc_index,
            ..
        } = &mut *r;
        let vw = View { vram, regs, tex_pages, pal_pages, zero_page, mixed };
        let vw = &vw;
        let order: &[i64] = order;
        let mut tcs = vec![TcRef { tgen: tc_gen, pool: tc_pool, used: tc_used, index: tc_index }];
        tcs.extend(raster.caches.iter_mut().map(|c| c.by_ref()));
        // (y0, y1, colour, dots, line costs) of each band
        let mut bands = Vec::with_capacity(nb);
        let (mut cr, mut pr, mut lr) = (&mut color[..], &mut px[..], &mut line_cost[..]);
        for k in 0..nb {
            let (y0, y1) = (cut(k), cut(k + 1));
            let (c, rest) = core::mem::take(&mut cr).split_at_mut((y1 - y0) * row);
            cr = rest;
            let (p, rest) = core::mem::take(&mut pr).split_at_mut((y1 - y0) * row);
            pr = rest;
            let mut l: &mut [i32] = &mut [];
            if S == 1 {
                let (a, rest) = core::mem::take(&mut lr).split_at_mut(y1 - y0);
                l = a;
                lr = rest;
            }
            bands.push((y0 as isize, y1 as isize, c, p, l));
        }
        share_out(tcs, bands, |tc: &mut TcRef, (y0, y1, color, px, line_cost)| {
            let mut b = Band { y0, y1, color, px, line_cost, tc: tc.reborrow() };
            draw_band::<S>(vw, &mut b, order, polys, verts, disp3dcnt, swap_param);
        });
        if (disp3dcnt & 0x20) != 0 {
            let px: &[Px] = px;
            let mut rest = Vec::with_capacity(nb);
            let mut cr = &mut color[..];
            for k in 0..nb {
                let (y0, y1) = (cut(k), cut(k + 1));
                let (c, more) = core::mem::take(&mut cr).split_at_mut((y1 - y0) * row);
                cr = more;
                rest.push((y0, c));
            }
            share_out(vec![(); n], rest, |_, (y0, c)| finish_band::<S>(vw, c, px, y0, disp3dcnt));
        }
    }
    if S == 1 {
        budget(r);
    }
}

/// Draws the swapped buffer: opaque polygons first, then translucent ones,
/// Y-sorted unless SWAP_BUFFERS bit 0 asked for manual order.
pub fn render_frame<const S: usize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    polys: &[Polygon],
    verts: &[Vertex],
    disp3dcnt: u32,
    swap_param: u32,
    raster: &mut Raster,
) {
    #[cfg(not(target_family = "wasm"))]
    if raster.threads > 1 {
        return render_bands(r, vram, polys, verts, disp3dcnt, swap_param, raster);
    }
    let _ = raster;
    render_frame_body(r, vram, polys, verts, disp3dcnt, swap_param);
}

/// What `render_frame` leaves in line_cost, rdlines and underflow, nothing
/// drawn (the host-GPU skip, docs/nds/gpu3d.md).
pub fn render_costs(
    r: &mut Renderer,
    vram: &Vram,
    polys: &[Polygon],
    verts: &[Vertex],
    disp3dcnt: u32,
    swap_param: u32,
) {
    for y in 0..H {
        r.line_cost[y] = 0;
    }
    let wbuffer = (swap_param & 2) != 0;
    {
        let (vw, _, mut b) = whole(r, vram);
        for p in polys {
            draw_polygon::<1, false>(&mut b, &vw, p, verts, disp3dcnt, wbuffer);
        }
    }
    budget(r);
}

/// An upper bound on each line's cost: every polygon charged on every row of
/// its vertices' y range, across their x range and a dot more each side.
pub fn cost_bound(polys: &[Polygon], verts: &[Vertex]) -> [i32; H] {
    let mut result = [0i32; H];
    let mut d = [0i32; H + 1];
    for p in polys {
        if p.count < 1 || p.count > 16 {
            continue;
        }
        let n = p.count as usize;
        let (mut x0, mut y0) = (i32::MAX, i32::MAX);
        let (mut x1, mut y1) = (i32::MIN, i32::MIN);
        for i in 0..n {
            let v = &verts[p.first as usize + i];
            x0 = core::cmp::min(x0, v.sx);
            x1 = core::cmp::max(x1, v.sx);
            y0 = core::cmp::min(y0, v.sy);
            y1 = core::cmp::max(y1, v.sy);
        }
        let a = core::cmp::max(0, y0 as isize);
        let b = core::cmp::min(H as isize, core::cmp::max(y1 as isize, y0 as isize + 1));
        if a >= b {
            continue;
        }
        let w = core::cmp::max(0, core::cmp::min(W as isize, x1 as isize + 2) - core::cmp::max(0, x0 as isize - 1));
        let c = (RENDER_POLY_CYCLES + w / RENDER_DOTS_PER_CYCLE) as i32;
        d[a as usize] += c;
        d[b as usize] -= c;
    }
    let mut acc = 0i32;
    for y in 0..H {
        acc += d[y];
        result[y] = acc;
    }
    result
}

/// Whether the bound keeps the cache full (RDLINES 46) with no underflow; then
/// the exact costs do too, as `budget` only finishes lines later as costs
/// rise. False: run `render_costs`.
pub fn costs_fit(r: &mut Renderer, polys: &[Polygon], verts: &[Vertex]) -> bool {
    r.line_cost = cost_bound(polys, verts);
    budget(r);
    r.rdlines == 46 && !r.underflow
}
