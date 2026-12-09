//! Port of `src/dingbat/gba/apu.nim`: the GBA APU master.

use super::*;
use crate::common::timestretch::*;

pub const APU_CHANNELS: isize = 2;
pub const APU_BUFFER_SIZE: isize = 256;
pub const APU_SYNC_AHEAD_BYTES: u32 = 2048u32;
pub const APU_SYNC_BACKSTOP_BYTES: u32 = 16384u32;
pub const FRAME_SEQ_RATE: isize = 512;
pub const FRAME_SEQ_PERIOD: isize = CPU_CLOCK_SPEED / FRAME_SEQ_RATE;
pub const AUDIO_LOWPASS_ALPHA: f32 = 0.90f32;

// PORT: emscripten's `import ../common/web_audio` is
// `crate::common::web_audio`, called through audio_out_push.

#[cfg(not(target_arch = "wasm32"))]
mod gba_audio_dump {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::io::Write;

    thread_local! {
        pub static gba_audio_dump_file: RefCell<Option<std::fs::File>> = const { RefCell::new(None) };
        pub static gba_audio_dump_on: Cell<bool> = const { Cell::new(false) };
        pub static gba_audio_dump_fine: Cell<bool> = const { Cell::new(false) };
        pub static gba_audio_dump_claimed: Cell<bool> = const { Cell::new(false) };
        pub static gba_audio_dump_pending: Cell<isize> = const { Cell::new(0) };
    }

    pub fn gba_audio_dump_claim() {
        if gba_audio_dump_claimed.get() {
            return;
        }
        gba_audio_dump_claimed.set(true);
        let path = std::env::var("DINGBAT_GBA_AUDIO_DUMP").unwrap_or_default();
        if path.len() > 0 {
            // PORT: Nim's open(path, fmWrite) raises on failure; this panics.
            let f = std::fs::File::create(&path).expect("DINGBAT_GBA_AUDIO_DUMP: cannot open");
            gba_audio_dump_file.with_borrow_mut(|x| *x = Some(f));
            gba_audio_dump_on.set(true);
            gba_audio_dump_fine.set(std::env::var("DINGBAT_GBA_AUDIO_DUMP_FINE").unwrap_or_default() == "1");
        }
    }

    pub fn gba_audio_dump_write(left: i16, right: i16) {
        let mut frame: [i16; 2] = [0; 2];
        frame[0] = left;
        frame[1] = right;
        let mut bytes = [0u8; 4];
        bytes[0..2].copy_from_slice(&frame[0].to_ne_bytes());
        bytes[2..4].copy_from_slice(&frame[1].to_ne_bytes());
        gba_audio_dump_file.with_borrow_mut(|f| {
            if let Some(f) = f.as_mut() {
                let _ = f.write_all(&bytes);
            }
        });
        gba_audio_dump_pending.set(gba_audio_dump_pending.get() + 1);
        if gba_audio_dump_pending.get() >= APU_SAMPLE_RATE {
            gba_audio_dump_pending.set(0);
            gba_audio_dump_file.with_borrow_mut(|f| {
                if let Some(f) = f.as_mut() {
                    let _ = f.flush();
                }
            });
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub use gba_audio_dump::*;

pub fn new_apu(gba: &mut Gba) -> APU {
    let mut result = APU::default();
    result.soundcnt_l = SOUNDCNT_L(0);
    result.soundcnt_h = SOUNDCNT_H(0);
    result.sound_enabled = false;
    result.soundbias = SOUNDBIAS(0x200u16);
    result.buffer_pos = 0;
    result.frame_sequencer_stage = 0;
    result.power_on_at = GBA_NO_STEP;
    result.first_half_of_length_period = false;
    result.sync = true;
    result.channel_mask = [true, true, true, true, true, true];
    result.master_volume_factor = 256;
    result.buffer = vec![0i16; APU_BUFFER_SIZE as usize];
    result.channel1 = new_psg_square_sweep();
    result.channel2 = new_psg_square();
    result.channel3 = new_psg_wave(2);
    result.channel4 = new_psg_noise();
    result.dma_channels = new_dma_channels(gba);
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
        if audio_open(sfS16, APU_SAMPLE_RATE, true) {
            result.owns_audio = true;
        } else {
            eprintln!("Warning: failed to open audio device");
            result.owns_audio = false;
        }
    }
    // PORT: Nim runs these two on the new APU before the caller stores it in
    // gba.apu; here it is installed for the calls and taken back out (the
    // caller assigns it straight back).
    gba.apu = result;
    tick_frame_sequencer(gba);
    get_sample(gba);
    core::mem::take(&mut gba.apu)
}

// PORT: Nim `toggle_sync(apu: APU)` (name settled in PORT_NOTES).
pub fn toggle_sync_apu(gba: &mut Gba) {
    gba.apu.sync = !gba.apu.sync;
}

pub fn set_master_volume(gba: &mut Gba, volume: isize, mute: bool) {
    gba.apu.master_volume_factor = (volume.clamp(0, 100) * 256 / 100) as i32;
    gba.apu.master_muted = mute;
}

pub fn set_audio_lowpass(gba: &mut Gba, on: bool) {
    if !on {
        gba.apu.lp_left = 0.0;
        gba.apu.lp_right = 0.0;
    }
    gba.apu.audio_lowpass = on;
}

pub fn set_fifo_interp(gba: &mut Gba, on: bool) {
    gba.apu.dma_channels.fifo_interp = on;
}

pub fn set_pitch_correct_ff(gba: &mut Gba, on: bool) {
    gba.apu.pitch_correct_ff = on;
}

#[inline]
pub fn ensure_stretch(gba: &mut Gba) {
    let apu = &mut gba.apu;
    if !apu.stretch_engaged {
        if apu.stretch.is_none() {
            apu.stretch = Some(Box::new(new_time_stretch()));
        } else {
            apu.stretch.as_mut().unwrap().reset();
        }
        apu.stretch_engaged = true;
    }
}

pub fn audio_ahead(gba: &mut Gba) -> bool {
    #[cfg(any(feature = "test_harness", target_arch = "wasm32"))]
    {
        let _ = gba;
        false
    }
    #[cfg(not(any(feature = "test_harness", target_arch = "wasm32")))]
    {
        gba.apu.sync && gba.apu.owns_audio && audio_queued() > APU_SYNC_AHEAD_BYTES
    }
}

#[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
mod audio_dump {
    use super::*;
    use std::cell::{Cell, RefCell};

    thread_local! {
        pub static audio_dump_file: RefCell<Option<std::fs::File>> = const { RefCell::new(None) };
        pub static audio_dump_checked: Cell<bool> = const { Cell::new(false) };
    }

    // PORT: Nim returns the File (nil when off); this returns whether it is
    // open, and the writer reaches it through `audio_dump_file`.
    pub fn audio_dump_dest() -> bool {
        if !audio_dump_checked.get() {
            audio_dump_checked.set(true);
            let path = std::env::var("DINGBAT_AUDIO_DUMP").unwrap_or_default();
            if path.len() > 0 {
                // PORT: Nim's open(path, fmWrite) raises on failure; this panics.
                let f = std::fs::File::create(&path).expect("DINGBAT_AUDIO_DUMP: cannot open");
                audio_dump_file.with_borrow_mut(|x| *x = Some(f));
            }
        }
        audio_dump_file.with_borrow(|x| x.is_some())
    }

    pub fn audio_queued_bytes(gba: &mut Gba) -> u32 {
        if gba.apu.owns_audio { audio_queued() } else { 0 }
    }
}
#[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
pub use audio_dump::*;

#[inline]
pub fn apu_catchup_all(gba: &mut Gba) {
    ch1_catchup(gba);
    ch2_catchup(gba);
    ch3_catchup(gba);
    ch4_catchup(gba);
}

#[inline]
pub fn apu_next_step(gba: &mut Gba) -> CycleCount {
    let apu = &gba.apu;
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
pub fn apu_rebase(gba: &mut Gba, base: CycleCount) {
    macro_rules! adj {
        ($ch:expr) => {
            if $ch.next_step != GBA_NO_STEP {
                $ch.next_step -= base;
            }
        };
    }
    adj!(gba.apu.channel1);
    adj!(gba.apu.channel2);
    adj!(gba.apu.channel3);
    adj!(gba.apu.channel4);
    if gba.apu.channel4.div_next != GBA_NO_STEP {
        gba.apu.channel4.div_next -= base;
    }
    gba.apu.channel1.last_step_at = GBA_NO_STEP;
    gba.apu.channel2.last_step_at = GBA_NO_STEP;
    ch1_settle(gba);
    if gba.apu.channel1.kill_at != GBA_NO_STEP {
        gba.apu.channel1.kill_at -= base;
    }
    if gba.apu.power_on_at != GBA_NO_STEP {
        gba.apu.power_on_at =
            if gba.apu.power_on_at >= base { gba.apu.power_on_at - base } else { GBA_NO_STEP };
    }
    gba.apu.dma_channels.last_update_cycle[0] -= base as i64;
    gba.apu.dma_channels.last_update_cycle[1] -= base as i64;
}

pub fn apu_park_steps(gba: &mut Gba) {
    gba.apu.channel1.next_step = GBA_NO_STEP;
    gba.apu.channel2.next_step = GBA_NO_STEP;
    gba.apu.channel3.next_step = GBA_NO_STEP;
    gba.apu.channel4.next_step = GBA_NO_STEP;
    gba.apu.channel4.div_next = GBA_NO_STEP;
}

// PORT: Nim `timer_overflow(apu: APU; timer)` (name settled in PORT_NOTES).
pub fn timer_overflow_apu(gba: &mut Gba, timer: isize) -> bool {
    timer_overflow_dma_channels(gba, timer)
}

pub fn tick_frame_sequencer(gba: &mut Gba) {
    const OBS: u32 = FRAME_SEQ_PERIOD as u32;
    ch1_settle(gba);
    ch1_catchup_at(gba, OBS);
    ch2_catchup_at(gba, OBS);
    ch3_catchup_at(gba, OBS);
    ch4_catchup_at(gba, OBS);
    if gba.apu.frame_sequencer_stage == PSG_SEQ_SKIP {
        gba.apu.frame_sequencer_stage = 0;
        gba.apu.first_half_of_length_period = false;
        gba.scheduler.schedule(FRAME_SEQ_PERIOD, etAPUFrameSeq);
        return;
    }
    if gba.apu.frame_sequencer_stage == PSG_SEQ_FIRST {
        gba.apu.frame_sequencer_stage = 0;
    }
    if halted(&gba.cpu) {
        gba.apu.channel1.s0_slow = false;
    }
    psg_seq_step(gba);
    gba.scheduler.schedule(FRAME_SEQ_PERIOD, etAPUFrameSeq);
}

#[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
pub fn queue_frame(gba: &mut Gba, out_l: i16, out_r: i16) {
    let pos = gba.apu.buffer_pos as usize;
    gba.apu.buffer[pos] = out_l;
    gba.apu.buffer[pos + 1] = out_r;
    gba.apu.buffer_pos += 2;
    if gba.apu.buffer_pos >= APU_BUFFER_SIZE {
        if gba.apu.master_muted {
            for i in 0..APU_BUFFER_SIZE as usize {
                gba.apu.buffer[i] = 0i16;
            }
        } else if gba.apu.master_volume_factor != 256 {
            let vf = gba.apu.master_volume_factor;
            for i in 0..APU_BUFFER_SIZE as usize {
                gba.apu.buffer[i] = (((gba.apu.buffer[i] as i32) * vf) >> 8) as i16;
            }
        }
        let mut queue_len = APU_BUFFER_SIZE;
        if gba.apu.turbo {
            if gba.apu.pitch_correct_ff && !gba.apu.silent {
                ensure_stretch(gba);
                let apu = &mut gba.apu;
                let mut i = 0usize;
                while i < APU_BUFFER_SIZE as usize {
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
                queue_len = o as isize;
            } else {
                let apu = &mut gba.apu;
                apu.stretch_engaged = false;
                let mut o = 0usize;
                let mut i = 0usize;
                while i < APU_BUFFER_SIZE as usize {
                    apu.buffer[o] = apu.buffer[i];
                    apu.buffer[o + 1] = apu.buffer[i + 1];
                    o += 2;
                    i += 4;
                }
                queue_len = o as isize;
            }
        } else {
            gba.apu.stretch_engaged = false;
        }
        let dump = audio_dump_dest();
        if dump {
            // PORT: Nim `dump.writeBuffer(addr apu.buffer[0], queue_len * 2)`
            // (native-endian int16s), then flushFile.
            use std::io::Write;
            let mut bytes: Vec<u8> = Vec::with_capacity(queue_len as usize * 2);
            for i in 0..queue_len as usize {
                bytes.extend_from_slice(&gba.apu.buffer[i].to_ne_bytes());
            }
            audio_dump_file.with_borrow_mut(|f| {
                if let Some(f) = f.as_mut() {
                    let _ = f.write_all(&bytes);
                    let _ = f.flush();
                }
            });
        }
        if gba.apu.owns_audio {
            if !gba.apu.sync {
                audio_clear();
            }
            while audio_queued() > APU_SYNC_BACKSTOP_BYTES {
                audio_wait(1);
            }
            // PORT: Nim `audio_put(addr apu.buffer[0], queue_len * sizeof(int16))` (bytes).
            audio_put_s16(&gba.apu.buffer[..queue_len as usize]);
        }
        gba.apu.buffer_pos = 0;
    }
}

// PORT: no Nim counterpart; the wasm path's `appendAudioSample`, as gb/apu.rs.
pub fn audio_out_push(_gba: &mut Gba, left: f32, right: f32) {
    crate::common::web_audio::append_audio_sample(left, right);
}

pub fn get_sample(gba: &mut Gba) {
    if gba.apu.silent {
        if gba.apu.channel1.kill_at != GBA_NO_STEP {
            ch1_settle(gba);
            if gba.apu.channel1.enabled {
                ch1_catchup_at(gba, APU_SAMPLE_PERIOD as u32);
            }
        }
        gba.apu.stretch_engaged = false;
        #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
        {
            if !gba.apu.lookahead {
                queue_frame(gba, 0, 0);
            }
        }
        gba.scheduler.schedule(APU_SAMPLE_PERIOD, etAPUSample);
        return;
    }
    const OBS: u32 = APU_SAMPLE_PERIOD as u32;
    ch1_settle(gba);
    if gba.apu.channel1.enabled {
        ch1_catchup_at(gba, OBS);
    }
    if gba.apu.channel2.enabled {
        ch2_catchup_at(gba, OBS);
    }
    if gba.apu.channel3.enabled {
        ch3_catchup_at(gba, OBS);
    }
    if gba.apu.channel4.enabled {
        ch4_catchup_at(gba, OBS);
    }
    let apu = &gba.apu;
    let ch1 = if apu.channel_mask[0] { sq_get_amplitude(&apu.channel1) } else { 0i16 };
    let ch2 = if apu.channel_mask[1] { sq_get_amplitude(&apu.channel2) } else { 0i16 };
    let ch3 = if apu.channel_mask[2] { ch3_get_amplitude(&apu.channel3) } else { 0i16 };
    let ch4 = if apu.channel_mask[3] { ch4_get_amplitude(&apu.channel4) } else { 0i16 };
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
    let shift: isize = if psg_muted { 5 } else { 5 - apu.soundcnt_h.sound_volume() as isize };
    let psg_left = ((psg_sound_left as i32) * ((l.left_volume() as i32) + 1)) >> shift;
    let psg_right = ((psg_sound_right as i32) * ((l.right_volume() as i32) + 1)) >> shift;
    let (mut raw_dma_a, mut raw_dma_b) = dma_channels_get_amplitude(gba);
    let mp2k_subst = gba.mp2k_hle
        && gba.mp2k.is_some()
        && gba.mp2k_ref().engaged
        && !gba.mp2k_ref().fifo_foreign
        && mixer_live(gba);
    let mp2k_watch = gba.mp2k_hle
        && gba.mp2k.is_some()
        && gba.mp2k_ref().engaged
        && gba.mp2k_ref().fifo_foreign
        && mixer_live(gba)
        && gba.mp2k_ref().unlatch_watch;
    #[cfg(feature = "mp2kwav")]
    {
        // The game's own FIFO output for A/B calibration, over the same span as
        // the HLE capture; with the HLE disabled, the whole run
        if !(gba.mp2k_hle && gba.mp2k.is_some())
            || mp2k_subst
            || mp2k_watch
            || (gba.gs_bon.is_some() && gba.gs_bon_ref().engaged)
        {
            realDmaCapture.with(|c| {
                let mut c = c.borrow_mut();
                c.push(raw_dma_a);
                c.push(raw_dma_b);
            });
        }
    }
    let mut fine_a = 0.0f32;
    let mut fine_b = 0.0f32;
    if mp2k_subst {
        let (hl, hr) = render_sample(gba);
        let m = gba.mp2k();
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
                mp2kWavCapture.with(|c| {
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
        let (hl, hr) = render_sample(gba);
        let m = gba.mp2k();
        m.real_abs_a += (raw_dma_a as isize).abs() as i64;
        m.real_abs_b += (raw_dma_b as isize).abs() as i64;
        m.hle_abs_l += (hl as isize).abs() as i64;
        m.hle_abs_r += (hr as isize).abs() as i64;
        m.ab_n += 1;
        #[cfg(feature = "mp2kwav")]
        {
            // The capture reflects what is actually emitted (the real stream)
            mp2kWavCapture.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() >= 2 {
                    let n = c.len();
                    c[n - 2] = raw_dma_a;
                    c[n - 1] = raw_dma_b;
                }
            });
        }
    } else if gba.mp2k_hle && gba.gs_bon.is_some() && gba.gs_bon_ref().engaged {
        let (hl, hr) = gs_render_sample(gba);
        raw_dma_a = hl;
        raw_dma_b = hr;
    }
    let apu = &gba.apu;
    let h = apu.soundcnt_h;
    let dma_a = if apu.channel_mask[4] { raw_dma_a } else { 0i16 };
    let dma_b = if apu.channel_mask[5] { raw_dma_b } else { 0i16 };
    let dma_a_scaled = (dma_a as i32) << h.dma_sound_a_volume();
    let dma_b_scaled = (dma_b as i32) << h.dma_sound_b_volume();
    let dma_left = dma_a_scaled * (h.dma_sound_a_left() as i32) + dma_b_scaled * (h.dma_sound_b_left() as i32);
    let dma_right =
        dma_a_scaled * (h.dma_sound_a_right() as i32) + dma_b_scaled * (h.dma_sound_b_right() as i32);
    let fine_ga = if apu.channel_mask[4] { (1i32 << (h.dma_sound_a_volume() as isize)) as f32 } else { 0.0f32 };
    let fine_gb = if apu.channel_mask[5] { (1i32 << (h.dma_sound_b_volume() as isize)) as f32 } else { 0.0f32 };
    let fine_left = fine_a * fine_ga * (h.dma_sound_a_left() as f32) + fine_b * fine_gb * (h.dma_sound_b_left() as f32);
    let fine_right =
        fine_a * fine_ga * (h.dma_sound_a_right() as f32) + fine_b * fine_gb * (h.dma_sound_b_right() as f32);
    let bias = (apu.soundbias.bias_level() as i32) << 1;
    let dac_mask = 0x3FFi32 & !(((1isize << (apu.soundbias.amplitude_resolution() as isize)) - 1) as i32);
    let stopped = gba.cpu.stopped;
    let total_left: i16 = if stopped {
        0i16
    } else {
        ((core::cmp::max(0i32, core::cmp::min(0x3FFi32, psg_left + dma_left + bias)) & dac_mask) - bias) as i16
    };
    let total_right: i16 = if stopped {
        0i16
    } else {
        ((core::cmp::max(0i32, core::cmp::min(0x3FFi32, psg_right + dma_right + bias)) & dac_mask) - bias) as i16
    };
    let emit_left = if stopped { 0.0f32 } else { ((total_left as f32) + fine_left) * 32.0f32 };
    let emit_right = if stopped { 0.0f32 } else { ((total_right as f32) + fine_right) * 32.0f32 };
    #[cfg(not(target_arch = "wasm32"))]
    {
        if gba_audio_dump_on.get() {
            if gba_audio_dump_fine.get() {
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
        if !gba.apu.turbo {
            gba.apu.stretch_engaged = false;
            audio_out_push(gba, sl, sr);
        } else if gba.apu.pitch_correct_ff {
            ensure_stretch(gba);
            gba.apu.stretch.as_mut().unwrap().push(sl, sr);
            gba.apu.turbo_parity = !gba.apu.turbo_parity;
            if gba.apu.turbo_parity {
                let (ol, orr) = gba.apu.stretch.as_mut().unwrap().pull();
                audio_out_push(gba, ol, orr);
            }
        } else {
            gba.apu.stretch_engaged = false;
            gba.apu.turbo_parity = !gba.apu.turbo_parity;
            if gba.apu.turbo_parity {
                audio_out_push(gba, sl, sr);
            }
        }
    }
    #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
    {
        let mut out_l = emit_left.clamp(-32768.0f32, 32767.0f32) as i16;
        let mut out_r = emit_right.clamp(-32768.0f32, 32767.0f32) as i16;
        if gba.apu.audio_lowpass {
            let apu = &mut gba.apu;
            apu.lp_left += AUDIO_LOWPASS_ALPHA * ((out_l as f32) - apu.lp_left);
            apu.lp_right += AUDIO_LOWPASS_ALPHA * ((out_r as f32) - apu.lp_right);
            out_l = apu.lp_left.clamp(-32768.0f32, 32767.0f32) as i16;
            out_r = apu.lp_right.clamp(-32768.0f32, 32767.0f32) as i16;
        }
        queue_frame(gba, out_l, out_r);
    }
    gba.scheduler.schedule(APU_SAMPLE_PERIOD, etAPUSample);
}

pub fn gba_psg_read(gba: &mut Gba, address: u32) -> u8 {
    let nr = GBA_PSG_NR[(address - 0x60) as usize] as isize;
    if nr < 0 {
        return 0u8;
    }
    let mut result = psg_read_bits(gba, nr);
    let ch3 = &gba.apu.channel3;
    if nr == NR30 {
        result = result | (ch3.wave_ram_bank << 6) | (if ch3.wave_ram_dimension { 0x20u8 } else { 0u8 });
    } else if nr == NR32 {
        result = result | (if ch3.volume_force { 0x80u8 } else { 0u8 });
    }
    result
}

// PORT: Nim `[]`(apu: APU; io_addr).
pub fn apu_read(gba: &mut Gba, io_addr: u32) -> u8 {
    if io_addr >= WAVE_RAM_LOW && io_addr <= WAVE_RAM_HIGH {
        ch3_wave_read(gba, (io_addr - WAVE_RAM_LOW) as isize)
    } else if psg_in_range(io_addr) {
        gba_psg_read(gba, io_addr)
    } else if dma_channels_in_range(io_addr) {
        dma_channels_read(gba, io_addr)
    } else {
        match io_addr {
            0x80..=0x81 => read(gba.apu.soundcnt_l, (io_addr & 1) as isize),
            0x82..=0x83 => read(gba.apu.soundcnt_h, (io_addr & 1) as isize),
            0x84 => {
                ch1_settle(gba);
                let apu = &gba.apu;
                (if apu.sound_enabled { 0x80u8 } else { 0u8 })
                    | (if apu.channel4.enabled { 0b1000u8 } else { 0u8 })
                    | (if apu.channel3.enabled { 0b0100u8 } else { 0u8 })
                    | (if apu.channel2.enabled { 0b0010u8 } else { 0u8 })
                    | (if apu.channel1.enabled { 0b0001u8 } else { 0u8 })
            }
            0x85 | 0x86 | 0x87 => 0u8,
            0x88..=0x89 => read(gba.apu.soundbias, (io_addr & 1) as isize),
            0x8A | 0x8B => 0u8,
            _ => read_open_bus_value(gba, io_addr),
        }
    }
}

// PORT: Nim `[]=`(apu: APU; io_addr; value).
pub fn apu_write(gba: &mut Gba, io_addr: u32, value: u8) {
    if !(gba.apu.sound_enabled
        || (io_addr >= 0x82 && io_addr <= 0x89)
        || (io_addr >= WAVE_RAM_LOW && io_addr <= WAVE_RAM_HIGH))
    {
        return;
    }
    if ch1_in_range(io_addr) {
        ch1_settle(gba);
        ch1_catchup(gba);
    } else if ch2_in_range(io_addr) {
        ch2_catchup(gba);
    } else if ch3_in_range(io_addr) {
        ch3_catchup(gba);
    } else if ch4_in_range(io_addr) {
        ch4_catchup(gba);
    } else if io_addr == 0x84 {
        ch1_settle(gba);
        apu_catchup_all(gba);
    }
    if psg_in_range(io_addr) {
        let nr = GBA_PSG_NR[(io_addr - 0x60) as usize] as isize;
        if nr >= 0 {
            psg_write_reg(gba, nr, value);
        }
    } else if io_addr >= WAVE_RAM_LOW && io_addr <= WAVE_RAM_HIGH {
        ch3_wave_write(gba, (io_addr - WAVE_RAM_LOW) as isize, value);
    } else if dma_channels_in_range(io_addr) {
        dma_channels_write(gba, io_addr, value);
    } else {
        match io_addr {
            0x80 => {
                gba.apu.soundcnt_l =
                    SOUNDCNT_L((gba.apu.soundcnt_l.0 & 0xFF00u16) | ((value as u16) & 0x77u16));
            }
            0x81 => {
                gba.apu.soundcnt_l = SOUNDCNT_L((gba.apu.soundcnt_l.0 & 0x00FFu16) | ((value as u16) << 8));
            }
            0x82 => {
                gba.apu.soundcnt_h =
                    SOUNDCNT_H((gba.apu.soundcnt_h.0 & 0xFF00u16) | ((value as u16) & 0x0Fu16));
            }
            0x83 => {
                if bit(value, 3) {
                    fifo_reset(gba, 0, true);
                }
                if bit(value, 7) {
                    fifo_reset(gba, 1, true);
                }
                gba.apu.soundcnt_h =
                    SOUNDCNT_H((gba.apu.soundcnt_h.0 & 0x00FFu16) | (((value as u16) & 0x77u16) << 8));
            }
            0x84 => {
                if (value & 0x80) == 0 && gba.apu.sound_enabled {
                    for addr in 0x60u32..=0x81u32 {
                        apu_write(gba, addr, 0x00u8);
                    }
                    let apu = &mut gba.apu;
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
                        fifo_reset(gba, 0, false);
                        fifo_reset(gba, 1, false);
                    }
                } else if (value & 0x80) > 0 && !gba.apu.sound_enabled {
                    gba.apu.sound_enabled = true;
                    gba.apu.channel3.wave_ram_sample_buffer = 0;
                    let at = gba.scheduler.cycles + 1;
                    let anchor = at + ((PSG_S0_APU_PHASE + 4 - ((at & 3) as u32)) & 3) as CycleCount;
                    gba.apu.channel1.s0_anchor = (anchor & 31) as u8;
                    gba.apu.channel1.sweep_armed = true;
                    gba.apu.channel1.s0_slow = true;
                    gba.apu.channel1.s0_after_shift = 0;
                    let e = gba.scheduler.pending_at(etAPUFrameSeq);
                    let move_ = (anchor + PSG_SEQ_GRID as CycleCount - e) & 15;
                    if move_ != 0 {
                        gba.scheduler.clear(etAPUFrameSeq);
                        let c = (e + move_ - gba.scheduler.cycles) as isize;
                        gba.scheduler.schedule(c, etAPUFrameSeq);
                    }
                    let to_edge = e + move_ - gba.scheduler.cycles;
                    let skip = to_edge < (FRAME_SEQ_PERIOD / 2) as CycleCount;
                    let apu = &mut gba.apu;
                    apu.frame_sequencer_stage = if skip { PSG_SEQ_SKIP } else { PSG_SEQ_FIRST };
                    apu.first_half_of_length_period = skip;
                    apu.power_on_at = gba.scheduler.cycles;
                    apu.channel1.length_counter = 0;
                    apu.channel2.length_counter = 0;
                    apu.channel3.length_counter = 0;
                    apu.channel4.length_counter = 0;
                }
            }
            0x85 => {}
            0x88..=0x89 => write(&mut gba.apu.soundbias, value, (io_addr & 1) as isize),
            0xA8..=0xAF => {}
            _ => {}
        }
    }
}
