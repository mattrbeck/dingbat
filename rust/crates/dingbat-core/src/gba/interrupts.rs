//! Port of `src/dingbat/gba/interrupts.nim`.

// Hot path: clippy's rewrites of these shapes cost GBA 2-2.7% more
// instructions retired (measured 2026-12-10), so they stay as tuned.
#![allow(clippy::assign_op_pattern, clippy::collapsible_if)]

use super::*;

impl Gba {
    pub fn new_interrupts(&self) -> Interrupts {
        let _ = self;
        let mut result =
            Interrupts { win_open_at: CycleCount::MAX, win_close_at: CycleCount::MAX, ..Default::default() };
        result.reg_ie = InterruptReg::default();
        result.reg_if = InterruptReg::default();
        result.ime = false;
        result
    }
}

pub const IRQ_TIMER_BIT_BASE: usize = 3;
pub const IRQ_DMA_BIT_BASE: usize = 8;
// Stop mode wakes only on serial (7), keypad (12), and game pak (13)
pub const STOP_WAKE_MASK: u16 = 0x3080u16;

impl Gba {
    #[inline]
    pub fn set_interrupt_flag(&mut self, bit: usize) {
        self.interrupts.reg_if = InterruptReg(self.interrupts.reg_if.0 | (1u16 << bit));
        if WL_QUIET_EVENTS {
            self.wl_unsafe = true;
        }
    }
}

knob!(IRQ_SYNC_DELAY: isize = 3);
knob!(IRQ_PIPE_STRICT: isize = 2);
knob!(UNDER_BURST_CREDIT: isize = 1);

pub const IRQ_GATE_DELAY: isize = 7;

impl Gba {
    pub fn window_open(&mut self) {
        if WL_QUIET_EVENTS {
            self.wl_unsafe = true;
        }
        if IRQ_LAST_WAITS {
            self.bus.sync_bits = self.bus.sync_bits | 8;
            self.bus.fetch_key = 0xFFFFFFFFu32;
        }
    }

    pub fn window_open_event(&mut self) {
        self.interrupts.win_open_at = CycleCount::MAX;
        self.window_open();
    }

    pub fn window_close_event(&mut self) {
        self.interrupts.win_close_at = CycleCount::MAX;
        if !self.scheduler.has_event(EventType::Interrupts) {
            if WL_QUIET_EVENTS {
                if (self.bus.sync_bits & 8) != 0 {
                    self.wl_unsafe = true;
                }
            }
            self.bus.sync_bits = self.bus.sync_bits & !8u8;
        }
    }
}

pub const IRQ_WINDOW_LEAD: isize = 16;

impl Gba {
    pub fn window_ahead(&mut self, raise_in: isize) {
        if IRQ_LAST_WAITS {
            if raise_in <= IRQ_WINDOW_LEAD {
                self.window_open();
            } else {
                let at = self.scheduler.cycles + (raise_in - IRQ_WINDOW_LEAD) as CycleCount;
                if at < self.interrupts.win_open_at {
                    if self.interrupts.win_open_at != CycleCount::MAX {
                        self.scheduler.clear(EventType::IrqWindowOpen);
                    }
                    self.scheduler.schedule(raise_in - IRQ_WINDOW_LEAD, EventType::IrqWindowOpen);
                    self.interrupts.win_open_at = at;
                }
            }
            // Closed by the raise's check; this only guards one that never comes.
            let close_at = self.scheduler.cycles + (raise_in + 2 * IRQ_WINDOW_LEAD) as CycleCount;
            if self.interrupts.win_close_at == CycleCount::MAX || close_at > self.interrupts.win_close_at {
                if self.interrupts.win_close_at != CycleCount::MAX {
                    self.scheduler.clear(EventType::IrqWindowClose);
                }
                self.scheduler.schedule(raise_in + 2 * IRQ_WINDOW_LEAD, EventType::IrqWindowClose);
                self.interrupts.win_close_at = close_at;
            }
        }
    }
}

knob!(IRQ_PIPE_PER_SOURCE: bool = true);
knob!(IRQ_WINDOW_KEEP: bool = true);
knob!(IRQ_LINE_KEEPS_STAMP: bool = true);

impl Gba {
    pub fn timer_raise_due(&self) -> CycleCount {
        let mut result = CycleCount::MAX;
        const KINDS: [EventType; 4] = [EventType::Timer0, EventType::Timer1, EventType::Timer2, EventType::Timer3];
        for n in 0..4usize {
            let c = self.timer.tmcnt[n];
            if c.enable() && c.irq_enable() && !c.cascade() {
                result = core::cmp::min(result, self.scheduler.pending_at(KINDS[n]));
            }
        }
        result
    }

    pub fn window_after_check(&mut self) {
        if self.scheduler.has_event(EventType::Interrupts) {
            return;
        }
        if IRQ_WINDOW_KEEP {
            let due = self.timer_raise_due();
            if due != CycleCount::MAX {
                if due <= self.scheduler.cycles + IRQ_WINDOW_LEAD as CycleCount {
                    return;
                }
                let r = (due - self.scheduler.cycles) as isize;
                self.window_ahead(r);
            }
        }
        if WL_QUIET_EVENTS {
            if (self.bus.sync_bits & 8) != 0 {
                self.wl_unsafe = true;
            }
        }
        self.bus.sync_bits = self.bus.sync_bits & !8u8;
    }

    /// Nim default: `delay = 0`.
    pub fn schedule_interrupt_check(&mut self, delay: isize) {
        self.window_open();
        self.scheduler.schedule(delay, EventType::Interrupts);
    }

    pub fn schedule_raise_check(&mut self, was_set: bool, delay: isize) {
        if was_set && self.scheduler.pending_at(EventType::Interrupts) <= self.scheduler.cycles + delay as CycleCount {
            return;
        }
        self.schedule_interrupt_check(delay);
    }

    #[inline]
    pub fn stalled_for(&self, now: CycleCount) -> isize {
        if now >= self.interrupts.stall_from && now < self.interrupts.stall_to {
            (self.interrupts.stall_to - now) as isize
        } else {
            0
        }
    }

    /// Nim default: `late = 0`.
    pub fn raise_synced(&mut self, bit: usize, late: isize) {
        let now = self.scheduler.cycles + late as CycleCount;
        if (IRQ_PIPE_STRICT & 1) != 0 {
            if self.interrupts.pipe_raised != 0 && (self.interrupts.pipe_raised & self.interrupts.reg_ie.0) == 0 {
                self.interrupts.pipe_raised = 0;
            }
        }
        if IRQ_PIPE_PER_SOURCE {
            if self.interrupts.pipe_raised != 0
                && ((1u16 << bit) & self.interrupts.pipe_raised) == 0
                && self.stalled_for(now) == 0
                && now + IRQ_SYNC_DELAY as CycleCount > self.interrupts.pipe_due
            {
                if self.interrupts.pipe2_raised == 0 {
                    self.interrupts.pipe2_at = now;
                    self.interrupts.pipe2_due = now + IRQ_SYNC_DELAY as CycleCount;
                    self.interrupts.pipe2_new = 0;
                    self.schedule_interrupt_check(IRQ_SYNC_DELAY + late);
                }
                self.interrupts.pipe2_new = self.interrupts.pipe2_new | ((1u16 << bit) & !self.interrupts.reg_if.0);
                self.interrupts.pipe2_raised = self.interrupts.pipe2_raised | (1u16 << bit);
                self.set_interrupt_flag(bit);
                return;
            }
        }
        if self.interrupts.pipe_raised == 0 {
            self.interrupts.pipe2_raised = 0;
            let st = self.stalled_for(now);
            let delay = if st == 0 {
                IRQ_SYNC_DELAY
            } else {
                core::cmp::max(IRQ_SYNC_DELAY, st + IRQ_SYNC_DELAY - UNDER_BURST_CREDIT)
            };
            self.interrupts.pipe_bits = 0;
            self.interrupts.pipe_sampled = false;
            self.interrupts.pipe_at = now;
            self.interrupts.pipe_due = now + delay as CycleCount;
            // Only a bit this raise sets is hidden from a read on its cycle.
            self.interrupts.pipe_new = (1u16 << bit) & !self.interrupts.reg_if.0;
            self.schedule_interrupt_check(delay + late);
        }
        self.interrupts.pipe_raised = self.interrupts.pipe_raised | (1u16 << bit);
        self.set_interrupt_flag(bit);
    }

    #[inline]
    pub fn pipe_sample(&mut self, now: CycleCount) {
        let intr = &mut self.interrupts;
        if intr.pipe_raised != 0 && !intr.pipe_sampled && now > intr.pipe_at {
            intr.pipe_bits = intr.reg_ie.0 & intr.reg_if.0;
            intr.pipe_sampled = true;
        }
    }

    pub fn unstall(&mut self, ran: isize) {
        if DMA_STALLS_IRQ_SYNC {
            if ran <= 0 {
                return;
            }
            let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
            let new_from = core::cmp::min(self.interrupts.stall_to, self.interrupts.stall_from + ran as CycleCount);
            if self.interrupts.stall_pushed {
                // A recognition the burst pushed back gets those cycles back
                self.scheduler.advance_pending(EventType::Interrupts, now, ran as CycleCount);
                if self.interrupts.pipe_raised != 0 && self.interrupts.pipe_due > now {
                    self.interrupts.pipe_due = core::cmp::max(now + 1, self.interrupts.pipe_due - ran as CycleCount);
                }
            } else if self.interrupts.pipe_raised != 0
                && self.interrupts.pipe_at >= self.interrupts.stall_from
                && self.interrupts.pipe_at < new_from
            {
                let k = new_from - self.interrupts.pipe_at;
                let due = if k >= IRQ_SYNC_DELAY as CycleCount {
                    self.interrupts.pipe_at + IRQ_SYNC_DELAY as CycleCount
                } else {
                    self.interrupts.stall_to + IRQ_SYNC_DELAY as CycleCount - k
                };
                if due < self.interrupts.pipe_due {
                    let by = self.interrupts.pipe_due - due;
                    self.scheduler.advance_pending(EventType::Interrupts, now - 1, by);
                    self.interrupts.pipe_due = core::cmp::max(now, due);
                }
            }
            self.interrupts.stall_from = new_from;
        }
    }

    #[inline]
    pub fn irq_deliverable(&self) -> bool {
        self.interrupts.ime && (self.interrupts.reg_ie.0 & self.interrupts.reg_if.0) != 0
    }

    pub fn gate_opened(&mut self) {
        self.cpu.set_irq_line(false);
        self.interrupts.gate_open_at = self.scheduler.cycles + IRQ_GATE_DELAY as CycleCount;
        self.schedule_interrupt_check(IRQ_GATE_DELAY);
    }

    pub fn check_interrupts(&mut self) {
        let mut pending = self.interrupts.reg_ie.0 & self.interrupts.reg_if.0;
        // Stop also ends while the KEYCNT key condition holds (keypad enabled in
        // IE), whatever KEYCNT's IRQ enable and IF say: no interrupt is raised by it.
        let key_wake = self.cpu.stopped && self.interrupts.reg_ie.keypad() && self.stop_key_condition();
        if DMA_STALLS_IRQ_SYNC && self.interrupts.pipe_raised != 0 && self.bus.dma_active && !self.cpu.halted() {
            // A check dispatched inside a burst: what the synchroniser carries waits.
            pending = pending & !self.interrupts.pipe_raised;
        } else if self.interrupts.pipe_raised != 0 {
            let now = self.scheduler.cycles;
            self.pipe_sample(now);
            if now >= self.interrupts.pipe_due {
                pending = pending | self.interrupts.pipe_bits;
                self.interrupts.pipe_raised = 0;
                if IRQ_PIPE_PER_SOURCE {
                    if self.interrupts.pipe2_raised != 0 {
                        // the later raise is the one in flight now, due on its own cycle
                        if now < self.interrupts.pipe2_due {
                            pending = pending & !self.interrupts.pipe2_new;
                        }
                        self.interrupts.pipe_raised = self.interrupts.pipe2_raised;
                        self.interrupts.pipe_new = self.interrupts.pipe2_new;
                        self.interrupts.pipe_at = self.interrupts.pipe2_at;
                        self.interrupts.pipe_due = self.interrupts.pipe2_due;
                        self.interrupts.pipe_sampled = false;
                        self.interrupts.pipe_bits = 0;
                        self.interrupts.pipe2_raised = 0;
                        self.pipe_sample(now);
                        if now >= self.interrupts.pipe_due {
                            pending = pending | self.interrupts.pipe_bits;
                            self.interrupts.pipe_raised = 0;
                        }
                    }
                }
            } else if (IRQ_PIPE_STRICT & 2) != 0 {
                // a check another source booked does not see a raise still on its way
                pending = pending & !self.interrupts.pipe_raised;
                if IRQ_PIPE_PER_SOURCE {
                    if self.interrupts.pipe2_raised != 0 {
                        pending = pending & !self.interrupts.pipe2_new;
                    }
                }
            }
        }
        let line_was = self.cpu.irq_line();
        self.cpu.set_irq_line(false);
        if pending != 0 || key_wake {
            if self.cpu.stopped && (pending & STOP_WAKE_MASK) == 0 && !key_wake {
                return; // Stop mode ignores other interrupt sources
            }
            if self.cpu.stopped {
                // Waking from Stop turns the LCD back on without a memory write.
                self.ppu.render_dirty = true;
            }
            if self.cpu.halted() {
                self.cpu.set_halt_wake(true);
            }
            self.cpu.stopped = false;
            self.cpu.set_halted(false);
            // the CPU's fetches take the bus back (DMA_BUS_WHILE_HALTED)
            self.bus.dma_bus_left = false;
            if pending != 0 && self.interrupts.ime && self.scheduler.cycles >= self.interrupts.gate_open_at {
                self.cpu.set_irq_line(true);
                // IRQ_LINE_KEEPS_STAMP: a line already up stays up from when it rose
                if !(IRQ_LINE_KEEPS_STAMP && line_was) {
                    self.cpu.irq_line_at = self.scheduler.cycles;
                }
            }
        }
        if IRQ_LAST_WAITS {
            // The instruction this check landed in has noted its last access.
            self.window_after_check();
        }
    }

    /// Nim `[]` on Interrupts.
    pub fn interrupts_read(&self, io_addr: u32) -> u8 {
        match io_addr {
            0x200..=0x201 => read(self.interrupts.reg_ie, (io_addr & 1) as usize),
            0x202..=0x203 => {
                let mut v = self.interrupts.reg_if.0;
                if self.interrupts.pipe_raised != 0
                    && self.scheduler.cycles + self.bus.cycles as CycleCount <= self.interrupts.pipe_at
                {
                    v = v & !self.interrupts.pipe_new;
                }
                read(InterruptReg(v), (io_addr & 1) as usize)
            }
            0x208 => {
                if self.interrupts.ime {
                    1u8
                } else {
                    0u8
                }
            }
            0x209 => 0u8,
            _ => panic!("Unimplemented interrupts read addr: {}", hex_str_u8(io_addr as u8, true)),
        }
    }

    /// Nim `[]=` on Interrupts.
    pub fn interrupts_write(&mut self, io_addr: u32, value: u8) {
        let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
        self.pipe_sample(now);
        let was_deliverable = self.irq_deliverable();
        match io_addr {
            0x200..=0x201 => write(&mut self.interrupts.reg_ie, value, (io_addr & 1) as usize),
            0x202..=0x203 => {
                let v = (value as u16) << (8 * (io_addr & 1));
                self.interrupts.reg_if = InterruptReg(self.interrupts.reg_if.0 & !v);
            }
            0x208 => self.interrupts.ime = bit(value, 0),
            0x209 => {}
            _ => panic!(
                "Unimplemented interrupts write addr: {} val: {}",
                hex_str_u8(io_addr as u8, true),
                hex_str_u8(value, true)
            ),
        }
        if self.irq_deliverable() && !was_deliverable && !self.cpu.cpsr.irq_disable() {
            // Gate opened with CPSR.I clear: late recognition.
            self.gate_opened();
        } else {
            // Clears re-evaluate immediately; check_interrupts holds irq_line off
            // until gate_open_at.
            self.schedule_interrupt_check(0);
        }
    }
}
