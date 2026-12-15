//! Port of src/dingbat/nds/gpu3d/geometry.nim.
//!
//! GBATEK "DS 3D Geometry Commands" through "DS 3D Tests". Fixed point as the
//! hardware has it: matrices 20.12, vertices 4.12, normals and light vectors
//! 1.9, texcoords 12.4. Vectors are rows multiplied on the right (v' = v * M),
//! so MTX_MULT sets C = M * C and ClipMatrix = Position * Projection.

use crate::nds::*;

pub const HD_SUB: i64 = 192;
pub const MAX_POLYS: usize = 2048;
pub const MAX_VERTS: usize = 6144;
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
    result.polys = Vec::with_capacity(MAX_POLYS);
    result.verts = Vec::with_capacity(MAX_VERTS);
    result
}

impl Geometry {
    pub fn reset_ram(&mut self) {
        self.polys.clear();
        self.verts.clear();
        self.hpos.clear();
        self.vram_count = 0;
    }
}

// ---------------------------------------------------------------------------
// Matrices

pub fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut result: Mat = [0; 16];
    for i in 0..4 {
        for j in 0..4 {
            let mut acc = 0i64;
            for k in 0..4 {
                acc += a[i * 4 + k] as i64 * b[k * 4 + j] as i64;
            }
            result[i * 4 + j] = lo32(acc >> 12);
        }
    }
    result
}

impl Geometry {
    #[inline]
    pub fn update_clip(&mut self) {
        self.clip = mul(&self.pos, &self.proj);
    }
}

pub fn load_param_mat(p: &[u32], kind: u8) -> Mat {
    let q = |i: usize| -> i32 { p[i] as i32 };
    let mut result: Mat = [0; 16];
    match kind {
        0x16 | 0x18 => {
            for i in 0..16 {
                result[i] = q(i);
            }
        }
        0x17 | 0x19 => {
            for r in 0..4 {
                for c in 0..3 {
                    result[r * 4 + c] = q(r * 3 + c);
                }
            }
            result[15] = ONE;
        }
        0x1A => {
            for r in 0..3 {
                for c in 0..3 {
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

impl Geometry {
    pub fn set_current(&mut self, m: Mat, multiply: bool, pos_only: bool) {
        macro_rules! apply {
            ($dst:expr) => {
                $dst = if multiply { mul(&m, &$dst) } else { m }
            };
        }
        match self.mode {
            0 => {
                apply!(self.proj);
                self.update_clip();
            }
            1 => {
                apply!(self.pos);
                self.update_clip();
            }
            2 => {
                apply!(self.pos);
                if !pos_only {
                    apply!(self.vec);
                }
                self.update_clip();
            }
            _ => apply!(self.tex),
        }
    }

    pub fn mtx_push(&mut self) {
        match self.mode {
            0 => {
                if self.proj_sp != 0 {
                    self.stack_error = true;
                }
                self.proj_stack = self.proj;
                self.proj_sp = (self.proj_sp + 1) & 1;
            }
            1 | 2 => {
                if self.pos_sp >= 31 {
                    self.stack_error = true;
                }
                self.pos_stack[self.pos_sp & 31] = self.pos;
                self.vec_stack[self.pos_sp & 31] = self.vec;
                self.pos_sp = (self.pos_sp + 1) & 63;
            }
            _ => {
                if self.tex_sp != 0 {
                    self.stack_error = true;
                }
                self.tex_stack = self.tex;
                self.tex_sp = (self.tex_sp + 1) & 1;
            }
        }
    }

    pub fn mtx_pop(&mut self, p: u32) {
        match self.mode {
            0 => {
                self.proj_sp = self.proj_sp.wrapping_sub(1) & 1;
                if self.proj_sp != 0 {
                    self.stack_error = true;
                }
                self.proj = self.proj_stack;
                self.update_clip();
            }
            1 | 2 => {
                let n = ((p << 26) as i32) >> 26;
                self.pos_sp = self.pos_sp.wrapping_sub(n as usize) & 63;
                if self.pos_sp >= 31 {
                    self.stack_error = true;
                }
                self.pos = self.pos_stack[self.pos_sp & 31];
                self.vec = self.vec_stack[self.pos_sp & 31];
                self.update_clip();
            }
            _ => {
                self.tex_sp = self.tex_sp.wrapping_sub(1) & 1;
                if self.tex_sp != 0 {
                    self.stack_error = true;
                }
                self.tex = self.tex_stack;
            }
        }
    }

    pub fn mtx_store(&mut self, p: u32) {
        match self.mode {
            0 => self.proj_stack = self.proj,
            1 | 2 => {
                let n = (p & 31) as usize;
                if n == 31 {
                    self.stack_error = true;
                }
                self.pos_stack[n] = self.pos;
                self.vec_stack[n] = self.vec;
            }
            _ => self.tex_stack = self.tex,
        }
    }

    pub fn mtx_restore(&mut self, p: u32) {
        match self.mode {
            0 => {
                self.proj = self.proj_stack;
                self.update_clip();
            }
            1 | 2 => {
                let n = (p & 31) as usize;
                if n == 31 {
                    self.stack_error = true;
                }
                self.pos = self.pos_stack[n];
                self.vec = self.vec_stack[n];
                self.update_clip();
            }
            _ => self.tex = self.tex_stack,
        }
    }

    pub fn ack_stack_error(&mut self) {
        self.stack_error = false;
        self.proj_sp = 0;
        self.tex_sp = 0;
    }
}

// ---------------------------------------------------------------------------
// Lighting (GBATEK "DS 3D Polygon Light Parameters", internal operation)

pub fn rgb5(v: u32, shift: u32) -> [i32; 3] {
    let c = v >> shift;
    [(c & 31) as i32, ((c >> 5) & 31) as i32, ((c >> 10) & 31) as i32]
}

impl Geometry {
    pub fn vec_mul3(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        let m = self.vec;
        let mut result = [0i32; 3];
        for c in 0..3 {
            result[c] = lo32((x as i64 * m[c] as i64 + y as i64 * m[4 + c] as i64 + z as i64 * m[8 + c] as i64) >> 12);
        }
        result
    }

    pub fn set_light_vector(&mut self, p: u32) {
        let i = (p >> 30) as usize;
        let l = self.vec_mul3(sext10(p) << 3, sext10(p >> 10) << 3, sext10(p >> 20) << 3);
        self.light_vec[i] = l;
        // Half vector: light + line of sight (0, 0, -1.0) (GBATEK), scaled to
        // unit length: the specular falloff is cos(2 * angle to it), far
        // sharper than GBATEK's square of the unnormalised dot product
        // (3d_probe_light_spec/_tab, docs/dev/oracles.md).
        let hx = l[0] as f64;
        let hy = l[1] as f64;
        let hz = (l[2] - ONE) as f64;
        let m = (hx * hx + hy * hy + hz * hz).sqrt();
        self.half_vec[i] = if m == 0.0 {
            [0i32, 0, 0]
        } else {
            [(hx / m * 4096.0) as i32, (hy / m * 4096.0) as i32, (hz / m * 4096.0) as i32]
        };
    }

    pub fn apply_normal(&mut self, p: u32) {
        let nx = sext10(p);
        let ny = sext10(p >> 10);
        let nz = sext10(p >> 20);
        // texcoord from the normal: (N, 1.0) * texture matrix, S, T as row 3
        // (GBATEK "DS 3D Texture Coordinates")
        if (self.teximage >> 30) == 2 {
            let m = self.tex;
            self.s = wrap16(
                ((nx as i64 * m[0] as i64 + ny as i64 * m[4] as i64 + nz as i64 * m[8] as i64) >> TEXGEN_NORMAL_SHIFT)
                    + self.s_in as i64,
            );
            self.t = wrap16(
                ((nx as i64 * m[1] as i64 + ny as i64 * m[5] as i64 + nz as i64 * m[9] as i64) >> TEXGEN_NORMAL_SHIFT)
                    + self.t_in as i64,
            );
        }
        let n = self.vec_mul3(nx << 3, ny << 3, nz << 3);
        // GBATEK's sum (emission + per light specular, diffuse, ambient) keeps
        // 17 fraction bits, truncated once at the end (3d_probe_light_sum; the
        // reference cores disagree, docs/dev/oracles.md)
        let mut col =
            [(self.emission[0] as i64) << 17, (self.emission[1] as i64) << 17, (self.emission[2] as i64) << 17];
        for i in 0..4usize {
            if (self.attr & (1u32 << i)) == 0 {
                continue;
            }
            let l = self.light_vec[i];
            let h = self.half_vec[i];
            // the diffuse level keeps 8 fraction bits (3d_probe_light; a 12-bit
            // level is one step brighter on 22 of 192)
            let dif = ((-((l[0] as i64 * n[0] as i64 + l[1] as i64 * n[1] as i64 + l[2] as i64 * n[2] as i64) >> 12))
                .clamp(0i64, ONE as i64)
                >> 4)
                << 4;
            let mut shi = (-((h[0] as i64 * n[0] as i64 + h[1] as i64 * n[1] as i64 + h[2] as i64 * n[2] as i64)
                >> 12))
                .clamp(0i64, ONE as i64);
            shi = core::cmp::max(0i64, ((2 * shi * shi) >> 12) - ONE as i64);
            // the level indexes the shininess table (7 bits); without the
            // table the entries count up linearly (GBATEK, SHININESS)
            let idx = core::cmp::min(127, (shi >> 5) as usize);
            shi = (if self.shine_table_on { self.shine[idx] as i64 } else { idx as i64 * 2 }) << 4;
            for c in 0..3 {
                let lc = self.light_col[i][c] as i64;
                col[c] += self.specular[c] as i64 * lc * shi;
                col[c] += self.diffuse[c] as i64 * lc * dif;
                col[c] += (self.ambient[c] as i64 * lc) << 12;
            }
        }
        for c in 0..3 {
            col[c] >>= 17;
        }
        self.cr = core::cmp::min(31i64, col[0]) as i32;
        self.cg = core::cmp::min(31i64, col[1]) as i32;
        self.cb = core::cmp::min(31i64, col[2]) as i32;
    }
}

// ---------------------------------------------------------------------------
// Clipping and the viewport transform

impl Vertex {
    #[inline(always)]
    pub fn plane_dist(&self, plane: usize) -> i64 {
        match plane {
            0 => self.w as i64 + self.x as i64,
            1 => self.w as i64 - self.x as i64,
            2 => self.w as i64 + self.y as i64,
            3 => self.w as i64 - self.y as i64,
            4 => self.w as i64 + self.z as i64,
            _ => self.w as i64 - self.z as i64,
        }
    }

    /// Computed from the inside vertex so shared edges clip alike. Coordinates
    /// and texcoords round down, colours (5-bit) up, and the new vertex lies
    /// exactly on the plane: a lerped x one unit inside +w lands a dot short of
    /// the screen edge (3d_probe_clip / _clip_persp / _clipq, 3d_vcolor,
    /// 3d_clip; docs/dev/oracles.md).
    pub fn intersect(&self, b: &Vertex, da: i64, db: i64, plane: usize) -> Vertex {
        let den = da - db;
        let lerp = |af: i32, bf: i32| -> i32 { lo32(af as i64 + floor_div((bf as i64 - af as i64) * da, den)) };
        let clerp = |af: i32, bf: i32| -> i32 { (af as i64 - floor_div(-(bf as i64 - af as i64) * da, den)) as i32 };
        let mut result = Vertex {
            x: lerp(self.x, b.x),
            y: lerp(self.y, b.y),
            z: lerp(self.z, b.z),
            w: lerp(self.w, b.w),
            r: clerp(self.r, b.r),
            g: clerp(self.g, b.g),
            b: clerp(self.b, b.b),
            s: lerp(self.s, b.s),
            t: lerp(self.t, b.t),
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
}

pub fn clip_polygon(src: &[Vertex], dst: &mut [Vertex; MAX_CLIP]) -> usize {
    if src.len() < MAX_CLIP - 1 {
        'inside: {
            for v in src {
                for plane in 0..6 {
                    if v.plane_dist(plane) < 0 {
                        break 'inside;
                    }
                }
            }
            for i in 0..src.len() {
                dst[i] = src[i].clone();
            }
            return src.len();
        }
    }
    let mut a: [Vertex; MAX_CLIP] = Default::default();
    let mut b: [Vertex; MAX_CLIP] = Default::default();
    let mut n = src.len();
    for i in 0..n {
        a[i] = src[i].clone();
    }
    // near/far, then y, then x: corner vertices come out as 3d_vcolor and
    // 3d_clip expect
    const ORDER: [usize; 6] = [4, 5, 2, 3, 0, 1];
    for plane in ORDER {
        let mut m = 0usize;
        for i in 0..n {
            let cur = a[i].clone();
            let nxt = a[(i + 1) % n].clone();
            let dc = cur.plane_dist(plane);
            let dn = nxt.plane_dist(plane);
            if dc >= 0 {
                b[m] = cur.clone();
                m += 1;
                if dn < 0 {
                    b[m] = cur.intersect(&nxt, dc, dn, plane);
                    m += 1;
                }
            } else if dn >= 0 {
                b[m] = nxt.intersect(&cur, dn, dc, plane);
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
    n
}

impl Geometry {
    /// screen = (c + w) * size / 2w + origin (GBATEK "Notes on VTX commands"),
    /// Y flipped to top-left. Z-buffer depth on CLEAR_DEPTH's scale: z / w as a
    /// truncated 14-bit quotient (-4000h..4000h near to far), moved so the far
    /// plane lands on 7FFFh, widened by 200h and clamped; 3d_probe_zmap{,_eq,
    /// _far,_near} pin the truncation, scale and both clamps (the reference
    /// cores sit one 200h step nearer, docs/dev/oracles.md).
    pub fn to_screen(&self, v: &mut Vertex) {
        let w = core::cmp::max(1i64, v.w as i64);
        let vw = (self.vp_x2 - self.vp_x1 + 1) as i64;
        let vh = (self.vp_y2 - self.vp_y1 + 1) as i64;
        v.sx = lo32((v.x as i64 + w) * vw / (2 * w) + self.vp_x1 as i64);
        v.sy = lo32((w - v.y as i64) * vh / (2 * w) + (191 - self.vp_y2) as i64);
        v.z24 = lo32(((((v.z as i64) << 14) / w + (0x7FFF - 0x4000)) * 0x200).clamp(0i64, 0xFF_FFFFi64));
    }

    pub fn hd_screen(&self, v: &Vertex) -> [i32; 2] {
        let w = core::cmp::max(1i64, v.w as i64);
        let vw = (self.vp_x2 - self.vp_x1 + 1) as i64;
        let vh = (self.vp_y2 - self.vp_y1 + 1) as i64;
        [
            lo32((v.x as i64 + w) * vw * HD_SUB / (2 * w) + self.vp_x1 as i64 * HD_SUB),
            lo32((w - v.y as i64) * vh * HD_SUB / (2 * w) + (191 - self.vp_y2) as i64 * HD_SUB),
        ]
    }

    // ---------------------------------------------------------------------------
    // Polygon assembly

    pub fn emit_polygon(&mut self, src: &[Vertex], in_strip: bool) {
        let attr = self.attr;
        // polygons crossing the far plane are hidden unless POLYGON_ATTR.12
        if (attr & 0x1000) == 0 {
            for v in src {
                if v.z > v.w {
                    self.strip_shared = false;
                    return;
                }
            }
        }
        let mut cv: [Vertex; MAX_CLIP] = Default::default();
        let n = clip_polygon(src, &mut cv);
        if n == 0 {
            self.strip_shared = false;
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
            self.to_screen(&mut cv[i]);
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
            self.strip_shared = false;
            return;
        }
        // 1-dot polygons: hidden when every vertex is beyond DISP_1DOT_DEPTH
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
                    if (core::cmp::max(0i32, cv[i].w) >> 9) as u32 <= self.one_dot_depth {
                        near = true;
                    }
                }
                if !near {
                    self.strip_shared = false;
                    return;
                }
            }
        }
        // unclipped strip polygons share their earlier vertices in Vertex RAM
        // (3d_status OVF, docs/nds/3d-timing.md "Limits")
        let new_verts: usize =
            if in_strip && self.strip_shared && !clipped { if self.prim == 2 { 1 } else { 2 } } else { n };
        if self.polys.len() >= MAX_POLYS || self.vram_count + new_verts > MAX_VERTS {
            self.overflow = true;
            return;
        }
        self.vram_count += new_verts;
        self.strip_shared = !clipped;
        let alpha = (attr >> 16) & 31;
        let fmt = (self.teximage >> 26) & 7;
        let mut p = Polygon {
            first: self.verts.len() as i32,
            count: n as i32,
            attr,
            tex: self.teximage,
            pltt: self.pltt_base,
            ymin,
            ymax,
            ..Default::default()
        };
        p.translucent = (1u32..=30u32).contains(&alpha) || fmt == 1 || fmt == 6;
        for i in 0..n {
            self.verts.push(cv[i].clone());
        }
        if self.hd_on && self.hpos.len() + n == self.verts.len() {
            for i in 0..n {
                let h = self.hd_screen(&cv[i]);
                self.hpos.push(h);
            }
        }
        self.polys.push(p);
    }

    pub fn add_vertex(&mut self, v: Vertex) {
        self.vbuf[self.nbuf] = v;
        self.nbuf += 1;
        // The polygon's vertices are copied out of vbuf before emit_polygon
        // (Nim passes a view of vbuf; emit_polygon does not touch vbuf).
        match self.prim {
            0 => {
                if self.nbuf == 3 {
                    let s = [self.vbuf[0].clone(), self.vbuf[1].clone(), self.vbuf[2].clone()];
                    self.emit_polygon(&s, false);
                    self.nbuf = 0;
                }
            }
            1 => {
                if self.nbuf == 4 {
                    let s = [self.vbuf[0].clone(), self.vbuf[1].clone(), self.vbuf[2].clone(), self.vbuf[3].clone()];
                    self.emit_polygon(&s, false);
                    self.nbuf = 0;
                }
            }
            2 => {
                if self.nbuf == 3 {
                    if self.strip_odd {
                        let s = [self.vbuf[1].clone(), self.vbuf[0].clone(), self.vbuf[2].clone()];
                        self.emit_polygon(&s, true);
                    } else {
                        let s = [self.vbuf[0].clone(), self.vbuf[1].clone(), self.vbuf[2].clone()];
                        self.emit_polygon(&s, true);
                    }
                    self.strip_odd = !self.strip_odd;
                    self.vbuf[0] = self.vbuf[1].clone();
                    self.vbuf[1] = self.vbuf[2].clone();
                    self.nbuf = 2;
                }
            }
            _ => {
                if self.nbuf == 4 {
                    let s = [self.vbuf[0].clone(), self.vbuf[1].clone(), self.vbuf[3].clone(), self.vbuf[2].clone()];
                    self.emit_polygon(&s, true);
                    self.vbuf[0] = self.vbuf[2].clone();
                    self.vbuf[1] = self.vbuf[3].clone();
                    self.nbuf = 2;
                }
            }
        }
    }

    pub fn transform(&self, x: i32, y: i32, z: i32) -> [i32; 4] {
        let m = self.clip;
        let mut result = [0i32; 4];
        for c in 0..4 {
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

    pub fn submit_vertex(&mut self) {
        if (self.teximage >> 30) == 3 {
            let m = self.tex;
            self.s = wrap16(
                ((self.vx as i64 * m[0] as i64 + self.vy as i64 * m[4] as i64 + self.vz as i64 * m[8] as i64)
                    >> TEXGEN_VERTEX_SHIFT)
                    + self.s_in as i64,
            );
            self.t = wrap16(
                ((self.vx as i64 * m[1] as i64 + self.vy as i64 * m[5] as i64 + self.vz as i64 * m[9] as i64)
                    >> TEXGEN_VERTEX_SHIFT)
                    + self.t_in as i64,
            );
        }
        let c = self.transform(self.vx, self.vy, self.vz);
        let v = Vertex {
            x: c[0],
            y: c[1],
            z: c[2],
            w: c[3],
            r: self.cr,
            g: self.cg,
            b: self.cb,
            s: self.s,
            t: self.t,
            ..Default::default()
        };
        self.add_vertex(v);
    }

    // ---------------------------------------------------------------------------
    // Tests

    pub fn box_test(&mut self, p: &[u32]) {
        let x = sext16(p[0]);
        let y = sext16(p[0] >> 16);
        let z = sext16(p[1]);
        let w = sext16(p[1] >> 16);
        let h = sext16(p[2]);
        let d = sext16(p[2] >> 16);
        let mut c: [Vertex; 8] = Default::default();
        for i in 0..8 {
            let t = self.transform(
                wrap16(x as i64 + (if (i & 1) != 0 { w } else { 0 }) as i64),
                wrap16(y as i64 + (if (i & 2) != 0 { h } else { 0 }) as i64),
                wrap16(z as i64 + (if (i & 4) != 0 { d } else { 0 }) as i64),
            );
            c[i] = Vertex { x: t[0], y: t[1], z: t[2], w: t[3], ..Default::default() };
        }
        const FACES: [[usize; 4]; 6] =
            [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]];
        self.box_result = false;
        let mut tmp: [Vertex; MAX_CLIP] = Default::default();
        for f in FACES {
            if clip_polygon(&[c[f[0]].clone(), c[f[1]].clone(), c[f[2]].clone(), c[f[3]].clone()], &mut tmp) > 0 {
                self.box_result = true;
                return;
            }
        }
    }

    // ---------------------------------------------------------------------------
    // Command execution

    pub fn execute(&mut self, cmd: u8, p: &[u32]) {
        match cmd {
            0x10 => self.mode = (p[0] & 3) as usize,
            0x11 => self.mtx_push(),
            0x12 => self.mtx_pop(p[0]),
            0x13 => self.mtx_store(p[0]),
            0x14 => self.mtx_restore(p[0]),
            0x15 => self.set_current(IDENTITY, false, false),
            0x16 | 0x17 => self.set_current(load_param_mat(p, cmd), false, false),
            0x18 | 0x19 | 0x1A | 0x1C => self.set_current(load_param_mat(p, cmd), true, false),
            0x1B => self.set_current(load_param_mat(p, cmd), true, true),
            0x20 => {
                let c = rgb5(p[0], 0);
                self.cr = c[0];
                self.cg = c[1];
                self.cb = c[2];
            }
            0x21 => self.apply_normal(p[0]),
            0x22 => {
                self.s_in = sext16(p[0]);
                self.t_in = sext16(p[0] >> 16);
                if (self.teximage >> 30) == 1 {
                    let m = self.tex;
                    self.s = wrap16(
                        (self.s_in as i64 * m[0] as i64 + self.t_in as i64 * m[4] as i64 + m[8] as i64 + m[12] as i64)
                            >> 12,
                    );
                    self.t = wrap16(
                        (self.s_in as i64 * m[1] as i64 + self.t_in as i64 * m[5] as i64 + m[9] as i64 + m[13] as i64)
                            >> 12,
                    );
                } else {
                    self.s = self.s_in;
                    self.t = self.t_in;
                }
            }
            0x23 => {
                self.vx = sext16(p[0]);
                self.vy = sext16(p[0] >> 16);
                self.vz = sext16(p[1]);
                self.submit_vertex();
            }
            0x24 => {
                self.vx = sext10(p[0]) << 6;
                self.vy = sext10(p[0] >> 10) << 6;
                self.vz = sext10(p[0] >> 20) << 6;
                self.submit_vertex();
            }
            0x25 => {
                self.vx = sext16(p[0]);
                self.vy = sext16(p[0] >> 16);
                self.submit_vertex();
            }
            0x26 => {
                self.vx = sext16(p[0]);
                self.vz = sext16(p[0] >> 16);
                self.submit_vertex();
            }
            0x27 => {
                self.vy = sext16(p[0]);
                self.vz = sext16(p[0] >> 16);
                self.submit_vertex();
            }
            0x28 => {
                self.vx = wrap16(self.vx as i64 + sext10(p[0]) as i64);
                self.vy = wrap16(self.vy as i64 + sext10(p[0] >> 10) as i64);
                self.vz = wrap16(self.vz as i64 + sext10(p[0] >> 20) as i64);
                self.submit_vertex();
            }
            0x29 => self.attr_next = p[0],
            0x2A => self.teximage = p[0],
            0x2B => self.pltt_base = p[0] & 0x1FFF,
            0x30 => {
                self.diffuse = rgb5(p[0], 0);
                self.ambient = rgb5(p[0], 16);
                if (p[0] & 0x8000) != 0 {
                    self.cr = self.diffuse[0];
                    self.cg = self.diffuse[1];
                    self.cb = self.diffuse[2];
                }
            }
            0x31 => {
                self.specular = rgb5(p[0], 0);
                self.emission = rgb5(p[0], 16);
                self.shine_table_on = (p[0] & 0x8000) != 0;
            }
            0x32 => self.set_light_vector(p[0]),
            0x33 => self.light_col[(p[0] >> 30) as usize] = rgb5(p[0], 0),
            0x34 => {
                for i in 0..32usize {
                    for b in 0..4usize {
                        self.shine[i * 4 + b] = ((p[i] >> (8 * b)) & 0xFF) as u8;
                    }
                }
            }
            0x40 => {
                self.attr = self.attr_next;
                self.prim = (p[0] & 3) as usize;
                self.nbuf = 0;
                self.strip_odd = false;
                self.strip_shared = false;
            }
            0x41 => {}
            0x60 => {
                self.vp_x1 = (p[0] & 0xFF) as i32;
                self.vp_y1 = ((p[0] >> 8) & 0xFF) as i32;
                self.vp_x2 = ((p[0] >> 16) & 0xFF) as i32;
                self.vp_y2 = (p[0] >> 24) as i32;
            }
            0x70 => self.box_test(p),
            0x71 => {
                self.vx = sext16(p[0]);
                self.vy = sext16(p[0] >> 16);
                self.vz = sext16(p[1]);
                self.pos_result = self.transform(self.vx, self.vy, self.vz);
            }
            0x72 => {
                let r = self.vec_mul3(sext10(p[0]) << 3, sext10(p[0] >> 10) << 3, sext10(p[0] >> 20) << 3);
                for i in 0..3 {
                    self.vec_result[i] = (((((r[i] as u32) << 19) as i32) >> 19) & 0xFFFF) as u16 as i16;
                }
            }
            _ => {}
        }
    }
}
