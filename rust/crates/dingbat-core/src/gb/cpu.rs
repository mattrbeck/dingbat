use super::*;

use std::cell::Cell;

pub fn new_gb_cpu() -> GbCpu {
    GbCpu {
        pc: 0,
        sp: 0,
        ime: false,
        halted: false,
        halt_bug: false,
        locked: false,
        stopped: false,
        cached_hl: -1,
        wl_head: -1,
        ..Default::default()
    }
}

impl Gb {
    // PORT: Nim `skip_boot(cpu: GbCpu; gb: GB)`; memory, ppu and timer have a
    // `skip_boot(<component>; gb)` of the same Rust signature, so each carries its
    // component as a suffix.
    pub fn skip_boot_cpu(&mut self) {
        // Registers at PC=0x100 per model (Pan Docs, "Power-Up Sequence").
        self.cpu.pc = 0x0100;
        self.cpu.sp = 0xFFFE;
        match self.boot_model {
            bmDmg0 => {
                self.cpu.af = 0x0100;
                self.cpu.bc = 0xFF13;
                self.cpu.de = 0x00C1;
                self.cpu.hl = 0x8403;
            }
            bmDmgABC | bmMgb => {
                let rom = &self.cartridge.rom;
                let f = 0x80u16 | (if rom.len() > 0x014D && rom[0x014D] == 0 { 0u16 } else { 0x30u16 });
                self.cpu.af = (if self.boot_model == bmMgb { 0xFF00u16 } else { 0x0100u16 }) | f;
                self.cpu.bc = 0x0013;
                self.cpu.de = 0x00D8;
                self.cpu.hl = 0x014D;
            }
            bmSgb => {
                self.cpu.af = 0x0100;
                self.cpu.bc = 0x0014;
                self.cpu.de = 0x0000;
                self.cpu.hl = 0xC060;
            }
            bmSgb2 => {
                self.cpu.af = 0xFF00;
                self.cpu.bc = 0x0014;
                self.cpu.de = 0x0000;
                self.cpu.hl = 0xC060;
            }
            bmCgb0 | bmCgbABCDE | bmAgb => {
                if self.cgb_flag != cgbNone {
                    if self.boot_model == bmAgb {
                        self.cpu.af = 0x1100;
                        self.cpu.bc = 0x0100;
                    } else {
                        self.cpu.af = 0x1180;
                        self.cpu.bc = 0x0000;
                    }
                    self.cpu.de = 0xFF56;
                    self.cpu.hl = 0x000D;
                } else {
                    let mut b = nintendo_title_sum(&self.cartridge.rom);
                    if self.boot_model == bmAgb {
                        let half = (b & 0x0F) == 0x0F;
                        b = b + 1;
                        self.cpu.af =
                            0x1100u16 | (if b == 0 { 0x80u16 } else { 0u16 }) | (if half { 0x20u16 } else { 0u16 });
                        self.cpu.hl = if b == 0x44u8 || b == 0x59u8 { 0x991Au16 } else { 0x007Cu16 };
                    } else {
                        self.cpu.af = 0x1180;
                        self.cpu.hl = if b == 0x43u8 || b == 0x58u8 { 0x991Au16 } else { 0x007Cu16 };
                    }
                    self.cpu.bc = (b as u16) << 8;
                    self.cpu.de = 0x0008;
                }
            }
        }
    }

    pub fn cpu_memory_at_hl(&mut self) -> u8 {
        if self.cpu.cached_hl < 0 {
            self.cpu.cached_hl = self.mem_read_data(self.cpu.hl) as isize;
        }
        self.cpu.cached_hl as u8
    }

    /// Nim `cpu_memory_at_hl=`.
    pub fn set_cpu_memory_at_hl(&mut self, val: u8) {
        self.cpu.cached_hl = val as isize;
        self.mem_write(self.cpu.hl, val);
    }
}

impl GbCpu {
    pub fn cpu_inc_pc(&mut self) {
        if self.halt_bug {
            self.halt_bug = false;
        } else {
            self.pc = self.pc + 1;
        }
    }
}

/// Opcodes whose only M-cycle is their fetch (VDMA_BUS_RESIDUE). Nim
/// `set[uint8]`: bit `op & 63` of word `op >> 6`.
pub const VDMA_ONE_MCYCLE_OPS: [u64; 4] = {
    const fn incl(ops: &mut [u64; 4], o: u8) {
        ops[(o >> 6) as usize] |= 1u64 << (o & 63);
    }
    let mut ops = [0u64; 4];
    let init: [u8; 11] = [0x00u8, 0x07, 0x0F, 0x17, 0x1F, 0x27, 0x2F, 0x37, 0x3F, 0xF3, 0xFB];
    let mut i = 0;
    while i < init.len() {
        incl(&mut ops, init[i]);
        i += 1;
    }
    let mut r = 0u8;
    while r <= 7u8 {
        if r != 6 {
            incl(&mut ops, 0x04u8 + 8 * r);
            incl(&mut ops, 0x05u8 + 8 * r);
        }
        r += 1;
    }
    let mut op = 0x40;
    while op <= 0xBF {
        let o = op as u8;
        if (o & 7) != 6 && !(o >= 0x70u8 && o <= 0x77u8) {
            incl(&mut ops, o);
        }
        op += 1;
    }
    ops
};

/// Where a CPU hands the bus to an owed HBlank block: the HALT of the
/// HDMA_HALT_REQ = 0 control build, the end of an opcode fetch, or an
/// instruction boundary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum HandOver {
    Halt,
    Fetch,
    Boundary,
}

impl Gb {
    pub fn vdma_bus_residue(&mut self, fetch_addr: Option<u16>, opcode: u8) -> i16 {
        // What the cartridge bus carried the M-cycle before a VRAM DMA takes it,
        // as `byte + 1`, 0 = undriven.
        let mem = &self.memory;
        if mem.dma_busy && mem.dma_bus == dbExternal as u8 {
            mem.dma_latch as i16 + 1
        } else if fetch_addr.is_some_and(|a| a < 0x8000 || (0xA000..=0xBFFF).contains(&a)) {
            opcode as i16 + 1
        } else {
            0i16
        }
    }

    pub fn vdma_hand_over_residue(&mut self, pc: u16, opcode: u8, point: HandOver) -> i16 {
        let fa = if point == HandOver::Fetch {
            Some(pc)
        } else if (VDMA_ONE_MCYCLE_OPS[(opcode >> 6) as usize] >> (opcode & 63)) & 1 != 0 {
            pc.checked_sub(1)
        } else {
            None
        };
        self.vdma_bus_residue(fa, opcode)
    }

    /// An owed HBlank block taking the bus at a CPU hand-over point. Nim
    /// defaults: pc = 0, opcode = 0, point = Halt.
    #[inline(never)]
    pub fn hdma_grant(&mut self, slack: i32, pc: u16, opcode: u8, point: HandOver) {
        if GDMA_GRANT_FETCH != 0 {
            if self.gdma_req {
                if point != HandOver::Fetch {
                    return;
                }
                self.gdma_req = false;
                self.ppu.hdma_block_due = false;
                if VDMA_BUS_RESIDUE != 0 {
                    self.vdma_residue = self.vdma_hand_over_residue(pc, opcode, HandOver::Fetch);
                }
                self.ppu_run_gdma();
                if VDMA_BUS_RESIDUE != 0 {
                    self.vdma_residue = 0;
                }
                return;
            }
        }
        let hblank = self.ppu_hdma_hblank_level();
        let start_req = self.hdma_start_req
            && (hblank || (self.ppu.mode_flag() == 2u8 && self.ppu.cycle_counter <= HDMA_START_REQ_LAG as i32));
        if self.ppu.hdma_active && (hblank || start_req) {
            if self.ppu.hdma_due_deadline == i32::MAX {
                self.ppu.hdma_due_deadline = self.ppu.cycle_counter;
            }
            // PORT: dropped when defined(gb_dma_trace)
            if self.ppu.cycle_counter + slack >= self.ppu.hdma_due_deadline || (start_req && !hblank) {
                self.hdma_start_req = false;
                if VDMA_BUS_RESIDUE != 0 {
                    if point != HandOver::Halt {
                        self.vdma_residue = self.vdma_hand_over_residue(pc, opcode, point);
                    }
                }
                if HDMA_BOUNDARY_ACQUIRE != 0 {
                    self.hdma_boundary_grant = point == HandOver::Boundary;
                }
                self.ppu_step_hdma(HDMA_GRANT_FETCH_HOLD, true);
                if HDMA_BOUNDARY_ACQUIRE != 0 {
                    self.hdma_boundary_grant = false;
                }
                if VDMA_BUS_RESIDUE != 0 {
                    self.vdma_residue = 0;
                }
            }
        } else {
            self.hdma_start_req = false;
            self.ppu.hdma_block_due = false;
        }
    }
}

knob!(HALT_IME_PENDING_REDO: isize = 1);
knob!(DMG_HALT_MIN_MCYCLES: isize = 2);
knob!(HALT_PENDING_RUN_VIEW: bool = true);

impl Gb {
    pub fn cpu_halt(&mut self) {
        // The deciding IME is the one the HALT was FETCHED with.
        let ime_at_fetch = self.cpu.ime && self.cpu.ime_set_cycle + (4 as CycleCount) <= self.scheduler.cycles;
        let pending = if HALT_PENDING_RUN_VIEW {
            self.interrupts.interrupt_ready_run()
        } else {
            self.interrupts.interrupt_ready()
        };
        if pending && (HALT_IME_PENDING_REDO != 0 || !ime_at_fetch) {
            self.cpu.halt_bug = true;
            self.cpu.halted = false;
        } else {
            self.cpu.halted = true;
            if DMG_HALT_MIN_MCYCLES > 1 {
                self.halt_start = self.scheduler.cycles;
            }
            if HDMA_GRANT_FETCH_DOTS >= 0 {
                if HDMA_HALT_REQ != 0 {
                    if self.ppu.hdma_block_due
                        && self.ppu.hdma_due_deadline != i32::MAX
                        && self.ppu.hdma_active
                        && !self.gdma_req
                        && !self.hdma_start_req
                    {
                        if self.ppu.hdma_due_deadline <= self.ppu.cycle_counter + self.hdma_halt_mdots() {
                            self.ppu_hdma_halt_takenuest();
                        } else {
                            self.ppu.hdma_due_deadline = i32::MAX;
                        }
                    } else {
                        self.hdma_halt_open = self.ppu.hdma_active;
                    }
                } else {
                    if self.ppu.hdma_block_due && self.ppu.hdma_due_deadline != i32::MAX {
                        self.hdma_grant(HDMA_GRANT_FETCH_DOTS as i32, 0u16, 0u8, HandOver::Halt);
                    }
                }
            }
            if HDMA_HALT_M0_BLIND != 0 {
                self.ppu.hdma_halt_dot = self.ppu.cycle_counter;
            }
            // PORT: dropped when defined(gb_dma_trace)
        }
    }
}

impl GbCpu {
    pub fn cpu_lock(&mut self) {
        // The undefined-opcode lockup; STOP mode reuses the pair plus `stopped`.
        self.halted = true;
        self.locked = true;
    }
}

// ---- The dispatch's five M-cycles ----

knob!(DISPATCH_PUSH_MCYCLE: isize = 4);
const _: () = assert!(DISPATCH_PUSH_MCYCLE >= 2 && DISPATCH_PUSH_MCYCLE <= 4);

knob!(IRQ_SAMPLE_T_DS: isize = 18);
knob!(IRQ_SAMPLE_T: isize = 18);
knob!(HDMA_DISPATCH_FETCH: isize = 1);

impl Gb {
    /// The taken half of handle_interrupts: push PC, vector, charge 5 M-cycles.
    #[inline(never)]
    pub fn dispatch_interrupt(&mut self) {
        self.cpu.ime = false;
        // An armed halt bug is spent here: the HALT's own address is pushed.
        if self.cpu.halt_bug {
            self.cpu.halt_bug = false;
            self.cpu.pc = self.cpu.pc - 1;
        }
        // PORT: dropped when defined(gb_ss_trace), defined(gb_irq_trace)
        let pushed_pc = self.cpu.pc;
        let mut waits = 4 * (DISPATCH_PUSH_MCYCLE - 2);
        if HDMA_DISPATCH_FETCH != 0 && HDMA_GRANT_FETCH_DOTS >= 0 && DISPATCH_PUSH_MCYCLE > 2 {
            if self.ppu.hdma_active || self.ppu.hdma_block_due {
                self.mem_tick_components(4, true, false);
                waits -= 4;
                if self.ppu.hdma_block_due {
                    let pc = self.cpu.pc;
                    let op = self.read_byte(self.cpu.pc);
                    self.hdma_grant(0, pc, op, HandOver::Fetch);
                }
            }
        }
        self.mem_tick_components(waits, true, false);
        self.oam_bug_if(self.cpu.sp, obIdu);
        self.mem_tick_components(4, true, false);
        self.cpu.sp = self.cpu.sp - 1;
        self.mem_write(self.cpu.sp, (self.cpu.pc >> 8) as u8);
        // The line is chosen between the push bytes, not at the clear.
        let interrupt = self.interrupts.highest_priority();
        self.cpu.sp = self.cpu.sp - 1;
        self.cpu.pc = interrupt;
        let sample_t = if self.memory.current_speed == 1 { IRQ_SAMPLE_T_DS } else { IRQ_SAMPLE_T };
        let rest = self.mem_write_head(self.cpu.sp, (pushed_pc & 0xFF) as u8, sample_t - 4 * DISPATCH_PUSH_MCYCLE);
        self.interrupts.clear_interrupt(interrupt);
        let cpu_line = interrupt == INT_TIMER || interrupt == INT_SERIAL;
        let clear_t = sample_t + (if cpu_line && self.cgb_enabled { IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD } else { 0 });
        if SERIAL_CPU_SAMPLE_T < 4 {
            if interrupt == INT_SERIAL
                && clear_t < 20
                && self.serial_cpu_pre()
                && self.serial.serial_edge_finished_byte()
            {
                self.interrupts.serial_interrupt = true;
            }
        }
        if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0 {
            if cpu_line && clear_t >= 20 {
                self.interrupts.clear_line = interrupt;
                self.interrupts.clear_until = self.scheduler.cycles - (20 as CycleCount)
                    + ((clear_t + (if interrupt == INT_TIMER { 4 } else { 0 })) as CycleCount);
            } else {
                self.interrupts.clear_line = 0u16;
            }
        }
        self.mem_write_rest(rest);
        self.mem_tick_extra(20);
    }

    pub fn handle_interrupts(&mut self) {
        if self.interrupts.interrupt_ready_run() {
            // STOP mode: only a joypad line ends it.
            if self.cpu.stopped {
                return;
            }
            // PORT: dropped when defined(gb_dispatch_trace)
            if STAT_DISPATCH_MIN_AGE_DS != 0 {
                if self.memory.current_speed != 0u8
                    && self.ppu.stat_if_m0
                    && self.interrupts.highest_priority() == INT_STAT
                    && self.ppu.ly == self.ppu.stat_if_ly
                    && self.ppu.cycle_counter - self.ppu.stat_if_dot < STAT_DISPATCH_MIN_AGE_DS as i32
                {
                    return;
                }
            }
            self.cpu.halted = false;
            if self.cpu.ime {
                self.dispatch_interrupt();
            }
        }
    }
}

knob!(HALT_IF_SAMPLE_T: isize = 4);
knob!(M2_LEAD_HALT_BLIND: bool = true);
knob!(M2_LEAD_HALT_BLIND_DMG_ONLY: isize = 1);

impl Gb {
    /// Is the line up only because the OAM source is inside its lead?
    #[inline(never)]
    pub fn halt_m2_lead_blind(&mut self) -> bool {
        if M2_LEAD_HALT_BLIND_DMG_ONLY != 0 {
            if self.cgb_enabled {
                return false;
            }
        }
        let irq = &self.interrupts;
        if !(irq.lcd_stat_interrupt && irq.lcd_stat_enabled) {
            return false;
        }
        if (irq.vblank_interrupt && irq.vblank_enabled)
            || (irq.timer_interrupt && irq.timer_enabled)
            || (irq.serial_interrupt && irq.serial_enabled)
            || (irq.joypad_interrupt && irq.joypad_enabled)
        {
            return false;
        }
        self.ppu.lcd_enabled()
            && self.ppu.oam_interrupt_enabled()
            && self.m2_lead_active()
            && self.ppu.m2_early()
            && self.ppu.cycle_counter >= self.m2_early_dot()
    }

    /// Is this halted M-cycle the head of a CGB halt, whose PPU half is held back
    /// (CGB_HALT_PPU_LEAD)? Shared with wl_halt_skip.
    #[inline(always)]
    pub fn halt_lead_live(&mut self) -> bool {
        self.cgb_enabled
            && self.cpu.halt_ppu_debt < (CGB_HALT_PPU_LEAD_DOTS >> self.memory.current_speed) as i32
            && (if CGB_HALT_LEAD_SKIP_LYC0 != 0 {
                !(self.ppu.lyc == 0u8 && (self.ppu.lcd_status & 0x40u8) != 0u8)
            } else {
                true
            })
            && (if CGB_HALT_LEAD_LYC_ONLY != 0 { (self.ppu.lcd_status & 0x38u8) == 0u8 } else { true })
    }

    /// One halted M-cycle; returns whether it ends with the CPU awake.
    #[inline]
    pub fn cpu_halt_tick(&mut self) -> bool {
        let mut result = false;
        if CGB_HALT_PPU_LEAD_ANY {
            // The head of a CGB halt: the bus half runs, the PPU half does not.
            if self.halt_lead_live() {
                let mdots = (4isize >> self.memory.current_speed) as i32;
                let lead = (CGB_HALT_PPU_LEAD_DOTS >> self.memory.current_speed) as i32;
                let take = core::cmp::min(mdots, lead - self.cpu.halt_ppu_debt);
                self.cpu.halt_ppu_debt += take;
                self.mem_tick_bus(4, true, false);
                if take < mdots {
                    self.mem_tick_ppu((mdots - take) as isize, true);
                }
                self.memory.mem_reset_cycle_count();
                result = self.interrupts.interrupt_ready();
                if SERIAL_CPU_SAMPLE_T < 4 && SERIAL_HALT_TAIL_BLIND != 0 {
                    if result && self.halt_serial_tail_blind() {
                        result = false;
                    }
                }
                return result;
            }
        }
        if HALT_IF_SAMPLE_T >= 4 {
            self.mem_tick_extra(4);
            result = self.interrupts.interrupt_ready();
            if SERIAL_CPU_SAMPLE_T < 4 && SERIAL_HALT_TAIL_BLIND != 0 {
                if result && self.halt_serial_tail_blind() {
                    result = false;
                }
            }
            if STAT_M2_EARLY && M2_LEAD_HALT_BLIND {
                if result && self.halt_m2_lead_blind() {
                    result = false;
                }
            }
            if M0_HALT_BLIND_DOTS > 0 || CGB_M0_HALT_BLIND_DOTS > 0 || CGB_M0_HALT_BLIND_DS_DOTS > 0 {
                if result && self.halt_m0_tail_blind() {
                    result = false;
                }
            }
        } else {
            // Bus half whole, PPU half split.
            self.mem_tick_bus(4, true, false);
            let ly0 = self.ppu.ly;
            self.mem_tick_ppu(HALT_IF_SAMPLE_T, false);
            result = self.interrupts.interrupt_ready();
            self.mem_tick_ppu(4 - HALT_IF_SAMPLE_T, false);
            self.memory.mem_reset_cycle_count();
            if !result && self.ppu.ly != ly0 {
                result = self.interrupts.interrupt_ready();
            }
        }
        result
    }

    /// One step of STOP mode (stop_instr, memory.rs).
    #[inline(never)]
    pub fn cpu_stop_tick(&mut self) {
        self.mem_tick_stopped();
        if self.joypad.joypad_lines() != 0x0Fu8 {
            self.cpu.stopped = false;
            self.cpu.locked = false;
            self.cpu.halted = false;
            self.stop_mode_exit();
        }
    }

    /// Everything after the opcode fetch.
    #[inline(always)]
    pub fn cpu_exec_fetched(&mut self, opcode: u8) {
        #[cfg(feature = "test_harness")]
        {
            // Timed input keyed on an opcode fetch (joypad.rs, gb_harness_op).
            if (gb_harness_ops.get()[(opcode >> 6) as usize] >> (opcode & 63)) & 1 != 0 {
                if let Some(op) = gb_harness_op.get() {
                    op(self, opcode);
                }
            }
        }
        if HDMA_GRANT_FETCH_DOTS >= 0 {
            // Hand-over point 1: end of the opcode fetch.
            if self.ppu.hdma_block_due {
                self.hdma_grant(0, self.cpu.pc, opcode, HandOver::Fetch);
            }
        }
        if STAT_M0_TAIL_MAX_MC != 0 {
            self.cpu.cur_opcode = opcode;
        }
        let cycles_taken = UNPREFIXED[opcode as usize](self);
        self.cpu.cached_hl = -1;
        self.mem_tick_extra(cycles_taken);
        if HDMA_GRANT_FETCH_DOTS >= 0 {
            // Hand-over point 2: the instruction boundary, BEFORE handle_interrupts.
            if self.ppu.hdma_block_due {
                self.hdma_grant(
                    (HDMA_GRANT_FETCH_DOTS - HDMA_GRANT_BOUNDARY_DOTS) as i32,
                    self.cpu.pc,
                    opcode,
                    HandOver::Boundary,
                );
            }
        }
        if HDMA_STEAL_DELAY_M != 0 && HDMA_STEAL_LEAD_DOTS < 0 && HDMA_GRANT_FETCH_DOTS < 0 {
            if self.ppu.hdma_block_due {
                if self.ppu.hdma_active && (self.ppu.lcd_status & 3u8) == 0u8 {
                    if self.ppu.hdma_due_delay > 0i8 {
                        self.ppu.hdma_due_delay -= 1;
                    } else {
                        self.ppu_step_hdma(true, true);
                    }
                } else {
                    self.ppu.hdma_block_due = false;
                }
            }
        }
        self.handle_interrupts();
    }

    /// The byte a HALT's or STOP's execute cycle latched, run as an opcode with no
    /// read and no PC step; returns its T-count, the first M-cycle already run.
    pub fn cpu_latched_op(&mut self) -> u32 {
        self.memory.mem_reset_cycle_count();
        self.mem_tick_components(4, true, false);
        self.hdma_absorb = false;
        self.hdma_latch_run = false;
        self.cpu.halt_bug = true;
        UNPREFIXED[self.hdma_latch as usize](self)
    }

    /// cpu_exec_fetched for the latched opcode after a HALT.
    pub fn cpu_run_latched(&mut self) {
        let cycles_taken = self.cpu_latched_op();
        self.cpu.cached_hl = -1;
        self.mem_tick_extra(cycles_taken);
        if self.ppu.hdma_block_due {
            self.hdma_grant(
                (HDMA_GRANT_FETCH_DOTS - HDMA_GRANT_BOUNDARY_DOTS) as i32,
                self.cpu.pc,
                self.hdma_latch,
                HandOver::Boundary,
            );
        }
        self.handle_interrupts();
    }

    /// The M-cycle a halt ends on.
    #[inline(never)]
    pub fn cpu_halt_wake(&mut self) {
        if DMG_HALT_MIN_MCYCLES > 1 {
            if !self.cgb_enabled && self.scheduler.cycles - self.halt_start < (4 * DMG_HALT_MIN_MCYCLES) as CycleCount {
                return;
            }
        }
        // PORT: dropped when defined(gb_halt_trace)
        if CGB_HALT_EXIT_MCYCLES != 0 {
            if self.cgb_enabled {
                self.mem_tick_extra((4 * CGB_HALT_EXIT_MCYCLES) as u32);
            }
        }
        // PORT: dropped when defined(gb_dma_trace)
        if HDMA_WAKE_BLIND_DOTS > 0 {
            self.hdma_wake_dot = self.ppu.cycle_counter;
        }
        // PORT: Nim declares `latched` only when HDMA_HALT_REQ != 0; false otherwise.
        let latched = if HDMA_HALT_REQ != 0 { self.hdma_halt_taken } else { false };
        if HDMA_HALT_REQ != 0 {
            if latched {
                self.ppu_hdma_pay_halt_request();
            } else {
                self.ppu_hdma_wake(0);
            }
        } else {
            self.ppu_hdma_wake(0);
        }
        if CGB_HALT_PPU_LEAD_ANY {
            // The dots this halt's head held back, paid with no bus half.
            if self.cpu.halt_ppu_debt != 0 {
                self.mem_tick_ppu(self.cpu.halt_ppu_debt as isize, true);
                self.cpu.halt_ppu_debt = 0;
            }
        }
        self.cpu.halted = false;
        if HDMA_HALT_REQ != 0 {
            if latched {
                // The latched opcode runs before the interrupt.
                self.cpu_run_latched();
                return;
            }
        }
        if self.cpu.ime {
            self.dispatch_interrupt();
        }
    }
}

// ==================== IDLE-LOOP SKIP ====================
// PORT: dropped when defined(gb_idlecheck) (the wl_chk_* run-and-compare
// checker and its globals).

#[derive(Clone, Copy, Default)]
pub struct WlScan {
    pub ok: bool,
    pub period: isize,
    pub reads_ly: bool,
    pub reads_stat: bool,
}

impl Gb {
    /// Is a read of `a` side-effect free, and constant between idle stops?
    pub fn wl_read_ok(&mut self, a: u16, sc: &mut WlScan) -> bool {
        match a {
            0x0000..=0x7FFF | 0xC000..=0xFDFF | 0xFF80..=0xFFFF | 0xFF0F => true,
            0xFF00 => self.sgb.is_none(),
            0xFF44 => {
                sc.reads_ly = true;
                true
            }
            0xFF41 => {
                sc.reads_stat = true;
                true
            }
            0xFF40 | 0xFF42 | 0xFF43 | 0xFF45 | 0xFF47..=0xFF4B | 0xFF4D => true,
            _ => false,
        }
    }
}

#[inline]
pub fn wl_code_ok(a: u32) -> bool {
    a < 0x8000 || (a >= 0xC000 && a < 0xE000) || (a >= 0xFF80 && a < 0xFFFF)
}

impl Gb {
    /// Decode head..last as one straight line (no internal branch taken) of
    /// side-effect-free instructions ending in the backward branch at `last`.
    pub fn wl_scan(&mut self, head: u16, last: u16) -> WlScan {
        let (head, last) = (head as u32, last as u32);
        let mut result = WlScan::default();
        if last < head || last - head > 64 || !wl_code_ok(head) || !wl_code_ok(last + 2) {
            return result;
        }
        macro_rules! rd {
            ($a:expr) => {
                self.read_byte($a as u16) as u16
            };
        }
        let mut pc = head;
        let mut cyc = 0isize;
        while pc <= last {
            let op = rd!(pc);
            let mut len = 1;
            let mut c = 4isize;
            let mut ra: Option<u16> = None; // address read, if any
            match op {
                0x00 => {}                                                                                            // NOP
                0x07 | 0x0F | 0x17 | 0x1F | 0x27 | 0x2F | 0x37 | 0x3F => {} // A rotates, DAA, CPL, SCF, CCF
                0x04 | 0x05 | 0x0C | 0x0D | 0x14 | 0x15 | 0x1C | 0x1D | 0x24 | 0x25 | 0x2C | 0x2D | 0x3C | 0x3D => {} // INC/DEC r
                0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x3E => {
                    // LD r,n
                    len = 2;
                    c = 8;
                }
                0x01 | 0x11 | 0x21 | 0x31 => {
                    // LD rr,nn
                    len = 3;
                    c = 12;
                }
                0x0A => {
                    // LD A,(BC)
                    ra = Some(self.cpu.bc);
                    c = 8;
                }
                0x1A => {
                    // LD A,(DE)
                    ra = Some(self.cpu.de);
                    c = 8;
                }
                0x40..=0x6F | 0x78..=0xBF => {
                    // LD r,r' and ALU A,r
                    if (op & 7) == 6 {
                        ra = Some(self.cpu.hl);
                        c = 8;
                    }
                }
                0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                    // ALU A,n
                    len = 2;
                    c = 8;
                }
                0xF0 => {
                    // LDH A,(n)
                    len = 2;
                    c = 12;
                    ra = Some(0xFF00 + rd!(pc + 1));
                }
                0xF2 => {
                    // LD A,(C)
                    c = 8;
                    ra = Some(0xFF00 + self.cpu.c() as u16);
                }
                0xFA => {
                    // LD A,(nn)
                    len = 3;
                    c = 16;
                    ra = Some(rd!(pc + 1) | (rd!(pc + 2) << 8));
                }
                0xCB => {
                    let cb = rd!(pc + 1);
                    len = 2;
                    c = 8;
                    if (cb & 7) == 6 {
                        if cb >= 0x40 && cb < 0x80 {
                            // BIT b,(HL)
                            ra = Some(self.cpu.hl);
                            c = 12;
                        } else {
                            // writes (HL)
                            return result;
                        }
                    }
                }
                0x20 | 0x28 | 0x30 | 0x38 | 0x18 => {
                    // JR
                    len = 2;
                    if pc == last {
                        c = 12;
                    } else if op == 0x18 {
                        // always taken
                        return result;
                    } else {
                        c = 8;
                    }
                }
                0xC2 | 0xCA | 0xD2 | 0xDA | 0xC3 => {
                    // JP
                    len = 3;
                    if pc == last {
                        c = 16;
                    } else if op == 0xC3 {
                        return result;
                    } else {
                        c = 12;
                    }
                }
                _ => return result,
            }
            if let Some(ra) = ra
                && !self.wl_read_ok(ra, &mut result)
            {
                return result;
            }
            cyc += c;
            if pc == last {
                result.ok = true;
                result.period = cyc;
                return result;
            }
            pc += len;
        }
        // Ran past `last` without landing on it: not the branch we came from.
        result
    }

    /// CPU cycles to the first point anything an idle loop reads can change: a
    /// non-APU scheduler event, the PPU's next stop, a timer overflow. 0 when
    /// something in flight rules a skip out. Nim default: period = 0.
    pub fn wl_horizon(&mut self, reads_ly: bool, reads_stat: bool, period: isize) -> isize {
        if self.memory.requested_oam_dma
            || self.memory.dma_position <= 0xA0
            || self.memory.dma_busy
            || self.memory.write_deferred
        {
            return 0;
        }
        if CGB_WRITE_LATENCY_ANY {
            if self.memory.pipe_reg != 0 {
                return 0;
            }
        }
        if self.ppu.hdma_block_due || self.serial.shifting {
            return 0;
        }
        // A requested transfer with a peer ends when the coordinator catches this
        // core up, which a skip would run past.
        if (self.serial.sc & 0x80u8) != 0
            && self.serial.driver.is_some()
            && self.serial.driver.as_ref().unwrap().serial_peer_committed()
        {
            return 0;
        }
        if self.timer.countdown >= 0 || self.timer.hold_t != 0 {
            return 0;
        }
        let mut dots: i32;
        let mut lcd_off = false;
        // A CGB LYC write in flight lands on a dot of its own (CGB_LYC_CMP_LATCH).
        if CGB_LYC_CMP_LATCH {
            if self.lyc_land_left >= 0 {
                return 0;
            }
        }
        if !self.ppu.lcd_enabled() {
            // Off and settled: registers hold until the blank frame.
            if self.ppu.off_wc != self.memory.write_count || self.ppu.hdma_bytes_held {
                return 0;
            }
            dots = DOTS_PER_FRAME as i32 - 1i32 - self.ppu.dots_since_frame;
            lcd_off = true;
        } else if (self.ppu.lcd_status & 3u8) == 3u8 {
            if self.ppu.lazy_end == 0 {
                return 0;
            }
            dots = self.ppu.lazy_end - self.ppu.cycle_counter;
        } else {
            let m = self.ppu.lcd_status & 3u8;
            if m == 1 && self.ppu.cycle_counter <= LYC_RELATCH_DOT as i32 {
                return 0;
            }
            dots = self.fifo_skip_target(m) - self.ppu.cycle_counter;
        }
        if reads_ly && !lcd_off {
            // LY ripples on the line's last dot and line 153 reads 0 part way through.
            if self.ppu.ly == 153u8 {
                return 0;
            }
            dots = core::cmp::min(dots, self.ppu.gb_line_end() - 2i32 - self.ppu.cycle_counter);
        }
        if reads_stat && !lcd_off {
            // STAT reads the mode a few dots back from a change: the copied
            // iteration, begun `period` cycles ago, must be clear of it.
            if self.ppu.first_line
                || self.ppu.cycle_counter - self.ppu.stat_chg_dot - ((period >> self.memory.current_speed) as i32)
                    < 32i32
            {
                return 0;
            }
        }
        if dots <= 0 {
            return 0;
        }
        let mut result = (dots as isize) << self.memory.current_speed;
        let s = &self.scheduler;
        for ev in s.pending() {
            if (GB_APU_EVENTS & (1u64 << ev.kind.ord())) == 0 {
                // One already due leaves nothing to skip.
                if ev.cycles <= s.cycles {
                    return 0;
                }
                result = core::cmp::min(result, core::cmp::min(ev.cycles - s.cycles, i32::MAX as CycleCount) as isize);
                break;
            }
        }
        let t = &self.timer;
        if t.enabled {
            if t.previous_bit != ((t.tdiv & (1u16 << t.bit_for_tima)) != 0) {
                return 0;
            }
            let sh = t.bit_for_tima + 1;
            let to_ovf = ((((t.tdiv as isize) >> sh) + (256 - t.tima as isize)) << sh) - t.tdiv as isize;
            result = core::cmp::min(result, to_ovf);
        }
        result
    }

    #[inline]
    pub fn wl_advance(&mut self, adv: isize) {
        self.mem_tick_components(adv, true, false);
        self.memory.mem_reset_cycle_count();
    }

    /// The fetch after a taken backward branch: is this the head of an iteration
    /// that repeated the last one, and how far can it be skipped?
    #[inline(never)]
    pub fn wl_head_check(&mut self) {
        self.cpu.wl_edge = false;
        let now = self.scheduler.cycles;
        let regs: [u16; 5] = [self.cpu.af & 0xFFF0u16, self.cpu.bc, self.cpu.de, self.cpu.hl, self.cpu.sp];
        // The finished iteration predicts the next only if nothing it reads
        // changed since it started (gb.wl_mark).
        if self.cpu.pc as i32 == self.cpu.wl_head
            && self.cpu.wl_from == self.cpu.wl_head_from
            && self.memory.write_count == self.cpu.wl_writes
            && regs == self.cpu.wl_snap
            && self.wl_mark <= self.cpu.wl_stamp
            && !(self.cpu.ime && self.interrupts.interrupt_ready())
            && self.wl_horizon(false, false, 0) > 0
        {
            // Horizon before decode: the decode only shortens it.
            let sc = self.wl_scan(self.cpu.pc, self.cpu.wl_from);
            if sc.ok && now - self.cpu.wl_stamp == sc.period as CycleCount {
                let h = self.wl_horizon(sc.reads_ly, sc.reads_stat, sc.period);
                let n = (h - 1) / sc.period;
                if n >= 1 {
                    // PORT: dropped when defined(gb_idlecheck) (arm the checker
                    // instead of skipping).
                    self.wl_advance(n * sc.period);
                    self.cpu.wl_stamp = self.scheduler.cycles;
                    return;
                }
            }
        }
        self.cpu.wl_head = self.cpu.pc as i32;
        self.cpu.wl_head_from = self.cpu.wl_from;
        self.cpu.wl_snap = regs;
        self.cpu.wl_stamp = now;
        self.cpu.wl_writes = self.memory.write_count;
    }

    #[inline(always)]
    pub fn wl_m3_undeferred(&mut self) -> bool {
        (self.ppu.lcd_status & 3u8) == 3u8 && self.ppu.lazy_end <= 0
    }

    /// A halted CPU with nothing to wake it before the horizon spends those
    /// M-cycles in one step. true = advanced.
    #[inline(never)]
    pub fn wl_halt_skip(&mut self) -> bool {
        if self.interrupts.interrupt_ready() {
            return false;
        }
        if CGB_HALT_PPU_LEAD_ANY {
            if self.halt_lead_live() {
                return false;
            }
        }
        let h = self.wl_horizon(false, false, 0);
        let n = (h - 1) / 4;
        if n < 2 {
            self.cpu.wl_halt_m3 = h <= 0 && self.wl_m3_undeferred();
            return false;
        }
        // PORT: dropped when defined(gb_idlecheck) (arm the checker instead).
        self.wl_advance(n * 4);
        true
    }

    pub fn tick(&mut self) {
        // `locked` is tested only behind `halted`, so the running CPU pays nothing.
        if self.cpu.halted {
            self.cpu.cached_hl = -1;
            // The halts no interrupt ends: opcode lockup and STOP mode.
            if self.cpu.locked {
                if self.cpu.stopped {
                    self.cpu_stop_tick();
                } else {
                    self.mem_tick_extra(4);
                }
                return;
            }
            // PORT: dropped when defined(gb_idlecheck)
            if GB_IDLE_SKIP != 0 {
                if self.wl_mark != self.cpu.wl_halt_fail && !(self.cpu.wl_halt_m3 && self.wl_m3_undeferred()) {
                    if self.wl_halt_skip() {
                        return;
                    }
                    self.cpu.wl_halt_fail = self.wl_mark;
                }
            }
            // The halt ends on IF & IE regardless of IME (HALT_IF_SAMPLE_T).
            if self.cpu_halt_tick() {
                self.cpu_halt_wake();
            }
            return;
        }
        #[cfg(feature = "trace_hook")]
        if let Some(hook) = self.trace_hook {
            let pc = self.cpu.pc;
            let op = self.read_byte(self.cpu.pc);
            hook(self, pc, op);
        }
        // PORT: dropped when defined(gb_idlecheck)
        if GB_IDLE_SKIP != 0 {
            if self.cpu.wl_edge {
                self.wl_head_check();
            }
        }
        let opcode = self.mem_read(self.cpu.pc);
        self.cpu_exec_fetched(opcode);
    }
}
