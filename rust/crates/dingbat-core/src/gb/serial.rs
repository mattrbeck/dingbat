//! Port of `src/dingbat/gb/serial.nim`: the GB serial port and its driver base.

use super::*;

pub fn new_gb_serial() -> GbSerial {
    if SERIAL_CPU_SAMPLE_T < 4 {
        // `high`, not 0: cycle 0 is a real M-cycle on a boot-skipped start.
        GbSerial {
            driver: Some(Box::new(GbSerialDriver::default())),
            edge_cycle: CycleCount::MAX,
            ..Default::default()
        }
    } else {
        GbSerial { driver: Some(Box::new(GbSerialDriver::default())), ..Default::default() }
    }
}

impl GbSerial {
    #[inline(always)]
    pub fn slot_open(&self) -> bool {
        self.master_clock
    }
    #[inline(always)]
    pub fn set_slot_open(&mut self, v: bool) {
        self.master_clock = v;
    }
    #[inline(always)]
    pub fn pre_slot_open(&self) -> bool {
        self.pre_master
    }
    #[inline(always)]
    pub fn set_pre_slot_open(&mut self, v: bool) {
        self.pre_master = v;
    }

    #[inline]
    pub fn serial_is_master(&self) -> bool {
        (self.sc & 0x81) == 0x81
    }
}

impl Gb {
    #[inline]
    pub fn serial_tap_bit(&mut self) -> u16 {
        if self.cgb_ext_io && (self.serial.sc & 0x02) != 0 { 1u16 << 2 } else { 1u16 << 7 }
    }
}

impl GbSerial {
    #[inline]
    pub fn serial_update_shifting(&mut self) {
        self.shifting = self.bits_remaining > 0 && self.serial_is_master();
    }
}

impl Gb {
    pub fn serial_finish_transfer(&mut self) {
        self.serial.sc = self.serial.sc & !0x80u8;
        self.serial.bits_remaining = 0;
        self.serial.serial_update_shifting();
        if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0 {
            if !self.interrupts.irq_clear_holds(INT_SERIAL, self.scheduler.cycles) {
                self.interrupts.serial_interrupt = true;
            }
        } else {
            self.interrupts.serial_interrupt = true;
        }
        // PORT: dropped when defined(gb_io_trace)
    }
}

// ---- GbSerialDriver methods (dispatchers over GbSerialDriverKind) ----

impl GbSerialDriver {
    pub fn serial_peer_committed(&self) -> bool {
        match &self.kind {
            GbSerialDriverKind::Base => false,
            GbSerialDriverKind::Printer(d) => d.gb_printer_driver_serial_peer_committed(),
            GbSerialDriverKind::Lockstep(d) => d.lockstep_gb_serial_driver_serial_peer_committed(),
        }
    }
}

impl Gb {
    /// PORT: Nim `serial_start(drv, gb)` on `gb.serial.driver`; no subtype
    /// overrides it, so every kind runs the base body (nothing).
    pub fn serial_start(&mut self) {
        let drv = self.serial.driver.as_deref().expect("serial driver is nil");
        match &drv.kind {
            GbSerialDriverKind::Base | GbSerialDriverKind::Printer(_) | GbSerialDriverKind::Lockstep(_) => {}
        }
    }

    /// PORT: Nim `serial_complete(drv, gb)` on `gb.serial.driver`. The driver is
    /// taken out of `gb.serial` for the call and put back after it (unless the
    /// call bound a new one).
    pub fn serial_complete(&mut self) {
        let mut drv = self.serial.driver.take().expect("serial driver is nil");
        match &mut drv.kind {
            // No cable: the input line floats high and the bit engine shifted in 1s.
            GbSerialDriverKind::Base => self.serial_finish_transfer(),
            GbSerialDriverKind::Printer(d) => d.gb_printer_driver_serial_complete(self),
            GbSerialDriverKind::Lockstep(d) => d.lockstep_gb_serial_driver_serial_complete(self),
        }
        if self.serial.driver.is_none() {
            self.serial.driver = Some(drv);
        }
    }

    pub fn set_serial_driver(&mut self, drv: GbSerialDriver) {
        self.serial.driver = Some(Box::new(drv));
    }

    // ==================== Bit-slot clock ====================

    #[inline]
    pub fn serial_phase(&mut self) -> u16 {
        if self.cgb_enabled { SERIAL_TAP_CGB as u16 } else { SERIAL_TAP_DMG as u16 }
    }

    #[inline]
    pub fn serial_tap_high(&mut self) -> bool {
        ((self.timer.tdiv + self.serial_phase()) & self.serial_tap_bit()) != 0
    }

    pub fn serial_prime_history(&mut self) {
        self.serial.clock_history = if self.serial_tap_high() { 1u8 } else { 0u8 };
    }

    pub fn serial_move_bit(&mut self) {
        self.serial.sb = (self.serial.sb << 1) | 1u8;
        self.serial.bits_remaining -= 1;
        // PORT: dropped when defined(gb_serial_trace)
        if self.serial.bits_remaining == 0 {
            self.serial_complete();
        }
    }

    #[inline]
    pub fn serial_keep_pre_edge(&mut self) {
        if self.serial.edge_cycle != self.scheduler.cycles {
            self.serial.edge_cycle = self.scheduler.cycles;
            let open = self.serial.slot_open();
            self.serial.set_pre_slot_open(open);
            self.serial.pre_sb = self.serial.sb;
            self.serial.pre_sc = self.serial.sc;
            self.serial.pre_bits = self.serial.bits_remaining;
            self.serial.pre_irq = self.interrupts.serial_interrupt;
        }
    }

    pub fn serial_tap_fell(&mut self) {
        if SERIAL_CPU_SAMPLE_T < 4 {
            self.serial_keep_pre_edge();
        }
        if !self.serial.slot_open() {
            self.serial.set_slot_open(true);
            return;
        }
        self.serial.set_slot_open(false);
        if self.serial.serial_is_master() && self.serial.bits_remaining > 0 {
            self.serial_move_bit();
        }
    }

    #[inline]
    pub fn serial_tick(&mut self) {
        let now = self.serial_tap_high();
        let before = (self.serial.clock_history & 1) != 0;
        self.serial.clock_history = if now { 1u8 } else { 0u8 };
        if before && !now {
            self.serial_tap_fell();
        }
    }
}

knob!(SERIAL_DIV_WRITE_LEAD_T: isize = 4);

impl Gb {
    #[inline]
    pub fn serial_div_write_edge(&mut self, old_tdiv: u16) {
        if SERIAL_DIV_WRITE_LEAD_T != 0 {
            let was_high = (self.serial.clock_history & 1) != 0
                && ((old_tdiv - SERIAL_DIV_WRITE_LEAD_T as u16 + self.serial_phase()) & self.serial_tap_bit()) != 0;
            self.serial.clock_history = if was_high { 1u8 } else { 0u8 };
        }
        self.serial_tick();
    }

    // ==================== Register access ====================

    #[inline]
    pub fn serial_cpu_pre(&mut self) -> bool {
        self.serial.edge_cycle == self.scheduler.cycles
    }
}

impl GbSerial {
    #[inline]
    pub fn serial_edge_finished_byte(&self) -> bool {
        self.pre_slot_open() && self.pre_bits == 1 && (self.pre_sc & 0x81) == 0x81
    }
}

impl Gb {
    #[inline]
    pub fn serial_if_write_fixup(&mut self) {
        if self.serial_cpu_pre() && !self.serial.pre_irq && self.serial.serial_edge_finished_byte() {
            self.interrupts.serial_interrupt = true;
            // PORT: dropped when defined(gb_io_trace)
        }
    }

    #[inline]
    pub fn serial_if_latch_fixup(&mut self) {
        if self.serial_cpu_pre() && !self.serial.pre_irq {
            self.interrupts.if_prev = self.interrupts.if_prev & !0x08u8;
        }
    }
}

knob!(SERIAL_HALT_TAIL_BLIND: isize = 1);

impl Gb {
    #[inline(never)]
    pub fn halt_serial_tail_blind(&mut self) -> bool {
        let irq = &self.interrupts;
        if !(irq.serial_interrupt && irq.serial_enabled) {
            return false;
        }
        if (irq.vblank_interrupt && irq.vblank_enabled)
            || (irq.lcd_stat_interrupt && irq.lcd_stat_enabled)
            || (irq.timer_interrupt && irq.timer_enabled)
            || (irq.joypad_interrupt && irq.joypad_enabled)
        {
            return false;
        }
        self.serial_cpu_pre() && !self.serial.pre_irq
    }

    #[inline]
    pub fn serial_sc_unused_bits(&mut self) -> u8 {
        if self.cgb_ext_io { 0x7Cu8 } else { 0x7Eu8 }
    }

    pub fn serial_read(&mut self, idx: isize) -> u8 {
        if SERIAL_CPU_SAMPLE_T < 4 {
            if self.serial_cpu_pre() {
                // PORT: dropped when defined(gb_serial_trace)
                match idx {
                    0xFF01 => return self.serial.pre_sb,
                    0xFF02 => return self.serial.pre_sc | self.serial_sc_unused_bits(),
                    _ => return 0xFFu8,
                }
            }
        }
        match idx {
            0xFF01 => self.serial.sb,
            0xFF02 => self.serial.sc | self.serial_sc_unused_bits(),
            _ => 0xFFu8,
        }
    }
}

knob!(SERIAL_SC_WRITE_LEAD_T: isize = 4);

impl Gb {
    pub fn serial_write_commit(&mut self, idx: isize, val: u8) {
        match idx {
            0xFF01 => {
                self.serial.sb = val;
                #[cfg(feature = "test_harness")]
                {
                    if let Some(t) = self.test_output.as_mut() {
                        t.serial_buffer.push(val);
                    }
                }
            }
            0xFF02 => {
                let started = (self.serial.sc & 0x80) == 0 && (val & 0x80) != 0;
                let was_master = self.serial.serial_is_master();
                if self.serial.slot_open() {
                    self.serial.set_slot_open(false);
                    if was_master {
                        self.serial.sb = (self.serial.sb << 1) | 1u8;
                    }
                }
                self.serial.bits_remaining = 8;
                self.serial.sc = val & (if self.cgb_ext_io { 0x83u8 } else { 0x81u8 });
                if (val & 0x80) == 0 {
                    self.serial.bits_remaining = 0; // clearing the enable bit aborts a transfer
                } else if started {
                    self.serial.out_latch = self.serial.sb;
                    self.serial_start();
                }
                // The clock-select bit may have moved the tap: resample it, no phantom edge.
                if SERIAL_SC_WRITE_LEAD_T != 0 {
                    self.serial.clock_history = if ((self.timer.tdiv - SERIAL_SC_WRITE_LEAD_T as u16
                        + self.serial_phase())
                        & self.serial_tap_bit())
                        != 0
                    {
                        1u8
                    } else {
                        0u8
                    };
                } else {
                    self.serial_prime_history();
                }
                self.serial.serial_update_shifting();
            }
            _ => {}
        }
    }

    pub fn serial_write(&mut self, idx: isize, val: u8) {
        if SERIAL_CPU_SAMPLE_T < 4 {
            if self.serial_cpu_pre()
                && !(self.serial.serial_edge_finished_byte()
                    && self.serial.driver.as_deref().expect("serial driver is nil").serial_peer_committed())
            {
                let pre_open = self.serial.pre_slot_open();
                self.serial.set_slot_open(pre_open);
                self.serial.sb = self.serial.pre_sb;
                self.serial.sc = self.serial.pre_sc;
                self.serial.bits_remaining = self.serial.pre_bits;
                self.interrupts.serial_interrupt = self.serial.pre_irq;
                self.serial.serial_update_shifting();
                self.serial_write_commit(idx, val);
                // Let the replay keep again: the pre-edge state is now the post-write one.
                self.serial.edge_cycle = CycleCount::MAX;
                self.serial_tap_fell();
                // The replayed edge is spent; SERIAL_SC_WRITE_LEAD_T's sample must not
                // see it again.
                self.serial_prime_history();
                return;
            }
        }
        self.serial_write_commit(idx, val);
    }
}
