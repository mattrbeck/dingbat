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

// PORT: Nim `skip_boot(cpu: GbCpu; gb: GB)`; memory, ppu and timer have a
// `skip_boot(<component>; gb)` of the same Rust signature, so each carries its
// component as a suffix.
pub fn skip_boot_cpu(gb: &mut Gb) {
    // Registers at PC=0x100 per model (Pan Docs, "Power-Up Sequence").
    gb.cpu.pc = 0x0100;
    gb.cpu.sp = 0xFFFE;
    match gb.boot_model {
        bmDmg0 => {
            gb.cpu.af = 0x0100;
            gb.cpu.bc = 0xFF13;
            gb.cpu.de = 0x00C1;
            gb.cpu.hl = 0x8403;
        }
        bmDmgABC | bmMgb => {
            let rom = &gb.cartridge.rom;
            let f = 0x80u16
                | (if rom.len() > 0x014D && rom[0x014D] == 0 { 0u16 } else { 0x30u16 });
            gb.cpu.af = (if gb.boot_model == bmMgb { 0xFF00u16 } else { 0x0100u16 }) | f;
            gb.cpu.bc = 0x0013;
            gb.cpu.de = 0x00D8;
            gb.cpu.hl = 0x014D;
        }
        bmSgb => {
            gb.cpu.af = 0x0100;
            gb.cpu.bc = 0x0014;
            gb.cpu.de = 0x0000;
            gb.cpu.hl = 0xC060;
        }
        bmSgb2 => {
            gb.cpu.af = 0xFF00;
            gb.cpu.bc = 0x0014;
            gb.cpu.de = 0x0000;
            gb.cpu.hl = 0xC060;
        }
        bmCgb0 | bmCgbABCDE | bmAgb => {
            if gb.cgb_flag != cgbNone {
                if gb.boot_model == bmAgb {
                    gb.cpu.af = 0x1100;
                    gb.cpu.bc = 0x0100;
                } else {
                    gb.cpu.af = 0x1180;
                    gb.cpu.bc = 0x0000;
                }
                gb.cpu.de = 0xFF56;
                gb.cpu.hl = 0x000D;
            } else {
                let mut b = nintendo_title_sum(&gb.cartridge.rom);
                if gb.boot_model == bmAgb {
                    let half = (b & 0x0F) == 0x0F;
                    b = b + 1;
                    gb.cpu.af = 0x1100u16
                        | (if b == 0 { 0x80u16 } else { 0u16 })
                        | (if half { 0x20u16 } else { 0u16 });
                    gb.cpu.hl = if b == 0x44u8 || b == 0x59u8 { 0x991Au16 } else { 0x007Cu16 };
                } else {
                    gb.cpu.af = 0x1180;
                    gb.cpu.hl = if b == 0x43u8 || b == 0x58u8 { 0x991Au16 } else { 0x007Cu16 };
                }
                gb.cpu.bc = (b as u16) << 8;
                gb.cpu.de = 0x0008;
            }
        }
    }
}

pub fn cpu_memory_at_hl(gb: &mut Gb) -> u8 {
    if gb.cpu.cached_hl < 0 {
        gb.cpu.cached_hl = mem_read_data(gb, gb.cpu.hl as isize) as isize;
    }
    gb.cpu.cached_hl as u8
}

/// Nim `cpu_memory_at_hl=`.
pub fn set_cpu_memory_at_hl(gb: &mut Gb, val: u8) {
    gb.cpu.cached_hl = val as isize;
    mem_write(gb, gb.cpu.hl as isize, val);
}

pub fn cpu_inc_pc(cpu: &mut GbCpu) {
    if cpu.halt_bug {
        cpu.halt_bug = false;
    } else {
        cpu.pc = cpu.pc + 1;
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

pub fn vdma_bus_residue(gb: &mut Gb, fetch_addr: isize, opcode: u8) -> i16 {
    // What the cartridge bus carried the M-cycle before a VRAM DMA takes it,
    // as `byte + 1`, 0 = undriven.
    let mem = &gb.memory;
    if mem.dma_busy && mem.dma_bus == dbExternal as u8 {
        mem.dma_latch as i16 + 1
    } else if fetch_addr >= 0 && (fetch_addr < 0x8000 || (0xA000..=0xBFFF).contains(&fetch_addr)) {
        opcode as i16 + 1
    } else {
        0i16
    }
}

pub fn vdma_hand_over_residue(gb: &mut Gb, pc: u16, opcode: u8, point: isize) -> i16 {
    let fa = if point == 1 {
        pc as isize
    } else if (VDMA_ONE_MCYCLE_OPS[(opcode >> 6) as usize] >> (opcode & 63)) & 1 != 0 {
        pc as isize - 1
    } else {
        -1
    };
    vdma_bus_residue(gb, fa, opcode)
}

/// An owed HBlank block taking the bus at a CPU hand-over point: end of an
/// opcode fetch (`point` 1), an instruction boundary (2), or the HALT of the
/// HDMA_HALT_REQ = 0 control build (0). Nim defaults: pc = 0, opcode = 0,
/// point = 0.
#[inline(never)]
pub fn hdma_grant(gb: &mut Gb, slack: i32, pc: u16, opcode: u8, point: isize) {
    if GDMA_GRANT_FETCH != 0 {
        if gb.gdma_req {
            if point != 1 {
                return;
            }
            gb.gdma_req = false;
            gb.ppu.hdma_block_due = false;
            if VDMA_BUS_RESIDUE != 0 {
                gb.vdma_residue = vdma_hand_over_residue(gb, pc, opcode, 1);
            }
            ppu_run_gdma(gb);
            if VDMA_BUS_RESIDUE != 0 {
                gb.vdma_residue = 0;
            }
            return;
        }
    }
    let hblank = ppu_hdma_hblank_level(gb);
    let start_req = gb.hdma_start_req
        && (hblank
            || (mode_flag(&gb.ppu) == 2u8 && gb.ppu.cycle_counter <= HDMA_START_REQ_LAG as i32));
    if gb.ppu.hdma_active && (hblank || start_req) {
        if gb.ppu.hdma_due_deadline == i32::MAX {
            gb.ppu.hdma_due_deadline = gb.ppu.cycle_counter;
        }
        // PORT: dropped when defined(gb_dma_trace)
        if gb.ppu.cycle_counter + slack >= gb.ppu.hdma_due_deadline || (start_req && !hblank) {
            gb.hdma_start_req = false;
            if VDMA_BUS_RESIDUE != 0 {
                if point != 0 {
                    gb.vdma_residue = vdma_hand_over_residue(gb, pc, opcode, point);
                }
            }
            if HDMA_BOUNDARY_ACQUIRE != 0 {
                gb.hdma_boundary_grant = point == 2;
            }
            ppu_step_hdma(gb, HDMA_GRANT_FETCH_HOLD, true);
            if HDMA_BOUNDARY_ACQUIRE != 0 {
                gb.hdma_boundary_grant = false;
            }
            if VDMA_BUS_RESIDUE != 0 {
                gb.vdma_residue = 0;
            }
        }
    } else {
        gb.hdma_start_req = false;
        gb.ppu.hdma_block_due = false;
    }
}

knob!(HALT_IME_PENDING_REDO: isize = 1);
knob!(DMG_HALT_MIN_MCYCLES: isize = 2);
knob!(HALT_PENDING_RUN_VIEW: bool = true);

pub fn cpu_halt(gb: &mut Gb) {
    // The deciding IME is the one the HALT was FETCHED with.
    let ime_at_fetch =
        gb.cpu.ime && gb.cpu.ime_set_cycle + (4 as CycleCount) <= gb.scheduler.cycles;
    let pending = if HALT_PENDING_RUN_VIEW {
        interrupt_ready_run(&gb.interrupts)
    } else {
        interrupt_ready(&gb.interrupts)
    };
    if pending && (HALT_IME_PENDING_REDO != 0 || !ime_at_fetch) {
        gb.cpu.halt_bug = true;
        gb.cpu.halted = false;
    } else {
        gb.cpu.halted = true;
        if DMG_HALT_MIN_MCYCLES > 1 {
            gb.halt_start = gb.scheduler.cycles;
        }
        if HDMA_GRANT_FETCH_DOTS >= 0 {
            if HDMA_HALT_REQ != 0 {
                if gb.ppu.hdma_block_due
                    && gb.ppu.hdma_due_deadline != i32::MAX
                    && gb.ppu.hdma_active
                    && !gb.gdma_req
                    && !gb.hdma_start_req
                {
                    if gb.ppu.hdma_due_deadline <= gb.ppu.cycle_counter + hdma_halt_mdots(gb) {
                        ppu_hdma_halt_takenuest(gb);
                    } else {
                        gb.ppu.hdma_due_deadline = i32::MAX;
                    }
                } else {
                    gb.hdma_halt_open = gb.ppu.hdma_active;
                }
            } else {
                if gb.ppu.hdma_block_due && gb.ppu.hdma_due_deadline != i32::MAX {
                    hdma_grant(gb, HDMA_GRANT_FETCH_DOTS as i32, 0u16, 0u8, 0);
                }
            }
        }
        if HDMA_HALT_M0_BLIND != 0 {
            gb.ppu.hdma_halt_dot = gb.ppu.cycle_counter;
        }
        // PORT: dropped when defined(gb_dma_trace)
    }
}

pub fn cpu_lock(cpu: &mut GbCpu) {
    // The undefined-opcode lockup; STOP mode reuses the pair plus `stopped`.
    cpu.halted = true;
    cpu.locked = true;
}

// ---- The dispatch's five M-cycles ----

knob!(DISPATCH_PUSH_MCYCLE: isize = 4);
const _: () = assert!(DISPATCH_PUSH_MCYCLE >= 2 && DISPATCH_PUSH_MCYCLE <= 4);

knob!(IRQ_SAMPLE_T_DS: isize = 18);
knob!(IRQ_SAMPLE_T: isize = 18);
knob!(HDMA_DISPATCH_FETCH: isize = 1);

/// The taken half of handle_interrupts: push PC, vector, charge 5 M-cycles.
#[inline(never)]
pub fn dispatch_interrupt(gb: &mut Gb) {
    gb.cpu.ime = false;
    // An armed halt bug is spent here: the HALT's own address is pushed.
    if gb.cpu.halt_bug {
        gb.cpu.halt_bug = false;
        gb.cpu.pc = gb.cpu.pc - 1;
    }
    // PORT: dropped when defined(gb_ss_trace), defined(gb_irq_trace)
    let pushed_pc = gb.cpu.pc;
    let mut waits = 4 * (DISPATCH_PUSH_MCYCLE - 2);
    if HDMA_DISPATCH_FETCH != 0 && HDMA_GRANT_FETCH_DOTS >= 0 && DISPATCH_PUSH_MCYCLE > 2 {
        if gb.ppu.hdma_active || gb.ppu.hdma_block_due {
            mem_tick_components(gb, 4, true, false);
            waits -= 4;
            if gb.ppu.hdma_block_due {
                let pc = gb.cpu.pc;
                let op = read_byte(gb, gb.cpu.pc as isize);
                hdma_grant(gb, 0, pc, op, 1);
            }
        }
    }
    mem_tick_components(gb, waits, true, false);
    oam_bug_if(gb, gb.cpu.sp, obIdu);
    mem_tick_components(gb, 4, true, false);
    gb.cpu.sp = gb.cpu.sp - 1;
    mem_write(gb, gb.cpu.sp as isize, (gb.cpu.pc >> 8) as u8);
    // The line is chosen between the push bytes, not at the clear.
    let interrupt = highest_priority(&gb.interrupts);
    gb.cpu.sp = gb.cpu.sp - 1;
    gb.cpu.pc = interrupt;
    let sample_t = if gb.memory.current_speed == 1 { IRQ_SAMPLE_T_DS } else { IRQ_SAMPLE_T };
    let rest = mem_write_head(
        gb,
        gb.cpu.sp as isize,
        (pushed_pc & 0xFF) as u8,
        sample_t - 4 * DISPATCH_PUSH_MCYCLE,
    );
    clear_interrupt(&mut gb.interrupts, interrupt);
    let cpu_line = interrupt == INT_TIMER || interrupt == INT_SERIAL;
    let clear_t = sample_t
        + (if cpu_line && gb.cgb_enabled { IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD } else { 0 });
    if SERIAL_CPU_SAMPLE_T < 4 {
        if interrupt == INT_SERIAL
            && clear_t < 20
            && serial_cpu_pre(gb)
            && serial_edge_finished_byte(&gb.serial)
        {
            gb.interrupts.serial_interrupt = true;
        }
    }
    if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0 {
        if cpu_line && clear_t >= 20 {
            gb.interrupts.clear_line = interrupt;
            gb.interrupts.clear_until = gb.scheduler.cycles - (20 as CycleCount)
                + ((clear_t + (if interrupt == INT_TIMER { 4 } else { 0 })) as CycleCount);
        } else {
            gb.interrupts.clear_line = 0u16;
        }
    }
    mem_write_rest(gb, rest);
    mem_tick_extra(gb, 20);
}

pub fn handle_interrupts(gb: &mut Gb) {
    if interrupt_ready_run(&gb.interrupts) {
        // STOP mode: only a joypad line ends it.
        if gb.cpu.stopped {
            return;
        }
        // PORT: dropped when defined(gb_dispatch_trace)
        if STAT_DISPATCH_MIN_AGE_DS != 0 {
            if gb.memory.current_speed != 0u8
                && gb.ppu.stat_if_m0
                && highest_priority(&gb.interrupts) == INT_STAT
                && gb.ppu.ly == gb.ppu.stat_if_ly
                && gb.ppu.cycle_counter - gb.ppu.stat_if_dot < STAT_DISPATCH_MIN_AGE_DS as i32
            {
                return;
            }
        }
        gb.cpu.halted = false;
        if gb.cpu.ime {
            dispatch_interrupt(gb);
        }
    }
}

knob!(HALT_IF_SAMPLE_T: isize = 4);
knob!(M2_LEAD_HALT_BLIND: bool = true);
knob!(M2_LEAD_HALT_BLIND_DMG_ONLY: isize = 1);

/// Is the line up only because the OAM source is inside its lead?
#[inline(never)]
pub fn halt_m2_lead_blind(gb: &mut Gb) -> bool {
    if M2_LEAD_HALT_BLIND_DMG_ONLY != 0 {
        if gb.cgb_enabled {
            return false;
        }
    }
    let irq = &gb.interrupts;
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
    lcd_enabled(&gb.ppu)
        && oam_interrupt_enabled(&gb.ppu)
        && m2_lead_active(gb)
        && m2_early(&gb.ppu)
        && gb.ppu.cycle_counter >= m2_early_dot(gb)
}

/// Is this halted M-cycle the head of a CGB halt, whose PPU half is held back
/// (CGB_HALT_PPU_LEAD)? Shared with wl_halt_skip.
#[inline(always)]
pub fn halt_lead_live(gb: &mut Gb) -> bool {
    gb.cgb_enabled
        && gb.cpu.halt_ppu_debt < (CGB_HALT_PPU_LEAD_DOTS >> gb.memory.current_speed) as i32
        && (if CGB_HALT_LEAD_SKIP_LYC0 != 0 {
            !(gb.ppu.lyc == 0u8 && (gb.ppu.lcd_status & 0x40u8) != 0u8)
        } else {
            true
        })
        && (if CGB_HALT_LEAD_LYC_ONLY != 0 {
            (gb.ppu.lcd_status & 0x38u8) == 0u8
        } else {
            true
        })
}

/// One halted M-cycle; returns whether it ends with the CPU awake.
#[inline]
pub fn cpu_halt_tick(gb: &mut Gb) -> bool {
    let mut result = false;
    if CGB_HALT_PPU_LEAD_ANY {
        // The head of a CGB halt: the bus half runs, the PPU half does not.
        if halt_lead_live(gb) {
            let mdots = (4isize >> gb.memory.current_speed) as i32;
            let lead = (CGB_HALT_PPU_LEAD_DOTS >> gb.memory.current_speed) as i32;
            let take = core::cmp::min(mdots, lead - gb.cpu.halt_ppu_debt);
            gb.cpu.halt_ppu_debt += take;
            mem_tick_bus(gb, 4, true, false);
            if take < mdots {
                mem_tick_ppu(gb, (mdots - take) as isize, true);
            }
            mem_reset_cycle_count(&mut gb.memory);
            result = interrupt_ready(&gb.interrupts);
            if SERIAL_CPU_SAMPLE_T < 4 && SERIAL_HALT_TAIL_BLIND != 0 {
                if result && halt_serial_tail_blind(gb) {
                    result = false;
                }
            }
            return result;
        }
    }
    if HALT_IF_SAMPLE_T >= 4 {
        mem_tick_extra(gb, 4);
        result = interrupt_ready(&gb.interrupts);
        if SERIAL_CPU_SAMPLE_T < 4 && SERIAL_HALT_TAIL_BLIND != 0 {
            if result && halt_serial_tail_blind(gb) {
                result = false;
            }
        }
        if STAT_M2_EARLY && M2_LEAD_HALT_BLIND {
            if result && halt_m2_lead_blind(gb) {
                result = false;
            }
        }
        if M0_HALT_BLIND_DOTS > 0 || CGB_M0_HALT_BLIND_DOTS > 0 || CGB_M0_HALT_BLIND_DS_DOTS > 0 {
            if result && halt_m0_tail_blind(gb) {
                result = false;
            }
        }
    } else {
        // Bus half whole, PPU half split.
        mem_tick_bus(gb, 4, true, false);
        let ly0 = gb.ppu.ly;
        mem_tick_ppu(gb, HALT_IF_SAMPLE_T, false);
        result = interrupt_ready(&gb.interrupts);
        mem_tick_ppu(gb, 4 - HALT_IF_SAMPLE_T, false);
        mem_reset_cycle_count(&mut gb.memory);
        if !result && gb.ppu.ly != ly0 {
            result = interrupt_ready(&gb.interrupts);
        }
    }
    result
}

/// One step of STOP mode (stop_instr, memory.rs).
#[inline(never)]
pub fn cpu_stop_tick(gb: &mut Gb) {
    mem_tick_stopped(gb);
    if joypad_lines(&gb.joypad) != 0x0Fu8 {
        gb.cpu.stopped = false;
        gb.cpu.locked = false;
        gb.cpu.halted = false;
        stop_mode_exit(gb);
    }
}

thread_local! {
    /// Instruction trace for tools/gbfuzz and the lockstep checker: called
    /// with the machine, PC and the opcode at PC before each fetch.
    /// PORT: Nim compiles it only when defined(gbfuzz_trace); always here.
    pub static gbfuzz_trace_hook: Cell<Option<fn(&mut Gb, u16, u8)>> = const { Cell::new(None) };
}

/// Everything after the opcode fetch.
#[inline(always)]
pub fn cpu_exec_fetched(gb: &mut Gb, opcode: u8) {
    #[cfg(feature = "test_harness")]
    {
        // Timed input keyed on an opcode fetch (joypad.rs, gb_harness_op).
        if (gb_harness_ops.get()[(opcode >> 6) as usize] >> (opcode & 63)) & 1 != 0 {
            if let Some(op) = gb_harness_op.get() {
                op(gb, opcode);
            }
        }
    }
    if HDMA_GRANT_FETCH_DOTS >= 0 {
        // Hand-over point 1: end of the opcode fetch.
        if gb.ppu.hdma_block_due {
            hdma_grant(gb, 0, gb.cpu.pc, opcode, 1);
        }
    }
    if STAT_M0_TAIL_MAX_MC != 0 {
        gb.cpu.cur_opcode = opcode;
    }
    let cycles_taken = UNPREFIXED[opcode as usize](gb);
    gb.cpu.cached_hl = -1;
    mem_tick_extra(gb, cycles_taken);
    if HDMA_GRANT_FETCH_DOTS >= 0 {
        // Hand-over point 2: the instruction boundary, BEFORE handle_interrupts.
        if gb.ppu.hdma_block_due {
            hdma_grant(
                gb,
                (HDMA_GRANT_FETCH_DOTS - HDMA_GRANT_BOUNDARY_DOTS) as i32,
                gb.cpu.pc,
                opcode,
                2,
            );
        }
    }
    if HDMA_STEAL_DELAY_M != 0 && HDMA_STEAL_LEAD_DOTS < 0 && HDMA_GRANT_FETCH_DOTS < 0 {
        if gb.ppu.hdma_block_due {
            if gb.ppu.hdma_active && (gb.ppu.lcd_status & 3u8) == 0u8 {
                if gb.ppu.hdma_due_delay > 0i8 {
                    gb.ppu.hdma_due_delay -= 1;
                } else {
                    ppu_step_hdma(gb, true, true);
                }
            } else {
                gb.ppu.hdma_block_due = false;
            }
        }
    }
    handle_interrupts(gb);
}

/// The byte a HALT's or STOP's execute cycle latched, run as an opcode with no
/// read and no PC step; returns its T-count, the first M-cycle already run.
pub fn cpu_latched_op(gb: &mut Gb) -> isize {
    mem_reset_cycle_count(&mut gb.memory);
    mem_tick_components(gb, 4, true, false);
    gb.hdma_absorb = false;
    gb.hdma_latch_run = false;
    gb.cpu.halt_bug = true;
    UNPREFIXED[gb.hdma_latch as usize](gb)
}

/// cpu_exec_fetched for the latched opcode after a HALT.
pub fn cpu_run_latched(gb: &mut Gb) {
    let cycles_taken = cpu_latched_op(gb);
    gb.cpu.cached_hl = -1;
    mem_tick_extra(gb, cycles_taken);
    if gb.ppu.hdma_block_due {
        hdma_grant(
            gb,
            (HDMA_GRANT_FETCH_DOTS - HDMA_GRANT_BOUNDARY_DOTS) as i32,
            gb.cpu.pc,
            gb.hdma_latch,
            2,
        );
    }
    handle_interrupts(gb);
}

/// The M-cycle a halt ends on.
#[inline(never)]
pub fn cpu_halt_wake(gb: &mut Gb) {
    if DMG_HALT_MIN_MCYCLES > 1 {
        if !gb.cgb_enabled
            && gb.scheduler.cycles - gb.halt_start < (4 * DMG_HALT_MIN_MCYCLES) as CycleCount
        {
            return;
        }
    }
    // PORT: dropped when defined(gb_halt_trace)
    if CGB_HALT_EXIT_MCYCLES != 0 {
        if gb.cgb_enabled {
            mem_tick_extra(gb, 4 * CGB_HALT_EXIT_MCYCLES);
        }
    }
    // PORT: dropped when defined(gb_dma_trace)
    if HDMA_WAKE_BLIND_DOTS > 0 {
        gb.hdma_wake_dot = gb.ppu.cycle_counter;
    }
    // PORT: Nim declares `latched` only when HDMA_HALT_REQ != 0; false otherwise.
    let latched = if HDMA_HALT_REQ != 0 { gb.hdma_halt_taken } else { false };
    if HDMA_HALT_REQ != 0 {
        if latched {
            ppu_hdma_pay_halt_request(gb);
        } else {
            ppu_hdma_wake(gb, 0);
        }
    } else {
        ppu_hdma_wake(gb, 0);
    }
    if CGB_HALT_PPU_LEAD_ANY {
        // The dots this halt's head held back, paid with no bus half.
        if gb.cpu.halt_ppu_debt != 0 {
            mem_tick_ppu(gb, gb.cpu.halt_ppu_debt as isize, true);
            gb.cpu.halt_ppu_debt = 0;
        }
    }
    gb.cpu.halted = false;
    if HDMA_HALT_REQ != 0 {
        if latched {
            // The latched opcode runs before the interrupt.
            cpu_run_latched(gb);
            return;
        }
    }
    if gb.cpu.ime {
        dispatch_interrupt(gb);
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

/// Is a read of `a` side-effect free, and constant between idle stops?
pub fn wl_read_ok(gb: &mut Gb, a: isize, sc: &mut WlScan) -> bool {
    match a {
        0x0000..=0x7FFF | 0xC000..=0xFDFF | 0xFF80..=0xFFFF | 0xFF0F => true,
        0xFF00 => gb.sgb.is_none(),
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

#[inline]
pub fn wl_code_ok(a: isize) -> bool {
    a < 0x8000 || (a >= 0xC000 && a < 0xE000) || (a >= 0xFF80 && a < 0xFFFF)
}

/// Decode head..last as one straight line (no internal branch taken) of
/// side-effect-free instructions ending in the backward branch at `last`.
pub fn wl_scan(gb: &mut Gb, head: isize, last: isize) -> WlScan {
    let mut result = WlScan::default();
    if last < head || last - head > 64 || !wl_code_ok(head) || !wl_code_ok(last + 2) {
        return result;
    }
    macro_rules! rd {
        ($a:expr) => {
            read_byte(gb, $a) as isize
        };
    }
    let mut pc = head;
    let mut cyc = 0isize;
    while pc <= last {
        let op = rd!(pc);
        let mut len = 1isize;
        let mut c = 4isize;
        let mut ra = -1isize; // address read, if any
        match op {
            0x00 => {}                                                  // NOP
            0x07 | 0x0F | 0x17 | 0x1F | 0x27 | 0x2F | 0x37 | 0x3F => {} // A rotates, DAA, CPL, SCF, CCF
            0x04 | 0x05 | 0x0C | 0x0D | 0x14 | 0x15 | 0x1C | 0x1D | 0x24 | 0x25 | 0x2C | 0x2D
            | 0x3C | 0x3D => {} // INC/DEC r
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
                ra = gb.cpu.bc as isize;
                c = 8;
            }
            0x1A => {
                // LD A,(DE)
                ra = gb.cpu.de as isize;
                c = 8;
            }
            0x40..=0x6F | 0x78..=0xBF => {
                // LD r,r' and ALU A,r
                if (op & 7) == 6 {
                    ra = gb.cpu.hl as isize;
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
                ra = 0xFF00 + rd!(pc + 1);
            }
            0xF2 => {
                // LD A,(C)
                c = 8;
                ra = 0xFF00 + crate::gb::c(&gb.cpu) as isize;
            }
            0xFA => {
                // LD A,(nn)
                len = 3;
                c = 16;
                ra = rd!(pc + 1) | (rd!(pc + 2) << 8);
            }
            0xCB => {
                let cb = rd!(pc + 1);
                len = 2;
                c = 8;
                if (cb & 7) == 6 {
                    if cb >= 0x40 && cb < 0x80 {
                        // BIT b,(HL)
                        ra = gb.cpu.hl as isize;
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
        if ra >= 0 && !wl_read_ok(gb, ra, &mut result) {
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
pub fn wl_horizon(gb: &mut Gb, reads_ly: bool, reads_stat: bool, period: isize) -> isize {
    if gb.memory.requested_oam_dma
        || gb.memory.dma_position <= 0xA0
        || gb.memory.dma_busy
        || gb.memory.write_deferred
    {
        return 0;
    }
    if CGB_WRITE_LATENCY_ANY {
        if gb.memory.pipe_reg != 0 {
            return 0;
        }
    }
    if gb.ppu.hdma_block_due || gb.serial.shifting {
        return 0;
    }
    // A requested transfer with a peer ends when the coordinator catches this
    // core up, which a skip would run past.
    if (gb.serial.sc & 0x80u8) != 0
        && gb.serial.driver.is_some()
        && serial_peer_committed(gb.serial.driver.as_ref().unwrap())
    {
        return 0;
    }
    if gb.timer.countdown >= 0 || gb.timer.hold_t != 0 {
        return 0;
    }
    let mut dots: i32;
    let mut lcd_off = false;
    // A CGB LYC write in flight lands on a dot of its own (CGB_LYC_CMP_LATCH).
    if CGB_LYC_CMP_LATCH {
        if gb.lyc_land_left >= 0 {
            return 0;
        }
    }
    if !lcd_enabled(&gb.ppu) {
        // Off and settled: registers hold until the blank frame.
        if gb.ppu.off_wc != gb.memory.write_count || gb.ppu.hdma_bytes_held {
            return 0;
        }
        dots = DOTS_PER_FRAME as i32 - 1i32 - gb.ppu.dots_since_frame;
        lcd_off = true;
    } else if (gb.ppu.lcd_status & 3u8) == 3u8 {
        if gb.ppu.lazy_end == 0 {
            return 0;
        }
        dots = gb.ppu.lazy_end - gb.ppu.cycle_counter;
    } else {
        let m = gb.ppu.lcd_status & 3u8;
        if m == 1 && gb.ppu.cycle_counter <= LYC_RELATCH_DOT as i32 {
            return 0;
        }
        dots = fifo_skip_target(gb, m) - gb.ppu.cycle_counter;
    }
    if reads_ly && !lcd_off {
        // LY ripples on the line's last dot and line 153 reads 0 part way through.
        if gb.ppu.ly == 153u8 {
            return 0;
        }
        dots = core::cmp::min(dots, gb_line_end(&gb.ppu) - 2i32 - gb.ppu.cycle_counter);
    }
    if reads_stat && !lcd_off {
        // STAT reads the mode a few dots back from a change: the copied
        // iteration, begun `period` cycles ago, must be clear of it.
        if gb.ppu.first_line
            || gb.ppu.cycle_counter
                - gb.ppu.stat_chg_dot
                - ((period >> gb.memory.current_speed) as i32)
                < 32i32
        {
            return 0;
        }
    }
    if dots <= 0 {
        return 0;
    }
    let mut result = (dots as isize) << gb.memory.current_speed;
    let s = &gb.scheduler;
    for ev in s.pending() {
        if (GB_APU_EVENTS & (1u64 << ev.kind.ord())) == 0 {
            // One already due leaves nothing to skip.
            if ev.cycles <= s.cycles {
                return 0;
            }
            result = core::cmp::min(
                result,
                core::cmp::min(ev.cycles - s.cycles, i32::MAX as CycleCount) as isize,
            );
            break;
        }
    }
    let t = &gb.timer;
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
pub fn wl_advance(gb: &mut Gb, adv: isize) {
    mem_tick_components(gb, adv, true, false);
    mem_reset_cycle_count(&mut gb.memory);
}

/// The fetch after a taken backward branch: is this the head of an iteration
/// that repeated the last one, and how far can it be skipped?
#[inline(never)]
pub fn wl_head_check(gb: &mut Gb) {
    gb.cpu.wl_edge = false;
    let now = gb.scheduler.cycles;
    let regs: [u16; 5] = [gb.cpu.af & 0xFFF0u16, gb.cpu.bc, gb.cpu.de, gb.cpu.hl, gb.cpu.sp];
    // The finished iteration predicts the next only if nothing it reads
    // changed since it started (gb.wl_mark).
    if gb.cpu.pc as i32 == gb.cpu.wl_head
        && gb.cpu.wl_from == gb.cpu.wl_head_from
        && gb.memory.write_count == gb.cpu.wl_writes
        && regs == gb.cpu.wl_snap
        && gb.wl_mark <= gb.cpu.wl_stamp
        && !(gb.cpu.ime && interrupt_ready(&gb.interrupts))
        && wl_horizon(gb, false, false, 0) > 0
    {
        // Horizon before decode: the decode only shortens it.
        let sc = wl_scan(gb, gb.cpu.pc as isize, gb.cpu.wl_from as isize);
        if sc.ok && now - gb.cpu.wl_stamp == sc.period as CycleCount {
            let h = wl_horizon(gb, sc.reads_ly, sc.reads_stat, sc.period);
            let n = (h - 1) / sc.period;
            if n >= 1 {
                // PORT: dropped when defined(gb_idlecheck) (arm the checker
                // instead of skipping).
                wl_advance(gb, n * sc.period);
                gb.cpu.wl_stamp = gb.scheduler.cycles;
                return;
            }
        }
    }
    gb.cpu.wl_head = gb.cpu.pc as i32;
    gb.cpu.wl_head_from = gb.cpu.wl_from;
    gb.cpu.wl_snap = regs;
    gb.cpu.wl_stamp = now;
    gb.cpu.wl_writes = gb.memory.write_count;
}

#[inline(always)]
pub fn wl_m3_undeferred(gb: &mut Gb) -> bool {
    (gb.ppu.lcd_status & 3u8) == 3u8 && gb.ppu.lazy_end <= 0
}

/// A halted CPU with nothing to wake it before the horizon spends those
/// M-cycles in one step. true = advanced.
#[inline(never)]
pub fn wl_halt_skip(gb: &mut Gb) -> bool {
    if interrupt_ready(&gb.interrupts) {
        return false;
    }
    if CGB_HALT_PPU_LEAD_ANY {
        if halt_lead_live(gb) {
            return false;
        }
    }
    let h = wl_horizon(gb, false, false, 0);
    let n = (h - 1) / 4;
    if n < 2 {
        gb.cpu.wl_halt_m3 = h <= 0 && wl_m3_undeferred(gb);
        return false;
    }
    // PORT: dropped when defined(gb_idlecheck) (arm the checker instead).
    wl_advance(gb, n * 4);
    true
}

pub fn tick(gb: &mut Gb) {
    // `locked` is tested only behind `halted`, so the running CPU pays nothing.
    if gb.cpu.halted {
        gb.cpu.cached_hl = -1;
        // The halts no interrupt ends: opcode lockup and STOP mode.
        if gb.cpu.locked {
            if gb.cpu.stopped {
                cpu_stop_tick(gb);
            } else {
                mem_tick_extra(gb, 4);
            }
            return;
        }
        // PORT: dropped when defined(gb_idlecheck)
        if GB_IDLE_SKIP != 0 {
            if gb.wl_mark != gb.cpu.wl_halt_fail && !(gb.cpu.wl_halt_m3 && wl_m3_undeferred(gb)) {
                if wl_halt_skip(gb) {
                    return;
                }
                gb.cpu.wl_halt_fail = gb.wl_mark;
            }
        }
        // The halt ends on IF & IE regardless of IME (HALT_IF_SAMPLE_T).
        if cpu_halt_tick(gb) {
            cpu_halt_wake(gb);
        }
        return;
    }
    if let Some(hook) = gbfuzz_trace_hook.get() {
        let pc = gb.cpu.pc;
        let op = read_byte(gb, gb.cpu.pc as isize);
        hook(gb, pc, op);
    }
    // PORT: dropped when defined(gb_idlecheck)
    if GB_IDLE_SKIP != 0 {
        if gb.cpu.wl_edge {
            wl_head_check(gb);
        }
    }
    let opcode = mem_read(gb, gb.cpu.pc as isize);
    cpu_exec_fetched(gb, opcode);
}
