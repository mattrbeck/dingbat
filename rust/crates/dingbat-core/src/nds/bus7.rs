//! Port of src/dingbat/nds/bus7.nim (one namespace with nds.nim's includes).
//!
//! The mixins are `impl ArmBus for Arm7Bus` / `impl DmaBus for
//! Arm7Bus` (the DMA side delegates to the CPU side) and the inherent
//! `Arm7Bus::spu_read32` / `spu_write32`; `b.nds` is the machine `n`.
//! nds.nim's `slice_cut(b: Arm7Bus)` mixin lives here (a trait impl is one
//! block). `width: static int` is `const WIDTH: isize`.

use crate::nds::cpu::{arm_fixed, thumb_fixed};
use crate::nds::nds::*;
use crate::nds::*;

// The dispatch tables (arm/cpu.nim `dispatch_tables(Arm7Bus)`).
pub static ARM_TABLE7: [ArmExec; 4096] = crate::nds_arm_lut!(ArmExec, exec_arm_k, Arm7Bus, arm_fixed);
pub static THUMB_TABLE7: [ArmExec; 1024] = crate::nds_thumb_lut!(ArmExec, exec_thumb_k, Arm7Bus, thumb_fixed);

// --- I/O ---------------------------------------------------------------

impl Nds {
    /// Bring the timeline to this CPU's clock before a register access.
    #[inline(always)]
    pub fn sync7(&mut self) {
        if !self.dma7.dma_access {
            self.sched.now = self.arm7.cycles;
        }
    }
}

#[inline]
pub fn io7_steady(a: u32) -> bool {
    if (a & 0x00F0_0000u32) != 0 {
        return false;
    }
    matches!(
        a & 0x00FF_FFFCu32,
        0x004
        | 0x0B0..=0x0DC
        | 0x130
        | 0x180
        | 0x184
        | 0x1A4
        | 0x204
        | 0x208..=0x214
        | 0x240
        | 0x300..=0x308
        | 0x400..=0x51C
    )
}

impl Nds {
    pub fn io7_read(&mut self, a: u32) -> u32 {
        if (a & 0x00F0_0000u32) == 0x0010_0000u32 {
            match a & 0x00FF_FFFCu32 {
                0x10_0000 => return self.ipc.recv(&mut self.irq9, &mut self.irq7, false),
                0x10_0010 => {
                    return if self.cart.owner_arm7 {
                        self.cart.read_data(&mut self.irq9, &mut self.irq7, &mut self.sched)
                    } else {
                        0u32
                    };
                }
                _ => return 0,
            }
        }
        if (a & 0x00FF_0000u32) >= 0x0080_0000u32 {
            let lo = self.wifi.read16(&mut self.sched, &mut self.irq7, a) as u32;
            let hi = self.wifi.read16(&mut self.sched, &mut self.irq7, a + 2) as u32;
            return lo | (hi << 16);
        }
        let o = a & 0x00FF_FFFCu32;
        match o {
            0x004 => self.gpu.dispstat_read(&self.gpu.stat7) as u32 | ((self.gpu.vcount as u32) << 16),
            0x0B0..=0x0DC => self.dma7.read_reg(o),
            0x100..=0x10C => self.timers7.read_reg(&mut self.sched, o),
            0x130 => self.input.keyinput() as u32 | ((self.input.keycnt7 as u32) << 16),
            0x134 => {
                // RCNT | EXTKEYIN
                let rcnt = self.rtc.read_rcnt(&mut self.sched, &mut self.irq7) as u32;
                rcnt | ((self.input.extkeyin() as u32) << 16)
            }
            0x138 => self.rtc.read_reg() as u32,
            0x180 => self.ipc.read_sync(false),
            0x184 => self.ipc.read_fifocnt(false),
            0x1A0..=0x1B8 => {
                if self.cart.owner_arm7 {
                    self.cart.read_reg(&mut self.sched, o)
                } else {
                    0u32
                }
            }
            0x1C0 => self.spi.read_reg(&mut self.sched, &mut self.irq7, o),
            0x204 => {
                // EXMEMSTAT | WIFIWAITCNT (the latter only with wifi powered: GBATEK)
                ((self.exmemcnt & 0xFF80u16) | self.exmem7_lo) as u32
                    | (if (self.powcnt2 & 2) != 0 { (self.wifiwaitcnt as u32) << 16 } else { 0u32 })
            }
            0x208 | 0x210 | 0x214 => self.irq7.read_reg(o),
            0x240 => self.gpu.vram.vramstat as u32 | ((self.wramcnt as u32) << 8),
            0x300 => self.postflg7 as u32,
            0x304 => self.powcnt2 as u32,
            0x308 => self.biosprot,
            0x400..=0x51C => self.spu.read_reg(o),
            _ => {
                self.note_unmapped("arm7 io", a, false);
                0
            }
        }
    }

    pub fn io7_write(&mut self, a: u32, v: u32, mask: u32) {
        if (a & 0x00FF_0000u32) >= 0x0080_0000u32 {
            // byte writes are ignored (GBATEK "DS Wifi I/O Map")
            if (mask & 0xFFFF) == 0xFFFF {
                self.wifi.write16(&mut self.sched, &mut self.irq7, a, v as u16);
            }
            if (mask & 0xFFFF_0000u32) == 0xFFFF_0000u32 {
                self.wifi.write16(&mut self.sched, &mut self.irq7, a + 2, (v >> 16) as u16);
            }
            return;
        }
        let o = a & 0x00FF_FFFCu32;
        match o {
            0x004 => {
                self.gpu.stat7.dispstat_write(v as u16, mask as u16);
                if (mask & 0xFFFF_0000u32) != 0 {
                    self.write_vcount(v >> 16);
                }
            }
            0x204 => {
                // EXMEMSTAT: the ARM7 sets only its own bits 0-6
                if (mask & 0x7F) != 0 {
                    self.exmem7_lo = (self.exmem7_lo & !((mask & 0x7F) as u16)) | ((v & mask & 0x7F) as u16);
                    self.slot7_t = timing::slot_timing(self.exmem7_lo);
                }
                if (mask & 0x003F_0000u32) != 0 && (self.powcnt2 & 2) != 0 {
                    self.wifiwaitcnt = (self.wifiwaitcnt & !(((mask >> 16) & 0x3F) as u16))
                        | (((v >> 16) & (mask >> 16) & 0x3F) as u16);
                }
            }
            0x0B0..=0x0DC => self.write_reg::<Arm7Bus>(o, v, mask),
            0x100..=0x10C => self.timers7.write_reg(&mut self.sched, o, v, mask),
            0x130 => {
                if (mask & 0xFFFF_0000u32) != 0 {
                    self.input.keycnt7 = (v >> 16) as u16;
                    let keycnt = self.input.keycnt7;
                    self.input.check_keypad_irq(keycnt, &mut self.irq7);
                }
            }
            0x134 => {
                // RCNT (io/rtc.nim)
                if (mask & 0xFFFF) != 0 {
                    self.rtc.write_rcnt(&mut self.sched, &mut self.irq7, v as u16, mask as u16);
                }
            }
            0x138 => {
                if (mask & 0xFFFF) != 0 {
                    self.rtc.write_reg(&mut self.sched, &mut self.irq7, v as u16);
                }
            }
            0x180 => self.ipc.write_sync(&mut self.irq9, &mut self.irq7, false, v, mask),
            0x184 => self.ipc.write_fifocnt(&mut self.irq9, &mut self.irq7, false, v, mask),
            0x188 => self.ipc.send(&mut self.irq9, &mut self.irq7, false, v),
            0x1A0..=0x1B8 => {
                if self.cart.owner_arm7 {
                    let pc = self.arm7.cur_pc;
                    self.cart.write_reg(&mut self.irq9, &mut self.irq7, &mut self.sched, o, v, mask, pc, true);
                }
            }
            0x1C0 => {
                if (mask & 0xFFFF) != 0 {
                    self.spi.write_cnt(&mut self.sched, &mut self.irq7, v, mask);
                }
                if (mask & 0x00FF_0000u32) != 0 {
                    self.spi.write_data(&mut self.sched, &mut self.irq7, &mut self.input, (v >> 16) as u8);
                }
            }
            0x208 | 0x210 | 0x214 => self.irq7.write_reg(o, v, mask),
            0x300 => {
                // POSTFLG: only BIOS code can set it, nothing can clear it
                if (mask & 0xFF) != 0 && self.arm7.cur_pc < 0x4000 {
                    self.postflg7 |= (v & 1) as u8;
                }
                if (mask & 0xFF00) != 0 {
                    // HALTCNT: 2 = halt, 3 = sleep (nds.nim `sleep_for`); 1 (GBA mode)
                    // is not supported and does nothing
                    let mode = (v >> 14) & 3;
                    if mode >= 2 {
                        self.arm7.halted = true;
                    }
                    if mode == 3 {
                        self.sleeping = true;
                    }
                }
            }
            0x304 => {
                if (mask & 0xFFFF) != 0 {
                    self.powcnt2 = v as u16 & 3;
                }
            }
            0x308 => {
                // write-once (the BIOS sets 0x1205; bit 0 is ignored)
                if self.biosprot == 0 {
                    self.biosprot = v & mask & 0x3FFE;
                }
            }
            0x400..=0x51C => self.spu.write_reg(o, v, mask),
            _ => self.note_unmapped("arm7 io", a, true),
        }
    }

    // --- Memory ------------------------------------------------------------

    /// 0x03xxxxxx on the ARM7: the shared WRAM part it owns, or its own WRAM.
    #[inline]
    pub fn wram7(&self, a: u32, shared: &mut bool) -> usize {
        if a < 0x03800000u32 {
            *shared = true;
            match self.wramcnt {
                1 => return (a & 0x3FFF) as usize,
                2 => return 0x4000 + (a & 0x3FFF) as usize,
                3 => return (a & 0x7FFF) as usize,
                _ => {}
            }
        }
        *shared = false;
        (a & 0xFFFF) as usize
    }
}

/// read7's `rd` template.
#[inline(always)]
pub fn read7_rd<const WIDTH: isize>(s: &[u8], i: usize) -> u32 {
    if WIDTH == 32 {
        rd32(s, i)
    } else if WIDTH == 16 {
        rd16(s, i)
    } else {
        s[i] as u32
    }
}

impl Nds {
    pub fn read7<const WIDTH: isize>(&mut self, a: u32) -> u32 {
        match a >> 24 {
            0x00 => {
                // BIOSPROT (GBATEK "DS Memory Control - BIOS"): only code inside the
                // BIOS reads it, and only code below BIOSPROT reads below BIOSPROT;
                // anything else reads 0xFF bytes. Fetches pass (pc is the address).
                if a >= 0x4000 {
                    0u32
                } else if self.arm7.cur_pc < (if a < self.biosprot { self.biosprot } else { 0x4000u32 }) {
                    read7_rd::<WIDTH>(&self.bios7, a as usize)
                } else if WIDTH == 32 {
                    0xFFFF_FFFFu32
                } else if WIDTH == 16 {
                    0xFFFFu32
                } else {
                    0xFFu32
                }
            }
            0x02 => {
                // memory's side of anything the ARM9's data cache holds (bus9.nim dc_*)
                if self.dc_apart((a & 0x3FFFFF) as usize) {
                    self.dc_mem_read::<WIDTH>((a & 0x3FFFFF) as usize)
                } else {
                    read7_rd::<WIDTH>(&self.main_ram[..], (a & 0x3FFFFF) as usize)
                }
            }
            0x03 => {
                let mut shared = false;
                let i = self.wram7(a, &mut shared);
                if shared { read7_rd::<WIDTH>(&self.shared_wram, i) } else { read7_rd::<WIDTH>(&self.arm7_wram, i) }
            }
            0x04 => {
                self.sync7();
                self.arm7.attn = true; // a read side effect may raise an IRQ (arm/cpu.nim run)
                self.dev7 = true; // a device: what an event may change (arm/cpu.nim loop_edge)
                if !io7_steady(a) {
                    // the IPC FIFO pop is seen by the ARM9 too; the rest only by this CPU
                    if (a & 0x00FF_FFFCu32) == 0x10_0000 {
                        self.idle_epoch += 1;
                    } else {
                        self.idle_epoch7 += 1;
                    }
                }
                if (a & 0x00FF_0000u32) >= 0x0080_0000u32 {
                    // wifi: 16-bit ports with read side effects, so only the halfwords
                    // actually accessed are read (a byte read reads its halfword)
                    if WIDTH == 32 {
                        let lo = self.wifi.read16(&mut self.sched, &mut self.irq7, a) as u32;
                        let hi = self.wifi.read16(&mut self.sched, &mut self.irq7, a + 2) as u32;
                        return lo | (hi << 16);
                    } else if WIDTH == 16 {
                        return self.wifi.read16(&mut self.sched, &mut self.irq7, a) as u32;
                    } else {
                        return ((self.wifi.read16(&mut self.sched, &mut self.irq7, a & !1u32) as u32)
                            >> ((a & 1) * 8))
                            & 0xFF;
                    }
                }
                let w = self.io7_read(a & !3u32);
                if WIDTH == 32 {
                    w
                } else if WIDTH == 16 {
                    (w >> ((a & 2) * 8)) & 0xFFFF
                } else {
                    (w >> ((a & 3) * 8)) & 0xFF
                }
            }
            0x06 => {
                self.dev7 = true;
                let off = (a & 0x3FFFF) as usize;
                if WIDTH == 32 {
                    self.gpu.vram.read32(VramRegion::Arm7, off)
                } else if WIDTH == 16 {
                    self.gpu.vram.read16(VramRegion::Arm7, off) as u32
                } else {
                    self.gpu.vram.read8(VramRegion::Arm7, off) as u32
                }
            }
            0x08..=0x0A => {
                self.dev7 = true;
                self.slot2_read::<WIDTH>(a, false)
            }
            _ => {
                self.note_unmapped("arm7", a, false);
                0u32
            }
        }
    }
}

/// write7's `wr` template: store `v` at `i`; true when memory changed
/// (the caller bumps its epoch, as Nim's `inc ep` before the store).
#[inline(always)]
pub fn write7_wr<const WIDTH: isize>(s: &mut [u8], i: usize, v: u32) -> bool {
    if WIDTH == 32 {
        if ld32(s, i) != v {
            st32(s, i, v);
            return true;
        }
    } else if WIDTH == 16 {
        if ld16(s, i) != v as u16 {
            st16(s, i, v as u16);
            return true;
        }
    } else if s[i] != v as u8 {
        s[i] = v as u8;
        return true;
    }
    false
}

impl Nds {
    pub fn write7<const WIDTH: isize>(&mut self, a: u32, v: u32) {
        if (a >> 24) - 2 >= 2 {
            self.idle_epoch += 1; // I/O, VRAM, slot 2
        }
        match a >> 24 {
            0x02 => {
                let i = (a & 0x3FFFFF) as usize;
                let held = self.tm.slot_of[i >> 5];
                if held != 0 {
                    // memory behind the ARM9's caches changes
                    if held >= timing::IC_ONE {
                        self.ic_keep(i >> 5);
                    }
                    if (held & 0xFF) != 0 {
                        self.dc_write::<WIDTH>(i, v, false, false);
                    } else if write7_wr::<WIDTH>(&mut self.main_ram[..], i, v) {
                        self.idle_epoch += 1;
                    }
                    self.idle_epoch += 1;
                } else if write7_wr::<WIDTH>(&mut self.main_ram[..], i, v) {
                    self.idle_epoch += 1;
                }
            }
            0x03 => {
                let mut shared = false;
                let i = self.wram7(a, &mut shared);
                if shared {
                    if write7_wr::<WIDTH>(&mut self.shared_wram, i, v) {
                        self.idle_epoch += 1;
                    }
                } else if write7_wr::<WIDTH>(&mut self.arm7_wram, i, v) {
                    self.idle_epoch7 += 1;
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
                self.arm7.attn = true; // IE/IF/IME, HALTCNT, DMA, ... (arm/cpu.nim run)
                self.io7_write(a & !3u32, v << sh, mask);
            }
            0x06 => {
                let off = (a & 0x3FFFF) as usize;
                if WIDTH == 32 {
                    self.gpu.vram.write32(VramRegion::Arm7, off, v);
                } else if WIDTH == 16 {
                    self.gpu.vram.write16(VramRegion::Arm7, off, v as u16);
                } else {
                    self.gpu.vram.write8(VramRegion::Arm7, off, v as u8);
                }
            }
            0x08..=0x0A => self.slot2_write::<WIDTH>(a, v, false),
            0x00 => {}
            _ => self.note_unmapped("arm7", a, true),
        }
    }

    // --- CPU mixins --------------------------------------------------------

    /// A data access takes the ARM7's one bus between two opcode fetches, so
    /// the next fetch is nonsequential: no main-RAM burst carries on across it
    /// (GBATEK "ARM CPU Instruction Cycle Times": STR = 2N, the code half
    /// nonsequential; "Main Memory is ALWAYS having the nonsequential 3 wait
    /// PENALTY"). After a load GBATEK's 1S+1N+1I would leave it sequential; it
    /// is charged nonsequential anyway: Pokemon Mystery Dungeon's boot (ARM7 code
    /// in main RAM testing wifi RAM) keeps its per-frame RNG on the reference
    /// frames only so (arm7_timing, docs/dev/oracles.md, docs/nds/accuracy.md).
    /// The odd `last_fetch7` makes fetch_cost7 / fetch_jump7 charge N without
    /// the branch refill.
    #[inline(always)]
    pub fn break_fetch7(&mut self) {
        self.last_fetch7 |= 1;
    }

    #[inline]
    pub fn data_cost7<const WIDTH: isize>(&mut self, a: u32) {
        if self.dma7.dma_access {
            return;
        }
        let seq = a == self.last_data7 + (if WIDTH == 32 { 4u32 } else { 2u32 });
        self.last_data7 = a;
        self.break_fetch7();
        if (a >> 23) == 0x09 {
            // 0x04800000-0x04FFFFFF: the wifi regions
            self.wait7 += timing::wifi7(self.wifiwaitcnt, a, WIDTH, seq);
        } else {
            self.wait7 += timing::data7(a >> 24, WIDTH, seq, &self.slot7_t);
        }
    }

    #[inline]
    pub fn fetch_cost7<const WIDTH: isize>(&mut self, a: u32) {
        self.last_data7 = timing::NO_ADDR;
        let after_data = a == (self.last_fetch7 & !1u32) + (if WIDTH == 32 { 4u32 } else { 2u32 });
        let seq = a == self.last_fetch7 + (if WIDTH == 32 { 4u32 } else { 2u32 });
        // a backward branch's target: a loop head (arm/cpu.nim loop_edge)
        if !seq && !after_data && a <= self.last_fetch7 {
            if self.arm7.wl_cold > 0 {
                self.arm7.wl_cold -= 1;
            } else if self.arm7.wl_on {
                self.loop_edge::<Arm7Bus>();
            }
        }
        self.last_fetch7 = a;
        let top = a >> 24;
        self.wait7 += timing::code7(top, WIDTH, seq, &self.slot7_t);
        if !seq && !after_data {
            self.wait7 += timing::code7(top, WIDTH, true, &self.slot7_t);
        }
    }
}

/// 0x03800000-0x03FFFFFF: the ARM7's own WRAM (and its mirrors).
#[inline(always)]
pub fn wram7_fast(a: u32) -> bool {
    (a >> 23) == 7
}

impl Nds {
    #[inline(always)]
    pub fn wram7_charge(&mut self, a: u32) {
        if !self.dma7.dma_access {
            self.last_data7 = a;
            self.break_fetch7();
            self.wait7 += 2;
        }
    }
}

/// Nim `wram7_ptr(n, a, T)`: the byte index in `n.arm7_wram`.
#[inline(always)]
pub fn wram7_ptr(a: u32) -> usize {
    (a & 0xFFFF) as usize
}

impl Nds {
    /// write7's own-WRAM store: only a change can end a polling loop.
    #[inline(always)]
    pub fn wram7_store<const WIDTH: isize>(&mut self, a: u32, v: u32) {
        self.wram7_charge(a);
        self.sync7();
        let p = wram7_ptr(a);
        if WIDTH == 32 {
            if ld32(&self.arm7_wram, p) != v {
                self.idle_epoch7 += 1;
                st32(&mut self.arm7_wram, p, v);
            }
        } else if WIDTH == 16 {
            if ld16(&self.arm7_wram, p) != v as u16 {
                self.idle_epoch7 += 1;
                st16(&mut self.arm7_wram, p, v as u16);
            }
        } else if self.arm7_wram[p] != v as u8 {
            self.idle_epoch7 += 1;
            self.arm7_wram[p] = v as u8;
        }
    }

    pub fn fetch_page7(&mut self, a: u32) {
        self.fpage7 = NO_PAGE;
        match a >> 24 {
            0x00 => {
                if a >= 0x4000 {
                    return;
                }
                self.fptr7 = HostPtr { mem: NdsMem::Bios7, off: a & 0x3000 };
            }
            0x02 => {
                let p = ((a & 0x3FFFFF) >> 12) as usize;
                if self.tm.page_apart[p] != 0 {
                    return;
                }
                self.fptr7 = HostPtr { mem: NdsMem::MainRam, off: (p << 12) as u32 };
            }
            0x03 => {
                let mut shared = false;
                let i = self.wram7(a & !0xFFFu32, &mut shared);
                self.fptr7 = if shared {
                    HostPtr { mem: NdsMem::SharedWram, off: i as u32 }
                } else {
                    HostPtr { mem: NdsMem::Arm7Wram, off: i as u32 }
                };
            }
            _ => return,
        }
        self.fseq7 = [timing::code7(a >> 24, 16, true, &self.slot7_t), timing::code7(a >> 24, 32, true, &self.slot7_t)];
        self.fjump7 = [
            timing::code7(a >> 24, 16, false, &self.slot7_t) + self.fseq7[0],
            timing::code7(a >> 24, 32, false, &self.slot7_t) + self.fseq7[1],
        ];
        self.fpage7 = a >> 12;
    }

    #[inline(never)]
    pub fn fetch_slow7<const WIDTH: isize>(&mut self, a: u32) -> u32 {
        self.fetch_cost7::<WIDTH>(a);
        let result = self.read7::<WIDTH>(a);
        if (a >> 12) != self.fpage7 {
            self.fetch_page7(a);
        }
        result
    }

    #[inline(always)]
    pub fn fetch_jump7<const WIDTH: isize>(&mut self, a: u32) {
        let k: usize = if WIDTH == 32 { 1 } else { 0 };
        self.last_data7 = timing::NO_ADDR;
        if a == (self.last_fetch7 & !1u32) + (if WIDTH == 32 { 4u32 } else { 2u32 }) {
            // the next opcode after a data access that broke the sequence
            self.last_fetch7 = a;
            self.wait7 += self.fjump7[k] - self.fseq7[k];
        } else {
            if a <= self.last_fetch7 {
                // a backward branch's target: a loop head
                if self.arm7.wl_cold > 0 {
                    self.arm7.wl_cold -= 1;
                } else if self.arm7.wl_on {
                    self.loop_edge::<Arm7Bus>();
                }
            }
            self.last_fetch7 = a;
            self.wait7 += self.fjump7[k];
        }
    }
}

impl ArmBus for Arm7Bus {
    const ARMV5: bool = false;

    #[inline(always)]
    fn cpu(n: &mut Nds) -> &mut ArmCpu {
        &mut n.arm7
    }

    #[inline]
    fn read8(n: &mut Nds, a: u32) -> u32 {
        if wram7_fast(a) {
            n.wram7_charge(a);
            return n.arm7_wram[wram7_ptr(a)] as u32;
        }
        n.data_cost7::<8>(a);
        n.read7::<8>(a)
    }
    #[inline]
    fn read16(n: &mut Nds, a: u32) -> u32 {
        if wram7_fast(a) {
            n.wram7_charge(a);
            return ld16(&n.arm7_wram, wram7_ptr(a)) as u32;
        }
        n.data_cost7::<16>(a);
        n.read7::<16>(a)
    }
    #[inline]
    fn read32(n: &mut Nds, a: u32) -> u32 {
        if wram7_fast(a) {
            n.wram7_charge(a);
            return ld32(&n.arm7_wram, wram7_ptr(a));
        }
        n.data_cost7::<32>(a);
        n.read7::<32>(a)
    }

    #[inline]
    fn write8(n: &mut Nds, a: u32, v: u8) {
        if wram7_fast(a) {
            n.wram7_store::<8>(a, v as u32);
            return;
        }
        n.data_cost7::<8>(a);
        n.sync7();
        n.write7::<8>(a, v as u32);
    }
    #[inline]
    fn write16(n: &mut Nds, a: u32, v: u16) {
        if wram7_fast(a) {
            n.wram7_store::<16>(a, v as u32);
            return;
        }
        n.data_cost7::<16>(a);
        n.sync7();
        n.write7::<16>(a, v as u32);
    }
    #[inline]
    fn write32(n: &mut Nds, a: u32, v: u32) {
        if wram7_fast(a) {
            n.wram7_store::<32>(a, v);
            return;
        }
        n.data_cost7::<32>(a);
        n.sync7();
        n.write7::<32>(a, v);
    }

    #[inline(always)]
    fn fetch32(n: &mut Nds, a: u32) -> u32 {
        if (a >> 12) == n.fpage7 && a == n.last_fetch7 + 4 {
            // fetch_cost7's sequential case, then read7
            n.last_data7 = timing::NO_ADDR;
            n.last_fetch7 = a;
            n.wait7 += n.fseq7[1];
            return n.code_ld7::<4>((a & 0xFFF) as usize);
        }
        if (a >> 12) == n.fpage7 {
            n.fetch_jump7::<32>(a);
            return n.code_ld7::<4>((a & 0xFFF) as usize);
        }
        n.fetch_slow7::<32>(a)
    }
    #[inline(always)]
    fn fetch16(n: &mut Nds, a: u32) -> u32 {
        if (a >> 12) == n.fpage7 && a == n.last_fetch7 + 2 {
            n.last_data7 = timing::NO_ADDR;
            n.last_fetch7 = a;
            n.wait7 += n.fseq7[0];
            return n.code_ld7::<2>((a & 0xFFF) as usize);
        }
        if (a >> 12) == n.fpage7 {
            n.fetch_jump7::<16>(a);
            return n.code_ld7::<2>((a & 0xFFF) as usize);
        }
        n.fetch_slow7::<16>(a)
    }

    // Idle-loop skipping (arm/cpu.nim loop_edge): the epoch, and the timing
    // state that decides what the next accesses cost.
    #[inline]
    fn idle_epoch(n: &mut Nds) -> u64 {
        n.idle_epoch + n.idle_epoch7
    }
    #[inline]
    fn ev_epoch(n: &mut Nds) -> u64 {
        n.ev_epoch
    }
    #[inline]
    fn dev_read(n: &mut Nds) -> bool {
        n.dev7
    }
    #[inline]
    fn clear_dev(n: &mut Nds) {
        n.dev7 = false;
    }
    #[inline]
    fn idle_sig(n: &mut Nds) -> IdleSig {
        [n.last_fetch7, n.last_data7, 0, 0, 0, 0, 0, 0]
    }

    #[inline]
    fn irq_line(n: &mut Nds) -> bool {
        n.irq7.line()
    }
    /// Halt ends on (IE and IF) != 0 whatever IME says; sleep only through
    /// `wake_from_sleep` (nds.nim).
    #[inline]
    fn irq_wake(n: &mut Nds) -> bool {
        !n.sleeping && n.irq7.wake()
    }
    #[inline]
    fn data_overlap(_n: &mut Nds) {} // ARM9 only (bus9.nim)
    #[inline]
    fn access_cycles(n: &mut Nds) -> i64 {
        let result = n.wait7;
        n.wait7 = 0;
        result
    }
    fn cp15_read(_n: &mut Nds, _op1: u32, _cn: u32, _cm: u32, _op2: u32) -> u32 {
        0
    }
    fn cp15_write(_n: &mut Nds, _op1: u32, _cn: u32, _cm: u32, _op2: u32, _v: u32) {}
    fn data_cached(_n: &mut Nds, _a: u32) -> bool {
        false // no data cache on the ARM7
    }

    /// HLE BIOS: true = the SWI ran in Rust (hle_bios.rs), skip the vector.
    fn swi_hook(n: &mut Nds, comment: u32) -> bool {
        n.hle_bios7 && n.hle_swi::<Arm7Bus>(comment)
    }

    /// nds.nim `slice_cut(b: Arm7Bus)`.
    #[inline]
    fn slice_cut(n: &mut Nds) -> i64 {
        if n.long_slice { n.slice_cut() } else { i64::MAX }
    }

    fn arm_table() -> &'static [ArmExec; 4096] {
        &ARM_TABLE7
    }
    fn thumb_table() -> &'static [ArmExec; 1024] {
        &THUMB_TABLE7
    }
}

impl DmaBus for Arm7Bus {
    #[inline(always)]
    fn dma(n: &mut Nds) -> &mut Dma {
        &mut n.dma7
    }
    #[inline(always)]
    fn irq(n: &mut Nds) -> &mut IrqCtl {
        &mut n.irq7
    }
    #[inline]
    fn read16(n: &mut Nds, a: u32) -> u32 {
        <Arm7Bus as ArmBus>::read16(n, a)
    }
    #[inline]
    fn read32(n: &mut Nds, a: u32) -> u32 {
        <Arm7Bus as ArmBus>::read32(n, a)
    }
    #[inline]
    fn write16(n: &mut Nds, a: u32, v: u16) {
        <Arm7Bus as ArmBus>::write16(n, a, v)
    }
    #[inline]
    fn write32(n: &mut Nds, a: u32, v: u32) {
        <Arm7Bus as ArmBus>::write32(n, a, v)
    }

    /// A DMA held the bus: the CPU resumes `cycles` after the later of its own
    /// clock and the transfer's start.
    fn dma_stall(n: &mut Nds, cycles: i64) {
        n.arm7.cycles = core::cmp::max(n.arm7.cycles, n.sched.now) + cycles;
        n.idle_epoch += 1; // the CPU's clock moved (arm/cpu.nim loop_edge)
    }
}

// Sound: channel sample fetch and capture stores (io/spu.nim). No CPU clock
// sync -- they run inside the evSpuSample dispatch.
impl Arm7Bus {
    pub fn spu_read32(n: &mut Nds, a: u32) -> u32 {
        n.read7::<32>(a)
    }
    pub fn spu_write32(n: &mut Nds, a: u32, v: u32) {
        n.write7::<32>(a, v)
    }
}
