//! Port of `src/dingbat/gb/apu.nim`: the GB APU master.
//!
//! Lazy waveform catch-up: no channel schedules a per-period event; each
//! carries a `next_step` deadline and is caught up at every point that can
//! observe it (a new observer must catch up first). The frequency timer runs
//! only while the channel is on: switching it off freezes the phase and only
//! an APU power-off resets it (SameSuite channel_1_stop_restart), so a stopped
//! channel parks next_step at GB_NO_STEP.

use super::*;
use crate::common::timestretch::*;

// Divider counts ahead of an NR52 power-on write at which the DIV-APU tap bit
// is sampled for the skipped first edge (div_skip): a power-on in the M-cycle
// whose end raises the bit finds it raised. 4..7 pass gambatte
// sound/ch2_init_reset_env_counter_timing_* and ch2_late_reset_nr52_*.
knob!(APU_POWERON_TAP_LEAD: isize = 4);

// Added to every ApuFrameSeq re-aim while spsw_fs_lag is set: after an odd
// number of KEY1 switches into double speed the DIV-APU tap edge arrives one
// M-cycle late. Toggles per switch; any APU power transition clears it, not a
// re-trigger or a DIV write. Pinned by AGE spsw-ch2-lc-delay.
knob!(APU_SPSW_TAP_LAG_T: isize = 4);

#[cfg(not(target_arch = "wasm32"))]
mod gb_audio_dump {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, MutexGuard};

    // One dump for the process, as Nim's globals: every core on every thread
    // writes to the file the first one opened.
    struct Dump {
        claimed: bool,
        file: Option<std::fs::File>,
        pending: isize,
    }
    static DUMP: Mutex<Dump> = Mutex::new(Dump { claimed: false, file: None, pending: 0 });
    static ON: AtomicBool = AtomicBool::new(false);

    fn dump() -> MutexGuard<'static, Dump> {
        DUMP.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[inline]
    pub fn gb_audio_dump_on() -> bool {
        ON.load(Ordering::Relaxed)
    }

    pub fn gb_audio_dump_claim() {
        let mut d = dump();
        if d.claimed {
            return;
        }
        d.claimed = true;
        let path = std::env::var("DINGBAT_GB_AUDIO_DUMP").unwrap_or_default();
        if !path.is_empty() {
            let f = std::fs::File::create(&path).expect("DINGBAT_GB_AUDIO_DUMP: cannot open");
            d.file = Some(f);
            ON.store(true, Ordering::Relaxed);
        }
    }

    pub fn gb_audio_dump_write(left: f32, right: f32) {
        let mut frame: [i16; 2] = [0; 2];
        frame[0] = (left * 32767.0f32).clamp(-32768.0f32, 32767.0f32) as i16;
        frame[1] = (right * 32767.0f32).clamp(-32768.0f32, 32767.0f32) as i16;
        let mut bytes = [0u8; 4];
        bytes[0..2].copy_from_slice(&frame[0].to_ne_bytes());
        bytes[2..4].copy_from_slice(&frame[1].to_ne_bytes());
        let mut d = dump();
        if let Some(f) = d.file.as_mut() {
            let _ = f.write_all(&bytes);
        }
        d.pending += 1;
        if d.pending >= GB_SAMPLE_RATE {
            d.pending = 0;
            if let Some(f) = d.file.as_mut() {
                let _ = f.flush();
            }
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub use gb_audio_dump::*;

impl GbApu {
    pub fn toggle_sync_apu(&mut self) {
        self.sync = !self.sync;
    }

    pub fn set_master_volume(&mut self, volume: isize, mute: bool) {
        self.master_volume_factor = volume.clamp(0, 100) as f32 / 100.0f32;
        self.master_muted = mute;
    }

    pub fn set_pitch_correct_ff(&mut self, on: bool) {
        self.pitch_correct_ff = on;
    }

    #[inline]
    pub fn ensure_stretch(&mut self) {
        if !self.stretch_engaged {
            match self.stretch.as_mut() {
                None => self.stretch = Some(Box::new(TimeStretch::new())),
                Some(s) => s.reset(),
            }
            self.stretch_engaged = true;
        }
    }

    pub fn audio_ahead(&mut self) -> bool {
        #[cfg(any(feature = "test_harness", target_arch = "wasm32"))]
        {
            false
        }
        #[cfg(not(any(feature = "test_harness", target_arch = "wasm32")))]
        {
            self.sync && self.owns_audio && audio_queued() > GB_SYNC_AHEAD_BYTES
        }
    }

    #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
    pub fn audio_queued_bytes(&mut self) -> u32 {
        if self.owns_audio { audio_queued() } else { 0 }
    }
}

impl Gb {
    #[inline]
    pub fn apu_catchup_reg(&mut self, nr: isize) {
        match nr {
            NR10..=NR14 => ch1_catchup(self),
            NR21..=NR24 => ch2_catchup(self),
            NR30..=NR34 => ch3_catchup(self),
            NR41..=NR44 => ch4_catchup(self),
            _ => {}
        }
    }
}

// T-cycles from the divider's double-speed tap edge to the envelope clock of
// the step it makes, on CGB E (env_clock_ds_late): one APU 2 MHz cycle. 1 and
// 2 pass DocBoy `double_speed_apu_ch2_volume_sweep*`. Not on top of the KEY1
// tap lag, which already moves the whole step the same 2 T (DocBoy
// `speed_switch_to_double_apu_ch2_volume_sweep_*`).
knob!(ENV_CLOCK_DS_LATE_T: isize = 2);
const _: () = assert!(
    APU_SPSW_TAP_LAG_T == 0 || APU_SPSW_TAP_LAG_T == ENV_CLOCK_DS_LATE_T << 1,
    "psg_env_late takes the KEY1 tap lag for the envelope's own 2 T"
);

impl GbApu {
    pub fn apu_env_late_run(&mut self) {
        self.env_late_pending = false;
        psg_env_step7(self);
    }
}

impl Gb {
    #[inline]
    pub fn apu_env_late_due(&mut self) {
        if self.apu.env_late_pending {
            let since = (self.timer.tdiv as isize) & (self.apu_div_period() - 1);
            if since >= (ENV_CLOCK_DS_LATE_T << (self.scheduler.speed() as isize)) {
                self.apu.apu_env_late_run();
            }
        }
    }

    #[inline]
    pub fn apu_catchup_all(&mut self) {
        ch1_catchup(self);
        ch2_catchup(self);
        ch3_catchup(self);
        ch4_catchup(self);
    }

    #[inline]
    pub fn apu_rebase(&mut self, base: CycleCount) {
        let apu = &mut self.apu;
        if apu.channel4.div_next != GB_NO_STEP {
            apu.channel4.div_next -= base;
        }
        if apu.channel4.restart_edge != GB_NO_STEP {
            apu.channel4.restart_edge =
                if apu.channel4.restart_edge >= base { apu.channel4.restart_edge - base } else { GB_NO_STEP };
        }
        if apu.channel1.sweep_arrived_at != GB_NO_STEP {
            apu.channel1.sweep_arrived_at =
                if apu.channel1.sweep_arrived_at >= base { apu.channel1.sweep_arrived_at - base } else { GB_NO_STEP };
        }
        macro_rules! adj_sweep {
            ($field:ident) => {
                if apu.channel1.$field != GB_NO_STEP {
                    apu.channel1.$field -= base;
                }
            };
        }
        adj_sweep!(sweep_check_at);
        adj_sweep!(sweep_stop_at);
        adj_sweep!(sweep_load_at);
        apu.channel1.last_step_at = GB_NO_STEP;
        apu.channel2.last_step_at = GB_NO_STEP;
        for which in [Ch1, Ch2] {
            let ch = apu.psg_square(which);
            if ch.start_at != GB_NO_STEP {
                ch.start_at = if ch.start_at >= base { ch.start_at - base } else { GB_NO_STEP };
            }
        }
        macro_rules! adj {
            ($ch:expr) => {
                if $ch.next_step != GB_NO_STEP {
                    $ch.next_step -= base;
                }
            };
        }
        adj!(apu.channel1);
        adj!(apu.channel2);
        adj!(apu.channel3);
        adj!(apu.channel4);
        let tick = self.gb_apu_tick();
        let apu = &mut self.apu;
        apu.tick_phase = (apu.tick_phase + tick - (base % tick)) % tick;
        apu.noise_phase = (apu.noise_phase + 2 * tick - (base % (2 * tick))) % (2 * tick);
    }
}

// T-cycles the APU's 4 MHz domain runs across the KEY1 stall beyond what the
// CPU clock counts, for a switch ending in double / single speed: the same
// oscillator restart the PPU sees (SPEED_SWITCH_PPU_EXTRA_DOTS). Pinned, with
// the re-phase below, by gambatte `speedchange*_ch1_duty0_pos6_to_pos7_timing_*`
// (one to five switches); without the re-phase no constant pair fits them.
knob!(APU_SPSW_EXTRA_DOTS: isize = 8);
knob!(APU_SPSW_EXTRA_DOTS_SINGLE: isize = 3);

// The first KEY1 switch after an APU power-on re-phases the APU clock: its
// 1 MHz tick grid comes out GRID_T later than real time plus the extras, and a
// running square's next step LEAD_T earlier (onto the re-phased grid's previous
// edge). Later switches move the APU by the extras alone. Tied to the power-on,
// not the boot (boot fails the `_ds_2` tests). Pinned by gambatte
// `speedchange*_ch1_*` (grid: the nr4init tests; lead: the duty ladder).
// Measured on channel 1; channel 2 assumed the same; channel 4 untested, left
// alone. docs/dev/gb-failure-triage.md H2.
knob!(APU_SPSW_REPHASE_LEAD_T: isize = 3);
knob!(APU_SPSW_REPHASE_GRID_T: isize = 1);
// The same for the wave channel, whose sample timer steps on the 2 MHz grid:
// 2 - GRID_T earlier (the squares' LEAD_T is the 1 MHz grid's 4 - GRID_T). 1
// and 2 pass DocBoy `speed_switch_to_single_apu_ch3_period_1*`.
knob!(APU_SPSW_REPHASE_LEAD3_T: isize = 1);

impl Gb {
    pub fn apu_stall_extra(&mut self, dots: isize) {
        if dots == 0 {
            return;
        }
        self.apu_catchup_all();
        let d = (dots as CycleCount) << self.scheduler.speed();
        macro_rules! pull {
            ($x:expr) => {
                if $x != GB_NO_STEP && $x >= d {
                    $x -= d;
                }
            };
        }
        pull!(self.apu.channel1.next_step);
        pull!(self.apu.channel2.next_step);
        pull!(self.apu.channel3.next_step);
        pull!(self.apu.channel4.next_step);
        pull!(self.apu.channel1.sweep_check_at);
        pull!(self.apu.channel1.sweep_stop_at);
        pull!(self.apu.channel1.sweep_load_at);
        ch4_advance_divisor(self);
        pull!(self.apu.channel4.div_next);
        let tick = self.gb_apu_tick();
        let apu = &mut self.apu;
        apu.tick_phase = (apu.tick_phase + tick - (d % tick)) % tick;
        apu.noise_phase = (apu.noise_phase + 2 * tick - (d % (2 * tick))) % (2 * tick);
    }

    pub fn apu_spsw_rephase(&mut self) {
        if !self.apu.spsw_rephase_pending {
            return;
        }
        self.apu.spsw_rephase_pending = false;
        self.apu_catchup_all();
        let sh = self.scheduler.speed();
        let lead = ((if self.quirks.spsw_apu_rephase_2mhz { APU_SPSW_REPHASE_LEAD3_T } else { APU_SPSW_REPHASE_LEAD_T })
            as CycleCount)
            << sh;
        for which in [Ch1, Ch2] {
            let ch = self.apu.psg_square(which);
            if ch.next_step != GB_NO_STEP && ch.next_step >= lead {
                ch.next_step -= lead;
            }
        }
        let lead3 = (APU_SPSW_REPHASE_LEAD3_T as CycleCount) << sh;
        let c3 = &mut self.apu.channel3;
        if c3.next_step != GB_NO_STEP && c3.next_step >= lead3 {
            c3.next_step -= lead3;
        }
        let g = (APU_SPSW_REPHASE_GRID_T as CycleCount) << sh;
        let tick = self.gb_apu_tick();
        self.apu.tick_phase = (self.apu.tick_phase + (g % tick)) % tick;
    }

    pub fn apu_rescale_speed(&mut self, old_speed: u8, new_speed: u8) {
        self.apu_catchup_all();
        if self.apu.env_late_pending {
            self.apu.apu_env_late_run();
        }
        let now = self.scheduler.cycles;
        let base_new = now;
        let conv = |x: CycleCount| -> CycleCount {
            let remaining = x - now;
            base_new
                + (if new_speed > old_speed {
                    remaining << (new_speed - old_speed)
                } else {
                    remaining >> (old_speed - new_speed)
                })
        };
        macro_rules! adj {
            ($ch:expr) => {
                if $ch.next_step != GB_NO_STEP {
                    $ch.next_step = conv($ch.next_step);
                }
            };
        }
        macro_rules! adj_sweep {
            ($field:ident) => {
                if self.apu.channel1.$field != GB_NO_STEP {
                    self.apu.channel1.$field = conv(self.apu.channel1.$field);
                }
            };
        }
        adj_sweep!(sweep_check_at);
        adj_sweep!(sweep_stop_at);
        adj_sweep!(sweep_load_at);
        adj!(self.apu.channel1);
        adj!(self.apu.channel2);
        adj!(self.apu.channel3);
        adj!(self.apu.channel4);
        ch4_advance_divisor(self);
        if self.apu.channel4.div_next != GB_NO_STEP {
            self.apu.channel4.div_next = conv(self.apu.channel4.div_next);
        }
        self.apu.channel4.restart_edge = GB_NO_STEP;
        self.apu.channel1.sweep_arrived_at = GB_NO_STEP;
        // Re-anchored, not rescaled: no test pins the grids' phase across a
        // switch (SameSuite switches speed before the APU power-on).
        self.apu.tick_phase = self.scheduler.cycles % ((4 as CycleCount) << new_speed);
        self.apu.noise_phase = self.scheduler.cycles % ((8 as CycleCount) << new_speed);
    }

    pub fn gb_rebase(&mut self) -> CycleCount {
        self.apu_catchup_all();
        ch4_advance_divisor(self);
        let result = self.scheduler.rebase(0);
        self.apu_rebase(result);
        result
    }

    pub fn tick_frame_sequencer(&mut self) {
        const OBS: u32 = GB_FRAME_SEQ_PERIOD as u32;
        if self.apu.env_late_pending {
            self.apu.apu_env_late_run();
        }
        ch1_catchup_at(self, OBS);
        ch2_catchup_at(self, OBS);
        ch3_catchup_at(self, OBS);
        ch4_catchup_at(self, OBS);
        // The skipped edge performs no step and does not advance the sequencer
        // (SameSuite div_write_trigger_volume_10).
        if self.apu.div_skip {
            self.apu.div_skip = false;
            self.apu.first_half_of_length_period = false;
            return;
        }
        psg_seq_step(self);
    }
}

impl GbApu {
    #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
    pub fn queue_frame(&mut self, sample_left: f32, sample_right: f32) {
        self.buffer[self.buffer_pos] = sample_left;
        self.buffer[self.buffer_pos + 1] = sample_right;
        self.buffer_pos += 2;
        if self.buffer_pos >= GB_APU_BUFFER_SIZE {
            if self.master_muted {
                for i in 0..GB_APU_BUFFER_SIZE {
                    self.buffer[i] = 0.0f32;
                }
            } else if self.master_volume_factor != 1.0f32 {
                let vf = self.master_volume_factor;
                for i in 0..GB_APU_BUFFER_SIZE {
                    self.buffer[i] *= vf;
                }
            }
            let mut queue_len = GB_APU_BUFFER_SIZE;
            if self.turbo {
                if self.pitch_correct_ff && !self.silent {
                    self.ensure_stretch();
                    let mut i = 0usize;
                    while i < GB_APU_BUFFER_SIZE {
                        let (l, r) = (self.buffer[i], self.buffer[i + 1]);
                        self.stretch.as_mut().unwrap().push(l, r);
                        i += 2;
                    }
                    let mut o = 0usize;
                    for _ in 0..(GB_APU_BUFFER_SIZE / 4) {
                        let (l, r) = self.stretch.as_mut().unwrap().pull();
                        self.buffer[o] = l;
                        self.buffer[o + 1] = r;
                        o += 2;
                    }
                    queue_len = o;
                } else {
                    self.stretch_engaged = false;
                    let mut o = 0usize;
                    let mut i = 0usize;
                    while i < GB_APU_BUFFER_SIZE {
                        self.buffer[o] = self.buffer[i];
                        self.buffer[o + 1] = self.buffer[i + 1];
                        o += 2;
                        i += 4;
                    }
                    queue_len = o;
                }
            } else {
                self.stretch_engaged = false;
            }
            if self.owns_audio {
                if !self.sync {
                    audio_clear();
                }
                while audio_queued() > GB_SYNC_BACKSTOP_BYTES {
                    audio_wait(1);
                }
                audio_put_f32(&self.buffer[..queue_len]);
            }
            self.buffer_pos = 0;
        }
    }
}

impl Gb {
    pub fn audio_out_push(&mut self, left: f32, right: f32) {
        crate::common::web_audio::append_audio_sample(left, right);
    }

    pub fn get_sample(&mut self) {
        self.apu_env_late_due();
        // Nobody hears it: skip the catch-up and the mix. But channel 1's
        // catch-up applies a due sweep stop before it steps the duty, so the
        // phase a stop freezes depends on when it was last observed: while the
        // sweep has anything in flight, observe it as a mixing sample would.
        if self.apu.silent && self.apu.probe_period == 0 {
            let c1 = &self.apu.channel1;
            if c1.enabled
                && (c1.sweep_stop_at != PSG_NO_STEP
                    || c1.sweep_check_at != PSG_NO_STEP
                    || c1.sweep_load_at != PSG_NO_STEP)
            {
                ch1_catchup_at(self, GB_SAMPLE_PERIOD as u32);
            }
            self.apu.stretch_engaged = false;
            #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
            {
                if !self.apu.lookahead {
                    self.apu.queue_frame(0.0f32, 0.0f32);
                }
            }
            self.scheduler.schedule_gb(GB_SAMPLE_PERIOD, EventType::ApuSample);
            return;
        }
        let obs = if self.apu.probe_period != 0 { self.apu.probe_period } else { GB_SAMPLE_PERIOD as u32 };
        if self.apu.channel1.enabled {
            ch1_catchup_at(self, obs);
        }
        if self.apu.channel2.enabled {
            ch2_catchup_at(self, obs);
        }
        if self.apu.channel3.enabled {
            ch3_catchup_at(self, obs);
        }
        if self.apu.channel4.enabled {
            ch4_catchup_at(self, obs);
        }
        let apu = &mut self.apu;
        let c1 = if apu.channel_mask[0] { apu.channel1.psg_amplitude(apu.channel1.sq_dac_input()) } else { 0.0f32 };
        let c2 = if apu.channel_mask[1] { apu.channel2.psg_amplitude(apu.channel2.sq_dac_input()) } else { 0.0f32 };
        let c3 = if apu.channel_mask[2] { apu.channel3.psg_amplitude(apu.channel3.ch3_dac_input()) } else { 0.0f32 };
        let c4 = if apu.channel_mask[3] { apu.channel4.psg_amplitude(apu.channel4.ch4_dac_input()) } else { 0.0f32 };
        // Pan Docs, Audio Details: NR51 picks which outputs (-1..1 each) each
        // side sums; NR50 scales by (V+1)/8, so volume 0 is one eighth, not
        // silence.
        let mix_left = GB_MASTER_VOLUME[apu.left_volume as usize]
            * ((if (apu.nr51 & 0x80) != 0 { c4 } else { 0.0f32 })
                + (if (apu.nr51 & 0x40) != 0 { c3 } else { 0.0f32 })
                + (if (apu.nr51 & 0x20) != 0 { c2 } else { 0.0f32 })
                + (if (apu.nr51 & 0x10) != 0 { c1 } else { 0.0f32 }));
        let mix_right = GB_MASTER_VOLUME[apu.right_volume as usize]
            * ((if (apu.nr51 & 0x08) != 0 { c4 } else { 0.0f32 })
                + (if (apu.nr51 & 0x04) != 0 { c3 } else { 0.0f32 })
                + (if (apu.nr51 & 0x02) != 0 { c2 } else { 0.0f32 })
                + (if (apu.nr51 & 0x01) != 0 { c1 } else { 0.0f32 }));
        if apu.probe_period != 0 {
            if apu.probe_skip > 0 {
                apu.probe_skip -= 1;
            } else if apu.probe_limit != 0 && apu.probe_samples >= apu.probe_limit {
            } else {
                if !apu.probe_armed {
                    apu.probe_armed = true;
                    apu.probe_left = mix_left;
                    apu.probe_right = mix_right;
                } else if mix_left != apu.probe_left || mix_right != apu.probe_right {
                    apu.probe_constant = false;
                }
                apu.probe_samples += 1;
            }
        }
        let sample_left = mix_left - apu.dc_cap_left;
        let sample_right = mix_right - apu.dc_cap_right;
        apu.dc_cap_left = mix_left - sample_left * GB_DC_CHARGE;
        apu.dc_cap_right = mix_right - sample_right * GB_DC_CHARGE;
        if apu.dc_cap_left.abs() < 1e-30f32 {
            apu.dc_cap_left = 0.0f32;
        }
        if apu.dc_cap_right.abs() < 1e-30f32 {
            apu.dc_cap_right = 0.0f32;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if gb_audio_dump_on() {
                gb_audio_dump_write(sample_left, sample_right);
            }
        }
        #[cfg(feature = "test_harness")]
        {}
        #[cfg(all(not(feature = "test_harness"), target_arch = "wasm32"))]
        {
            if !self.apu.turbo {
                self.apu.stretch_engaged = false;
                self.audio_out_push(sample_left, sample_right);
            } else if self.apu.pitch_correct_ff {
                self.apu.ensure_stretch();
                self.apu.stretch.as_mut().unwrap().push(sample_left, sample_right);
                self.apu.turbo_parity = !self.apu.turbo_parity;
                if self.apu.turbo_parity {
                    let (ol, orr) = self.apu.stretch.as_mut().unwrap().pull();
                    self.audio_out_push(ol, orr);
                }
            } else {
                self.apu.stretch_engaged = false;
                self.apu.turbo_parity = !self.apu.turbo_parity;
                if self.apu.turbo_parity {
                    self.audio_out_push(sample_left, sample_right);
                }
            }
        }
        #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
        {
            self.apu.queue_frame(sample_left, sample_right);
        }
        let p = if self.apu.probe_period != 0 { self.apu.probe_period as isize } else { GB_SAMPLE_PERIOD };
        self.scheduler.schedule_gb(p, EventType::ApuSample);
    }

    #[allow(clippy::field_reassign_with_default)] // the reset state, field by field over the zero state
    pub fn new_gb_apu(&mut self, headless: bool) -> GbApu {
        let mut result = GbApu::default();
        result.sound_enabled = false;
        result.buffer_pos = 0;
        result.frame_sequencer_stage = 0;
        result.first_half_of_length_period = false;
        result.sync = !headless;
        result.channel_mask = [true, true, true, true];
        result.master_volume_factor = 1.0f32;
        result.buffer = vec![0.0f32; GB_APU_BUFFER_SIZE];
        result.channel1 = PsgSweepSquare::new();
        result.channel2 = PsgSquare::new();
        result.channel3 = PsgWave::new(1);
        result.channel4 = PsgNoise::new();
        #[cfg(not(target_arch = "wasm32"))]
        {
            gb_audio_dump_claim();
        }
        #[cfg(feature = "test_harness")]
        {
            result.owns_audio = false;
        }
        #[cfg(all(not(feature = "test_harness"), target_arch = "wasm32"))]
        {
            result.owns_audio = false;
        }
        #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
        {
            if audio_open(SampleFormat::F32, GB_SAMPLE_RATE, !headless) {
                result.owns_audio = true;
            } else {
                echo!("Warning: GB failed to open audio device");
                result.owns_audio = false;
            }
        }
        // Nim runs `get_sample(apu, gb)` on the new APU before the caller
        // stores it in gb.apu. Swapped in for the call and back out: the new APU's
        // channels are all off, so no host hook reads the other APU meanwhile.
        let prev = core::mem::replace(&mut self.apu, result);
        self.get_sample();
        core::mem::replace(&mut self.apu, prev)
    }

    /// NR52's channel-on flags need CH1's pending sweep overflow check run
    /// first: blargg cgb_sound 07 sync_sweep polls NR52 waiting for it.
    pub fn apu_read(&mut self, idx: u16) -> u8 {
        if idx >= 0xFF30 {
            ch3_catchup(self);
        } else if idx == 0xFF26 {
            ch1_sweep_due(self);
        }
        match idx {
            0xFF10..=0xFF23 => psg_read_bits(self, (idx - 0xFF10) as isize) | GB_PSG_READ_OR[(idx - 0xFF10) as usize],
            0xFF24 => {
                let apu = &self.apu;
                (if apu.left_enable { 0x80u8 } else { 0u8 })
                    | (apu.left_volume << 4)
                    | (if apu.right_enable { 0x08u8 } else { 0u8 })
                    | apu.right_volume
            }
            0xFF25 => self.apu.nr51,
            0xFF26 => {
                let apu = &self.apu;
                0x70u8
                    | (if apu.sound_enabled { 0x80u8 } else { 0u8 })
                    | (if apu.channel4.enabled { 0b1000u8 } else { 0u8 })
                    | (if apu.channel3.enabled { 0b0100u8 } else { 0u8 })
                    | (if apu.channel2.enabled { 0b0010u8 } else { 0u8 })
                    | (if apu.channel1.enabled { 0b0001u8 } else { 0u8 })
            }
            0xFF30..=0xFF3F => ch3_wave_read(self, (idx - 0xFF30) as isize),
            _ => 0xFFu8,
        }
    }

    pub fn apu_drop_spsw_lag(&mut self) {
        if APU_SPSW_TAP_LAG_T != 0 && self.apu.spsw_fs_lag {
            self.apu.spsw_fs_lag = false;
            self.scheduler.clear(EventType::ApuFrameSeq);
            let p = self.apu_div_phase();
            self.scheduler.schedule(p, EventType::ApuFrameSeq);
        }
    }

    pub fn apu_write(&mut self, idx: u16, val: u8) {
        self.apu_env_late_due();
        // Pan Docs, Power Control: writes are ignored while the APU is off,
        // except DMG length counters; only the length field lands, not NR11/NR21's
        // duty bits (blargg dmg_sound 11-regs_after_power).
        if !self.apu.sound_enabled && idx != 0xFF26 && !(0xFF30..=0xFF3F).contains(&idx) {
            if !self.cgb_enabled {
                let apu = &mut self.apu;
                match idx {
                    0xFF11 => {
                        apu.channel1.length_load = val & 0x3F;
                        apu.channel1.length_counter = 0x40 - (val & 0x3F) as isize;
                    }
                    0xFF16 => {
                        apu.channel2.length_load = val & 0x3F;
                        apu.channel2.length_counter = 0x40 - (val & 0x3F) as isize;
                    }
                    0xFF1B => {
                        apu.channel3.length_load = val;
                        apu.channel3.length_counter = 0x100 - val as isize;
                    }
                    0xFF20 => {
                        apu.channel4.length_load = val & 0x3F;
                        apu.channel4.length_counter = 0x40 - (val & 0x3F) as isize;
                    }
                    _ => {}
                }
            }
            return;
        }
        match idx {
            0xFF10..=0xFF23 => self.apu_catchup_reg((idx - 0xFF10) as isize),
            0xFF30..=0xFF3F => ch3_catchup(self),
            0xFF26 => self.apu_catchup_all(),
            _ => {}
        }
        match idx {
            0xFF10..=0xFF23 => psg_write_reg(self, (idx - 0xFF10) as isize, val),
            0xFF24 => {
                let apu = &mut self.apu;
                apu.left_enable = (val & 0x80) != 0;
                apu.left_volume = (val & 0x70) >> 4;
                apu.right_enable = (val & 0x08) != 0;
                apu.right_volume = val & 0x07;
            }
            0xFF25 => self.apu.nr51 = val,
            0xFF26 => {
                if (val & 0x80) == 0 && self.apu.sound_enabled {
                    // Zeroing NR10-NR51 reloads each length counter from the
                    // zeroed NRx1: cleared on CGB, kept on DMG (Pan Docs).
                    let len1 = self.apu.channel1.length_counter;
                    let len2 = self.apu.channel2.length_counter;
                    let len3 = self.apu.channel3.length_counter;
                    let len4 = self.apu.channel4.length_counter;
                    for i in 0xFF10..0xFF26 {
                        self.apu_write(i, 0x00u8);
                    }
                    let cgb = self.cgb_enabled;
                    let apu = &mut self.apu;
                    if cgb {
                        apu.channel1.length_counter = 0;
                        apu.channel2.length_counter = 0;
                        apu.channel3.length_counter = 0;
                        apu.channel4.length_counter = 0;
                    } else {
                        apu.channel1.length_counter = len1;
                        apu.channel2.length_counter = len2;
                        apu.channel3.length_counter = len3;
                        apu.channel4.length_counter = len4;
                    }
                    apu.sound_enabled = false;
                    apu.channel1.wave_duty_position = 0;
                    apu.channel2.wave_duty_position = 0;
                    apu.channel3.wave_ram_position = 0;
                    apu.channel1.next_step = GB_NO_STEP;
                    apu.env_late_pending = false;
                    apu.channel1.sweep_check_at = GB_NO_STEP;
                    apu.channel1.sweep_stop_at = GB_NO_STEP;
                    apu.channel1.sweep_load_at = GB_NO_STEP;
                    apu.channel1.sweep_operand = 0;
                    apu.channel1.sweep_operand_valid = false;
                    apu.channel1.sweep_frozen = 0;
                    apu.channel1.sweep_arrival_after = false;
                    apu.channel1.sweep_arrived_at = GB_NO_STEP;
                    apu.channel2.next_step = GB_NO_STEP;
                    apu.channel3.next_step = GB_NO_STEP;
                    apu.channel4.next_step = GB_NO_STEP;
                    apu.channel4.div_next = GB_NO_STEP;
                    apu.channel4.div_counter = 0;
                    self.apu_drop_spsw_lag();
                } else if (val & 0x80) != 0 && !self.apu.sound_enabled {
                    self.apu.spsw_rephase_pending = true;
                    self.apu.env_late_pending = false;
                    self.apu.sound_enabled = true;
                    self.apu.frame_sequencer_stage = 0;
                    self.apu_drop_spsw_lag();
                    let t = self.gb_apu_tick();
                    self.apu.tick_phase = self.scheduler.cycles % t;
                    let t = self.gb_apu_tick();
                    self.apu.noise_phase = self.scheduler.cycles % (2 * t);
                    // Pan Docs, Power Control: power-on resets the wave sample
                    // buffer; CH3 emits it through its trigger's startup delay,
                    // visible in PCM34 (SameSuite channel_3_*).
                    self.apu.channel3.wave_ram_sample_buffer = 0;
                    // SameSuite div_write_trigger_10: starting the APU while
                    // the DIV-APU tap bit is set skips the first DIV-APU event.
                    let tap = 12 + self.scheduler.speed() as isize;
                    self.apu.div_skip = (((self.timer.tdiv + APU_POWERON_TAP_LEAD as u16) >> tap) & 1) != 0;
                    self.apu.first_half_of_length_period = self.apu.div_skip;
                }
            }
            0xFF30..=0xFF3F => ch3_wave_write(self, (idx - 0xFF30) as isize, val),
            _ => {}
        }
    }
}
