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

#[inline(always)]
pub fn slot_open(serial: &GbSerial) -> bool {
    serial.master_clock
}
#[inline(always)]
pub fn set_slot_open(serial: &mut GbSerial, v: bool) {
    serial.master_clock = v;
}
#[inline(always)]
pub fn pre_slot_open(serial: &GbSerial) -> bool {
    serial.pre_master
}
#[inline(always)]
pub fn set_pre_slot_open(serial: &mut GbSerial, v: bool) {
    serial.pre_master = v;
}

#[inline]
pub fn serial_is_master(serial: &GbSerial) -> bool {
    (serial.sc & 0x81) == 0x81
}

#[inline]
pub fn serial_tap_bit(gb: &mut Gb) -> u16 {
    if gb.cgb_ext_io && (gb.serial.sc & 0x02) != 0 { 1u16 << 2 } else { 1u16 << 7 }
}

#[inline]
pub fn serial_update_shifting(serial: &mut GbSerial) {
    serial.shifting = serial.bits_remaining > 0 && serial_is_master(serial);
}

pub fn serial_finish_transfer(gb: &mut Gb) {
    gb.serial.sc = gb.serial.sc & !0x80u8;
    gb.serial.bits_remaining = 0;
    serial_update_shifting(&mut gb.serial);
    if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0 {
        if !irq_clear_holds(&gb.interrupts, INT_SERIAL, gb.scheduler.cycles) {
            gb.interrupts.serial_interrupt = true;
        }
    } else {
        gb.interrupts.serial_interrupt = true;
    }
    // PORT: dropped when defined(gb_io_trace)
}

// ---- GbSerialDriver methods (dispatchers over GbSerialDriverKind) ----

pub fn serial_peer_committed(drv: &GbSerialDriver) -> bool {
    match &drv.kind {
        GbSerialDriverKind::Base => false,
        GbSerialDriverKind::Printer(d) => gb_printer_driver_serial_peer_committed(d),
        GbSerialDriverKind::Lockstep(d) => lockstep_gb_serial_driver_serial_peer_committed(d),
    }
}

/// PORT: Nim `serial_start(drv, gb)` on `gb.serial.driver`; no subtype
/// overrides it, so every kind runs the base body (nothing).
pub fn serial_start(gb: &mut Gb) {
    let drv = gb.serial.driver.as_deref().expect("serial driver is nil");
    match &drv.kind {
        GbSerialDriverKind::Base | GbSerialDriverKind::Printer(_) | GbSerialDriverKind::Lockstep(_) => {}
    }
}

/// PORT: Nim `serial_complete(drv, gb)` on `gb.serial.driver`. The driver is
/// taken out of `gb.serial` for the call and put back after it (unless the
/// call bound a new one).
pub fn serial_complete(gb: &mut Gb) {
    let mut drv = gb.serial.driver.take().expect("serial driver is nil");
    match &mut drv.kind {
        // No cable: the input line floats high and the bit engine shifted in 1s.
        GbSerialDriverKind::Base => serial_finish_transfer(gb),
        GbSerialDriverKind::Printer(d) => gb_printer_driver_serial_complete(d, gb),
        GbSerialDriverKind::Lockstep(d) => lockstep_gb_serial_driver_serial_complete(d, gb),
    }
    if gb.serial.driver.is_none() {
        gb.serial.driver = Some(drv);
    }
}

pub fn set_serial_driver(gb: &mut Gb, drv: GbSerialDriver) {
    gb.serial.driver = Some(Box::new(drv));
}

// ==================== Bit-slot clock ====================

#[inline]
pub fn serial_phase(gb: &mut Gb) -> u16 {
    if gb.cgb_enabled { SERIAL_TAP_CGB as u16 } else { SERIAL_TAP_DMG as u16 }
}

#[inline]
pub fn serial_tap_high(gb: &mut Gb) -> bool {
    ((gb.timer.tdiv + serial_phase(gb)) & serial_tap_bit(gb)) != 0
}

pub fn serial_prime_history(gb: &mut Gb) {
    gb.serial.clock_history = if serial_tap_high(gb) { 1u8 } else { 0u8 };
}

pub fn serial_move_bit(gb: &mut Gb) {
    gb.serial.sb = (gb.serial.sb << 1) | 1u8;
    gb.serial.bits_remaining -= 1;
    // PORT: dropped when defined(gb_serial_trace)
    if gb.serial.bits_remaining == 0 {
        serial_complete(gb);
    }
}

#[inline]
pub fn serial_keep_pre_edge(gb: &mut Gb) {
    if gb.serial.edge_cycle != gb.scheduler.cycles {
        gb.serial.edge_cycle = gb.scheduler.cycles;
        let open = slot_open(&gb.serial);
        set_pre_slot_open(&mut gb.serial, open);
        gb.serial.pre_sb = gb.serial.sb;
        gb.serial.pre_sc = gb.serial.sc;
        gb.serial.pre_bits = gb.serial.bits_remaining;
        gb.serial.pre_irq = gb.interrupts.serial_interrupt;
    }
}

pub fn serial_tap_fell(gb: &mut Gb) {
    if SERIAL_CPU_SAMPLE_T < 4 {
        serial_keep_pre_edge(gb);
    }
    if !slot_open(&gb.serial) {
        set_slot_open(&mut gb.serial, true);
        return;
    }
    set_slot_open(&mut gb.serial, false);
    if serial_is_master(&gb.serial) && gb.serial.bits_remaining > 0 {
        serial_move_bit(gb);
    }
}

#[inline]
pub fn serial_tick(gb: &mut Gb) {
    let now = serial_tap_high(gb);
    let before = (gb.serial.clock_history & 1) != 0;
    gb.serial.clock_history = if now { 1u8 } else { 0u8 };
    if before && !now {
        serial_tap_fell(gb);
    }
}

knob!(SERIAL_DIV_WRITE_LEAD_T: isize = 4);

#[inline]
pub fn serial_div_write_edge(gb: &mut Gb, old_tdiv: u16) {
    if SERIAL_DIV_WRITE_LEAD_T != 0 {
        let was_high = (gb.serial.clock_history & 1) != 0
            && ((old_tdiv - SERIAL_DIV_WRITE_LEAD_T as u16 + serial_phase(gb)) & serial_tap_bit(gb)) != 0;
        gb.serial.clock_history = if was_high { 1u8 } else { 0u8 };
    }
    serial_tick(gb);
}

// ==================== Register access ====================

#[inline]
pub fn serial_cpu_pre(gb: &mut Gb) -> bool {
    gb.serial.edge_cycle == gb.scheduler.cycles
}

#[inline]
pub fn serial_edge_finished_byte(serial: &GbSerial) -> bool {
    pre_slot_open(serial) && serial.pre_bits == 1 && (serial.pre_sc & 0x81) == 0x81
}

#[inline]
pub fn serial_if_write_fixup(gb: &mut Gb) {
    if serial_cpu_pre(gb) && !gb.serial.pre_irq && serial_edge_finished_byte(&gb.serial) {
        gb.interrupts.serial_interrupt = true;
        // PORT: dropped when defined(gb_io_trace)
    }
}

#[inline]
pub fn serial_if_latch_fixup(gb: &mut Gb) {
    if serial_cpu_pre(gb) && !gb.serial.pre_irq {
        gb.interrupts.if_prev = gb.interrupts.if_prev & !0x08u8;
    }
}

knob!(SERIAL_HALT_TAIL_BLIND: isize = 1);

#[inline(never)]
pub fn halt_serial_tail_blind(gb: &mut Gb) -> bool {
    let irq = &gb.interrupts;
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
    serial_cpu_pre(gb) && !gb.serial.pre_irq
}

#[inline]
pub fn serial_sc_unused_bits(gb: &mut Gb) -> u8 {
    if gb.cgb_ext_io { 0x7Cu8 } else { 0x7Eu8 }
}

pub fn serial_read(gb: &mut Gb, idx: isize) -> u8 {
    if SERIAL_CPU_SAMPLE_T < 4 {
        if serial_cpu_pre(gb) {
            // PORT: dropped when defined(gb_serial_trace)
            match idx {
                0xFF01 => return gb.serial.pre_sb,
                0xFF02 => return gb.serial.pre_sc | serial_sc_unused_bits(gb),
                _ => return 0xFFu8,
            }
        }
    }
    match idx {
        0xFF01 => gb.serial.sb,
        0xFF02 => gb.serial.sc | serial_sc_unused_bits(gb),
        _ => 0xFFu8,
    }
}

knob!(SERIAL_SC_WRITE_LEAD_T: isize = 4);

pub fn serial_write_commit(gb: &mut Gb, idx: isize, val: u8) {
    match idx {
        0xFF01 => {
            gb.serial.sb = val;
            #[cfg(feature = "test_harness")]
            {
                if let Some(t) = gb.test_output.as_mut() {
                    t.serial_buffer.push(val);
                }
            }
        }
        0xFF02 => {
            let started = (gb.serial.sc & 0x80) == 0 && (val & 0x80) != 0;
            let was_master = serial_is_master(&gb.serial);
            if slot_open(&gb.serial) {
                set_slot_open(&mut gb.serial, false);
                if was_master {
                    gb.serial.sb = (gb.serial.sb << 1) | 1u8;
                }
            }
            gb.serial.bits_remaining = 8;
            gb.serial.sc = val & (if gb.cgb_ext_io { 0x83u8 } else { 0x81u8 });
            if (val & 0x80) == 0 {
                gb.serial.bits_remaining = 0; // clearing the enable bit aborts a transfer
            } else if started {
                gb.serial.out_latch = gb.serial.sb;
                serial_start(gb);
            }
            // The clock-select bit may have moved the tap: resample it, no phantom edge.
            if SERIAL_SC_WRITE_LEAD_T != 0 {
                gb.serial.clock_history =
                    if ((gb.timer.tdiv - SERIAL_SC_WRITE_LEAD_T as u16 + serial_phase(gb)) & serial_tap_bit(gb)) != 0 {
                        1u8
                    } else {
                        0u8
                    };
            } else {
                serial_prime_history(gb);
            }
            serial_update_shifting(&mut gb.serial);
        }
        _ => {}
    }
}

pub fn serial_write(gb: &mut Gb, idx: isize, val: u8) {
    if SERIAL_CPU_SAMPLE_T < 4 {
        if serial_cpu_pre(gb)
            && !(serial_edge_finished_byte(&gb.serial)
                && serial_peer_committed(gb.serial.driver.as_deref().expect("serial driver is nil")))
        {
            let pre_open = pre_slot_open(&gb.serial);
            set_slot_open(&mut gb.serial, pre_open);
            gb.serial.sb = gb.serial.pre_sb;
            gb.serial.sc = gb.serial.pre_sc;
            gb.serial.bits_remaining = gb.serial.pre_bits;
            gb.interrupts.serial_interrupt = gb.serial.pre_irq;
            serial_update_shifting(&mut gb.serial);
            serial_write_commit(gb, idx, val);
            // Let the replay keep again: the pre-edge state is now the post-write one.
            gb.serial.edge_cycle = CycleCount::MAX;
            serial_tap_fell(gb);
            // The replayed edge is spent; SERIAL_SC_WRITE_LEAD_T's sample must not
            // see it again.
            serial_prime_history(gb);
            return;
        }
    }
    serial_write_commit(gb, idx, val);
}
