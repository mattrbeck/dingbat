//! Port of `src/dingbat/gba/apu/psg_host.nim`: the GBA side of the shared PSG
//! (its hooks, the register layout, the AGB-measured master-on and shift-0
//! laws) and the GBA's centred output stage.

use crate::gba::*;

// `type PsgHost = GBA`, `const PSG_AGB = true` and the hook templates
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
    // The GB's absolute rates on a 4x faster clock: GBATEK gives channel 3 as
    // 2097152/(2048-n) Hz on both machines.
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
    // One 1 MHz APU tick: 4 cycles of the GB's clock, 16 of the GBA's.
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
    // Channel 4's 512 kHz divisor grid restarts with the other dividers at a
    // master-on (s0_anchor, mod 32), as GbApu.noise_phase at the GB's APU
    // power-on. Its phase is assumed, as psg_edge's.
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

// Cycles after a SOUNDCNT_X master-on in which an NRx4 length enable is
// clocked as in a length period's first half whatever the sequencer says. AGB
// SP: payloads/fsfirst.s triggers ch2 with counter 1 four cycles after
// master-on and at every 512 Hz phase the extra clock takes it to 0 (the
// trigger reloads 63); payloads/fsgap.s at 8..39 cycles after follows the
// 512 Hz tap in every cell. So 4 < window <= 8.
knob!(PSG_POWER_ON_WINDOW: isize = 8);

impl Gba {
    #[inline]
    pub fn length_half(&self) -> bool {
        self.apu.first_half_of_length_period
            || (self.apu.power_on_at != GBA_NO_STEP
                && self.scheduler.cycles - self.apu.power_on_at < PSG_POWER_ON_WINDOW as CycleCount)
    }
}

// After a master-on the 512 Hz edges fall this far past the restarted
// dividers' 16-cycle grid (s0_anchor). AGB SP, payloads/s0time.s's
// step-synced half: 4 is a single peak (127 of 160 cells).
pub const PSG_SEQ_GRID: isize = 4;
// scheduler.cycles mod 4 of the PSG's 4 MHz edges: the system clock over four,
// free-running, so fixed against the video frame (a multiple of 16 cycles).
pub const PSG_S0_APU_PHASE: u32 = 2u32;

// The shift-0 check after a trigger with a non-zero shift on its own measured
// timing (ch1_s0_kill_at's third case); off, the fast timing.
knob!(PSG_S0_AFTER_SHIFT: bool = true);

/// When a trigger written at cycle t that failed the shift-0 check stops the
/// channel, or GBA_NO_STEP when the check never sees it. AGB SP, SOUNDCNT_X
/// read 3 cycles apart after the trigger at 16 phases:
/// - slow (s0_slow: no sweep calculation since a master-on and no 512 Hz step
///   while the CPU was halted, tick_frame_sequencer): taken on the next edge of
///   the 2 MHz divider the master-on restarted on 4 MHz edge `anchor` (mod 16),
///   a write ON that edge is missed and the note lives; the stop comes on the
///   next of two edges 4 cycles apart in each 16 of the 1 MHz divider, 2 to 12
///   cycles after the write. payloads/s0trig.s, s0time.s, s0long.s; s0write.s's
///   SOUNDCNT_X / _H / _L writes leave it slow.
/// - otherwise (s0trig.s bit 14, a halt spanning a step): the first 4 MHz edge
///   at least 3 cycles after the write.
/// - after a trigger with a non-zero shift (s0_after_shift, not slow): by the
///   write's 16-cycle phase u from `anchor`, moved by 10 when that earlier
///   trigger fell at phase 2..5. u = 2..8: stopped before the first read 2
///   cycles on; 9..11: on cycle 14; 12, 13: missed; 14..1: on cycle 26.
///   payloads/stphase{,2,3,4}.s and dbsuite sweeptrig.s, every cell
///   single-valued; the earlier trigger's phase is known only for f = 1400 (an
///   overflow at the trigger).
/// All three are fits to those cells, not a derived circuit.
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

/// The first 1 MHz edge at or after now. A master-on restarts the dividers on
/// 4 MHz edge `s0_anchor` (mod 16), as GbApu.tick_phase restarts at the GB's
/// APU power-on. Where in the 16 cycles they fall is assumed: nothing the CPU
/// reads on the GBA shows a trigger's start-up.
pub fn psg_edge(gba: &mut Gba) -> CycleCount {
    let now = gba.scheduler.cycles;
    let past = (now + 16 - gba.apu.channel1.s0_anchor as CycleCount) & 15;
    if past == 0 { now } else { now + (16 - past) }
}

/// A square channel's first duty step: the next 1 MHz edge, then a period plus
/// the start-up delay, 2 ticks from off, 1 on a restart (gb_trigger_deadline
/// without CGB double speed's snaps).
pub fn psg_trigger_deadline(gba: &mut Gba, period: CycleCount, extra_ticks: isize) -> CycleCount {
    psg_edge(gba) + period + (extra_ticks as CycleCount) * gba.psg_tick()
}

// frame_sequencer_stage while a master-on's skipped 512 Hz edge is pending
// (the DMG power-on rule, GbApu.div_skip): that edge makes no step.
pub const PSG_SEQ_SKIP: isize = 8;
// frame_sequencer_stage after a master-on with no edge to skip.
pub const PSG_SEQ_FIRST: isize = 9;

pub fn psg_fs_next_edge_in(gba: &mut Gba) -> isize {
    (gba.scheduler.pending_at(EventType::ApuFrameSeq) - gba.scheduler.cycles) as isize
}

pub fn psg_fs_next_stage(gba: &mut Gba) -> isize {
    let s = gba.apu.frame_sequencer_stage;
    if s >= PSG_SEQ_SKIP { 0 } else { s }
}

impl Gba {
    // Nim `ch1_settle(ch: Channel1; gba: GBA)`; every caller passes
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

// SOUND1CNT_L .. SOUND4CNT_H byte to NR number (GBATEK "Sound Channel 1..4"),
// -1 for an unused byte. Index with `(address - 0x60)`.
#[allow(clippy::eq_op)] // rows written as `address - 0x60`, the first included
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
    (RANGE_CH1_LOW..=RANGE_CH4_HIGH).contains(&address)
}
#[inline]
pub fn ch1_in_range(address: u32) -> bool {
    (RANGE_CH1_LOW..=RANGE_CH1_HIGH).contains(&address)
}
#[inline]
pub fn ch2_in_range(address: u32) -> bool {
    (RANGE_CH2_LOW..=RANGE_CH2_HIGH).contains(&address)
}
#[inline]
pub fn ch3_in_range(address: u32) -> bool {
    (RANGE_CH3_LOW..=RANGE_CH3_HIGH).contains(&address) || (WAVE_RAM_LOW..=WAVE_RAM_HIGH).contains(&address)
}
#[inline]
pub fn ch4_in_range(address: u32) -> bool {
    (RANGE_CH4_LOW..=RANGE_CH4_HIGH).contains(&address)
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
    /// SOUND3CNT_H bits 13-14 select mute / 100% / 50% / 25% and bit 15
    /// overrides them with 75% (GBATEK); full scale +-128 divides exactly.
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
