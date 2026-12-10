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

impl GbInterrupts {
    pub fn highest_priority(&self) -> u16 {
        if self.vblank_interrupt && self.vblank_enabled {
            INT_VBLANK
        } else if self.lcd_stat_interrupt && self.lcd_stat_enabled {
            INT_STAT
        } else if self.timer_interrupt && self.timer_enabled {
            INT_TIMER
        } else if self.serial_interrupt && self.serial_enabled {
            INT_SERIAL
        } else if self.joypad_interrupt && self.joypad_enabled {
            INT_JOYPAD
        } else {
            INT_NONE
        }
    }

    // highest_priority against an IE value captured earlier.
    pub fn highest_priority_ie(&self, ie: u8) -> u16 {
        if self.vblank_interrupt && (ie & 0x01u8) != 0 {
            INT_VBLANK
        } else if self.lcd_stat_interrupt && (ie & 0x02u8) != 0 {
            INT_STAT
        } else if self.timer_interrupt && (ie & 0x04u8) != 0 {
            INT_TIMER
        } else if self.serial_interrupt && (ie & 0x08u8) != 0 {
            INT_SERIAL
        } else if self.joypad_interrupt && (ie & 0x10u8) != 0 {
            INT_JOYPAD
        } else {
            INT_NONE
        }
    }

    pub fn clear_interrupt(&mut self, line: u16) {
        match line {
            INT_VBLANK => self.vblank_interrupt = false,
            INT_STAT => self.lcd_stat_interrupt = false,
            INT_TIMER => {
                self.timer_interrupt = false;
                if TIMER_IRQ_RUN_LEAD != 0 {
                    self.timer_interrupt_early = false;
                }
            }
            INT_SERIAL => self.serial_interrupt = false,
            INT_JOYPAD => self.joypad_interrupt = false,
            _ => {}
        }
    }

    #[inline]
    pub fn irq_clear_live(&self, now: CycleCount) -> bool {
        // Is a CGB dispatch still holding its timer or serial line clear? The upper
        // bound keeps a stale `clear_until` from matching after a rebase.
        self.clear_line != 0u16 && now <= self.clear_until && self.clear_until - now < 16 as CycleCount
    }

    #[inline]
    pub fn irq_clear_holds(&self, line: u16, now: CycleCount) -> bool {
        self.clear_line == line && self.irq_clear_live(now)
    }

    #[inline]
    pub fn irq_packed(&self) -> u8 {
        0xE0u8
            | (if self.joypad_interrupt { 0x10u8 } else { 0u8 })
            | (if self.serial_interrupt { 0x08u8 } else { 0u8 })
            | (if self.timer_interrupt { 0x04u8 } else { 0u8 })
            | (if self.lcd_stat_interrupt { 0x02u8 } else { 0u8 })
            | (if self.vblank_interrupt { 0x01u8 } else { 0u8 })
    }

    // Nim: declared only `when IF_READ_SAMPLE_T < 4`.
    #[inline]
    pub fn irq_latch_mcycle(&mut self) {
        // Called IF_READ_SAMPLE_T dots into the M-cycle of a $FF0F read.
        self.if_prev = self.irq_packed();
    }

    // What a CPU read of $FF0F sees: the byte latched part way through the
    // M-cycle (IF_READ_SAMPLE_T). See interrupts.nim for the evidence.
    pub fn irq_read(&self, idx: isize) -> u8 {
        match idx {
            0xFF0F => {
                // PORT: dropped when defined(gb_if_split_control) (the control build
                // returning the live byte).
                if IF_READ_SAMPLE_T < 4 { self.if_prev } else { self.irq_packed() }
            }
            0xFFFF => {
                self.top_3_ie_bits
                    | (if self.joypad_enabled { 0x10u8 } else { 0u8 })
                    | (if self.serial_enabled { 0x08u8 } else { 0u8 })
                    | (if self.timer_enabled { 0x04u8 } else { 0u8 })
                    | (if self.lcd_stat_enabled { 0x02u8 } else { 0u8 })
                    | (if self.vblank_enabled { 0x01u8 } else { 0u8 })
            }
            _ => 0xFFu8,
        }
    }

    #[inline]
    pub fn interrupt_ready(&self) -> bool {
        (self.vblank_interrupt && self.vblank_enabled)
            || (self.lcd_stat_interrupt && self.lcd_stat_enabled)
            || (self.timer_interrupt && self.timer_enabled)
            || (self.serial_interrupt && self.serial_enabled)
            || (self.joypad_interrupt && self.joypad_enabled)
    }

    #[inline]
    pub fn interrupt_ready_run(&self) -> bool {
        // With TIMER_IRQ_RUN_LEAD on, the timer's request arrives here one M-cycle
        // before anywhere else.
        if TIMER_IRQ_RUN_LEAD == 0 {
            self.interrupt_ready()
        } else {
            self.interrupt_ready() || (self.timer_interrupt_early && self.timer_enabled)
        }
    }

    pub fn irq_write(&mut self, idx: isize, val: u8) {
        match idx {
            0xFF0F => {
                self.vblank_interrupt = (val & 0x01) != 0;
                self.lcd_stat_interrupt = (val & 0x02) != 0;
                self.timer_interrupt = (val & 0x04) != 0;
                if TIMER_IRQ_RUN_LEAD != 0 {
                    // Clearing bit 2 by hand must not leave a dispatch armed behind it.
                    self.timer_interrupt_early = self.timer_interrupt;
                }
                self.serial_interrupt = (val & 0x08) != 0;
                self.joypad_interrupt = (val & 0x10) != 0;
            }
            0xFFFF => {
                self.top_3_ie_bits = val & 0xE0;
                self.vblank_enabled = (val & 0x01) != 0;
                self.lcd_stat_enabled = (val & 0x02) != 0;
                self.timer_enabled = (val & 0x04) != 0;
                self.serial_enabled = (val & 0x08) != 0;
                self.joypad_enabled = (val & 0x10) != 0;
            }
            _ => {}
        }
    }
}
