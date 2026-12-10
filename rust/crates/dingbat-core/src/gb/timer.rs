use super::*;

pub fn new_gb_timer() -> GbTimer {
    GbTimer {
        tdiv: 0,
        tima: 0,
        tma: 0,
        enabled: false,
        clock_select: 0,
        bit_for_tima: 9,
        previous_bit: false,
        countdown: -1,
        hold_t: 0,
    }
}

pub const CGB_BOOT_LICENSED_T: isize = 4360;

pub fn cgb_boot_header_t(rom: &[u8]) -> isize {
    if rom.len() < 0x150 {
        return 0;
    }
    match rom[0x14B] {
        0x01 => CGB_BOOT_LICENSED_T,
        0x33 => {
            if rom[0x144] != b'0' {
                -4
            } else if rom[0x145] != b'1' {
                32
            } else {
                32 + CGB_BOOT_LICENSED_T
            }
        }
        _ => 0,
    }
}

pub fn nintendo_title_sum(rom: &[u8]) -> u8 {
    let mut result: u8 = 0;
    if rom.len() > 0x0145
        && (rom[0x014B] == 0x01 || (rom[0x014B] == 0x33 && rom[0x0144] == 0x30 && rom[0x0145] == 0x31))
    {
        for i in 0x0134..=0x0143 {
            result = result + rom[i];
        }
    }
    result
}

impl Gb {
    // PORT: Nim overloads `skip_boot` on each component; this is the GbTimer one.
    pub fn skip_boot_timer(&mut self) {
        let native = self.cgb_flag != cgbNone;
        self.timer.tdiv = match self.boot_model {
            bmDmg0 => 0x182Cu16,
            bmDmgABC | bmMgb => 0xABC8u16,
            bmSgb | bmSgb2 => {
                let mut bits: isize = 0;
                for i in 0x100..=0x14F {
                    if i < self.cartridge.rom.len() {
                        bits += count_set_bits(self.cartridge.rom[i]);
                    }
                }
                (0xD85C - 4 * (bits - 273)) as u16
            }
            bmCgb0 => 0x2880u16,
            bmAgb => 0x2678u16,
            bmCgbABCDE => ((if native { 0x1E9C } else { 0x2678 }) + cgb_boot_header_t(&self.cartridge.rom)) as u16,
        };
        if self.boot_model == bmCgbABCDE {
            self.apu.frame_sequencer_stage = (self.apu.frame_sequencer_stage + self.timer.tdiv as isize / 8192) & 7;
            self.apu.first_half_of_length_period = (self.apu.frame_sequencer_stage & 1) == 1;
        }
    }
}

knob!(TAC_SELECT_LEAD_T: isize = 0);

knob!(SPEED_SWITCH_IRQ_LEAF_HOLD_T: isize = 8);

knob!(SPEED_SWITCH_LEAF_PPU: isize = 1);
pub const PPU_SIT_OUT: isize = 24;
knob!(SPEED_SWITCH_LEAF_PPU_IME1: isize = 1);

impl Gb {
    pub fn timer_reload_tima(&mut self) {
        // PORT: dropped when defined(gb_phase_trace), defined(gb_ss_trace)
        if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0 {
            if !self.interrupts.irq_clear_holds(INT_TIMER, self.scheduler.cycles) {
                self.interrupts.timer_interrupt = true;
            }
        } else {
            self.interrupts.timer_interrupt = true;
        }
        // PORT: dropped when defined(gb_io_trace)
        self.timer.tima = self.timer.tma;
    }

    pub fn timer_check_edge(&mut self, on_write: bool) {
        let t = &mut self.timer;
        let current_bit = t.enabled && ((t.tdiv & (1u16 << t.bit_for_tima)) != 0);
        if t.previous_bit && !current_bit {
            t.tima = t.tima + 1;
            if t.tima == 0 {
                if on_write {
                    self.timer_reload_tima();
                } else {
                    self.timer.countdown = 4;
                    if TIMER_IRQ_RUN_LEAD != 0 {
                        self.interrupts.timer_interrupt_early = true;
                    }
                }
            }
        }
        self.timer.previous_bit = current_bit;
    }

    #[inline]
    pub fn apu_div_bit(&mut self) -> isize {
        12 + self.memory.current_speed as isize
    }

    pub fn timer_tick_slow(&mut self, cycles: isize) {
        self.wl_mark = self.scheduler.cycles;
        let mut cycles = cycles;
        if SPEED_SWITCH_IRQ_LEAF_HOLD_T != 0 {
            if self.timer.hold_t > 0 {
                let n = core::cmp::min(self.timer.hold_t, cycles);
                self.timer.hold_t -= n;
                cycles -= n;
                if SPEED_SWITCH_LEAF_PPU != 0 {
                    if self.timer.hold_t == 0 && self.memory.ppu_mdot_shift == PPU_SIT_OUT {
                        self.timer.hold_t = -1;
                    }
                }
                if cycles == 0 {
                    return;
                }
            } else if self.timer.hold_t < 0 {
                self.memory.ppu_mdot_shift = self.memory.current_speed as isize;
                self.timer.hold_t = 0;
            }
        }
        // PORT: dropped when defined(gb_phase_trace)
        for _ in 0..cycles {
            if self.timer.countdown > -1 {
                self.timer.countdown -= 1;
            }
            if self.timer.countdown == 0 {
                self.timer_reload_tima();
            }
            self.timer.tdiv = self.timer.tdiv + 1;
            self.timer_check_edge(false);
            if self.serial.shifting {
                self.serial_tick();
            }
        }
    }

    #[inline]
    pub fn timer_tick(&mut self, cycles: isize) {
        const NO_HOLD: bool = SPEED_SWITCH_IRQ_LEAF_HOLD_T == 0;
        let t = &mut self.timer;
        if t.countdown < 0 && (NO_HOLD || t.hold_t == 0) && !self.serial.shifting {
            let t0 = t.tdiv as u32;
            let t1 = t0 + cycles as u32;
            let cur = t.enabled && ((t.tdiv & (1u16 << t.bit_for_tima)) != 0);
            if t.previous_bit == cur {
                if !t.enabled {
                    t.tdiv = (t1 & 0xFFFFu32) as u16;
                    t.previous_bit = false;
                    return;
                }
                let shift = t.bit_for_tima + 1;
                let edges = ((t1 >> shift) - (t0 >> shift)) as isize;
                if t.tima as isize + edges <= 0xFF {
                    t.tima = (t.tima as isize + edges) as u8;
                    t.tdiv = (t1 & 0xFFFFu32) as u16;
                    t.previous_bit = (t.tdiv & (1u16 << t.bit_for_tima)) != 0;
                    return;
                }
            }
        }
        self.timer_tick_slow(cycles);
    }

    #[inline]
    pub fn apu_div_period(&mut self) -> isize {
        2 << self.apu_div_bit()
    }

    pub fn apu_div_phase(&mut self) -> isize {
        let period = self.apu_div_period();
        let mut result = period - (self.timer.tdiv as isize & (period - 1));
        if APU_SPSW_TAP_LAG_T != 0 {
            if self.apu.spsw_fs_lag && self.memory.current_speed == 1 {
                result += APU_SPSW_TAP_LAG_T as isize;
            }
        }
        result
    }
}

knob!(SPEED_SWITCH_DIV_RESET_T_SLOW: isize = 4);
knob!(SPEED_SWITCH_DIV_SLOW_BIT: isize = 9);
knob!(SPEED_SWITCH_DIV_RESET_T: isize = 8);

impl GbTimer {
    pub fn timer_read(&self, idx: isize) -> u8 {
        // PORT: dropped when defined(gb_div_read_trace)
        match idx {
            0xFF04 => (self.tdiv >> 8) as u8,
            0xFF05 => self.tima,
            0xFF06 => self.tma,
            0xFF07 => 0xF8u8 | (if self.enabled { 0b100u8 } else { 0u8 }) | self.clock_select,
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn timer_write(&mut self, idx: isize, val: u8) {
        match idx {
            0xFF04 => {
                let apu_before = (self.timer.tdiv >> self.apu_div_bit()) & 1;
                let old_tdiv = self.timer.tdiv;
                if self.apu.env_late_pending {
                    self.apu.apu_env_late_run();
                }
                self.timer.tdiv = 0;
                if apu_before == 1 {
                    self.tick_frame_sequencer();
                }
                self.scheduler.clear(etAPUFrameSeq);
                let phase = self.apu_div_phase();
                self.scheduler.schedule(phase, etAPUFrameSeq);
                self.timer_check_edge(true);
                if self.serial.shifting {
                    self.serial_div_write_edge(old_tdiv);
                }
            }
            0xFF05 => {
                if self.timer.countdown != 0 {
                    self.timer.tima = val;
                    if TIMER_IRQ_RUN_LEAD != 0 {
                        if self.timer.countdown > 0 {
                            self.interrupts.timer_interrupt_early = self.interrupts.timer_interrupt;
                        }
                    }
                    self.timer.countdown = -1;
                }
            }
            0xFF06 => {
                self.timer.tma = val;
                if self.timer.countdown == 0 {
                    self.timer.tima = self.timer.tma;
                }
            }
            0xFF07 => {
                let select = val & 0b011;
                let bit: isize = match select {
                    0b00 => 9,
                    0b01 => 3,
                    0b10 => 5,
                    _ => 7,
                };
                if TAC_SELECT_LEAD_T != 0 {
                    if bit != self.timer.bit_for_tima {
                        let now = self.timer.tdiv;
                        self.timer.tdiv = now - TAC_SELECT_LEAD_T as u16;
                        self.timer.enabled = (val & 0b100) != 0;
                        self.timer.clock_select = select;
                        self.timer.bit_for_tima = bit;
                        self.timer_check_edge(true);
                        self.timer.tdiv = now;
                        self.timer.previous_bit = self.timer.enabled && ((now & (1u16 << bit)) != 0);
                        return;
                    }
                }
                self.timer.enabled = (val & 0b100) != 0;
                self.timer.clock_select = select;
                self.timer.bit_for_tima = bit;
                self.timer_check_edge(true);
            }
            _ => {}
        }
    }
}

knob!(SPSW_DIV_RESET_RELOAD_LATE: isize = 1);

impl Gb {
    pub fn timer_speed_switch_div_reset_split(&mut self) {
        self.timer_tick(SPEED_SWITCH_DIV_RESET_T_SLOW);
        let apu_slow = ((self.timer.tdiv >> self.apu_div_bit()) & 1) == 1;
        let tima_slow = self.timer.enabled && ((self.timer.tdiv & (1u16 << self.timer.bit_for_tima)) != 0);
        let slow_bit = if self.quirks.spsw_div_mid_taps_slow { 5 } else { SPEED_SWITCH_DIV_SLOW_BIT };
        let slow_tap = self.timer.bit_for_tima >= slow_bit;
        let was_enabled = self.timer.enabled;
        if slow_tap {
            self.timer.enabled = false;
            self.timer.previous_bit = false;
        }
        self.timer_tick(SPEED_SWITCH_DIV_RESET_T - SPEED_SWITCH_DIV_RESET_T_SLOW);
        if slow_tap {
            self.timer.enabled = was_enabled;
            self.timer.previous_bit = tima_slow;
        }
        let old_tdiv = self.timer.tdiv;
        self.timer.tdiv = 0;
        if apu_slow {
            self.tick_frame_sequencer();
        }
        self.scheduler.clear(etAPUFrameSeq);
        let phase = self.apu_div_phase();
        self.scheduler.schedule(phase, etAPUFrameSeq);
        self.timer_check_edge(SPSW_DIV_RESET_RELOAD_LATE == 0);
        if self.serial.shifting {
            self.serial_div_write_edge(old_tdiv);
        }
    }

    pub fn timer_speed_switch_div_reset(&mut self) {
        if APU_SPSW_TAP_LAG_T != 0 {
            if self.memory.current_speed == 0 {
                self.apu.spsw_fs_lag = !self.apu.spsw_fs_lag;
            }
        }
        if SPEED_SWITCH_DIV_RESET_T_SLOW != SPEED_SWITCH_DIV_RESET_T {
            self.timer_speed_switch_div_reset_split();
        } else {
            if SPEED_SWITCH_DIV_RESET_T != 0 {
                self.timer_tick(SPEED_SWITCH_DIV_RESET_T);
            }
            // PORT: dropped when defined(gb_ss_trace)
            self.timer_write(0xFF04, 0);
        }
    }
}
