use super::*;

pub const INT_VBLANK: u16 = 0x0040u16;
pub const INT_STAT: u16 = 0x0048u16;
pub const INT_TIMER: u16 = 0x0050u16;
pub const INT_SERIAL: u16 = 0x0058u16;
pub const INT_JOYPAD: u16 = 0x0060u16;
pub const INT_NONE: u16 = 0x0000u16;

// PORT: dropped when defined(gb_phase_trace) (the gb_phase / gb_ticklen globals).

pub fn new_gb_interrupts() -> GbInterrupts {
    GbInterrupts::default()
}

pub fn highest_priority(irq: &GbInterrupts) -> u16 {
    if irq.vblank_interrupt && irq.vblank_enabled {
        INT_VBLANK
    } else if irq.lcd_stat_interrupt && irq.lcd_stat_enabled {
        INT_STAT
    } else if irq.timer_interrupt && irq.timer_enabled {
        INT_TIMER
    } else if irq.serial_interrupt && irq.serial_enabled {
        INT_SERIAL
    } else if irq.joypad_interrupt && irq.joypad_enabled {
        INT_JOYPAD
    } else {
        INT_NONE
    }
}

// highest_priority against an IE value captured earlier.
pub fn highest_priority_ie(irq: &GbInterrupts, ie: u8) -> u16 {
    if irq.vblank_interrupt && (ie & 0x01u8) != 0 {
        INT_VBLANK
    } else if irq.lcd_stat_interrupt && (ie & 0x02u8) != 0 {
        INT_STAT
    } else if irq.timer_interrupt && (ie & 0x04u8) != 0 {
        INT_TIMER
    } else if irq.serial_interrupt && (ie & 0x08u8) != 0 {
        INT_SERIAL
    } else if irq.joypad_interrupt && (ie & 0x10u8) != 0 {
        INT_JOYPAD
    } else {
        INT_NONE
    }
}

pub fn clear_interrupt(irq: &mut GbInterrupts, line: u16) {
    match line {
        INT_VBLANK => irq.vblank_interrupt = false,
        INT_STAT => irq.lcd_stat_interrupt = false,
        INT_TIMER => {
            irq.timer_interrupt = false;
            if TIMER_IRQ_RUN_LEAD != 0 {
                irq.timer_interrupt_early = false;
            }
        }
        INT_SERIAL => irq.serial_interrupt = false,
        INT_JOYPAD => irq.joypad_interrupt = false,
        _ => {}
    }
}

#[inline]
pub fn irq_clear_live(irq: &GbInterrupts, now: CycleCount) -> bool {
    // Is a CGB dispatch still holding its timer or serial line clear? The upper
    // bound keeps a stale `clear_until` from matching after a rebase.
    irq.clear_line != 0u16 && now <= irq.clear_until && irq.clear_until - now < 16 as CycleCount
}

#[inline]
pub fn irq_clear_holds(irq: &GbInterrupts, line: u16, now: CycleCount) -> bool {
    irq.clear_line == line && irq_clear_live(irq, now)
}

#[inline]
pub fn irq_packed(irq: &GbInterrupts) -> u8 {
    0xE0u8
        | (if irq.joypad_interrupt { 0x10u8 } else { 0u8 })
        | (if irq.serial_interrupt { 0x08u8 } else { 0u8 })
        | (if irq.timer_interrupt { 0x04u8 } else { 0u8 })
        | (if irq.lcd_stat_interrupt { 0x02u8 } else { 0u8 })
        | (if irq.vblank_interrupt { 0x01u8 } else { 0u8 })
}

// Nim: declared only `when IF_READ_SAMPLE_T < 4`.
#[inline]
pub fn irq_latch_mcycle(irq: &mut GbInterrupts) {
    // Called IF_READ_SAMPLE_T dots into the M-cycle of a $FF0F read.
    irq.if_prev = irq_packed(irq);
}

// What a CPU read of $FF0F sees: the byte latched part way through the
// M-cycle (IF_READ_SAMPLE_T). See interrupts.nim for the evidence.
pub fn irq_read(irq: &GbInterrupts, idx: isize) -> u8 {
    match idx {
        0xFF0F => {
            // PORT: dropped when defined(gb_if_split_control) (the control build
            // returning the live byte).
            if IF_READ_SAMPLE_T < 4 {
                irq.if_prev
            } else {
                irq_packed(irq)
            }
        }
        0xFFFF => {
            irq.top_3_ie_bits
                | (if irq.joypad_enabled { 0x10u8 } else { 0u8 })
                | (if irq.serial_enabled { 0x08u8 } else { 0u8 })
                | (if irq.timer_enabled { 0x04u8 } else { 0u8 })
                | (if irq.lcd_stat_enabled { 0x02u8 } else { 0u8 })
                | (if irq.vblank_enabled { 0x01u8 } else { 0u8 })
        }
        _ => 0xFFu8,
    }
}

#[inline]
pub fn interrupt_ready(irq: &GbInterrupts) -> bool {
    (irq.vblank_interrupt && irq.vblank_enabled)
        || (irq.lcd_stat_interrupt && irq.lcd_stat_enabled)
        || (irq.timer_interrupt && irq.timer_enabled)
        || (irq.serial_interrupt && irq.serial_enabled)
        || (irq.joypad_interrupt && irq.joypad_enabled)
}

#[inline]
pub fn interrupt_ready_run(irq: &GbInterrupts) -> bool {
    // With TIMER_IRQ_RUN_LEAD on, the timer's request arrives here one M-cycle
    // before anywhere else.
    if TIMER_IRQ_RUN_LEAD == 0 {
        interrupt_ready(irq)
    } else {
        interrupt_ready(irq) || (irq.timer_interrupt_early && irq.timer_enabled)
    }
}

pub fn irq_write(irq: &mut GbInterrupts, idx: isize, val: u8) {
    match idx {
        0xFF0F => {
            irq.vblank_interrupt = (val & 0x01) != 0;
            irq.lcd_stat_interrupt = (val & 0x02) != 0;
            irq.timer_interrupt = (val & 0x04) != 0;
            if TIMER_IRQ_RUN_LEAD != 0 {
                // Clearing bit 2 by hand must not leave a dispatch armed behind it.
                irq.timer_interrupt_early = irq.timer_interrupt;
            }
            irq.serial_interrupt = (val & 0x08) != 0;
            irq.joypad_interrupt = (val & 0x10) != 0;
        }
        0xFFFF => {
            irq.top_3_ie_bits = val & 0xE0;
            irq.vblank_enabled = (val & 0x01) != 0;
            irq.lcd_stat_enabled = (val & 0x02) != 0;
            irq.timer_enabled = (val & 0x04) != 0;
            irq.serial_enabled = (val & 0x08) != 0;
            irq.joypad_enabled = (val & 0x10) != 0;
        }
        _ => {}
    }
}
