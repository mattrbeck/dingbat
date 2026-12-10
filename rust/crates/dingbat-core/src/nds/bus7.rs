//! Port of src/dingbat/nds/bus7.nim (one namespace with nds.nim's includes).
//!
//! PORT: the mixins are `impl ArmBus for Arm7Bus` / `impl DmaBus for
//! Arm7Bus` (the DMA side delegates to the CPU side) and the inherent
//! `Arm7Bus::spu_read32` / `spu_write32`; `b.nds` is the machine `n`.
//! nds.nim's `slice_cut(b: Arm7Bus)` mixin lives here (a trait impl is one
//! block). `width: static int` is `const width: isize`.

#![allow(non_upper_case_globals)]

use crate::nds::cpu::{arm_fixed, exec_arm_k, exec_thumb_k, thumb_fixed};
use crate::nds::*;
use crate::nds::{boot::*, bus9::*, nds::*};

// The dispatch tables (arm/cpu.nim `dispatch_tables(Arm7Bus)`).
pub static ARM_TABLE7: [ArmExec; 4096] = crate::nds_arm_lut!(ArmExec, exec_arm_k, Arm7Bus, arm_fixed);
pub static THUMB_TABLE7: [ArmExec; 1024] = crate::nds_thumb_lut!(ArmExec, exec_thumb_k, Arm7Bus, thumb_fixed);

// --- I/O ---------------------------------------------------------------

/// Bring the timeline to this CPU's clock before a register access.
#[inline(always)]
pub fn sync7(n: &mut Nds) {
    if !n.dma7.dma_access {
        n.sched.now = n.arm7.cycles;
    }
}

#[inline]
pub fn io7_steady(a: u32) -> bool {
    if (a & 0x00F0_0000u32) != 0 {
        return false;
    }
    match a & 0x00FF_FFFCu32 {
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
        | 0x400..=0x51C => true,
        _ => false,
    }
}

pub fn io7_read(n: &mut Nds, a: u32) -> u32 {
    if (a & 0x00F0_0000u32) == 0x0010_0000u32 {
        match a & 0x00FF_FFFCu32 {
            0x10_0000 => return ipc::recv(&mut n.ipc, &mut n.irq9, &mut n.irq7, false),
            0x10_0010 => {
                return if n.cart.owner_arm7 {
                    cart::read_data(&mut n.cart, &mut n.irq9, &mut n.irq7, &mut n.sched)
                } else {
                    0u32
                };
            }
            _ => return 0,
        }
    }
    if (a & 0x00FF_0000u32) >= 0x0080_0000u32 {
        let lo = wifi::read16(&mut n.wifi, &mut n.sched, &mut n.irq7, a) as u32;
        let hi = wifi::read16(&mut n.wifi, &mut n.sched, &mut n.irq7, a + 2) as u32;
        return lo | (hi << 16);
    }
    let o = a & 0x00FF_FFFCu32;
    match o {
        0x004 => gpu::dispstat_read(&n.gpu, &n.gpu.stat7) as u32 | ((n.gpu.vcount as u32) << 16),
        0x0B0..=0x0DC => dma::read_reg(&n.dma7, o),
        0x100..=0x10C => timers::read_reg(&mut n.timers7, &mut n.sched, o),
        0x130 => input::keyinput(&n.input) as u32 | ((n.input.keycnt7 as u32) << 16),
        0x134 => {
            // RCNT | EXTKEYIN
            let rcnt = rtc::read_rcnt(&mut n.rtc, &mut n.sched, &mut n.irq7) as u32;
            rcnt | ((input::extkeyin(&n.input) as u32) << 16)
        }
        0x138 => rtc::read_reg(&mut n.rtc) as u32,
        0x180 => ipc::read_sync(&n.ipc, false),
        0x184 => ipc::read_fifocnt(&n.ipc, false),
        0x1A0..=0x1B8 => {
            if n.cart.owner_arm7 {
                cart::read_reg(&mut n.cart, &mut n.sched, o)
            } else {
                0u32
            }
        }
        0x1C0 => spi::read_reg(&mut n.spi, &mut n.sched, &mut n.irq7, o),
        0x204 => {
            // EXMEMSTAT | WIFIWAITCNT (the latter only with wifi powered: GBATEK)
            ((n.exmemcnt & 0xFF80u16) | n.exmem7_lo) as u32
                | (if (n.powcnt2 & 2) != 0 { (n.wifiwaitcnt as u32) << 16 } else { 0u32 })
        }
        0x208 | 0x210 | 0x214 => irq::read_reg(&n.irq7, o),
        0x240 => n.gpu.vram.vramstat as u32 | ((n.wramcnt as u32) << 8),
        0x300 => n.postflg7 as u32,
        0x304 => n.powcnt2 as u32,
        0x308 => n.biosprot,
        0x400..=0x51C => spu::read_reg(&mut n.spu, o),
        _ => {
            note_unmapped(n, "arm7 io", a, false);
            0
        }
    }
}

pub fn io7_write(n: &mut Nds, a: u32, v: u32, mask: u32) {
    if (a & 0x00FF_0000u32) >= 0x0080_0000u32 {
        // byte writes are ignored (GBATEK "DS Wifi I/O Map")
        if (mask & 0xFFFF) == 0xFFFF {
            wifi::write16(&mut n.wifi, &mut n.sched, &mut n.irq7, a, v as u16);
        }
        if (mask & 0xFFFF_0000u32) == 0xFFFF_0000u32 {
            wifi::write16(&mut n.wifi, &mut n.sched, &mut n.irq7, a + 2, (v >> 16) as u16);
        }
        return;
    }
    let o = a & 0x00FF_FFFCu32;
    match o {
        0x004 => {
            gpu::dispstat_write(&mut n.gpu.stat7, v as u16, mask as u16);
            if (mask & 0xFFFF_0000u32) != 0 {
                write_vcount(n, v >> 16);
            }
        }
        0x204 => {
            // EXMEMSTAT: the ARM7 sets only its own bits 0-6
            if (mask & 0x7F) != 0 {
                n.exmem7_lo = (n.exmem7_lo & !((mask & 0x7F) as u16)) | ((v & mask & 0x7F) as u16);
                n.slot7_t = timing::slot_timing(n.exmem7_lo);
            }
            if (mask & 0x003F_0000u32) != 0 && (n.powcnt2 & 2) != 0 {
                n.wifiwaitcnt =
                    (n.wifiwaitcnt & !(((mask >> 16) & 0x3F) as u16)) | (((v >> 16) & (mask >> 16) & 0x3F) as u16);
            }
        }
        0x0B0..=0x0DC => dma::write_reg::<Arm7Bus>(n, o, v, mask),
        0x100..=0x10C => timers::write_reg(&mut n.timers7, &mut n.sched, o, v, mask),
        0x130 => {
            if (mask & 0xFFFF_0000u32) != 0 {
                n.input.keycnt7 = (v >> 16) as u16;
                let keycnt = n.input.keycnt7;
                input::check_keypad_irq(&n.input, keycnt, &mut n.irq7);
            }
        }
        0x134 => {
            // RCNT (io/rtc.nim)
            if (mask & 0xFFFF) != 0 {
                rtc::write_rcnt(&mut n.rtc, &mut n.sched, &mut n.irq7, v as u16, mask as u16);
            }
        }
        0x138 => {
            if (mask & 0xFFFF) != 0 {
                rtc::write_reg(&mut n.rtc, &mut n.sched, &mut n.irq7, v as u16);
            }
        }
        0x180 => ipc::write_sync(&mut n.ipc, &mut n.irq9, &mut n.irq7, false, v, mask),
        0x184 => ipc::write_fifocnt(&mut n.ipc, &mut n.irq9, &mut n.irq7, false, v, mask),
        0x188 => ipc::send(&mut n.ipc, &mut n.irq9, &mut n.irq7, false, v),
        0x1A0..=0x1B8 => {
            if n.cart.owner_arm7 {
                let pc = n.arm7.cur_pc;
                cart::write_reg(&mut n.cart, &mut n.irq9, &mut n.irq7, &mut n.sched, o, v, mask, pc, true);
            }
        }
        0x1C0 => {
            if (mask & 0xFFFF) != 0 {
                spi::write_cnt(&mut n.spi, &mut n.sched, &mut n.irq7, v, mask);
            }
            if (mask & 0x00FF_0000u32) != 0 {
                spi::write_data(&mut n.spi, &mut n.sched, &mut n.irq7, &mut n.input, (v >> 16) as u8);
            }
        }
        0x208 | 0x210 | 0x214 => irq::write_reg(&mut n.irq7, o, v, mask),
        0x300 => {
            // POSTFLG: only BIOS code can set it, nothing can clear it
            if (mask & 0xFF) != 0 && n.arm7.cur_pc < 0x4000 {
                n.postflg7 = n.postflg7 | (v & 1) as u8;
            }
            if (mask & 0xFF00) != 0 {
                // HALTCNT: 2 = halt, 3 = sleep (nds.nim `sleep_for`); 1 (GBA mode)
                // is not supported and does nothing
                let mode = (v >> 14) & 3;
                if mode >= 2 {
                    n.arm7.halted = true;
                }
                if mode == 3 {
                    n.sleeping = true;
                }
            }
        }
        0x304 => {
            if (mask & 0xFFFF) != 0 {
                n.powcnt2 = v as u16 & 3;
            }
        }
        0x308 => {
            // write-once (the BIOS sets 0x1205; bit 0 is ignored)
            if n.biosprot == 0 {
                n.biosprot = v & mask & 0x3FFE;
            }
        }
        0x400..=0x51C => spu::write_reg(&mut n.spu, o, v, mask),
        _ => note_unmapped(n, "arm7 io", a, true),
    }
}

// --- Memory ------------------------------------------------------------

/// 0x03xxxxxx on the ARM7: the shared WRAM part it owns, or its own WRAM.
#[inline]
pub fn wram7(n: &mut Nds, a: u32, shared: &mut bool) -> isize {
    if a < 0x03800000u32 {
        *shared = true;
        match n.wramcnt {
            1 => return (a & 0x3FFF) as isize,
            2 => return 0x4000 + (a & 0x3FFF) as isize,
            3 => return (a & 0x7FFF) as isize,
            _ => {}
        }
    }
    *shared = false;
    (a & 0xFFFF) as isize
}

/// read7's `rd` template.
#[inline(always)]
pub fn read7_rd<const width: isize>(s: &[u8], i: isize) -> u32 {
    if width == 32 {
        rd32(s, i)
    } else if width == 16 {
        rd16(s, i)
    } else {
        s[i as usize] as u32
    }
}

pub fn read7<const width: isize>(n: &mut Nds, a: u32) -> u32 {
    match a >> 24 {
        0x00 => {
            // BIOSPROT: only code inside the BIOS reads it, and only code below
            // BIOSPROT reads below BIOSPROT; anything else reads 0xFF bytes.
            if a >= 0x4000 {
                0u32
            } else if n.arm7.cur_pc < (if a < n.biosprot { n.biosprot } else { 0x4000u32 }) {
                read7_rd::<width>(&n.bios7, a as isize)
            } else if width == 32 {
                0xFFFF_FFFFu32
            } else if width == 16 {
                0xFFFFu32
            } else {
                0xFFu32
            }
        }
        0x02 => {
            // memory's side of anything the ARM9's data cache holds (bus9.nim dc_*)
            if dc_apart(n, (a & 0x3FFFFF) as isize) {
                dc_mem_read::<width>(n, (a & 0x3FFFFF) as isize)
            } else {
                read7_rd::<width>(&n.main_ram, (a & 0x3FFFFF) as isize)
            }
        }
        0x03 => {
            let mut shared = false;
            let i = wram7(n, a, &mut shared);
            if shared { read7_rd::<width>(&n.shared_wram, i) } else { read7_rd::<width>(&n.arm7_wram, i) }
        }
        0x04 => {
            sync7(n);
            n.arm7.attn = true; // a read side effect may raise an IRQ (arm/cpu.nim run)
            n.dev7 = true; // a device: what an event may change (arm/cpu.nim loop_edge)
            if !io7_steady(a) {
                // the IPC FIFO pop is seen by the ARM9 too; the rest only by this CPU
                if (a & 0x00FF_FFFCu32) == 0x10_0000 {
                    n.idle_epoch += 1;
                } else {
                    n.idle_epoch7 += 1;
                }
            }
            if (a & 0x00FF_0000u32) >= 0x0080_0000u32 {
                // wifi: 16-bit ports with read side effects, so only the halfwords
                // actually accessed are read (a byte read reads its halfword)
                if width == 32 {
                    let lo = wifi::read16(&mut n.wifi, &mut n.sched, &mut n.irq7, a) as u32;
                    let hi = wifi::read16(&mut n.wifi, &mut n.sched, &mut n.irq7, a + 2) as u32;
                    return lo | (hi << 16);
                } else if width == 16 {
                    return wifi::read16(&mut n.wifi, &mut n.sched, &mut n.irq7, a) as u32;
                } else {
                    return ((wifi::read16(&mut n.wifi, &mut n.sched, &mut n.irq7, a & !1u32) as u32) >> ((a & 1) * 8))
                        & 0xFF;
                }
            }
            let w = io7_read(n, a & !3u32);
            // PORT: dropped when defined(ndsdebug) (log_io)
            if width == 32 {
                w
            } else if width == 16 {
                (w >> ((a & 2) * 8)) & 0xFFFF
            } else {
                (w >> ((a & 3) * 8)) & 0xFF
            }
        }
        0x06 => {
            n.dev7 = true;
            let off = (a & 0x3FFFF) as isize;
            // PORT: dropped when defined(nds_cap_survey)
            if width == 32 {
                vram::read32(&mut n.gpu.vram, vrArm7, off)
            } else if width == 16 {
                vram::read16(&mut n.gpu.vram, vrArm7, off) as u32
            } else {
                vram::read8(&mut n.gpu.vram, vrArm7, off) as u32
            }
        }
        0x08 | 0x09 | 0x0A => {
            n.dev7 = true;
            slot2_read::<width>(n, a, false)
        }
        _ => {
            note_unmapped(n, "arm7", a, false);
            0u32
        }
    }
}

/// write7's `wr` template: store `v` at `i`; true when memory changed
/// (the caller bumps its epoch, as Nim's `inc ep` before the store).
#[inline(always)]
pub fn write7_wr<const width: isize>(s: &mut [u8], i: isize, v: u32) -> bool {
    let i = i as usize;
    if width == 32 {
        if ld32(s, i) != v {
            st32(s, i, v);
            return true;
        }
    } else if width == 16 {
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

pub fn write7<const width: isize>(n: &mut Nds, a: u32, v: u32) {
    // PORT: watch_write dropped (its body is when defined(ndsdebug))
    if (a >> 24) - 2 >= 2 {
        n.idle_epoch += 1; // I/O, VRAM, slot 2
    }
    match a >> 24 {
        0x02 => {
            let i = (a & 0x3FFFFF) as isize;
            let held = n.tm.slot_of[(i >> 5) as usize];
            if held != 0 {
                // memory behind the ARM9's caches changes
                if held >= timing::IC_ONE {
                    ic_keep(n, i >> 5);
                }
                if (held & 0xFF) != 0 {
                    dc_write::<width>(n, i, v, false, false);
                } else if write7_wr::<width>(&mut n.main_ram, i, v) {
                    n.idle_epoch += 1;
                }
                n.idle_epoch += 1;
            } else if write7_wr::<width>(&mut n.main_ram, i, v) {
                n.idle_epoch += 1;
            }
        }
        0x03 => {
            let mut shared = false;
            let i = wram7(n, a, &mut shared);
            if shared {
                if write7_wr::<width>(&mut n.shared_wram, i, v) {
                    n.idle_epoch += 1;
                }
            } else if write7_wr::<width>(&mut n.arm7_wram, i, v) {
                n.idle_epoch7 += 1;
            }
        }
        0x04 => {
            let sh = (a & 3) * 8;
            let mask = if width == 32 {
                0xFFFF_FFFFu32
            } else if width == 16 {
                0xFFFFu32 << sh
            } else {
                0xFFu32 << sh
            };
            // PORT: dropped when defined(ndsdebug) (log_io)
            n.arm7.attn = true; // IE/IF/IME, HALTCNT, DMA, ... (arm/cpu.nim run)
            io7_write(n, a & !3u32, v << sh, mask);
        }
        0x06 => {
            let off = (a & 0x3FFFF) as isize;
            if width == 32 {
                vram::write32(&mut n.gpu.vram, vrArm7, off, v);
            } else if width == 16 {
                vram::write16(&mut n.gpu.vram, vrArm7, off, v as u16);
            } else {
                vram::write8(&mut n.gpu.vram, vrArm7, off, v as u8);
            }
        }
        0x08 | 0x09 | 0x0A => slot2_write::<width>(n, a, v, false),
        0x00 => {}
        _ => note_unmapped(n, "arm7", a, true),
    }
}

// --- CPU mixins --------------------------------------------------------

/// A data access takes the ARM7's one bus between two opcode fetches, so
/// the next fetch is nonsequential (bus7.nim has the evidence).
#[inline(always)]
pub fn break_fetch7(n: &mut Nds) {
    n.last_fetch7 = n.last_fetch7 | 1;
}

#[inline]
pub fn data_cost7<const width: isize>(n: &mut Nds, a: u32) {
    if n.dma7.dma_access {
        return;
    }
    let seq = a == n.last_data7 + (if width == 32 { 4u32 } else { 2u32 });
    n.last_data7 = a;
    break_fetch7(n);
    if (a >> 23) == 0x09 {
        // 0x04800000-0x04FFFFFF: the wifi regions
        n.wait7 += timing::wifi7(n.wifiwaitcnt, a, width, seq);
    } else {
        n.wait7 += timing::data7(a >> 24, width, seq, &n.slot7_t);
    }
}

#[inline]
pub fn fetch_cost7<const width: isize>(n: &mut Nds, a: u32) {
    n.last_data7 = timing::NO_ADDR;
    let after_data = a == (n.last_fetch7 & !1u32) + (if width == 32 { 4u32 } else { 2u32 });
    let seq = a == n.last_fetch7 + (if width == 32 { 4u32 } else { 2u32 });
    // a backward branch's target: a loop head (arm/cpu.nim loop_edge)
    if !seq && !after_data && a <= n.last_fetch7 {
        if n.arm7.wl_cold > 0 {
            n.arm7.wl_cold -= 1;
        } else if n.arm7.wl_on {
            cpu::loop_edge::<Arm7Bus>(n);
        }
    }
    n.last_fetch7 = a;
    let top = a >> 24;
    n.wait7 += timing::code7(top, width, seq, &n.slot7_t);
    if !seq && !after_data {
        n.wait7 += timing::code7(top, width, true, &n.slot7_t);
    }
}

/// 0x03800000-0x03FFFFFF: the ARM7's own WRAM (and its mirrors).
#[inline(always)]
pub fn wram7_fast(a: u32) -> bool {
    (a >> 23) == 7
}

#[inline(always)]
pub fn wram7_charge(n: &mut Nds, a: u32) {
    if !n.dma7.dma_access {
        n.last_data7 = a;
        break_fetch7(n);
        n.wait7 += 2;
    }
}

/// Nim `wram7_ptr(n, a, T)`: the byte index in `n.arm7_wram`.
#[inline(always)]
pub fn wram7_ptr(a: u32) -> usize {
    (a & 0xFFFF) as usize
}

/// write7's own-WRAM store: only a change can end a polling loop.
#[inline(always)]
pub fn wram7_store<const width: isize>(n: &mut Nds, a: u32, v: u32) {
    wram7_charge(n, a);
    sync7(n);
    // PORT: watch_write dropped (its body is when defined(ndsdebug))
    let p = wram7_ptr(a);
    if width == 32 {
        if ld32(&n.arm7_wram, p) != v {
            n.idle_epoch7 += 1;
            st32(&mut n.arm7_wram, p, v);
        }
    } else if width == 16 {
        if ld16(&n.arm7_wram, p) != v as u16 {
            n.idle_epoch7 += 1;
            st16(&mut n.arm7_wram, p, v as u16);
        }
    } else if n.arm7_wram[p] != v as u8 {
        n.idle_epoch7 += 1;
        n.arm7_wram[p] = v as u8;
    }
}

pub fn fetch_page7(n: &mut Nds, a: u32) {
    n.fpage7 = NO_PAGE;
    match a >> 24 {
        0x00 => {
            if a >= 0x4000 {
                return;
            }
            n.fptr7 = HostPtr { mem: nmBios7, off: a & 0x3000 };
        }
        0x02 => {
            let p = ((a & 0x3FFFFF) >> 12) as isize;
            if n.tm.page_apart[p as usize] != 0 {
                return;
            }
            n.fptr7 = HostPtr { mem: nmMainRam, off: (p << 12) as u32 };
        }
        0x03 => {
            let mut shared = false;
            let i = wram7(n, a & !0xFFFu32, &mut shared);
            n.fptr7 = if shared {
                HostPtr { mem: nmSharedWram, off: i as u32 }
            } else {
                HostPtr { mem: nmArm7Wram, off: i as u32 }
            };
        }
        _ => return,
    }
    n.fseq7 = [timing::code7(a >> 24, 16, true, &n.slot7_t), timing::code7(a >> 24, 32, true, &n.slot7_t)];
    n.fjump7 = [
        timing::code7(a >> 24, 16, false, &n.slot7_t) + n.fseq7[0],
        timing::code7(a >> 24, 32, false, &n.slot7_t) + n.fseq7[1],
    ];
    n.fpage7 = a >> 12;
}

#[inline(never)]
pub fn fetch_slow7<const width: isize>(n: &mut Nds, a: u32) -> u32 {
    fetch_cost7::<width>(n, a);
    let result = read7::<width>(n, a);
    if (a >> 12) != n.fpage7 {
        fetch_page7(n, a);
    }
    result
}

#[inline(always)]
pub fn fetch_jump7<const width: isize>(n: &mut Nds, a: u32) {
    let k: usize = if width == 32 { 1 } else { 0 };
    n.last_data7 = timing::NO_ADDR;
    if a == (n.last_fetch7 & !1u32) + (if width == 32 { 4u32 } else { 2u32 }) {
        // the next opcode after a data access that broke the sequence
        n.last_fetch7 = a;
        n.wait7 += n.fjump7[k] - n.fseq7[k];
    } else {
        if a <= n.last_fetch7 {
            // a backward branch's target: a loop head
            if n.arm7.wl_cold > 0 {
                n.arm7.wl_cold -= 1;
            } else if n.arm7.wl_on {
                cpu::loop_edge::<Arm7Bus>(n);
            }
        }
        n.last_fetch7 = a;
        n.wait7 += n.fjump7[k];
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
            wram7_charge(n, a);
            return n.arm7_wram[wram7_ptr(a)] as u32;
        }
        data_cost7::<8>(n, a);
        read7::<8>(n, a)
    }
    #[inline]
    fn read16(n: &mut Nds, a: u32) -> u32 {
        if wram7_fast(a) {
            wram7_charge(n, a);
            return ld16(&n.arm7_wram, wram7_ptr(a)) as u32;
        }
        data_cost7::<16>(n, a);
        read7::<16>(n, a)
    }
    #[inline]
    fn read32(n: &mut Nds, a: u32) -> u32 {
        if wram7_fast(a) {
            wram7_charge(n, a);
            return ld32(&n.arm7_wram, wram7_ptr(a));
        }
        data_cost7::<32>(n, a);
        read7::<32>(n, a)
    }

    #[inline]
    fn write8(n: &mut Nds, a: u32, v: u8) {
        if wram7_fast(a) {
            wram7_store::<8>(n, a, v as u32);
            return;
        }
        data_cost7::<8>(n, a);
        sync7(n);
        write7::<8>(n, a, v as u32);
    }
    #[inline]
    fn write16(n: &mut Nds, a: u32, v: u16) {
        if wram7_fast(a) {
            wram7_store::<16>(n, a, v as u32);
            return;
        }
        data_cost7::<16>(n, a);
        sync7(n);
        write7::<16>(n, a, v as u32);
    }
    #[inline]
    fn write32(n: &mut Nds, a: u32, v: u32) {
        if wram7_fast(a) {
            wram7_store::<32>(n, a, v);
            return;
        }
        data_cost7::<32>(n, a);
        sync7(n);
        write7::<32>(n, a, v);
    }

    #[inline(always)]
    fn fetch32(n: &mut Nds, a: u32) -> u32 {
        if (a >> 12) == n.fpage7 && a == n.last_fetch7 + 4 {
            // fetch_cost7's sequential case, then read7
            n.last_data7 = timing::NO_ADDR;
            n.last_fetch7 = a;
            n.wait7 += n.fseq7[1];
            return ld32(host_bytes(n, n.fptr7), (a & 0xFFF) as usize);
        }
        if (a >> 12) == n.fpage7 {
            fetch_jump7::<32>(n, a);
            return ld32(host_bytes(n, n.fptr7), (a & 0xFFF) as usize);
        }
        fetch_slow7::<32>(n, a)
    }
    #[inline(always)]
    fn fetch16(n: &mut Nds, a: u32) -> u32 {
        if (a >> 12) == n.fpage7 && a == n.last_fetch7 + 2 {
            n.last_data7 = timing::NO_ADDR;
            n.last_fetch7 = a;
            n.wait7 += n.fseq7[0];
            return ld16(host_bytes(n, n.fptr7), (a & 0xFFF) as usize) as u32;
        }
        if (a >> 12) == n.fpage7 {
            fetch_jump7::<16>(n, a);
            return ld16(host_bytes(n, n.fptr7), (a & 0xFFF) as usize) as u32;
        }
        fetch_slow7::<16>(n, a)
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
        irq::line(&n.irq7)
    }
    /// Halt ends on (IE and IF) != 0 whatever IME says; sleep only through
    /// `wake_from_sleep` (nds.nim).
    #[inline]
    fn irq_wake(n: &mut Nds) -> bool {
        !n.sleeping && irq::wake(&n.irq7)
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
        n.hle_bios7 && hle_bios::hle_swi::<Arm7Bus>(n, comment)
    }

    /// nds.nim `slice_cut(b: Arm7Bus)`.
    #[inline]
    fn slice_cut(n: &mut Nds) -> i64 {
        if n.long_slice { crate::nds::nds::slice_cut(n) } else { i64::MAX }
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
        read7::<32>(n, a)
    }
    pub fn spu_write32(n: &mut Nds, a: u32, v: u32) {
        write7::<32>(n, a, v)
    }
}
