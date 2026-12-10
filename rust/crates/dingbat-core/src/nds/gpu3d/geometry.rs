//! Port of src/dingbat/nds/gpu3d/geometry.nim.
//!
//! PORT: the `{.push quirky.}` pragma is dropped (Rust has no error flag).

use crate::nds::*;

pub const HD_SUB: isize = 192;
pub const MAX_POLYS: isize = 2048;
pub const MAX_VERTS: isize = 6144;
pub const MAX_CLIP: usize = 16;
pub const ONE: i32 = 0x1000;
pub const IDENTITY: Mat = [ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE];

/// Parameter words per command ID, -1 = invalid (ignored, takes none).
pub const CMD_PARAMS: [i8; 256] = {
    let mut p = [-1i8; 256];
    p[0x00] = 0;
    const LIST: &[(usize, i8)] = &[
        (0x10, 1),
        (0x11, 0),
        (0x12, 1),
        (0x13, 1),
        (0x14, 1),
        (0x15, 0),
        (0x16, 16),
        (0x17, 12),
        (0x18, 16),
        (0x19, 12),
        (0x1A, 9),
        (0x1B, 3),
        (0x1C, 3),
        (0x20, 1),
        (0x21, 1),
        (0x22, 1),
        (0x23, 2),
        (0x24, 1),
        (0x25, 1),
        (0x26, 1),
        (0x27, 1),
        (0x28, 1),
        (0x29, 1),
        (0x2A, 1),
        (0x2B, 1),
        (0x30, 1),
        (0x31, 1),
        (0x32, 1),
        (0x33, 1),
        (0x34, 32),
        (0x40, 1),
        (0x41, 0),
        (0x50, 1),
        (0x60, 1),
        (0x70, 3),
        (0x71, 2),
        (0x72, 1),
    ];
    let mut k = 0;
    while k < LIST.len() {
        p[LIST[k].0] = LIST[k].1;
        k += 1;
    }
    p
};

#[inline(always)]
pub fn lo32(x: i64) -> i32 {
    ((x as u64) & 0xFFFF_FFFF) as u32 as i32
}
#[inline(always)]
pub fn sext16(x: u32) -> i32 {
    (x & 0xFFFF) as u16 as i16 as i32
}
#[inline(always)]
pub fn sext10(x: u32) -> i32 {
    (((x & 0x3FF) << 22) as i32) >> 22
}
#[inline(always)]
pub fn wrap16(x: i64) -> i32 {
    ((x as u64) & 0xFFFF) as u16 as i16 as i32
}
#[inline(always)]
pub fn expand6(c5: u32) -> i32 {
    (c5 * 2 + (c5 + 31) / 32) as i32
}

/// Nim std/math `floorDiv` on int64.
#[inline]
pub fn floor_div(x: i64, y: i64) -> i64 {
    let mut result = x / y;
    let r = x % y;
    if (r > 0 && y < 0) || (r < 0 && y > 0) {
        result -= 1;
    }
    result
}

pub fn new_geometry() -> Geometry {
    let mut result = Geometry {
        proj: IDENTITY,
        pos: IDENTITY,
        vec: IDENTITY,
        tex: IDENTITY,
        clip: IDENTITY,
        vp_x2: 255,
        vp_y2: 191,
        one_dot_depth: 0x7FFF,
        ..Default::default()
    };
    result.polys = Vec::with_capacity(MAX_POLYS as usize);
    result.verts = Vec::with_capacity(MAX_VERTS as usize);
    result
}

pub fn reset_ram(g: &mut Geometry) {
    g.polys.clear();
    g.verts.clear();
    g.hpos.clear();
    g.vram_count = 0;
}

// ---------------------------------------------------------------------------
// Matrices

pub fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut result: Mat = [0; 16];
    for i in 0..=3 {
        for j in 0..=3 {
            let mut acc = 0i64;
            for k in 0..=3 {
                acc += a[i * 4 + k] as i64 * b[k * 4 + j] as i64;
            }
            result[i * 4 + j] = lo32(acc >> 12);
        }
    }
    result
}

#[inline]
pub fn update_clip(g: &mut Geometry) {
    g.clip = mul(&g.pos, &g.proj);
}

pub fn load_param_mat(p: &[u32], kind: u8) -> Mat {
    let q = |i: usize| -> i32 { p[i] as i32 };
    let mut result: Mat = [0; 16];
    match kind {
        0x16 | 0x18 => {
            for i in 0..=15 {
                result[i] = q(i);
            }
        }
        0x17 | 0x19 => {
            for r in 0..=3 {
                for c in 0..=2 {
                    result[r * 4 + c] = q(r * 3 + c);
                }
            }
            result[15] = ONE;
        }
        0x1A => {
            for r in 0..=2 {
                for c in 0..=2 {
                    result[r * 4 + c] = q(r * 3 + c);
                }
            }
            result[15] = ONE;
        }
        0x1B => {
            result[0] = q(0);
            result[5] = q(1);
            result[10] = q(2);
            result[15] = ONE;
        }
        0x1C => {
            result = IDENTITY;
            result[12] = q(0);
            result[13] = q(1);
            result[14] = q(2);
        }
        _ => result = IDENTITY,
    }
    result
}

pub fn set_current(g: &mut Geometry, m: Mat, multiply: bool, pos_only: bool) {
    macro_rules! apply {
        ($dst:expr) => {
            $dst = if multiply { mul(&m, &$dst) } else { m }
        };
    }
    match g.mode {
        0 => {
            apply!(g.proj);
            update_clip(g);
        }
        1 => {
            apply!(g.pos);
            update_clip(g);
        }
        2 => {
            apply!(g.pos);
            if !pos_only {
                apply!(g.vec);
            }
            update_clip(g);
        }
        _ => apply!(g.tex),
    }
}

pub fn mtx_push(g: &mut Geometry) {
    match g.mode {
        0 => {
            if g.proj_sp != 0 {
                g.stack_error = true;
            }
            g.proj_stack = g.proj;
            g.proj_sp = (g.proj_sp + 1) & 1;
        }
        1 | 2 => {
            if g.pos_sp >= 31 {
                g.stack_error = true;
            }
            g.pos_stack[(g.pos_sp & 31) as usize] = g.pos;
            g.vec_stack[(g.pos_sp & 31) as usize] = g.vec;
            g.pos_sp = (g.pos_sp + 1) & 63;
        }
        _ => {
            if g.tex_sp != 0 {
                g.stack_error = true;
            }
            g.tex_stack = g.tex;
            g.tex_sp = (g.tex_sp + 1) & 1;
        }
    }
}

pub fn mtx_pop(g: &mut Geometry, p: u32) {
    match g.mode {
        0 => {
            g.proj_sp = (g.proj_sp - 1) & 1;
            if g.proj_sp != 0 {
                g.stack_error = true;
            }
            g.proj = g.proj_stack;
            update_clip(g);
        }
        1 | 2 => {
            let n = (((p << 26) as i32) >> 26) as isize;
            g.pos_sp = (g.pos_sp - n) & 63;
            if g.pos_sp >= 31 {
                g.stack_error = true;
            }
            g.pos = g.pos_stack[(g.pos_sp & 31) as usize];
            g.vec = g.vec_stack[(g.pos_sp & 31) as usize];
            update_clip(g);
        }
        _ => {
            g.tex_sp = (g.tex_sp - 1) & 1;
            if g.tex_sp != 0 {
                g.stack_error = true;
            }
            g.tex = g.tex_stack;
        }
    }
}

pub fn mtx_store(g: &mut Geometry, p: u32) {
    match g.mode {
        0 => g.proj_stack = g.proj,
        1 | 2 => {
            let n = (p & 31) as isize;
            if n == 31 {
                g.stack_error = true;
            }
            g.pos_stack[n as usize] = g.pos;
            g.vec_stack[n as usize] = g.vec;
        }
        _ => g.tex_stack = g.tex,
    }
}

pub fn mtx_restore(g: &mut Geometry, p: u32) {
    match g.mode {
        0 => {
            g.proj = g.proj_stack;
            update_clip(g);
        }
        1 | 2 => {
            let n = (p & 31) as isize;
            if n == 31 {
                g.stack_error = true;
            }
            g.pos = g.pos_stack[n as usize];
            g.vec = g.vec_stack[n as usize];
            update_clip(g);
        }
        _ => g.tex = g.tex_stack,
    }
}

pub fn ack_stack_error(g: &mut Geometry) {
    g.stack_error = false;
    g.proj_sp = 0;
    g.tex_sp = 0;
}

// ---------------------------------------------------------------------------
// Lighting

pub fn rgb5(v: u32, shift: isize) -> [i32; 3] {
    let c = v >> shift;
    [(c & 31) as i32, ((c >> 5) & 31) as i32, ((c >> 10) & 31) as i32]
}

pub fn vec_mul3(g: &Geometry, x: i32, y: i32, z: i32) -> [i32; 3] {
    let m = g.vec;
    let mut result = [0i32; 3];
    for c in 0..=2 {
        result[c] = lo32((x as i64 * m[c] as i64 + y as i64 * m[4 + c] as i64 + z as i64 * m[8 + c] as i64) >> 12);
    }
    result
}

pub fn set_light_vector(g: &mut Geometry, p: u32) {
    let i = (p >> 30) as usize;
    let l = vec_mul3(g, sext10(p) << 3, sext10(p >> 10) << 3, sext10(p >> 20) << 3);
    g.light_vec[i] = l;
    let hx = l[0] as f64;
    let hy = l[1] as f64;
    let hz = (l[2] - ONE) as f64;
    let m = (hx * hx + hy * hy + hz * hz).sqrt();
    g.half_vec[i] = if m == 0.0 {
        [0i32, 0, 0]
    } else {
        [(hx / m * 4096.0) as i32, (hy / m * 4096.0) as i32, (hz / m * 4096.0) as i32]
    };
}

pub fn apply_normal(g: &mut Geometry, p: u32) {
    let nx = sext10(p);
    let ny = sext10(p >> 10);
    let nz = sext10(p >> 20);
    if (g.teximage >> 30) == 2 {
        let m = g.tex;
        g.s = wrap16(
            ((nx as i64 * m[0] as i64 + ny as i64 * m[4] as i64 + nz as i64 * m[8] as i64) >> TEXGEN_NORMAL_SHIFT)
                + g.s_in as i64,
        );
        g.t = wrap16(
            ((nx as i64 * m[1] as i64 + ny as i64 * m[5] as i64 + nz as i64 * m[9] as i64) >> TEXGEN_NORMAL_SHIFT)
                + g.t_in as i64,
        );
    }
    let n = vec_mul3(g, nx << 3, ny << 3, nz << 3);
    let mut col = [(g.emission[0] as i64) << 17, (g.emission[1] as i64) << 17, (g.emission[2] as i64) << 17];
    for i in 0..=3usize {
        if (g.attr & (1u32 << i)) == 0 {
            continue;
        }
        let l = g.light_vec[i];
        let h = g.half_vec[i];
        let dif = ((-((l[0] as i64 * n[0] as i64 + l[1] as i64 * n[1] as i64 + l[2] as i64 * n[2] as i64) >> 12))
            .clamp(0i64, ONE as i64)
            >> 4)
            << 4;
        let mut shi = (-((h[0] as i64 * n[0] as i64 + h[1] as i64 * n[1] as i64 + h[2] as i64 * n[2] as i64) >> 12))
            .clamp(0i64, ONE as i64);
        shi = core::cmp::max(0i64, ((2 * shi * shi) >> 12) - ONE as i64);
        let idx = core::cmp::min(127, (shi >> 5) as isize);
        shi = (if g.shine_table_on { g.shine[idx as usize] as i64 } else { idx as i64 * 2 }) << 4;
        for c in 0..=2 {
            let lc = g.light_col[i][c] as i64;
            col[c] += g.specular[c] as i64 * lc * shi;
            col[c] += g.diffuse[c] as i64 * lc * dif;
            col[c] += (g.ambient[c] as i64 * lc) << 12;
        }
    }
    for c in 0..=2 {
        col[c] = col[c] >> 17;
    }
    g.cr = core::cmp::min(31i64, col[0]) as i32;
    g.cg = core::cmp::min(31i64, col[1]) as i32;
    g.cb = core::cmp::min(31i64, col[2]) as i32;
}

// ---------------------------------------------------------------------------
// Clipping and the viewport transform

#[inline(always)]
pub fn plane_dist(v: &Vertex, plane: isize) -> i64 {
    match plane {
        0 => v.w as i64 + v.x as i64,
        1 => v.w as i64 - v.x as i64,
        2 => v.w as i64 + v.y as i64,
        3 => v.w as i64 - v.y as i64,
        4 => v.w as i64 + v.z as i64,
        _ => v.w as i64 - v.z as i64,
    }
}

pub fn intersect(a: &Vertex, b: &Vertex, da: i64, db: i64, plane: isize) -> Vertex {
    let den = da - db;
    let lerp = |af: i32, bf: i32| -> i32 { lo32(af as i64 + floor_div((bf as i64 - af as i64) * da, den)) };
    let clerp = |af: i32, bf: i32| -> i32 { (af as i64 - floor_div(-(bf as i64 - af as i64) * da, den)) as i32 };
    let mut result = Vertex {
        x: lerp(a.x, b.x),
        y: lerp(a.y, b.y),
        z: lerp(a.z, b.z),
        w: lerp(a.w, b.w),
        r: clerp(a.r, b.r),
        g: clerp(a.g, b.g),
        b: clerp(a.b, b.b),
        s: lerp(a.s, b.s),
        t: lerp(a.t, b.t),
        ..Default::default()
    };
    match plane {
        0 => result.x = -result.w,
        1 => result.x = result.w,
        2 => result.y = -result.w,
        3 => result.y = result.w,
        4 => result.z = -result.w,
        _ => result.z = result.w,
    }
    result
}

pub fn clip_polygon(src: &[Vertex], dst: &mut [Vertex; MAX_CLIP]) -> isize {
    if src.len() < MAX_CLIP - 1 {
        'inside: {
            for v in src {
                for plane in 0..=5 {
                    if plane_dist(v, plane) < 0 {
                        break 'inside;
                    }
                }
            }
            for i in 0..src.len() {
                dst[i] = src[i].clone();
            }
            return src.len() as isize;
        }
    }
    let mut a: [Vertex; MAX_CLIP] = Default::default();
    let mut b: [Vertex; MAX_CLIP] = Default::default();
    let mut n = src.len();
    for i in 0..n {
        a[i] = src[i].clone();
    }
    const ORDER: [isize; 6] = [4, 5, 2, 3, 0, 1];
    for plane in ORDER {
        let mut m = 0usize;
        for i in 0..n {
            let cur = a[i].clone();
            let nxt = a[(i + 1) % n].clone();
            let dc = plane_dist(&cur, plane);
            let dn = plane_dist(&nxt, plane);
            if dc >= 0 {
                b[m] = cur.clone();
                m += 1;
                if dn < 0 {
                    b[m] = intersect(&cur, &nxt, dc, dn, plane);
                    m += 1;
                }
            } else if dn >= 0 {
                b[m] = intersect(&nxt, &cur, dn, dc, plane);
                m += 1;
            }
            if m >= MAX_CLIP - 1 {
                break;
            }
        }
        n = m;
        a = b.clone();
        if n == 0 {
            return 0;
        }
    }
    for i in 0..n {
        dst[i] = a[i].clone();
    }
    n as isize
}

pub fn to_screen(g: &Geometry, v: &mut Vertex) {
    let w = core::cmp::max(1i64, v.w as i64);
    let vw = (g.vp_x2 - g.vp_x1 + 1) as i64;
    let vh = (g.vp_y2 - g.vp_y1 + 1) as i64;
    v.sx = lo32((v.x as i64 + w) * vw / (2 * w) + g.vp_x1 as i64);
    v.sy = lo32((w - v.y as i64) * vh / (2 * w) + (191 - g.vp_y2) as i64);
    v.z24 = lo32(((((v.z as i64) << 14) / w + (0x7FFF - 0x4000)) * 0x200).clamp(0i64, 0xFF_FFFFi64));
}

pub fn hd_screen(g: &Geometry, v: &Vertex) -> [i32; 2] {
    let w = core::cmp::max(1i64, v.w as i64);
    let vw = (g.vp_x2 - g.vp_x1 + 1) as i64;
    let vh = (g.vp_y2 - g.vp_y1 + 1) as i64;
    [
        lo32((v.x as i64 + w) * vw * HD_SUB as i64 / (2 * w) + g.vp_x1 as i64 * HD_SUB as i64),
        lo32((w - v.y as i64) * vh * HD_SUB as i64 / (2 * w) + (191 - g.vp_y2) as i64 * HD_SUB as i64),
    ]
}

// ---------------------------------------------------------------------------
// Polygon assembly

pub fn emit_polygon(g: &mut Geometry, src: &[Vertex], in_strip: bool) {
    let attr = g.attr;
    if (attr & 0x1000) == 0 {
        for v in src {
            if v.z > v.w {
                g.strip_shared = false;
                return;
            }
        }
    }
    let mut cv: [Vertex; MAX_CLIP] = Default::default();
    let n = clip_polygon(src, &mut cv) as usize;
    if n == 0 {
        g.strip_shared = false;
        return;
    }
    let mut clipped = n != src.len();
    if !clipped {
        for i in 0..n {
            if cv[i].x != src[i].x || cv[i].y != src[i].y || cv[i].z != src[i].z {
                clipped = true;
            }
        }
    }
    let mut ymin = i32::MAX;
    let mut ymax = i32::MIN;
    for i in 0..n {
        to_screen(g, &mut cv[i]);
        ymin = core::cmp::min(ymin, cv[i].sy);
        ymax = core::cmp::max(ymax, cv[i].sy);
    }
    let mut area = 0i64;
    for i in 0..n {
        let a = &cv[i];
        let b = &cv[(i + 1) % n];
        area += a.sx as i64 * (-b.sy) as i64 - b.sx as i64 * (-a.sy) as i64;
    }
    if (area > 0 && (attr & 0x80) == 0) || (area < 0 && (attr & 0x40) == 0) {
        g.strip_shared = false;
        return;
    }
    if (attr & 0x2000) == 0 {
        let mut dot = true;
        for i in 1..n {
            if cv[i].sx != cv[0].sx || cv[i].sy != cv[0].sy {
                dot = false;
            }
        }
        if dot {
            let mut near = false;
            for i in 0..n {
                if (core::cmp::max(0i32, cv[i].w) >> 9) as u32 <= g.one_dot_depth {
                    near = true;
                }
            }
            if !near {
                g.strip_shared = false;
                return;
            }
        }
    }
    let new_verts: isize =
        if in_strip && g.strip_shared && !clipped { if g.prim == 2 { 1 } else { 2 } } else { n as isize };
    if g.polys.len() as isize >= MAX_POLYS || g.vram_count + new_verts > MAX_VERTS {
        g.overflow = true;
        return;
    }
    g.vram_count += new_verts;
    g.strip_shared = !clipped;
    let alpha = (attr >> 16) & 31;
    let fmt = (g.teximage >> 26) & 7;
    let mut p = Polygon {
        first: g.verts.len() as i32,
        count: n as i32,
        attr,
        tex: g.teximage,
        pltt: g.pltt_base,
        ymin,
        ymax,
        ..Default::default()
    };
    p.translucent = (1u32..=30u32).contains(&alpha) || fmt == 1 || fmt == 6;
    for i in 0..n {
        g.verts.push(cv[i].clone());
    }
    if g.hd_on && g.hpos.len() as isize == g.verts.len() as isize - n as isize {
        for i in 0..n {
            let h = hd_screen(g, &cv[i]);
            g.hpos.push(h);
        }
    }
    g.polys.push(p);
}

pub fn add_vertex(g: &mut Geometry, v: Vertex) {
    g.vbuf[g.nbuf as usize] = v;
    g.nbuf += 1;
    // PORT: the polygon's vertices are copied out of vbuf before emit_polygon
    // (Nim passes a view of vbuf; emit_polygon does not touch vbuf).
    match g.prim {
        0 => {
            if g.nbuf == 3 {
                let s = [g.vbuf[0].clone(), g.vbuf[1].clone(), g.vbuf[2].clone()];
                emit_polygon(g, &s, false);
                g.nbuf = 0;
            }
        }
        1 => {
            if g.nbuf == 4 {
                let s = [g.vbuf[0].clone(), g.vbuf[1].clone(), g.vbuf[2].clone(), g.vbuf[3].clone()];
                emit_polygon(g, &s, false);
                g.nbuf = 0;
            }
        }
        2 => {
            if g.nbuf == 3 {
                if g.strip_odd {
                    let s = [g.vbuf[1].clone(), g.vbuf[0].clone(), g.vbuf[2].clone()];
                    emit_polygon(g, &s, true);
                } else {
                    let s = [g.vbuf[0].clone(), g.vbuf[1].clone(), g.vbuf[2].clone()];
                    emit_polygon(g, &s, true);
                }
                g.strip_odd = !g.strip_odd;
                g.vbuf[0] = g.vbuf[1].clone();
                g.vbuf[1] = g.vbuf[2].clone();
                g.nbuf = 2;
            }
        }
        _ => {
            if g.nbuf == 4 {
                let s = [g.vbuf[0].clone(), g.vbuf[1].clone(), g.vbuf[3].clone(), g.vbuf[2].clone()];
                emit_polygon(g, &s, true);
                g.vbuf[0] = g.vbuf[2].clone();
                g.vbuf[1] = g.vbuf[3].clone();
                g.nbuf = 2;
            }
        }
    }
}

pub fn transform(g: &Geometry, x: i32, y: i32, z: i32) -> [i32; 4] {
    let m = g.clip;
    let mut result = [0i32; 4];
    for c in 0..=3 {
        result[c] = lo32(
            (x as i64 * m[c] as i64
                + y as i64 * m[4 + c] as i64
                + z as i64 * m[8 + c] as i64
                + ONE as i64 * m[12 + c] as i64)
                >> 12,
        );
    }
    result
}

pub fn submit_vertex(g: &mut Geometry) {
    if (g.teximage >> 30) == 3 {
        let m = g.tex;
        g.s = wrap16(
            ((g.vx as i64 * m[0] as i64 + g.vy as i64 * m[4] as i64 + g.vz as i64 * m[8] as i64)
                >> TEXGEN_VERTEX_SHIFT)
                + g.s_in as i64,
        );
        g.t = wrap16(
            ((g.vx as i64 * m[1] as i64 + g.vy as i64 * m[5] as i64 + g.vz as i64 * m[9] as i64)
                >> TEXGEN_VERTEX_SHIFT)
                + g.t_in as i64,
        );
    }
    let c = transform(g, g.vx, g.vy, g.vz);
    let v =
        Vertex { x: c[0], y: c[1], z: c[2], w: c[3], r: g.cr, g: g.cg, b: g.cb, s: g.s, t: g.t, ..Default::default() };
    add_vertex(g, v);
}

// ---------------------------------------------------------------------------
// Tests

pub fn box_test(g: &mut Geometry, p: &[u32]) {
    let x = sext16(p[0]);
    let y = sext16(p[0] >> 16);
    let z = sext16(p[1]);
    let w = sext16(p[1] >> 16);
    let h = sext16(p[2]);
    let d = sext16(p[2] >> 16);
    let mut c: [Vertex; 8] = Default::default();
    for i in 0..=7 {
        let t = transform(
            g,
            wrap16(x as i64 + (if (i & 1) != 0 { w } else { 0 }) as i64),
            wrap16(y as i64 + (if (i & 2) != 0 { h } else { 0 }) as i64),
            wrap16(z as i64 + (if (i & 4) != 0 { d } else { 0 }) as i64),
        );
        c[i] = Vertex { x: t[0], y: t[1], z: t[2], w: t[3], ..Default::default() };
    }
    const FACES: [[usize; 4]; 6] = [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]];
    g.box_result = false;
    let mut tmp: [Vertex; MAX_CLIP] = Default::default();
    for f in FACES {
        if clip_polygon(&[c[f[0]].clone(), c[f[1]].clone(), c[f[2]].clone(), c[f[3]].clone()], &mut tmp) > 0 {
            g.box_result = true;
            return;
        }
    }
}

// ---------------------------------------------------------------------------
// Command execution

pub fn execute(g: &mut Geometry, cmd: u8, p: &[u32]) {
    match cmd {
        0x10 => g.mode = (p[0] & 3) as isize,
        0x11 => mtx_push(g),
        0x12 => mtx_pop(g, p[0]),
        0x13 => mtx_store(g, p[0]),
        0x14 => mtx_restore(g, p[0]),
        0x15 => set_current(g, IDENTITY, false, false),
        0x16 | 0x17 => set_current(g, load_param_mat(p, cmd), false, false),
        0x18 | 0x19 | 0x1A | 0x1C => set_current(g, load_param_mat(p, cmd), true, false),
        0x1B => set_current(g, load_param_mat(p, cmd), true, true),
        0x20 => {
            let c = rgb5(p[0], 0);
            g.cr = c[0];
            g.cg = c[1];
            g.cb = c[2];
        }
        0x21 => apply_normal(g, p[0]),
        0x22 => {
            g.s_in = sext16(p[0]);
            g.t_in = sext16(p[0] >> 16);
            if (g.teximage >> 30) == 1 {
                let m = g.tex;
                g.s = wrap16(
                    (g.s_in as i64 * m[0] as i64 + g.t_in as i64 * m[4] as i64 + m[8] as i64 + m[12] as i64) >> 12,
                );
                g.t = wrap16(
                    (g.s_in as i64 * m[1] as i64 + g.t_in as i64 * m[5] as i64 + m[9] as i64 + m[13] as i64) >> 12,
                );
            } else {
                g.s = g.s_in;
                g.t = g.t_in;
            }
        }
        0x23 => {
            g.vx = sext16(p[0]);
            g.vy = sext16(p[0] >> 16);
            g.vz = sext16(p[1]);
            submit_vertex(g);
        }
        0x24 => {
            g.vx = sext10(p[0]) << 6;
            g.vy = sext10(p[0] >> 10) << 6;
            g.vz = sext10(p[0] >> 20) << 6;
            submit_vertex(g);
        }
        0x25 => {
            g.vx = sext16(p[0]);
            g.vy = sext16(p[0] >> 16);
            submit_vertex(g);
        }
        0x26 => {
            g.vx = sext16(p[0]);
            g.vz = sext16(p[0] >> 16);
            submit_vertex(g);
        }
        0x27 => {
            g.vy = sext16(p[0]);
            g.vz = sext16(p[0] >> 16);
            submit_vertex(g);
        }
        0x28 => {
            g.vx = wrap16(g.vx as i64 + sext10(p[0]) as i64);
            g.vy = wrap16(g.vy as i64 + sext10(p[0] >> 10) as i64);
            g.vz = wrap16(g.vz as i64 + sext10(p[0] >> 20) as i64);
            submit_vertex(g);
        }
        0x29 => g.attr_next = p[0],
        0x2A => g.teximage = p[0],
        0x2B => g.pltt_base = p[0] & 0x1FFF,
        0x30 => {
            g.diffuse = rgb5(p[0], 0);
            g.ambient = rgb5(p[0], 16);
            if (p[0] & 0x8000) != 0 {
                g.cr = g.diffuse[0];
                g.cg = g.diffuse[1];
                g.cb = g.diffuse[2];
            }
        }
        0x31 => {
            g.specular = rgb5(p[0], 0);
            g.emission = rgb5(p[0], 16);
            g.shine_table_on = (p[0] & 0x8000) != 0;
        }
        0x32 => set_light_vector(g, p[0]),
        0x33 => g.light_col[(p[0] >> 30) as usize] = rgb5(p[0], 0),
        0x34 => {
            for i in 0..=31usize {
                for b in 0..=3usize {
                    g.shine[i * 4 + b] = ((p[i] >> (8 * b)) & 0xFF) as u8;
                }
            }
        }
        0x40 => {
            g.attr = g.attr_next;
            g.prim = (p[0] & 3) as isize;
            g.nbuf = 0;
            g.strip_odd = false;
            g.strip_shared = false;
        }
        0x41 => {}
        0x60 => {
            g.vp_x1 = (p[0] & 0xFF) as i32;
            g.vp_y1 = ((p[0] >> 8) & 0xFF) as i32;
            g.vp_x2 = ((p[0] >> 16) & 0xFF) as i32;
            g.vp_y2 = (p[0] >> 24) as i32;
        }
        0x70 => box_test(g, p),
        0x71 => {
            g.vx = sext16(p[0]);
            g.vy = sext16(p[0] >> 16);
            g.vz = sext16(p[1]);
            g.pos_result = transform(g, g.vx, g.vy, g.vz);
        }
        0x72 => {
            let r = vec_mul3(g, sext10(p[0]) << 3, sext10(p[0] >> 10) << 3, sext10(p[0] >> 20) << 3);
            for i in 0..=2 {
                g.vec_result[i] = (((((r[i] as u32) << 19) as i32) >> 19) & 0xFFFF) as u16 as i16;
            }
        }
        _ => {}
    }
}
