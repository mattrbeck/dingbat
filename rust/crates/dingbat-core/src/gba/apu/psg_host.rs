//! Port of `src/dingbat/gba/apu/psg_host.nim`: the GBA side of the shared PSG
//! (its hooks, the register layout, the AGB-measured master-on and shift-0
//! laws) and the GBA's centred output stage.

use crate::gba::*;

// PORT: `type PsgHost = GBA`, `const PSG_AGB = true` and the hook templates
// are `impl PsgHost for Gba` below.
impl PsgHost for Gba {
    const PSG_AGB: bool = true;
    type Apu = APU;

    #[inline(always)]
    fn psg_apu(&mut self) -> &mut APU {
        &mut self.apu
    }
    #[inline(always)]
    fn psg_now(&mut self) -> CycleCount {
        self.scheduler.cycles
    }
    #[inline(always)]
    fn psg_shl(&mut self) -> u8 {
        2
    }
    #[inline(always)]
    fn psg_length_half(&mut self) -> bool {
        self.length_half()
    }
    #[inline(always)]
    fn psg_cgb(&mut self) -> bool {
        true
    }
    #[inline(always)]
    fn psg_q_length_any(&mut self) -> bool {
        false
    }
    #[inline(always)]
    fn psg_q_length_defer(&mut self) -> bool {
        false
    }
    #[inline(always)]
    fn psg_q_reload_halftick(&mut self) -> bool {
        false
    }
    #[inline(always)]
    fn psg_tick(&mut self) -> CycleCount {
        16 as CycleCount
    }
    #[inline(always)]
    fn psg_edge(&mut self) -> CycleCount {
        psg_edge(self)
    }
    #[inline(always)]
    fn psg_trigger_deadline(&mut self, period: CycleCount, extra_ticks: isize) -> CycleCount {
        psg_trigger_deadline(self, period, extra_ticks)
    }
    #[inline(always)]
    fn psg_noise_phase(&mut self) -> CycleCount {
        self.apu.channel1.s0_anchor as CycleCount
    }
    #[inline(always)]
    fn psg_fs_next_edge_in(&mut self) -> isize {
        psg_fs_next_edge_in(self)
    }
    #[inline(always)]
    fn psg_fs_next_stage(&mut self) -> isize {
        psg_fs_next_stage(self)
    }
    #[inline(always)]
    fn ch1_s0_kill_at(&mut self, t: CycleCount, slow: bool, anchor: u8, after: u8) -> CycleCount {
        ch1_s0_kill_at(t, slow, anchor, after)
    }
}

impl PsgApu for APU {
    #[inline(always)]
    fn psg_ch1(&mut self) -> &mut PsgSweepSquare {
        &mut self.channel1
    }
    #[inline(always)]
    fn psg_ch2(&mut self) -> &mut PsgSquare {
        &mut self.channel2
    }
    #[inline(always)]
    fn psg_ch3(&mut self) -> &mut PsgWave {
        &mut self.channel3
    }
    #[inline(always)]
    fn psg_ch4(&mut self) -> &mut PsgNoise {
        &mut self.channel4
    }
    #[inline(always)]
    fn psg_frame_sequencer_stage(&mut self) -> &mut isize {
        &mut self.frame_sequencer_stage
    }
    #[inline(always)]
    fn psg_first_half_of_length_period(&mut self) -> &mut bool {
        &mut self.first_half_of_length_period
    }
}

pub const GBA_NO_STEP: CycleCount = PSG_NO_STEP;
pub const GBA_OBS_CPU: u32 = PSG_OBS_CPU;

// PORT: dropped when defined(psgverify) (comment only in the Nim).

knob!(PSG_POWER_ON_WINDOW: isize = 8);

impl Gba {
    #[inline]
    pub fn length_half(&mut self) -> bool {
        self.apu.first_half_of_length_period
            || (self.apu.power_on_at != GBA_NO_STEP
                && self.scheduler.cycles - self.apu.power_on_at < PSG_POWER_ON_WINDOW as CycleCount)
    }
}

pub const PSG_SEQ_GRID: isize = 4;
pub const PSG_S0_APU_PHASE: u32 = 2u32;

knob!(PSG_S0_AFTER_SHIFT: bool = true);

pub fn ch1_s0_kill_at(t: CycleCount, slow: bool, anchor: u8, after: u8) -> CycleCount {
    if !slow && after != 0 && PSG_S0_AFTER_SHIFT {
        let mut u = ((t - anchor as CycleCount) as u32) & 15;
        if after == 2 {
            u = (u + 10) & 15;
        }
        if u == 12 || u == 13 {
            return GBA_NO_STEP;
        }
        if u >= 14 {
            return t + (26 - u as isize) as CycleCount;
        }
        if u <= 1 {
            return t + (10 - u as isize) as CycleCount;
        }
        if u >= 9 {
            return t + (14 - u as isize) as CycleCount;
        }
        return t + 1;
    }
    let mut result: CycleCount;
    if !slow {
        result = t + 3;
        result += ((PSG_S0_APU_PHASE + 4 - ((result & 3) as u32)) & 3) as CycleCount;
    } else {
        let into = ((t + 1 - anchor as CycleCount) as u32) & 7; // 0 = on a 2 MHz edge
        if into == 0 {
            return GBA_NO_STEP;
        }
        let taken = t + (8 - into) as CycleCount;
        result = taken + (if (((taken - anchor as CycleCount) as u32) & 15) == 15 { 5 } else { 1 });
    }
    result
}

pub fn psg_edge(gba: &mut Gba) -> CycleCount {
    let now = gba.scheduler.cycles;
    let past = (now + 16 - gba.apu.channel1.s0_anchor as CycleCount) & 15;
    if past == 0 { now } else { now + (16 - past) }
}

pub fn psg_trigger_deadline(gba: &mut Gba, period: CycleCount, extra_ticks: isize) -> CycleCount {
    psg_edge(gba) + period + (extra_ticks as CycleCount) * gba.psg_tick()
}

pub const PSG_SEQ_SKIP: isize = 8;
pub const PSG_SEQ_FIRST: isize = 9;

pub fn psg_fs_next_edge_in(gba: &mut Gba) -> isize {
    (gba.scheduler.pending_at(etAPUFrameSeq) - gba.scheduler.cycles) as isize
}

pub fn psg_fs_next_stage(gba: &mut Gba) -> isize {
    let s = gba.apu.frame_sequencer_stage;
    if s >= PSG_SEQ_SKIP { 0 } else { s }
}

impl Gba {
    // PORT: Nim `ch1_settle(ch: Channel1; gba: GBA)`; every caller passes
    // `apu.channel1`, so the channel is reached through the machine.
    #[inline]
    pub fn ch1_settle(&mut self) {
        if self.apu.channel1.kill_at <= self.scheduler.cycles {
            self.apu.channel1.kill_at = GBA_NO_STEP;
            self.apu.channel1.enabled = false;
        }
    }
}

// ---- The register block ----

pub const RANGE_CH1_LOW: u32 = 0x60u32;
pub const RANGE_CH1_HIGH: u32 = 0x67u32;
pub const RANGE_CH2_LOW: u32 = 0x68u32;
pub const RANGE_CH2_HIGH: u32 = 0x6Fu32;
pub const RANGE_CH3_LOW: u32 = 0x70u32;
pub const RANGE_CH3_HIGH: u32 = 0x77u32;
pub const RANGE_CH4_LOW: u32 = 0x78u32;
pub const RANGE_CH4_HIGH: u32 = 0x7Fu32;
pub const WAVE_RAM_LOW: u32 = 0x90u32;
pub const WAVE_RAM_HIGH: u32 = 0x9Fu32;

// PORT: Nim `array[0x60 .. 0x7F, int8]`; index with `(address - 0x60)`.
pub const GBA_PSG_NR: [i8; 0x7F - 0x60 + 1] = {
    let mut t = [0i8; 0x7F - 0x60 + 1];
    let mut i = 0x60;
    while i <= 0x7F {
        t[i - 0x60] = -1;
        i += 1;
    }
    t[0x60 - 0x60] = NR10 as i8;
    t[0x62 - 0x60] = NR11 as i8;
    t[0x63 - 0x60] = NR12 as i8;
    t[0x64 - 0x60] = NR13 as i8;
    t[0x65 - 0x60] = NR14 as i8;
    t[0x68 - 0x60] = NR21 as i8;
    t[0x69 - 0x60] = NR22 as i8;
    t[0x6C - 0x60] = NR23 as i8;
    t[0x6D - 0x60] = NR24 as i8;
    t[0x70 - 0x60] = NR30 as i8;
    t[0x72 - 0x60] = NR31 as i8;
    t[0x73 - 0x60] = NR32 as i8;
    t[0x74 - 0x60] = NR33 as i8;
    t[0x75 - 0x60] = NR34 as i8;
    t[0x78 - 0x60] = NR41 as i8;
    t[0x79 - 0x60] = NR42 as i8;
    t[0x7C - 0x60] = NR43 as i8;
    t[0x7D - 0x60] = NR44 as i8;
    t
};

#[inline]
pub fn psg_in_range(address: u32) -> bool {
    address >= RANGE_CH1_LOW && address <= RANGE_CH4_HIGH
}
#[inline]
pub fn ch1_in_range(address: u32) -> bool {
    address >= RANGE_CH1_LOW && address <= RANGE_CH1_HIGH
}
#[inline]
pub fn ch2_in_range(address: u32) -> bool {
    address >= RANGE_CH2_LOW && address <= RANGE_CH2_HIGH
}
#[inline]
pub fn ch3_in_range(address: u32) -> bool {
    (address >= RANGE_CH3_LOW && address <= RANGE_CH3_HIGH) || (address >= WAVE_RAM_LOW && address <= WAVE_RAM_HIGH)
}
#[inline]
pub fn ch4_in_range(address: u32) -> bool {
    address >= RANGE_CH4_LOW && address <= RANGE_CH4_HIGH
}

// ---- The output stage ----

impl PsgSquare {
    pub fn sq_get_amplitude(&self) -> i16 {
        if self.enabled && self.dac_enabled {
            ((self.sample_bit as i16) * 16 - 8) * (self.current_volume as i16)
        } else {
            0i16
        }
    }
}

impl PsgWave {
    pub fn ch3_get_amplitude(&self) -> i16 {
        if !(self.enabled && self.dac_enabled) {
            return 0i16;
        }
        let nibble = if (self.wave_ram_position & 1) == 0 {
            self.wave_ram_sample_buffer >> 4
        } else {
            self.wave_ram_sample_buffer & 0x0F
        };
        let full = (nibble as isize - 8) * 16;
        let quarter = full / 4;
        if self.volume_force {
            return (full - quarter) as i16;
        }
        match self.volume_code {
            0u8 => 0i16,
            1u8 => full as i16,
            2u8 => (quarter * 2) as i16,
            _ => quarter as i16,
        }
    }
}

impl PsgNoise {
    pub fn ch4_get_amplitude(&self) -> i16 {
        if self.enabled && self.dac_enabled {
            (((!self.lfsr & 1) as i16) * 16 - 8) * (self.current_volume as i16)
        } else {
            0i16
        }
    }
}
