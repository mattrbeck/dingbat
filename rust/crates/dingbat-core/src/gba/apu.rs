//! Port of `src/dingbat/gba/apu.nim`: the GBA APU master.

use super::*;
use crate::common::timestretch::*;

// Queue-push block in i16s (128 stereo frames, 3.9 ms): small, so the queue
// level that pacing reads moves in fine steps.
pub const APU_BUFFER_SIZE: usize = 256;
// Pacing levels in bytes of queued s16 stereo: 2048 B = 512 frames = 15.6 ms
// lead. The backstop only stops a runaway queue, far above the normal 2-8 KB:
// blocking in get_sample stalls emulation mid-frame.
pub const APU_SYNC_AHEAD_BYTES: u32 = 2048u32;
pub const APU_SYNC_BACKSTOP_BYTES: u32 = 16384u32;
pub const FRAME_SEQ_RATE: isize = 512;
pub const FRAME_SEQ_PERIOD: isize = CPU_CLOCK_SPEED / FRAME_SEQ_RATE;
// One-pole low-pass for the optional analog-output filter (the cap/speaker
// smoothing): alpha = 1 - exp(-2*pi*fc/fs), fc ~= 12 kHz, fs = 32768 Hz.
pub const AUDIO_LOWPASS_ALPHA: f32 = 0.90f32;

// DINGBAT_GBA_AUDIO_DUMP=<path>: every mixed sample, raw s16 stereo at 32768
// Hz; built into the headless test build too (the APU byte-compare oracle).
// DINGBAT_GBA_AUDIO_DUMP_FINE=1 dumps the emitted value instead.
#[cfg(not(target_arch = "wasm32"))]
mod gba_audio_dump {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, MutexGuard};

    // One dump for the process, as Nim's globals: every core on every thread
    // writes to the file the first one opened.
    struct Dump {
        claimed: bool,
        file: Option<std::io::BufWriter<std::fs::File>>,
        pending: isize,
    }
    static DUMP: Mutex<Dump> = Mutex::new(Dump { claimed: false, file: None, pending: 0 });
    static ON: AtomicBool = AtomicBool::new(false);
    static FINE: AtomicBool = AtomicBool::new(false);

    fn dump() -> MutexGuard<'static, Dump> {
        DUMP.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[inline]
    pub fn gba_audio_dump_on() -> bool {
        ON.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn gba_audio_dump_fine() -> bool {
        FINE.load(Ordering::Relaxed)
    }

    /// Opens the dump at `path` (empty: no dump) unless one was claimed
    /// already; `fine` as DINGBAT_GBA_AUDIO_DUMP_FINE=1.
    pub fn gba_audio_dump_claim_path(path: &str, fine: bool) -> std::io::Result<()> {
        let mut d = dump();
        if d.claimed {
            return Ok(());
        }
        d.claimed = true;
        if !path.is_empty() {
            d.file = Some(std::io::BufWriter::new(std::fs::File::create(path)?));
            ON.store(true, Ordering::Relaxed);
            FINE.store(fine, Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn gba_audio_dump_claim() {
        if dump().claimed {
            return;
        }
        let path = std::env::var("DINGBAT_GBA_AUDIO_DUMP").unwrap_or_default();
        let fine = std::env::var("DINGBAT_GBA_AUDIO_DUMP_FINE").unwrap_or_default() == "1";
        gba_audio_dump_claim_path(&path, fine).expect("DINGBAT_GBA_AUDIO_DUMP: cannot open");
    }

    pub fn gba_audio_dump_write(left: i16, right: i16) {
        let mut frame: [i16; 2] = [0; 2];
        frame[0] = left;
        frame[1] = right;
        let mut bytes = [0u8; 4];
        bytes[0..2].copy_from_slice(&frame[0].to_ne_bytes());
        bytes[2..4].copy_from_slice(&frame[1].to_ne_bytes());
        let mut d = dump();
        if let Some(f) = d.file.as_mut() {
            let _ = f.write_all(&bytes);
        }
        d.pending += 1;
        if d.pending >= APU_SAMPLE_RATE {
            d.pending = 0;
            if let Some(f) = d.file.as_mut() {
                let _ = f.flush();
            }
        }
    }

    /// Writes out what the dump still buffers (step_frame does at each frame's end).
    pub fn gba_audio_dump_flush() {
        if let Some(f) = dump().file.as_mut() {
            let _ = f.flush();
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub use gba_audio_dump::*;

impl Gba {
    #[allow(clippy::field_reassign_with_default)] // the reset state, field by field over the zero state
    pub fn new_apu(&mut self) -> APU {
        let mut result = APU::default();
        result.soundcnt_l = SoundcntL(0);
        result.soundcnt_h = SoundcntH(0);
        result.sound_enabled = false;
        result.soundbias = SOUNDBIAS(0x200u16);
        result.buffer_pos = 0;
        result.frame_sequencer_stage = 0;
        result.power_on_at = GBA_NO_STEP;
        result.first_half_of_length_period = false;
        result.sync = true;
        result.channel_mask = [true, true, true, true, true, true];
        result.master_volume_factor = 256;
        result.buffer = vec![0i16; APU_BUFFER_SIZE];
        result.channel1 = PsgSweepSquare::new();
        result.channel2 = PsgSquare::new();
        result.channel3 = PsgWave::new(2);
        result.channel4 = PsgNoise::new();
        result.dma_channels = self.new_dma_channels();
        #[cfg(not(target_arch = "wasm32"))]
        {
            gba_audio_dump_claim();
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
            if audio_open(SampleFormat::S16, APU_SAMPLE_RATE, true) {
                result.owns_audio = true;
            } else {
                echo!("Warning: failed to open audio device");
                result.owns_audio = false;
            }
        }
        // These two run on the machine: the new APU is installed for the calls and
        // taken back out (the caller assigns it straight back).
        self.apu = result;
        self.tick_frame_sequencer();
        self.get_sample();
        core::mem::take(&mut self.apu)
    }

    pub fn toggle_sync_apu(&mut self) {
        self.apu.sync = !self.apu.sync;
    }

    pub fn set_master_volume(&mut self, volume: isize, mute: bool) {
        self.apu.master_volume_factor = (volume.clamp(0, 100) * 256 / 100) as i32;
        self.apu.master_muted = mute;
    }

    pub fn set_audio_lowpass(&mut self, on: bool) {
        if !on {
            self.apu.lp_left = 0.0;
            self.apu.lp_right = 0.0;
        }
        self.apu.audio_lowpass = on;
    }

    pub fn set_fifo_interp(&mut self, on: bool) {
        self.apu.dma_channels.fifo_interp = on;
    }

    pub fn set_pitch_correct_ff(&mut self, on: bool) {
        self.apu.pitch_correct_ff = on;
    }

    #[inline]
    pub fn ensure_stretch(&mut self) {
        let apu = &mut self.apu;
        if !apu.stretch_engaged {
            match apu.stretch.as_mut() {
                None => apu.stretch = Some(Box::new(TimeStretch::new())),
                Some(s) => s.reset(),
            }
            apu.stretch_engaged = true;
        }
    }

    pub fn audio_ahead(&self) -> bool {
        #[cfg(any(feature = "test_harness", target_arch = "wasm32"))]
        {
            let _ = self;
            false
        }
        #[cfg(not(any(feature = "test_harness", target_arch = "wasm32")))]
        {
            self.apu.sync && self.apu.owns_audio && audio_queued() > APU_SYNC_AHEAD_BYTES
        }
    }
}

#[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
mod audio_dump {
    use super::*;
    use std::sync::{Mutex, MutexGuard, OnceLock};

    // One dump for the process (Nim's global), opened by the first check.
    static AUDIO_DUMP: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();

    // The dump file, locked (None when off).
    pub fn audio_dump_dest() -> Option<MutexGuard<'static, std::fs::File>> {
        let f = AUDIO_DUMP.get_or_init(|| {
            let path = std::env::var("DINGBAT_AUDIO_DUMP").unwrap_or_default();
            if !path.is_empty() {
                Some(Mutex::new(std::fs::File::create(&path).expect("DINGBAT_AUDIO_DUMP: cannot open")))
            } else {
                None
            }
        });
        f.as_ref().map(|m| m.lock().unwrap_or_else(|e| e.into_inner()))
    }

    impl Gba {
        pub fn audio_queued_bytes(&self) -> u32 {
            if self.apu.owns_audio { audio_queued() } else { 0 }
        }
    }
}
#[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
pub use audio_dump::*;

impl Gba {
    #[inline]
    pub fn apu_catchup_all(&mut self) {
        ch1_catchup(self);
        ch2_catchup(self);
        ch3_catchup(self);
        ch4_catchup(self);
    }

    /// Scheduler events in all but name: whatever skips the clock forward on
    /// "nothing is scheduled until X" must count them (the waitloop path).
    #[inline]
    pub fn apu_next_step(&self) -> CycleCount {
        let apu = &self.apu;
        let mut result = apu.channel1.next_step;
        if apu.channel2.next_step < result {
            result = apu.channel2.next_step;
        }
        if apu.channel3.next_step < result {
            result = apu.channel3.next_step;
        }
        if apu.channel4.next_step < result {
            result = apu.channel4.next_step;
        }
        result
    }

    #[inline]
    pub fn apu_rebase(&mut self, base: CycleCount) {
        macro_rules! adj {
            ($ch:expr) => {
                if $ch.next_step != GBA_NO_STEP {
                    $ch.next_step -= base;
                }
            };
        }
        adj!(self.apu.channel1);
        adj!(self.apu.channel2);
        adj!(self.apu.channel3);
        adj!(self.apu.channel4);
        if self.apu.channel4.div_next != GBA_NO_STEP {
            self.apu.channel4.div_next -= base;
        }
        self.apu.channel1.last_step_at = GBA_NO_STEP;
        self.apu.channel2.last_step_at = GBA_NO_STEP;
        self.ch1_settle();
        if self.apu.channel1.kill_at != GBA_NO_STEP {
            self.apu.channel1.kill_at -= base;
        }
        if self.apu.power_on_at != GBA_NO_STEP {
            self.apu.power_on_at = if self.apu.power_on_at >= base { self.apu.power_on_at - base } else { GBA_NO_STEP };
        }
        self.apu.dma_channels.last_update_cycle[0] -= base as i64;
        self.apu.dma_channels.last_update_cycle[1] -= base as i64;
    }

    pub fn timer_overflow_apu(&mut self, timer: usize) -> bool {
        self.timer_overflow_dma_channels(timer)
    }

    pub fn tick_frame_sequencer(&mut self) {
        const OBS: u32 = FRAME_SEQ_PERIOD as u32;
        self.ch1_settle();
        ch1_catchup_at(self, OBS);
        ch2_catchup_at(self, OBS);
        ch3_catchup_at(self, OBS);
        ch4_catchup_at(self, OBS);
        if self.apu.frame_sequencer_stage == PSG_SEQ_SKIP {
            self.apu.frame_sequencer_stage = 0;
            self.apu.first_half_of_length_period = false;
            self.scheduler.schedule(FRAME_SEQ_PERIOD, EventType::ApuFrameSeq);
            return;
        }
        if self.apu.frame_sequencer_stage == PSG_SEQ_FIRST {
            self.apu.frame_sequencer_stage = 0;
        }
        // A step while the CPU is halted ends channel 1's slow shift-0 timing
        // (ch1_s0_kill_at); the skipped edge above does not count. AGB SP:
        // payloads/s0path.s and s0trig.s halt across a step and leave it;
        // s0long.s's halts end before the first step (12320 < 16384 cycles),
        // and its no-halt spins stay on it.
        if self.cpu.halted() {
            self.apu.channel1.s0_slow = false;
        }
        psg_seq_step(self);
        self.scheduler.schedule(FRAME_SEQ_PERIOD, EventType::ApuFrameSeq);
    }

    #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
    pub fn queue_frame(&mut self, out_l: i16, out_r: i16) {
        let pos = self.apu.buffer_pos;
        self.apu.buffer[pos] = out_l;
        self.apu.buffer[pos + 1] = out_r;
        self.apu.buffer_pos += 2;
        if self.apu.buffer_pos >= APU_BUFFER_SIZE {
            if self.apu.master_muted {
                for i in 0..APU_BUFFER_SIZE {
                    self.apu.buffer[i] = 0i16;
                }
            } else if self.apu.master_volume_factor != 256 {
                let vf = self.apu.master_volume_factor;
                for i in 0..APU_BUFFER_SIZE {
                    self.apu.buffer[i] = (((self.apu.buffer[i] as i32) * vf) >> 8) as i16;
                }
            }
            let mut queue_len = APU_BUFFER_SIZE;
            if self.apu.turbo {
                if self.apu.pitch_correct_ff && !self.apu.silent {
                    self.ensure_stretch();
                    let apu = &mut self.apu;
                    let mut i = 0usize;
                    while i < APU_BUFFER_SIZE {
                        let (l, r) = (apu.buffer[i] as f32, apu.buffer[i + 1] as f32);
                        apu.stretch.as_mut().unwrap().push(l, r);
                        i += 2;
                    }
                    let mut o = 0usize;
                    for _f in 0..(APU_BUFFER_SIZE / 4) {
                        let (l, r) = apu.stretch.as_mut().unwrap().pull();
                        apu.buffer[o] = l.clamp(-32768.0f32, 32767.0f32) as i16;
                        apu.buffer[o + 1] = r.clamp(-32768.0f32, 32767.0f32) as i16;
                        o += 2;
                    }
                    queue_len = o;
                } else {
                    let apu = &mut self.apu;
                    apu.stretch_engaged = false;
                    let mut o = 0usize;
                    let mut i = 0usize;
                    while i < APU_BUFFER_SIZE {
                        apu.buffer[o] = apu.buffer[i];
                        apu.buffer[o + 1] = apu.buffer[i + 1];
                        o += 2;
                        i += 4;
                    }
                    queue_len = o;
                }
            } else {
                self.apu.stretch_engaged = false;
            }
            if let Some(mut f) = audio_dump_dest() {
                // native-endian int16s, then a flush
                use std::io::Write;
                let mut bytes: Vec<u8> = Vec::with_capacity(queue_len * 2);
                for i in 0..queue_len {
                    bytes.extend_from_slice(&self.apu.buffer[i].to_ne_bytes());
                }
                let _ = f.write_all(&bytes);
                let _ = f.flush();
            }
            if self.apu.owns_audio {
                if !self.apu.sync {
                    audio_clear();
                }
                while audio_queued() > APU_SYNC_BACKSTOP_BYTES {
                    audio_wait(1);
                }
                audio_put_s16(&self.apu.buffer[..queue_len]);
            }
            self.apu.buffer_pos = 0;
        }
    }

    pub fn audio_out_push(&self, left: f32, right: f32) {
        crate::common::web_audio::append_audio_sample(left, right);
    }

    pub fn get_sample(&mut self) {
        if self.apu.silent {
            // Nobody hears it, so no catch-up or mix: every reader catches a
            // channel up first. But a shift-0 stop in flight is observed here as
            // a mixing sample would: ch1_settle switches the channel off without
            // catching up, freezing its duty phase where the last observer left it.
            if self.apu.channel1.kill_at != GBA_NO_STEP {
                self.ch1_settle();
                if self.apu.channel1.enabled {
                    ch1_catchup_at(self, APU_SAMPLE_PERIOD as u32);
                }
            }
            self.apu.stretch_engaged = false;
            #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
            {
                if !self.apu.lookahead {
                    self.queue_frame(0, 0);
                }
            }
            self.scheduler.schedule(APU_SAMPLE_PERIOD, EventType::ApuSample);
            return;
        }
        const OBS: u32 = APU_SAMPLE_PERIOD as u32;
        self.ch1_settle();
        if self.apu.channel1.enabled {
            ch1_catchup_at(self, OBS);
        }
        if self.apu.channel2.enabled {
            ch2_catchup_at(self, OBS);
        }
        if self.apu.channel3.enabled {
            ch3_catchup_at(self, OBS);
        }
        if self.apu.channel4.enabled {
            ch4_catchup_at(self, OBS);
        }
        let apu = &self.apu;
        let ch1 = if apu.channel_mask[0] { apu.channel1.sq_get_amplitude() } else { 0i16 };
        let ch2 = if apu.channel_mask[1] { apu.channel2.sq_get_amplitude() } else { 0i16 };
        let ch3 = if apu.channel_mask[2] { apu.channel3.ch3_get_amplitude() } else { 0i16 };
        let ch4 = if apu.channel_mask[3] { apu.channel4.ch4_get_amplitude() } else { 0i16 };
        // GBATEK SOUNDCNT_H bits 0-1: 25 / 50 / 100%, 3 "Prohibited", taken as
        // silence (assumed).
        let psg_muted = apu.soundcnt_h.sound_volume() == 3;
        let l = apu.soundcnt_l;
        let psg_sound_left: i16 = if psg_muted {
            0i16
        } else {
            ch1 * (l.channel_1_left() as i16)
                + ch2 * (l.channel_2_left() as i16)
                + ch3 * (l.channel_3_left() as i16)
                + ch4 * (l.channel_4_left() as i16)
        };
        let psg_sound_right: i16 = if psg_muted {
            0i16
        } else {
            ch1 * (l.channel_1_right() as i16)
                + ch2 * (l.channel_2_right() as i16)
                + ch3 * (l.channel_3_right() as i16)
                + ch4 * (l.channel_4_right() as i16)
        };
        // Each side sums its own channels (GBATEK SOUNDCNT_L bits 8-11 right,
        // 12-15 left) and scales by its own master volume, the NR50 rule
        // (V + 1) / 8: 0 is an eighth, not silence (Pan Docs). Unmeasured on the
        // AGB SP (payloads/psgvol.s needs the microphone).
        let shift: u16 = if psg_muted { 5 } else { 5 - apu.soundcnt_h.sound_volume() };
        let psg_left = ((psg_sound_left as i32) * ((l.left_volume() as i32) + 1)) >> shift;
        let psg_right = ((psg_sound_right as i32) * ((l.right_volume() as i32) + 1)) >> shift;
        let (mut raw_dma_a, mut raw_dma_b) = self.dma_channels_get_amplitude();
        let mp2k_subst = self.mp2k_hle
            && self.mp2k.is_some()
            && self.mp2k_ref().engaged
            && !self.mp2k_ref().fifo_foreign
            && self.mixer_live();
        let mp2k_watch = self.mp2k_hle
            && self.mp2k.is_some()
            && self.mp2k_ref().engaged
            && self.mp2k_ref().fifo_foreign
            && self.mixer_live()
            && self.mp2k_ref().unlatch_watch;
        #[cfg(feature = "mp2kwav")]
        {
            // The game's own FIFO output for A/B calibration, over the same span as
            // the HLE capture; with the HLE disabled, the whole run
            if !(self.mp2k_hle && self.mp2k.is_some())
                || mp2k_subst
                || mp2k_watch
                || (self.gs_bon.is_some() && self.gs_bon_ref().engaged)
            {
                REAL_DMA_CAPTURE.with(|c| {
                    let mut c = c.borrow_mut();
                    c.push(raw_dma_a);
                    c.push(raw_dma_b);
                });
            }
        }
        let mut fine_a = 0.0f32;
        let mut fine_b = 0.0f32;
        if mp2k_subst {
            let (hl, hr) = self.render_sample();
            let m = self.mp2k();
            m.real_abs_a += (raw_dma_a as isize).abs() as i64;
            m.real_abs_b += (raw_dma_b as isize).abs() as i64;
            m.hle_abs_l += (hl as isize).abs() as i64;
            m.hle_abs_r += (hr as isize).abs() as i64;
            m.ab_n += 1;
            if m.overlay_hold > 0 {
                // Overlay passthrough (on_frame): emit the real stream, keep rendering
                #[cfg(feature = "mp2kwav")]
                {
                    // The capture reflects what is actually emitted
                    MP2K_WAV_CAPTURE.with(|c| {
                        let mut c = c.borrow_mut();
                        if c.len() >= 2 {
                            let n = c.len();
                            c[n - 2] = raw_dma_a;
                            c[n - 1] = raw_dma_b;
                        }
                    });
                }
            } else {
                raw_dma_a = hl;
                raw_dma_b = hr;
                fine_a = m.fine_a - hl as f32;
                fine_b = m.fine_b - hr as f32;
            }
        } else if mp2k_watch {
            let (hl, hr) = self.render_sample();
            let m = self.mp2k();
            m.real_abs_a += (raw_dma_a as isize).abs() as i64;
            m.real_abs_b += (raw_dma_b as isize).abs() as i64;
            m.hle_abs_l += (hl as isize).abs() as i64;
            m.hle_abs_r += (hr as isize).abs() as i64;
            m.ab_n += 1;
            #[cfg(feature = "mp2kwav")]
            {
                // The capture reflects what is actually emitted (the real stream)
                MP2K_WAV_CAPTURE.with(|c| {
                    let mut c = c.borrow_mut();
                    if c.len() >= 2 {
                        let n = c.len();
                        c[n - 2] = raw_dma_a;
                        c[n - 1] = raw_dma_b;
                    }
                });
            }
        } else if let Some((hl, hr)) = self.bon_sample() {
            raw_dma_a = hl;
            raw_dma_b = hr;
        }
        let apu = &self.apu;
        let h = apu.soundcnt_h;
        let dma_a = if apu.channel_mask[4] { raw_dma_a } else { 0i16 };
        let dma_b = if apu.channel_mask[5] { raw_dma_b } else { 0i16 };
        let dma_a_scaled = (dma_a as i32) << h.dma_sound_a_volume();
        let dma_b_scaled = (dma_b as i32) << h.dma_sound_b_volume();
        let dma_left = dma_a_scaled * (h.dma_sound_a_left() as i32) + dma_b_scaled * (h.dma_sound_b_left() as i32);
        let dma_right = dma_a_scaled * (h.dma_sound_a_right() as i32) + dma_b_scaled * (h.dma_sound_b_right() as i32);
        let fine_ga = if apu.channel_mask[4] { (1i32 << h.dma_sound_a_volume()) as f32 } else { 0.0f32 };
        let fine_gb = if apu.channel_mask[5] { (1i32 << h.dma_sound_b_volume()) as f32 } else { 0.0f32 };
        let fine_left =
            fine_a * fine_ga * (h.dma_sound_a_left() as f32) + fine_b * fine_gb * (h.dma_sound_b_left() as f32);
        let fine_right =
            fine_a * fine_ga * (h.dma_sound_a_right() as f32) + fine_b * fine_gb * (h.dma_sound_b_right() as f32);
        // The level field is bits 1-9 (GBATEK "Bias Level (Default=100h)", the
        // register's 200h), so it counts twice in the 10-bit sum: 200h centres
        // the DAC's 0..3FFh on a DMA channel's full swing. Taken as 100h it clips
        // DirectSound's negative peaks past -64 x4.
        let bias = (apu.soundbias.bias_level() as i32) << 1;
        // SOUNDBIAS bits 14-15 (GBATEK: 9 bits at 32.768 kHz down to 6 at
        // 262.144 kHz) mask the low bits of the biased 10-bit sum, one bit more
        // than GBATEK's table at each step. Assumed (inaudible).
        let dac_mask = 0x3FFi32 & !(((1isize << (apu.soundbias.amplitude_resolution() as isize)) - 1) as i32);
        // Stop mode halts the clock, so no fresh output (GBATEK; Golden Sun
        // leaves SOUNDCNT_X on and relies on it). Only the output is gated: the
        // scheduler runs on for the keypad wake IRQ.
        let stopped = self.cpu.stopped;
        let total_left: i16 =
            if stopped { 0i16 } else { (((psg_left + dma_left + bias).clamp(0, 0x3FF) & dac_mask) - bias) as i16 };
        let total_right: i16 =
            if stopped { 0i16 } else { (((psg_right + dma_right + bias).clamp(0, 0x3FF) & dac_mask) - bias) as i16 };
        let emit_left = if stopped { 0.0f32 } else { ((total_left as f32) + fine_left) * 32.0f32 };
        let emit_right = if stopped { 0.0f32 } else { ((total_right as f32) + fine_right) * 32.0f32 };
        #[cfg(not(target_arch = "wasm32"))]
        {
            if gba_audio_dump_on() {
                if gba_audio_dump_fine() {
                    gba_audio_dump_write(
                        emit_left.clamp(-32768.0f32, 32767.0f32) as i16,
                        emit_right.clamp(-32768.0f32, 32767.0f32) as i16,
                    );
                } else {
                    gba_audio_dump_write(total_left, total_right);
                }
            }
        }
        #[cfg(feature = "test_harness")]
        {
            let _ = (emit_left, emit_right);
        }
        #[cfg(all(not(feature = "test_harness"), target_arch = "wasm32"))]
        {
            let sl = emit_left / 32768.0f32;
            let sr = emit_right / 32768.0f32;
            if !self.apu.turbo {
                self.apu.stretch_engaged = false;
                self.audio_out_push(sl, sr);
            } else if self.apu.pitch_correct_ff {
                self.ensure_stretch();
                self.apu.stretch.as_mut().unwrap().push(sl, sr);
                self.apu.turbo_parity = !self.apu.turbo_parity;
                if self.apu.turbo_parity {
                    let (ol, orr) = self.apu.stretch.as_mut().unwrap().pull();
                    self.audio_out_push(ol, orr);
                }
            } else {
                self.apu.stretch_engaged = false;
                self.apu.turbo_parity = !self.apu.turbo_parity;
                if self.apu.turbo_parity {
                    self.audio_out_push(sl, sr);
                }
            }
        }
        #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
        {
            let mut out_l = emit_left.clamp(-32768.0f32, 32767.0f32) as i16;
            let mut out_r = emit_right.clamp(-32768.0f32, 32767.0f32) as i16;
            if self.apu.audio_lowpass {
                let apu = &mut self.apu;
                apu.lp_left += AUDIO_LOWPASS_ALPHA * ((out_l as f32) - apu.lp_left);
                apu.lp_right += AUDIO_LOWPASS_ALPHA * ((out_r as f32) - apu.lp_right);
                out_l = apu.lp_left.clamp(-32768.0f32, 32767.0f32) as i16;
                out_r = apu.lp_right.clamp(-32768.0f32, 32767.0f32) as i16;
            }
            self.queue_frame(out_l, out_r);
        }
        self.scheduler.schedule(APU_SAMPLE_PERIOD, EventType::ApuSample);
    }

    /// Unused and write-only bits read 0 (mGBA suite I/O read tests).
    pub fn gba_psg_read(&mut self, address: u32) -> u8 {
        let nr = GBA_PSG_NR[(address - 0x60) as usize] as isize;
        if nr < 0 {
            return 0u8;
        }
        let mut result = psg_read_bits(self, nr);
        let ch3 = &self.apu.channel3;
        if nr == NR30 {
            result = result | (ch3.wave_ram_bank << 6) | (if ch3.wave_ram_dimension { 0x20u8 } else { 0u8 });
        } else if nr == NR32 {
            result |= if ch3.volume_force { 0x80u8 } else { 0u8 };
        }
        result
    }

    pub fn apu_read(&mut self, io_addr: u32) -> u8 {
        if (WAVE_RAM_LOW..=WAVE_RAM_HIGH).contains(&io_addr) {
            ch3_wave_read(self, (io_addr - WAVE_RAM_LOW) as isize)
        } else if psg_in_range(io_addr) {
            self.gba_psg_read(io_addr)
        } else if dma_channels_in_range(io_addr) {
            self.dma_channels_read(io_addr)
        } else {
            match io_addr {
                0x80..=0x81 => read(self.apu.soundcnt_l, (io_addr & 1) as usize),
                0x82..=0x83 => read(self.apu.soundcnt_h, (io_addr & 1) as usize),
                0x84 => {
                    self.ch1_settle();
                    let apu = &self.apu;
                    (if apu.sound_enabled { 0x80u8 } else { 0u8 })
                        | (if apu.channel4.enabled { 0b1000u8 } else { 0u8 })
                        | (if apu.channel3.enabled { 0b0100u8 } else { 0u8 })
                        | (if apu.channel2.enabled { 0b0010u8 } else { 0u8 })
                        | (if apu.channel1.enabled { 0b0001u8 } else { 0u8 })
                }
                0x85..=0x87 => 0u8,
                0x88..=0x89 => read(self.apu.soundbias, (io_addr & 1) as usize),
                0x8A | 0x8B => 0u8,
                _ => self.read_open_bus_value(io_addr),
            }
        }
    }

    pub fn apu_write(&mut self, io_addr: u32, value: u8) {
        if !(self.apu.sound_enabled
            || (0x82..=0x89).contains(&io_addr)
            || (WAVE_RAM_LOW..=WAVE_RAM_HIGH).contains(&io_addr))
        {
            return;
        }
        if ch1_in_range(io_addr) {
            self.ch1_settle();
            ch1_catchup(self);
        } else if ch2_in_range(io_addr) {
            ch2_catchup(self);
        } else if ch3_in_range(io_addr) {
            ch3_catchup(self);
        } else if ch4_in_range(io_addr) {
            ch4_catchup(self);
        } else if io_addr == 0x84 {
            self.ch1_settle();
            self.apu_catchup_all();
        }
        if psg_in_range(io_addr) {
            let nr = GBA_PSG_NR[(io_addr - 0x60) as usize] as isize;
            if nr >= 0 {
                psg_write_reg(self, nr, value);
            }
        } else if (WAVE_RAM_LOW..=WAVE_RAM_HIGH).contains(&io_addr) {
            ch3_wave_write(self, (io_addr - WAVE_RAM_LOW) as isize, value);
        } else if dma_channels_in_range(io_addr) {
            self.dma_channels_write(io_addr, value);
        } else {
            match io_addr {
                0x80 => {
                    self.apu.soundcnt_l = SoundcntL((self.apu.soundcnt_l.0 & 0xFF00u16) | ((value as u16) & 0x77u16));
                }
                0x81 => {
                    self.apu.soundcnt_l = SoundcntL((self.apu.soundcnt_l.0 & 0x00FFu16) | ((value as u16) << 8));
                }
                0x82 => {
                    self.apu.soundcnt_h = SoundcntH((self.apu.soundcnt_h.0 & 0xFF00u16) | ((value as u16) & 0x0Fu16));
                }
                0x83 => {
                    if bit(value, 3) {
                        self.fifo_reset(0, true);
                    }
                    if bit(value, 7) {
                        self.fifo_reset(1, true);
                    }
                    self.apu.soundcnt_h =
                        SoundcntH((self.apu.soundcnt_h.0 & 0x00FFu16) | (((value as u16) & 0x77u16) << 8));
                }
                0x84 => {
                    if (value & 0x80) == 0 && self.apu.sound_enabled {
                        for addr in 0x60u32..0x82u32 {
                            self.apu_write(addr, 0x00u8);
                        }
                        // Power-off resets the channels' phase, stops their timers
                        // and noise divisor, and drops the sweep's shadow frequency;
                        // wave RAM survives (Pan Docs, Power Control; SameSuite
                        // channel_1 / channel_2 bracket every subtest with an off/on).
                        let apu = &mut self.apu;
                        apu.sound_enabled = false;
                        apu.channel1.wave_duty_position = 0;
                        apu.channel2.wave_duty_position = 0;
                        apu.channel3.wave_ram_position = 0;
                        apu.channel1.next_step = GBA_NO_STEP;
                        apu.channel2.next_step = GBA_NO_STEP;
                        apu.channel3.next_step = GBA_NO_STEP;
                        apu.channel4.next_step = GBA_NO_STEP;
                        apu.channel4.div_next = GBA_NO_STEP;
                        apu.channel4.div_counter = 0;
                        apu.channel1.frequency_shadow = 0;
                        if FIFO_MASTER_RESET {
                            self.fifo_reset(0, false);
                            self.fifo_reset(1, false);
                        }
                    } else if (value & 0x80) > 0 && !self.apu.sound_enabled {
                        self.apu.sound_enabled = true;
                        // Pan Docs, Power Control: power-on clears the wave sample
                        // buffer, which CH3 emits through its trigger's start-up delay.
                        self.apu.channel3.wave_ram_sample_buffer = 0;
                        // The 512 Hz clock runs on; the sequencer restarts at step 0
                        // under the DMG power-on rule (an edge less than half a period
                        // away is skipped), so the first step comes 16384..49151
                        // cycles after the write. AGB SP: payloads/fsfirst.s notes die
                        // 16921..48031 cycles after a master-on; payloads/psgfirst.s's
                        // first ch2 notes live 15 or 16 steps. The 2 MHz / 1 MHz
                        // dividers restart on the first 4 MHz edge after the write ("at
                        // or after" fails dbsuite sweeptrig.s).
                        let at = self.scheduler.cycles + 1;
                        let anchor = at + ((PSG_S0_APU_PHASE + 4 - ((at & 3) as u32)) & 3) as CycleCount;
                        self.apu.channel1.s0_anchor = (anchor & 31) as u8;
                        self.apu.channel1.sweep_armed = true;
                        self.apu.channel1.s0_slow = true;
                        self.apu.channel1.s0_after_shift = 0;
                        let e = self.scheduler.pending_at(EventType::ApuFrameSeq);
                        let move_ = (anchor + PSG_SEQ_GRID as CycleCount - e) & 15;
                        if move_ != 0 {
                            self.scheduler.clear(EventType::ApuFrameSeq);
                            let c = (e + move_ - self.scheduler.cycles) as isize;
                            self.scheduler.schedule(c, EventType::ApuFrameSeq);
                        }
                        let to_edge = e + move_ - self.scheduler.cycles;
                        let skip = to_edge < (FRAME_SEQ_PERIOD / 2) as CycleCount;
                        let apu = &mut self.apu;
                        apu.frame_sequencer_stage = if skip { PSG_SEQ_SKIP } else { PSG_SEQ_FIRST };
                        apu.first_half_of_length_period = skip;
                        apu.power_on_at = self.scheduler.cycles;
                        apu.channel1.length_counter = 0;
                        apu.channel2.length_counter = 0;
                        apu.channel3.length_counter = 0;
                        apu.channel4.length_counter = 0;
                    }
                }
                0x85 => {}
                0x88..=0x89 => write(&mut self.apu.soundbias, value, (io_addr & 1) as usize),
                0xA8..=0xAF => {}
                _ => {}
            }
        }
    }
}
