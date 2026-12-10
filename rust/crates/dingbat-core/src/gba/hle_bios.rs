//! Port of `src/dingbat/gba/hle_bios.nim`: the HLE BIOS. hle_sound.nim,
//! which it includes at line 230, is `hle_sound.rs`.

use super::*;

impl Gba {
    #[inline]
    pub fn hle_busy(&mut self, n: isize) {
        self.add_cycles(n);
    }
}

#[inline]
pub fn div_align_shifts(n: u32, d: u32) -> isize {
    if n >> 1 <= d {
        return 0;
    }
    let s = d.leading_zeros() as isize - n.leading_zeros() as isize; // >= 1 here
    if (d << (s - 1) as u32) >= (n >> 1) { s - 1 } else { s }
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

impl Gba {
    #[inline]
    pub fn read_intr_mirror(&mut self) -> u16 {
        self.bus.wram_chip[0x7FF8] as u16 | ((self.bus.wram_chip[0x7FF9] as u16) << 8)
    }

    #[inline]
    pub fn write_intr_mirror(&mut self, value: u16) {
        self.bus.wram_chip[0x7FF8] = value as u8;
        self.bus.wram_chip[0x7FF9] = (value >> 8) as u8;
    }

    #[inline]
    pub fn svc_sp(&mut self) -> u32 {
        if CpuMode(self.cpu.cpsr.mode() as u8) == modeSVC {
            self.cpu.r[13]
        } else {
            self.cpu.reg_banks[mode_bank(modeSVC) as usize][5]
        }
    }

    #[inline]
    pub fn sys_sp(&mut self) -> u32 {
        if mode_bank(CpuMode(self.cpu.cpsr.mode() as u8)) == 0 { self.cpu.r[13] } else { self.cpu.reg_banks[0][5] }
    }

    #[inline]
    pub fn sys_lr(&mut self) -> u32 {
        if mode_bank(CpuMode(self.cpu.cpsr.mode() as u8)) == 0 { self.cpu.r[14] } else { self.cpu.reg_banks[0][6] }
    }

    #[inline]
    pub fn set_sys_lr(&mut self, v: u32) {
        if mode_bank(CpuMode(self.cpu.cpsr.mode() as u8)) == 0 {
            self.cpu.r[14] = v;
        } else {
            self.cpu.reg_banks[0][6] = v;
        }
    }

    // --- System-stack wait states ---

    #[inline]
    pub fn sys_stack_waits(&mut self) -> (isize, isize) {
        let page = bits_range(self.sys_sp(), 24, 27) as usize;
        (0.max(self.bus.wait32_n[page] as isize - 1), 0.max(self.bus.wait32_s[page] as isize - 1))
    }
}

#[inline]
pub fn stack_block(waits: (isize, isize), words: isize) -> isize {
    if words <= 0 { 0 } else { waits.0 + (words - 1) * waits.1 }
}

pub fn swi_frame(swi_num: u32) -> (isize, isize, isize) {
    match swi_num {
        0x04 | 0x05 => (2, 2, 0),
        _ => (0, 0, 0),
    }
}

impl Gba {
    pub fn swi_stack_entry(&mut self, swi_num: u32) -> isize {
        let w = self.sys_stack_waits();
        if w.0 == 0 && w.1 == 0 {
            return 0;
        }
        stack_block(w, 2) + stack_block(w, swi_frame(swi_num).0)
    }

    pub fn swi_stack_exit(&mut self, swi_num: u32) -> isize {
        let w = self.sys_stack_waits();
        if w.0 == 0 && w.1 == 0 {
            return 0;
        }
        let f = swi_frame(swi_num);
        stack_block(w, f.1) + stack_block(w, f.2) + stack_block(w, 2)
    }

    #[inline]
    pub fn set_sys_sp(&mut self, v: u32) {
        if mode_bank(CpuMode(self.cpu.cpsr.mode() as u8)) == 0 {
            self.cpu.r[13] = v;
        } else {
            self.cpu.reg_banks[0][5] = v;
        }
    }
}

knob!(INTRWAIT_TUNE: isize = 44);

impl Gba {
    pub fn check_intr_wait(&mut self) {
        let hit = self.read_intr_mirror() & self.cpu.intr_wait_mask;
        // IME is set again on every pass
        self.interrupts.ime = true;
        if hit != 0 {
            let m = self.read_intr_mirror() & !hit;
            self.write_intr_mirror(m);
            self.cpu.set_intr_wait_active(false);
            // Return protocol: r0 = matched bits, r3 = 0, the saved registers from
            // their stack slots.
            self.cpu.r[0] = hit as u32;
            self.cpu.r[3] = 0;
            let a = self.svc_sp() - 8;
            self.cpu.r[12] = self.read_word_internal(a);
            {
                let usp = self.sys_sp() + 16; // the routine's two words and the SWI's two
                self.cpu.r[4] = self.read_word_internal(usp - 16);
                self.cpu.r[2] = self.read_word_internal(usp - 8);
                let lr = self.read_word_internal(usp - 4);
                self.set_sys_lr(lr);
                self.set_sys_sp(usp);
            }
            self.bus.bios_latch = 0xE3A02004u32;
            let n =
                INTRWAIT_TUNE + self.swi_stack_exit(0x04) - (if HALT_WAKE_RUNS_ONE { HALT_WAKE_INSTR_COST } else { 0 });
            self.add_cycles(n);
        } else {
            // Re-halt with the registers a handler finds during the wait
            self.cpu.r[0] = 0;
            self.cpu.r[12] = 0x04000000u32;
            self.cpu.r[2] = self.read_intr_mirror() as u32;
            self.cpu.r[4] = 1;
            self.set_sys_lr(0x34Cu32);
            if self.cpu.cpsr.irq_disable() {
                // IRQs masked in CPSR: the wait never ends. Charge its time, else the
                // re-halt wakes on the same cycle and the frame never ends.
                self.add_cycles(INTRWAIT_TUNE);
            }
            self.cpu.set_halted(true);
            self.schedule_interrupt_check(0);
        }
    }
}

pub const SWI_HLE_BASE: isize = 48;
knob!(SOFTRESET_BODY: isize = 810);

knob!(HALT_RETURN_COST: isize = 21);

// --- Routine-body cost models ---

impl Gba {
    #[inline]
    pub fn hle_body_start(&mut self) -> i64 {
        self.scheduler.cycles as i64 + self.bus.cycles as i64
    }

    #[inline]
    pub fn hle_body_now(&mut self) -> i64 {
        self.hle_body_start() - self.bus.dma_stall_total
    }

    #[inline]
    pub fn hle_charge_body(&mut self, t0: i64, model: isize) {
        let charged = (self.hle_body_now() - t0) as isize;
        if model > charged {
            self.hle_busy(model - charged);
        }
    }

    #[inline]
    pub fn hle_irq_now(&mut self) -> bool {
        self.cpu.irq_line() && !self.cpu.cpsr.irq_disable()
    }

    pub fn hle_step(&mut self, remain: isize) -> isize {
        self.catch_up();
        let now = self.scheduler.cycles as i64 + self.bus.cycles as i64;
        let ev = (self.scheduler.next_event as u64).min(1u64 << 60) as i64;
        (ev - now).clamp(1i64, remain as i64) as isize
    }

    #[inline]
    pub fn hle_frame_ended(&mut self) -> bool {
        self.ppu.frame != 0
    }

    pub fn hle_charge_units_interruptible(&mut self, n: isize) -> isize {
        let mut remain = n;
        let mut first = true;
        while remain > 0 {
            let step = if first && self.hle_irq_now() { 1 } else { self.hle_step(remain) };
            first = false;
            self.hle_busy(step);
            remain -= step;
            if remain > 0 {
                self.catch_up();
                if self.hle_irq_now() || self.hle_frame_ended() {
                    return remain;
                }
            }
        }
        0
    }

    pub fn hle_handler_refill_extra(&mut self, cur: u32) -> isize {
        let bus = &self.bus;
        let page = bits_range(cur, 24, 27) as usize;
        let refill = if self.cpu.cpsr.thumb() {
            bus.wait16_n[page] as isize + bus.wait16_s[page] as isize
        } else {
            bus.wait32_n[page] as isize + bus.wait32_s[page] as isize
        };
        0.max(refill - (bus.wait32_n[0] as isize + bus.wait32_s[0] as isize))
    }

    #[inline]
    pub fn hle_park_frame_extra(&mut self, cur: u32) -> isize {
        if self.hle_irq_now() { 0 } else { self.hle_handler_refill_extra(cur) }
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

impl Gba {
    #[inline]
    pub fn hle_takes(&mut self, swi_num: u32) -> bool {
        if hle_guest_code(swi_num) {
            return false;
        }
        if self.bus.stub_bios {
            return true;
        }
        match swi_num {
            0x1Au32..=0x1Eu32 | 0x20u32..=0x24u32 | 0x28u32 | 0x29u32 => false,
            _ => true,
        }
    }

    pub fn hle_swi(&mut self, swi_num: u32) {
        let t_entry = self.hle_body_start();
        self.sd_swi_t0 = t_entry; // the sound driver places its register writes from here
        let _rfs_entry = self.bus.rom_free_since;
        // Unused continuation field, kept in save states: always cleared
        self.cpu.copy_cont_pc = 0;
        // Init, Mode, VSync and VSyncOff pay the dispatch charge themselves
        if [0x1Au32, 0x1B, 0x1D, 0x28].contains(&swi_num) && self.bus.stub_bios {
            self.sd_owed = SWI_HLE_BASE;
        } else {
            self.hle_busy(SWI_HLE_BASE);
        }
        // BIOS open-bus latch: the last opcode the BIOS fetches before returning
        self.bus.bios_latch = 0xE3A02004u32;
        // The return refills the caller's pipeline: N + S fetch in its region,
        // plus one more sequential halfword slot
        {
            let page = bits_range(self.cpu.r[15], 24, 27) as usize;
            if self.cpu.cpsr.thumb() {
                let n = self.bus.wait16_n[page] as isize + self.bus.wait16_s[page] as isize;
                self.add_cycles(n);
            } else {
                let n = self.bus.wait32_n[page] as isize + self.bus.wait32_s[page] as isize;
                self.add_cycles(n);
            }
            let n = self.bus.wait16_s[page] as isize - 1;
            self.add_cycles(n);
            // The swi flushed the ROM fetch stream; forget burst/prefetch state
            self.bus.rom_hot = false;
            self.bus.rom_next_addr = 1; // never matches (halfword-aligned addresses)
            self.bus.rom_free_since = self.scheduler.cycles + self.bus.cycles as CycleCount;
        }
        // The return path is charged up front for the routines left here.
        let stk_on = swi_num == 0x03;
        let stk_exit = if stk_on { self.swi_stack_exit(swi_num) } else { 0 };
        if stk_on {
            let n = self.swi_stack_entry(swi_num);
            self.hle_busy(n);
        }
        // Anchor for the routine-body cost models
        let body_t0 = self.hle_body_now();
        // Every SWI pushes {r2, lr} on the System stack before its routine
        if swi_num != 0x00 {
            // SoftReset wipes this RAM anyway
            let usp = self.sys_sp();
            let lr = self.sys_lr();
            self.write_word_internal(usp - 4, lr);
            let r2 = self.cpu.r[2];
            self.write_word_internal(usp - 8, r2);
        }
        match swi_num {
            0x00 => {
                // SoftReset, or the stub BIOS's boot traps
                // set_reg(15, target - step) lands on `target`. Capture before any CPSR change.
                let isa_step = if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
                if self.bus.stub_bios && self.sd_trap() {
                    // a sound-driver routine's stub continuation (hle_sound.rs)
                } else if self.cpu.r[15] == 8u32 {
                    // Boot trap #1: the game jumped to the reset vector, and the BIOS
                    // re-runs its boot. I/O deltas diffed from the real BIOS.
                    self.write_half(0x04000000u32, 0x0080u16); // DISPCNT: forced blank
                    self.write_half(0x04000004u32, 0x0000u16); // DISPSTAT
                    for a in (0x04000008u32..=0x0400001Eu32).step_by(2) {
                        // BGxCNT, scrolls
                        self.write_half(a, 0);
                    }
                    // BG2/BG3 affine left at the identity transform
                    for base in [0x04000020u32, 0x04000030u32] {
                        self.write_half(base, 0x0100u16); // PA
                        self.write_half(base + 2, 0); // PB
                        self.write_half(base + 4, 0); // PC
                        self.write_half(base + 6, 0x0100u16); // PD
                        self.write_word(base + 8, 0); // X
                        self.write_word(base + 12, 0); // Y
                    }
                    for a in (0x04000040u32..=0x04000054u32).step_by(2) {
                        // WIN/MOSAIC/BLD
                        self.write_half(a, 0);
                    }
                    // Sound: channel registers cleared while the master enable is on,
                    // FIFOs reset, master off
                    self.write_half(0x04000084u32, 0x0080u16);
                    for a in (0x04000060u32..=0x04000080u32).step_by(2) {
                        self.write_half(a, 0);
                    }
                    self.write_half(0x04000082u32, 0x880Eu16);
                    self.write_half(0x04000084u32, 0x0000u16);
                    self.write_half(0x04000088u32, 0x0200u16); // SOUNDBIAS
                    // DMA + timers off (counters stay frozen)
                    for a in [
                        0x040000BAu32,
                        0x040000C6u32,
                        0x040000D2u32,
                        0x040000DEu32,
                        0x04000102u32,
                        0x04000106u32,
                        0x0400010Au32,
                        0x0400010Eu32,
                    ] {
                        self.write_half(a, 0);
                    }
                    self.write_half(0x04000132u32, 0x0000u16); // KEYCNT
                    self.write_half(0x04000134u32, 0x800Fu16); // RCNT
                    self.write_half(0x04000200u32, 0x0000u16); // IE
                    self.write_half(0x04000202u32, 0xFFFFu16); // IF: acknowledge everything
                    self.write_half(0x04000204u32, 0x0000u16); // WAITCNT
                    self.write_half(0x04000208u32, 0x0000u16); // IME
                    for i in 0x7E00..0x8000 {
                        // BIOS work RAM
                        self.bus.wram_chip[i] = 0;
                    }
                    self.cpu.set_intr_wait_active(false);
                    // Park in the stub's wait loop (r0/r2 are its inputs)
                    self.cpu.r[0] = 0x04000000u32;
                    self.cpu.r[2] = 270; // vblank starts between vector entry and ROM re-entry
                    let _ = self.set_reg(15, 0x200u32 - isa_step);
                } else if self.cpu.r[15] == 0x234u32 {
                    // Boot trap #2: the wait loop finished; hand the ROM the post-boot
                    // register file
                    self.switch_mode(modeSYS);
                    self.cpu.cpsr = PSR(modeSYS.0 as u32);
                    for i in 0..=12 {
                        self.cpu.r[i] = 0;
                    }
                    self.cpu.r[13] = 0x03007F00u32;
                    self.cpu.r[14] = 0x08000000u32;
                    self.cpu.reg_banks[mode_bank(modeUSR) as usize][5] = 0x03007F00u32;
                    self.cpu.reg_banks[mode_bank(modeIRQ) as usize][5] = 0x03007FA0u32;
                    self.cpu.reg_banks[mode_bank(modeIRQ) as usize][6] = 0;
                    self.cpu.reg_banks[mode_bank(modeSVC) as usize][5] = 0x03007FE0u32;
                    self.cpu.reg_banks[mode_bank(modeSVC) as usize][6] = 0;
                    self.bus.bios_latch = 0xE129F000u32; // GBATEK, Reading from BIOS Memory
                    let _ = self.set_reg(15, 0x08000000u32 - isa_step);
                } else {
                    let return_flag = self.bus.wram_chip[0x7FFA];
                    for i in 0x7E00..0x8000 {
                        self.bus.wram_chip[i] = 0;
                    }
                    self.hle_busy(SOFTRESET_BODY);
                    // switch_mode so the live r13/r14 rebank (a direct CPSR write would not)
                    self.switch_mode(modeSYS);
                    self.cpu.cpsr = PSR(modeSYS.0 as u32);
                    for i in 0..=12 {
                        self.cpu.r[i] = 0;
                    }
                    self.cpu.r[13] = 0x03007F00u32;
                    self.cpu.r[14] = 0;
                    self.cpu.reg_banks[mode_bank(modeUSR) as usize][5] = 0x03007F00u32;
                    self.cpu.reg_banks[mode_bank(modeIRQ) as usize][5] = 0x03007FA0u32;
                    self.cpu.reg_banks[mode_bank(modeIRQ) as usize][6] = 0;
                    self.cpu.reg_banks[mode_bank(modeSVC) as usize][5] = 0x03007FE0u32;
                    self.cpu.reg_banks[mode_bank(modeSVC) as usize][6] = 0;
                    self.cpu.set_intr_wait_active(false);
                    let reset_addr = if return_flag == 0 { 0x08000000u32 } else { 0x02000000u32 };
                    let _ = self.set_reg(15, reset_addr - isa_step); // see isa_step
                }
            }
            0x03 => {
                // Stop
                self.add_cycles(-HALT_RETURN_COST);
                self.cpu.set_halt_resume_charge(HALT_RETURN_COST as i32 + stk_exit as i32);
                self.cpu.halt_resume_addr = if self.cpu.cpsr.thumb() { self.cpu.r[15] - 2 } else { self.cpu.r[15] - 4 };
                // As Halt; r2 holds the 0x80 it wrote to HALTCNT
                let a = self.svc_sp() - 8;
                let r12 = self.cpu.r[12];
                self.write_word_internal(a, r12);
                self.cpu.r[12] = 0x04000000u32;
                self.cpu.r[2] = 0x80;
                self.set_sys_lr(0x170u32);
                let sp = self.sys_sp() - 8;
                self.set_sys_sp(sp); // dispatcher {r2, lr} frame stays live
                self.cpu.halt_resume_pop = true; // ...and the resume pops it back
                self.cpu.set_halted(true);
                self.cpu.stopped = true;
                self.ppu.render_dirty = true; // Stop blanks the LCD with no memory write
                self.schedule_interrupt_check(0);
            }
            0x1A => self.sd_init(),
            0x1B => self.sd_mode(),
            0x1D => self.sd_vsync(),
            0x1E => self.sd_channel_clear(),
            0x28 => self.sd_vsync_off(),
            0x29 => self.sd_vsync_on(),
            0x20 | 0x21 | 0x22 | 0x23 | 0x24 => {
                // MusicPlayer stubs (not timed: their cost follows the player)
            }
            0x1C => self.sd_main(), // SoundDriverMain: hle_sound.rs
            0x2A => {
                // SoundGetJumpList: copy the 36 sound-driver pointers from the BIOS
                // table (0x3738) to [r0]. On return: r0 past the destination, r1 = 0,
                // r2 past the table, r3 = the last entry.
                let mut dst = self.cpu.r[0];
                let mut last = 0u32;
                for i in 0..36 {
                    // Direct read: the BIOS-protection latch does not apply to BIOS code
                    let o = 0x3738 + i * 4;
                    last = self.bus.bios[o] as u32
                        | ((self.bus.bios[o + 1] as u32) << 8)
                        | ((self.bus.bios[o + 2] as u32) << 16)
                        | ((self.bus.bios[o + 3] as u32) << 24);
                    self.write_word(dst, last);
                    dst += 4;
                }
                self.cpu.r[0] = dst;
                self.cpu.r[1] = 0;
                self.cpu.r[2] = 0x37C8u32;
                self.cpu.r[3] = last;
                // Official BIOS, TM0 around the swi: 1257/1437/1293 cycles for an
                // IWRAM/EWRAM/VRAM destination, dispatch included. 3 / 32 fits.
                let dst_page = bits_range(self.cpu.r[0], 24, 27) as usize;
                let model = 3 + 36 * (32 + self.bus.wait32_n[dst_page] as isize);
                self.hle_charge_body(body_t0, model);
            }
            0x25 => {
                // MultiBoot
                self.cpu.r[0] = 1u32; // failure: multiboot is not emulated
            }
            _ => {
                eprintln!("unimplemented SWI: 0x{:02X}", swi_num & 0xFF);
            }
        }
    }
}
