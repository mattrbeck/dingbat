//! Port of `src/dingbat/common/psg.nim`: the four channels' state and the
//! host-free state machines, shared by the GB and GBA cores. The GBA carries
//! the CGB's sound hardware (GBATEK maps 0x4000060-0x4000081 onto NR10-NR52),
//! so both run the same channels. The channel structs carry the union of both
//! cores' fields; a field only one core uses says so.

use crate::common::scheduler::CycleCount;
use core::ops::{Deref, DerefMut};

/// "No pending waveform step": every catch-up guard is `next_step > now`, so
/// this parks a channel without a second flag.
pub const PSG_NO_STEP: CycleCount = CycleCount::MAX;

/// Observer period meaning "a CPU access": the host has dispatched every event
/// due at or before this cycle, so a step landing on it has happened.
pub const PSG_OBS_CPU: u32 = u32::MAX;

pub const PSG_DUTY: [[u8; 8]; 4] = [
    [0u8, 0, 0, 0, 0, 0, 0, 1], // 12.5%
    [1u8, 0, 0, 0, 0, 0, 0, 1], // 25%
    [1u8, 0, 0, 0, 0, 1, 1, 1], // 50%
    [0u8, 1, 1, 1, 1, 1, 1, 0], // 75%
];

// GB: a trigger within this many scheduler cycles before the sequencer's step
// 6 finds step 7 next already and gets its extra envelope clock: the write
// lands in the M-cycle whose end is the DIV-APU edge (the same M-cycle as
// gb/apu.rs APU_POWERON_TAP_LEAD and the DMG sweep lead). gambatte
// sound/ch2_init_reset_env_counter_timing_*: a period-1 note triggered 8
// cycles before step 6 steps at the next step 7, one 4 before at the one
// after; 4..7 pass. Single speed only. 0 leaves Pan Docs' rule alone.
knob!(ENV_TRIGGER_LEAD_T: isize = 4);
// GB: a trigger within this many scheduler cycles before a sweep clock (steps
// 2, 6) misses it (0 = none); CPU cycles, so the same M-cycles at double speed.
// DMG 4: 8 before takes it, 4 before misses (gambatte
// sound/ch1_init_reset_sweep_counter_timing_* [dmg], DocBoy dmg/apu
// ch1_period_sweep_change_period_nr14_during_recalc_delay1428*).
knob!(SWEEP_TRIGGER_LEAD_T_DMG: isize = 4);
// CGB 8: 12 before takes it, 8 before misses, two M-cycles at either speed
// (gambatte `_7`..`_12` [cgb], SameSuite channel_1_sweep_restart_2, DocBoy
// cgb/double_speed/apu/ch1 `..._during_recalc_*delay1224*`). DocBoy's
// single-speed CGB `..._delay14284` pair wants 4 and fails: its step0_ member
// is SameSuite's sequence at the same phase, before step 6 instead of 2
// (docs/dev/gb-failure-triage.md I2).
knob!(SWEEP_TRIGGER_LEAD_T_CGB: isize = 8);

/// Bytes in one wave RAM bank. The GB has one; the GBA two (SOUND3CNT_L).
pub const PSG_WAVE_BANK: isize = 16;

// Nim's `ref object of` inheritance: a `base` field plus Deref/DerefMut.
macro_rules! psg_inherit {
    ($t:ty => $b:ty) => {
        impl Deref for $t {
            type Target = $b;
            #[inline(always)]
            fn deref(&self) -> &$b {
                &self.base
            }
        }
        impl DerefMut for $t {
            #[inline(always)]
            fn deref_mut(&mut self) -> &mut $b {
                &mut self.base
            }
        }
    };
}

#[derive(Clone, Default, Debug)]
pub struct PsgChannel {
    pub enabled: bool,
    pub dac_enabled: bool,
    pub length_counter: isize,
    pub length_enable: bool,
    /// Scheduler cycle of the next waveform step, or PSG_NO_STEP; the waveform
    /// advances in closed form when observed. Saved as an APU-channel
    /// scheduler event, not as a field.
    pub next_step: CycleCount,
    /// GBA: the delay the pending step was armed with, for the tie-break
    /// psg_steps_due reproduces. In the GBA state's in-flight section.
    pub arm_delay: u32,
}

#[derive(Clone, Default, Debug)]
pub struct PsgEnvChannel {
    pub base: PsgChannel,
    pub starting_volume: u8,
    pub envelope_add_mode: bool,
    pub period: u8,
    pub volume_envelope_timer: u8,
    pub current_volume: u8,
    pub vol_env_is_updating: bool,
    /// An NRx2 write taking the period from zero to non-zero ticks the envelope
    /// once more at a later DIV-APU step: steps until it lands, 0 for none. The
    /// GBA arms 1 and fires at the next odd stage; the GB arms 1 or 2 by the
    /// tap bit's level (psg_write_nrx2). Saved: a 512 Hz step can span a frame
    /// edge.
    pub env_extra_tick: u8,
}
psg_inherit!(PsgEnvChannel => PsgChannel);

#[derive(Clone, Default, Debug)]
pub struct PsgSquare {
    pub base: PsgEnvChannel,
    pub wave_duty_position: isize,
    /// GB: the duty output latched once per step, so a mid-sample NR11 duty
    /// change is heard from the next step (SameSuite channel_1_duty_delay) and
    /// a trigger keeps the previous sample through the startup delay
    /// (channel_1_duty, _align).
    pub sample_bit: u8,
    /// GB: the most recent duty step, PSG_NO_STEP since a trigger; tells a
    /// reload on this cycle from a start delay one period away
    /// (sq_reload_is_now). Not saved: the next step rewrites it.
    pub last_step_at: CycleCount,
    /// GB: the 1 MHz edge the last trigger loads the frequency timer on
    /// (pickup edge plus start-up ticks); only sq_starting reads it.
    pub start_at: CycleCount,
    pub duty: u8,
    pub length_load: u8,
    pub frequency: u16,
}
psg_inherit!(PsgSquare => PsgEnvChannel);

#[derive(Clone, Default, Debug)]
pub struct PsgSweepSquare {
    pub base: PsgSquare,
    pub sweep_period: u8,
    pub negate: bool,
    pub shift: u8,
    pub sweep_timer: u8,
    pub frequency_shadow: u16,
    /// The trigger's enabled flag (Pan Docs). GBA only: the GB's clocks run on
    /// the pace as it stands (sweep_step).
    pub sweep_enabled: bool,
    pub negate_used: bool,
    // GB, psg_channels.rs "Channel 1's sweep unit": the calculation in flight's
    // end, a clock's own overflow check, and the unit's next load (what kind:
    // sweep_load_kind), each a cycle or PSG_NO_STEP; saved as distances from
    // the payload's scheduler clock.
    pub sweep_check_at: CycleCount,
    pub sweep_stop_at: CycleCount,
    pub sweep_load_at: CycleCount,
    /// GB: the value the calculation in flight shifts.
    pub sweep_load_value: u16,
    /// GB: the adder's shifted operand as the last calculation left it (added
    /// or subtracted live, by NR10's direction).
    pub sweep_operand: u16,
    /// GB: the step the calculation in flight latched.
    pub sweep_calc_n: u8,
    pub sweep_load_kind: u8,
    /// GB: the operand is a calculation's result since the last trigger.
    pub sweep_operand_valid: bool,
    /// GB: a calculation NR10's step 0 holds frozen: its ticks left, plus 1.
    pub sweep_frozen: u8,
    /// GB: a trigger written while a clock's write-back is still on its way to
    /// NR13/NR14 (SWEEP_LOAD_REASSERT) arrives after it.
    pub sweep_arrival_after: bool,
    /// GB: the tick the last trigger reached the unit on; only
    /// ch1_sweep_arrive reads it, two ticks on.
    pub sweep_arrived_at: CycleCount,
    /// GBA: the AGB's shift-0 trigger check is armed. Saved in bit 15 of
    /// frequency_shadow's field; the format has no bit of its own.
    pub sweep_armed: bool,
    /// GBA: scheduler.cycles mod 32 of the 4 MHz edge a master-on restarted
    /// the PSG's dividers on (ch1_s0_kill_at, psg_edge, psg_noise_phase).
    pub s0_anchor: u8,
    /// GBA: the shift-0 check's slow timing (ch1_s0_kill_at). Saved in bit 7
    /// of sweep_period's byte.
    pub s0_slow: bool,
    /// GBA: the shift-0 check's timing after a trigger with a non-zero shift:
    /// 0 none since the master-on, 1 that trigger fell at 16-cycle phase 6..1
    /// from s0_anchor, 2 at 2..5. Saved in bits 5-6 of s0_anchor's byte.
    pub s0_after_shift: u8,
    /// GBA: cycle a failed shift-0 trigger check stops the channel, or
    /// PSG_NO_STEP (at most 13 cycles ahead). Saved as a distance in bits
    /// 11..14 of frequency_shadow's field.
    pub kill_at: CycleCount,
}
psg_inherit!(PsgSweepSquare => PsgSquare);

#[derive(Clone, Default, Debug)]
pub struct PsgWave {
    pub base: PsgChannel,
    pub wave_ram: [u8; (2 * PSG_WAVE_BANK) as usize],
    pub wave_ram_position: u8,
    /// GB: CH3 has fetched a byte since its last trigger: a trigger reloads the
    /// timer with period + 6 (Pan Docs), so until then there is no byte for a
    /// DMG wave RAM access to land on (ch3_wave_open).
    pub wave_fetched: bool,
    /// The byte last fetched; the DAC plays the nibble the position selects.
    pub wave_ram_sample_buffer: u8,
    pub length_load: u8,
    pub volume_code: u8,
    pub volume_code_shift: u8,
    pub frequency: u16,
    pub wave_ram_dimension: bool,
    pub wave_ram_bank: u8,
    /// GBA: the bank being played. Starts as wave_ram_bank and in 64-sample
    /// mode flips at each pointer wrap, which SOUND3CNT_L does not show (AGB
    /// SP, tests/roms/payloads/wavedly.s: bit 6 reads back as written while
    /// CH3 plays).
    pub wave_play_bank: u8,
    pub volume_force: bool,
}
psg_inherit!(PsgWave => PsgChannel);

#[derive(Clone, Default, Debug)]
pub struct PsgNoise {
    pub base: PsgEnvChannel,
    pub lfsr: u16,
    pub length_load: u8,
    pub clock_shift: u8,
    pub width_mode: u8,
    pub divisor_code: u8,
    /// The noise timer's two counters: `div_counter` free-runs off the divisor
    /// stage and `clock_shift` picks the bit that clocks the LFSR; `div_next`
    /// is the stage's next increment. NR43 selects a new view of both without
    /// restarting either. An older state without them re-derives them
    /// (ch4_resync_divisor).
    pub div_counter: u16,
    pub div_next: CycleCount,
    /// GB: the 1 MHz edge of the last trigger that restarted the divisor stage;
    /// ch4_restart_edge reads it within two ticks, ch4_held_start_pulse within
    /// four.
    pub restart_edge: CycleCount,
}
psg_inherit!(PsgNoise => PsgEnvChannel);

impl PsgChannel {
    /// A channel with nothing scheduled.
    fn idle() -> Self {
        PsgChannel { next_step: PSG_NO_STEP, ..Default::default() }
    }
}

impl PsgEnvChannel {
    fn idle() -> Self {
        PsgEnvChannel { base: PsgChannel::idle(), ..Default::default() }
    }
}

impl PsgSweepSquare {
    pub fn new() -> Self {
        PsgSweepSquare {
            base: PsgSquare::new(),
            sweep_check_at: PSG_NO_STEP,
            sweep_stop_at: PSG_NO_STEP,
            sweep_load_at: PSG_NO_STEP,
            sweep_arrived_at: PSG_NO_STEP,
            sweep_armed: true,
            kill_at: PSG_NO_STEP,
            ..Default::default()
        }
    }
}

impl PsgSquare {
    pub fn new() -> Self {
        PsgSquare {
            base: PsgEnvChannel::idle(),
            last_step_at: PSG_NO_STEP,
            start_at: PSG_NO_STEP,
            ..Default::default()
        }
    }
}

impl PsgWave {
    /// `banks` 32-nibble wave banks (1 on the GB, 2 on the GBA), filled 00/FF.
    pub fn new(banks: usize) -> Self {
        let mut r = PsgWave { base: PsgChannel::idle(), ..Default::default() };
        for (i, b) in r.wave_ram[..banks * PSG_WAVE_BANK as usize].iter_mut().enumerate() {
            *b = if i & 1 == 0 { 0x00 } else { 0xFF };
        }
        r
    }
}

impl PsgNoise {
    pub fn new() -> Self {
        PsgNoise { base: PsgEnvChannel::idle(), div_next: PSG_NO_STEP, restart_edge: PSG_NO_STEP, ..Default::default() }
    }
}

// ---- Host-free state machines ----

impl PsgChannel {
    pub fn length_step(&mut self) {
        if self.length_enable && self.length_counter > 0 {
            self.length_counter -= 1;
            if self.length_counter == 0 {
                self.enabled = false;
            }
        }
    }
}

impl PsgEnvChannel {
    pub fn volume_step(&mut self) {
        if self.period != 0 {
            if self.volume_envelope_timer > 0 {
                self.volume_envelope_timer -= 1;
            }
            if self.volume_envelope_timer == 0 {
                self.volume_envelope_timer = self.period;
                if (self.current_volume < 0xF && self.envelope_add_mode)
                    || (self.current_volume > 0 && !self.envelope_add_mode)
                {
                    if self.envelope_add_mode {
                        self.current_volume += 1;
                    } else {
                        self.current_volume -= 1;
                    }
                } else {
                    self.vol_env_is_updating = false;
                }
            }
        }
    }

    pub fn init_volume_envelope(&mut self, extra: isize) {
        self.volume_envelope_timer = if self.period != 0 { self.period + extra as u8 } else { self.period };
        self.current_volume = self.starting_volume;
        self.vol_env_is_updating = true;
    }

    pub fn read_nrx2(&self) -> u8 {
        (self.starting_volume << 4) | (if self.envelope_add_mode { 0x08u8 } else { 0u8 }) | self.period
    }
}

impl PsgNoise {
    /// 15-bit LFSR: the XOR of the low two bits feeds bit 14, and bit 6 as well
    /// in 7-bit width mode.
    #[inline]
    pub fn psg_lfsr_shift(&mut self) {
        let new_bit = (self.lfsr & 0b01u16) ^ ((self.lfsr & 0b10u16) >> 1);
        self.lfsr >>= 1;
        self.lfsr |= new_bit << 14;
        if self.width_mode != 0 {
            self.lfsr &= !(1u16 << 6);
            self.lfsr |= new_bit << 6;
        }
    }
}

/// Increments until bit `shift` of `counter` rises; 1 .. 2^(shift+1), so a
/// counter sitting on the edge waits a full period.
pub fn ch4_steps_to_rise(counter: u16, shift: u8) -> u32 {
    let m = 1u32 << (shift as isize + 1);
    let t = 1u32 << (shift as isize);
    let c = (counter as u32) & (m - 1);
    ((t + m - c - 1) & (m - 1)) + 1
}

impl PsgNoise {
    /// Rebuilds the two stages from `next_step` after loading a state that did
    /// not carry them (GB payload rev < 6, GBA rev < 10): counter one increment
    /// short of the rising edge, that increment due on the deadline. Only an
    /// NR43 write in the first period after the load could tell.
    pub fn ch4_resync_divisor(&mut self) {
        if self.next_step == PSG_NO_STEP {
            self.div_next = PSG_NO_STEP;
            self.div_counter = 0;
            return;
        }
        self.div_counter = (1u16 << (self.clock_shift as isize)) - 1;
        self.div_next = self.next_step;
    }
}

// ---- Register numbering ----
// By NR offset from NR10 (GB: address - 0xFF10), so the GB's packed block and
// the GBA's spread one share one write path.

pub const NR10: isize = 0x00;
pub const NR11: isize = 0x01;
pub const NR12: isize = 0x02;
pub const NR13: isize = 0x03;
pub const NR14: isize = 0x04;
pub const NR21: isize = 0x06;
pub const NR22: isize = 0x07;
pub const NR23: isize = 0x08;
pub const NR24: isize = 0x09;
pub const NR30: isize = 0x0A;
pub const NR31: isize = 0x0B;
pub const NR32: isize = 0x0C;
pub const NR33: isize = 0x0D;
pub const NR34: isize = 0x0E;
pub const NR41: isize = 0x10;
pub const NR42: isize = 0x11;
pub const NR43: isize = 0x12;
pub const NR44: isize = 0x13;
