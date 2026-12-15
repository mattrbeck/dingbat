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

/// T-cycles a Nintendo-licensed cart (old licensee $01, or $33 with new "01")
/// adds to the CGB boot ROM's run when its title checksum matches no
/// compatibility-palette entry (177 of 256 checksums, measured by running the
/// boot ROM). A matching title's time depends on its place in Nintendo's table,
/// which is not carried (as for the palette, gb-failure-triage.md I3). Pinned by
/// DocBoy cgb/boot `boot_div_title_*`.
pub const CGB_BOOT_LICENSED_T: isize = 4360;

/// T-cycles the CGB boot ROM's licensee checks add to its run, relative to an
/// old licensee other than $01/$33 (Pan Docs, "Power Up Sequence": DIV at
/// hand-off depends on the header). Measured by running the boot ROM
/// (docs/dev/gb-failure-triage.md I9); pinned by DocBoy cgb/boot
/// `boot_div_title_00_*`. mooneye's header ($33, "ZZ") is the -4 path.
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

/// The CGB boot ROM's title checksum: the 16 title bytes summed for a Nintendo
/// licensee, else 0 (Pan Docs, "Power Up Sequence", Compatibility palettes).
pub fn nintendo_title_sum(rom: &[u8]) -> u8 {
    let mut result: u8 = 0;
    if rom.len() > 0x0145
        && (rom[0x014B] == 0x01 || (rom[0x014B] == 0x33 && rom[0x0144] == 0x30 && rom[0x0145] == 0x31))
    {
        for i in 0x0134..0x0144 {
            result += rom[i];
        }
    }
    result
}

impl Gb {
    /// Internal 16-bit divider at PC=0x100 per boot model, pinned by mooneye
    /// boot_div-* (both bytes); DMG-ABC also by boot_sclk_align (serial.rs).
    pub fn skip_boot_timer(&mut self) {
        let native = self.cgb_flag != CgbFlag::None;
        self.timer.tdiv = match self.boot_model {
            GbBootModel::Dmg0 => 0x182Cu16, // boot_div-dmg0
            GbBootModel::DmgAbc | GbBootModel::Mgb => 0xABC8u16, // boot_div-dmgABCmgb
            // SGB boot length depends on the header bytes sent to the SNES: each
            // set bit costs 4 T (mooneye boot_div-S vs boot_div2-S). 0xD85C is
            // the seed at header popcount 273.
            GbBootModel::Sgb | GbBootModel::Sgb2 => {
                let mut bits: isize = 0;
                for i in 0x100..0x150 {
                    if i < self.cartridge.rom.len() {
                        bits += self.cartridge.rom[i].count_ones() as isize;
                    }
                }
                (0xD85C - 4 * (bits - 273)) as u16
            }
            GbBootModel::Cgb0 => 0x2880u16, // misc/boot_div-cgb0
            GbBootModel::Agb => 0x2678u16,  // misc/boot_div-A
            // Plus the header path's length. Pinned by gambatte div/start_inc
            // (CGB cart) and mooneye boot_div-cgbABCDE (compatibility). AGB and
            // CGB0 keep the one value their mooneye test measures.
            GbBootModel::CgbAbcde => {
                ((if native { 0x1E9C } else { 0x2678 }) + cgb_boot_header_t(&self.cartridge.rom)) as u16
            }
        };
        // The boot ROM powers the APU on early, so a header path that runs past
        // another 8192 T boundary hands off one sequencer step on.
        if self.boot_model == GbBootModel::CgbAbcde {
            self.apu.frame_sequencer_stage = (self.apu.frame_sequencer_stage + self.timer.tdiv as isize / 8192) & 7;
            self.apu.first_half_of_length_period = (self.apu.frame_sequencer_stage & 1) == 1;
        }
    }
}

// T-cycles before the end of a TAC write's M-cycle at which the newly selected
// divider bit is sampled; the old bit stays latched in `previous_bit` (Pan Docs
// "Timer Obscure Behaviour"). 1..4 fail gambatte tima/tc00_late_tc01_*
// (docs/dev/gb-derivations.md). A $FF05 read does see an increment or reload in
// its own M-cycle (unlike SB/SC/IF): a pre-edge TIMA latch fails 18+ tima tests.
knob!(TAC_SELECT_LEAD_T: isize = 0);

// T-cycles the divider stops (`GbTimer::hold_t`; the CPU runs) after a speed
// switch whose HALT is skipped because an interrupt is pending: the oscillator
// restart the HALT waits out (c-sp speed-switch/caution/WARNING.md). CGB E owes
// half (`spsw_irq_leaf_hold_short`). Pinned by c-sp spsw-interrupts
// IMMEDIATE_INTERRUPT_DIV/_TIMA. 0 drops the fast-path guard (~0.3% of the core).
knob!(SPEED_SWITCH_IRQ_LEAF_HOLD_T: isize = 8);

// A KEY1 switch on the STOP-chart leaf "1 byte, mode doesn't change, DIV is
// reset, CPU speed changes" (Pan Docs; a request pending, so no HALT) still
// restarts the oscillator: the PPU takes the switch's extra dots
// (SPEED_SWITCH_PPU_EXTRA_DOTS 8 / _SINGLE 3), then sits out the divider's hold
// via ppu_mdot_shift = PPU_SIT_OUT, released at the M-cycle after the hold ends.
// Net +4 dots into double speed, -5 into single. Pinned two-sided by DocBoy
// `*stop_key1_joypad0_interrupt1_ime0_*` (docs/dev/gb-failure-triage.md I7).
// 0 = the PPU runs straight through.
knob!(SPEED_SWITCH_LEAF_PPU: isize = 1);
/// ppu_mdot_shift while the PPU sits out: no tick reaches 2^24.
pub const PPU_SIT_OUT: isize = 24;
// The same for the IME-set leaf (Pan Docs: "The CPU glitches
// non-deterministically"), with its own divider hold. No test reads the PPU
// after it.
knob!(SPEED_SWITCH_LEAF_PPU_IME1: isize = 1);

impl Gb {
    pub fn timer_reload_tima(&mut self) {
        if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0 {
            if !self.interrupts.irq_clear_holds(INT_TIMER, self.scheduler.cycles) {
                self.interrupts.timer_interrupt = true;
            }
        } else {
            self.interrupts.timer_interrupt = true;
        }
        self.timer.tima = self.timer.tma;
    }

    /// `on_write`: the edge came from a register write (DIV reset, TAC change);
    /// the glitch increments match gbedge p02 TIMAGLITCH on MGB and AGS. A write
    /// commits after its M-cycle's ticks, so the immediate reload IS the
    /// one-M-cycle reload window (Pan Docs, "Timer Obscure Behaviour"); arming
    /// the countdown fails mooneye timer/rapid_toggle. The window's interior is
    /// not modelled (docs/dev/pandocs-audit.md A6).
    pub fn timer_check_edge(&mut self, on_write: bool) {
        let t = &mut self.timer;
        let current_bit = t.enabled && ((t.tdiv & (1u16 << t.bit_for_tima)) != 0);
        if t.previous_bit && !current_bit {
            t.tima += 1;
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

    /// Divider bit that clocks the APU frame sequencer: a falling edge of DIV
    /// bit 4 (internal bit 12, 512 Hz, Pan Docs); bit 13 in double speed keeps
    /// the rate.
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
                if SPEED_SWITCH_LEAF_PPU != 0 && self.timer.hold_t == 0 && self.memory.ppu_mdot_shift == PPU_SIT_OUT {
                    self.timer.hold_t = -1;
                }
                if cycles == 0 {
                    return;
                }
            } else if self.timer.hold_t < 0 {
                self.memory.ppu_mdot_shift = self.memory.current_speed as isize;
                self.timer.hold_t = 0;
            }
        }
        for _ in 0..cycles {
            if self.timer.countdown > -1 {
                self.timer.countdown -= 1;
            }
            if self.timer.countdown == 0 {
                self.timer_reload_tima();
            }
            self.timer.tdiv += 1;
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
        if APU_SPSW_TAP_LAG_T != 0 && self.apu.spsw_fs_lag && self.memory.current_speed == 1 {
            result += APU_SPSW_TAP_LAG_T;
        }
        result
    }
}

// T-cycles of divider between the STOP fetch and the point the slow taps (TIMA
// bits >= SPEED_SWITCH_DIV_SLOW_BIT, and the APU tap) are judged for the
// switch's DIV reset. No single point passes both the tap 9 and tap 5 tests, as
// a ripple divider whose high bits lag would give; pinned by gambatte
// speedchange*_tima0N_*, *_ch2_nr52_*. Equal to SPEED_SWITCH_DIV_RESET_T
// compiles the split out.
knob!(SPEED_SWITCH_DIV_RESET_T_SLOW: isize = 4);
knob!(SPEED_SWITCH_DIV_SLOW_BIT: isize = 9);
// T-cycles of divider between the STOP fetch and the switch's DIV reset. STOP
// is two bytes on this leaf (Pan Docs' STOP chart) and the reset goes with the
// second, one M-cycle after the fetch. Only the divider moves (the M-cycle is
// inside the stall); ticking the whole machine breaks gambatte speedchange
// ly44_m3*. Any of 8..11 passes (AGE spsw-tima-*, gambatte
// speedchange*_tima0N_*). Relative to TIMER_IRQ_RUN_LEAD and mem_read's access
// phase; re-derive after either moves.
knob!(SPEED_SWITCH_DIV_RESET_T: isize = 8);

impl GbTimer {
    pub fn timer_read(&self, idx: u16) -> u8 {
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
    pub fn timer_write(&mut self, idx: u16, val: u8) {
        match idx {
            0xFF04 => {
                // Resetting DIV drops every divider bit: if the APU tap was high
                // the frame sequencer steps early (SameSuite apu/div_*). Re-aim
                // now: a lazy re-aim can skip an edge before the stale target.
                let apu_before = (self.timer.tdiv >> self.apu_div_bit()) & 1;
                let old_tdiv = self.timer.tdiv;
                if self.apu.env_late_pending {
                    self.apu.apu_env_late_run();
                }
                self.timer.tdiv = 0;
                if apu_before == 1 {
                    self.tick_frame_sequencer();
                }
                self.scheduler.clear(EventType::ApuFrameSeq);
                let phase = self.apu_div_phase();
                self.scheduler.schedule(phase, EventType::ApuFrameSeq);
                self.timer_check_edge(true);
                if self.serial.shifting {
                    self.serial_div_write_edge(old_tdiv);
                }
            }
            0xFF05 => {
                if self.timer.countdown != 0 {
                    self.timer.tima = val;
                    // A write in the M-cycle after an overflow (Pan Docs, "Timer
                    // Obscure Behaviour", cycle A) stops IF being set, so the
                    // early request goes too; one already in IF stays.
                    if TIMER_IRQ_RUN_LEAD != 0 && self.timer.countdown > 0 {
                        self.interrupts.timer_interrupt_early = self.interrupts.timer_interrupt;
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
                let bit: u32 = match select {
                    0b00 => 9,
                    0b01 => 3,
                    0b10 => 5,
                    _ => 7,
                };
                if TAC_SELECT_LEAD_T != 0 && bit != self.timer.bit_for_tima {
                    let now = self.timer.tdiv;
                    self.timer.tdiv = now - TAC_SELECT_LEAD_T as u16;
                    self.timer.enabled = (val & 0b100) != 0;
                    self.timer.clock_select = select;
                    self.timer.bit_for_tima = bit;
                    self.timer_check_edge(true);
                    // Only the mux's own edge counts: replaying the rewound
                    // cycles under the new tap fails gambatte tima/tc00_late_tc01_4.
                    self.timer.tdiv = now;
                    self.timer.previous_bit = self.timer.enabled && ((now & (1u16 << bit)) != 0);
                    return;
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

// Whether a TIMA overflow ticked by the speed switch's own DIV reset reloads
// through the ordinary one-M-cycle window (the countdown) rather than at once.
// A CPU store to $FF04 commits at its M-cycle's end, where the immediate reload
// IS that window; this reset is inside STOP, ahead of the stall, so the request
// rises one M-cycle into the stall, unseen by its entry check
// (SPEED_SWITCH_ENTRY_IRQ_CHECK). Pinned by DocBoy
// `speed_switch_to_single_interrupt_timers_b_round2` (CGB E).
knob!(SPSW_DIV_RESET_RELOAD_LATE: isize = 1);

impl Gb {
    pub fn timer_speed_switch_div_reset_split(&mut self) {
        self.timer_tick(SPEED_SWITCH_DIV_RESET_T_SLOW);
        let apu_slow = ((self.timer.tdiv >> self.apu_div_bit()) & 1) == 1;
        let tima_slow = self.timer.enabled && ((self.timer.tdiv & (1u16 << self.timer.bit_for_tima)) != 0);
        // CGB E moves the boundary down to the 65 KHz tap.
        let slow_bit = if self.quirks.spsw_div_mid_taps_slow { 5 } else { SPEED_SWITCH_DIV_SLOW_BIT };
        let slow_tap = self.timer.bit_for_tima as isize >= slow_bit;
        // A slow tap is latched at the slow point: gate it off for the rest so a
        // fall inside the window is not counted twice (c-sp spsw-tima-cgbBC).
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
        self.scheduler.clear(EventType::ApuFrameSeq);
        let phase = self.apu_div_phase();
        self.scheduler.schedule(phase, EventType::ApuFrameSeq);
        self.timer_check_edge(SPSW_DIV_RESET_RELOAD_LATE == 0);
        if self.serial.shifting {
            self.serial_div_write_edge(old_tdiv);
        }
    }

    pub fn timer_speed_switch_div_reset(&mut self) {
        if APU_SPSW_TAP_LAG_T != 0 && self.memory.current_speed == 0 {
            self.apu.spsw_fs_lag = !self.apu.spsw_fs_lag;
        }
        if SPEED_SWITCH_DIV_RESET_T_SLOW != SPEED_SWITCH_DIV_RESET_T {
            self.timer_speed_switch_div_reset_split();
        } else {
            if SPEED_SWITCH_DIV_RESET_T != 0 {
                self.timer_tick(SPEED_SWITCH_DIV_RESET_T);
            }
            self.timer_write(0xFF04, 0);
        }
    }
}
