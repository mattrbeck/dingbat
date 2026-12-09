//! Port of `src/dingbat/gb/apu.nim`: the GB APU master.

use super::*;
use crate::common::timestretch::*;

knob!(APU_POWERON_TAP_LEAD: isize = 4);

knob!(APU_SPSW_TAP_LAG_T: isize = 4);

// PORT: emscripten's `import ../common/web_audio` (appendAudioSample) has no
// Rust module yet: see audio_out_push.

#[cfg(not(target_arch = "wasm32"))]
mod gb_audio_dump {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::io::Write;

    thread_local! {
        pub static gb_audio_dump_file: RefCell<Option<std::fs::File>> = const { RefCell::new(None) };
        pub static gb_audio_dump_on: Cell<bool> = const { Cell::new(false) };
        pub static gb_audio_dump_claimed: Cell<bool> = const { Cell::new(false) };
        pub static gb_audio_dump_pending: Cell<isize> = const { Cell::new(0) };
    }

    pub fn gb_audio_dump_claim() {
        if gb_audio_dump_claimed.get() {
            return;
        }
        gb_audio_dump_claimed.set(true);
        let path = std::env::var("DINGBAT_GB_AUDIO_DUMP").unwrap_or_default();
        if path.len() > 0 {
            // PORT: Nim's open(path, fmWrite) raises on failure; this panics.
            let f = std::fs::File::create(&path).expect("DINGBAT_GB_AUDIO_DUMP: cannot open");
            gb_audio_dump_file.with_borrow_mut(|x| *x = Some(f));
            gb_audio_dump_on.set(true);
        }
    }

    pub fn gb_audio_dump_write(left: f32, right: f32) {
        let mut frame: [i16; 2] = [0; 2];
        frame[0] = (left * 32767.0f32).clamp(-32768.0f32, 32767.0f32) as i16;
        frame[1] = (right * 32767.0f32).clamp(-32768.0f32, 32767.0f32) as i16;
        let mut bytes = [0u8; 4];
        bytes[0..2].copy_from_slice(&frame[0].to_ne_bytes());
        bytes[2..4].copy_from_slice(&frame[1].to_ne_bytes());
        gb_audio_dump_file.with_borrow_mut(|f| {
            if let Some(f) = f.as_mut() {
                let _ = f.write_all(&bytes);
            }
        });
        gb_audio_dump_pending.set(gb_audio_dump_pending.get() + 1);
        if gb_audio_dump_pending.get() >= GB_SAMPLE_RATE {
            gb_audio_dump_pending.set(0);
            gb_audio_dump_file.with_borrow_mut(|f| {
                if let Some(f) = f.as_mut() {
                    let _ = f.flush();
                }
            });
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub use gb_audio_dump::*;

pub fn toggle_sync_apu(apu: &mut GbApu) {
    apu.sync = !apu.sync;
}

pub fn set_master_volume(apu: &mut GbApu, volume: isize, mute: bool) {
    apu.master_volume_factor = volume.clamp(0, 100) as f32 / 100.0f32;
    apu.master_muted = mute;
}

pub fn set_pitch_correct_ff(apu: &mut GbApu, on: bool) {
    apu.pitch_correct_ff = on;
}

#[inline]
pub fn ensure_stretch(apu: &mut GbApu) {
    if !apu.stretch_engaged {
        if apu.stretch.is_none() {
            apu.stretch = Some(Box::new(new_time_stretch()));
        } else {
            apu.stretch.as_mut().unwrap().reset();
        }
        apu.stretch_engaged = true;
    }
}

pub fn audio_ahead(apu: &mut GbApu) -> bool {
    #[cfg(any(feature = "test_harness", target_arch = "wasm32"))]
    {
        false
    }
    #[cfg(not(any(feature = "test_harness", target_arch = "wasm32")))]
    {
        apu.sync && apu.owns_audio && audio_queued() > GB_SYNC_AHEAD_BYTES
    }
}

#[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
pub fn audio_queued_bytes(apu: &mut GbApu) -> u32 {
    if apu.owns_audio { audio_queued() } else { 0 }
}

#[inline]
pub fn apu_catchup_reg(gb: &mut Gb, nr: isize) {
    match nr {
        NR10..=NR14 => ch1_catchup(gb),
        NR21..=NR24 => ch2_catchup(gb),
        NR30..=NR34 => ch3_catchup(gb),
        NR41..=NR44 => ch4_catchup(gb),
        _ => {}
    }
}

knob!(ENV_CLOCK_DS_LATE_T: isize = 2);
const _: () = assert!(
    APU_SPSW_TAP_LAG_T == 0 || APU_SPSW_TAP_LAG_T == ENV_CLOCK_DS_LATE_T << 1,
    "psg_env_late takes the KEY1 tap lag for the envelope's own 2 T"
);

pub fn apu_env_late_run(apu: &mut GbApu) {
    apu.env_late_pending = false;
    psg_env_step7(apu);
}

#[inline]
pub fn apu_env_late_due(gb: &mut Gb) {
    if gb.apu.env_late_pending {
        let since = (gb.timer.tdiv as isize) & (apu_div_period(gb) - 1);
        if since >= (ENV_CLOCK_DS_LATE_T << (gb.scheduler.speed() as isize)) {
            apu_env_late_run(&mut gb.apu);
        }
    }
}

#[inline]
pub fn apu_catchup_all(gb: &mut Gb) {
    ch1_catchup(gb);
    ch2_catchup(gb);
    ch3_catchup(gb);
    ch4_catchup(gb);
}

#[inline]
pub fn apu_rebase(gb: &mut Gb, base: CycleCount) {
    let apu = &mut gb.apu;
    if apu.channel4.div_next != GB_NO_STEP {
        apu.channel4.div_next -= base;
    }
    if apu.channel4.restart_edge != GB_NO_STEP {
        apu.channel4.restart_edge = if apu.channel4.restart_edge >= base {
            apu.channel4.restart_edge - base
        } else {
            GB_NO_STEP
        };
    }
    if apu.channel1.sweep_arrived_at != GB_NO_STEP {
        apu.channel1.sweep_arrived_at = if apu.channel1.sweep_arrived_at >= base {
            apu.channel1.sweep_arrived_at - base
        } else {
            GB_NO_STEP
        };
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
    let tick = gb_apu_tick(gb);
    let apu = &mut gb.apu;
    apu.tick_phase = (apu.tick_phase + tick - (base % tick)) % tick;
    apu.noise_phase = (apu.noise_phase + 2 * tick - (base % (2 * tick))) % (2 * tick);
}

knob!(APU_SPSW_EXTRA_DOTS: isize = 8);
knob!(APU_SPSW_EXTRA_DOTS_SINGLE: isize = 3);

knob!(APU_SPSW_REPHASE_LEAD_T: isize = 3);
knob!(APU_SPSW_REPHASE_GRID_T: isize = 1);
knob!(APU_SPSW_REPHASE_LEAD3_T: isize = 1);

pub fn apu_stall_extra(gb: &mut Gb, dots: isize) {
    if dots == 0 {
        return;
    }
    apu_catchup_all(gb);
    let d = (dots as CycleCount) << gb.scheduler.speed();
    macro_rules! pull {
        ($x:expr) => {
            if $x != GB_NO_STEP && $x >= d {
                $x -= d;
            }
        };
    }
    pull!(gb.apu.channel1.next_step);
    pull!(gb.apu.channel2.next_step);
    pull!(gb.apu.channel3.next_step);
    pull!(gb.apu.channel4.next_step);
    pull!(gb.apu.channel1.sweep_check_at);
    pull!(gb.apu.channel1.sweep_stop_at);
    pull!(gb.apu.channel1.sweep_load_at);
    ch4_advance_divisor(gb);
    pull!(gb.apu.channel4.div_next);
    let tick = gb_apu_tick(gb);
    let apu = &mut gb.apu;
    apu.tick_phase = (apu.tick_phase + tick - (d % tick)) % tick;
    apu.noise_phase = (apu.noise_phase + 2 * tick - (d % (2 * tick))) % (2 * tick);
}

pub fn apu_spsw_rephase(gb: &mut Gb) {
    if !gb.apu.spsw_rephase_pending {
        return;
    }
    gb.apu.spsw_rephase_pending = false;
    apu_catchup_all(gb);
    let sh = gb.scheduler.speed();
    let lead = ((if gb.quirks.spsw_apu_rephase_2mhz {
        APU_SPSW_REPHASE_LEAD3_T
    } else {
        APU_SPSW_REPHASE_LEAD_T
    }) as CycleCount)
        << sh;
    for which in [Ch1, Ch2] {
        let ch = gb.apu.psg_square(which);
        if ch.next_step != GB_NO_STEP && ch.next_step >= lead {
            ch.next_step -= lead;
        }
    }
    let lead3 = (APU_SPSW_REPHASE_LEAD3_T as CycleCount) << sh;
    let c3 = &mut gb.apu.channel3;
    if c3.next_step != GB_NO_STEP && c3.next_step >= lead3 {
        c3.next_step -= lead3;
    }
    let g = (APU_SPSW_REPHASE_GRID_T as CycleCount) << sh;
    let tick = gb_apu_tick(gb);
    gb.apu.tick_phase = (gb.apu.tick_phase + (g % tick)) % tick;
}

pub fn apu_rescale_speed(gb: &mut Gb, old_speed: u8, new_speed: u8) {
    apu_catchup_all(gb);
    if gb.apu.env_late_pending {
        apu_env_late_run(&mut gb.apu);
    }
    let now = gb.scheduler.cycles;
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
            if gb.apu.channel1.$field != GB_NO_STEP {
                gb.apu.channel1.$field = conv(gb.apu.channel1.$field);
            }
        };
    }
    adj_sweep!(sweep_check_at);
    adj_sweep!(sweep_stop_at);
    adj_sweep!(sweep_load_at);
    adj!(gb.apu.channel1);
    adj!(gb.apu.channel2);
    adj!(gb.apu.channel3);
    adj!(gb.apu.channel4);
    ch4_advance_divisor(gb);
    if gb.apu.channel4.div_next != GB_NO_STEP {
        gb.apu.channel4.div_next = conv(gb.apu.channel4.div_next);
    }
    gb.apu.channel4.restart_edge = GB_NO_STEP;
    gb.apu.channel1.sweep_arrived_at = GB_NO_STEP;
    gb.apu.tick_phase = gb.scheduler.cycles % ((4 as CycleCount) << new_speed);
    gb.apu.noise_phase = gb.scheduler.cycles % ((8 as CycleCount) << new_speed);
}

pub fn gb_rebase(gb: &mut Gb) -> CycleCount {
    apu_catchup_all(gb);
    ch4_advance_divisor(gb);
    let result = gb.scheduler.rebase(0);
    apu_rebase(gb, result);
    result
}

pub fn tick_frame_sequencer(gb: &mut Gb) {
    const OBS: u32 = GB_FRAME_SEQ_PERIOD as u32;
    if gb.apu.env_late_pending {
        apu_env_late_run(&mut gb.apu);
    }
    ch1_catchup_at(gb, OBS);
    ch2_catchup_at(gb, OBS);
    ch3_catchup_at(gb, OBS);
    ch4_catchup_at(gb, OBS);
    if gb.apu.div_skip {
        gb.apu.div_skip = false;
        gb.apu.first_half_of_length_period = false;
        return;
    }
    psg_seq_step(gb);
}

#[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
pub fn queue_frame(apu: &mut GbApu, sample_left: f32, sample_right: f32) {
    apu.buffer[apu.buffer_pos as usize] = sample_left;
    apu.buffer[apu.buffer_pos as usize + 1] = sample_right;
    apu.buffer_pos += 2;
    if apu.buffer_pos >= GB_APU_BUFFER_SIZE {
        if apu.master_muted {
            for i in 0..GB_APU_BUFFER_SIZE as usize {
                apu.buffer[i] = 0.0f32;
            }
        } else if apu.master_volume_factor != 1.0f32 {
            let vf = apu.master_volume_factor;
            for i in 0..GB_APU_BUFFER_SIZE as usize {
                apu.buffer[i] = apu.buffer[i] * vf;
            }
        }
        let mut queue_len = GB_APU_BUFFER_SIZE;
        if apu.turbo {
            if apu.pitch_correct_ff && !apu.silent {
                ensure_stretch(apu);
                let mut i = 0usize;
                while i < GB_APU_BUFFER_SIZE as usize {
                    let (l, r) = (apu.buffer[i], apu.buffer[i + 1]);
                    apu.stretch.as_mut().unwrap().push(l, r);
                    i += 2;
                }
                let mut o = 0usize;
                for f in 0..(GB_APU_BUFFER_SIZE / 4) {
                    let (l, r) = apu.stretch.as_mut().unwrap().pull();
                    apu.buffer[o] = l;
                    apu.buffer[o + 1] = r;
                    o += 2;
                }
                queue_len = o as isize;
            } else {
                apu.stretch_engaged = false;
                let mut o = 0usize;
                let mut i = 0usize;
                while i < GB_APU_BUFFER_SIZE as usize {
                    apu.buffer[o] = apu.buffer[i];
                    apu.buffer[o + 1] = apu.buffer[i + 1];
                    o += 2;
                    i += 4;
                }
                queue_len = o as isize;
            }
        } else {
            apu.stretch_engaged = false;
        }
        if apu.owns_audio {
            if !apu.sync {
                audio_clear();
            }
            while audio_queued() > GB_SYNC_BACKSTOP_BYTES {
                audio_wait(1);
            }
            // PORT: Nim `audio_put(addr apu.buffer[0], queue_len * 4)` (bytes).
            audio_put_f32(&apu.buffer[..queue_len as usize]);
        }
        apu.buffer_pos = 0;
    }
}

// PORT: stands in for web_audio's appendAudioSample (emscripten only), which
// has no Rust module yet. Does nothing.
pub fn audio_out_push(gb: &mut Gb, left: f32, right: f32) {}

pub fn get_sample(gb: &mut Gb) {
    apu_env_late_due(gb);
    if gb.apu.silent && gb.apu.probe_period == 0 {
        let c1 = &gb.apu.channel1;
        if c1.enabled
            && (c1.sweep_stop_at != PSG_NO_STEP
                || c1.sweep_check_at != PSG_NO_STEP
                || c1.sweep_load_at != PSG_NO_STEP)
        {
            ch1_catchup_at(gb, GB_SAMPLE_PERIOD as u32);
        }
        gb.apu.stretch_engaged = false;
        #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
        {
            if !gb.apu.lookahead {
                queue_frame(&mut gb.apu, 0.0f32, 0.0f32);
            }
        }
        gb.scheduler.schedule_gb(GB_SAMPLE_PERIOD, etAPUSample);
        return;
    }
    let OBS = if gb.apu.probe_period != 0 { gb.apu.probe_period } else { GB_SAMPLE_PERIOD as u32 };
    if gb.apu.channel1.enabled {
        ch1_catchup_at(gb, OBS);
    }
    if gb.apu.channel2.enabled {
        ch2_catchup_at(gb, OBS);
    }
    if gb.apu.channel3.enabled {
        ch3_catchup_at(gb, OBS);
    }
    if gb.apu.channel4.enabled {
        ch4_catchup_at(gb, OBS);
    }
    let apu = &mut gb.apu;
    let c1 = if apu.channel_mask[0] {
        psg_amplitude(&apu.channel1, sq_dac_input(&apu.channel1))
    } else {
        0.0f32
    };
    let c2 = if apu.channel_mask[1] {
        psg_amplitude(&apu.channel2, sq_dac_input(&apu.channel2))
    } else {
        0.0f32
    };
    let c3 = if apu.channel_mask[2] {
        psg_amplitude(&apu.channel3, ch3_dac_input(&apu.channel3))
    } else {
        0.0f32
    };
    let c4 = if apu.channel_mask[3] {
        psg_amplitude(&apu.channel4, ch4_dac_input(&apu.channel4))
    } else {
        0.0f32
    };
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
        if gb_audio_dump_on.get() {
            gb_audio_dump_write(sample_left, sample_right);
        }
    }
    #[cfg(feature = "test_harness")]
    {}
    #[cfg(all(not(feature = "test_harness"), target_arch = "wasm32"))]
    {
        if !gb.apu.turbo {
            gb.apu.stretch_engaged = false;
            audio_out_push(gb, sample_left, sample_right);
        } else if gb.apu.pitch_correct_ff {
            ensure_stretch(&mut gb.apu);
            gb.apu.stretch.as_mut().unwrap().push(sample_left, sample_right);
            gb.apu.turbo_parity = !gb.apu.turbo_parity;
            if gb.apu.turbo_parity {
                let (ol, orr) = gb.apu.stretch.as_mut().unwrap().pull();
                audio_out_push(gb, ol, orr);
            }
        } else {
            gb.apu.stretch_engaged = false;
            gb.apu.turbo_parity = !gb.apu.turbo_parity;
            if gb.apu.turbo_parity {
                audio_out_push(gb, sample_left, sample_right);
            }
        }
    }
    #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
    {
        queue_frame(&mut gb.apu, sample_left, sample_right);
    }
    let p = if gb.apu.probe_period != 0 { gb.apu.probe_period as isize } else { GB_SAMPLE_PERIOD };
    gb.scheduler.schedule_gb(p, etAPUSample);
}

pub fn new_gb_apu(gb: &mut Gb, headless: bool) -> GbApu {
    let mut result = GbApu::default();
    result.sound_enabled = false;
    result.buffer_pos = 0;
    result.frame_sequencer_stage = 0;
    result.first_half_of_length_period = false;
    result.sync = !headless;
    result.channel_mask = [true, true, true, true];
    result.master_volume_factor = 1.0f32;
    result.buffer = vec![0.0f32; GB_APU_BUFFER_SIZE as usize];
    result.channel1 = new_psg_square_sweep();
    result.channel2 = new_psg_square();
    result.channel3 = new_psg_wave(1);
    result.channel4 = new_psg_noise();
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
        if audio_open(sfF32, GB_SAMPLE_RATE, !headless) {
            result.owns_audio = true;
        } else {
            eprintln!("Warning: GB failed to open audio device");
            result.owns_audio = false;
        }
    }
    // PORT: Nim runs `get_sample(apu, gb)` on the new APU before the caller
    // stores it in gb.apu. Swapped in for the call and back out: the new APU's
    // channels are all off, so no host hook reads the other APU meanwhile.
    let prev = core::mem::replace(&mut gb.apu, result);
    get_sample(gb);
    core::mem::replace(&mut gb.apu, prev)
}

pub fn apu_read(gb: &mut Gb, idx: isize) -> u8 {
    if idx >= 0xFF30 {
        ch3_catchup(gb);
    } else if idx == 0xFF26 {
        ch1_sweep_due(gb);
    }
    match idx {
        0xFF10..=0xFF23 => psg_read_bits(gb, idx - 0xFF10) | GB_PSG_READ_OR[(idx - 0xFF10) as usize],
        0xFF24 => {
            let apu = &gb.apu;
            (if apu.left_enable { 0x80u8 } else { 0u8 })
                | (apu.left_volume << 4)
                | (if apu.right_enable { 0x08u8 } else { 0u8 })
                | apu.right_volume
        }
        0xFF25 => gb.apu.nr51,
        0xFF26 => {
            let apu = &gb.apu;
            0x70u8
                | (if apu.sound_enabled { 0x80u8 } else { 0u8 })
                | (if apu.channel4.enabled { 0b1000u8 } else { 0u8 })
                | (if apu.channel3.enabled { 0b0100u8 } else { 0u8 })
                | (if apu.channel2.enabled { 0b0010u8 } else { 0u8 })
                | (if apu.channel1.enabled { 0b0001u8 } else { 0u8 })
        }
        0xFF30..=0xFF3F => ch3_wave_read(gb, idx - 0xFF30),
        _ => 0xFFu8,
    }
}

pub fn apu_drop_spsw_lag(gb: &mut Gb) {
    if APU_SPSW_TAP_LAG_T != 0 {
        if gb.apu.spsw_fs_lag {
            gb.apu.spsw_fs_lag = false;
            gb.scheduler.clear(etAPUFrameSeq);
            let p = apu_div_phase(gb);
            gb.scheduler.schedule(p, etAPUFrameSeq);
        }
    }
}

pub fn apu_write(gb: &mut Gb, idx: isize, val: u8) {
    apu_env_late_due(gb);
    if !gb.apu.sound_enabled && idx != 0xFF26 && !(0xFF30..=0xFF3F).contains(&idx) {
        if !gb.cgb_enabled {
            let apu = &mut gb.apu;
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
        0xFF10..=0xFF23 => apu_catchup_reg(gb, idx - 0xFF10),
        0xFF30..=0xFF3F => ch3_catchup(gb),
        0xFF26 => apu_catchup_all(gb),
        _ => {}
    }
    match idx {
        0xFF10..=0xFF23 => psg_write_reg(gb, idx - 0xFF10, val),
        0xFF24 => {
            let apu = &mut gb.apu;
            apu.left_enable = (val & 0x80) != 0;
            apu.left_volume = (val & 0x70) >> 4;
            apu.right_enable = (val & 0x08) != 0;
            apu.right_volume = val & 0x07;
        }
        0xFF25 => gb.apu.nr51 = val,
        0xFF26 => {
            if (val & 0x80) == 0 && gb.apu.sound_enabled {
                let len1 = gb.apu.channel1.length_counter;
                let len2 = gb.apu.channel2.length_counter;
                let len3 = gb.apu.channel3.length_counter;
                let len4 = gb.apu.channel4.length_counter;
                for i in 0xFF10..=0xFF25 {
                    apu_write(gb, i, 0x00u8);
                }
                let cgb = gb.cgb_enabled;
                let apu = &mut gb.apu;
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
                apu_drop_spsw_lag(gb);
            } else if (val & 0x80) != 0 && !gb.apu.sound_enabled {
                gb.apu.spsw_rephase_pending = true;
                gb.apu.env_late_pending = false;
                gb.apu.sound_enabled = true;
                gb.apu.frame_sequencer_stage = 0;
                apu_drop_spsw_lag(gb);
                let t = gb_apu_tick(gb);
                gb.apu.tick_phase = gb.scheduler.cycles % t;
                let t = gb_apu_tick(gb);
                gb.apu.noise_phase = gb.scheduler.cycles % (2 * t);
                gb.apu.channel3.wave_ram_sample_buffer = 0;
                let tap = 12 + gb.scheduler.speed() as isize;
                gb.apu.div_skip =
                    (((gb.timer.tdiv + APU_POWERON_TAP_LEAD as u16) >> tap) & 1) != 0;
                gb.apu.first_half_of_length_period = gb.apu.div_skip;
            }
        }
        0xFF30..=0xFF3F => ch3_wave_write(gb, idx - 0xFF30, val),
        _ => {}
    }
}
