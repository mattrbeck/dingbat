//! Port of src/dingbat/nds/mem/vram.nim.
//!
//! PORT: page pointers are `PagePtr` offsets into `mem` (`ZERO_BASE` = the
//! `zero` page, `PAGE_NIL` = nil); `page_bytes` resolves one. The size
//! consts (VRAM_TOTAL .. TOUCH_ALL), `Touch`, the enums, `Vram` and
//! `RegionView` are in types.rs.

use crate::nds::*;

pub const PAGE_SHIFT: isize = 14;
pub const PAGE_SIZE: isize = 1 << PAGE_SHIFT;
pub const BANK_SIZE: [isize; 9] = [
    128 * 1024, 128 * 1024, 128 * 1024, 128 * 1024,
    64 * 1024, 16 * 1024, 16 * 1024, 32 * 1024, 16 * 1024,
];
pub const BANK_LCDC: [u32; 9] = [
    0x06800000u32, 0x06820000, 0x06840000, 0x06860000,
    0x06880000, 0x06890000, 0x06894000, 0x06898000, 0x068A0000,
];
pub const REGION_SIZE: [isize; 12] = [
    656 * 1024, 512 * 1024, 256 * 1024, 128 * 1024,
    128 * 1024, 256 * 1024, 512 * 1024, 96 * 1024,
    32 * 1024, 16 * 1024, 32 * 1024, 16 * 1024,
];

pub const fn bank_offsets() -> [isize; 9] {
    let mut result = [0isize; 9];
    let mut acc = 0;
    let mut b = 0;
    while b < 9 {
        result[b] = acc;
        acc += BANK_SIZE[b];
        b += 1;
    }
    result
}

pub const BANK_OFFSET: [isize; 9] = bank_offsets();

#[inline(always)]
pub fn bank_offset(b: VramBank) -> isize {
    BANK_OFFSET[b as usize]
}

/// PORT: the bytes a `PagePtr` (not nil) points at, to the end of its buffer.
#[inline(always)]
pub fn page_bytes(v: &Vram, q: PagePtr) -> &[u8] {
    if q == ZERO_BASE as PagePtr { &v.zero[..] } else { &v.mem[q as usize..] }
}

pub fn new_vram() -> Vram {
    let mut result = Vram {
        mem: zeroed(VRAM_TOTAL as usize),
        zero: zeroed(PAGE_SIZE as usize),
        ..Default::default()
    };
    for &r in VramRegion::ALL {
        let n = (REGION_SIZE[r as usize] >> PAGE_SHIFT) as usize;
        result.pages[r as usize] = vec![0u16; n];
        result.fast[r as usize] = vec![PAGE_NIL; n];
        result.wfast[r as usize] = vec![PAGE_NIL; n];
        result.pbase[r as usize] = vec![0i32; n];
    }
    rebuild_fast(&mut result);
    result
}

pub fn map_bank(v: &mut Vram, r: VramRegion, offset: isize, b: VramBank) {
    let first = offset >> PAGE_SHIFT;
    let n = core::cmp::max(1, BANK_SIZE[b as usize] >> PAGE_SHIFT);
    for i in 0..n {
        let p = first + i;
        if p < v.pages[r as usize].len() as isize {
            v.pages[r as usize][p as usize] = v.pages[r as usize][p as usize] | (1u16 << b.ord());
        }
    }
}

pub fn remap(v: &mut Vram) {
    for &r in VramRegion::ALL {
        for p in v.pages[r as usize].iter_mut() {
            *p = 0;
        }
    }
    v.vramstat = 0;
    v.tex_gen += 1;
    for &b in VramBank::ALL {
        let c = v.cnt[b as usize];
        if (c & 0x80) == 0 {
            continue;
        }
        let mst = (c & 7) as isize;
        let ofs = ((c >> 3) & 3) as isize;
        let fg_slot = || -> isize { (ofs & 1) * 0x4000 + (ofs >> 1) * 0x10000 };
        match b {
            vbA | vbB | vbC | vbD => match mst {
                0 => map_bank(v, vrLcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as isize, b),
                1 => map_bank(v, vrABg, ofs * 0x20000, b),
                2 => {
                    if matches!(b, vbA | vbB) {
                        map_bank(v, vrAObj, (ofs & 1) * 0x20000, b)
                    } else {
                        map_bank(v, vrArm7, (ofs & 1) * 0x20000, b);
                        v.vramstat = v.vramstat | (if b == vbC { 1u8 } else { 2u8 });
                    }
                }
                3 => map_bank(v, vrTexture, ofs * 0x20000, b),
                4 => {
                    if b == vbC {
                        map_bank(v, vrBBg, 0, b)
                    } else if b == vbD {
                        map_bank(v, vrBObj, 0, b)
                    }
                }
                _ => {}
            },
            vbE => match mst {
                0 => map_bank(v, vrLcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as isize, b),
                1 => map_bank(v, vrABg, 0, b),
                2 => map_bank(v, vrAObj, 0, b),
                3 => map_bank(v, vrTexPal, 0, b),
                4 => map_bank(v, vrABgExtPal, 0, b),
                _ => {}
            },
            vbF | vbG => match mst {
                0 => map_bank(v, vrLcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as isize, b),
                1 => map_bank(v, vrABg, fg_slot(), b),
                2 => map_bank(v, vrAObj, fg_slot(), b),
                3 => map_bank(v, vrTexPal, (ofs & 1) * 0x4000 + (ofs >> 1) * 0x10000, b),
                4 => map_bank(v, vrABgExtPal, (ofs & 1) * 0x4000, b),
                5 => map_bank(v, vrAObjExtPal, 0, b),
                _ => {}
            },
            vbH => match mst {
                0 => map_bank(v, vrLcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as isize, b),
                1 => map_bank(v, vrBBg, 0, b),
                2 => map_bank(v, vrBBgExtPal, 0, b),
                _ => {}
            },
            vbI => match mst {
                0 => map_bank(v, vrLcdc, (BANK_LCDC[b as usize] - 0x06800000u32) as isize, b),
                1 => map_bank(v, vrBBg, 0x8000, b),
                2 => map_bank(v, vrBObj, 0, b),
                3 => map_bank(v, vrBObjExtPal, 0, b),
                _ => {}
            },
        }
    }
    rebuild_fast(v);
}

pub fn write_cnt(v: &mut Vram, b: VramBank, value: u8) {
    if v.cnt[b as usize] == value {
        return;
    }
    v.cnt[b as usize] = value;
    remap(v);
}

#[inline]
pub fn locate(v: &Vram, r: VramRegion, offset: isize, b: VramBank) -> isize {
    bank_offset(b) + (offset & (BANK_SIZE[b as usize] - 1))
}

pub fn rebuild_fast(v: &mut Vram) {
    let zp: PagePtr = ZERO_BASE as PagePtr;
    v.remap_gen += 1;
    for &r in VramRegion::ALL {
        let r_ = r as usize;
        for p in 0..v.pages[r_].len() {
            let m = v.pages[r_][p];
            if m == 0 {
                v.fast[r_][p] = zp;
                v.wfast[r_][p] = PAGE_NIL;
                v.pbase[r_][p] = ZERO_BASE as i32;
            } else if (m & (m - 1)) == 0 {
                let mut b: usize = vbA as usize;
                while (m & (1u16 << b)) == 0 {
                    b += 1;
                }
                let i = locate(v, r, (p as isize) << PAGE_SHIFT, VramBank::ALL[b]);
                let q = i as PagePtr;
                v.fast[r_][p] = q;
                v.wfast[r_][p] = q;
                v.pbase[r_][p] = i as i32;
            } else {
                v.fast[r_][p] = PAGE_NIL;
                v.wfast[r_][p] = PAGE_NIL;
                v.pbase[r_][p] = -1;
            }
        }
    }
}

pub fn read8(v: &Vram, r: VramRegion, offset: isize) -> u8 {
    let o = offset % REGION_SIZE[r as usize];
    let mask = v.pages[r as usize][(o >> PAGE_SHIFT) as usize];
    if mask == 0 {
        return 0;
    }
    let mut result = 0u8;
    for &b in VramBank::ALL {
        if (mask & (1u16 << b.ord())) != 0 {
            result = result | v.mem[locate(v, r, o, b) as usize];
        }
    }
    result
}

#[inline]
pub fn read16(v: &Vram, r: VramRegion, offset: isize) -> u16 {
    let o = offset % REGION_SIZE[r as usize];
    let q = v.fast[r as usize][(o >> PAGE_SHIFT) as usize];
    if q != PAGE_NIL {
        let i = (o & (PAGE_SIZE - 2)) as usize;
        let pg = page_bytes(v, q);
        return (pg[i] as u16) | ((pg[i + 1] as u16) << 8);
    }
    let mask = v.pages[r as usize][(o >> PAGE_SHIFT) as usize];
    if mask == 0 {
        return 0;
    }
    if (mask & (mask - 1)) == 0 {
        // one bank: the common case
        for &b in VramBank::ALL {
            if (mask & (1u16 << b.ord())) != 0 {
                let i = locate(v, r, o, b) as usize;
                return (v.mem[i] as u16) | ((v.mem[i + 1] as u16) << 8);
            }
        }
    }
    let mut result = 0u16;
    for &b in VramBank::ALL {
        if (mask & (1u16 << b.ord())) != 0 {
            let i = locate(v, r, o, b) as usize;
            result = result | (v.mem[i] as u16) | ((v.mem[i + 1] as u16) << 8);
        }
    }
    result
}

#[inline]
pub fn read32(v: &Vram, r: VramRegion, offset: isize) -> u32 {
    (read16(v, r, offset) as u32) | ((read16(v, r, offset + 2) as u32) << 16)
}

pub fn write8(v: &mut Vram, r: VramRegion, offset: isize, value: u8) {
    if matches!(r, vrTexture | vrTexPal) {
        v.tex_gen += 1;
    }
    let o = offset % REGION_SIZE[r as usize];
    let mask = v.pages[r as usize][(o >> PAGE_SHIFT) as usize];
    if mask == 0 {
        return;
    }
    for &b in VramBank::ALL {
        if (mask & (1u16 << b.ord())) != 0 {
            let i = locate(v, r, o, b) as usize;
            if v.mem[i] != value {
                v.vgen[i >> BLOCK_SHIFT] += 1;
                v.mem[i] = value;
            }
        }
    }
}

pub fn write16(v: &mut Vram, r: VramRegion, offset: isize, value: u16) {
    if matches!(r, vrTexture | vrTexPal) {
        v.tex_gen += 1;
    }
    let o = offset % REGION_SIZE[r as usize];
    let pg = (o >> PAGE_SHIFT) as usize;
    let q = v.wfast[r as usize][pg];
    if q != PAGE_NIL {
        // PORT: `q` is never the zero page here (wfast is nil there)
        let p = q as usize + (o & (PAGE_SIZE - 2)) as usize;
        if ld16(&v.mem, p) != value {
            v.vgen[((v.pbase[r as usize][pg] as isize + (o & (PAGE_SIZE - 2))) >> BLOCK_SHIFT) as usize] += 1;
            st16(&mut v.mem, p, value);
        }
        return;
    }
    write8(v, r, offset, value as u8);
    write8(v, r, offset + 1, (value >> 8) as u8);
}

pub fn write32(v: &mut Vram, r: VramRegion, offset: isize, value: u32) {
    write16(v, r, offset, value as u16);
    write16(v, r, offset + 2, (value >> 16) as u16);
}

pub fn arm9_region(a: u32, offset: &mut isize) -> VramRegion {
    match (a >> 20) & 0xE {
        0x0 => {
            *offset = (a & 0x7FFFF) as isize;
            vrABg
        }
        0x2 => {
            *offset = (a & 0x1FFFF) as isize;
            vrBBg
        }
        0x4 => {
            *offset = (a & 0x3FFFF) as isize;
            vrAObj
        }
        0x6 => {
            *offset = (a & 0x1FFFF) as isize;
            vrBObj
        }
        _ => {
            *offset = (a & 0xFFFFF) as isize % (656 * 1024);
            vrLcdc
        }
    }
}

#[inline]
pub fn page_banks(v: &Vram, r: VramRegion, page: isize) -> u16 {
    v.pages[r as usize][page as usize]
}

/// PORT: Nim returns a pointer to the bank's first byte; here its index in `v.mem`.
pub fn bank_ptr(v: &Vram, b: VramBank) -> usize {
    bank_offset(b) as usize
}

// ---------------------------------------------------------------------------
// Renderer access

#[inline]
pub fn view(v: &Vram, r: VramRegion) -> RegionView {
    RegionView { mask: REGION_SIZE[r as usize] - 1, region: r }
}

#[inline(always)]
pub fn mark(w: &RegionView, v: &Vram, touch: &mut Touch, o: isize) {
    let b = (v.pbase[w.region as usize][(o >> PAGE_SHIFT) as usize] as isize + (o & (PAGE_SIZE - 1))) >> BLOCK_SHIFT;
    touch[(b >> 6) as usize] = touch[(b >> 6) as usize] | (1u64 << (b & 63));
}

#[inline(always)]
pub fn mark_all(w: &RegionView, touch: &mut Touch) {
    touch[(TOUCH_ALL >> 6) as usize] = touch[(TOUCH_ALL >> 6) as usize] | (1u64 << (TOUCH_ALL & 63));
}

#[inline]
pub fn rd8(w: &RegionView, v: &Vram, touch: &mut Touch, offset: isize) -> u8 {
    let o = offset & w.mask;
    let q = v.fast[w.region as usize][(o >> PAGE_SHIFT) as usize];
    if q != PAGE_NIL {
        mark(w, v, touch, o);
        page_bytes(v, q)[(o & (PAGE_SIZE - 1)) as usize]
    } else {
        mark_all(w, touch);
        read8(v, w.region, o)
    }
}

#[inline]
pub fn rd16(w: &RegionView, v: &Vram, touch: &mut Touch, offset: isize) -> u16 {
    let o = offset & w.mask;
    let q = v.fast[w.region as usize][(o >> PAGE_SHIFT) as usize];
    if q != PAGE_NIL {
        mark(w, v, touch, o);
        ld16(page_bytes(v, q), (o & (PAGE_SIZE - 2)) as usize)
    } else {
        mark_all(w, touch);
        read16(v, w.region, o)
    }
}

#[inline]
pub fn rd32(w: &RegionView, v: &Vram, touch: &mut Touch, offset: isize) -> u32 {
    let o = offset & w.mask;
    let q = v.fast[w.region as usize][(o >> PAGE_SHIFT) as usize];
    if q != PAGE_NIL {
        mark(w, v, touch, o);
        ld32(page_bytes(v, q), (o & (PAGE_SIZE - 4)) as usize)
    } else {
        mark_all(w, touch);
        (read16(v, w.region, o) as u32) | ((read16(v, w.region, o + 2) as u32) << 16)
    }
}

#[inline]
pub fn fetch8(w: &RegionView, v: &Vram, touch: &mut Touch, offset: isize, dst: &mut [u8; 8]) {
    let o = offset & w.mask;
    let q = v.fast[w.region as usize][(o >> PAGE_SHIFT) as usize];
    if q != PAGE_NIL {
        mark(w, v, touch, o);
        let i = (o & (PAGE_SIZE - 8)) as usize;
        dst.copy_from_slice(&page_bytes(v, q)[i..i + 8]);
    } else {
        mark_all(w, touch);
        for k in 0..=7 {
            dst[k] = read8(v, w.region, o + k as isize);
        }
    }
}

pub fn touched_sum(v: &Vram, t: &Touch) -> u64 {
    let mut result = 0u64;
    for wi in 0..TOUCH_WORDS {
        let mut m = t[wi];
        while m != 0 {
            let b = wi * 64 + m.trailing_zeros() as usize;
            if b < VRAM_BLOCKS {
                result += v.vgen[b] as u64;
            }
            m = m & (m - 1);
        }
    }
    result
}

pub fn lcdc_mapped(v: &Vram, b: VramBank) -> bool {
    (v.cnt[b as usize] & 0x87) == 0x80
}
