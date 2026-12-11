//! Port of `src/dingbat/common/psg.nim`: the four channels' state and the
//! host-free state machines, shared by the GB and GBA cores.

use crate::common::scheduler::CycleCount;
use core::ops::{Deref, DerefMut};

pub const PSG_NO_STEP: CycleCount = CycleCount::MAX;

pub const PSG_OBS_CPU: u32 = u32::MAX;

pub const PSG_DUTY: [[u8; 8]; 4] = [
    [0u8, 0, 0, 0, 0, 0, 0, 1], // 12.5%
    [1u8, 0, 0, 0, 0, 0, 0, 1], // 25%
    [1u8, 0, 0, 0, 0, 1, 1, 1], // 50%
    [0u8, 1, 1, 1, 1, 1, 1, 0], // 75%
];

knob!(ENV_TRIGGER_LEAD_T: isize = 4);
knob!(SWEEP_TRIGGER_LEAD_T_DMG: isize = 4);
knob!(SWEEP_TRIGGER_LEAD_T_CGB: isize = 8);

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
    pub next_step: CycleCount,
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
    pub env_extra_tick: u8,
}
psg_inherit!(PsgEnvChannel => PsgChannel);

#[derive(Clone, Default, Debug)]
pub struct PsgSquare {
    pub base: PsgEnvChannel,
    pub wave_duty_position: isize,
    pub sample_bit: u8,
    pub last_step_at: CycleCount,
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
    pub sweep_enabled: bool,
    pub negate_used: bool,
    pub sweep_check_at: CycleCount,
    pub sweep_stop_at: CycleCount,
    pub sweep_load_at: CycleCount,
    pub sweep_load_value: u16,
    pub sweep_operand: u16,
    pub sweep_calc_n: u8,
    pub sweep_load_kind: u8,
    pub sweep_operand_valid: bool,
    pub sweep_frozen: u8,
    pub sweep_arrival_after: bool,
    pub sweep_arrived_at: CycleCount,
    pub sweep_armed: bool,
    pub s0_anchor: u8,
    pub s0_slow: bool,
    pub s0_after_shift: u8,
    pub kill_at: CycleCount,
}
psg_inherit!(PsgSweepSquare => PsgSquare);

#[derive(Clone, Default, Debug)]
pub struct PsgWave {
    pub base: PsgChannel,
    pub wave_ram: [u8; (2 * PSG_WAVE_BANK) as usize],
    pub wave_ram_position: u8,
    pub wave_fetched: bool,
    pub wave_ram_sample_buffer: u8,
    pub length_load: u8,
    pub volume_code: u8,
    pub volume_code_shift: u8,
    pub frequency: u16,
    pub wave_ram_dimension: bool,
    pub wave_ram_bank: u8,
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
    pub div_counter: u16,
    pub div_next: CycleCount,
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

pub fn ch4_steps_to_rise(counter: u16, shift: u8) -> u32 {
    let m = 1u32 << (shift as isize + 1);
    let t = 1u32 << (shift as isize);
    let c = (counter as u32) & (m - 1);
    ((t + m - c - 1) & (m - 1)) + 1
}

impl PsgNoise {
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
