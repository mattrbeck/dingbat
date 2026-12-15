//! Port of src/dingbat/nds/bus9.nim (one namespace with nds.nim's includes).

use crate::nds::cpu::{arm_fixed, thumb_fixed};
use crate::nds::nds::*;
use crate::nds::timing::{
    BRANCH9, FILL_BIOS, FILL_MAIN, IC_ONE, NO_ADDR, PERM_PRIV_R, PERM_PRIV_W, PERM_USER_R, PERM_USER_W, WBUF_WRITE,
};
use crate::nds::*;
use core::cmp::max;

// `armv5(Arm9Bus)` is `<Arm9Bus as ArmBus>::ARMV5` (true), below.

// --- I/O ---------------------------------------------------------------

impl Nds {
    /// A full GX FIFO holds the bus, so the writer and the ARM7 wait (GBATEK
    /// "DS 3D Geometry Commands": "the bus cannot be used even by DMA,
    /// interrupts, or by the NDS7 CPU").
    pub fn gx_write(&mut self, o: u32, v: u32, mask: u32) {
        self.gpu3d.write_reg(&mut self.gpu.vram, &mut self.irq9, &mut self.sched, o, v, mask);
        let t = self.gpu3d.stall_until;
        if t > self.arm9.cycles {
            self.arm9.cycles = t;
            self.arm7.cycles = max(self.arm7.cycles, t);
        }
        if !self.dma9.dma_access && o >= 0x400 {
            self.gx_service(o < 0x600);
        }
    }

    /// VCOUNT is writable for syncing linked consoles (GBATEK "DS Video"): only
    /// while the line is 202..212 and to a value in 202..212; the new number
    /// applies from the next line start.
    pub fn write_vcount(&mut self, v: u32) {
        let v = (v & 0x1FF) as isize;
        if (202..=212).contains(&self.gpu.vcount) && (202..=212).contains(&v) {
            self.vcount_write = v;
        }
    }

    #[inline(always)]
    pub fn sync9(&mut self) {
        if !self.dma9.dma_access {
            self.sched.now = self.arm9.cycles;
        }
    }
}

#[inline]
pub fn io9_steady(o: u32) -> bool {
    matches!(
        o,
        0x000..=0x05C
        | 0x064..=0x06C
        | 0x0B0..=0x0EC
        | 0x130
        | 0x180
        | 0x184
        | 0x1A4
        | 0x204
        | 0x208..=0x214
        | 0x240..=0x248
        | 0x300
        | 0x304
        | 0x1000..=0x106C
    )
}

impl Nds {
    pub fn io9_read(&mut self, a: u32) -> u32 {
        let o = a & 0x00FF_FFFCu32;
        if (a & 0x00F0_0000u32) == 0x0010_0000u32 {
            match a & 0x00FF_FFFCu32 {
                0x10_0000 => return self.ipc.recv(&mut self.irq9, &mut self.irq7, true),
                0x10_0010 => {
                    return if self.cart.owner_arm7 {
                        0u32
                    } else {
                        self.cart.read_data(&mut self.irq9, &mut self.irq7, &mut self.sched)
                    };
                }
                _ => return 0,
            }
        }
        match o {
            0x000 => self.gpu.engine_a.read_reg(o),
            0x004 => (self.gpu.dispstat_read(&self.gpu.stat9) as u32) | ((self.gpu.vcount as u32) << 16),
            0x008..=0x05C | 0x064..=0x06C => {
                if o == 0x060 {
                    self.gpu3d.read_reg(&mut self.sched, o)
                } else {
                    self.gpu.engine_a.read_reg(o)
                }
            }
            0x060 => self.gpu3d.read_reg(&mut self.sched, o),
            0x0B0..=0x0EC => self.dma9.read_reg(o),
            0x100..=0x10C => self.timers9.read_reg(&mut self.sched, o),
            0x130 => (self.input.keyinput() as u32) | ((self.input.keycnt9 as u32) << 16),
            0x180 => self.ipc.read_sync(true),
            0x184 => self.ipc.read_fifocnt(true),
            0x1A0..=0x1B8 => {
                if self.cart.owner_arm7 {
                    0u32
                } else {
                    self.cart.read_reg(&mut self.sched, o)
                }
            }
            0x204 => self.exmemcnt as u32,
            0x208 | 0x210 | 0x214 => self.irq9.read_reg(o),
            0x240 => {
                (self.gpu.vram.cnt[VramBank::A as usize] as u32)
                    | ((self.gpu.vram.cnt[VramBank::B as usize] as u32) << 8)
                    | ((self.gpu.vram.cnt[VramBank::C as usize] as u32) << 16)
                    | ((self.gpu.vram.cnt[VramBank::D as usize] as u32) << 24)
            }
            0x244 => {
                (self.gpu.vram.cnt[VramBank::E as usize] as u32)
                    | ((self.gpu.vram.cnt[VramBank::F as usize] as u32) << 8)
                    | ((self.gpu.vram.cnt[VramBank::G as usize] as u32) << 16)
                    | ((self.wramcnt as u32) << 24)
            }
            0x248 => {
                (self.gpu.vram.cnt[VramBank::H as usize] as u32)
                    | ((self.gpu.vram.cnt[VramBank::I as usize] as u32) << 8)
            }
            0x280..=0x2BC => self.divsqrt.read_reg(&mut self.sched, o),
            0x300 => self.postflg9 as u32,
            0x304 => self.gpu.powcnt1 as u32,
            0x320..=0x6A0 => self.gpu3d.read_reg(&mut self.sched, o),
            0x1000..=0x106C => self.gpu.engine_b.read_reg(o - 0x1000),
            0x4000..=0x4FFC => 0, // DSi SCFG/NDMA block: absent on a DS (runtimes probe it)
            _ => {
                self.note_unmapped("arm9 io", a, false);
                0
            }
        }
    }

    pub fn io9_write(&mut self, a: u32, v: u32, mask: u32) {
        let o = a & 0x00FF_FFFCu32;
        // A unit switched off in POWCNT1 leaves its ports read-only (GBATEK "DS
        // Power Control"; disp_powcnt on the reference runs, docs/dev/oracles.md).
        let pw = self.gpu.powcnt1;
        match o {
            0x008..=0x05C => {
                if (pw & 2) != 0 {
                    self.gpu.engine_a.write_reg(o, v, mask);
                }
            }
            0x320..=0x3FC => {
                if (pw & 4) != 0 {
                    self.gx_write(o, v, mask);
                }
            }
            0x400..=0x6A0 => {
                if (pw & 8) != 0 {
                    self.gx_write(o, v, mask);
                }
            }
            0x1008..=0x105C => {
                if (pw & 0x200) != 0 {
                    self.gpu.engine_b.write_reg(o - 0x1000, v, mask);
                }
            }
            0x000 | 0x064..=0x06C => self.gpu.engine_a.write_reg(o, v, mask),
            0x004 => {
                self.gpu.stat9.dispstat_write(v as u16, mask as u16);
                if (mask & 0xFFFF_0000u32) != 0 {
                    self.write_vcount(v >> 16);
                }
            }
            0x060 => self.gpu3d.write_reg(&mut self.gpu.vram, &mut self.irq9, &mut self.sched, o, v, mask),
            0x0B0..=0x0EC => {
                let was: [bool; 4] = core::array::from_fn(|i| self.dma9.ch[i].enabled);
                self.write_reg::<Dma9Bus>(o, v, mask);
                // a channel (re)started mid-frame waits for the next frame in mode 4
                for ((ch, was), armed) in self.dma9.ch.iter().zip(was).zip(&mut self.mmem_armed) {
                    if ch.enabled && !was {
                        *armed = false;
                    }
                }
                self.gx_service(false);
            }
            0x100..=0x10C => self.timers9.write_reg(&mut self.sched, o, v, mask),
            0x130 => {
                if (mask & 0xFFFF_0000u32) != 0 {
                    self.input.keycnt9 = (v >> 16) as u16;
                    let k = self.input.keycnt9;
                    self.input.check_keypad_irq(k, &mut self.irq9);
                }
            }
            0x180 => self.ipc.write_sync(&mut self.irq9, &mut self.irq7, true, v, mask),
            0x184 => self.ipc.write_fifocnt(&mut self.irq9, &mut self.irq7, true, v, mask),
            0x188 => self.ipc.send(&mut self.irq9, &mut self.irq7, true, v),
            0x1A0..=0x1B8 => {
                if !self.cart.owner_arm7 {
                    let pc = self.arm9.cur_pc;
                    self.cart.write_reg(&mut self.irq9, &mut self.irq7, &mut self.sched, o, v, mask, pc, false);
                }
            }
            0x204 => {
                if (mask & 0xFFFF) != 0 {
                    // bits 8-10 and 12 read zero, bit 13 reads set (GBATEK); writes to
                    // bit 14 are ignored and it stays set from boot (GBATEK "appear to
                    // be ignored?"; slot2_probe on the reference runs, docs/dev/oracles.md)
                    let m = (mask as u16) & 0x88FFu16;
                    self.exmemcnt = (self.exmemcnt & !m) | ((v as u16) & m) | 0x2000;
                    self.cart.owner_arm7 = (self.exmemcnt & 0x800) != 0;
                    self.slot9_t = timing::slot_timing(self.exmemcnt);
                }
            }
            0x208 | 0x210 | 0x214 => {
                self.irq9.write_reg(o, v, mask);
                if o == 0x214 {
                    self.gpu3d.update_irq(&mut self.irq9, &mut self.sched); // IF.21 is level-triggered
                }
            }
            0x240 | 0x244 | 0x248 => {
                for i in 0..4u32 {
                    if ((mask >> (8 * i)) & 0xFF) != 0 {
                        let b = ((v >> (8 * i)) & 0xFF) as u8;
                        let idx = (o - 0x240) as isize + i as isize;
                        match idx {
                            0..=6 => self.gpu.vram.write_cnt(VramBank::from_ord(idx).unwrap(), b),
                            7 => {
                                self.wramcnt = b & 3;
                                self.fetch_paths_off();
                            }
                            8 => self.gpu.vram.write_cnt(VramBank::H, b),
                            9 => self.gpu.vram.write_cnt(VramBank::I, b),
                            _ => {}
                        }
                    }
                }
            }
            0x280..=0x2BC => self.divsqrt.write_reg(&mut self.sched, o, v, mask),
            0x300 => {
                if (mask & 0xFF) != 0 {
                    self.postflg9 = (self.postflg9 & 1) | ((v & 3) as u8);
                }
            }
            0x304 => {
                if (mask & 0xFFFF) != 0 {
                    self.gpu.write_powcnt1(v as u16);
                }
            }
            0x1000..=0x1004 | 0x1060..=0x106C => self.gpu.engine_b.write_reg(o - 0x1000, v, mask),
            _ => self.note_unmapped("arm9 io", a, true),
        }
    }

    // --- Memory ------------------------------------------------------------

    /// Palette and OAM of an engine POWCNT1 has off read zero and ignore writes,
    /// keeping their contents (GBATEK "DS Power Control": "(palette-) memory
    /// becomes read-only-zero-filled"; OAM and the kept contents: disp_powcnt on
    /// the reference runs, docs/dev/oracles.md).
    #[inline]
    pub fn pal_oam_on(&self, a: u32) -> bool {
        (self.gpu.powcnt1 & (if (a & 0x400) == 0 { 2u16 } else { 0x200u16 })) != 0
    }

    #[inline(always)]
    pub fn in_itcm(&self, a: u32, write: bool) -> bool {
        self.cp15.itcm_enabled
            && a < self.cp15.itcm_size
            && !self.dma9.dma_access
            && (write || !self.cp15.itcm_load_mode)
    }

    #[inline(always)]
    pub fn in_dtcm(&self, a: u32, write: bool) -> bool {
        self.cp15.dtcm_enabled
            && a >= self.cp15.dtcm_base
            && a - self.cp15.dtcm_base < self.cp15.dtcm_size
            && !self.dma9.dma_access
            && (write || !self.cp15.dtcm_load_mode)
    }

    #[inline]
    pub fn shared_wram9(&self, a: u32, ok: &mut bool) -> usize {
        *ok = true;
        match self.wramcnt {
            0 => (a & 0x7FFF) as usize,
            1 => 0x4000 + (a & 0x3FFF) as usize,
            2 => (a & 0x3FFF) as usize,
            _ => {
                *ok = false;
                0
            }
        }
    }
}

// The bytes of a `[u16]` (palette, OAM) as the little-endian host sees them.
#[inline(always)]
fn u16s_byte(p: &[u16], i: usize) -> u32 {
    ((p[i >> 1] >> ((i & 1) * 8)) & 0xFF) as u32
}
#[inline(always)]
fn u16s_get<const WIDTH: isize>(p: &[u16], i: usize) -> u32 {
    if WIDTH == 32 {
        u16s_byte(p, i) | (u16s_byte(p, i + 1) << 8) | (u16s_byte(p, i + 2) << 16) | (u16s_byte(p, i + 3) << 24)
    } else if WIDTH == 16 {
        u16s_byte(p, i) | (u16s_byte(p, i + 1) << 8)
    } else {
        u16s_byte(p, i)
    }
}
#[inline(always)]
fn u16s_set_byte(p: &mut [u16], i: usize, b: u8) {
    let sh = (i & 1) * 8;
    p[i >> 1] = (p[i >> 1] & !(0xFFu16 << sh)) | ((b as u16) << sh);
}
#[inline(always)]
fn u16s_put<const WIDTH: isize>(p: &mut [u16], i: usize, v: u32) {
    u16s_set_byte(p, i, v as u8);
    if WIDTH >= 16 {
        u16s_set_byte(p, i + 1, (v >> 8) as u8);
    }
    if WIDTH == 32 {
        u16s_set_byte(p, i + 2, (v >> 16) as u8);
        u16s_set_byte(p, i + 3, (v >> 24) as u8);
    }
}

/// What the ARM9 protection unit is asked to allow; indexes `pu_ok`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum PuAccess {
    Exec,
    Read,
    Write,
}

// --- ARM9 data cache contents (timing.nim DcLine) ------------------------

impl Nds {
    #[inline(always)]
    pub fn dc_through(&self, a: u32) -> bool {
        !self.dma9.dma_access && self.tm.dc_on && self.tm.data_cachable(a)
    }

    /// The line under this very address: another mirror of the same RAM line is
    /// a different cache line, so it misses and reaches memory (GBATEK
    /// "IsDebugger": its mirror probe "fails on ARM9 when cache is enabled").
    #[inline(always)]
    pub fn dc_hit(&self, a: u32, slot: usize) -> bool {
        self.dc_through(a) && self.tm.dline[slot].tag1 == (a >> 5) + 1
    }

    #[inline(always)]
    pub fn dc_slot1(&self, line: usize) -> usize {
        (self.tm.slot_of[line] & 0xFF) as usize
    }

    #[inline(always)]
    pub fn dc_apart(&self, i: usize) -> bool {
        self.tm.page_apart[i >> 12] != 0
            && self.dc_slot1(i >> 5) != 0
            && self.tm.dline[self.dc_slot1(i >> 5) - 1].shadowed
    }

    // --- ARM9 instruction cache contents (timing.nim IcLine) ------------------

    #[inline(never)]
    pub fn ic_keep(&mut self, line: usize) {
        let s = self.tm.icache.set_slots(line as u32);
        for iu in s..s + 4 {
            if self.tm.iline[iu].line1 == (line + 1) as u32 && !self.tm.iline[iu].kept {
                let slot1 = self.dc_slot1(line);
                if slot1 != 0 && self.tm.dline[slot1 - 1].shadowed {
                    let ram = self.tm.dline[slot1 - 1].ram; // memory's side
                    self.tm.iline[iu].code = ram;
                } else {
                    let b = line * 32;
                    self.tm.iline[iu].code.copy_from_slice(&self.main_ram[b..b + 32]);
                }
                self.tm.iline[iu].kept = true;
                self.page_apart_now(line >> 7);
                self.tm.page_apart[line >> 7] += 1;
                self.idle_epoch += 1;
            }
        }
    }

    pub fn ic_drop(&mut self, slot: usize) {
        let s = slot;
        let line1 = self.tm.iline[s].line1;
        if line1 != 0 {
            self.tm.slot_of[(line1 - 1) as usize] -= IC_ONE;
            if self.tm.iline[s].kept {
                self.tm.page_apart[(line1 - 1) as usize >> 7] -= 1;
            }
        }
        self.tm.iline[s].line1 = 0;
        self.tm.iline[s].kept = false;
    }

    pub fn ic_invalidate_all(&mut self) {
        for slot in 0..self.tm.iline.len() {
            self.ic_drop(slot);
        }
        self.tm.icache.invalidate();
    }

    pub fn dc_shadow(&mut self, slot: usize) {
        let s = slot;
        if !self.tm.dline[s].shadowed {
            let b = (self.tm.dline[s].line1 - 1) as usize * 32;
            self.tm.dline[s].ram.copy_from_slice(&self.main_ram[b..b + 32]);
            self.tm.dline[s].shadowed = true;
            self.tm.shadows += 1;
            let p = (self.tm.dline[s].line1 - 1) as usize >> 7;
            self.page_apart_now(p);
            self.tm.page_apart[p] += 1;
        }
    }

    /// Written back (eviction, clean and invalidate), a dirty line's CPU copy
    /// becomes memory; otherwise memory's side wins and the CPU's unwritten
    /// stores are lost (invalidate).
    pub fn dc_drop(&mut self, slot: usize, write_back: bool) {
        let s = slot;
        let line1 = self.tm.dline[s].line1;
        if line1 == 0 {
            return;
        }
        if write_back && self.tm.dline[s].dirty && self.tm.slot_of[(line1 - 1) as usize] >= IC_ONE {
            self.ic_keep((line1 - 1) as usize); // the CPU's copy reaches memory
        }
        if self.tm.dline[s].shadowed {
            if !(write_back && self.tm.dline[s].dirty) {
                let b = (line1 - 1) as usize * 32;
                self.main_ram[b..b + 32].copy_from_slice(&self.tm.dline[s].ram);
            }
            self.tm.shadows -= 1;
            self.tm.page_apart[(line1 - 1) as usize >> 7] -= 1;
        }
        self.tm.slot_of[(line1 - 1) as usize] &= 0xFF00u16;
        self.tm.dline[s] = DcLine::default();
    }

    pub fn dc_clean(&mut self, slot: usize) {
        let s = slot;
        if self.tm.dline[s].dirty {
            let line = (self.tm.dline[s].line1 - 1) as usize;
            if self.tm.slot_of[line] >= IC_ONE {
                self.ic_keep(line); // the CPU's copy reaches memory
            }
            self.tm.dline[s].dirty = false;
            if self.tm.dline[s].shadowed {
                self.tm.dline[s].shadowed = false;
                self.tm.shadows -= 1;
                self.tm.page_apart[(self.tm.dline[s].line1 - 1) as usize >> 7] -= 1;
            }
        }
    }

    pub fn dc_fill(&mut self, a: u32) {
        let slot = self.tm.dcache.victim;
        self.dc_drop(slot, true);
        if (a >> 24) == 2 {
            let line = (a & 0x3FFFFF) >> 5;
            let other = self.dc_slot1(line as usize);
            if other != 0 {
                // the same RAM line cached under another mirror: one copy kept (Assumed)
                self.dc_drop(other - 1, true);
                self.tm.dcache.clear_slot(other - 1);
            }
            self.tm.dline[slot].line1 = line + 1;
            self.tm.dline[slot].tag1 = (a >> 5) + 1;
            self.tm.slot_of[line as usize] = (self.tm.slot_of[line as usize] & 0xFF00u16) | (slot + 1) as u16;
        }
    }

    pub fn dc_mem_read<const WIDTH: isize>(&self, i: usize) -> u32 {
        let slot1 = self.dc_slot1(i >> 5);
        if slot1 != 0 && self.tm.dline[slot1 - 1].shadowed {
            let j = i & 31;
            let r = &self.tm.dline[slot1 - 1].ram;
            if WIDTH == 32 {
                (r[j] as u32) | ((r[j + 1] as u32) << 8) | ((r[j + 2] as u32) << 16) | ((r[j + 3] as u32) << 24)
            } else if WIDTH == 16 {
                (r[j] as u32) | ((r[j + 1] as u32) << 8)
            } else {
                r[j] as u32
            }
        } else {
            if WIDTH == 32 {
                rd32(&self.main_ram[..], i)
            } else if WIDTH == 16 {
                rd16(&self.main_ram[..], i)
            } else {
                self.main_ram[i] as u32
            }
        }
    }
}

/// Nim's local `put` template: `v`'s low `width` bits at `b[o..]`.
#[inline(always)]
fn dc_put<const WIDTH: isize>(b: &mut [u8], o: usize, v: u32) {
    b[o] = v as u8;
    if WIDTH >= 16 {
        b[o + 1] = (v >> 8) as u8;
    }
    if WIDTH == 32 {
        b[o + 2] = (v >> 16) as u8;
        b[o + 3] = (v >> 24) as u8;
    }
}

impl Nds {
    /// `through` false (DMA, the ARM7, an uncached mirror, the cache off):
    /// memory's side only; the CPU reads its stale copy until the line is
    /// invalidated or evicted.
    pub fn dc_write<const WIDTH: isize>(&mut self, i: usize, v: u32, through: bool, write_back: bool) {
        let slot = self.dc_slot1(i >> 5) - 1;
        let s = slot;
        let cpu = i; // `cpu`: main_ram at i
        if through {
            if write_back || self.tm.dline[s].dirty {
                if !self.tm.dline[s].dirty {
                    self.dc_shadow(slot);
                    self.tm.dline[s].dirty = true;
                }
                dc_put::<WIDTH>(&mut self.main_ram[..], cpu, v);
            } else {
                dc_put::<WIDTH>(&mut self.main_ram[..], cpu, v);
                if self.tm.dline[s].shadowed {
                    dc_put::<WIDTH>(&mut self.tm.dline[s].ram, i & 31, v);
                }
            }
        } else {
            self.dc_shadow(slot);
            dc_put::<WIDTH>(&mut self.tm.dline[s].ram, i & 31, v);
        }
    }

    pub fn dc_invalidate_all(&mut self) {
        for slot in 0..self.tm.dline.len() {
            self.dc_drop(slot, false);
        }
        self.tm.dcache.invalidate();
    }

    /// A single load/store's bus access overlaps the opcode (template with a
    /// side effect on `ovl9`): its own cycle, or 2 bus cycles with the opcode
    /// fetched over the bus from another region (GBATEK "DS Memory Timings":
    /// "codetime+datatime-2"; disp_cpu9time rows CU/CW, docs/dev/oracles.md).
    #[inline(always)]
    pub fn overlap9(&mut self, a: u32) -> i64 {
        if self.ovl9 == self.arm9.cycles {
            self.ovl9 = -1;
            if self.ovlx9 == self.arm9.cycles && self.ovl_top9 != (a >> 24) { 4i64 } else { 1i64 }
        } else {
            0i64
        }
    }

    #[inline(always)]
    pub fn charge9<const WIDTH: isize>(&mut self, a: u32, write: bool) {
        if self.dma9.dma_access {
            return;
        }
        let seq = a == self.last_data9 + (if WIDTH == 32 { 4u32 } else { 2u32 });
        self.last_data9 = a;
        let top = a >> 24;
        if self.tm.dc_on && self.tm.data_cachable(a) {
            if write {
                if !self.tm.dcache.lookup(a, false) {
                    let c = (if self.tm.data_buffered(a) {
                        WBUF_WRITE
                    } else {
                        timing::data9(top, WIDTH, seq, &self.slot9_t)
                    }) - self.overlap9(a);
                    self.wait9 += c;
                }
            } else if !self.tm.dcache.lookup(a, true) {
                let c = (if top == 0xFF { FILL_BIOS } else { FILL_MAIN }) - self.overlap9(a);
                self.wait9 += c;
                self.dc_fill(a);
                self.idle_epoch += 1; // tags change, and an evicted dirty line reaches memory
            }
            return;
        }
        if write && top == 2 && self.tm.data_buffered(a) {
            let c = WBUF_WRITE - self.overlap9(a);
            self.wait9 += c;
            return;
        }
        let c = timing::data9(top, WIDTH, seq, &self.slot9_t) - self.overlap9(a);
        self.wait9 += c;
    }

    /// DTCM data is free; ITCM data costs a cycle (GBATEK: no parallel access).
    #[inline(always)]
    pub fn charge9_tcm(&mut self, a: u32, itcm: bool) {
        self.last_data9 = a;
        if itcm {
            self.wait9 += 1;
        }
    }

    #[inline(never)]
    pub fn pu_refuse9(&mut self, a: u32, kind: PuAccess, key: u32) -> bool {
        let priv_ = (key & 0x8000_0000u32) == 0;
        let need = match kind {
            PuAccess::Write => {
                if priv_ {
                    PERM_PRIV_W
                } else {
                    PERM_USER_W
                }
            }
            PuAccess::Exec | PuAccess::Read => {
                if priv_ {
                    PERM_PRIV_R
                } else {
                    PERM_USER_R
                }
            }
        };
        if self.tm.allowed(&self.cp15, a, need, kind == PuAccess::Exec) {
            self.pu_ok[kind as usize] = key;
            return false;
        }
        if self.dma9.dma_access {
            return false;
        }
        self.arm9.abort = if kind == PuAccess::Exec { cpu::ABORT_PREFETCH } else { cpu::ABORT_DATA };
        true
    }

    /// `kind`: a `PuAccess` as an integer. DMA is not checked. Main RAM and DTCM
    /// data accesses skip the check for speed: games need ITCM (libnds leaves
    /// 0-0x01FFFFFF outside every region, so null pointers land there) and the
    /// unmapped and I/O space; a guard region inside main RAM (the SDK's
    /// 0x023E0000 one) does not abort.
    #[inline(always)]
    pub fn pu_check9<const KIND: isize>(&mut self, a: u32) -> bool {
        let user = (self.arm9.cpsr & 0x1F) == 0x10 && !self.arm9.bank_xfer;
        let key = (a >> 12) | (if user { 0x8000_0000u32 } else { 0u32 });
        if key == self.pu_ok[KIND as usize] {
            false
        } else {
            let access = match KIND {
                0 => PuAccess::Exec,
                1 => PuAccess::Read,
                _ => PuAccess::Write,
            };
            self.pu_refuse9(a, access, key)
        }
    }

    // --- ARM9 data TLB ----------------------------------------------------------
    // docs/nds/perf.md "ARM9 data TLB". Entries follow CP15 state only, so a
    // CP15 write changing TCMs, protection regions, cache enables or
    // cachability, WRAMCNT and a state load drop them; line state is checked at
    // every access.

    pub fn dtlb_fill9(&mut self, a: u32, write: bool, kind: u32) {
        let i = ((a >> 12) & (DTLB_SIZE as u32 - 1)) as usize;
        {
            let t = if write { &self.wtlb9[i] } else { &self.rtlb9[i] };
            if t.tag == a >> 12 && t.kind == kind {
                return; // (a miss in an entered page)
            }
        }
        let mut e = DtlbEntry { tag: a >> 12, kind, base: HOST_NIL };
        if kind == DT_DTCM {
            e.base = HostPtr { mem: NdsMem::Dtcm, off: (a - self.cp15.dtcm_base) & 0x3000 };
        } else {
            e.base = HostPtr { mem: NdsMem::MainRam, off: a & 0x3FF000 };
        }
        let li = (i as u16) | (if write { 0x8000u16 } else { 0u16 });
        if (kind & 3) == DT_MAIN || ((kind & 3) == DT_UNC && self.tm.data_cachable(a)) {
            if self.dtlb_dlogged < DTLB_LOG {
                self.dtlb_dlog[self.dtlb_dlogged] = li;
            }
            self.dtlb_dlogged += 1;
        } else {
            if self.dtlb_logged < DTLB_LOG {
                self.dtlb_log[self.dtlb_logged] = li;
            }
            self.dtlb_logged += 1;
        }
        if write {
            self.wtlb9[i] = e;
        } else {
            self.rtlb9[i] = e;
        }
    }

    #[inline(always)]
    pub fn dtlb_hit9(&mut self, a: u32) -> bool {
        (a >> 5) + 1 == self.tm.dcache.last || self.tm.dcache.hit_line(a)
    }

    /// The CPU's read9 past the data TLB, out of line: inlined into
    /// Arm9Bus::read32 and kin it made their TLB hits pay its whole frame.
    #[inline(never)]
    pub fn read9_cpu<const WIDTH: isize>(&mut self, a: u32) -> u32 {
        self.read9::<WIDTH, true, true>(a)
    }

    #[inline(never)]
    pub fn write9_cpu<const WIDTH: isize>(&mut self, a: u32, v: u32) {
        self.write9::<WIDTH, true, true>(a, v)
    }

    pub fn read9<const WIDTH: isize, const TIMED: bool, const CPU: bool>(&mut self, a: u32) -> u32 {
        macro_rules! rd {
            ($s:expr, $i:expr) => {
                if WIDTH == 32 {
                    rd32(&$s[..], $i)
                } else if WIDTH == 16 {
                    rd16(&$s[..], $i)
                } else {
                    $s[($i) as usize] as u32
                }
            };
        }
        if self.in_itcm(a, false) {
            if TIMED {
                if self.pu_check9::<1>(a) {
                    return 0;
                }
                self.charge9_tcm(a, true);
            }
            return rd!(self.itcm, (a & 0x7FFF) as usize);
        }
        if self.in_dtcm(a, false) {
            if CPU {
                self.dtlb_fill9(a, false, DT_DTCM);
            }
            if TIMED {
                self.charge9_tcm(a, false);
            }
            let i = ((a - self.cp15.dtcm_base) & 0x3FFF) as usize;
            return rd!(self.dtcm, i);
        }
        if TIMED {
            if (a >> 24) != 0x02 && self.pu_check9::<1>(a) {
                return 0;
            }
            self.charge9::<WIDTH>(a, false);
        }
        match a >> 24 {
            0x02 => {
                if CPU {
                    if self.tm.dc_on && self.tm.data_cachable(a) {
                        self.dtlb_fill9(a, false, DT_MAIN);
                    } else if self.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] == 0 {
                        self.dtlb_fill9(a, false, DT_UNC);
                    }
                }
                let i = (a & 0x3FFFFF) as usize;
                if self.dc_apart(i) && !self.dc_hit(a, self.dc_slot1(i >> 5) - 1) {
                    self.dc_mem_read::<WIDTH>(i)
                } else {
                    rd!(self.main_ram, i)
                }
            }
            0x03 => {
                let mut ok = false;
                let i = self.shared_wram9(a, &mut ok);
                if ok { rd!(self.shared_wram, i) } else { 0u32 }
            }
            0x04 => {
                self.sync9();
                self.arm9.attn = true; // a read side effect may raise an IRQ (arm/CPU.nim run)
                if CPU {
                    self.dev9 = true; // a device: what an event may change (arm/CPU.nim loop_edge)
                }
                let w = self.io9_read(a & !3u32);
                let o = a & 0x00FF_FFFCu32;
                if !io9_steady(o) {
                    // the IPC FIFO pop is seen by the ARM7 too; the rest only by this CPU
                    if o == 0x10_0000 {
                        self.idle_epoch += 1;
                    } else {
                        self.idle_epoch9 += 1;
                    }
                }
                if WIDTH == 32 {
                    w
                } else if WIDTH == 16 {
                    (w >> ((a & 2) * 8)) & 0xFFFF
                } else {
                    (w >> ((a & 3) * 8)) & 0xFF
                }
            }
            0x05 => {
                if CPU {
                    self.dev9 = true;
                }
                if !self.pal_oam_on(a) {
                    return 0;
                }
                let i = (a & 0x7FF) as usize;
                u16s_get::<WIDTH>(&self.gpu.palette, i)
            }
            0x06 => {
                if CPU {
                    self.dev9 = true;
                }
                let mut off: usize = 0;
                let r = vram::arm9_region(a, &mut off);
                if WIDTH == 32 {
                    self.gpu.vram.read32(r, off)
                } else if WIDTH == 16 {
                    self.gpu.vram.read16(r, off) as u32
                } else {
                    self.gpu.vram.read8(r, off) as u32
                }
            }
            0x07 => {
                if CPU {
                    self.dev9 = true;
                }
                if !self.pal_oam_on(a) {
                    return 0;
                }
                let i = (a & 0x7FF) as usize;
                u16s_get::<WIDTH>(&self.gpu.oam, i)
            }
            0x08..=0x0A => {
                if CPU {
                    self.dev9 = true;
                }
                self.slot2_read::<WIDTH>(a, true)
            }
            0xFF => {
                if a >= 0xFFFF0000u32 {
                    rd!(self.bios9, (a & 0xFFF) as usize)
                } else {
                    0u32
                }
            }
            _ => {
                self.note_unmapped("arm9", a, false);
                0u32
            }
        }
    }

    pub fn write9<const WIDTH: isize, const TIMED: bool, const CPU: bool>(&mut self, a: u32, v: u32) {
        // RAM: only a store that changes memory can end a polling loop
        macro_rules! wr {
            ($s:expr, $i:expr, $ep:expr) => {{
                let p = ($i) as usize;
                if WIDTH == 32 {
                    if ld32(&$s[..], p) != v {
                        $ep += 1;
                        st32(&mut $s[..], p, v);
                    }
                } else if WIDTH == 16 {
                    if ld16(&$s[..], p) != v as u16 {
                        $ep += 1;
                        st16(&mut $s[..], p, v as u16);
                    }
                } else {
                    if $s[p] != v as u8 {
                        $ep += 1;
                        $s[p] = v as u8;
                    }
                }
            }};
        }
        if self.in_itcm(a, true) {
            if TIMED {
                if self.pu_check9::<2>(a) {
                    return;
                }
                self.charge9_tcm(a, true);
            }
            wr!(self.itcm, (a & 0x7FFF) as isize, self.idle_epoch9);
            return;
        }
        if self.in_dtcm(a, true) {
            if CPU {
                self.dtlb_fill9(a, true, DT_DTCM);
            }
            if TIMED {
                self.charge9_tcm(a, false);
            }
            let i = ((a - self.cp15.dtcm_base) & 0x3FFF) as usize;
            wr!(self.dtcm, i, self.idle_epoch9);
            return;
        }
        if TIMED {
            if (a >> 24) != 0x02 && self.pu_check9::<2>(a) {
                return;
            }
            self.charge9::<WIDTH>(a, true);
        }
        if (a >> 24) - 2 >= 2 {
            self.idle_epoch += 1; // I/O, VRAM, palette, OAM, slot 2
        }
        match a >> 24 {
            0x02 => {
                if CPU {
                    let kind = (if self.tm.dc_on && self.tm.data_cachable(a) { DT_MAIN } else { DT_UNC })
                        | (if self.tm.data_buffered(a) { DT_BUF } else { 0u32 });
                    self.dtlb_fill9(a, true, kind);
                }
                let i = (a & 0x3FFFFF) as usize;
                let held = self.tm.slot_of[i >> 5];
                let slot = (held & 0xFF) as usize;
                if held == 0 || (slot != 0 && self.tm.dline[slot - 1].dirty && self.dc_hit(a, slot - 1)) {
                    wr!(self.main_ram, i, self.idle_epoch); // uncached, or a store into an already dirty line
                } else if slot == 0 {
                    self.ic_keep(i >> 5); // only the instruction cache holds the line
                    wr!(self.main_ram, i, self.idle_epoch);
                } else {
                    let through = self.dc_hit(a, slot - 1);
                    let write_back = self.tm.data_buffered(a);
                    // all but a store into the CPU's copy of a write-back line reach memory
                    if held >= IC_ONE && !(through && write_back) {
                        self.ic_keep(i >> 5);
                    }
                    self.dc_write::<WIDTH>(i, v, through, write_back);
                    self.idle_epoch += 1; // a cached store: either side may change (perf.md)
                }
            }
            0x03 => {
                let mut ok = false;
                let i = self.shared_wram9(a, &mut ok);
                if ok {
                    wr!(self.shared_wram, i, self.idle_epoch);
                }
            }
            0x04 => {
                let sh = (a & 3) * 8;
                let mask = if WIDTH == 32 {
                    0xFFFF_FFFFu32
                } else if WIDTH == 16 {
                    0xFFFFu32 << sh
                } else {
                    0xFFu32 << sh
                };
                self.arm9.attn = true; // IE/IF/IME, HALTCNT, DMA, ... (arm/CPU.nim run)
                self.io9_write(a & !3u32, v << sh, mask);
            }
            0x05 | 0x07 => {
                if WIDTH != 8 {
                    if !self.pal_oam_on(a) {
                        return;
                    }
                    let i = (a & 0x7FF) as usize;
                    // a change is seen by the engine owning this half (line reuse,
                    // engine2d.nim): a palette change by all its lines, an OAM change by
                    // the lines of the OBJs it moves
                    let is_a = (a & 0x400) == 0;
                    if (a >> 24) == 7 {
                        let k = (i & 0x3FF) >> 1;
                        let (e, oam) = if is_a {
                            (&mut self.gpu.engine_a, &mut self.gpu.oam[..512])
                        } else {
                            (&mut self.gpu.engine_b, &mut self.gpu.oam[512..])
                        };
                        e.oam_store(oam, k, v as u16);
                        if WIDTH == 32 {
                            e.oam_store(oam, k + 1, (v >> 16) as u16);
                        }
                    } else {
                        let e = if is_a { &mut self.gpu.engine_a } else { &mut self.gpu.engine_b };
                        let p = &mut self.gpu.palette;
                        if WIDTH == 32 {
                            if u16s_get::<32>(p, i) != v {
                                u16s_put::<32>(p, i, v);
                                e.mem_gen += 1;
                            }
                        } else {
                            if u16s_get::<16>(p, i) != (v as u16) as u32 {
                                u16s_put::<16>(p, i, v);
                                e.mem_gen += 1;
                            }
                        }
                    }
                }
            }
            0x06 => {
                if WIDTH != 8 {
                    let mut off: usize = 0;
                    let r = vram::arm9_region(a, &mut off);
                    if WIDTH == 32 {
                        self.gpu.vram.write32(r, off, v);
                    } else {
                        self.gpu.vram.write16(r, off, v as u16);
                    }
                }
            }
            0x08..=0x0A => self.slot2_write::<WIDTH>(a, v, true),
            _ => self.note_unmapped("arm9", a, true),
        }
    }

    pub fn ic_fill(&mut self, a: u32) {
        let slot = self.tm.icache.victim;
        self.ic_drop(slot);
        match a >> 24 {
            0x02 => {
                let line = (a & 0x3FFFFF) >> 5;
                self.tm.iline[slot].line1 = line + 1;
                self.tm.slot_of[line as usize] += IC_ONE;
            }
            0x03 | 0x05 | 0x06 | 0x07 => {
                // writable memory no store path watches: copy the line now, as a
                // fetch would read it
                let base = a & !31u32;
                for k in 0u32..8 {
                    let w = self.read9::<32, false, false>(base + 4 * k);
                    for j in 0u32..4 {
                        self.tm.iline[slot].code[(4 * k + j) as usize] = (w >> (8 * j)) as u8;
                    }
                }
                self.tm.iline[slot].kept = true;
            }
            _ => {} // BIOS (read-only), I/O and the GBA slot: read live
        }
    }

    #[inline(never)]
    pub fn ic_code<const WIDTH: isize>(&mut self, a: u32) -> u32 {
        if self.tm.ic_on && self.tm.code_cachable(a) {
            if let Some(slot) = self.tm.icache.find_slot(a)
                && self.tm.iline[slot].kept
            {
                let j = (a & 31) as usize;
                let c = &self.tm.iline[slot].code;
                if WIDTH == 32 {
                    return (c[j] as u32)
                        | ((c[j + 1] as u32) << 8)
                        | ((c[j + 2] as u32) << 16)
                        | ((c[j + 3] as u32) << 24);
                } else {
                    return (c[j] as u32) | ((c[j + 1] as u32) << 8);
                }
            }
        }
        if (a >> 24) == 0x02 {
            self.dc_mem_read::<WIDTH>((a & 0x3FFFFF) as usize)
        } else {
            self.read9::<WIDTH, false, false>(a)
        }
    }

    // --- CPU mixins --------------------------------------------------------

    /// Any jump pays the refill, also one back into the word just fetched (a
    /// two-opcode Thumb loop, "B ." in ARM): GBATEK's WaitByLoop table, 4 ARM9
    /// cycles per SUB/BGT pass with the BIOS cached, takes it. The protection
    /// unit sees a branch target or a 4 KB page's first word; sequential fetches
    /// inside a page (or a mode change without a branch, e.g. MSR to User) are
    /// not re-checked.
    #[inline]
    pub fn fetch_cost9<const SIZE: u32>(&mut self, a: u32) -> bool {
        self.last_data9 = NO_ADDR;
        let w = a & !3u32;
        let sequential = a == self.last_pc9 + SIZE;
        // a backward branch's target: a loop head (arm/cpu.nim loop_edge)
        if !sequential && a <= self.last_pc9 {
            if self.arm9.wl_cold > 0 {
                self.arm9.wl_cold -= 1;
            } else if self.arm9.wl_on {
                self.loop_edge::<Arm9Bus>();
            }
        }
        self.last_pc9 = a;
        if sequential && w == self.last_fetch9 {
            return false;
        }
        let mut c = 0i64;
        if !sequential || (w & 0xFFFu32) == 0 {
            if !sequential {
                c = BRANCH9;
            }
            if self.pu_check9::<0>(a) {
                self.last_fetch9 = NO_ADDR;
                return true;
            }
        }
        self.last_fetch9 = w;
        if self.cp15.itcm_enabled && a < self.cp15.itcm_size {
        } else if self.tm.ic_on && self.tm.code_cachable(a) {
            if !self.tm.icache.lookup(a, true) {
                c += if (a >> 24) == 0xFF { FILL_BIOS } else { FILL_MAIN };
                self.ic_fill(a);
                self.idle_epoch9 += 1; // a line fill changes the tags
            }
        } else {
            c += timing::code9_uncached(a >> 24, &self.slot9_t);
            self.ovlx9 = self.arm9.cycles; // a load/store may overlap this fetch (overlap9)
            self.ovl_top9 = a >> 24;
        }
        self.wait9 += c;
        false
    }
}

/// Nim template injecting `return` into read8/16/32: the data TLB's load.
macro_rules! dtlb_read9 {
    ($n:ident, $a:ident, $size:literal) => {{
        let ei = (($a >> 12) & (DTLB_SIZE as u32 - 1)) as usize;
        if $n.rtlb9[ei].tag == $a >> 12 {
            let kind = $n.rtlb9[ei].kind;
            let base = $n.rtlb9[ei].base;
            let o = ($a & 0xFFF) as usize;
            if kind == DT_DTCM || (kind == DT_MAIN && $n.dtlb_hit9($a)) {
                $n.last_data9 = $a;
                return $n.dtlb_ld::<$size>(kind, base.off as usize + o);
            }
            if kind == DT_UNC {
                let seq = $a == $n.last_data9 + (if $size == 4 { 4u32 } else { 2u32 });
                $n.last_data9 = $a;
                let c = timing::data9(0x02, $size * 8, seq, &$n.slot9_t) - $n.overlap9($a);
                $n.wait9 += c;
                return $n.dtlb_ld::<$size>(kind, base.off as usize + o);
            }
        }
    }};
}

/// Nim template injecting `return` into write8/16/32: the data TLB's store.
macro_rules! dtlb_write9 {
    ($n:ident, $a:ident, $v:expr, $size:literal) => {{
        let ei = (($a >> 12) & (DTLB_SIZE as u32 - 1)) as usize;
        if $n.wtlb9[ei].tag == $a >> 12 {
            let kind = $n.wtlb9[ei].kind;
            let base = $n.wtlb9[ei].base;
            let o = ($a & 0xFFF) as usize;
            if kind == DT_DTCM {
                $n.sched.now = $n.arm9.cycles; // sync9
                $n.last_data9 = $a;
                if $n.dtlb_ld::<$size>(kind, base.off as usize + o) != $v {
                    $n.idle_epoch9 += 1;
                    $n.dtlb_st::<$size>(kind, base.off as usize + o, $v);
                }
                return;
            }
            let held = $n.tm.slot_of[(($a & 0x3FFFFF) >> 5) as usize];
            let ds = (held & 0xFF) as usize;
            if held == 0
                || ((kind & 3) == DT_MAIN
                    && ds != 0
                    && $n.tm.dline[ds - 1].tag1 == ($a >> 5) + 1
                    && $n.tm.dline[ds - 1].dirty)
            {
                if held != 0 {
                    $n.tm.dcache.last = ($a >> 5) + 1;
                } else {
                    let seq = $a == $n.last_data9 + (if $size == 4 { 4u32 } else { 2u32 });
                    let c = (if (kind & DT_BUF) != 0 {
                        WBUF_WRITE
                    } else {
                        timing::data9(0x02, $size * 8, seq, &$n.slot9_t)
                    }) - $n.overlap9($a);
                    $n.wait9 += c;
                }
                $n.sched.now = $n.arm9.cycles;
                $n.last_data9 = $a;
                if $n.dtlb_ld::<$size>(kind, base.off as usize + o) != $v {
                    $n.idle_epoch += 1;
                    $n.dtlb_st::<$size>(kind, base.off as usize + o, $v);
                }
                return;
            }
        }
    }};
}

impl Nds {
    #[inline(never)]
    pub fn line_clean9(&self, a: u32) -> bool {
        let line = ((a & 0x3FFFFF) >> 5) as usize;
        let ds = self.dc_slot1(line);
        if ds != 0 && self.tm.dline[ds - 1].shadowed {
            return false;
        }
        self.tm.icache.find_slot(a).is_none_or(|slot| !self.tm.iline[slot].kept)
    }

    pub fn fetch_line9(&mut self, a: u32) {
        self.fline9 = NO_PAGE;
        self.fitcm9 = self.cp15.itcm_enabled && a < self.cp15.itcm_size;
        if self.fitcm9 {
            self.fptr9 = HostPtr { mem: NdsMem::Itcm, off: a & 0x7FE0 };
        } else if self.tm.ic_on && self.tm.code_cachable(a) {
            if (a >> 24) == 0x02 {
                if self.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] != 0 && !self.line_clean9(a) {
                    return;
                }
                self.fptr9 = HostPtr { mem: NdsMem::MainRam, off: a & 0x3FFFE0 };
            } else if a >= 0xFFFF0000u32 {
                self.fptr9 = HostPtr { mem: NdsMem::Bios9, off: a & 0xFE0 };
            } else {
                return;
            }
        } else {
            return;
        }
        self.fline9 = a >> 5;
    }

    #[inline(never)]
    pub fn fetch_slow9<const SIZE: u32>(&mut self, a: u32) -> u32 {
        macro_rules! rd {
            ($s:expr, $i:expr) => {
                if SIZE == 4 { rd32(&$s[..], $i) } else { rd16(&$s[..], $i) }
            };
        }
        self.fline9 = NO_PAGE;
        if self.fetch_cost9::<SIZE>(a) {
            return 0;
        }
        self.fetch_line9(a);
        if self.cp15.itcm_enabled && a < self.cp15.itcm_size {
            return rd!(self.itcm, (a & 0x7FFF) as usize);
        }
        // `ic_code(a, int(SIZE) * 8)`: the width as a branch (no const
        // arithmetic on generic parameters).
        if (a >> 24) == 0x02 {
            // code reads memory, not the data cache, or a line the instruction
            // cache kept (either makes the page `apart`)
            if self.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] != 0 {
                return if SIZE == 4 { self.ic_code::<32>(a) } else { self.ic_code::<16>(a) };
            }
            return rd!(self.main_ram, (a & 0x3FFFFF) as usize);
        }
        if a >= 0xFFFF0000u32 {
            return rd!(self.bios9, (a & 0xFFF) as usize);
        }
        self.dev9 = true; // code in shared WRAM or a device (VRAM, ...)
        if SIZE == 4 { self.ic_code::<32>(a) } else { self.ic_code::<16>(a) }
    }

    #[inline(always)]
    pub fn fetch_fast9<const SIZE: u32>(&self, a: u32) -> bool {
        (a >> 5) == self.fline9 && a == self.last_pc9 + SIZE
    }

    #[inline(always)]
    pub fn fetch_next9<const SIZE: u32>(&mut self, a: u32) -> bool {
        (a >> 5) == self.fline9 + 1
            && a == self.last_pc9 + SIZE
            && (a & 0xFFFu32) != 0
            && (self.fitcm9
                || (self.tm.icache.hit_line(a)
                    && ((a >> 24) != 0x02
                        || self.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] == 0
                        || self.line_clean9(a))))
    }

    #[inline(always)]
    pub fn fetch_jump9(&mut self, a: u32) -> bool {
        (a >> 12) == (self.fline9 >> 7)
            && ((a >> 12)
                | (if (self.arm9.cpsr & 0x1F) == 0x10 && !self.arm9.bank_xfer { 0x8000_0000u32 } else { 0u32 }))
                == self.pu_ok[0]
            && ((a >> 5) == self.fline9
                || self.fitcm9
                || (self.tm.icache.hit_line(a)
                    && ((a >> 24) != 0x02
                        || self.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] == 0
                        || self.line_clean9(a))))
    }

    #[inline(always)]
    pub fn fetch_jumped9(&mut self, a: u32) {
        self.last_data9 = NO_ADDR;
        if a <= self.last_pc9 {
            // a backward branch's target: a loop head
            if self.arm9.wl_cold > 0 {
                self.arm9.wl_cold -= 1;
            } else if self.arm9.wl_on {
                self.loop_edge::<Arm9Bus>();
            }
        }
        self.last_pc9 = a;
        self.last_fetch9 = a & !3u32;
        self.wait9 += BRANCH9;
        // the line's bytes: the page is one block on the host (ITCM, main RAM, BIOS)
        self.fptr9 =
            HostPtr { off: (self.fptr9.off as i64 + ((a >> 5) as i64 - self.fline9 as i64) * 32) as u32, ..self.fptr9 };
        self.fline9 = a >> 5;
    }
}

// The ARM9 DMA's accesses: the general path, without the data TLB.
impl DmaBus for Dma9Bus {
    #[inline(always)]
    fn dma(n: &mut Nds) -> &mut Dma {
        &mut n.dma9
    }
    #[inline(always)]
    fn irq(n: &mut Nds) -> &mut IrqCtl {
        &mut n.irq9
    }
    #[inline]
    fn read16(n: &mut Nds, a: u32) -> u32 {
        n.read9::<16, true, false>(a)
    }
    #[inline]
    fn read32(n: &mut Nds, a: u32) -> u32 {
        n.read9::<32, true, false>(a)
    }
    #[inline]
    fn write16(n: &mut Nds, a: u32, v: u16) {
        n.sync9();
        n.write9::<16, true, false>(a, v as u32);
    }
    #[inline]
    fn write32(n: &mut Nds, a: u32, v: u32) {
        n.sync9();
        n.write9::<32, true, false>(a, v);
    }
    fn dma_stall(n: &mut Nds, cycles: i64) {
        n.arm9.cycles = max(n.arm9.cycles, n.sched.now) + cycles;
        n.idle_epoch += 1; // the CPU's clock moved (arm/cpu.nim loop_edge)
    }
}

impl ArmBus for Arm9Bus {
    const ARMV5: bool = true;

    #[inline(always)]
    fn cpu(n: &mut Nds) -> &mut ArmCpu {
        &mut n.arm9
    }

    #[inline]
    fn read8(n: &mut Nds, a: u32) -> u32 {
        dtlb_read9!(n, a, 1);
        n.read9_cpu::<8>(a)
    }
    #[inline]
    fn read16(n: &mut Nds, a: u32) -> u32 {
        dtlb_read9!(n, a, 2);
        n.read9_cpu::<16>(a)
    }
    #[inline]
    fn read32(n: &mut Nds, a: u32) -> u32 {
        dtlb_read9!(n, a, 4);
        n.read9_cpu::<32>(a)
    }

    #[inline]
    fn write8(n: &mut Nds, a: u32, v: u8) {
        dtlb_write9!(n, a, v as u32, 1);
        n.sync9();
        n.write9_cpu::<8>(a, v as u32);
    }
    #[inline]
    fn write16(n: &mut Nds, a: u32, v: u16) {
        dtlb_write9!(n, a, v as u32, 2);
        n.sync9();
        n.write9_cpu::<16>(a, v as u32);
    }
    #[inline]
    fn write32(n: &mut Nds, a: u32, v: u32) {
        dtlb_write9!(n, a, v, 4);
        n.sync9();
        n.write9_cpu::<32>(a, v);
    }

    #[inline(always)]
    fn fetch32(n: &mut Nds, a: u32) -> u32 {
        if n.fetch_fast9::<4>(a) {
            n.last_data9 = NO_ADDR;
            n.last_pc9 = a;
            n.last_fetch9 = a;
            return n.code_ld9::<4>((a & 31) as usize);
        }
        if n.fetch_next9::<4>(a) {
            n.fline9 = a >> 5;
            n.fptr9 = HostPtr { off: n.fptr9.off + 32, ..n.fptr9 };
            n.last_data9 = NO_ADDR;
            n.last_pc9 = a;
            n.last_fetch9 = a;
            return n.code_ld9::<4>(0);
        }
        if n.fetch_jump9(a) {
            n.fetch_jumped9(a);
            return n.code_ld9::<4>((a & 31) as usize);
        }
        n.fetch_slow9::<4>(a)
    }

    #[inline(always)]
    fn fetch16(n: &mut Nds, a: u32) -> u32 {
        if n.fetch_fast9::<2>(a) {
            n.last_data9 = NO_ADDR;
            n.last_pc9 = a;
            n.last_fetch9 = a & !3u32;
            return n.code_ld9::<2>((a & 31) as usize);
        }
        if n.fetch_next9::<2>(a) {
            n.fline9 = a >> 5;
            n.fptr9 = HostPtr { off: n.fptr9.off + 32, ..n.fptr9 };
            n.last_data9 = NO_ADDR;
            n.last_pc9 = a;
            n.last_fetch9 = a;
            return n.code_ld9::<2>(0);
        }
        if n.fetch_jump9(a) {
            n.fetch_jumped9(a);
            return n.code_ld9::<2>((a & 31) as usize);
        }
        n.fetch_slow9::<2>(a)
    }

    // Idle-loop skipping (arm/cpu.nim loop_edge): the epoch, and the timing
    // state that decides what the next accesses cost.
    #[inline]
    fn idle_epoch(n: &mut Nds) -> u64 {
        n.idle_epoch + n.idle_epoch9
    }
    #[inline]
    fn ev_epoch(n: &mut Nds) -> u64 {
        n.ev_epoch
    }
    #[inline]
    fn dev_read(n: &mut Nds) -> bool {
        n.dev9
    }
    #[inline]
    fn clear_dev(n: &mut Nds) {
        n.dev9 = false;
    }
    #[inline]
    fn idle_sig(n: &mut Nds) -> IdleSig {
        [
            n.last_fetch9,
            n.last_data9,
            n.last_pc9,
            n.pu_ok[0],
            n.pu_ok[1],
            n.pu_ok[2],
            n.tm.icache.last,
            n.tm.dcache.last,
        ]
    }

    #[inline]
    fn irq_line(n: &mut Nds) -> bool {
        n.irq9.line()
    }
    /// The ARM9 halts through CP15 (wait for interrupt), which only the IRQ
    /// line ends: unlike the ARM7's HALTCNT it needs IME=1 (GBATEK "Halt": the
    /// opcode hangs if IME=0); the CPSR I bit doesn't matter.
    #[inline]
    fn irq_wake(n: &mut Nds) -> bool {
        n.irq9.line()
    }

    #[inline]
    fn data_overlap(n: &mut Nds) {
        n.ovl9 = n.arm9.cycles;
    }

    #[inline]
    fn access_cycles(n: &mut Nds) -> i64 {
        let result = n.wait9;
        n.wait9 = 0;
        result
    }

    fn cp15_read(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32) -> u32 {
        n.cp15.read(op1, cn, cm, op2)
    }

    fn cp15_write(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32, v: u32) {
        n.idle_epoch += 1; // incl. cache clean/invalidate, which the ARM7 can see in memory
        n.fline9 = NO_PAGE; // TCMs, cache enables and contents, instruction-cache tags
        let tables = |c: &Cp15| (c.dcache_cfg, c.icache_cfg, c.wbuf_cfg, c.data_perm, c.code_perm, c.prot_regions);
        let ctl_before = n.cp15.control;
        let before = tables(&n.cp15);
        let dc_before = n.tm.dc_on;
        n.cp15.write(op1, cn, cm, op2, v);
        match cn {
            1 | 2 | 3 | 5 | 6 => {
                // rewriting a value changes nothing, and a control write only the
                // enables (the BIOS toggles the PU thousands of times a frame in
                // "The Strongest Demo"; timing.rs update_control)
                if tables(&n.cp15) != before {
                    n.tm.update_regions(&n.cp15);
                    n.pu_ok = [NO_PAGE, NO_PAGE, NO_PAGE];
                    n.dtlb_off(); // cachability
                } else if n.cp15.control != ctl_before {
                    n.tm.update_control(&n.cp15);
                    n.pu_ok = [NO_PAGE, NO_PAGE, NO_PAGE];
                    // the data TLB: TCM enables and load modes (bits 16-19) move pages
                    // between DTCM, ITCM and memory; the data cache's enable (the PU's
                    // included) decides cached main RAM
                    if ((n.cp15.control ^ ctl_before) & 0xF_0000u32) != 0 {
                        n.dtlb_off();
                    } else if n.tm.dc_on != dc_before {
                        n.dtlb_dc_switched();
                    }
                }
            }
            9 => n.dtlb_off(), // TCM windows
            7 => {
                // cache maintenance (GBATEK "ARM CP15 Cache Control"): C5
                // invalidate the instruction cache, whole (op2 0) or by address
                // (op2 1; by set/index, op2 2, is not an ARM9 command: ignored),
                // C13,1 prefetch an instruction line; data-cache lines by address
                // (op2 1) or set/index (op2 2): C6 invalidate, C10 clean, C14
                // clean and invalidate
                let dslot = |n: &Nds| -> Option<usize> {
                    match op2 {
                        1 => n.tm.dcache.find_slot(v),
                        2 => Some(n.tm.dcache.set_index_slot(v)),
                        _ => None,
                    }
                };
                match cm {
                    5 => {
                        if op2 == 0 {
                            n.ic_invalidate_all();
                        } else if op2 == 1 {
                            if let Some(slot) = n.tm.icache.find_slot(v) {
                                n.ic_drop(slot);
                                n.tm.icache.clear_slot(slot);
                            }
                        }
                    }
                    13 => {
                        // fills as a fetch would (Assumed: whatever control bit 12 says,
                        // for an address the protection unit makes cachable; no cycles)
                        if op2 == 1 && n.tm.pu_on && n.tm.code_cachable(v) && !n.tm.icache.lookup(v, true) {
                            n.ic_fill(v);
                        }
                    }
                    6 => {
                        if op2 == 0 {
                            n.dc_invalidate_all();
                        } else if op2 == 1 {
                            if let Some(slot) = dslot(&*n) {
                                n.dc_drop(slot, false);
                                n.tm.dcache.clear_slot(slot);
                            }
                        }
                    }
                    10 => {
                        if let Some(slot) = dslot(&*n) {
                            n.dc_clean(slot);
                        }
                    }
                    14 => {
                        if let Some(slot) = dslot(&*n) {
                            n.dc_drop(slot, true);
                            n.tm.dcache.clear_slot(slot);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        n.arm9.vector_base = n.cp15.vector_base();
        n.arm9.no_load_interwork = (n.cp15.control & 0x8000) != 0;
        if n.cp15.halt_request {
            n.cp15.halt_request = false;
            n.arm9.halted = true;
        }
    }

    /// The data cache is on and covers `a` (HLE BIOS: IsDebugger).
    fn data_cached(n: &mut Nds, a: u32) -> bool {
        n.tm.dc_on && n.tm.data_cachable(a)
    }

    /// HLE BIOS: true = the SWI ran in Rust (hle_bios.rs), skip the vector.
    fn swi_hook(n: &mut Nds, comment: u32) -> bool {
        n.hle_bios9 && n.hle_swi::<Arm9Bus>(comment)
    }

    /// nds.nim `slice_cut*(b: Arm9Bus)`.
    #[inline]
    fn slice_cut(n: &mut Nds) -> i64 {
        if n.long_slice { n.slice_cut() } else { i64::MAX }
    }

    fn arm_table() -> &'static [ArmExec; 4096] {
        &ARM_TABLE9
    }
    fn thumb_table() -> &'static [ArmExec; 1024] {
        &THUMB_TABLE9
    }
}

// The dispatch tables (arm/cpu.nim): after every mixin their handlers use.
pub static ARM_TABLE9: [ArmExec; 4096] = crate::nds_arm_lut!(ArmExec, exec_arm_k, Arm9Bus, arm_fixed);
pub static THUMB_TABLE9: [ArmExec; 1024] = crate::nds_thumb_lut!(ArmExec, exec_thumb_k, Arm9Bus, thumb_fixed);
