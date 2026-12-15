//! Port of src/dingbat/nds/mem/vram.nim.
//!
//! Page pointers are `PagePtr` offsets into `mem` (`ZERO_BASE` = the
//! `zero` page, `PAGE_NIL` = nil); `page_bytes` resolves one. The size
//! consts (VRAM_TOTAL .. TOUCH_ALL), `Touch`, the enums, `Vram` and
//! `RegionView` are in types.rs.
//!
//! Each region is a table of 16 KB pages holding a bitmask of the banks
//! mapped there: several banks on one page read OR'd together and a write
//! lands in all of them (GBATEK "DS Memory Control - VRAM").

use crate::nds::*;

pub const PAGE_SHIFT: usize = 14;
pub const PAGE_SIZE: usize = 1 << PAGE_SHIFT;
pub const BANK_SIZE: [usize; 9] =
    [128 * 1024, 128 * 1024, 128 * 1024, 128 * 1024, 64 * 1024, 16 * 1024, 16 * 1024, 32 * 1024, 16 * 1024];
pub const BANK_LCDC: [u32; 9] =
    [0x06800000u32, 0x06820000, 0x06840000, 0x06860000, 0x06880000, 0x06890000, 0x06894000, 0x06898000, 0x068A0000];
pub const REGION_SIZE: [usize; 12] = [
    656 * 1024,
    512 * 1024,
    256 * 1024,
    128 * 1024,
    128 * 1024,
    256 * 1024,
    512 * 1024,
    96 * 1024,
    32 * 1024,
    16 * 1024,
    32 * 1024,
    16 * 1024,
];

pub const fn bank_offsets() -> [usize; 9] {
    let mut result = [0usize; 9];
    let mut acc = 0;
    let mut b = 0;
    while b < 9 {
        result[b] = acc;
        acc += BANK_SIZE[b];
        b += 1;
    }
    result
}

pub const BANK_OFFSET: [usize; 9] = bank_offsets();

#[inline(always)]
pub fn bank_offset(b: VramBank) -> usize {
    BANK_OFFSET[b as usize]
}

impl Vram {
    /// The bytes a `PagePtr` (not nil) points at, to the end of its buffer.
    #[inline(always)]
    pub fn page_bytes(&self, q: PagePtr) -> &[u8] {
        if q == ZERO_BASE as PagePtr { &self.zero[..] } else { &self.mem[q as usize..] }
    }
}

pub fn new_vram() -> Vram {
    let mut result = Vram { mem: zeroed(VRAM_TOTAL), zero: zeroed(PAGE_SIZE), ..Default::default() };
    for &r in VramRegion::ALL {
        let n = REGION_SIZE[r as usize] >> PAGE_SHIFT;
        result.pages[r as usize] = vec![0u16; n];
        result.fast[r as usize] = vec![PAGE_NIL; n];
        result.wfast[r as usize] = vec![PAGE_NIL; n];
        result.pbase[r as usize] = vec![0i32; n];
    }
    result.rebuild_fast();
    result
}

impl Vram {
    pub fn map_bank(&mut self, r: VramRegion, offset: usize, b: VramBank) {
        let first = offset >> PAGE_SHIFT;
        let n = core::cmp::max(1, BANK_SIZE[b as usize] >> PAGE_SHIFT);
        for i in 0..n {
            let p = first + i;
            if p < self.pages[r as usize].len() {
                self.pages[r as usize][p] |= 1u16 << b.ord();
            }
        }
    }

    pub fn remap(&mut self) {
        for &r in VramRegion::ALL {
            for p in self.pages[r as usize].iter_mut() {
                *p = 0;
            }
        }
        self.vramstat = 0;
        // A bank in a texture or palette slot has no CPU address (GBATEK: MST
        // 3; display capture writes only LCDC banks), so its bytes change only
        // with a remap or a write to the slot regions (test harnesses): the
        // 3D renderer reuses its last frame while tex_gen stands.
        self.tex_gen += 1;
        for &b in VramBank::ALL {
            let c = self.cnt[b as usize];
            if (c & 0x80) == 0 {
                continue;
            }
            let mst = c & 7;
            let ofs = ((c >> 3) & 3) as usize;
            let fg_slot = || -> usize { (ofs & 1) * 0x4000 + (ofs >> 1) * 0x10000 };
            match b {
                VramBank::A | VramBank::B | VramBank::C | VramBank::D => match mst {
                    0 => self.map_bank(VramRegion::Lcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as usize, b),
                    1 => self.map_bank(VramRegion::ABg, ofs * 0x20000, b),
                    2 => {
                        if matches!(b, VramBank::A | VramBank::B) {
                            self.map_bank(VramRegion::AObj, (ofs & 1) * 0x20000, b)
                        } else {
                            self.map_bank(VramRegion::Arm7, (ofs & 1) * 0x20000, b);
                            self.vramstat |= if b == VramBank::C { 1u8 } else { 2u8 };
                        }
                    }
                    3 => self.map_bank(VramRegion::Texture, ofs * 0x20000, b),
                    4 => {
                        if b == VramBank::C {
                            self.map_bank(VramRegion::BBg, 0, b)
                        } else if b == VramBank::D {
                            self.map_bank(VramRegion::BObj, 0, b)
                        }
                    }
                    _ => {}
                },
                VramBank::E => match mst {
                    0 => self.map_bank(VramRegion::Lcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as usize, b),
                    1 => self.map_bank(VramRegion::ABg, 0, b),
                    2 => self.map_bank(VramRegion::AObj, 0, b),
                    3 => self.map_bank(VramRegion::TexPal, 0, b),
                    4 => self.map_bank(VramRegion::ABgExtPal, 0, b),
                    _ => {}
                },
                VramBank::F | VramBank::G => match mst {
                    0 => self.map_bank(VramRegion::Lcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as usize, b),
                    1 => self.map_bank(VramRegion::ABg, fg_slot(), b),
                    2 => self.map_bank(VramRegion::AObj, fg_slot(), b),
                    3 => self.map_bank(VramRegion::TexPal, (ofs & 1) * 0x4000 + (ofs >> 1) * 0x10000, b),
                    4 => self.map_bank(VramRegion::ABgExtPal, (ofs & 1) * 0x4000, b),
                    5 => self.map_bank(VramRegion::AObjExtPal, 0, b),
                    _ => {}
                },
                VramBank::H => match mst {
                    0 => self.map_bank(VramRegion::Lcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as usize, b),
                    1 => self.map_bank(VramRegion::BBg, 0, b),
                    2 => self.map_bank(VramRegion::BBgExtPal, 0, b),
                    _ => {}
                },
                VramBank::I => match mst {
                    0 => self.map_bank(VramRegion::Lcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as usize, b),
                    1 => self.map_bank(VramRegion::BBg, 0x8000, b),
                    2 => self.map_bank(VramRegion::BObj, 0, b),
                    3 => self.map_bank(VramRegion::BObjExtPal, 0, b),
                    _ => {}
                },
            }
        }
        self.rebuild_fast();
    }

    pub fn write_cnt(&mut self, b: VramBank, value: u8) {
        if self.cnt[b as usize] == value {
            return;
        }
        self.cnt[b as usize] = value;
        self.remap();
    }

    #[inline]
    pub fn locate(&self, offset: usize, b: VramBank) -> usize {
        bank_offset(b) + (offset & (BANK_SIZE[b as usize] - 1))
    }

    pub fn rebuild_fast(&mut self) {
        let zp: PagePtr = ZERO_BASE as PagePtr;
        self.remap_gen += 1;
        for &r in VramRegion::ALL {
            let r_ = r as usize;
            for p in 0..self.pages[r_].len() {
                let m = self.pages[r_][p];
                if m == 0 {
                    self.fast[r_][p] = zp;
                    self.wfast[r_][p] = PAGE_NIL;
                    self.pbase[r_][p] = ZERO_BASE as i32;
                } else if (m & (m - 1)) == 0 {
                    let mut b: usize = VramBank::A as usize;
                    while (m & (1u16 << b)) == 0 {
                        b += 1;
                    }
                    let i = self.locate(p << PAGE_SHIFT, VramBank::ALL[b]);
                    let q = i as PagePtr;
                    self.fast[r_][p] = q;
                    self.wfast[r_][p] = q;
                    self.pbase[r_][p] = i as i32;
                } else {
                    self.fast[r_][p] = PAGE_NIL;
                    self.wfast[r_][p] = PAGE_NIL;
                    self.pbase[r_][p] = -1;
                }
            }
        }
    }

    pub fn read8(&self, r: VramRegion, offset: usize) -> u8 {
        let o = offset % REGION_SIZE[r as usize];
        let mask = self.pages[r as usize][o >> PAGE_SHIFT];
        if mask == 0 {
            return 0;
        }
        let mut result = 0u8;
        for &b in VramBank::ALL {
            if (mask & (1u16 << b.ord())) != 0 {
                result |= self.mem[self.locate(o, b)];
            }
        }
        result
    }

    #[inline]
    pub fn read16(&self, r: VramRegion, offset: usize) -> u16 {
        let o = offset % REGION_SIZE[r as usize];
        let q = self.fast[r as usize][o >> PAGE_SHIFT];
        if q != PAGE_NIL {
            let i = o & (PAGE_SIZE - 2);
            let pg = self.page_bytes(q);
            return (pg[i] as u16) | ((pg[i + 1] as u16) << 8);
        }
        let mask = self.pages[r as usize][o >> PAGE_SHIFT];
        if mask == 0 {
            return 0;
        }
        if (mask & (mask - 1)) == 0 {
            // one bank: the common case
            for &b in VramBank::ALL {
                if (mask & (1u16 << b.ord())) != 0 {
                    let i = self.locate(o, b);
                    return (self.mem[i] as u16) | ((self.mem[i + 1] as u16) << 8);
                }
            }
        }
        let mut result = 0u16;
        for &b in VramBank::ALL {
            if (mask & (1u16 << b.ord())) != 0 {
                let i = self.locate(o, b);
                result = result | (self.mem[i] as u16) | ((self.mem[i + 1] as u16) << 8);
            }
        }
        result
    }

    #[inline]
    pub fn read32(&self, r: VramRegion, offset: usize) -> u32 {
        (self.read16(r, offset) as u32) | ((self.read16(r, offset + 2) as u32) << 16)
    }

    pub fn write8(&mut self, r: VramRegion, offset: usize, value: u8) {
        if matches!(r, VramRegion::Texture | VramRegion::TexPal) {
            self.tex_gen += 1;
        }
        let o = offset % REGION_SIZE[r as usize];
        let mask = self.pages[r as usize][o >> PAGE_SHIFT];
        if mask == 0 {
            return;
        }
        for &b in VramBank::ALL {
            if (mask & (1u16 << b.ord())) != 0 {
                let i = self.locate(o, b);
                if self.mem[i] != value {
                    self.vgen[i >> BLOCK_SHIFT] += 1;
                    self.mem[i] = value;
                }
            }
        }
    }

    pub fn write16(&mut self, r: VramRegion, offset: usize, value: u16) {
        if matches!(r, VramRegion::Texture | VramRegion::TexPal) {
            self.tex_gen += 1;
        }
        let o = offset % REGION_SIZE[r as usize];
        let pg = o >> PAGE_SHIFT;
        let q = self.wfast[r as usize][pg];
        if q != PAGE_NIL {
            // `q` is never the zero page here (wfast is nil there)
            let p = q as usize + (o & (PAGE_SIZE - 2));
            if ld16(&self.mem, p) != value {
                self.vgen[(self.pbase[r as usize][pg] as usize + (o & (PAGE_SIZE - 2))) >> BLOCK_SHIFT] += 1;
                st16(&mut self.mem, p, value);
            }
            return;
        }
        self.write8(r, offset, value as u8);
        self.write8(r, offset + 1, (value >> 8) as u8);
    }

    pub fn write32(&mut self, r: VramRegion, offset: usize, value: u32) {
        self.write16(r, offset, value as u16);
        self.write16(r, offset + 2, (value >> 16) as u16);
    }
}

pub fn arm9_region(a: u32, offset: &mut usize) -> VramRegion {
    match (a >> 20) & 0xE {
        0x0 => {
            *offset = (a & 0x7FFFF) as usize;
            VramRegion::ABg
        }
        0x2 => {
            *offset = (a & 0x1FFFF) as usize;
            VramRegion::BBg
        }
        0x4 => {
            *offset = (a & 0x3FFFF) as usize;
            VramRegion::AObj
        }
        0x6 => {
            *offset = (a & 0x1FFFF) as usize;
            VramRegion::BObj
        }
        _ => {
            *offset = (a & 0xFFFFF) as usize % (656 * 1024);
            VramRegion::Lcdc
        }
    }
}

impl Vram {
    #[inline]
    pub fn page_banks(&self, r: VramRegion, page: usize) -> u16 {
        self.pages[r as usize][page]
    }

    /// Nim returns a pointer to the bank's first byte; here its index in `v.mem`.
    pub fn bank_ptr(&self, b: VramBank) -> usize {
        bank_offset(b)
    }

    // ---------------------------------------------------------------------------
    // Renderer access

    #[inline]
    pub fn view(&self, r: VramRegion) -> RegionView {
        RegionView { mask: REGION_SIZE[r as usize] - 1, region: r }
    }
}

impl RegionView {
    #[inline(always)]
    pub fn mark_all(&self, touch: &mut Touch) {
        touch[TOUCH_ALL >> 6] |= 1u64 << (TOUCH_ALL & 63);
    }

    /// `mark` for a page whose `fast` entry `q` is not nil: `pbase` holds the
    /// same value there (rebuild_fast sets both), so the block comes from `q`.
    #[inline(always)]
    fn mark_page(&self, touch: &mut Touch, q: PagePtr, o: usize) {
        let b = (q as usize + (o & (PAGE_SIZE - 1))) >> BLOCK_SHIFT;
        touch[b >> 6] |= 1u64 << (b & 63);
    }

    #[inline(always)]
    pub fn rd8(&self, v: &Vram, touch: &mut Touch, offset: usize) -> u8 {
        let o = offset & self.mask;
        let q = v.fast[self.region as usize][o >> PAGE_SHIFT];
        if q != PAGE_NIL {
            self.mark_page(touch, q, o);
            let i = o & (PAGE_SIZE - 1);
            if q == ZERO_BASE as PagePtr { v.zero[i] } else { v.mem[q as usize + i] }
        } else {
            self.mark_all(touch);
            v.read8(self.region, o)
        }
    }

    #[inline(always)]
    pub fn rd16(&self, v: &Vram, touch: &mut Touch, offset: usize) -> u16 {
        let o = offset & self.mask;
        let q = v.fast[self.region as usize][o >> PAGE_SHIFT];
        if q != PAGE_NIL {
            self.mark_page(touch, q, o);
            let i = o & (PAGE_SIZE - 2);
            if q == ZERO_BASE as PagePtr { ld16(&v.zero, i) } else { ld16(&v.mem, q as usize + i) }
        } else {
            self.mark_all(touch);
            v.read16(self.region, o)
        }
    }

    #[inline]
    pub fn rd32(&self, v: &Vram, touch: &mut Touch, offset: usize) -> u32 {
        let o = offset & self.mask;
        let q = v.fast[self.region as usize][o >> PAGE_SHIFT];
        if q != PAGE_NIL {
            self.mark_page(touch, q, o);
            let i = o & (PAGE_SIZE - 4);
            if q == ZERO_BASE as PagePtr { ld32(&v.zero, i) } else { ld32(&v.mem, q as usize + i) }
        } else {
            self.mark_all(touch);
            (v.read16(self.region, o) as u32) | ((v.read16(self.region, o + 2) as u32) << 16)
        }
    }

    #[inline]
    pub fn fetch8(&self, v: &Vram, touch: &mut Touch, offset: usize, dst: &mut [u8; 8]) {
        let o = offset & self.mask;
        let q = v.fast[self.region as usize][o >> PAGE_SHIFT];
        if q != PAGE_NIL {
            self.mark_page(touch, q, o);
            let i = o & (PAGE_SIZE - 8);
            dst.copy_from_slice(&v.page_bytes(q)[i..i + 8]);
        } else {
            self.mark_all(touch);
            for k in 0..8 {
                dst[k] = v.read8(self.region, o + k);
            }
        }
    }
}

impl Vram {
    pub fn touched_sum(&self, t: &Touch) -> u64 {
        let mut result = 0u64;
        for wi in 0..TOUCH_WORDS {
            let mut m = t[wi];
            while m != 0 {
                let b = wi * 64 + m.trailing_zeros() as usize;
                if b < VRAM_BLOCKS {
                    result += self.vgen[b] as u64;
                }
                m = m & (m - 1);
            }
        }
        result
    }

    pub fn lcdc_mapped(&self, b: VramBank) -> bool {
        (self.cnt[b as usize] & 0x87) == 0x80
    }
}
