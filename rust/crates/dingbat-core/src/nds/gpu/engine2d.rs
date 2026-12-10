//! Port of src/dingbat/nds/gpu/engine2d.nim.
//!
//! PORT: Nim's `vram`, `palette`, `oam` cursors are parameters (`palette:
//! &[u16]`, `oam`: this engine's 512 entries of Gpu.palette / Gpu.oam);
//! `line3d` is a selector (`Line3d`, `l3None` = nil) and a proc that reads
//! the line takes it as `line3d: &[u32; 256]` (the caller resolves it).
//! Region views read through `vram::rd*(&w, vram, &mut e.touch, ..)`.

use crate::nds::*;

pub const BG_LAYER_MASK: u32 = 0x1F00;
pub const OBJ_SEMI: u8 = 0x10;
pub const OBJ_BITMAP: u8 = 0x20;
pub const OBJ_WINDOW: u8 = 0x40;
pub const LAYER_OBJ: isize = 4;
pub const LAYER_BD: isize = 5;
pub const OPAQUE: u16 = 0x8000;

pub const OBJ_SIZES: [[(isize, isize); 4]; 3] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
];

pub const bkNone: isize = 0;
pub const bkText: isize = 1;
pub const bkAffine: isize = 2;
pub const bkExt: isize = 3;
pub const bkLarge: isize = 4;
pub const BG23_KIND: [(isize, isize); 8] = [
    (bkText, bkText),
    (bkText, bkAffine),
    (bkAffine, bkAffine),
    (bkText, bkExt),
    (bkAffine, bkExt),
    (bkExt, bkExt),
    (bkLarge, bkNone),
    (bkNone, bkNone),
];

pub fn new_engine2d(id: EngineId) -> Engine2D {
    Engine2D { id, ..Default::default() }
}

impl Engine2D {
    pub fn display_mode(&self) -> u32 {
        (self.dispcnt >> 16) & 3
    }
    pub fn bg_mode(&self) -> u32 {
        self.dispcnt & 7
    }
    #[inline]
    pub fn bg0_is_3d(&self) -> bool {
        self.id == engA && ((self.dispcnt & 8) != 0 || self.bg_mode() == 6)
    }

    #[inline(always)]
    pub fn bg_region(&self) -> VramRegion {
        if self.id == engA { vrABg } else { vrBBg }
    }
    #[inline(always)]
    pub fn obj_region(&self) -> VramRegion {
        if self.id == engA { vrAObj } else { vrBObj }
    }
    #[inline(always)]
    pub fn bg_ext_region(&self) -> VramRegion {
        if self.id == engA { vrABgExtPal } else { vrBBgExtPal }
    }
    #[inline(always)]
    pub fn obj_ext_region(&self) -> VramRegion {
        if self.id == engA { vrAObjExtPal } else { vrBObjExtPal }
    }

    // ---------------------------------------------------------------------------
    // Register file (offset = address - engine base, 0x00..0x6F)

    pub fn read_reg(&self, offset: u32) -> u32 {
        match offset {
            0x00 => self.dispcnt,
            0x08 => (self.bgcnt[0] as u32) | ((self.bgcnt[1] as u32) << 16),
            0x0C => (self.bgcnt[2] as u32) | ((self.bgcnt[3] as u32) << 16),
            0x48 => (self.winin as u32) | ((self.winout as u32) << 16),
            0x50 => (self.bldcnt as u32) | ((self.bldalpha as u32) << 16),
            0x64 => {
                if self.id == engA {
                    self.dispcapcnt
                } else {
                    0
                }
            }
            0x6C => self.master_bright as u32,
            _ => 0,
        }
    }
}

#[inline]
pub fn merge16(old: u16, v: u32, mask: u32, shift: isize) -> u16 {
    let m = ((mask >> shift) & 0xFFFF) as u16;
    (old & !m) | ((((v >> shift) & 0xFFFF) as u16) & m)
}

impl Engine2D {
    pub fn mmem_push(&mut self, v: u32) {
        if self.mmem_n > (MMEM_FIFO_WORDS * 2 - 2) as isize {
            return;
        }
        for p in [(v & 0xFFFF) as u16, (v >> 16) as u16] {
            self.mmem_fifo[((self.mmem_rd + self.mmem_n) % (MMEM_FIFO_WORDS as isize * 2)) as usize] = p;
            self.mmem_n += 1;
        }
    }

    #[inline]
    pub fn mmem_room(&self) -> bool {
        self.mmem_n <= (MMEM_FIFO_WORDS * 2 - 8) as isize
    }

    pub fn mmem_take(&mut self, x0: isize) {
        for x in x0..x0 + 8 {
            if self.mmem_n > 0 {
                self.mmem_last = self.mmem_fifo[self.mmem_rd as usize];
                self.mmem_rd = (self.mmem_rd + 1) % (MMEM_FIFO_WORDS as isize * 2);
                self.mmem_n -= 1;
            }
            self.mmem_line[x as usize] = self.mmem_last;
        }
    }

    pub fn write_reg(&mut self, offset: u32, v: u32, mask: u32) {
        match offset {
            0x00 => {
                let mut m = mask;
                if self.id == engB {
                    m = m & 0xC0B1_FFF7u32; // no 3D, capture, VRAM display bits
                }
                self.dispcnt = (self.dispcnt & !m) | (v & m);
            }
            0x08 => {
                self.bgcnt[0] = merge16(self.bgcnt[0], v, mask, 0);
                self.bgcnt[1] = merge16(self.bgcnt[1], v, mask, 16);
            }
            0x0C => {
                self.bgcnt[2] = merge16(self.bgcnt[2], v, mask, 0);
                self.bgcnt[3] = merge16(self.bgcnt[3], v, mask, 16);
            }
            0x10 | 0x14 | 0x18 | 0x1C => {
                let i = ((offset - 0x10) >> 2) as usize;
                self.bghofs[i] = merge16(self.bghofs[i], v, mask, 0) & 0x1FF;
                self.bgvofs[i] = merge16(self.bgvofs[i], v, mask, 16) & 0x1FF;
            }
            0x20 | 0x30 => {
                let i = ((offset - 0x20) >> 4) as usize;
                self.bgpa[i] = merge16(self.bgpa[i] as u16, v, mask, 0) as i16;
                self.bgpb[i] = merge16(self.bgpb[i] as u16, v, mask, 16) as i16;
            }
            0x24 | 0x34 => {
                let i = ((offset - 0x24) >> 4) as usize;
                self.bgpc[i] = merge16(self.bgpc[i] as u16, v, mask, 0) as i16;
                self.bgpd[i] = merge16(self.bgpd[i] as u16, v, mask, 16) as i16;
            }
            0x28 | 0x2C | 0x38 | 0x3C => {
                // A write reloads the internal reference point (as on the GBA)
                let i = ((offset - 0x28) >> 4) as usize;
                let isy = (offset & 4) != 0;
                let mut cur = (if isy { self.bgy_latch[i] } else { self.bgx_latch[i] }) as u32;
                cur = (cur & !mask) | (v & mask);
                let val = ((cur << 4) as i32) >> 4; // 28-bit signed
                if isy {
                    self.bgy[i] = val;
                    self.bgy_latch[i] = val;
                } else {
                    self.bgx[i] = val;
                    self.bgx_latch[i] = val;
                }
            }
            0x40 => {
                self.winh[0] = merge16(self.winh[0], v, mask, 0);
                self.winh[1] = merge16(self.winh[1], v, mask, 16);
            }
            0x44 => {
                self.winv[0] = merge16(self.winv[0], v, mask, 0);
                self.winv[1] = merge16(self.winv[1], v, mask, 16);
            }
            0x48 => {
                self.winin = merge16(self.winin, v, mask, 0) & 0x3F3F;
                self.winout = merge16(self.winout, v, mask, 16) & 0x3F3F;
            }
            0x4C => self.mosaic = merge16(self.mosaic, v, mask, 0),
            0x50 => {
                self.bldcnt = merge16(self.bldcnt, v, mask, 0) & 0x3FFF;
                self.bldalpha = merge16(self.bldalpha, v, mask, 16) & 0x1F1F;
            }
            0x54 => self.bldy = merge16(self.bldy, v, mask, 0) & 0x1F,
            0x64 => {
                if self.id == engA {
                    self.dispcapcnt = (self.dispcapcnt & !mask) | (v & mask & 0xEF3F_1F1Fu32);
                }
            }
            0x68 => {
                if self.id == engA && mask == 0xFFFF_FFFFu32 {
                    self.mmem_push(v);
                }
            }
            0x6C => self.master_bright = merge16(self.master_bright, v, mask, 0) & 0xC01F,
            _ => {}
        }
    }

    // PORT: Nim turns bound checks off from here on (`nds_render_checks`); Rust
    // keeps its checks.

    // ---------------------------------------------------------------------------
    // Line latches (every line, V-blank included)

    pub fn start_line(&mut self, vcount: isize) {
        let v = (vcount & 0xFF) as u16;
        for i in 0..=1 {
            if v == (self.winv[i] >> 8) {
                self.win_inside[i] = true;
            }
            if v == (self.winv[i] & 0xFF) {
                self.win_inside[i] = false;
            }
        }
        if vcount == 192 {
            self.bgx = self.bgx_latch;
            self.bgy = self.bgy_latch;
        }
    }
}

// ---------------------------------------------------------------------------
// Colour helpers (5-bit channels)

#[inline(always)]
pub fn ch_r(c: u32) -> u32 {
    c & 0x1F
}
#[inline(always)]
pub fn ch_g(c: u32) -> u32 {
    (c >> 5) & 0x1F
}
#[inline(always)]
pub fn ch_b(c: u32) -> u32 {
    (c >> 10) & 0x1F
}

/// Channel i (0 R, 1 G, 2 B) of a 15-bit colour plus its low bits, 0..63.
#[inline(always)]
pub fn ch6(c: u16, lo: u8, i: u32) -> u32 {
    ((((c as u32) >> (5 * i)) & 0x1F) << 1) | (((lo as u32) >> i) & 1)
}

#[inline]
pub fn pack6(r: u32, g: u32, b: u32, lo: &mut u8) -> u16 {
    *lo = ((r & 1) | ((g & 1) << 1) | ((b & 1) << 2)) as u8;
    ((r >> 1) | ((g >> 1) << 5) | ((b >> 1) << 10)) as u16
}

#[inline]
pub fn blend_alpha(a: u16, la: u8, b: u16, lb: u8, eva: u32, evb: u32, lo: &mut u8) -> u16 {
    let mix = |i: u32| -> u32 { core::cmp::min(63u32, (ch6(a, la, i) * eva + ch6(b, lb, i) * evb + 8) >> 4) };
    pack6(mix(0), mix(1), mix(2), lo)
}

#[inline]
pub fn brighten(a: u16, la: u8, evy: u32, lo: &mut u8) -> u16 {
    let up = |i: u32| -> u32 {
        let x = ch6(a, la, i);
        x + (((63 - x) * evy + 8) >> 4)
    };
    pack6(up(0), up(1), up(2), lo)
}

#[inline]
pub fn darken(a: u16, la: u8, evy: u32, lo: &mut u8) -> u16 {
    let down = |i: u32| -> u32 { (ch6(a, la, i) * (16 - evy) + 8) >> 4 };
    pack6(down(0), down(1), down(2), lo)
}

/// The low bit of a 3D pixel's 6-bit channels, as `lsb` holds them.
#[inline(always)]
pub fn lsb3d(p: u32) -> u8 {
    ((p & 1) | ((p >> 7) & 2) | ((p >> 14) & 4)) as u8
}

#[inline]
pub fn blend_3d(p: u32, below: u16, lb: u8, lo: &mut u8) -> u16 {
    let a = gpu3d::alpha5(p);
    let mix = |i: u32| -> u32 { (((p >> (8 * i)) & 0x3F) * (a + 1) + ch6(below, lb, i) * (31 - a) + 16) >> 5 };
    pack6(mix(0), mix(1), mix(2), lo)
}

// ---------------------------------------------------------------------------
// BG layers

impl Engine2D {
    #[inline(always)]
    pub fn mosaic_bg_h(&self) -> isize {
        (self.mosaic & 0xF) as isize + 1
    }
    #[inline(always)]
    pub fn mosaic_bg_v(&self) -> isize {
        ((self.mosaic >> 4) & 0xF) as isize + 1
    }
    #[inline(always)]
    pub fn mosaic_obj_h(&self) -> isize {
        ((self.mosaic >> 8) & 0xF) as isize + 1
    }
    #[inline(always)]
    pub fn mosaic_obj_v(&self) -> isize {
        ((self.mosaic >> 12) & 0xF) as isize + 1
    }

    pub fn apply_mosaic_h(&mut self, bg: isize) {
        let h = self.mosaic_bg_h();
        let bg = bg as usize;
        if h > 1 && (self.bgcnt[bg] & 0x40) != 0 {
            for x in 0..256isize {
                self.bgpix[bg][x as usize] = self.bgpix[bg][(x - x % h) as usize];
            }
        }
    }

    #[inline]
    pub fn ext_slot(&self, bg: isize) -> isize {
        let mut result = bg;
        if bg < 2 && (self.bgcnt[bg as usize] & 0x2000) != 0 {
            result += 2;
        }
        result
    }

    pub fn render_text(&mut self, vram: &Vram, palette: &[u16], bg: isize, y: isize) {
        let bgu = bg as usize;
        let cnt = self.bgcnt[bgu];
        let w = vram.view(self.bg_region());
        let mut char_base = ((cnt >> 2) & 0xF) as isize * 0x4000;
        let mut screen_base = ((cnt >> 8) & 0x1F) as isize * 0x800;
        if self.id == engA {
            char_base += ((self.dispcnt >> 24) & 7) as isize * 0x10000;
            screen_base += ((self.dispcnt >> 27) & 7) as isize * 0x10000;
        }
        let size = (cnt >> 14) as isize;
        let wmask: isize = if (size & 1) != 0 { 511 } else { 255 };
        let hmask: isize = if (size & 2) != 0 { 511 } else { 255 };
        let mut vy = y;
        if (cnt & 0x40) != 0 {
            vy -= vy % self.mosaic_bg_v();
        }
        let yy = (vy + self.bgvofs[bgu] as isize) & hmask;
        let ty = yy >> 3;
        let row = yy & 7;
        let mut row_base = screen_base + (ty & 31) * 64;
        if ty >= 32 {
            row_base += if size == 3 { 0x1000 } else { 0x800 };
        }
        let is8 = (cnt & 0x80) != 0;
        let ext = is8 && (self.dispcnt & 0x4000_0000u32) != 0;
        let xw = vram.view(self.bg_ext_region());
        let ext_base = self.ext_slot(bg) * 0x2000;
        let pal = palette;
        let hofs = self.bghofs[bgu] as isize;
        let mut x: isize = 0;
        while x < 256 {
            let xx = (x + hofs) & wmask;
            let tx = xx >> 3;
            let se = w.rd16(vram, &mut self.touch, row_base + (tx & 31) * 2 + (if tx >= 32 { 0x800 } else { 0 }));
            let tile = (se & 0x3FF) as isize;
            let fx: isize = if (se & 0x400) != 0 { 7 } else { 0 };
            let r = if (se & 0x800) != 0 { 7 - row } else { row };
            let x0 = xx & 7;
            let span = core::cmp::min(8 - x0, 256 - x);
            if is8 {
                let mut row8 = [0u8; 8];
                w.fetch8(vram, &mut self.touch, char_base + tile * 64 + r * 8, &mut row8);
                if u64::from_le_bytes(row8) == 0 {
                    // a transparent tile row, common on UI layers
                    for k in 0..span {
                        self.bgpix[bgu][(x + k) as usize] = 0;
                    }
                } else if ext {
                    let pbase = ext_base + (se >> 12) as isize * 512;
                    for k in 0..span {
                        let idx = row8[((x0 + k) ^ fx) as usize] as isize;
                        self.bgpix[bgu][(x + k) as usize] =
                            if idx == 0 { 0u16 } else { xw.rd16(vram, &mut self.touch, pbase + idx * 2) | OPAQUE };
                    }
                } else {
                    for k in 0..span {
                        let idx = row8[((x0 + k) ^ fx) as usize] as isize;
                        self.bgpix[bgu][(x + k) as usize] = if idx == 0 { 0u16 } else { pal[idx as usize] | OPAQUE };
                    }
                }
            } else {
                let bits = w.rd32(vram, &mut self.touch, char_base + tile * 32 + r * 4);
                let bank = (se >> 12) as isize * 16;
                if bits == 0 {
                    for k in 0..span {
                        self.bgpix[bgu][(x + k) as usize] = 0;
                    }
                } else if fx == 0 && span == 8 {
                    // whole unflipped tile row: no per-dot flip or span arithmetic
                    for k in 0..8isize {
                        let idx = ((bits >> ((k as u32) * 4)) & 0xF) as isize;
                        self.bgpix[bgu][(x + k) as usize] =
                            if idx == 0 { 0u16 } else { pal[(bank + idx) as usize] | OPAQUE };
                    }
                } else {
                    for k in 0..span {
                        let idx = ((bits >> ((((x0 + k) ^ fx) as u32) * 4)) & 0xF) as isize;
                        self.bgpix[bgu][(x + k) as usize] =
                            if idx == 0 { 0u16 } else { pal[(bank + idx) as usize] | OPAQUE };
                    }
                }
            }
            x += span;
        }
        self.apply_mosaic_h(bg);
    }

    pub fn render_3d(&mut self, line3d: &[u32; 256]) {
        if self.line3d == l3None {
            for x in 0..256 {
                self.bgpix[0][x] = 0;
            }
            return;
        }
        let hofs = self.bghofs[0] as isize;
        for x in 0..256isize {
            let sx = (x + hofs) & 511;
            if sx >= 256 {
                self.bgpix[0][x as usize] = 0;
                continue;
            }
            let p = line3d[sx as usize];
            self.bgpix[0][x as usize] = if gpu3d::alpha5(p) == 0 { 0u16 } else { gpu3d::to_bgr555(p) | OPAQUE };
        }
    }
}

/// Nim template `affine_walk(e, bg, y, width, height, sample)`: `sample`
/// sees `px`/`py` (named by the caller: `|px, py| expr`).
macro_rules! affine_walk {
    ($e:ident, $bg:expr, $y:expr, $width:expr, $height:expr, |$px:ident, $py:ident| $sample:expr) => {{
        let bg_: isize = $bg;
        let y_: isize = $y;
        let width_: isize = $width;
        let height_: isize = $height;
        let i = (bg_ - 2) as usize;
        let mut rx = $e.bgx[i];
        let mut ry = $e.bgy[i];
        if ($e.bgcnt[bg_ as usize] & 0x40) != 0 {
            if y_ % $e.mosaic_bg_v() == 0 {
                $e.mos_bgx[i] = rx;
                $e.mos_bgy[i] = ry;
            } else {
                rx = $e.mos_bgx[i];
                ry = $e.mos_bgy[i];
            }
        }
        let pa = $e.bgpa[i] as i32;
        let pc = $e.bgpc[i] as i32;
        let wrap = ($e.bgcnt[bg_ as usize] & 0x2000) != 0;
        for x in 0..256usize {
            let mut $px = (rx >> 8) as isize;
            let mut $py = (ry >> 8) as isize;
            rx += pa;
            ry += pc;
            if wrap {
                $px = $px & (width_ - 1);
                $py = $py & (height_ - 1);
            } else if $px < 0 || $px >= width_ || $py < 0 || $py >= height_ {
                $e.bgpix[bg_ as usize][x] = 0;
                continue;
            }
            let s: u16 = $sample;
            $e.bgpix[bg_ as usize][x] = s;
        }
        $e.apply_mosaic_h(bg_);
    }};
}

impl Engine2D {
    pub fn render_affine(&mut self, vram: &Vram, palette: &[u16], bg: isize, y: isize) {
        let cnt = self.bgcnt[bg as usize];
        let w = vram.view(self.bg_region());
        let mut char_base = ((cnt >> 2) & 0xF) as isize * 0x4000;
        let mut screen_base = ((cnt >> 8) & 0x1F) as isize * 0x800;
        if self.id == engA {
            char_base += ((self.dispcnt >> 24) & 7) as isize * 0x10000;
            screen_base += ((self.dispcnt >> 27) & 7) as isize * 0x10000;
        }
        let size: isize = 128 << (cnt >> 14);
        let tiles = size >> 3;
        let pal = palette;
        affine_walk!(self, bg, y, size, size, |px, py| {
            let tile = w.rd8(vram, &mut self.touch, screen_base + (py >> 3) * tiles + (px >> 3)) as isize;
            let idx = w.rd8(vram, &mut self.touch, char_base + tile * 64 + (py & 7) * 8 + (px & 7)) as isize;
            if idx == 0 { 0u16 } else { pal[idx as usize] | OPAQUE }
        });
    }

    pub fn render_ext(&mut self, vram: &Vram, palette: &[u16], bg: isize, y: isize) {
        let cnt = self.bgcnt[bg as usize];
        let w = vram.view(self.bg_region());
        let pal = palette;
        if (cnt & 0x80) == 0 {
            let mut char_base = ((cnt >> 2) & 0xF) as isize * 0x4000;
            let mut screen_base = ((cnt >> 8) & 0x1F) as isize * 0x800;
            if self.id == engA {
                char_base += ((self.dispcnt >> 24) & 7) as isize * 0x10000;
                screen_base += ((self.dispcnt >> 27) & 7) as isize * 0x10000;
            }
            let size: isize = 128 << (cnt >> 14);
            let tiles = size >> 3;
            let ext = (self.dispcnt & 0x4000_0000u32) != 0;
            let xw = vram.view(self.bg_ext_region());
            let ext_base = bg * 0x2000;
            affine_walk!(self, bg, y, size, size, |px, py| {
                let se = w.rd16(vram, &mut self.touch, screen_base + ((py >> 3) * tiles + (px >> 3)) * 2);
                let tx = if (se & 0x400) != 0 { 7 - (px & 7) } else { px & 7 };
                let ty = if (se & 0x800) != 0 { 7 - (py & 7) } else { py & 7 };
                let idx = w.rd8(vram, &mut self.touch, char_base + (se & 0x3FF) as isize * 64 + ty * 8 + tx) as isize;
                if idx == 0 {
                    0u16
                } else if ext {
                    xw.rd16(vram, &mut self.touch, ext_base + ((se >> 12) as isize * 256 + idx) * 2) | OPAQUE
                } else {
                    pal[idx as usize] | OPAQUE
                }
            });
        } else {
            const SIZES: [(isize, isize); 4] = [(128, 128), (256, 256), (512, 256), (512, 512)];
            let (bw, bh) = SIZES[(cnt >> 14) as usize];
            let base = ((cnt >> 8) & 0x1F) as isize * 0x4000;
            if (cnt & 4) != 0 {
                affine_walk!(self, bg, y, bw, bh, |px, py| {
                    let c = w.rd16(vram, &mut self.touch, base + (py * bw + px) * 2);
                    if (c & 0x8000) != 0 { c } else { 0u16 }
                });
            } else {
                affine_walk!(self, bg, y, bw, bh, |px, py| {
                    let idx = w.rd8(vram, &mut self.touch, base + py * bw + px) as isize;
                    if idx == 0 { 0u16 } else { pal[idx as usize] | OPAQUE }
                });
            }
        }
    }

    pub fn render_large(&mut self, vram: &Vram, palette: &[u16], y: isize) {
        let cnt = self.bgcnt[2];
        let w = vram.view(self.bg_region());
        let pal = palette;
        let (bw, bh): (isize, isize) = if (cnt & 0x4000) != 0 { (1024, 512) } else { (512, 1024) };
        affine_walk!(self, 2, y, bw, bh, |px, py| {
            let idx = w.rd8(vram, &mut self.touch, py * bw + px) as isize;
            if idx == 0 { 0u16 } else { pal[idx as usize] | OPAQUE }
        });
    }

    // ---------------------------------------------------------------------------
    // OBJs

    pub fn render_objs(&mut self, vram: &Vram, palette: &[u16], oam: &[u16], y: isize) {
        for x in 0..256 {
            self.objprio[x] = 4;
            self.objattr[x] = 0;
        }
        self.line_semi = false;
        self.line_objwin = false;
        self.obj_prios = 0;
        if (self.dispcnt & 0x1000) == 0 {
            return;
        }
        let w = vram.view(self.obj_region());
        let xw = vram.view(self.obj_ext_region());
        let pal = &palette[256..];
        let dc = self.dispcnt;
        let map1d = (dc & 0x10) != 0;
        let tile_shift: isize = if map1d { 5 + ((dc >> 20) & 3) as isize } else { 5 };
        let ext = (dc & 0x8000_0000u32) != 0;
        let bmp_1d = (dc & 0x40) != 0;
        let bmp_wide = (dc & 0x20) != 0;
        let bmp_bound: isize = if self.id == engA && (dc & 0x40_0000) != 0 { 256 } else { 128 };
        let mos_h = self.mosaic_obj_h();
        let mos_v = self.mosaic_obj_v();
        for i in 0..128usize {
            let a0 = oam[i * 4];
            let a1 = oam[i * 4 + 1];
            let a2 = oam[i * 4 + 2];
            let affine = (a0 & 0x100) != 0;
            if !affine && (a0 & 0x200) != 0 {
                continue; // disabled
            }
            let shape = (a0 >> 14) as isize;
            if shape == 3 {
                continue;
            }
            let mode = ((a0 >> 10) & 3) as isize;
            let (ow, oh) = OBJ_SIZES[shape as usize][(a1 >> 14) as usize];
            let mut bw = ow;
            let mut bh = oh;
            if affine && (a0 & 0x200) != 0 {
                // double-size box
                bw *= 2;
                bh *= 2;
            }
            // Y wraps mod 256 (a sprite near the bottom also shows at the top)
            let line_in = (y - (a0 & 0xFF) as isize) & 0xFF;
            if line_in >= bh {
                continue;
            }
            let mut sx = (a1 & 0x1FF) as isize;
            if sx >= 256 {
                sx -= 512;
            }
            if sx + bw <= 0 {
                continue;
            }
            let mosaic = (a0 & 0x1000) != 0;
            let mut iy = line_in;
            if mosaic {
                let ym = y - y % mos_v;
                iy = (ym - (a0 & 0xFF) as isize) & 0xFF;
            }
            let mut pa: isize = 0x100;
            let mut pb: isize = 0;
            let mut pc: isize = 0;
            let mut pd: isize = 0x100;
            if affine {
                let g = ((a1 >> 9) & 0x1F) as usize * 16;
                pa = oam[g + 3] as i16 as isize;
                pb = oam[g + 7] as i16 as isize;
                pc = oam[g + 11] as i16 as isize;
                pd = oam[g + 15] as i16 as isize;
            }
            let flip_x = !affine && (a1 & 0x1000) != 0;
            let flip_y = !affine && (a1 & 0x2000) != 0;
            let prio = ((a2 >> 10) & 3) as u8;
            let tile = (a2 & 0x3FF) as isize;
            let is8 = (a0 & 0x2000) != 0;
            let palnum = (a2 >> 12) as isize;
            // bitmap OBJ addressing; alpha 0 hides it
            let mut bmp_base: isize = 0;
            let mut bmp_stride: isize = 0;
            if mode == 3 {
                if palnum == 0 {
                    continue;
                }
                if bmp_1d {
                    if bmp_wide {
                        continue; // reserved combination
                    }
                    bmp_base = tile * bmp_bound;
                    bmp_stride = ow;
                } else {
                    let mask_x: isize = if bmp_wide { 0x1F } else { 0x0F };
                    bmp_base = (tile & mask_x) * 0x10 + (tile & !mask_x) * 0x80;
                    bmp_stride = if bmp_wide { 256 } else { 128 };
                }
            }
            let flag: u8 = match mode {
                1 => OBJ_SEMI,
                3 => OBJ_BITMAP | (palnum as u8),
                _ => 0u8,
            };
            let cy = iy - bh / 2;
            let x0 = core::cmp::max(0, sx);
            let x1 = core::cmp::min(256, sx + bw);
            for col in x0..x1 {
                let cu = col as usize;
                // an earlier OBJ already holds this pixel at this priority or better
                if mode != 2 && prio >= self.objprio[cu] {
                    continue;
                }
                let mut ix = col - sx;
                if mosaic && mos_h > 1 {
                    ix = (col - col % mos_h) - sx;
                }
                let tx: isize;
                let ty: isize;
                if affine {
                    let cx = ix - bw / 2;
                    tx = ((pa * cx + pb * cy) >> 8) + ow / 2;
                    ty = ((pc * cx + pd * cy) >> 8) + oh / 2;
                    if tx < 0 || tx >= ow || ty < 0 || ty >= oh {
                        continue;
                    }
                } else {
                    tx = if flip_x { ow - 1 - ix } else { ix };
                    ty = if flip_y { oh - 1 - iy } else { iy };
                    if ty < 0 || ty >= oh || tx < 0 || tx >= ow {
                        continue;
                    }
                }
                let color: u16;
                if mode == 3 {
                    let c = w.rd16(vram, &mut self.touch, bmp_base + (ty * bmp_stride + tx) * 2);
                    if (c & 0x8000) == 0 {
                        continue;
                    }
                    color = c;
                } else {
                    let idx: isize;
                    if is8 {
                        let a: isize;
                        if map1d {
                            a = (tile << tile_shift) + ((ty >> 3) * (ow >> 3) + (tx >> 3)) * 64;
                        } else {
                            a = (tile & !1) * 32 + (ty >> 3) * 0x400 + (tx >> 3) * 64;
                        }
                        idx = w.rd8(vram, &mut self.touch, a + (ty & 7) * 8 + (tx & 7)) as isize;
                        if idx == 0 {
                            continue;
                        }
                        color = if ext {
                            xw.rd16(vram, &mut self.touch, (palnum * 256 + idx) * 2)
                        } else {
                            pal[idx as usize]
                        };
                    } else {
                        let a: isize;
                        if map1d {
                            a = (tile << tile_shift) + ((ty >> 3) * (ow >> 3) + (tx >> 3)) * 32;
                        } else {
                            a = tile * 32 + (ty >> 3) * 0x400 + (tx >> 3) * 32;
                        }
                        let b = w.rd8(vram, &mut self.touch, a + (ty & 7) * 4 + ((tx & 7) >> 1));
                        idx = ((b >> (((tx & 1) as u8) * 4)) & 0xF) as isize;
                        if idx == 0 {
                            continue;
                        }
                        color = pal[(palnum * 16 + idx) as usize];
                    }
                }
                if mode == 2 {
                    self.objattr[cu] = self.objattr[cu] | OBJ_WINDOW;
                    self.line_objwin = true;
                } else if prio < self.objprio[cu] {
                    // OAM order with a strict compare: the lower index wins ties
                    self.objprio[cu] = prio;
                    self.obj_prios = self.obj_prios | (1u8 << prio);
                    self.objpix[cu] = color & 0x7FFF;
                    self.objattr[cu] = (self.objattr[cu] & OBJ_WINDOW) | flag;
                    if flag != 0 {
                        self.line_semi = true;
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------------------
    // Windows

    pub fn fill_window(&mut self, winh: u16, bits: u8) {
        let x1 = (winh >> 8) as usize;
        let x2 = (winh & 0xFF) as usize;
        if x1 <= x2 {
            for x in x1..x2 {
                self.winmask[x] = bits;
            }
        } else {
            for x in 0..x2 {
                self.winmask[x] = bits;
            }
            for x in x1..256 {
                self.winmask[x] = bits;
            }
        }
    }

    pub fn compute_windows(&mut self) -> bool {
        let dc = self.dispcnt;
        if (dc & 0xE000) == 0 {
            return false;
        }
        let result = true;
        let outside = (self.winout & 0x3F) as u8;
        for x in 0..256 {
            self.winmask[x] = outside;
        }
        if (dc & 0x8000) != 0 && self.line_objwin {
            let ob = ((self.winout >> 8) & 0x3F) as u8;
            for x in 0..256 {
                if (self.objattr[x] & OBJ_WINDOW) != 0 {
                    self.winmask[x] = ob;
                }
            }
        }
        if (dc & 0x4000) != 0 && self.win_inside[1] {
            let (h, b) = (self.winh[1], ((self.winin >> 8) & 0x3F) as u8);
            self.fill_window(h, b);
        }
        if (dc & 0x2000) != 0 && self.win_inside[0] {
            let (h, b) = (self.winh[0], (self.winin & 0x3F) as u8);
            self.fill_window(h, b);
        }
        result
    }
}

// ---------------------------------------------------------------------------
// Compositing

pub const NO_LAYER: u8 = 0xFF;

/// Nim template `effect_dot`: `$ctop` / `$csec` are evaluated where Nim's
/// template evaluates them; `$cout` is assigned; `$lo` is the caller's var.
macro_rules! effect_dot {
    ($e:expr, $x:expr, $m:expr, $l0:expr, $l1:expr, $p3:expr, $is3d:expr, $bld:expr, $mode:expr,
     $eva:expr, $evb:expr, $evy:expr, $ctop:expr, $csec:expr, $SEC:expr, $cout:expr, $lo:ident) => {{
        let ed_x: usize = $x;
        let ed_m: u32 = $m;
        let ed_l0: isize = $l0;
        let ed_l1: isize = $l1;
        let ed_p3: u32 = $p3;
        let ed_is3d: bool = $is3d;
        let ed_bld: u32 = $bld;
        let ed_mode: u32 = $mode;
        let ed_eva: u32 = $eva;
        let ed_evb: u32 = $evb;
        let ed_evy: u32 = $evy;
        // the layers' 6-bit low bits (as composite_search)
        let lo0: u8 = if ed_is3d && ed_l0 == 0 { lsb3d(ed_p3) } else { 0u8 };
        let lo1: u8 = if ed_is3d && ed_l1 == 0 { lsb3d(ed_p3) } else { 0u8 };
        $lo = lo0;
        if (ed_m & 0x20) != 0 {
            let mut c: u16 = $ctop;
            let bot_second =
                if $SEC { ed_l1 != NO_LAYER as isize && (ed_bld & (0x100u32 << ed_l1)) != 0 } else { false };
            let attr = $e.objattr[ed_x];
            if ed_l0 == LAYER_OBJ && (attr & (OBJ_SEMI | OBJ_BITMAP)) != 0 && bot_second {
                if (attr & OBJ_BITMAP) != 0 {
                    let a = (attr & 0xF) as u32;
                    c = blend_alpha(c, lo0, $csec, lo1, a + 1, 15 - a, &mut $lo);
                } else {
                    c = blend_alpha(c, lo0, $csec, lo1, ed_eva, ed_evb, &mut $lo);
                }
            } else if ed_l0 == 0 && ed_is3d && bot_second {
                c = blend_3d(ed_p3, $csec, lo1, &mut $lo);
            } else if (ed_bld & (1u32 << ed_l0)) != 0 {
                match ed_mode {
                    1 => {
                        if bot_second {
                            c = blend_alpha(c, lo0, $csec, lo1, ed_eva, ed_evb, &mut $lo);
                        }
                    }
                    2 => c = brighten(c, lo0, ed_evy, &mut $lo),
                    3 => c = darken(c, lo0, ed_evy, &mut $lo),
                    _ => {}
                }
            }
            $cout = c;
        }
    }};
}

impl Engine2D {
    /// Nim `composite_k[EXPORT]`. PORT: `hp` (nil unless EXPORT) is an Option.
    pub fn composite_k<const EXPORT: bool>(
        &mut self,
        palette: &[u16],
        line3d: &[u32; 256],
        bgs: u32,
        windows: bool,
        hp: Option<&mut HdPaint>,
    ) {
        let mut walk = [0isize; 4];
        let mut walk_prio = [0isize; 4];
        let mut n: isize = 0;
        for p in 0..=3isize {
            for bg in 0..=3isize {
                if (bgs & (1u32 << bg)) != 0 && (self.bgcnt[bg as usize] & 3) as isize == p {
                    walk[n as usize] = bg;
                    walk_prio[n as usize] = p;
                    n += 1;
                }
            }
        }
        let backdrop = palette[0] & 0x7FFF;
        let bld = self.bldcnt as u32;
        let mode = (bld >> 6) & 3;
        let eva = core::cmp::min(16u32, (self.bldalpha & 0x1F) as u32);
        let evb = core::cmp::min(16u32, ((self.bldalpha >> 8) & 0x1F) as u32);
        let evy = core::cmp::min(16u32, (self.bldy & 0x1F) as u32);
        let is3d = self.bg0_is_3d() && (bgs & 1) != 0;
        let want2 = mode == 1 || self.line_semi || is3d;
        let obj_on = (self.dispcnt & 0x1000) != 0 && self.obj_prios != 0;
        let effects = (mode != 0 && (bld & 0x3F) != 0) || self.line_semi || is3d;
        self.lsb_on = effects;
        // PORT: {.noinit.} arrays -> zeroed locals
        let mut top = [0u16; 256]; // the top layer's colour
        let mut topl = [0u8; 256]; // the top layer's number
        let mut sec = [0u16; 256]; // the layer under it (SEC)
        let mut secl = [0u8; 256];

        macro_rules! lay {
            ($x:expr, $vis:expr, $c:expr, $layer:expr, $TOPL:expr, $SEC:expr) => {{
                let lx: usize = $x;
                let m16: u16 = 0u16 - ($vis);
                let m8 = m16 as u8;
                if $SEC {
                    sec[lx] = (top[lx] & m16) | (sec[lx] & !m16);
                    secl[lx] = (topl[lx] & m8) | (secl[lx] & !m8);
                }
                if $TOPL {
                    topl[lx] = (($layer) & m8) | (topl[lx] & !m8);
                }
                top[lx] = (($c) & m16) | (top[lx] & !m16);
            }};
        }

        macro_rules! paint {
            ($WIN:expr, $TOPL:expr, $SEC:expr) => {{
                for x in 0..256usize {
                    top[x] = backdrop;
                    if $TOPL {
                        topl[x] = LAYER_BD as u8;
                    }
                    if $SEC {
                        secl[x] = NO_LAYER;
                    }
                }
                for p in (0..=3isize).rev() {
                    for i in (0..=n - 1).rev() {
                        if walk_prio[i as usize] == p {
                            let bg = walk[i as usize];
                            for x in 0..256usize {
                                let c = self.bgpix[bg as usize][x];
                                lay!(
                                    x,
                                    (c >> 15) & (if $WIN { ((self.winmask[x] >> bg) as u16) & 1 } else { 1u16 }),
                                    c & 0x7FFF,
                                    bg as u8,
                                    $TOPL,
                                    $SEC
                                );
                            }
                        }
                    }
                    if obj_on && (self.obj_prios & (1u8 << p)) != 0 {
                        let op = p as u8;
                        for x in 0..256usize {
                            lay!(
                                x,
                                ((self.objprio[x] == op) as u16)
                                    & (if $WIN { ((self.winmask[x] >> 4) as u16) & 1 } else { 1u16 }),
                                self.objpix[x],
                                LAYER_OBJ as u8,
                                $TOPL,
                                $SEC
                            );
                        }
                    }
                }
            }};
        }

        macro_rules! effect_pass {
            ($WIN:expr, $SEC:expr) => {{
                for x in 0..256usize {
                    let m: u32 = if $WIN { self.winmask[x] as u32 } else { 0x3Fu32 };
                    let l0 = topl[x] as isize;
                    let l1 = if $SEC { secl[x] as isize } else { NO_LAYER as isize };
                    // the 3D pixel, if layer 0 is the top or second layer
                    let p3: u32 = if is3d && (l0 == 0 || l1 == 0) {
                        line3d[((x as isize + self.bghofs[0] as isize) & 511) as usize]
                    } else {
                        0u32
                    };
                    let mut lo: u8 = 0;
                    effect_dot!(
                        self, x, m, l0, l1, p3, is3d, bld, mode, eva, evb, evy, top[x], sec[x], $SEC, top[x], lo
                    );
                    self.lsb[x] = lo;
                }
            }};
        }

        let mut hp = hp;
        macro_rules! export_paint {
            () => {{
                // hd_prepare: the painted layers and the effect settings, no effects
                if EXPORT {
                    let hp = hp.take().unwrap();
                    hp.top = top;
                    hp.sec = sec;
                    hp.topl = topl;
                    hp.secl = secl;
                    hp.windows = windows;
                    hp.bld = bld;
                    hp.mode = mode;
                    hp.eva = eva;
                    hp.evb = evb;
                    hp.evy = evy;
                    return;
                }
            }};
        }

        if !effects {
            if windows {
                paint!(true, false, false)
            } else {
                paint!(false, false, false)
            }
            self.gfx = top;
            return;
        } else if !want2 {
            // brighten / darken only: the layer under the top one never matters
            if windows {
                paint!(true, true, false);
                effect_pass!(true, false);
            } else {
                paint!(false, true, false);
                effect_pass!(false, false);
            }
        } else {
            if windows {
                paint!(true, true, true);
                export_paint!();
                effect_pass!(true, true);
            } else {
                paint!(false, true, true);
                export_paint!();
                effect_pass!(false, true);
            }
        }
        self.gfx = top;
    }

    #[inline(always)]
    pub fn composite(&mut self, palette: &[u16], line3d: &[u32; 256], bgs: u32, windows: bool) {
        self.composite_k::<false>(palette, line3d, bgs, windows, None);
    }
}

#[cfg(feature = "test_harness")]
thread_local! {
    /// tests/nds_2d_test.nim: draw with `composite_search`, the per-pixel
    /// search `composite` must equal
    pub static composite_by_search: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

impl Engine2D {
    pub fn composite_search(&mut self, palette: &[u16], line3d: &[u32; 256], bgs: u32, windows: bool) {
        let mut walk = [0isize; 4];
        let mut walk_prio = [0isize; 4];
        let mut n: isize = 0;
        for p in 0..=3isize {
            for bg in 0..=3isize {
                if (bgs & (1u32 << bg)) != 0 && (self.bgcnt[bg as usize] & 3) as isize == p {
                    walk[n as usize] = bg;
                    walk_prio[n as usize] = p;
                    n += 1;
                }
            }
        }
        let backdrop = palette[0] & 0x7FFF;
        let bld = self.bldcnt as u32;
        let mode = (bld >> 6) & 3;
        let eva = core::cmp::min(16u32, (self.bldalpha & 0x1F) as u32);
        let evb = core::cmp::min(16u32, ((self.bldalpha >> 8) & 0x1F) as u32);
        let evy = core::cmp::min(16u32, (self.bldy & 0x1F) as u32);
        let is3d = self.bg0_is_3d() && (bgs & 1) != 0;
        let want2 = mode == 1 || self.line_semi || is3d;
        let obj_on = (self.dispcnt & 0x1000) != 0;
        let effects = (mode != 0 && (bld & 0x3F) != 0) || self.line_semi || is3d;

        macro_rules! pixel_loop {
            ($WIN:expr, $FX:expr) => {{
                for x in 0..256usize {
                    let m: u32 = if $WIN { self.winmask[x] as u32 } else { 0x3Fu32 };
                    let need2 = if $FX { want2 && (m & 0x20) != 0 } else { false };
                    let mut found: isize = 0;
                    let mut l0: isize = 0;
                    let mut l1: isize = 0;
                    let mut c0: u16 = 0;
                    let mut c1: u16 = 0;
                    let op = self.objprio[x] as isize;
                    let mut obj_pending = obj_on && op < 4 && (if $WIN { (m & 0x10) != 0 } else { true });
                    'search: {
                        macro_rules! take {
                            ($layer:expr, $color:expr) => {{
                                if found == 0 {
                                    l0 = $layer;
                                    c0 = $color;
                                } else {
                                    l1 = $layer;
                                    c1 = $color;
                                }
                                found += 1;
                                if found == 2 || !need2 {
                                    break 'search;
                                }
                            }};
                        }
                        for i in 0..n as usize {
                            if obj_pending && op <= walk_prio[i] {
                                obj_pending = false;
                                take!(LAYER_OBJ, self.objpix[x]);
                            }
                            let bg = walk[i];
                            if (if $WIN { (m & (1u32 << bg)) != 0 } else { true }) {
                                let c = self.bgpix[bg as usize][x];
                                if (c & OPAQUE) != 0 {
                                    take!(bg, c & 0x7FFF);
                                }
                            }
                        }
                        if obj_pending {
                            take!(LAYER_OBJ, self.objpix[x]);
                        }
                        take!(LAYER_BD, backdrop);
                    }
                    let mut c = c0;
                    if $FX {
                        // the 3D pixel (if layer 0 or 1 is it) and the layers' 6-bit low bits
                        let p3: u32 = if is3d && (l0 == 0 || (found == 2 && l1 == 0)) {
                            line3d[((x as isize + self.bghofs[0] as isize) & 511) as usize]
                        } else {
                            0u32
                        };
                        let lo0: u8 = if is3d && l0 == 0 { lsb3d(p3) } else { 0u8 };
                        let lo1: u8 = if is3d && found == 2 && l1 == 0 { lsb3d(p3) } else { 0u8 };
                        let mut lo = lo0;
                        if (m & 0x20) != 0 {
                            let bot_second = found == 2 && (bld & (0x100u32 << l1)) != 0;
                            let attr = self.objattr[x];
                            if l0 == LAYER_OBJ && (attr & (OBJ_SEMI | OBJ_BITMAP)) != 0 && bot_second {
                                if (attr & OBJ_BITMAP) != 0 {
                                    let a = (attr & 0xF) as u32;
                                    c = blend_alpha(c, lo0, c1, lo1, a + 1, 15 - a, &mut lo);
                                } else {
                                    c = blend_alpha(c, lo0, c1, lo1, eva, evb, &mut lo);
                                }
                            } else if l0 == 0 && is3d && bot_second {
                                c = blend_3d(p3, c1, lo1, &mut lo);
                            } else if (bld & (1u32 << l0)) != 0 {
                                match mode {
                                    1 => {
                                        if bot_second {
                                            c = blend_alpha(c, lo0, c1, lo1, eva, evb, &mut lo);
                                        }
                                    }
                                    2 => c = brighten(c, lo0, evy, &mut lo),
                                    3 => c = darken(c, lo0, evy, &mut lo),
                                    _ => {}
                                }
                            }
                        }
                        self.lsb[x] = lo;
                    }
                    self.gfx[x] = c;
                }
            }};
        }

        self.lsb_on = effects;
        if windows {
            if effects { pixel_loop!(true, true) } else { pixel_loop!(true, false) }
        } else {
            if effects { pixel_loop!(false, true) } else { pixel_loop!(false, false) }
        }
    }

    pub fn shown_bgs(&self) -> u32 {
        let mode = self.bg_mode() as isize;
        let mut result = (self.dispcnt & BG_LAYER_MASK) >> 8;
        let (k2, k3) = BG23_KIND[mode as usize];
        if mode == 7 || (mode == 6 && self.id == engB) {
            result = 0;
        }
        if mode == 6 {
            result = result & 0x5; // BG0 (3D) and BG2 only
        }
        if k2 == bkNone {
            result = result & !4u32;
        }
        if k3 == bkNone {
            result = result & !8u32;
        }
        result
    }

    pub fn render_gfx(&mut self, vram: &mut Vram, palette: &[u16], oam: &mut [u16], line3d: &[u32; 256], y: isize) {
        if (self.dispcnt & 0x80) != 0 {
            // forced blank
            for x in 0..256 {
                self.gfx[x] = 0x7FFF;
            }
            return;
        }
        let mode = self.bg_mode() as isize;
        let bgs = self.shown_bgs();
        let (k2, k3) = BG23_KIND[mode as usize];
        self.render_objs(vram, palette, oam, y);
        let windows = self.compute_windows();
        if (bgs & 1) != 0 {
            if self.bg0_is_3d() { self.render_3d(line3d) } else { self.render_text(vram, palette, 0, y) }
        }
        if (bgs & 2) != 0 {
            self.render_text(vram, palette, 1, y);
        }
        for bg in 2..=3isize {
            if (bgs & (1u32 << bg)) == 0 {
                continue;
            }
            let k = if bg == 2 { k2 } else { k3 };
            if k == bkText {
                self.render_text(vram, palette, bg, y)
            } else if k == bkAffine {
                self.render_affine(vram, palette, bg, y)
            } else if k == bkExt {
                self.render_ext(vram, palette, bg, y)
            } else if k == bkLarge {
                self.render_large(vram, palette, y)
            }
        }
        #[cfg(feature = "test_harness")]
        {
            if composite_by_search.with(|c| c.get()) {
                self.composite_search(palette, line3d, bgs, windows);
                return;
            }
        }
        self.composite(palette, line3d, bgs, windows);
    }

    pub fn end_line(&mut self) {
        for i in 0..=1 {
            self.bgx[i] += self.bgpb[i] as i32;
            self.bgy[i] += self.bgpd[i] as i32;
        }
    }
}

// ---------------------------------------------------------------------------
// Display output

/// MASTER_BRIGHT on one dot (mode 1 up, 2 down; apply_master_brightness).
#[inline(always)]
pub fn bright_dot(c: &mut u16, lo: u8, mode: u32, factor: u32) {
    let mut r = ch6(*c, lo, 0);
    let mut g = ch6(*c, lo, 1);
    let mut b = ch6(*c, lo, 2);
    if mode == 1 {
        r = (r * 16 + (63 - r) * factor) >> 4;
        g = (g * 16 + (63 - g) * factor) >> 4;
        b = (b * 16 + (63 - b) * factor) >> 4;
    } else {
        r = (r * (16 - factor)) >> 4;
        g = (g * (16 - factor)) >> 4;
        b = (b * (16 - factor)) >> 4;
    }
    *c = ((r >> 1) | ((g >> 1) << 5) | ((b >> 1) << 10)) as u16;
}

impl Engine2D {
    pub fn apply_master_brightness(&mut self, lsb: bool) {
        let mode = (self.master_bright >> 14) as u32;
        let factor = core::cmp::min(16u32, (self.master_bright & 0x1F) as u32);
        if mode == 0 || mode == 3 || factor == 0 {
            return;
        }
        for i in 0..256 {
            let lo = if lsb { self.lsb[i] } else { 0u8 };
            bright_dot(&mut self.line[i], lo, mode, factor);
        }
    }

    pub fn render_bg_line(&mut self, vram: &mut Vram, palette: &[u16], oam: &mut [u16], line3d: &[u32; 256], y: isize) {
        self.render_gfx(vram, palette, oam, line3d, y);
        self.line = self.gfx;
    }

    // ---------------------------------------------------------------------------
    // HD 3D (docs/nds/hd3d.md)

    pub fn hd_gfx_3d(&self) -> bool {
        self.enabled
            && (self.dispcnt & 0x80) == 0
            && self.line3d != l3None
            && self.bg0_is_3d()
            && (self.shown_bgs() & 1) != 0
    }

    /// PORT: `sub3d` is the line read in place of the hardware's; `e.line3d`
    /// says `l3Sub` meanwhile.
    pub fn render_hd_sub(
        &mut self,
        palette: &[u16],
        sub3d: &[u32; 256],
        gfx_out: &mut [u16; 256],
        line_out: &mut [u16; 256],
    ) {
        let keep3d = self.line3d;
        let keep_line = self.line;
        let keep_gfx = self.gfx;
        self.line3d = l3Sub;
        let windows = self.compute_windows();
        self.render_3d(sub3d);
        let bgs = self.shown_bgs();
        self.composite(palette, sub3d, bgs, windows);
        *gfx_out = self.gfx;
        self.line = self.gfx;
        let lsb_on = self.lsb_on;
        self.apply_master_brightness(lsb_on);
        *line_out = self.line;
        self.line = keep_line;
        self.gfx = keep_gfx;
        self.line3d = keep3d;
    }

    pub fn hd_prepare(&mut self, palette: &[u16], line3d: &[u32; 256], hp: &mut HdPaint) {
        let hofs = self.bghofs[0] as isize;
        for x in 0..256isize {
            self.bgpix[0][x as usize] = if ((x + hofs) & 511) < 256 { OPAQUE } else { 0u16 };
        }
        let windows = self.compute_windows();
        let bgs = self.shown_bgs();
        self.composite_k::<true>(palette, line3d, bgs, windows, Some(&mut *hp));
        let bm = (self.master_bright >> 14) as u32;
        let bf = core::cmp::min(16u32, (self.master_bright & 0x1F) as u32);
        hp.bmode = if bm == 0 || bm == 3 || bf == 0 { 0u32 } else { bm };
        hp.bfactor = bf;
    }

    pub fn hd_dot(&self, hp: &HdPaint, x: isize, p: u32, gfx_out: &mut u16, line_out: &mut u16) {
        let xu = x as usize;
        let l0 = hp.topl[xu] as isize;
        let l1 = hp.secl[xu] as isize;
        if l0 != 0 && l1 != 0 {
            return;
        }
        let c3 = gpu3d::to_bgr555(p);
        let ctop = if l0 == 0 { c3 } else { hp.top[xu] };
        let m: u32 = if hp.windows { self.winmask[xu] as u32 } else { 0x3Fu32 };
        let mut c = ctop;
        let mut lo: u8 = 0;
        effect_dot!(
            self,
            xu,
            m,
            l0,
            l1,
            p,
            true,
            hp.bld,
            hp.mode,
            hp.eva,
            hp.evb,
            hp.evy,
            ctop,
            (if l1 == 0 { c3 } else { hp.sec[xu] }),
            true,
            c,
            lo
        );
        *gfx_out = c;
        if hp.bmode != 0 {
            bright_dot(&mut c, lo, hp.bmode, hp.bfactor);
        }
        *line_out = c;
    }

    pub fn set_gp_on(&mut self, on: bool) {
        self.gp_on = on;
        for v in self.gp_valid.iter_mut() {
            *v = false;
        }
    }

    /// PORT: `plane` is gpu_plane from this line's first word, `info` gpu_lines
    /// from this line's first word; `line3d` is the line `e.line3d` selects
    /// (hd_prepare's composite).
    pub fn gpu_paint_line(
        &mut self,
        palette: &[u16],
        line3d: &[u32; 256],
        y: isize,
        hp: &mut HdPaint,
        plane: &mut [u32],
        info: &mut [u32],
        clear3d: bool,
    ) -> bool {
        let yu = y as usize;
        if self.lc_valid[yu]
            && self.gp_valid[yu]
            && self.gp_key[yu].line_key_eq(&self.lc_key[yu])
            && self.gp_vsum[yu] == self.lc_vsum[yu]
        {
            self.gp_reused += 1;
            return false;
        }
        self.gp_valid[yu] = self.lc_valid[yu];
        self.gp_key[yu] = self.lc_key[yu].clone();
        self.gp_vsum[yu] = self.lc_vsum[yu];
        let mut cg = [0u16; 256];
        let mut cl = [0u16; 256];
        if clear3d {
            cg = self.gfx;
            cl = self.line;
        } else {
            let none = [0u32; 256];
            self.render_hd_sub(palette, &none, &mut cg, &mut cl);
        }
        self.hd_prepare(palette, line3d, hp);
        for x in 0..256usize {
            let m: u32 = if hp.windows { self.winmask[x] as u32 } else { 0x3Fu32 };
            plane[x * 4] = (hp.top[x] as u32) | ((hp.sec[x] as u32) << 16);
            plane[x * 4 + 1] =
                (hp.topl[x] as u32) | ((hp.secl[x] as u32) << 8) | (m << 16) | ((self.objattr[x] as u32) << 24);
            plane[x * 4 + 2] = (cl[x] as u32) | ((self.line[x] as u32) << 16);
            plane[x * 4 + 3] = cg[x] as u32;
        }
        info[1] = hp.bld | (hp.mode << 16);
        info[2] = hp.eva | (hp.evb << 8) | (hp.evy << 16) | (hp.bmode << 24);
        info[3] = hp.bfactor | (((self.bghofs[0] & 511) as u32) << 8);
        true
    }

    pub fn hd_bright(&mut self, line: &mut [u16; 256]) {
        let keep_line = self.line;
        self.line = *line;
        self.apply_master_brightness(false);
        *line = self.line;
        self.line = keep_line;
    }

    // ---------------------------------------------------------------------------
    // Line reuse

    pub fn bump_obj_lines(&mut self, a0: u16, a1: u16) {
        let affine = (a0 & 0x100) != 0;
        if !affine && (a0 & 0x200) != 0 {
            return; // disabled
        }
        let shape = (a0 >> 14) as isize;
        if shape == 3 {
            return;
        }
        let mut bh = OBJ_SIZES[shape as usize][(a1 >> 14) as usize].1;
        if affine && (a0 & 0x200) != 0 {
            bh *= 2; // double size
        }
        let top = (a0 & 0xFF) as isize;
        for d in 0..bh {
            let y = (top + d) & 0xFF; // Y wraps mod 256
            if y < 192 {
                self.lgen[y as usize] += 1;
            }
        }
    }

    pub fn oam_store(&mut self, oam: &mut [u16], k: isize, v: u16) {
        let ku = k as usize;
        if oam[ku] == v {
            return;
        }
        let i = k >> 2;
        if (k & 3) == 3 {
            oam[ku] = v;
            let g = (i >> 2) as u16;
            for j in 0..128usize {
                let a0 = oam[j * 4];
                let a1 = oam[j * 4 + 1];
                if (a0 & 0x100) != 0 && ((a1 >> 9) & 0x1F) == g {
                    self.bump_obj_lines(a0, a1);
                }
            }
            return;
        }
        let iu = i as usize;
        self.bump_obj_lines(oam[iu * 4], oam[iu * 4 + 1]);
        oam[ku] = v;
        self.bump_obj_lines(oam[iu * 4], oam[iu * 4 + 1]);
    }

    pub fn line_key(&self, vram: &Vram, y: isize) -> LineKey {
        LineKey {
            gen_: self.mem_gen + vram.remap_gen + self.lgen[y as usize],
            dispcnt: self.dispcnt,
            bgcnt: self.bgcnt,
            bghofs: self.bghofs,
            bgvofs: self.bgvofs,
            bgpa: self.bgpa,
            bgpb: self.bgpb,
            bgpc: self.bgpc,
            bgpd: self.bgpd,
            bgx: self.bgx,
            bgy: self.bgy,
            mos_bgx: self.mos_bgx,
            mos_bgy: self.mos_bgy,
            winh: self.winh,
            winin: self.winin,
            winout: self.winout,
            mosaic: self.mosaic,
            bldcnt: self.bldcnt,
            bldalpha: self.bldalpha,
            bldy: self.bldy,
            master_bright: self.master_bright,
            win_inside: self.win_inside,
            uses3d: self.line3d != l3None,
        }
    }
}

impl LineKey {
    /// PORT: Nim's `==` on LineKey (types.rs derives no PartialEq): every field.
    pub fn line_key_eq(&self, b: &LineKey) -> bool {
        self.gen_ == b.gen_
            && self.dispcnt == b.dispcnt
            && self.bgcnt == b.bgcnt
            && self.bghofs == b.bghofs
            && self.bgvofs == b.bgvofs
            && self.bgpa == b.bgpa
            && self.bgpb == b.bgpb
            && self.bgpc == b.bgpc
            && self.bgpd == b.bgpd
            && self.bgx == b.bgx
            && self.bgy == b.bgy
            && self.mos_bgx == b.mos_bgx
            && self.mos_bgy == b.mos_bgy
            && self.winh == b.winh
            && self.winin == b.winin
            && self.winout == b.winout
            && self.mosaic == b.mosaic
            && self.bldcnt == b.bldcnt
            && self.bldalpha == b.bldalpha
            && self.bldy == b.bldy
            && self.master_bright == b.master_bright
            && self.win_inside == b.win_inside
            && self.uses3d == b.uses3d
    }
}

impl Engine2D {
    pub fn latch_mosaic(&mut self, y: isize) {
        let bgs = self.shown_bgs();
        let (k2, k3) = BG23_KIND[self.bg_mode() as usize];
        for bg in 2..=3isize {
            let k = if bg == 2 { k2 } else { k3 };
            if (bgs & (1u32 << bg)) != 0
                && (k == bkAffine || k == bkExt || k == bkLarge)
                && (self.bgcnt[bg as usize] & 0x40) != 0
                && y % self.mosaic_bg_v() == 0
            {
                self.mos_bgx[(bg - 2) as usize] = self.bgx[(bg - 2) as usize];
                self.mos_bgy[(bg - 2) as usize] = self.bgy[(bg - 2) as usize];
            }
        }
    }

    pub fn render_line(
        &mut self,
        vram: &mut Vram,
        palette: &[u16],
        oam: &mut [u16],
        line3d: &[u32; 256],
        y: isize,
        need_gfx: bool,
    ) {
        if !self.enabled {
            for x in 0..256 {
                self.line[x] = 0;
            }
            return;
        }
        let dm = self.display_mode();
        // (with HD 3D a line showing 3D is composited again after this, from the
        // scratch a reused line would not have: gpu.nim hd_line)
        let cache = self.lc_on && dm == 1 && !need_gfx && y < 192 && !(self.hd_on && self.line3d != l3None);
        let mut key = LineKey::default();
        if cache {
            key = self.line_key(vram, y);
            let yu = y as usize;
            if self.lc_valid[yu]
            && self.lc_key[yu].line_key_eq(&key)
            && (self.line3d == l3None || self.lc_3d[yu] == *line3d)
            && vram.touched_sum(&self.lc_touch[yu]) == self.lc_vsum[yu]
            // a reused line leaves no scratch (bgpix, objpix) to make the
            // host-GPU planes from: only when they are kept too (gpu_paint_line)
            && (!self.gp_on
                || self.line3d == l3None
                || self.gp_valid[yu] && self.gp_key[yu].line_key_eq(&key) && self.gp_vsum[yu] == self.lc_vsum[yu])
            {
                self.latch_mosaic(y);
                self.line = self.lc_line[yu];
                self.lc_reused += 1;
                return;
            }
        }
        if cache {
            for w in self.touch.iter_mut() {
                *w = 0;
            }
        }
        if dm == 1 || need_gfx {
            self.render_gfx(vram, palette, oam, line3d, y);
        }
        match dm {
            0 => {
                for x in 0..256 {
                    self.line[x] = 0x7FFF; // display off: white
                }
            }
            1 => {
                self.line = self.gfx;
            }
            2 => {
                // VRAM display (engine A only): a bank in LCDC mode, 256x192 BGR555
                let bank = VramBank::ALL[((self.dispcnt >> 18) & 3) as usize];
                let src = vram.bank_ptr(bank);
                let base = y * 512;
                for x in 0..256isize {
                    let i = src + (base + x * 2) as usize;
                    self.line[x as usize] = ((vram.mem[i] as u16) | ((vram.mem[i + 1] as u16) << 8)) & 0x7FFF;
                }
            }
            _ => {
                // main-memory display: the line the FIFO delivered (bit 15 unused)
                for x in 0..256 {
                    self.line[x] = self.mmem_line[x] & 0x7FFF;
                }
            }
        }
        let lsb = dm == 1 && self.lsb_on;
        self.apply_master_brightness(lsb);
        if cache && (self.touch[(TOUCH_ALL >> 6) as usize] & (1u64 << (TOUCH_ALL & 63))) == 0 {
            let yu = y as usize;
            self.lc_valid[yu] = true;
            self.lc_key[yu] = key;
            self.lc_touch[yu] = self.touch;
            self.lc_vsum[yu] = vram.touched_sum(&self.touch);
            self.lc_line[yu] = self.line;
            if self.line3d != l3None {
                if self.lc_3d.len() == 0 {
                    self.lc_3d.resize(192, [0u32; 256]);
                }
                self.lc_3d[yu] = *line3d;
            }
        } else if y < 192 {
            self.lc_valid[y as usize] = false; // overlapping banks, capture, other display modes
        }
    }
}
