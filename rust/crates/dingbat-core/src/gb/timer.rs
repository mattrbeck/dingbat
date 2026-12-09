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
        && (rom[0x014B] == 0x01
            || (rom[0x014B] == 0x33 && rom[0x0144] == 0x30 && rom[0x0145] == 0x31))
    {
        for i in 0x0134..=0x0143 {
            result = result + rom[i];
        }
    }
    result
}

// PORT: Nim overloads `skip_boot` on each component; this is the GbTimer one.
pub fn skip_boot_timer(gb: &mut Gb) {
    let native = gb.cgb_flag != cgbNone;
    gb.timer.tdiv = match gb.boot_model {
        bmDmg0 => 0x182Cu16,
        bmDmgABC | bmMgb => 0xABC8u16,
        bmSgb | bmSgb2 => {
            let mut bits: isize = 0;
            for i in 0x100..=0x14F {
                if i < gb.cartridge.rom.len() {
                    bits += count_set_bits(gb.cartridge.rom[i]);
                }
            }
            (0xD85C - 4 * (bits - 273)) as u16
        }
        bmCgb0 => 0x2880u16,
        bmAgb => 0x2678u16,
        bmCgbABCDE => {
            ((if native { 0x1E9C } else { 0x2678 }) + cgb_boot_header_t(&gb.cartridge.rom)) as u16
        }
    };
    if gb.boot_model == bmCgbABCDE {
        gb.apu.frame_sequencer_stage =
            (gb.apu.frame_sequencer_stage + gb.timer.tdiv as isize / 8192) & 7;
        gb.apu.first_half_of_length_period = (gb.apu.frame_sequencer_stage & 1) == 1;
    }
}

knob!(TAC_SELECT_LEAD_T: isize = 0);

knob!(SPEED_SWITCH_IRQ_LEAF_HOLD_T: isize = 8);

knob!(SPEED_SWITCH_LEAF_PPU: isize = 1);
pub const PPU_SIT_OUT: isize = 24;
knob!(SPEED_SWITCH_LEAF_PPU_IME1: isize = 1);

pub fn timer_reload_tima(gb: &mut Gb) {
    // PORT: dropped when defined(gb_phase_trace), defined(gb_ss_trace)
    if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0 {
        if !irq_clear_holds(&gb.interrupts, INT_TIMER, gb.scheduler.cycles) {
            gb.interrupts.timer_interrupt = true;
        }
    } else {
        gb.interrupts.timer_interrupt = true;
    }
    // PORT: dropped when defined(gb_io_trace)
    gb.timer.tima = gb.timer.tma;
}

pub fn timer_check_edge(gb: &mut Gb, on_write: bool) {
    let t = &mut gb.timer;
    let current_bit = t.enabled && ((t.tdiv & (1u16 << t.bit_for_tima)) != 0);
    if t.previous_bit && !current_bit {
        t.tima = t.tima + 1;
        if t.tima == 0 {
            if on_write {
                timer_reload_tima(gb);
            } else {
                gb.timer.countdown = 4;
                if TIMER_IRQ_RUN_LEAD != 0 {
                    gb.interrupts.timer_interrupt_early = true;
                }
            }
        }
    }
    gb.timer.previous_bit = current_bit;
}

#[inline]
pub fn apu_div_bit(gb: &mut Gb) -> isize {
    12 + gb.memory.current_speed as isize
}

pub fn timer_tick_slow(gb: &mut Gb, cycles: isize) {
    gb.wl_mark = gb.scheduler.cycles;
    let mut cycles = cycles;
    if SPEED_SWITCH_IRQ_LEAF_HOLD_T != 0 {
        if gb.timer.hold_t > 0 {
            let n = core::cmp::min(gb.timer.hold_t, cycles);
            gb.timer.hold_t -= n;
            cycles -= n;
            if SPEED_SWITCH_LEAF_PPU != 0 {
                if gb.timer.hold_t == 0 && gb.memory.ppu_mdot_shift == PPU_SIT_OUT {
                    gb.timer.hold_t = -1;
                }
            }
            if cycles == 0 {
                return;
            }
        } else if gb.timer.hold_t < 0 {
            gb.memory.ppu_mdot_shift = gb.memory.current_speed as isize;
            gb.timer.hold_t = 0;
        }
    }
    // PORT: dropped when defined(gb_phase_trace)
    for _ in 0..cycles {
        if gb.timer.countdown > -1 {
            gb.timer.countdown -= 1;
        }
        if gb.timer.countdown == 0 {
            timer_reload_tima(gb);
        }
        gb.timer.tdiv = gb.timer.tdiv + 1;
        timer_check_edge(gb, false);
        if gb.serial.shifting {
            serial_tick(gb);
        }
    }
}

#[inline]
pub fn timer_tick(gb: &mut Gb, cycles: isize) {
    const NO_HOLD: bool = SPEED_SWITCH_IRQ_LEAF_HOLD_T == 0;
    let t = &mut gb.timer;
    if t.countdown < 0 && (NO_HOLD || t.hold_t == 0) && !gb.serial.shifting {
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
    timer_tick_slow(gb, cycles);
}

#[inline]
pub fn apu_div_period(gb: &mut Gb) -> isize {
    2 << apu_div_bit(gb)
}

pub fn apu_div_phase(gb: &mut Gb) -> isize {
    let period = apu_div_period(gb);
    let mut result = period - (gb.timer.tdiv as isize & (period - 1));
    if APU_SPSW_TAP_LAG_T != 0 {
        if gb.apu.spsw_fs_lag && gb.memory.current_speed == 1 {
            result += APU_SPSW_TAP_LAG_T as isize;
        }
    }
    result
}

knob!(SPEED_SWITCH_DIV_RESET_T_SLOW: isize = 4);
knob!(SPEED_SWITCH_DIV_SLOW_BIT: isize = 9);
knob!(SPEED_SWITCH_DIV_RESET_T: isize = 8);

pub fn timer_read(t: &GbTimer, idx: isize) -> u8 {
    // PORT: dropped when defined(gb_div_read_trace)
    match idx {
        0xFF04 => (t.tdiv >> 8) as u8,
        0xFF05 => t.tima,
        0xFF06 => t.tma,
        0xFF07 => 0xF8u8 | (if t.enabled { 0b100u8 } else { 0u8 }) | t.clock_select,
        _ => 0xFFu8,
    }
}

pub fn timer_write(gb: &mut Gb, idx: isize, val: u8) {
    match idx {
        0xFF04 => {
            let apu_before = (gb.timer.tdiv >> apu_div_bit(gb)) & 1;
            let old_tdiv = gb.timer.tdiv;
            if gb.apu.env_late_pending {
                apu_env_late_run(&mut gb.apu);
            }
            gb.timer.tdiv = 0;
            if apu_before == 1 {
                tick_frame_sequencer(gb);
            }
            gb.scheduler.clear(etAPUFrameSeq);
            let phase = apu_div_phase(gb);
            gb.scheduler.schedule(phase, etAPUFrameSeq);
            timer_check_edge(gb, true);
            if gb.serial.shifting {
                serial_div_write_edge(gb, old_tdiv);
            }
        }
        0xFF05 => {
            if gb.timer.countdown != 0 {
                gb.timer.tima = val;
                if TIMER_IRQ_RUN_LEAD != 0 {
                    if gb.timer.countdown > 0 {
                        gb.interrupts.timer_interrupt_early = gb.interrupts.timer_interrupt;
                    }
                }
                gb.timer.countdown = -1;
            }
        }
        0xFF06 => {
            gb.timer.tma = val;
            if gb.timer.countdown == 0 {
                gb.timer.tima = gb.timer.tma;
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
                if bit != gb.timer.bit_for_tima {
                    let now = gb.timer.tdiv;
                    gb.timer.tdiv = now - TAC_SELECT_LEAD_T as u16;
                    gb.timer.enabled = (val & 0b100) != 0;
                    gb.timer.clock_select = select;
                    gb.timer.bit_for_tima = bit;
                    timer_check_edge(gb, true);
                    gb.timer.tdiv = now;
                    gb.timer.previous_bit = gb.timer.enabled && ((now & (1u16 << bit)) != 0);
                    return;
                }
            }
            gb.timer.enabled = (val & 0b100) != 0;
            gb.timer.clock_select = select;
            gb.timer.bit_for_tima = bit;
            timer_check_edge(gb, true);
        }
        _ => {}
    }
}

knob!(SPSW_DIV_RESET_RELOAD_LATE: isize = 1);

pub fn timer_speed_switch_div_reset_split(gb: &mut Gb) {
    timer_tick(gb, SPEED_SWITCH_DIV_RESET_T_SLOW);
    let apu_slow = ((gb.timer.tdiv >> apu_div_bit(gb)) & 1) == 1;
    let tima_slow =
        gb.timer.enabled && ((gb.timer.tdiv & (1u16 << gb.timer.bit_for_tima)) != 0);
    let slow_bit = if gb.quirks.spsw_div_mid_taps_slow { 5 } else { SPEED_SWITCH_DIV_SLOW_BIT };
    let slow_tap = gb.timer.bit_for_tima >= slow_bit;
    let was_enabled = gb.timer.enabled;
    if slow_tap {
        gb.timer.enabled = false;
        gb.timer.previous_bit = false;
    }
    timer_tick(gb, SPEED_SWITCH_DIV_RESET_T - SPEED_SWITCH_DIV_RESET_T_SLOW);
    if slow_tap {
        gb.timer.enabled = was_enabled;
        gb.timer.previous_bit = tima_slow;
    }
    let old_tdiv = gb.timer.tdiv;
    gb.timer.tdiv = 0;
    if apu_slow {
        tick_frame_sequencer(gb);
    }
    gb.scheduler.clear(etAPUFrameSeq);
    let phase = apu_div_phase(gb);
    gb.scheduler.schedule(phase, etAPUFrameSeq);
    timer_check_edge(gb, SPSW_DIV_RESET_RELOAD_LATE == 0);
    if gb.serial.shifting {
        serial_div_write_edge(gb, old_tdiv);
    }
}

pub fn timer_speed_switch_div_reset(gb: &mut Gb) {
    if APU_SPSW_TAP_LAG_T != 0 {
        if gb.memory.current_speed == 0 {
            gb.apu.spsw_fs_lag = !gb.apu.spsw_fs_lag;
        }
    }
    if SPEED_SWITCH_DIV_RESET_T_SLOW != SPEED_SWITCH_DIV_RESET_T {
        timer_speed_switch_div_reset_split(gb);
    } else {
        if SPEED_SWITCH_DIV_RESET_T != 0 {
            timer_tick(gb, SPEED_SWITCH_DIV_RESET_T);
        }
        // PORT: dropped when defined(gb_ss_trace)
        timer_write(gb, 0xFF04, 0);
    }
}
