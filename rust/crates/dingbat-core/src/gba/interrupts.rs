//! Port of `src/dingbat/gba/interrupts.nim`.

use super::*;

pub fn new_interrupts(gba: &mut Gba) -> Interrupts {
    let _ = gba;
    let mut result = Interrupts {
        win_open_at: CycleCount::MAX,
        win_close_at: CycleCount::MAX,
        ..Default::default()
    };
    result.reg_ie = InterruptReg::default();
    result.reg_if = InterruptReg::default();
    result.ime = false;
    result
}

pub const IRQ_TIMER_BIT_BASE: isize = 3;
pub const IRQ_DMA_BIT_BASE: isize = 8;
// Stop mode wakes only on serial (7), keypad (12), and game pak (13)
pub const STOP_WAKE_MASK: u16 = 0x3080u16;

#[inline]
pub fn set_interrupt_flag(gba: &mut Gba, bit: isize) {
    gba.interrupts.reg_if = InterruptReg(gba.interrupts.reg_if.0 | (1u16 << bit as u32));
    if WL_QUIET_EVENTS {
        gba.wl_unsafe = true;
    }
}

knob!(IRQ_SYNC_DELAY: isize = 3);
knob!(IRQ_PIPE_STRICT: isize = 2);
knob!(UNDER_BURST_CREDIT: isize = 1);

pub const IRQ_GATE_DELAY: isize = 7;

pub fn window_open(gba: &mut Gba) {
    if WL_QUIET_EVENTS {
        gba.wl_unsafe = true;
    }
    if IRQ_LAST_WAITS {
        gba.bus.sync_bits = gba.bus.sync_bits | 8;
        gba.bus.fetch_key = 0xFFFFFFFFu32;
    }
}

pub fn window_open_event(gba: &mut Gba) {
    gba.interrupts.win_open_at = CycleCount::MAX;
    window_open(gba);
}

pub fn window_close_event(gba: &mut Gba) {
    gba.interrupts.win_close_at = CycleCount::MAX;
    if !gba.scheduler.has_event(etInterrupts) {
        if WL_QUIET_EVENTS {
            if (gba.bus.sync_bits & 8) != 0 {
                gba.wl_unsafe = true;
            }
        }
        gba.bus.sync_bits = gba.bus.sync_bits & !8u8;
    }
}

pub const IRQ_WINDOW_LEAD: isize = 16;

pub fn window_ahead(gba: &mut Gba, raise_in: isize) {
    if IRQ_LAST_WAITS {
        if raise_in <= IRQ_WINDOW_LEAD {
            window_open(gba);
        } else {
            let at = gba.scheduler.cycles + (raise_in - IRQ_WINDOW_LEAD) as CycleCount;
            if at < gba.interrupts.win_open_at {
                if gba.interrupts.win_open_at != CycleCount::MAX {
                    gba.scheduler.clear(etIrqWindowOpen);
                }
                gba.scheduler.schedule(raise_in - IRQ_WINDOW_LEAD, etIrqWindowOpen);
                gba.interrupts.win_open_at = at;
            }
        }
        // Closed by the raise's check; this only guards one that never comes.
        let close_at = gba.scheduler.cycles + (raise_in + 2 * IRQ_WINDOW_LEAD) as CycleCount;
        if gba.interrupts.win_close_at == CycleCount::MAX || close_at > gba.interrupts.win_close_at {
            if gba.interrupts.win_close_at != CycleCount::MAX {
                gba.scheduler.clear(etIrqWindowClose);
            }
            gba.scheduler.schedule(raise_in + 2 * IRQ_WINDOW_LEAD, etIrqWindowClose);
            gba.interrupts.win_close_at = close_at;
        }
    }
}

knob!(IRQ_PIPE_PER_SOURCE: bool = true);
knob!(IRQ_WINDOW_KEEP: bool = true);
knob!(IRQ_LINE_KEEPS_STAMP: bool = true);

pub fn timer_raise_due(gba: &mut Gba) -> CycleCount {
    let mut result = CycleCount::MAX;
    const kinds: [EventType; 4] = [etTimer0, etTimer1, etTimer2, etTimer3];
    for n in 0..=3usize {
        let c = gba.timer.tmcnt[n];
        if c.enable() && c.irq_enable() && !c.cascade() {
            result = core::cmp::min(result, gba.scheduler.pending_at(kinds[n]));
        }
    }
    result
}

pub fn window_after_check(gba: &mut Gba) {
    if gba.scheduler.has_event(etInterrupts) {
        return;
    }
    if IRQ_WINDOW_KEEP {
        let due = timer_raise_due(gba);
        if due != CycleCount::MAX {
            if due <= gba.scheduler.cycles + IRQ_WINDOW_LEAD as CycleCount {
                return;
            }
            let r = (due - gba.scheduler.cycles) as isize;
            window_ahead(gba, r);
        }
    }
    if WL_QUIET_EVENTS {
        if (gba.bus.sync_bits & 8) != 0 {
            gba.wl_unsafe = true;
        }
    }
    gba.bus.sync_bits = gba.bus.sync_bits & !8u8;
}

/// Nim default: `delay = 0`.
pub fn schedule_interrupt_check(gba: &mut Gba, delay: isize) {
    window_open(gba);
    gba.scheduler.schedule(delay, etInterrupts);
}

pub fn schedule_raise_check(gba: &mut Gba, was_set: bool, delay: isize) {
    if was_set && gba.scheduler.pending_at(etInterrupts) <= gba.scheduler.cycles + delay as CycleCount {
        return;
    }
    schedule_interrupt_check(gba, delay);
}

#[inline]
pub fn stalled_for(gba: &mut Gba, now: CycleCount) -> isize {
    if now >= gba.interrupts.stall_from && now < gba.interrupts.stall_to {
        (gba.interrupts.stall_to - now) as isize
    } else {
        0
    }
}

/// Nim default: `late = 0`.
pub fn raise_synced(gba: &mut Gba, bit: isize, late: isize) {
    let now = gba.scheduler.cycles + late as CycleCount;
    // PORT: dropped when defined(itrace)
    if (IRQ_PIPE_STRICT & 1) != 0 {
        if gba.interrupts.pipe_raised != 0 && (gba.interrupts.pipe_raised & gba.interrupts.reg_ie.0) == 0 {
            gba.interrupts.pipe_raised = 0;
        }
    }
    if IRQ_PIPE_PER_SOURCE {
        if gba.interrupts.pipe_raised != 0
            && ((1u16 << bit as u32) & gba.interrupts.pipe_raised) == 0
            && stalled_for(gba, now) == 0
            && now + IRQ_SYNC_DELAY as CycleCount > gba.interrupts.pipe_due
        {
            if gba.interrupts.pipe2_raised == 0 {
                gba.interrupts.pipe2_at = now;
                gba.interrupts.pipe2_due = now + IRQ_SYNC_DELAY as CycleCount;
                gba.interrupts.pipe2_new = 0;
                schedule_interrupt_check(gba, IRQ_SYNC_DELAY + late);
            }
            gba.interrupts.pipe2_new =
                gba.interrupts.pipe2_new | ((1u16 << bit as u32) & !gba.interrupts.reg_if.0);
            gba.interrupts.pipe2_raised = gba.interrupts.pipe2_raised | (1u16 << bit as u32);
            set_interrupt_flag(gba, bit);
            return;
        }
    }
    if gba.interrupts.pipe_raised == 0 {
        gba.interrupts.pipe2_raised = 0;
        let st = stalled_for(gba, now);
        let delay = if st == 0 {
            IRQ_SYNC_DELAY
        } else {
            core::cmp::max(IRQ_SYNC_DELAY, st + IRQ_SYNC_DELAY - UNDER_BURST_CREDIT)
        };
        gba.interrupts.pipe_bits = 0;
        gba.interrupts.pipe_sampled = false;
        gba.interrupts.pipe_at = now;
        gba.interrupts.pipe_due = now + delay as CycleCount;
        // Only a bit this raise sets is hidden from a read on its cycle.
        gba.interrupts.pipe_new = (1u16 << bit as u32) & !gba.interrupts.reg_if.0;
        schedule_interrupt_check(gba, delay + late);
    }
    gba.interrupts.pipe_raised = gba.interrupts.pipe_raised | (1u16 << bit as u32);
    set_interrupt_flag(gba, bit);
}

#[inline]
pub fn pipe_sample(gba: &mut Gba, now: CycleCount) {
    let intr = &mut gba.interrupts;
    if intr.pipe_raised != 0 && !intr.pipe_sampled && now > intr.pipe_at {
        intr.pipe_bits = intr.reg_ie.0 & intr.reg_if.0;
        intr.pipe_sampled = true;
    }
}

pub fn unstall(gba: &mut Gba, ran: isize) {
    if DMA_STALLS_IRQ_SYNC {
        if ran <= 0 {
            return;
        }
        let now = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
        let new_from = core::cmp::min(
            gba.interrupts.stall_to,
            gba.interrupts.stall_from + ran as CycleCount,
        );
        if gba.interrupts.stall_pushed {
            // A recognition the burst pushed back gets those cycles back
            gba.scheduler.advance_pending(etInterrupts, now, ran as CycleCount);
            if gba.interrupts.pipe_raised != 0 && gba.interrupts.pipe_due > now {
                gba.interrupts.pipe_due =
                    core::cmp::max(now + 1, gba.interrupts.pipe_due - ran as CycleCount);
            }
        } else if gba.interrupts.pipe_raised != 0
            && gba.interrupts.pipe_at >= gba.interrupts.stall_from
            && gba.interrupts.pipe_at < new_from
        {
            let k = new_from - gba.interrupts.pipe_at;
            let due = if k >= IRQ_SYNC_DELAY as CycleCount {
                gba.interrupts.pipe_at + IRQ_SYNC_DELAY as CycleCount
            } else {
                gba.interrupts.stall_to + IRQ_SYNC_DELAY as CycleCount - k
            };
            if due < gba.interrupts.pipe_due {
                let by = gba.interrupts.pipe_due - due;
                gba.scheduler.advance_pending(etInterrupts, now - 1, by);
                gba.interrupts.pipe_due = core::cmp::max(now, due);
            }
        }
        gba.interrupts.stall_from = new_from;
    }
}

#[inline]
pub fn irq_deliverable(gba: &mut Gba) -> bool {
    gba.interrupts.ime && (gba.interrupts.reg_ie.0 & gba.interrupts.reg_if.0) != 0
}

pub fn gate_opened(gba: &mut Gba) {
    set_irq_line(&mut gba.cpu, false);
    gba.interrupts.gate_open_at = gba.scheduler.cycles + IRQ_GATE_DELAY as CycleCount;
    schedule_interrupt_check(gba, IRQ_GATE_DELAY);
}

pub fn check_interrupts(gba: &mut Gba) {
    let mut pending = gba.interrupts.reg_ie.0 & gba.interrupts.reg_if.0;
    // Stop also ends while the KEYCNT key condition holds (keypad enabled in
    // IE), whatever KEYCNT's IRQ enable and IF say: no interrupt is raised by it.
    let key_wake = gba.cpu.stopped && gba.interrupts.reg_ie.keypad() && stop_key_condition(gba);
    if DMA_STALLS_IRQ_SYNC && gba.interrupts.pipe_raised != 0 && gba.bus.dma_active && !halted(&gba.cpu) {
        // A check dispatched inside a burst: what the synchroniser carries waits.
        pending = pending & !gba.interrupts.pipe_raised;
    } else if gba.interrupts.pipe_raised != 0 {
        let now = gba.scheduler.cycles;
        pipe_sample(gba, now);
        if now >= gba.interrupts.pipe_due {
            pending = pending | gba.interrupts.pipe_bits;
            gba.interrupts.pipe_raised = 0;
            if IRQ_PIPE_PER_SOURCE {
                if gba.interrupts.pipe2_raised != 0 {
                    // the later raise is the one in flight now, due on its own cycle
                    if now < gba.interrupts.pipe2_due {
                        pending = pending & !gba.interrupts.pipe2_new;
                    }
                    gba.interrupts.pipe_raised = gba.interrupts.pipe2_raised;
                    gba.interrupts.pipe_new = gba.interrupts.pipe2_new;
                    gba.interrupts.pipe_at = gba.interrupts.pipe2_at;
                    gba.interrupts.pipe_due = gba.interrupts.pipe2_due;
                    gba.interrupts.pipe_sampled = false;
                    gba.interrupts.pipe_bits = 0;
                    gba.interrupts.pipe2_raised = 0;
                    pipe_sample(gba, now);
                    if now >= gba.interrupts.pipe_due {
                        pending = pending | gba.interrupts.pipe_bits;
                        gba.interrupts.pipe_raised = 0;
                    }
                }
            }
        } else if (IRQ_PIPE_STRICT & 2) != 0 {
            // a check another source booked does not see a raise still on its way
            pending = pending & !gba.interrupts.pipe_raised;
            if IRQ_PIPE_PER_SOURCE {
                if gba.interrupts.pipe2_raised != 0 {
                    pending = pending & !gba.interrupts.pipe2_new;
                }
            }
        }
    }
    let line_was = irq_line(&gba.cpu);
    set_irq_line(&mut gba.cpu, false);
    if pending != 0 || key_wake {
        if gba.cpu.stopped && (pending & STOP_WAKE_MASK) == 0 && !key_wake {
            return; // Stop mode ignores other interrupt sources
        }
        if gba.cpu.stopped {
            // Waking from Stop turns the LCD back on without a memory write.
            gba.ppu.render_dirty = true;
        }
        if halted(&gba.cpu) {
            set_halt_wake(&mut gba.cpu, true);
        }
        gba.cpu.stopped = false;
        set_halted(&mut gba.cpu, false);
        // the CPU's fetches take the bus back (DMA_BUS_WHILE_HALTED)
        gba.bus.dma_bus_left = false;
        if pending != 0 && gba.interrupts.ime && gba.scheduler.cycles >= gba.interrupts.gate_open_at {
            set_irq_line(&mut gba.cpu, true);
            // IRQ_LINE_KEEPS_STAMP: a line already up stays up from when it rose
            if !(IRQ_LINE_KEEPS_STAMP && line_was) {
                gba.cpu.irq_line_at = gba.scheduler.cycles;
            }
            // PORT: dropped when defined(itrace)
        }
    }
    if IRQ_LAST_WAITS {
        // The instruction this check landed in has noted its last access.
        window_after_check(gba);
    }
}

/// Nim `[]` on Interrupts.
pub fn interrupts_read(gba: &mut Gba, io_addr: u32) -> u8 {
    match io_addr {
        0x200..=0x201 => read(gba.interrupts.reg_ie, (io_addr & 1) as isize),
        0x202..=0x203 => {
            let mut v = gba.interrupts.reg_if.0;
            if gba.interrupts.pipe_raised != 0
                && gba.scheduler.cycles + gba.bus.cycles as CycleCount <= gba.interrupts.pipe_at
            {
                v = v & !gba.interrupts.pipe_new;
            }
            read(InterruptReg(v), (io_addr & 1) as isize)
        }
        0x208 => {
            if gba.interrupts.ime {
                1u8
            } else {
                0u8
            }
        }
        0x209 => 0u8,
        // PORT: Nim raises an (uncaught) Exception; a panic here.
        _ => panic!("Unimplemented interrupts read addr: {}", hex_str_u8(io_addr as u8, true)),
    }
}

/// Nim `[]=` on Interrupts.
pub fn interrupts_write(gba: &mut Gba, io_addr: u32, value: u8) {
    let now = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
    pipe_sample(gba, now);
    let was_deliverable = irq_deliverable(gba);
    match io_addr {
        0x200..=0x201 => write(&mut gba.interrupts.reg_ie, value, (io_addr & 1) as isize),
        0x202..=0x203 => {
            let v = (value as u16) << (8 * (io_addr & 1));
            gba.interrupts.reg_if = InterruptReg(gba.interrupts.reg_if.0 & !v);
        }
        0x208 => gba.interrupts.ime = bit(value, 0),
        0x209 => {}
        // PORT: Nim raises an (uncaught) Exception; a panic here.
        _ => panic!(
            "Unimplemented interrupts write addr: {} val: {}",
            hex_str_u8(io_addr as u8, true),
            hex_str_u8(value, true)
        ),
    }
    if irq_deliverable(gba) && !was_deliverable && !gba.cpu.cpsr.irq_disable() {
        // Gate opened with CPSR.I clear: late recognition.
        gate_opened(gba);
    } else {
        // Clears re-evaluate immediately; check_interrupts holds irq_line off
        // until gate_open_at.
        schedule_interrupt_check(gba, 0);
    }
}
