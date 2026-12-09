//! Port of `src/dingbat/gb/apu/psg_host.nim`: the GB side of the shared PSG
//! (its hooks, the 1 MHz tick grid) and the GB-only output stage.

use crate::gb::*;

// PORT: `type PsgHost = GB`, `const PSG_AGB = false` and the hook templates
// are `impl PsgHost for Gb` below.
impl PsgHost for Gb {
    const PSG_AGB: bool = false;
    type Apu = GbApu;

    #[inline(always)]
    fn psg_apu(&mut self) -> &mut GbApu {
        &mut self.apu
    }
    #[inline(always)]
    fn psg_now(&mut self) -> CycleCount {
        self.scheduler.cycles
    }
    #[inline(always)]
    fn psg_shl(&mut self) -> u8 {
        self.scheduler.speed()
    }
    #[inline(always)]
    fn psg_length_half(&mut self) -> bool {
        self.apu.first_half_of_length_period
    }
    #[inline(always)]
    fn psg_cgb(&mut self) -> bool {
        self.cgb_enabled
    }
    #[inline(always)]
    fn psg_q_length_any(&mut self) -> bool {
        self.quirks.length_clock_any_nrx4
    }
    #[inline(always)]
    fn psg_q_length_defer(&mut self) -> bool {
        self.revision == GbRevision::grCgbAB
    }
    #[inline(always)]
    fn psg_q_reload_halftick(&mut self) -> bool {
        self.quirks.square_reload_halftick
    }
    #[inline(always)]
    fn psg_env_late(&mut self) -> bool {
        self.quirks.env_clock_ds_late && self.scheduler.speed() == 1 && !self.apu.spsw_fs_lag
    }
    #[inline(always)]
    fn psg_cpu_bus_addr(&mut self) -> isize {
        self.cpu.pc as isize
    }
    #[inline(always)]
    fn psg_tick(&mut self) -> CycleCount {
        gb_apu_tick(self)
    }
    #[inline(always)]
    fn psg_edge(&mut self) -> CycleCount {
        gb_apu_edge(self)
    }
    #[inline(always)]
    fn psg_edge_at(&mut self, t: CycleCount) -> CycleCount {
        gb_apu_edge_at(self, t)
    }
    #[inline(always)]
    fn gb_apu_edge_before(&mut self) -> CycleCount {
        gb_apu_edge_before(self)
    }
    #[inline(always)]
    fn psg_trigger_deadline(&mut self, period: CycleCount, extra_ticks: isize) -> CycleCount {
        gb_trigger_deadline(self, period, extra_ticks)
    }
    #[inline(always)]
    fn psg_trigger_pickup(&mut self) -> CycleCount {
        gb_trigger_pickup(self)
    }
    #[inline(always)]
    fn psg_noise_phase(&mut self) -> CycleCount {
        self.apu.noise_phase
    }
    #[inline(always)]
    fn psg_fs_next_edge_in(&mut self) -> isize {
        fs_next_edge_in(self)
    }
    #[inline(always)]
    fn psg_fs_next_stage(&mut self) -> isize {
        self.apu.frame_sequencer_stage
    }
}

impl PsgApu for GbApu {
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
    #[inline(always)]
    fn psg_env_late_pending(&mut self) -> &mut bool {
        &mut self.env_late_pending
    }
}

pub const GB_NO_STEP: CycleCount = PSG_NO_STEP;
pub const GB_OBS_CPU: u32 = PSG_OBS_CPU;

#[inline(always)]
pub fn gb_apu_tick(gb: &mut Gb) -> CycleCount {
    (4 as CycleCount) << gb.scheduler.speed()
}

pub fn gb_apu_edge(gb: &mut Gb) -> CycleCount {
    let tick = gb_apu_tick(gb);
    let now = gb.scheduler.cycles;
    let past = (now + tick - (gb.apu.tick_phase % tick)) % tick;
    if past == 0 { now } else { now + (tick - past) }
}

pub fn gb_apu_edge_at(gb: &mut Gb, t: CycleCount) -> CycleCount {
    let tick = gb_apu_tick(gb);
    let past = (t + tick - (gb.apu.tick_phase % tick)) % tick;
    if past == 0 { t } else { t + (tick - past) }
}

pub fn gb_apu_edge_before(gb: &mut Gb) -> CycleCount {
    let tick = gb_apu_tick(gb);
    let now = gb.scheduler.cycles;
    now - ((now + tick - (gb.apu.tick_phase % tick)) % tick)
}

knob!(SQ_START_HALF_RATE_LEAD_T: isize = 4);

#[inline(always)]
pub fn gb_trigger_async(gb: &mut Gb) -> bool {
    SQ_START_HALF_RATE_LEAD_T != 0 && gb.quirks.cgb_c_or_older && gb.scheduler.speed() != 0
}

pub fn gb_trigger_deadline(gb: &mut Gb, period: CycleCount, extra_ticks: isize) -> CycleCount {
    let tick = gb_apu_tick(gb);
    if extra_ticks == 2 && gb_trigger_async(gb) {
        let lead = (SQ_START_HALF_RATE_LEAD_T as CycleCount) << gb.scheduler.speed();
        let c = gb.scheduler.cycles + lead;
        let mut e = gb_apu_edge_at(gb, c);
        let half = 2 * tick;
        if (e + half - (gb.apu.noise_phase % half)) % half < tick {
            e += tick;
        }
        return e + period;
    }
    gb_apu_edge(gb) + period + extra_ticks as CycleCount * tick
}

pub fn gb_trigger_pickup(gb: &mut Gb) -> CycleCount {
    if gb_trigger_async(gb) { PSG_NO_STEP } else { gb_apu_edge(gb) }
}

// PORT: the forward declaration of apu_div_period is not needed.

pub fn fs_next_edge_in(gb: &mut Gb) -> isize {
    let mut result = apu_div_phase(gb);
    if gb.apu.div_skip {
        result += apu_div_period(gb);
    }
    result
}

// ---- The output stage: DAC and PCM12/PCM34 ----

pub const GB_DAC_LUT: [f32; 16] = {
    let mut t = [0.0f32; 16];
    let mut i = 0;
    while i <= 15 {
        t[i] = (1.0 - (i as f64) / 7.5) as f32;
        i += 1;
    }
    t
};

pub fn sq_dac_input(ch: &PsgSquare) -> u8 {
    if ch.enabled && ch.dac_enabled {
        ((ch.sample_bit as isize * ch.current_volume as isize) as u8) & 0x0F
    } else {
        0u8
    }
}

knob!(PCM12_CH2_EDGE_ZERO: bool = true);

// PORT: Nim `sq_pcm_edge_zero(ch: PsgSquare; gb: GB)` takes the channel; here
// the machine and which square (Ch1 / Ch2).
#[inline]
pub fn sq_pcm_edge_zero(gb: &mut Gb, which: PsgChSel) -> bool {
    let now = gb.scheduler.cycles;
    let ch = gb.apu.psg_square(which);
    ch.enabled
        && ch.dac_enabled
        && ch.last_step_at == now
        && PSG_DUTY[ch.duty as usize][((ch.wave_duty_position + 7) & 7) as usize] as isize
            * ch.current_volume as isize
            == 0
}

pub fn ch3_dac_input(ch: &PsgWave) -> u8 {
    if ch.enabled && ch.dac_enabled {
        let nibble = if (ch.wave_ram_position & 1) == 0 {
            (ch.wave_ram_sample_buffer >> 4) & 0x0F
        } else {
            ch.wave_ram_sample_buffer & 0x0F
        };
        nibble >> ch.volume_code_shift
    } else {
        0u8
    }
}

pub fn ch4_dac_input(ch: &PsgNoise) -> u8 {
    if ch.enabled && ch.dac_enabled {
        (((!ch.lfsr & 1u16) as isize * ch.current_volume as isize) as u8) & 0x0F
    } else {
        0u8
    }
}

#[inline(always)]
pub fn psg_amplitude(ch: &PsgChannel, input: u8) -> f32 {
    if ch.dac_enabled { GB_DAC_LUT[input as usize] } else { 0.0f32 }
}

pub const GB_PSG_READ_OR: [u8; 0x14] = [
    0x80u8, 0x3F, 0x00, 0xFF, 0xBF, // NR10-NR14
    0xFF, 0x3F, 0x00, 0xFF, 0xBF, // NR20-NR24
    0x7F, 0xFF, 0x9F, 0xFF, 0xBF, // NR30-NR34
    0xFF, 0xFF, 0x00, 0x00, 0xBF, // NR40-NR44
];
