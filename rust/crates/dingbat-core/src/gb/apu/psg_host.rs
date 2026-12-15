//! Port of `src/dingbat/gb/apu/psg_host.nim`: the GB side of the shared PSG
//! (its hooks, the 1 MHz tick grid) and the GB-only output stage.

use crate::gb::*;

// `type PsgHost = GB`, `const PSG_AGB = false` and the hook templates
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
        self.revision == GbRevision::CgbAb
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
        self.gb_apu_tick()
    }
    #[inline(always)]
    fn psg_edge(&mut self) -> CycleCount {
        self.gb_apu_edge()
    }
    #[inline(always)]
    fn psg_edge_at(&mut self, t: CycleCount) -> CycleCount {
        self.gb_apu_edge_at(t)
    }
    #[inline(always)]
    fn gb_apu_edge_before(&mut self) -> CycleCount {
        gb_apu_edge_before(self)
    }
    #[inline(always)]
    fn psg_trigger_deadline(&mut self, period: CycleCount, extra_ticks: isize) -> CycleCount {
        self.gb_trigger_deadline(period, extra_ticks)
    }
    #[inline(always)]
    fn psg_trigger_pickup(&mut self) -> CycleCount {
        self.gb_trigger_pickup()
    }
    #[inline(always)]
    fn psg_noise_phase(&mut self) -> CycleCount {
        self.apu.noise_phase
    }
    #[inline(always)]
    fn psg_fs_next_edge_in(&mut self) -> isize {
        self.fs_next_edge_in()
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

impl Gb {
    /// One APU tick in scheduler cycles: the frequency timers run at 1 MHz
    /// (SameSuite channel_1_align); at CGB double speed the tick does not halve.
    #[inline(always)]
    pub fn gb_apu_tick(&mut self) -> CycleCount {
        (4 as CycleCount) << self.scheduler.speed()
    }

    /// The first 1 MHz tick edge at or after now: a register write between two
    /// edges is not picked up until the next one.
    pub fn gb_apu_edge(&mut self) -> CycleCount {
        let tick = self.gb_apu_tick();
        let now = self.scheduler.cycles;
        let past = (now + tick - (self.apu.tick_phase % tick)) % tick;
        if past == 0 { now } else { now + (tick - past) }
    }

    pub fn gb_apu_edge_at(&mut self, t: CycleCount) -> CycleCount {
        let tick = self.gb_apu_tick();
        let past = (t + tick - (self.apu.tick_phase % tick)) % tick;
        if past == 0 { t } else { t + (tick - past) }
    }
}

pub fn gb_apu_edge_before(gb: &mut Gb) -> CycleCount {
    let tick = gb.gb_apu_tick();
    let now = gb.scheduler.cycles;
    now - ((now + tick - (gb.apu.tick_phase % tick)) % tick)
}

// CPU CGB C and older, double speed: a square triggered from off starts its
// period on the first 1 MHz edge at least this many T after the NRx4 write that
// is an odd tick of the 512 kHz grid the APU power-on starts (noise_phase).
// Pinned by SameSuite channel_1_freq_change_timing-cgb0BC and gambatte
// `*ch1_duty0_pos6_to_pos7_timing_*ds_*`. CGB D/E's rule (two ticks after the
// next edge) and the other half-rate phase both fail tests. Single speed keeps
// the two-tick rule (every write is on the grid there); a restart keeps
// gb_apu_edge's placement (no CGB <= C test sees it at double speed). 0
// compiles the CGB <= C placement out.
knob!(SQ_START_HALF_RATE_LEAD_T: isize = 4);

impl Gb {
    #[inline(always)]
    pub fn gb_trigger_async(&mut self) -> bool {
        SQ_START_HALF_RATE_LEAD_T != 0 && self.quirks.cgb_c_or_older && self.scheduler.speed() != 0
    }

    /// A channel's first waveform step after a trigger: the write is picked up
    /// on the next 1 MHz edge, then one period plus `extra_ticks` of startup
    /// delay (2 for a square that was off, 1 for a restart; SameSuite
    /// channel_1_*). Channel 4 has its own rule (psg_noise_first_inc).
    pub fn gb_trigger_deadline(&mut self, period: CycleCount, extra_ticks: isize) -> CycleCount {
        let tick = self.gb_apu_tick();
        if extra_ticks == 2 && self.gb_trigger_async() {
            let lead = (SQ_START_HALF_RATE_LEAD_T as CycleCount) << self.scheduler.speed();
            let c = self.scheduler.cycles + lead;
            let mut e = self.gb_apu_edge_at(c);
            let half = 2 * tick;
            if (e + half - (self.apu.noise_phase % half)) % half < tick {
                e += tick;
            }
            return e + period;
        }
        self.gb_apu_edge() + period + extra_ticks as CycleCount * tick
    }

    /// The 1 MHz edge a square trigger written now takes effect on. PSG_NO_STEP
    /// on CPU CGB C and older at double speed, where the trigger acts in the
    /// write's own M-cycle: a duty step due on the next edge is lost with the
    /// restart. Pinned by gambatte `*ch1_duty0_pos6_to_pos7_timing_*`; CGB
    /// D/E's pickup fails nine.
    pub fn gb_trigger_pickup(&mut self) -> CycleCount {
        if self.gb_trigger_async() { PSG_NO_STEP } else { self.gb_apu_edge() }
    }

    pub fn fs_next_edge_in(&mut self) -> isize {
        let mut result = self.apu_div_phase();
        if self.apu.div_skip {
            result += self.apu_div_period();
        }
        result
    }
}

// ---- The output stage: DAC and PCM12/PCM34 ----

/// Digital 0-15 to analog +1..-1 (Pan Docs, Audio Details: negative slope). A
/// switched-off channel still feeds digital 0 (analog +1) to its enabled DAC;
/// only a disabled DAC sits at 0, so a DAC toggle pops and a channel toggle
/// does not.
pub const GB_DAC_LUT: [f32; 16] = {
    let mut t = [0.0f32; 16];
    let mut i = 0;
    while i <= 15 {
        t[i] = (1.0 - (i as f64) / 7.5) as f32;
        i += 1;
    }
    t
};

impl PsgSquare {
    pub fn sq_dac_input(&self) -> u8 {
        if self.enabled && self.dac_enabled {
            ((self.sample_bit as isize * self.current_volume as isize) as u8) & 0x0F
        } else {
            0u8
        }
    }
}

// pcm_read_edge_zero covers channel 2 as channel 1. Not measured on channel 2:
// SameSuite's apu/README.md states the glitch for channels 1, 2 and 4 on CPU
// CGB C and older, and the squares are one circuit bar the sweep. No test
// reads it.
knob!(PCM12_CH2_EDGE_ZERO: bool = true);

impl Gb {
    // Nim `sq_pcm_edge_zero(ch: PsgSquare; gb: GB)` takes the channel; here
    // the machine and which square (Ch1 / Ch2).
    /// CGB 0/A/B/C read glitch: a PCM12 read on a duty step whose previous
    /// output was 0 answers 0 (measured on channel 1).
    #[inline]
    pub fn sq_pcm_edge_zero(&mut self, which: PsgChSel) -> bool {
        let now = self.scheduler.cycles;
        let ch = self.apu.psg_square(which);
        ch.enabled
            && ch.dac_enabled
            && ch.last_step_at == now
            && PSG_DUTY[ch.duty as usize][((ch.wave_duty_position + 7) & 7) as usize] as isize
                * ch.current_volume as isize
                == 0
    }
}

impl PsgWave {
    pub fn ch3_dac_input(&self) -> u8 {
        if self.enabled && self.dac_enabled {
            let nibble = if (self.wave_ram_position & 1) == 0 {
                (self.wave_ram_sample_buffer >> 4) & 0x0F
            } else {
                self.wave_ram_sample_buffer & 0x0F
            };
            nibble >> self.volume_code_shift
        } else {
            0u8
        }
    }
}

impl PsgNoise {
    pub fn ch4_dac_input(&self) -> u8 {
        if self.enabled && self.dac_enabled {
            (((!self.lfsr & 1u16) as isize * self.current_volume as isize) as u8) & 0x0F
        } else {
            0u8
        }
    }
}

impl PsgChannel {
    #[inline(always)]
    pub fn psg_amplitude(&self, input: u8) -> f32 {
        if self.dac_enabled { GB_DAC_LUT[input as usize] } else { 0.0f32 }
    }
}

/// Bits of NR10..NR44 that read back as 1 (unused or write-only; NR20 and NR40
/// do not exist). blargg dmg_sound 01-registers.
pub const GB_PSG_READ_OR: [u8; 0x14] = [
    0x80u8, 0x3F, 0x00, 0xFF, 0xBF, // NR10-NR14
    0xFF, 0x3F, 0x00, 0xFF, 0xBF, // NR20-NR24
    0x7F, 0xFF, 0x9F, 0xFF, 0xBF, // NR30-NR34
    0xFF, 0xFF, 0x00, 0x00, 0xBF, // NR40-NR44
];
