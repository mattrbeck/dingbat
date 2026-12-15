//! Port of src/dingbat/nds/timing.nim.
//!
//! What each code fetch and data access costs, in master cycles (the ARM9
//! clock; a bus cycle is two). GBATEK "DS Memory Timings", in bus cycles:
//!
//! ```text
//! NDS7/CODE          N32 S32 N16 S16    NDS9/CODE            N32  N16
//! Main RAM             9   2   8   1    Main RAM (uncached)    9  4.5
//! WRAM,BIOS,I/O,OAM    1   1   1   1    WRAM,BIOS,I/O,OAM      4    2
//! VRAM,Palette         2   2   1   1    VRAM,Palette           5  2.5
//! GBA ROM             16  12  10   6    GBA ROM               19  9.5
//!                                       TCM, cache hit       0.5  0.5
//! NDS7/DATA                             NDS9/DATA            N32 S32 N16 S16
//! Main RAM            10   2   9   1    Main RAM              10   2   9   1
//! WRAM,BIOS,I/O,OAM    1   1   1   1    WRAM,BIOS,I/O,OAM      4   1   4   1
//! VRAM,Palette         1   2   1   1    VRAM,Palette           5   2   4   1
//! GBA ROM             15  12   9   6    GBA ROM               19  12  13   6
//! GBA RAM              9  10   9  10    GBA RAM               13  10  13  10
//! cache miss: BIOS 11, Main RAM 23
//! ```
//!
//! ARM9 opcode fetches are always nonsequential 32-bit (a Thumb pair shares
//! one); data may be sequential (LDM/STM/LDRD after the first word). NDS9/DATA
//! values are whole load/store times (arm/cpu.rs single_access, bus9.rs
//! overlap9). An ARM7 opcode fetch after a data access is nonsequential
//! (bus7.rs break_fetch7). The GBA-slot rows are EXMEMCNT's default times; the
//! rows are formulas over SlotTiming (slot_timing). Cache behaviour:
//! docs/nds/cache.md.
//!
//! Assumed, with no GBATEK figure: a code-cache line fill costs what a
//! data-cache one does; a write to cached/buffered main RAM costs one bus
//! cycle (the write buffer absorbs it, WBUF_WRITE); an ARM9 branch costs two
//! extra cycles for the pipeline refill (BRANCH9); the ARM7's refill is one
//! extra sequential fetch at the target (ARM7TDMI: branch = 2S + 1N).

use crate::nds::*;

pub const NO_ADDR: u32 = 0xFFFF_FFF0;
pub const IC_ONE: u16 = 0x100;

// ARM9 code fetch, master cycles: GBATEK's NDS9/CODE N32 (its 3-cycle
// nonsequential penalty already included).
pub const CODE9_MAIN: i64 = 18;
pub const CODE9_FAST: i64 = 8;
pub const CODE9_VRAM: i64 = 10;
pub const FILL_MAIN: i64 = 46;
pub const FILL_BIOS: i64 = 22;
pub const BRANCH9: i64 = 2;
pub const WBUF_WRITE: i64 = 2;

/// GBA-slot access times in bus cycles from a CPU's own EXMEMCNT bits 0-4
/// (GBATEK "DS Memory Control - Cartridges and Main RAM": first access
/// 10/8/6/18, second 6/4, SRAM 10/8/6/18). A halfword is the first (N) or
/// second (S) time, a word two halfwords; ARM9 nonsequential accesses add the
/// 3-cycle penalty and ARM7 nonsequential data is 1 cycle faster (both as the
/// table above shows). SRAM is an 8-bit bus with one access per load or store
/// whatever its width (GBA RAM N32 = N16).
pub fn slot_timing(exmem: u16) -> SlotTiming {
    const FIRST: [i64; 4] = [10, 8, 6, 18];
    SlotTiming {
        ram: FIRST[(exmem & 3) as usize],
        rom_n: FIRST[((exmem >> 2) & 3) as usize],
        rom_s: if (exmem & 0x10) != 0 { 4 } else { 6 },
    }
}

impl SlotTiming {
    #[inline]
    pub fn slot_rom(&self, width: isize, seq: bool) -> i64 {
        if width == 32 {
            if seq { 2 * self.rom_s } else { self.rom_n + self.rom_s }
        } else {
            if seq { self.rom_s } else { self.rom_n }
        }
    }
}

impl TagCache {
    /// Sets of a cache of `size` bytes: four ways of 32-byte lines.
    pub const fn sets_of(size: usize) -> usize {
        size / (32 * 4)
    }

    pub fn init_cache(&mut self, size: usize) {
        let sets = Self::sets_of(size);
        assert!(sets <= TAG_SETS);
        self.tags.fill(0);
        self.rr.fill(0);
        self.set_mask = (sets - 1) as u32;
        self.last = 0;
    }

    pub fn invalidate(&mut self) {
        for t in self.tags.iter_mut() {
            *t = 0;
        }
        self.last = 0;
    }

    pub fn clear_slot(&mut self, i: usize) {
        if self.last == self.tags[i] {
            self.last = 0;
        }
        self.tags[i] = 0;
    }

    /// `a`'s set. The second mask is the arrays' size: no index made from a
    /// set needs a bounds check.
    #[inline(always)]
    fn set_of(&self, a: u32) -> usize {
        ((a >> 5) & self.set_mask) as usize & (TAG_SETS - 1)
    }

    /// The slot holding `a`'s line, if cached.
    pub fn find_slot(&self, a: u32) -> Option<usize> {
        let tag = (a >> 5) + 1;
        let s = self.set_of(a) * 4;
        let w: &[u32; 4] = self.tags[s..s + 4].try_into().unwrap();
        w.iter().position(|&t| t == tag).map(|i| s + i)
    }

    /// The set's four tags hold `tag` (one bounds check for the set).
    #[inline(always)]
    fn set_has(&self, s: usize, tag: u32) -> bool {
        let w: &[u32; 4] = self.tags[s..s + 4].try_into().unwrap();
        w[0] == tag || w[1] == tag || w[2] == tag || w[3] == tag
    }

    pub fn set_index_slot(&self, v: u32) -> usize {
        ((v >> 5) & self.set_mask) as usize * 4 + (v >> 30) as usize
    }

    #[inline]
    pub fn set_slots(&self, line: u32) -> usize {
        (line & self.set_mask) as usize * 4
    }

    #[inline(never)]
    pub fn lookup_slow(&mut self, a: u32, allocate: bool) -> bool {
        let tag = (a >> 5) + 1;
        let set = self.set_of(a);
        let s = set * 4;
        if self.set_has(s, tag) {
            self.last = tag;
            return true;
        }
        if allocate {
            self.victim = s + (self.rr[set] & 3) as usize;
            self.tags[self.victim] = tag;
            self.rr[set] = (self.rr[set] + 1) & 3;
            self.last = tag;
        }
        false
    }

    #[inline]
    pub fn hit_line(&mut self, a: u32) -> bool {
        let tag = (a >> 5) + 1;
        let s = self.set_of(a) * 4;
        if self.set_has(s, tag) {
            self.last = tag;
            return true;
        }
        false
    }

    #[inline(always)]
    pub fn lookup(&mut self, a: u32, allocate: bool) -> bool {
        (a >> 5) + 1 == self.last || self.lookup_slow(a, allocate)
    }
}

impl MemTiming {
    pub fn init_timing(&mut self) {
        self.icache.init_cache(ICACHE_BYTES);
        self.dcache.init_cache(DCACHE_BYTES);
        self.slot_of.fill(0);
    }
}

impl Cp15 {
    pub fn region_of(&self, a: u32) -> isize {
        let result: isize = -1;
        for i in (0..8isize).rev() {
            let r = self.prot_regions[i as usize];
            if (r & 1) == 0 {
                continue;
            }
            let bits = ((r >> 1) & 0x1F) + 1;
            let size = if bits >= 32 { 0u64 } else { 1u64 << bits };
            let base = r & 0xFFFF_F000u32;
            if size == 0 || ((a as u64) >= (base as u64) && (a as u64) < (base as u64) + size) {
                return i;
            }
        }
        result
    }
}

pub const PERM_PRIV_R: u8 = 1;
pub const PERM_PRIV_W: u8 = 2;
pub const PERM_USER_R: u8 = 4;
pub const PERM_USER_W: u8 = 8;
pub const PERM_ALL: u8 = 15;
pub const PERM_MIXED: u8 = 0x80;

/// GBATEK "ARM CP15 Protection Unit": AP 1 = privileged R/W, 2 = + user R,
/// 3 = R/W for both, 5 = privileged R, 6 = R for both; 0 and the reserved
/// values grant nothing.
pub fn ap_bits(ap: u32) -> u8 {
    match ap {
        1 => PERM_PRIV_R | PERM_PRIV_W,
        2 => PERM_PRIV_R | PERM_PRIV_W | PERM_USER_R,
        3 => PERM_ALL,
        5 => PERM_PRIV_R,
        6 => PERM_PRIV_R | PERM_USER_R,
        _ => 0,
    }
}

impl Cp15 {
    /// Rights at `a` with the unit on: those of the highest enabled region
    /// holding it; outside every region (the background region) none (GBATEK).
    pub fn perm_slow(&self, a: u32, code: bool) -> u8 {
        let r = self.region_of(a);
        if r < 0 {
            return 0;
        }
        ap_bits(((if code { self.code_perm } else { self.data_perm }) >> ((r * 4) as u32)) & 15)
    }

    pub fn perm_span(&self, lo: u64, hi: u64, code: bool) -> u8 {
        for i in 0..8usize {
            let r = self.prot_regions[i];
            if (r & 1) == 0 {
                continue;
            }
            let bits = ((r >> 1) & 0x1F) + 1;
            if bits >= 32 {
                continue;
            }
            let base = (r & 0xFFFF_F000u32) as u64;
            let stop = base + (1u64 << bits);
            if (base > lo && base < hi) || (stop > lo && stop < hi) {
                return PERM_MIXED;
            }
        }
        self.perm_slow(lo as u32, code)
    }
}

impl MemTiming {
    /// A control register (c1) write changes only the enables: the ARM9 BIOS
    /// turns the protection unit off and on around each pass of some loops
    /// (thousands of times a frame in "The Strongest Demo"), so this must not
    /// rebuild the tables.
    pub fn update_control(&mut self, cp: &Cp15) {
        self.pu_on = (cp.control & 1) != 0;
        self.ic_on = self.pu_on && (cp.control & (1u32 << 12)) != 0;
        self.dc_on = self.pu_on && (cp.control & (1u32 << 2)) != 0;
    }

    pub fn update_regions(&mut self, cp: &Cp15) {
        self.update_control(cp);
        for top in 0..256usize {
            let a = if top == 0xFF { 0xFFFF_0000u32 } else { (top as u32) << 24 };
            // classify(a, t.icode[top], t.idata[top], t.ibuf[top])
            let r = cp.region_of(a);
            self.icode[top] = r >= 0 && ((cp.icache_cfg >> (r as u32)) & 1) != 0;
            self.idata[top] = r >= 0 && ((cp.dcache_cfg >> (r as u32)) & 1) != 0;
            self.ibuf[top] = r >= 0 && ((cp.wbuf_cfg >> (r as u32)) & 1) != 0;
            let lo = (top as u64) << 24;
            self.dperm[top] = cp.perm_span(lo, lo + 0x100_0000, false);
            self.cperm[top] = cp.perm_span(lo, lo + 0x100_0000, true);
        }
        let mut page_region = [0i8; 4096];
        for p in page_region.iter_mut() {
            *p = -1;
        }
        for i in 0..8usize {
            let r = cp.prot_regions[i];
            if (r & 1) == 0 {
                continue;
            }
            let bits = ((r >> 1) & 0x1F) + 1;
            let base = (r & 0xFFFF_F000u32) as u64;
            let stop = if bits >= 32 { 0x1_0000_0000u64 } else { base + (1u64 << bits) };
            let lo = core::cmp::max(base, 0x0200_0000u64);
            let hi = core::cmp::min(stop, 0x0300_0000u64);
            if lo >= hi {
                continue;
            }
            page_region[((lo - 0x0200_0000u64) >> 12) as usize..((hi - 0x0200_0000u64) >> 12) as usize].fill(i as i8);
        }
        // Nim array[-1..7, uint8]: index with (i + 1)
        let mut rd = [0u8; 9];
        let mut rc = [0u8; 9];
        for i in -1..8isize {
            if i < 0 {
                rd[(i + 1) as usize] = 0;
                rc[(i + 1) as usize] = 0;
            } else {
                rd[(i + 1) as usize] = ap_bits((cp.data_perm >> ((i * 4) as u32)) & 15);
                rc[(i + 1) as usize] = ap_bits((cp.code_perm >> ((i * 4) as u32)) & 15);
            }
        }
        for p in 0..4096usize {
            let r = page_region[p] as isize;
            self.mcode[p] = r >= 0 && ((cp.icache_cfg >> (r as u32)) & 1) != 0;
            self.mdata[p] = r >= 0 && ((cp.dcache_cfg >> (r as u32)) & 1) != 0;
            self.mbuf[p] = r >= 0 && ((cp.wbuf_cfg >> (r as u32)) & 1) != 0;
            self.mdperm[p] = rd[(r + 1) as usize];
            self.mcperm[p] = rc[(r + 1) as usize];
        }
    }

    #[inline]
    pub fn allowed(&self, cp: &Cp15, a: u32, need: u8, code: bool) -> bool {
        if !self.pu_on {
            return true;
        }
        let mut p = if (a >> 24) == 2 {
            if code { self.mcperm[((a >> 12) & 0xFFF) as usize] } else { self.mdperm[((a >> 12) & 0xFFF) as usize] }
        } else if code {
            self.cperm[(a >> 24) as usize]
        } else {
            self.dperm[(a >> 24) as usize]
        };
        if p == PERM_MIXED {
            p = cp.perm_slow(a, code);
        }
        (p & need) != 0
    }

    #[inline(always)]
    pub fn code_cachable(&self, a: u32) -> bool {
        if (a >> 24) == 2 { self.mcode[((a >> 12) & 0xFFF) as usize] } else { self.icode[(a >> 24) as usize] }
    }
    #[inline(always)]
    pub fn data_cachable(&self, a: u32) -> bool {
        if (a >> 24) == 2 { self.mdata[((a >> 12) & 0xFFF) as usize] } else { self.idata[(a >> 24) as usize] }
    }
    #[inline(always)]
    pub fn data_buffered(&self, a: u32) -> bool {
        if (a >> 24) == 2 { self.mbuf[((a >> 12) & 0xFFF) as usize] } else { self.ibuf[(a >> 24) as usize] }
    }
}

#[inline]
pub fn code9_uncached(top: u32, st: &SlotTiming) -> i64 {
    match top {
        0x02 => CODE9_MAIN,
        0x05 | 0x06 => CODE9_VRAM,
        0x08 | 0x09 => 2 * (st.slot_rom(32, false) + 3),
        0x0A => 2 * (st.ram + 3),
        _ => CODE9_FAST,
    }
}

#[inline]
pub fn data9(top: u32, width: isize, seq: bool, st: &SlotTiming) -> i64 {
    match top {
        0x02 => {
            if width == 32 {
                if seq { 4 } else { 20 }
            } else {
                if seq { 2 } else { 18 }
            }
        }
        0x05 | 0x06 => {
            if width == 32 {
                if seq { 4 } else { 10 }
            } else {
                if seq { 2 } else { 8 }
            }
        }
        0x08 | 0x09 => 2 * (st.slot_rom(width, seq) + (if seq { 0 } else { 3 })),
        0x0A => 2 * (st.ram + (if seq { 0 } else { 3 })),
        _ => {
            if seq {
                2
            } else {
                8
            }
        }
    }
}

#[inline]
pub fn code7(top: u32, width: isize, seq: bool, st: &SlotTiming) -> i64 {
    match top {
        0x02 => {
            if width == 32 {
                if seq { 4 } else { 18 }
            } else {
                if seq { 2 } else { 16 }
            }
        }
        0x06 => {
            if width == 32 {
                4
            } else {
                2
            }
        }
        0x08 | 0x09 => 2 * st.slot_rom(width, seq),
        0x0A => 2 * st.ram,
        _ => 2,
    }
}

/// ARM7 access to the wifi regions: WIFIWAITCNT's times per halfword (GBATEK
/// "DS Wifi Unused Registers"): WS0 (4800000h-4807FFFh, the RAM) N =
/// 10/8/6/18, S = 6/4; WS1 (4808000h-480FFFFh, the registers) N = 10/8/6/18,
/// S = 10/4; a word is two halfwords (arm7_timing; docs/nds/accuracy.md,
/// docs/dev/oracles.md). Above 4810000h address bit 15 is Assumed to pick the
/// same way.
#[inline]
pub fn wifi7(cnt: u16, a: u32, width: isize, seq: bool) -> i64 {
    const FIRST: [i64; 4] = [10, 8, 6, 18];
    let ws1 = (a & 0x8000u32) != 0;
    let n = if ws1 { FIRST[((cnt >> 3) & 3) as usize] } else { FIRST[(cnt & 3) as usize] };
    let s = if ws1 { if (cnt & 0x20) != 0 { 4i64 } else { 10 } } else { if (cnt & 0x04) != 0 { 4i64 } else { 6 } };
    let one = if seq { s } else { n };
    2 * (if width == 32 { one + s } else { one })
}

#[inline]
pub fn data7(top: u32, width: isize, seq: bool, st: &SlotTiming) -> i64 {
    match top {
        0x02 => {
            if width == 32 {
                if seq { 4 } else { 20 }
            } else {
                if seq { 2 } else { 18 }
            }
        }
        0x06 => {
            if width == 32 && seq {
                4
            } else {
                2
            }
        }
        0x08 | 0x09 => 2 * (st.slot_rom(width, seq) - (if seq { 0 } else { 1 })),
        0x0A => 2 * (st.ram - (if seq { 0 } else { 1 })),
        _ => 2,
    }
}
