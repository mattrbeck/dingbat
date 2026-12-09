//! Port of `src/dingbat/gba/hle_bios.nim`: the HLE BIOS. hle_sound.nim,
//! which it includes at line 230, is `hle_sound.rs`.

use super::*;

#[inline]
pub fn hle_busy(gba: &mut Gba, n: isize) {
    add_cycles(gba, n);
}

#[inline]
pub fn div_align_shifts(n: u32, d: u32) -> isize {
    if n >> 1 <= d {
        return 0;
    }
    let s = d.leading_zeros() as isize - n.leading_zeros() as isize; // >= 1 here
    if (d << (s - 1) as u32) >= (n >> 1) {
        s - 1
    } else {
        s
    }
}

#[inline]
pub fn div_body_cycles(n: u32, d: u32) -> isize {
    if d == 0 {
        return 19;
    }
    let t = div_align_shifts(n, d);
    let mut result = 19 + t * 13;
    if (d << t as u32) == (n >> 1) {
        result += 8;
    }
    result
}

#[inline]
pub fn read_intr_mirror(gba: &mut Gba) -> u16 {
    gba.bus.wram_chip[0x7FF8] as u16 | ((gba.bus.wram_chip[0x7FF9] as u16) << 8)
}

#[inline]
pub fn write_intr_mirror(gba: &mut Gba, value: u16) {
    gba.bus.wram_chip[0x7FF8] = value as u8;
    gba.bus.wram_chip[0x7FF9] = (value >> 8) as u8;
}

#[inline]
pub fn svc_sp(gba: &mut Gba) -> u32 {
    if CpuMode(gba.cpu.cpsr.mode() as u8) == modeSVC {
        gba.cpu.r[13]
    } else {
        gba.cpu.reg_banks[mode_bank(modeSVC) as usize][5]
    }
}

#[inline]
pub fn sys_sp(gba: &mut Gba) -> u32 {
    if mode_bank(CpuMode(gba.cpu.cpsr.mode() as u8)) == 0 {
        gba.cpu.r[13]
    } else {
        gba.cpu.reg_banks[0][5]
    }
}

#[inline]
pub fn sys_lr(gba: &mut Gba) -> u32 {
    if mode_bank(CpuMode(gba.cpu.cpsr.mode() as u8)) == 0 {
        gba.cpu.r[14]
    } else {
        gba.cpu.reg_banks[0][6]
    }
}

#[inline]
pub fn set_sys_lr(gba: &mut Gba, v: u32) {
    if mode_bank(CpuMode(gba.cpu.cpsr.mode() as u8)) == 0 {
        gba.cpu.r[14] = v;
    } else {
        gba.cpu.reg_banks[0][6] = v;
    }
}

// --- System-stack wait states ---

#[inline]
pub fn sys_stack_waits(gba: &mut Gba) -> (isize, isize) {
    let page = bits_range(sys_sp(gba), 24, 27) as usize;
    (
        0.max(gba.bus.wait32_n[page] as isize - 1),
        0.max(gba.bus.wait32_s[page] as isize - 1),
    )
}

#[inline]
pub fn stack_block(waits: (isize, isize), words: isize) -> isize {
    if words <= 0 {
        0
    } else {
        waits.0 + (words - 1) * waits.1
    }
}

pub fn swi_frame(swi_num: u32) -> (isize, isize, isize) {
    match swi_num {
        0x04 | 0x05 => (2, 2, 0),
        _ => (0, 0, 0),
    }
}

pub fn swi_stack_entry(gba: &mut Gba, swi_num: u32) -> isize {
    let w = sys_stack_waits(gba);
    if w.0 == 0 && w.1 == 0 {
        return 0;
    }
    stack_block(w, 2) + stack_block(w, swi_frame(swi_num).0)
}

pub fn swi_stack_exit(gba: &mut Gba, swi_num: u32) -> isize {
    let w = sys_stack_waits(gba);
    if w.0 == 0 && w.1 == 0 {
        return 0;
    }
    let f = swi_frame(swi_num);
    stack_block(w, f.1) + stack_block(w, f.2) + stack_block(w, 2)
}

#[inline]
pub fn set_sys_sp(gba: &mut Gba, v: u32) {
    if mode_bank(CpuMode(gba.cpu.cpsr.mode() as u8)) == 0 {
        gba.cpu.r[13] = v;
    } else {
        gba.cpu.reg_banks[0][5] = v;
    }
}

knob!(INTRWAIT_TUNE: isize = 44);

pub fn check_intr_wait(gba: &mut Gba) {
    let hit = read_intr_mirror(gba) & gba.cpu.intr_wait_mask;
    // IME is set again on every pass
    gba.interrupts.ime = true;
    if hit != 0 {
        let m = read_intr_mirror(gba) & !hit;
        write_intr_mirror(gba, m);
        set_intr_wait_active(&mut gba.cpu, false);
        // Return protocol: r0 = matched bits, r3 = 0, the saved registers from
        // their stack slots.
        gba.cpu.r[0] = hit as u32;
        gba.cpu.r[3] = 0;
        let a = svc_sp(gba) - 8;
        gba.cpu.r[12] = read_word_internal(gba, a);
        {
            let usp = sys_sp(gba) + 16; // the routine's two words and the SWI's two
            gba.cpu.r[4] = read_word_internal(gba, usp - 16);
            gba.cpu.r[2] = read_word_internal(gba, usp - 8);
            let lr = read_word_internal(gba, usp - 4);
            set_sys_lr(gba, lr);
            set_sys_sp(gba, usp);
        }
        gba.bus.bios_latch = 0xE3A02004u32;
        let n = INTRWAIT_TUNE + swi_stack_exit(gba, 0x04)
            - (if HALT_WAKE_RUNS_ONE { HALT_WAKE_INSTR_COST } else { 0 });
        add_cycles(gba, n);
    } else {
        // Re-halt with the registers a handler finds during the wait
        gba.cpu.r[0] = 0;
        gba.cpu.r[12] = 0x04000000u32;
        gba.cpu.r[2] = read_intr_mirror(gba) as u32;
        gba.cpu.r[4] = 1;
        set_sys_lr(gba, 0x34Cu32);
        if gba.cpu.cpsr.irq_disable() {
            // IRQs masked in CPSR: the wait never ends. Charge its time, else the
            // re-halt wakes on the same cycle and the frame never ends.
            add_cycles(gba, INTRWAIT_TUNE);
        }
        set_halted(&mut gba.cpu, true);
        schedule_interrupt_check(gba, 0);
    }
}

pub const SWI_HLE_BASE: isize = 48;
knob!(SOFTRESET_BODY: isize = 810);

knob!(HALT_RETURN_COST: isize = 21);

// --- Routine-body cost models ---

#[inline]
pub fn hle_body_start(gba: &mut Gba) -> i64 {
    gba.scheduler.cycles as i64 + gba.bus.cycles as i64
}

#[inline]
pub fn hle_body_now(gba: &mut Gba) -> i64 {
    hle_body_start(gba) - gba.bus.dma_stall_total
}

#[inline]
pub fn hle_charge_body(gba: &mut Gba, t0: i64, model: isize) {
    let charged = (hle_body_now(gba) - t0) as isize;
    if model > charged {
        hle_busy(gba, model - charged);
    }
}

#[inline]
pub fn hle_irq_now(gba: &mut Gba) -> bool {
    irq_line(&gba.cpu) && !gba.cpu.cpsr.irq_disable()
}

pub fn hle_step(gba: &mut Gba, remain: isize) -> isize {
    catch_up(gba);
    let now = gba.scheduler.cycles as i64 + gba.bus.cycles as i64;
    let ev = (gba.scheduler.next_event as u64).min(1u64 << 60) as i64;
    (ev - now).clamp(1i64, remain as i64) as isize
}

#[inline]
pub fn hle_frame_ended(gba: &mut Gba) -> bool {
    gba.ppu.frame != 0
}

pub fn hle_charge_units_interruptible(gba: &mut Gba, n: isize) -> isize {
    let mut remain = n;
    let mut first = true;
    while remain > 0 {
        let step = if first && hle_irq_now(gba) { 1 } else { hle_step(gba, remain) };
        first = false;
        hle_busy(gba, step);
        remain -= step;
        if remain > 0 {
            catch_up(gba);
            if hle_irq_now(gba) || hle_frame_ended(gba) {
                return remain;
            }
        }
    }
    0
}

pub fn hle_handler_refill_extra(gba: &mut Gba, cur: u32) -> isize {
    let bus = &gba.bus;
    let page = bits_range(cur, 24, 27) as usize;
    let refill = if gba.cpu.cpsr.thumb() {
        bus.wait16_n[page] as isize + bus.wait16_s[page] as isize
    } else {
        bus.wait32_n[page] as isize + bus.wait32_s[page] as isize
    };
    0.max(refill - (bus.wait32_n[0] as isize + bus.wait32_s[0] as isize))
}

#[inline]
pub fn hle_park_frame_extra(gba: &mut Gba, cur: u32) -> isize {
    if hle_irq_now(gba) {
        0
    } else {
        hle_handler_refill_extra(gba, cur)
    }
}

// (hle_sound.nim is included here: hle_sound.rs)

#[cfg(feature = "biosdrvtrace")]
thread_local! {
    // tests/biosdrv_probe.nim: every SWI the CPU executes (HLE or real BIOS)
    // PORT: a Nim closure over the machine is a fn that is handed it.
    pub static bdSwiHook: core::cell::Cell<Option<fn(&mut Gba, u32)>> = const { core::cell::Cell::new(None) };
    // ... and the address of every instruction about to execute
    pub static bdPcHook: core::cell::Cell<Option<fn(&mut Gba, u32)>> = const { core::cell::Cell::new(None) };
}
// PORT: dropped when defined(switrace) (swtStack, swt_now, swt_swi, swt_pc)

#[inline]
pub fn hle_guest_code(swi_num: u32) -> bool {
    match swi_num {
        0x01 | 0x02 | 0x04..=0x19 | 0x1F => true,
        _ => false,
    }
}

#[inline]
pub fn hle_takes(gba: &mut Gba, swi_num: u32) -> bool {
    if hle_guest_code(swi_num) {
        return false;
    }
    if gba.bus.stub_bios {
        return true;
    }
    match swi_num {
        0x1Au32..=0x1Eu32 | 0x20u32..=0x24u32 | 0x28u32 | 0x29u32 => false,
        _ => true,
    }
}

pub fn hle_swi(gba: &mut Gba, swi_num: u32) {
    let t_entry = hle_body_start(gba);
    sd_swi_t0.set(t_entry); // the sound driver places its register writes from here
    let _rfs_entry = gba.bus.rom_free_since;
    // Unused continuation field, kept in save states: always cleared
    gba.cpu.copy_cont_pc = 0;
    // Init, Mode, VSync and VSyncOff pay the dispatch charge themselves
    if [0x1Au32, 0x1B, 0x1D, 0x28].contains(&swi_num) && gba.bus.stub_bios {
        sd_owed.set(SWI_HLE_BASE);
    } else {
        hle_busy(gba, SWI_HLE_BASE);
    }
    // BIOS open-bus latch: the last opcode the BIOS fetches before returning
    gba.bus.bios_latch = 0xE3A02004u32;
    // The return refills the caller's pipeline: N + S fetch in its region,
    // plus one more sequential halfword slot
    {
        let page = bits_range(gba.cpu.r[15], 24, 27) as usize;
        if gba.cpu.cpsr.thumb() {
            let n = gba.bus.wait16_n[page] as isize + gba.bus.wait16_s[page] as isize;
            add_cycles(gba, n);
        } else {
            let n = gba.bus.wait32_n[page] as isize + gba.bus.wait32_s[page] as isize;
            add_cycles(gba, n);
        }
        let n = gba.bus.wait16_s[page] as isize - 1;
        add_cycles(gba, n);
        // The swi flushed the ROM fetch stream; forget burst/prefetch state
        gba.bus.rom_hot = false;
        gba.bus.rom_next_addr = 1; // never matches (halfword-aligned addresses)
        gba.bus.rom_free_since = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
    }
    // The return path is charged up front for the routines left here.
    let stk_on = swi_num == 0x03;
    let stk_exit = if stk_on { swi_stack_exit(gba, swi_num) } else { 0 };
    if stk_on {
        let n = swi_stack_entry(gba, swi_num);
        hle_busy(gba, n);
    }
    // Anchor for the routine-body cost models
    let body_t0 = hle_body_now(gba);
    // Every SWI pushes {r2, lr} on the System stack before its routine
    if swi_num != 0x00 {
        // SoftReset wipes this RAM anyway
        let usp = sys_sp(gba);
        let lr = sys_lr(gba);
        write_word_internal(gba, usp - 4, lr);
        let r2 = gba.cpu.r[2];
        write_word_internal(gba, usp - 8, r2);
    }
    match swi_num {
        0x00 => {
            // SoftReset, or the stub BIOS's boot traps
            // set_reg(15, target - step) lands on `target`. Capture before any CPSR change.
            let isa_step = if gba.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
            if gba.bus.stub_bios && sd_trap(gba) {
                // a sound-driver routine's stub continuation (hle_sound.rs)
            } else if gba.cpu.r[15] == 8u32 {
                // Boot trap #1: the game jumped to the reset vector, and the BIOS
                // re-runs its boot. I/O deltas diffed from the real BIOS.
                write_half(gba, 0x04000000u32, 0x0080u16); // DISPCNT: forced blank
                write_half(gba, 0x04000004u32, 0x0000u16); // DISPSTAT
                for a in (0x04000008u32..=0x0400001Eu32).step_by(2) {
                    // BGxCNT, scrolls
                    write_half(gba, a, 0);
                }
                // BG2/BG3 affine left at the identity transform
                for base in [0x04000020u32, 0x04000030u32] {
                    write_half(gba, base, 0x0100u16); // PA
                    write_half(gba, base + 2, 0); // PB
                    write_half(gba, base + 4, 0); // PC
                    write_half(gba, base + 6, 0x0100u16); // PD
                    write_word(gba, base + 8, 0); // X
                    write_word(gba, base + 12, 0); // Y
                }
                for a in (0x04000040u32..=0x04000054u32).step_by(2) {
                    // WIN/MOSAIC/BLD
                    write_half(gba, a, 0);
                }
                // Sound: channel registers cleared while the master enable is on,
                // FIFOs reset, master off
                write_half(gba, 0x04000084u32, 0x0080u16);
                for a in (0x04000060u32..=0x04000080u32).step_by(2) {
                    write_half(gba, a, 0);
                }
                write_half(gba, 0x04000082u32, 0x880Eu16);
                write_half(gba, 0x04000084u32, 0x0000u16);
                write_half(gba, 0x04000088u32, 0x0200u16); // SOUNDBIAS
                // DMA + timers off (counters stay frozen)
                for a in [
                    0x040000BAu32, 0x040000C6u32, 0x040000D2u32, 0x040000DEu32,
                    0x04000102u32, 0x04000106u32, 0x0400010Au32, 0x0400010Eu32,
                ] {
                    write_half(gba, a, 0);
                }
                write_half(gba, 0x04000132u32, 0x0000u16); // KEYCNT
                write_half(gba, 0x04000134u32, 0x800Fu16); // RCNT
                write_half(gba, 0x04000200u32, 0x0000u16); // IE
                write_half(gba, 0x04000202u32, 0xFFFFu16); // IF: acknowledge everything
                write_half(gba, 0x04000204u32, 0x0000u16); // WAITCNT
                write_half(gba, 0x04000208u32, 0x0000u16); // IME
                for i in 0x7E00..0x8000 {
                    // BIOS work RAM
                    gba.bus.wram_chip[i] = 0;
                }
                set_intr_wait_active(&mut gba.cpu, false);
                // Park in the stub's wait loop (r0/r2 are its inputs)
                gba.cpu.r[0] = 0x04000000u32;
                gba.cpu.r[2] = 270; // vblank starts between vector entry and ROM re-entry
                let _ = set_reg(gba, 15, 0x200u32 - isa_step);
            } else if gba.cpu.r[15] == 0x234u32 {
                // Boot trap #2: the wait loop finished; hand the ROM the post-boot
                // register file
                switch_mode(gba, modeSYS);
                gba.cpu.cpsr = PSR(modeSYS.0 as u32);
                for i in 0..=12 {
                    gba.cpu.r[i] = 0;
                }
                gba.cpu.r[13] = 0x03007F00u32;
                gba.cpu.r[14] = 0x08000000u32;
                gba.cpu.reg_banks[mode_bank(modeUSR) as usize][5] = 0x03007F00u32;
                gba.cpu.reg_banks[mode_bank(modeIRQ) as usize][5] = 0x03007FA0u32;
                gba.cpu.reg_banks[mode_bank(modeIRQ) as usize][6] = 0;
                gba.cpu.reg_banks[mode_bank(modeSVC) as usize][5] = 0x03007FE0u32;
                gba.cpu.reg_banks[mode_bank(modeSVC) as usize][6] = 0;
                gba.bus.bios_latch = 0xE129F000u32; // GBATEK, Reading from BIOS Memory
                let _ = set_reg(gba, 15, 0x08000000u32 - isa_step);
            } else {
                let return_flag = gba.bus.wram_chip[0x7FFA];
                for i in 0x7E00..0x8000 {
                    gba.bus.wram_chip[i] = 0;
                }
                hle_busy(gba, SOFTRESET_BODY);
                // switch_mode so the live r13/r14 rebank (a direct CPSR write would not)
                switch_mode(gba, modeSYS);
                gba.cpu.cpsr = PSR(modeSYS.0 as u32);
                for i in 0..=12 {
                    gba.cpu.r[i] = 0;
                }
                gba.cpu.r[13] = 0x03007F00u32;
                gba.cpu.r[14] = 0;
                gba.cpu.reg_banks[mode_bank(modeUSR) as usize][5] = 0x03007F00u32;
                gba.cpu.reg_banks[mode_bank(modeIRQ) as usize][5] = 0x03007FA0u32;
                gba.cpu.reg_banks[mode_bank(modeIRQ) as usize][6] = 0;
                gba.cpu.reg_banks[mode_bank(modeSVC) as usize][5] = 0x03007FE0u32;
                gba.cpu.reg_banks[mode_bank(modeSVC) as usize][6] = 0;
                set_intr_wait_active(&mut gba.cpu, false);
                let reset_addr = if return_flag == 0 { 0x08000000u32 } else { 0x02000000u32 };
                let _ = set_reg(gba, 15, reset_addr - isa_step); // see isa_step
            }
        }
        0x03 => {
            // Stop
            add_cycles(gba, -HALT_RETURN_COST);
            set_halt_resume_charge(&mut gba.cpu, HALT_RETURN_COST as i32 + stk_exit as i32);
            gba.cpu.halt_resume_addr =
                if gba.cpu.cpsr.thumb() { gba.cpu.r[15] - 2 } else { gba.cpu.r[15] - 4 };
            // As Halt; r2 holds the 0x80 it wrote to HALTCNT
            let a = svc_sp(gba) - 8;
            let r12 = gba.cpu.r[12];
            write_word_internal(gba, a, r12);
            gba.cpu.r[12] = 0x04000000u32;
            gba.cpu.r[2] = 0x80;
            set_sys_lr(gba, 0x170u32);
            let sp = sys_sp(gba) - 8;
            set_sys_sp(gba, sp); // dispatcher {r2, lr} frame stays live
            gba.cpu.halt_resume_pop = true; // ...and the resume pops it back
            set_halted(&mut gba.cpu, true);
            gba.cpu.stopped = true;
            gba.ppu.render_dirty = true; // Stop blanks the LCD with no memory write
            schedule_interrupt_check(gba, 0);
        }
        0x1A => sd_init(gba),
        0x1B => sd_mode(gba),
        0x1D => sd_vsync(gba),
        0x1E => sd_channel_clear(gba),
        0x28 => sd_vsync_off(gba),
        0x29 => sd_vsync_on(gba),
        0x20 | 0x21 | 0x22 | 0x23 | 0x24 => {
            // MusicPlayer stubs (not timed: their cost follows the player)
        }
        0x1C => sd_main(gba), // SoundDriverMain: hle_sound.rs
        0x2A => {
            // SoundGetJumpList: copy the 36 sound-driver pointers from the BIOS
            // table (0x3738) to [r0]. On return: r0 past the destination, r1 = 0,
            // r2 past the table, r3 = the last entry.
            let mut dst = gba.cpu.r[0];
            let mut last = 0u32;
            for i in 0..36 {
                // Direct read: the BIOS-protection latch does not apply to BIOS code
                let o = 0x3738 + i * 4;
                last = gba.bus.bios[o] as u32
                    | ((gba.bus.bios[o + 1] as u32) << 8)
                    | ((gba.bus.bios[o + 2] as u32) << 16)
                    | ((gba.bus.bios[o + 3] as u32) << 24);
                write_word(gba, dst, last);
                dst += 4;
            }
            gba.cpu.r[0] = dst;
            gba.cpu.r[1] = 0;
            gba.cpu.r[2] = 0x37C8u32;
            gba.cpu.r[3] = last;
            // Official BIOS, TM0 around the swi: 1257/1437/1293 cycles for an
            // IWRAM/EWRAM/VRAM destination, dispatch included. 3 / 32 fits.
            let dst_page = bits_range(gba.cpu.r[0], 24, 27) as usize;
            let model = 3 + 36 * (32 + gba.bus.wait32_n[dst_page] as isize);
            hle_charge_body(gba, body_t0, model);
        }
        0x25 => {
            // MultiBoot
            gba.cpu.r[0] = 1u32; // failure: multiboot is not emulated
        }
        _ => {
            eprintln!("unimplemented SWI: 0x{:02X}", swi_num & 0xFF);
        }
    }
}
