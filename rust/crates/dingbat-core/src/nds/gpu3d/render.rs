//! Port of src/dingbat/nds/gpu3d/render.nim.
//!
//! PORT: the `{.push quirky.}` pragma is dropped; the `{.push checks: off.}`
//! region keeps Rust's index checks (an index Nim would read out of bounds
//! panics). `when defined(r3dprof)` profiling is dropped. Texture and
//! palette page pointers are `RenderPage`s, so tex8/tex16/pal16 and the
//! procs that reach them take `vram: &Vram` (after the renderer);
//! `PolyCtx.tc` is an index into `tc_pool` (-1 = nil).

#![allow(non_snake_case)]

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
pub const LINE_BUS_CYCLES: isize = 2130;
pub const CACHE_LINES: isize = 48;
pub const RENDER_LEAD: isize = 49;

pub fn new_renderer() -> Renderer {
    let mut result = Renderer { zero_page: vec![0u8; 0x4000], ..Default::default() };
    result.order = Vec::with_capacity(MAX_POLYS as usize);
    result
}

pub fn new_renderer_hd<const S: usize>() -> RendererOf<S> {
    let mut result = RendererOf::<S> { zero_page: vec![0u8; 0x4000], ..Default::default() };
    result.order = Vec::with_capacity(MAX_POLYS as usize);
    result
}

// ---------------------------------------------------------------------------
// Register file

#[inline(always)]
pub fn reg16<const S: usize>(r: &RendererOf<S>, offset: isize) -> u32 {
    (r.regs[((offset - 0x320) >> 2) as usize] >> (8 * ((offset - 0x320) & 2))) & 0xFFFFu32
}

#[inline(always)]
pub fn reg8<const S: usize>(r: &RendererOf<S>, offset: isize) -> u32 {
    (r.regs[((offset - 0x320) >> 2) as usize] >> (8 * ((offset - 0x320) & 3))) & 0xFFu32
}

#[inline(always)]
pub fn expand6(c5: u32) -> u32 {
    c5 * 2 + (c5 + 31) / 32
}

#[inline]
pub fn rgb6(c15: u32) -> u32 {
    expand6(c15 & 31) | (expand6((c15 >> 5) & 31) << 8) | (expand6((c15 >> 10) & 31) << 16)
}

#[inline(always)]
pub fn ch(c: u32, i: isize) -> i32 {
    ((c >> (8 * i)) & 0x3F) as i32
}
#[inline(always)]
pub fn pack(r: i32, g: i32, b: i32, a: i32) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | ((a as u32) << 24)
}

// ---------------------------------------------------------------------------
// Texture memory

pub fn page_ptr<const S: usize>(r: &mut RendererOf<S>, vram: &Vram, reg: VramRegion, page: isize) -> RenderPage {
    let mask = vram.page_banks(reg, page);
    if mask == 0 {
        return rpZero;
    }
    if (mask & (mask - 1)) == 0 {
        for &b in VramBank::ALL {
            if (mask & (1u16 << b.ord())) != 0 {
                return rpVram(
                    (vram.bank_ptr(b) + ((page * 0x4000) & (vram::BANK_SIZE[b as usize] - 1)) as usize) as u32,
                );
            }
        }
    }
    let mut buf = vec![0u8; 0x4000];
    for &b in VramBank::ALL {
        if (mask & (1u16 << b.ord())) != 0 {
            let src = vram.bank_ptr(b);
            let base = ((page * 0x4000) & (vram::BANK_SIZE[b as usize] - 1)) as usize;
            for i in 0..0x4000usize {
                buf[i] = buf[i] | vram.mem[src + base + i];
            }
        }
    }
    r.mixed.push(buf);
    rpMixed((r.mixed.len() - 1) as u32)
}

pub fn build_pages<const S: usize>(r: &mut RendererOf<S>, vram: &Vram) {
    r.mixed.clear();
    let zero = rpZero;
    for p in 0..=31isize {
        r.tex_pages[p as usize] = page_ptr(r, vram, vrTexture, p);
    }
    for p in 0..=7isize {
        r.pal_pages[p as usize] = if p < 6 { page_ptr(r, vram, vrTexPal, p) } else { zero };
    }
}

#[inline(always)]
fn page_byte<const S: usize>(r: &RendererOf<S>, vram: &Vram, pg: RenderPage, i: usize) -> u8 {
    match pg {
        rpZero => r.zero_page[i],
        rpVram(o) => vram.mem[o as usize + i],
        rpMixed(k) => r.mixed[k as usize][i],
    }
}

#[inline(always)]
pub fn tex8<const S: usize>(r: &RendererOf<S>, vram: &Vram, a: isize) -> u32 {
    page_byte(r, vram, r.tex_pages[((a >> 14) & 31) as usize], (a & 0x3FFF) as usize) as u32
}
#[inline(always)]
pub fn tex16<const S: usize>(r: &RendererOf<S>, vram: &Vram, a: isize) -> u32 {
    tex8(r, vram, a) | (tex8(r, vram, a + 1) << 8)
}
#[inline(always)]
pub fn pal16<const S: usize>(r: &RendererOf<S>, vram: &Vram, a: isize) -> u32 {
    (page_byte(r, vram, r.pal_pages[((a >> 14) & 7) as usize], (a & 0x3FFF) as usize) as u32)
        | ((page_byte(r, vram, r.pal_pages[(((a + 1) >> 14) & 7) as usize], ((a + 1) & 0x3FFF) as usize) as u32) << 8)
}

#[inline(always)]
pub fn wrap_coord(c: isize, size: isize, repeat: bool, fmask: isize) -> isize {
    if !repeat {
        return if c < 0 {
            0
        } else if c > size - 1 {
            size - 1
        } else {
            c
        };
    }
    let m = c & (size - 1);
    if (c & size) != 0 { m ^ fmask } else { m }
}

pub fn mix5(c0: u32, c1: u32, k0: isize, k1: isize, sh: isize) -> u32 {
    let mut result = 0u32;
    for i in 0..=2isize {
        let a = ((c0 >> (5 * i)) & 31) as isize;
        let b = ((c1 >> (5 * i)) & 31) as isize;
        result = result | ((((a * k0 + b * k1) >> sh) as u32) << (5 * i));
    }
    result
}

pub fn texel_uv<const S: usize>(r: &RendererOf<S>, vram: &Vram, tex: u32, pltt: u32, u: isize, v: isize) -> u32 {
    let sw = 8isize << (((tex >> 20) & 7) as isize);
    let base = (tex & 0xFFFF) as isize * 8;
    let pbase = pltt as isize * 16;
    let zero_clear = (tex & 0x2000_0000u32) != 0;
    let i = v * sw + u;
    match (tex >> 26) & 7 {
        1 => {
            let b = tex8(r, vram, base + i);
            let a = (b >> 5) * 4 + (b >> 6);
            rgb6(pal16(r, vram, pbase + (b & 31) as isize * 2)) | (a << 24)
        }
        2 => {
            let idx = (tex8(r, vram, base + (i >> 2)) >> ((i & 3) * 2)) & 3;
            if idx == 0 && zero_clear {
                0u32
            } else {
                rgb6(pal16(r, vram, pltt as isize * 8 + idx as isize * 2)) | (31u32 << 24)
            }
        }
        3 => {
            let idx = (tex8(r, vram, base + (i >> 1)) >> ((i & 1) * 4)) & 15;
            if idx == 0 && zero_clear { 0u32 } else { rgb6(pal16(r, vram, pbase + idx as isize * 2)) | (31u32 << 24) }
        }
        4 => {
            let idx = tex8(r, vram, base + i);
            if idx == 0 && zero_clear { 0u32 } else { rgb6(pal16(r, vram, pbase + idx as isize * 2)) | (31u32 << 24) }
        }
        5 => {
            let blk = base + ((v >> 2) * (sw >> 2) + (u >> 2)) * 4;
            let bits = (tex8(r, vram, blk + (v & 3)) >> ((u & 3) * 2)) & 3;
            let slot = (blk >> 17) & 3;
            let ia = 0x20000 + ((blk & 0x1FFFF) >> 1) + (if slot == 2 { 0x10000 } else { 0 });
            let info = tex16(r, vram, ia);
            let pa = pbase + (info & 0x3FFF) as isize * 4;
            let c0 = pal16(r, vram, pa);
            let c1 = pal16(r, vram, pa + 2);
            let c = match info >> 14 {
                0 => {
                    if bits == 3 {
                        0x8000u32
                    } else {
                        pal16(r, vram, pa + bits as isize * 2)
                    }
                }
                1 => match bits {
                    0 => c0,
                    1 => c1,
                    2 => mix5(c0, c1, 1, 1, 1),
                    _ => 0x8000u32,
                },
                2 => pal16(r, vram, pa + bits as isize * 2),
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
            let b = tex8(r, vram, base + i);
            rgb6(pal16(r, vram, pbase + (b & 7) as isize * 2)) | ((b >> 3) << 24)
        }
        7 => {
            let c = tex16(r, vram, base + i * 2);
            rgb6(c) | (if (c & 0x8000) == 0 { 0u32 } else { 31u32 << 24 })
        }
        _ => 0u32,
    }
}

pub const NOT_DECODED: u32 = 0xFFFF_FFFF;
pub const TC_POOL: isize = 1 << 20;
pub const TC_MAX_TEX: isize = 1 << 18;

/// The texel buffer for this texture: its first index in `tc_pool` (-1: too
/// large to cache).
pub fn tex_cached<const S: usize>(r: &mut RendererOf<S>, vram: &Vram, tex: u32, pltt: u32) -> isize {
    if r.tc_gen != vram.tex_gen {
        r.tc_gen = vram.tex_gen;
        r.tc_index.clear();
        r.tc_used = 0;
    }
    let n = (8isize << (((tex >> 20) & 7) as isize)) * (8isize << (((tex >> 23) & 7) as isize));
    if n > TC_MAX_TEX {
        return -1;
    }
    let fmt = (tex >> 26) & 7;
    let key = (((tex & 0x3FF0_FFFFu32) as u64) << 16) | (if fmt == 7 { 0u32 } else { pltt & 0x1FFF }) as u64;
    let mut at = *r.tc_index.get(&key).unwrap_or(&-1);
    if at < 0 {
        if r.tc_pool.len() == 0 {
            r.tc_pool = vec![0u32; TC_POOL as usize];
        }
        if r.tc_used + n > TC_POOL {
            r.tc_index.clear();
            r.tc_used = 0;
        }
        at = r.tc_used;
        r.tc_used += n;
        for i in at..at + n {
            r.tc_pool[i as usize] = NOT_DECODED;
        }
        r.tc_index.insert(key, at);
    }
    at
}

#[inline(always)]
pub fn tex_at<const S: usize>(r: &mut RendererOf<S>, vram: &Vram, c: &PolyCtx, s: i64, t: i64) -> u32 {
    let u = wrap_coord((s >> 4) as isize, c.sw, c.rep_s, c.fmask_s);
    let v = wrap_coord((t >> 4) as isize, c.th, c.rep_t, c.fmask_t);
    if c.tc == -1 {
        return texel_uv(r, vram, c.tex, c.pltt, u, v);
    }
    let i = v * c.sw + u;
    let mut result = r.tc_pool[(c.tc + i) as usize];
    if result == NOT_DECODED {
        result = texel_uv(r, vram, c.tex, c.pltt, u, v);
        r.tc_pool[(c.tc + i) as usize] = result;
    }
    result
}

// ---------------------------------------------------------------------------
// Rear plane

pub fn clear<const S: usize>(r: &mut RendererOf<S>, vram: &Vram, disp3dcnt: u32) {
    let cc = r.regs[((0x350 - 0x320) >> 2) as usize];
    let id = ((cc >> 24) & 0x3F) as u8;
    let s = S as isize;
    if (disp3dcnt & 0x4000) != 0 {
        let ofs = reg16(r, 0x356);
        for y in 0..H * s {
            let yy = (y / s + ((ofs >> 8) & 0xFF) as isize) & 0xFF;
            for x in 0..W * s {
                let xx = (x / s + (ofs & 0xFF) as isize) & 0xFF;
                let c = tex16(r, vram, 0x40000 + (yy * 256 + xx) * 2);
                let d = tex16(r, vram, 0x60000 + (yy * 256 + xx) * 2);
                let i = (y * W * s + x) as usize;
                r.color[i] = rgb6(c) | (if (c & 0x8000) != 0 { 31u32 << 24 } else { 0 });
                let d15 = d & 0x7FFF;
                r.px[i].depth = d15 * 0x200 + ((d15 + 1) / 0x8000) * 0x1FF;
                r.px[i].opaque_id = id;
                r.px[i].trans_id = NO_ID;
                r.px[i].aacov = 31;
                r.px[i].below = r.color[i];
                r.px[i].below_depth = r.px[i].depth;
                r.px[i].flags = if (d & 0x8000) != 0 { FLAG_FOG } else { 0 };
            }
        }
    } else {
        let c = rgb6(cc) | (((cc >> 16) & 31) << 24);
        let d15 = reg16(r, 0x354) & 0x7FFF;
        let d = d15 * 0x200 + ((d15 + 1) / 0x8000) * 0x1FF;
        let f = if (cc & 0x8000) != 0 { FLAG_FOG } else { 0u8 };
        for i in 0..(NPIX * s * s) as usize {
            r.color[i] = c;
            r.px[i].depth = d;
            r.px[i].opaque_id = id;
            r.px[i].trans_id = NO_ID;
            r.px[i].aacov = 31;
            r.px[i].below = c;
            r.px[i].below_depth = d;
            r.px[i].flags = f;
        }
    }
}

// ---------------------------------------------------------------------------
// Rasterisation

// PORT: dropped when defined(r3dprof) (the profiling counters).

pub const XSHIFT: i64 = 18;
pub const XHALF: i64 = 1i64 << (XSHIFT - 1);

pub fn make_edge(sx: &[i32], sy: &[i32], a: isize, b: isize) -> Edge {
    let mut a = a;
    let mut b = b;
    let fwd = sy[a as usize] < sy[b as usize];
    if !fwd {
        core::mem::swap(&mut a, &mut b);
    }
    let (au, bu) = (a as usize, b as usize);
    let mut result =
        Edge { x0: sx[au], y0: sy[au], x1: sx[bu], y1: sy[bu], a: a as i32, b: b as i32, fwd, ..Default::default() };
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
    pub fn advance(&mut self, sx: &[i32], sy: &[i32], n: isize, y: isize) -> bool {
        let mut guard = 0isize;
        while sy[self.nxt as usize] as isize <= y && guard < n {
            self.cur = self.nxt;
            self.nxt = (self.nxt + self.dir) % n;
            guard += 1;
        }
        if sy[self.nxt as usize] as isize <= y {
            return false;
        }
        if self.built != self.cur * 16 + self.nxt {
            self.e = make_edge(sx, sy, self.cur, self.nxt);
            self.built = self.cur * 16 + self.nxt;
        }
        true
    }
}

pub fn facing(verts: &[Vertex], first: isize, n: isize) -> f64 {
    if n < 3 {
        return 0.0;
    }
    let a = &verts[first as usize];
    let b = &verts[(first + 1) as usize];
    let c = &verts[(first + 2) as usize];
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

#[inline]
pub fn lin(a: i64, b: i64, n: i64, d: i64) -> i64 {
    a + floor_div((b - a) * n, d)
}

#[inline(always)]
pub fn pfac(n: i64, d: i64, w0: i64, w1: i64, P: i64) -> i64 {
    let num = n * w0;
    let den = num + (d - n) * w1;
    if den == 0 { 0i64 } else { (num << P) / den }
}

impl Edge {
    #[inline]
    pub fn edge_end(&self, va: &[VAttr], y: isize, x: i32) -> EndAttr {
        let A = &va[self.a as usize];
        let B = &va[self.b as usize];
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
        result.z = li(A.z, B.z);
        if A.w == B.w {
            for k in 0..=2 {
                result.c[k] = li(A.c[k], B.c[k]);
            }
            result.s = li(A.s, B.s);
            result.t = li(A.t, B.t);
            result.w = A.w;
        } else {
            let f = pfac(n, d, A.w, B.w, 9);
            for k in 0..=2 {
                result.c[k] = A.c[k] + ((B.c[k] - A.c[k]) * f >> 9);
            }
            result.s = A.s + ((B.s - A.s) * f >> 9);
            result.t = A.t + ((B.t - A.t) * f >> 9);
            result.w = A.w + ((B.w - A.w) * f >> 9);
        }
        result
    }
}

#[inline(always)]
pub fn blend_texel<const S: usize>(
    r: &RendererOf<S>,
    c: &PolyCtx,
    textured: bool,
    mode: u32,
    vr: i32,
    vg: i32,
    vb: i32,
    tx: u32,
) -> u32 {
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
    match mode {
        1 => {
            if !textured || ta == 0 {
                return pack(vr, vg, vb, av);
            }
            if ta == 31 {
                return pack(tr, tg, tb, av);
            }
            pack((tr * ta + vr * (31 - ta)) >> 5, (tg * ta + vg * (31 - ta)) >> 5, (tb * ta + vb * (31 - ta)) >> 5, av)
        }
        2 => {
            let sc = rgb6(reg16(r, 0x380 + (vr >> 1) as isize * 2));
            let sr = ch(sc, 0);
            let sg = ch(sc, 1);
            let sb = ch(sc, 2);
            let (rr, gg, bb): (i32, i32, i32);
            if c.highlight {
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
    pub fn span_step(&self, R: &EndAttr) -> SpanStep {
        let len = (R.x - self.x) as i64;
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
            eqw: self.w == R.w,
            inr: c9(self) && c9(R) && zw(self) && zw(R),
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

pub const K_SIMPLE: isize = 1;
pub const K_TEX: isize = 2;
pub const K_UNTEX: isize = 4;
pub const K_EQW: isize = 8;
pub const K_PERSP: isize = 16;
pub const K_AA: isize = 32;
pub const K_NOAA: isize = 64;
pub const K_WBUF: isize = 128;
pub const K_ZBUF: isize = 256;
pub const K_INR: isize = 512;

#[inline(always)]
pub fn kf(K: isize, yes: isize, no: isize, dyn_: bool) -> bool {
    if (K & yes) != 0 {
        true
    } else if (K & no) != 0 {
        false
    } else {
        dyn_
    }
}

#[inline(always)]
pub fn plot_k<const S: usize, const K: isize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    c: &PolyCtx,
    x: isize,
    y: isize,
    L: &EndAttr,
    R: &EndAttr,
    sp: &mut SpanStep,
    edge: bool,
    cov: i32,
    role: u8,
) {
    let simple = (K & K_SIMPLE) != 0;
    let textured = kf(K, K_TEX, K_UNTEX, c.textured);
    let aa = kf(K, K_AA, K_NOAA, c.aa);
    let mode = if simple { 0u32 } else { c.mode };
    let i = (y * (W * S as isize) + x) as usize;
    let d = sp.len;
    let n = (x - L.x as isize) as i64;
    let eqw = kf(K, K_EQW, K_PERSP, sp.eqw);
    let (mut fl, mut fc, mut f8, z, w): (i64, i64, i64, i64, i64);
    fl = 0;
    fc = 0;
    f8 = 0;
    if d <= 0 {
        z = L.z;
        w = L.w;
    } else {
        if (K & K_PERSP) == 0 {
            sp.step_to(n);
            fl = sp.f;
            fc = fl + (if sp.acc != 0 { 1i64 } else { 0i64 });
        }
        let dz = R.z - L.z;
        z = L.z + ((dz * n * sp.zk) >> 18);
        if eqw {
            w = L.w;
        } else {
            f8 = pfac(n, d, L.w, R.w, 8);
            w = L.w + (((R.w - L.w) * f8) >> 8);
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
    let old = r.px[i].depth;
    let mut pass =
        if !simple && (c.attr & 0x4000) != 0 { (dval as i64 - old as i64).abs() <= 0x200 } else { dval < old };
    if !simple && c.curse && role != 0 && r.px[i].opaque_id == c.id && r.px[i].trans_id == NO_ID {
        let was = r.px[i].flags;
        if (role == ROLE_LEFT && (was & ROLE_RIGHT) != 0) || (role == ROLE_TOP && (was & ROLE_BOTTOM) != 0) {
            pass = true;
        } else if (role == ROLE_RIGHT && (was & ROLE_LEFT) != 0) || (role == ROLE_BOTTOM && (was & ROLE_TOP) != 0) {
            pass = false;
        }
    }
    if mode == 3 {
        if c.id == 0 {
            if !pass {
                r.px[i].flags = r.px[i].flags | FLAG_STENCIL;
            }
            return;
        }
        if (r.px[i].flags & FLAG_STENCIL) == 0 {
            return;
        }
        r.px[i].flags = r.px[i].flags & !FLAG_STENCIL;
        if !pass || r.px[i].opaque_id == c.id {
            return;
        }
    } else if !pass {
        if !aa || (r.px[i].aacov >= 31 && (r.px[i].flags & FLAG_EDGE) == 0) || dval >= r.px[i].below_depth {
            return;
        }
    }
    let c6 = |a: i64, b: i64| -> i32 {
        if (K & K_INR) != 0 {
            (at(a, b) >> 3) as i32
        } else {
            core::cmp::max(0i64, core::cmp::min(at(a, b) >> 3, 63i64)) as i32
        }
    };
    let vr = c6(L.c[0], R.c[0]);
    let vg = c6(L.c[1], R.c[1]);
    let vb = c6(L.c[2], R.c[2]);
    let mut tx = 0u32;
    if textured {
        tx = tex_at(r, vram, c, at(L.s, R.s), at(L.t, R.t));
    }
    let mut px = blend_texel(r, c, textured, mode, vr, vg, vb, tx);
    if !simple && c.wire {
        px = px | (31u32 << 24);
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
            let mixc = |k: isize| -> i32 { (ch(px, k) * (a + 1) + ch(o, k) * (31 - a)) >> 5 };
            pack(mixc(0), mixc(1), mixc(2), core::cmp::max(a, oa))
        } else {
            px
        }
    };
    if !pass {
        if a == 31 {
            r.px[i].below = px;
            r.px[i].below_depth = dval;
        } else {
            r.px[i].below = blend_into(r.px[i].below);
            if (c.attr & 0x800) != 0 {
                r.px[i].below_depth = dval;
            }
        }
        return;
    }
    if a == 31 && mode != 3 {
        r.px[i].below = r.color[i];
        r.px[i].below_depth = r.px[i].depth;
        r.px[i].aacov = cov as u8;
        r.color[i] = px;
        r.px[i].depth = dval;
        r.px[i].opaque_id = c.id;
        r.px[i].trans_id = NO_ID;
        r.px[i].flags = (if c.fog { FLAG_FOG } else { 0u8 }) | (if edge { FLAG_EDGE | role } else { 0u8 });
    } else {
        if r.px[i].trans_id == c.id {
            return;
        }
        r.color[i] = blend_into(r.color[i]);
        if aa && (r.px[i].aacov < 31 || (r.px[i].flags & FLAG_EDGE) != 0) {
            r.px[i].below = blend_into(r.px[i].below);
        }
        if (c.attr & 0x800) != 0 {
            r.px[i].depth = dval;
        }
        r.px[i].trans_id = c.id;
        if !c.fog {
            r.px[i].flags = r.px[i].flags & !FLAG_FOG;
        }
    }
}

/// `go!(K)` with K the facts that hold for this polygon and span (`generic`
/// when the polygon is not K_SIMPLE, or with `kin` = K_INR when the span is
/// not in range).
macro_rules! by_kind {
    ($c:expr, $sp:expr, $kin:expr, $generic:expr, $go:ident) => {
        if $c.wire || $c.curse || $c.mode != 0 || ($c.attr & 0x4000) != 0 || ($kin != 0 && !$sp.inr) {
            $generic
        } else if $c.textured {
            if $sp.eqw {
                if $c.aa {
                    if $c.wbuffer {
                        $go!(K_SIMPLE | $kin | K_TEX | K_EQW | K_AA | K_WBUF)
                    } else {
                        $go!(K_SIMPLE | $kin | K_TEX | K_EQW | K_AA | K_ZBUF)
                    }
                } else {
                    if $c.wbuffer {
                        $go!(K_SIMPLE | $kin | K_TEX | K_EQW | K_NOAA | K_WBUF)
                    } else {
                        $go!(K_SIMPLE | $kin | K_TEX | K_EQW | K_NOAA | K_ZBUF)
                    }
                }
            } else {
                if $c.aa {
                    if $c.wbuffer {
                        $go!(K_SIMPLE | $kin | K_TEX | K_PERSP | K_AA | K_WBUF)
                    } else {
                        $go!(K_SIMPLE | $kin | K_TEX | K_PERSP | K_AA | K_ZBUF)
                    }
                } else {
                    if $c.wbuffer {
                        $go!(K_SIMPLE | $kin | K_TEX | K_PERSP | K_NOAA | K_WBUF)
                    } else {
                        $go!(K_SIMPLE | $kin | K_TEX | K_PERSP | K_NOAA | K_ZBUF)
                    }
                }
            }
        } else {
            if $sp.eqw {
                if $c.aa {
                    if $c.wbuffer {
                        $go!(K_SIMPLE | $kin | K_UNTEX | K_EQW | K_AA | K_WBUF)
                    } else {
                        $go!(K_SIMPLE | $kin | K_UNTEX | K_EQW | K_AA | K_ZBUF)
                    }
                } else {
                    if $c.wbuffer {
                        $go!(K_SIMPLE | $kin | K_UNTEX | K_EQW | K_NOAA | K_WBUF)
                    } else {
                        $go!(K_SIMPLE | $kin | K_UNTEX | K_EQW | K_NOAA | K_ZBUF)
                    }
                }
            } else {
                if $c.aa {
                    if $c.wbuffer {
                        $go!(K_SIMPLE | $kin | K_UNTEX | K_PERSP | K_AA | K_WBUF)
                    } else {
                        $go!(K_SIMPLE | $kin | K_UNTEX | K_PERSP | K_AA | K_ZBUF)
                    }
                } else {
                    if $c.wbuffer {
                        $go!(K_SIMPLE | $kin | K_UNTEX | K_PERSP | K_NOAA | K_WBUF)
                    } else {
                        $go!(K_SIMPLE | $kin | K_UNTEX | K_PERSP | K_NOAA | K_ZBUF)
                    }
                }
            }
        }
    };
}

pub fn plot<const S: usize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    c: &PolyCtx,
    x: isize,
    y: isize,
    L: &EndAttr,
    R: &EndAttr,
    sp: &mut SpanStep,
    edge: bool,
    cov: i32,
    role: u8,
) {
    macro_rules! go {
        ($k:expr) => {
            plot_k::<S, { $k }>(r, vram, c, x, y, L, R, sp, edge, cov, role)
        };
    }
    by_kind!(c, sp, 0, go!(0), go);
}

pub fn fill_k<const S: usize, const K: isize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    c: &PolyCtx,
    y: isize,
    x0: isize,
    x1: isize,
    L: &EndAttr,
    R: &EndAttr,
    sp: &mut SpanStep,
    edge: bool,
    role: u8,
) {
    let cl = c.clone();
    let ll = L.clone();
    let rl = R.clone();
    let mut st = sp.clone();
    for x in x0..x1 {
        plot_k::<S, K>(r, vram, &cl, x, y, &ll, &rl, &mut st, edge, 31, role);
    }
    *sp = st;
}

pub fn fill<const S: usize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    c: &PolyCtx,
    y: isize,
    x0: isize,
    x1: isize,
    L: &EndAttr,
    R: &EndAttr,
    sp: &mut SpanStep,
    edge: bool,
    role: u8,
) {
    if x0 >= x1 {
        return;
    }
    macro_rules! go {
        ($k:expr) => {
            fill_k::<S, { $k }>(r, vram, c, y, x0, x1, L, R, sp, edge, role)
        };
    }
    by_kind!(c, sp, K_INR, go!(0), go);
}

impl Edge {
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
pub fn charge<const S: usize>(r: &mut RendererOf<S>, y: isize, x0: isize, x1: isize) {
    if S == 1 {
        let w = core::cmp::max(0, core::cmp::min(W, x1) - core::cmp::max(0, x0));
        r.line_cost[y as usize] += (RENDER_POLY_CYCLES + w / RENDER_DOTS_PER_CYCLE) as i32;
    }
}

pub fn draw_polygon<const S: usize, const P: bool>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    poly: &Polygon,
    verts: &[Vertex],
    disp3dcnt: u32,
    wbuffer: bool,
) {
    let WS = W * S as isize;
    let HS = H * S as isize;
    let n = poly.count as isize;
    if n < 1 || n > 16 {
        return;
    }
    let mut sx = [0i32; 16];
    let mut sy = [0i32; 16];
    let mut va: [VAttr; 16] = Default::default();
    let mut ymin = i32::MAX;
    let mut ymax = i32::MIN;
    for i in 0..n as usize {
        let v = &verts[poly.first as usize + i];
        sx[i] = v.sx;
        sy[i] = v.sy;
        ymin = core::cmp::min(ymin, v.sy);
        ymax = core::cmp::max(ymax, v.sy);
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
        aref: if (disp3dcnt & 4) != 0 { (reg8(r, 0x340) & 31) as i32 } else { 0i32 },
        aa: (disp3dcnt & 0x10) != 0,
        wire,
        curse: (disp3dcnt & 0x30) == 0x20 && !poly.translucent && ((poly.attr >> 4) & 3) != 3,
        ..Default::default()
    };
    if c.textured {
        c.sw = 8isize << (((poly.tex >> 20) & 7) as isize);
        c.th = 8isize << (((poly.tex >> 23) & 7) as isize);
        c.rep_s = (poly.tex & 0x10000) != 0;
        c.rep_t = (poly.tex & 0x20000) != 0;
        c.fmask_s = if (poly.tex & 0x40000) != 0 { c.sw - 1 } else { 0 };
        c.fmask_t = if (poly.tex & 0x80000) != 0 { c.th - 1 } else { 0 };
        if P {
            c.tc = tex_cached(r, vram, poly.tex, poly.pltt);
        }
    }
    let mut line = true;
    {
        let mut o: isize = -1;
        for i in 1..n as usize {
            if sx[i] != sx[0] || sy[i] != sy[0] {
                if o < 0 {
                    o = i as isize;
                } else if sx[i] != sx[o as usize] || sy[i] != sy[o as usize] {
                    line = false;
                }
            }
        }
    }
    let full = wire || line || (disp3dcnt & 0x30) != 0 || (poly.translucent && c.blend);
    let aa = (disp3dcnt & 0x10) != 0 && !poly.translucent;
    if ymin == ymax {
        if ymin < 0 || ymin as isize >= HS {
            return;
        }
        let mut li = 0usize;
        let mut ri = 0usize;
        for i in [1 % n, n - 1] {
            let i = i as usize;
            if sx[i] < sx[li] {
                li = i;
            }
            if sx[i] > sx[ri] {
                ri = i;
            }
        }
        let L = EndAttr { x: sx[li], c: va[li].c, s: va[li].s, t: va[li].t, z: va[li].z, w: va[li].w };
        let R = EndAttr { x: sx[ri], c: va[ri].c, s: va[ri].s, t: va[ri].t, z: va[ri].z, w: va[ri].w };
        let mut sp = L.span_step(&R);
        charge(r, ymin as isize, sx[li] as isize, core::cmp::max(sx[ri] as isize, sx[li] as isize + 1));
        if !P {
            return;
        }
        fill(
            r,
            vram,
            &c,
            ymin as isize,
            core::cmp::max(0, sx[li] as isize),
            core::cmp::min(WS, core::cmp::max(sx[ri] as isize, sx[li] as isize + 1)),
            &L,
            &R,
            &mut sp,
            true,
            0,
        );
        return;
    }
    let fwd_left = facing(verts, poly.first as isize, n) >= 0.0;
    let mut top = 0usize;
    for i in 1..n as usize {
        if sy[i] < sy[top] {
            top = i;
        }
    }
    let top = top as isize;
    let mut chains = [
        Chain { cur: top, nxt: (top + 1) % n, dir: 1, built: -1, ..Default::default() },
        Chain { cur: top, nxt: (top + n - 1) % n, dir: n - 1, built: -1, ..Default::default() },
    ];
    let mut flat_bottom = false;
    {
        let mut bx = -1i32;
        for i in 0..n as usize {
            if sy[i] == ymax {
                if bx < 0 {
                    bx = sx[i];
                } else if sx[i] != bx {
                    flat_bottom = true;
                }
            }
        }
    }
    for y in core::cmp::max(0, ymin as isize)..core::cmp::min(HS, ymax as isize) {
        let mut ok = true;
        for k in 0..=1 {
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
                charge(r, y, xs as isize, xe as isize + 1);
                if !P {
                    continue;
                }
                let EL = pl.edge_end(&va, y, xs);
                let ER = pr.edge_end(&va, y, xe + 1);
                let mut sp = EL.span_step(&ER);
                macro_rules! edge_dot {
                    ($x:expr, $e:expr, $right:expr, $cx:expr) => {{
                        let x: i32 = $x;
                        if x >= 0 && (x as isize) < WS {
                            let cv = if !aa {
                                31i32
                            } else if $e.vert {
                                0i32
                            } else {
                                $e.aa_cov(y, $cx as isize, $right, 0)
                            };
                            plot(r, vram, &c, x as isize, y, &EL, &ER, &mut sp, true, cv, 0);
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
                    fill(
                        r,
                        vram,
                        &c,
                        y,
                        core::cmp::max(0, a as isize),
                        core::cmp::min(WS - 1, b as isize) + 1,
                        &EL,
                        &ER,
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
        let L = le.edge_run(y, false);
        let R = re.edge_run(y, true);
        charge(r, y, L.s as isize, R.e as isize);
        if !P {
            continue;
        }
        let yl = if le.amaj && le.dec { y + 1 } else { y };
        let yr = if re.amaj && !re.dec && !re.vert { y + 1 } else { y };
        let EL = le.edge_end(&va, yl, L.s);
        let ER = re.edge_end(&va, yr, R.e);
        let mut sp = EL.span_step(&ER);
        let lrole = if L.xmaj { if L.inc { ROLE_BOTTOM } else { ROLE_TOP } } else { ROLE_LEFT };
        let rrole = if R.xmaj { if R.inc { ROLE_TOP } else { ROLE_BOTTOM } } else { ROLE_RIGHT };
        let mrole = if y == ymin as isize {
            ROLE_TOP
        } else if y == ymax as isize - 1 {
            ROLE_BOTTOM
        } else {
            0u8
        };
        if wire && y != ymin as isize && !last_flat {
            for x in core::cmp::max(0, L.s as isize)..core::cmp::min(WS, L.e as isize) {
                let cv = if aa { le.aa_cov(y, x, false, 0) } else { 31i32 };
                plot(r, vram, &c, x, y, &EL, &ER, &mut sp, true, cv, lrole);
            }
            for x in core::cmp::max(0, core::cmp::max(R.s, L.e) as isize)..core::cmp::min(WS, R.e as isize) {
                let cv = if aa { re.aa_cov(y, x, true, L.e) } else { 31i32 };
                plot(r, vram, &c, x, y, &EL, &ER, &mut sp, true, cv, rrole);
            }
            continue;
        }
        let ldraw = rfull || !(L.xmaj && L.inc) || last_flat;
        let rdraw = rfull || (R.xmaj && R.inc) || R.vert || (last_flat && R.xmaj);
        if aa {
            for x in core::cmp::max(0, L.s as isize)..core::cmp::min(WS, L.e as isize) {
                let cv = le.aa_cov(y, x, false, 0);
                plot(r, vram, &c, x, y, &EL, &ER, &mut sp, true, cv, lrole);
            }
            fill(
                r,
                vram,
                &c,
                y,
                core::cmp::max(0, L.e as isize),
                core::cmp::min(WS, R.s as isize),
                &EL,
                &ER,
                &mut sp,
                rim,
                mrole,
            );
            for x in core::cmp::max(0, core::cmp::max(R.s, L.e) as isize)..core::cmp::min(WS, R.e as isize) {
                let cv = re.aa_cov(y, x, true, L.e);
                plot(r, vram, &c, x, y, &EL, &ER, &mut sp, true, cv, rrole);
            }
            continue;
        }
        if ldraw {
            for x in core::cmp::max(0, L.s as isize)..core::cmp::min(WS, L.e as isize) {
                plot(r, vram, &c, x, y, &EL, &ER, &mut sp, true, 31, lrole);
            }
        }
        fill(
            r,
            vram,
            &c,
            y,
            core::cmp::max(0, L.e as isize),
            core::cmp::min(WS, R.s as isize),
            &EL,
            &ER,
            &mut sp,
            rim,
            mrole,
        );
        if rdraw {
            for x in core::cmp::max(0, core::cmp::max(R.s, L.e) as isize)..core::cmp::min(WS, R.e as isize) {
                plot(r, vram, &c, x, y, &EL, &ER, &mut sp, true, 31, rrole);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Post passes

pub fn edge_mark<const S: usize>(r: &mut RendererOf<S>, aa: bool) {
    let cc = r.regs[((0x350 - 0x320) >> 2) as usize];
    let clear_id = ((cc >> 24) & 0x3F) as u8;
    let d15 = reg16(r, 0x354) & 0x7FFF;
    let clear_depth = d15 * 0x200 + ((d15 + 1) / 0x8000) * 0x1FF;
    let WS = W * S as isize;
    let HS = H * S as isize;
    let mut marked: Vec<i32> = Vec::new();
    for y in 0..HS {
        for x in 0..WS {
            let i = (y * WS + x) as usize;
            if (r.px[i].flags & FLAG_EDGE) == 0 {
                continue;
            }
            let id = r.px[i].opaque_id;
            let d = r.px[i].depth;
            let px = &r.px;
            let differs = |xx: isize, yy: isize| -> bool {
                if xx < 0 || xx >= WS || yy < 0 || yy >= HS {
                    id != clear_id && d < clear_depth
                } else {
                    id != px[(yy * WS + xx) as usize].opaque_id && d < px[(yy * WS + xx) as usize].depth
                }
            };
            if differs(x - 1, y) || differs(x + 1, y) || differs(x, y - 1) || differs(x, y + 1) {
                marked.push(i as i32);
            }
        }
    }
    for &i in &marked {
        let i = i as usize;
        let ec = rgb6(reg16(r, 0x330 + (r.px[i].opaque_id >> 3) as isize * 2));
        if aa {
            let o = r.px[i].below;
            let mixe = |k: isize| -> i32 { (ch(ec, k) * 17 + ch(o, k) * 15) >> 5 };
            r.color[i] = if (o >> 24) == 0 {
                ec | (16u32 << 24)
            } else {
                pack(mixe(0), mixe(1), mixe(2), 0) | (r.color[i] & 0xFF00_0000u32)
            };
        } else {
            r.color[i] = ec | (r.color[i] & 0xFF00_0000u32);
        }
    }
}

pub fn anti_alias<const S: usize>(r: &mut RendererOf<S>) {
    for i in 0..(NPIX as usize * S * S) {
        let cov = r.px[i].aacov as i32;
        if cov >= 31 {
            continue;
        }
        let o = r.px[i].below;
        let px = r.color[i];
        let mixa = |k: isize| -> i32 { (ch(px, k) * (cov + 1) + ch(o, k) * (31 - cov)) >> 5 };
        r.color[i] = if cov == 0 {
            o
        } else if (o >> 24) == 0 {
            (px & 0x00FF_FFFFu32) | ((cov as u32) << 24)
        } else {
            pack(mixa(0), mixa(1), mixa(2), 31)
        };
    }
}

pub fn fog<const S: usize>(r: &mut RendererOf<S>, disp3dcnt: u32) {
    let fc = r.regs[((0x358 - 0x320) >> 2) as usize];
    let fr = expand6(fc & 31) as i32;
    let fg = expand6((fc >> 5) & 31) as i32;
    let fb = expand6((fc >> 10) & 31) as i32;
    let fa = ((fc >> 16) & 31) as i32;
    let alpha_only = (disp3dcnt & 0x40) != 0;
    let shift = ((disp3dcnt >> 8) & 15) as isize;
    let step: isize = 0x400 >> shift;
    let offset = (reg16(r, 0x35C) & 0x7FFF) as isize;
    let mut table = [0i32; 32];
    for k in 0..=31isize {
        table[k as usize] = (reg8(r, 0x360 + k) & 0x7F) as i32;
    }
    for i in 0..(NPIX as usize * S * S) {
        if (r.px[i].flags & FLAG_FOG) == 0 {
            continue;
        }
        let d = (r.px[i].depth >> 9) as isize;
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
        let o = r.color[i];
        let oa = (o >> 24) as i32;
        let na = (fa * dens + oa * (128 - dens)) >> 7;
        if alpha_only {
            r.color[i] = (o & 0x00FF_FFFFu32) | ((na as u32) << 24);
        } else {
            let mixc = |k: isize, fcc: i32| -> i32 { (fcc * dens + ch(o, k) * (128 - dens)) >> 7 };
            r.color[i] = pack(mixc(0, fr), mixc(1, fg), mixc(2, fb), na);
        }
    }
}

/// PORT: generic over S (Nim: `Renderer` only): `render_frame_body`'s
/// `when S == 1: r.budget()` cannot narrow the type in Rust.
pub fn budget<const S: usize>(r: &mut RendererOf<S>) {
    let mut done = [0i64; H as usize];
    let mut t = 0i64;
    for k in 0..H {
        let mut start = t;
        if k >= CACHE_LINES {
            start = core::cmp::max(start, (RENDER_LEAD + k - CACHE_LINES) as i64 * LINE_BUS_CYCLES as i64);
        }
        t = start + r.line_cost[k as usize] as i64;
        done[k as usize] = t;
    }
    let mut fewest = CACHE_LINES;
    let mut k: isize = 0;
    r.underflow = false;
    for j in 0..H {
        let shown = (RENDER_LEAD + j) as i64 * LINE_BUS_CYCLES as i64;
        while k < H && done[k as usize] <= shown {
            k += 1;
        }
        if k <= j {
            r.underflow = true;
        }
        fewest = core::cmp::min(fewest, if k >= H { CACHE_LINES } else { core::cmp::min(k - j, CACHE_LINES) });
    }
    r.rdlines = (fewest - 2).clamp(0, 46) as u32;
}

pub fn render_frame_body<const S: usize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    polys: &[Polygon],
    verts: &[Vertex],
    disp3dcnt: u32,
    swap_param: u32,
) {
    build_pages(r, vram);
    clear(r, vram, disp3dcnt);
    if S == 1 {
        for y in 0..H as usize {
            r.line_cost[y] = 0;
        }
    }
    let wbuffer = (swap_param & 2) != 0;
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
    // PORT: indexed walk of `order` (draw_polygon does not change it).
    for j in 0..r.order.len() {
        let k = r.order[j];
        draw_polygon::<S, true>(r, vram, &polys[(k & 0xFFFFF) as usize], verts, disp3dcnt, wbuffer);
    }
    if (disp3dcnt & 0x10) != 0 {
        anti_alias(r);
    }
    if (disp3dcnt & 0x20) != 0 {
        edge_mark(r, (disp3dcnt & 0x10) != 0);
    }
    if (disp3dcnt & 0x80) != 0 {
        fog(r, disp3dcnt);
    }
    if S == 1 {
        budget(r);
    }
}

pub fn render_frame<const S: usize>(
    r: &mut RendererOf<S>,
    vram: &Vram,
    polys: &[Polygon],
    verts: &[Vertex],
    disp3dcnt: u32,
    swap_param: u32,
) {
    // PORT: dropped when defined(r3dprof)
    render_frame_body(r, vram, polys, verts, disp3dcnt, swap_param);
}

pub fn render_costs(
    r: &mut Renderer,
    vram: &Vram,
    polys: &[Polygon],
    verts: &[Vertex],
    disp3dcnt: u32,
    swap_param: u32,
) {
    for y in 0..H as usize {
        r.line_cost[y] = 0;
    }
    let wbuffer = (swap_param & 2) != 0;
    for p in polys {
        draw_polygon::<1, false>(r, vram, p, verts, disp3dcnt, wbuffer);
    }
    budget(r);
}

pub fn cost_bound(polys: &[Polygon], verts: &[Vertex]) -> [i32; H as usize] {
    let mut result = [0i32; H as usize];
    let mut d = [0i32; H as usize + 1];
    for p in polys {
        let n = p.count as isize;
        if n < 1 || n > 16 {
            continue;
        }
        let (mut x0, mut y0) = (i32::MAX, i32::MAX);
        let (mut x1, mut y1) = (i32::MIN, i32::MIN);
        for i in 0..n as usize {
            let v = &verts[p.first as usize + i];
            x0 = core::cmp::min(x0, v.sx);
            x1 = core::cmp::max(x1, v.sx);
            y0 = core::cmp::min(y0, v.sy);
            y1 = core::cmp::max(y1, v.sy);
        }
        let a = core::cmp::max(0, y0 as isize);
        let b = core::cmp::min(H, core::cmp::max(y1 as isize, y0 as isize + 1));
        if a >= b {
            continue;
        }
        let w = core::cmp::max(0, core::cmp::min(W, x1 as isize + 2) - core::cmp::max(0, x0 as isize - 1));
        let c = (RENDER_POLY_CYCLES + w / RENDER_DOTS_PER_CYCLE) as i32;
        d[a as usize] += c;
        d[b as usize] -= c;
    }
    let mut acc = 0i32;
    for y in 0..H as usize {
        acc += d[y];
        result[y] = acc;
    }
    result
}

pub fn costs_fit(r: &mut Renderer, polys: &[Polygon], verts: &[Vertex]) -> bool {
    r.line_cost = cost_bound(polys, verts);
    budget(r);
    r.rdlines == 46 && !r.underflow
}
