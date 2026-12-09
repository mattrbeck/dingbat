//! Port of `src/dingbat/gba/mp2k.nim` lines 1-1178 (MP2K / M4A sound-engine
//! HLE). Lines 1179-2181 (from `on_frame`) are in mp2k_b.rs.
//!
//! PORT: the object is `gba.mp2k: Option<Box<Mp2kHle>>`. The exported procs
//! (`new_mp2k`, `init_mp2k`, `mp2k_state_loaded`, `mixer_live`,
//! `render_sample`, `mp2k_sound_write`, `mp2k_frame_poll`) take `gba`. The
//! internal procs that take `m: Mp2kHle` in Nim take `(gba, m: &mut
//! Mp2kHle)`, with the box taken out of `gba.mp2k` by the exported caller
//! for the stretch (nothing reached from here touches `gba.mp2k`); `m.gba`
//! is `gba`. `rd8`/`rd16`/`rd32` and the sampler procs (`wave_u8`,
//! `bdpcm_decode_block`, `decode_at`, `src_at`, `fetch_taps`) used `m` only
//! for `m.gba`, so they take `gba` alone; their `rom: ptr seq[byte]`
//! parameter (always `addr gba.cartridge.rom`) is read as
//! `gba.cartridge.rom`. `s: ptr Mp2kSampler` is `&mut Mp2kSampler`.

use super::*;
use std::cell::{Cell, RefCell};

// ---- Runtime detection constants ----
pub const MP2K_SOUNDINFO_PTR_ADDR: u32 = 0x03007FF0;
pub const MP2K_IDENT_IDLE: u32 = 0x68736D53;
pub const MP2K_IDENT_LOCK: u32 = 0x68736D54;
pub const MP2K_IDENT_IDLE_VOFF: u32 = 0x68736D5D;
pub const MP2K_IDENT_LOCK_VOFF: u32 = 0x68736D5E;
pub const MP2K_MAX_CHANNELS: isize = 12;
pub const MP2K_PCM_HALF: u32 = 1584;
pub const MP2K_HOOK_STALE_MAX: i32 = 4;

// SoundChannel field offsets
pub const SC_STATUS: isize = 0x00;
pub const SC_TYPE: isize = 0x01;
pub const SC_VOL_R: isize = 0x02;
pub const SC_VOL_L: isize = 0x03;
pub const SC_ATTACK: isize = 0x04;
pub const SC_DECAY: isize = 0x05;
pub const SC_SUSTAIN: isize = 0x06;
pub const SC_RELEASE: isize = 0x07;
pub const SC_ENV_VOL: isize = 0x09;
pub const SC_ECHO_VOL: isize = 0x0C;
pub const SC_ECHO_LEN: isize = 0x0D;
pub const SC_ENV_VR: isize = 0x0A;
pub const SC_ENV_VL: isize = 0x0B;
pub const SC_COUNT: isize = 0x18;
pub const SC_FREQ: isize = 0x20;
pub const SC_WAVE: isize = 0x24;
pub const SC_SIZE: isize = 64;

// SoundInfo field offsets
pub const SI_MAGIC: isize = 0x00;
pub const SI_DMA_COUNTER: isize = 0x04;
pub const SI_REVERB: isize = 0x05;
pub const SI_MAX_CHANS: isize = 0x06;
pub const SI_MASTER_VOL: isize = 0x07;
pub const SI_DMA_PERIOD: isize = 0x0B;
pub const SI_SPV: isize = 0x10;
pub const SI_PCM_RATE: isize = 0x14;
pub const SI_CHANNELS: isize = 0x50;
pub const SI_PCM_BUFFER: isize = 0x350;

// channel.type bits
pub const TYPE_CGB: u8 = 0x07;
pub const TYPE_FIX: u8 = 0x08;
pub const TYPE_REV: u8 = 0x10;
pub const TYPE_CMP: u8 = 0x20;
pub const TYPE_SPL: u8 = 0x40;
pub const TYPE_RHY: u8 = 0x80;

// status bits
pub const CH_START: u8 = 0x80;
pub const CH_STOP: u8 = 0x40;
pub const CH_IEC: u8 = 0x04;
pub const CH_ENV: u8 = 0x03;
pub const CH_ON: u8 = 0xC7;

pub const BDPCM_LUT: [i8; 16] = {
    let mut t = [0i8; 16];
    let mut n: isize = 0;
    while n < 16 {
        t[n as usize] = if n < 8 { (n * n) as i8 } else { (-((16 - n) * (16 - n))) as i8 };
        n += 1;
    }
    t
};
pub const BDPCM_BLOCK_BYTES: u32 = 33;
pub const BDPCM_BLOCK_SAMPS: u32 = 64;

pub const MP2K_REV_SLOT_LEN: isize = 1024;
pub const MP2K_FIFO_CAP: isize = 4096;
pub const MP2K_FIFO_SETTLE: isize = 128;
pub const MP2K_FIFO_BAND: f32 = 1.5f32;
pub const MP2K_FIFO_GUARD: isize = 16;
pub const MP2K_FIFO_PIPELINE: f32 = 3.5f32;
pub const MP2K_FIFO_PIPELINE_FAST: f32 = 2.0f32;
pub const MP2K_FIFO_FAST_RATE: f32 = 35000.0f32;
pub const MP2K_TAPS: isize = 64;
pub const MP2K_TAP_BUF: isize = 128;
pub const MP2K_TAP_OFF: isize = 31;
pub const MP2K_SINC_HALF: f32 = 8.0f32;
pub const MP2K_SINC_MAX_STEP: f32 = 4.0f32;
pub const MP2K_SINC_CUTOFF: f32 = 0.46f32;
pub const MP2K_SINC_RES: isize = 512;
pub const MP2K_FIFO_REFILL: u32 = 16;

pub const MP2K_SINC_PHASE_TAPS: isize = 2 * (MP2K_SINC_HALF as isize);

thread_local! {
    pub static mp2kSincProto: RefCell<[f32; (MP2K_SINC_HALF as usize) * (MP2K_SINC_RES as usize) + 2]> =
        const { RefCell::new([0.0f32; (MP2K_SINC_HALF as usize) * (MP2K_SINC_RES as usize) + 2]) };
    pub static mp2kSincPhase: RefCell<[f32; (MP2K_SINC_RES as usize) * (MP2K_SINC_PHASE_TAPS as usize)]> =
        const { RefCell::new([0.0f32; (MP2K_SINC_RES as usize) * (MP2K_SINC_PHASE_TAPS as usize)]) };
    pub static mp2kSincReady: Cell<bool> = const { Cell::new(false) };
}

/// Nim `min(x, y)` on float32 (system/comparisons.nim).
#[inline(always)]
pub fn mp2k_fmin(x: f32, y: f32) -> f32 {
    if x <= y || y != y { x } else { y }
}

/// Nim `max(x, y)` on float32 (system/comparisons.nim).
#[inline(always)]
pub fn mp2k_fmax(x: f32, y: f32) -> f32 {
    if y <= x || y != y { x } else { y }
}

/// Nim `clamp(x, a, b)` (system/comparisons.nim).
#[inline(always)]
pub fn mp2k_fclamp(x: f32, a: f32, b: f32) -> f32 {
    if x < a {
        return a;
    }
    if x > b {
        return b;
    }
    x
}

pub fn build_sinc_table() {
    if mp2kSincReady.get() {
        return;
    }
    mp2kSincProto.with(|pr| {
        mp2kSincPhase.with(|ph| {
            let mut proto = pr.borrow_mut();
            let mut phase = ph.borrow_mut();
            // PORT: Nim folds float64(MP2K_SINC_CUTOFF) at compile time from the
            // const's unrounded 0.46, not the float32 0.46'f32 (the C reads fc = 0.92).
            let fc = 2.0 * 0.46f64;
            for i in 0..proto.len() {
                let x = (i as f64) / (MP2K_SINC_RES as f64);
                let arg = core::f64::consts::PI * fc * x;
                let sinc = if arg.abs() < 1e-9 { 1.0 } else { arg.sin() / arg };
                let wn = if x >= (MP2K_SINC_HALF as f64) {
                    0.0
                } else {
                    0.5 + 0.5 * (core::f64::consts::PI * x / (MP2K_SINC_HALF as f64)).cos()
                };
                proto[i] = (fc * sinc * wn) as f32;
            }
            const H: isize = MP2K_SINC_HALF as isize;
            for p in 0..MP2K_SINC_RES {
                let mut wsum = 0.0f32;
                let row = p * MP2K_SINC_PHASE_TAPS;
                for j in 0..MP2K_SINC_PHASE_TAPS {
                    let off = j - (H - 1);
                    let dist = if off <= 0 { (-off) * MP2K_SINC_RES + p } else { off * MP2K_SINC_RES - p };
                    let w = proto[dist as usize];
                    phase[(row + j) as usize] = w;
                    wsum += w;
                }
                let inv = 1.0f32 / wsum;
                for j in 0..MP2K_SINC_PHASE_TAPS {
                    phase[(row + j) as usize] *= inv;
                }
            }
        })
    });
    mp2kSincReady.set(true);
}

/// Nim `dot4(taps: ptr UncheckedArray[float32]; t0; w: ptr UncheckedArray[float32]; w0, n)`.
#[inline]
pub fn dot4(taps: &[f32], t0: isize, w: &[f32], w0: isize, n: isize) -> f32 {
    let mut a0 = 0.0f32;
    let mut a1 = 0.0f32;
    let mut a2 = 0.0f32;
    let mut a3 = 0.0f32;
    let mut j: isize = 0;
    while j + 4 <= n {
        a0 += taps[(t0 + j) as usize] * w[(w0 + j) as usize];
        a1 += taps[(t0 + j + 1) as usize] * w[(w0 + j + 1) as usize];
        a2 += taps[(t0 + j + 2) as usize] * w[(w0 + j + 2) as usize];
        a3 += taps[(t0 + j + 3) as usize] * w[(w0 + j + 3) as usize];
        j += 4;
    }
    let mut acc = (a0 + a1) + (a2 + a3);
    while j < n {
        acc += taps[(t0 + j) as usize] * w[(w0 + j) as usize];
        j += 1;
    }
    acc
}

#[inline]
pub fn sinc_sample(s: &Mp2kSampler, step: f32) -> f32 {
    let frac = s.phase_frac;
    let tb = s.tap_base as isize;
    let taps: &[f32] = &s.taps[..];
    if step <= 1.0f32 {
        let row = ((frac * (MP2K_SINC_RES as f32)) as isize) * MP2K_SINC_PHASE_TAPS;
        let t0 = tb + MP2K_TAP_OFF - ((MP2K_SINC_HALF as isize) - 1);
        return mp2kSincPhase.with(|ph| dot4(taps, t0, &ph.borrow()[..], row, MP2K_SINC_PHASE_TAPS));
    }
    let st = mp2k_fmin(step, MP2K_SINC_MAX_STEP);
    let inv = 1.0f32 / st;
    let half = MP2K_SINC_HALF * st;
    let sc = inv * (MP2K_SINC_RES as f32);
    let nl = (((half - frac) as isize) + 1).min(MP2K_TAP_OFF + 1);
    let nr = ((half + frac) as isize).min(MP2K_TAPS - 1 - MP2K_TAP_OFF);
    let mut w = [0.0f32; MP2K_TAPS as usize];
    let mut wsum = 0.0f32;
    let mut x = frac * sc;
    mp2kSincProto.with(|pr| {
        let proto = pr.borrow();
        for j in 0..nl {
            let v = proto[(x as isize) as usize];
            w[(nl - 1 - j) as usize] = v;
            wsum += v;
            x += sc;
        }
        x = (1.0f32 - frac) * sc;
        for j in 0..nr {
            let v = proto[(x as isize) as usize];
            w[(nl + j) as usize] = v;
            wsum += v;
            x += sc;
        }
    });
    let acc = dot4(taps, tb + MP2K_TAP_OFF + 1 - nl, &w[..], 0, nl + nr);
    if wsum > 1e-6f32 { acc / wsum } else { s.taps[(tb + MP2K_TAP_OFF) as usize] }
}

// -d:mp2kwav. PORT: its `echo` lines stay on stdout (the probes' output).
#[cfg(feature = "mp2kwav")]
thread_local! {
    // Per-voice diagnostic accumulators (index by channel 0..11).
    pub static dbgVoiceRawSq: Cell<[f64; 12]> = const { Cell::new([0.0; 12]) }; // sum of (raw s8/128)^2
    pub static dbgVoiceRawPk: Cell<[f32; 12]> = const { Cell::new([0.0; 12]) }; // peak |raw s8/128|
    pub static dbgVoiceOutSq: Cell<[f64; 12]> = const { Cell::new([0.0; 12]) }; // sum of post-volume contribution^2 (L+R)
    pub static dbgVoiceOutPk: Cell<[f32; 12]> = const { Cell::new([0.0; 12]) }; // peak post-volume contribution
    pub static dbgVoiceN: Cell<[isize; 12]> = const { Cell::new([0; 12]) }; // samples where voice was active
    pub static dbgVoiceComp: Cell<[bool; 12]> = const { Cell::new([false; 12]) }; // last-seen compressed flag
    // Split by compressed flag: [0]=PCM, [1]=BDPCM.
    pub static dbgKindRawSq: Cell<[f64; 2]> = const { Cell::new([0.0; 2]) };
    pub static dbgKindRawPk: Cell<[f32; 2]> = const { Cell::new([0.0; 2]) };
    pub static dbgKindN: Cell<[isize; 2]> = const { Cell::new([0; 2]) };
    pub static dbgRetrigLog: Cell<isize> = const { Cell::new(0) };
    pub static dbgAttackSq: Cell<f64> = const { Cell::new(0.0) }; // summed output energy on attack (age==0) frames
    pub static dbgAttackPk: Cell<f32> = const { Cell::new(0.0) };
    pub static dbgAttackN: Cell<isize> = const { Cell::new(0) };
    pub static dbgStepN: Cell<isize> = const { Cell::new(0) };
    pub static dbgStepDecimN: Cell<isize> = const { Cell::new(0) };
    pub static dbgStepMax: Cell<f32> = const { Cell::new(0.0) };
    pub static dbgMaster: Cell<isize> = const { Cell::new(0) };
}

#[cfg(feature = "mp2kwav")]
pub fn mp2k_dump_attack() {
    if dbgAttackN.get() > 0 {
        println!(
            "ATTACK-frame outRMS={:.5} outPeak={:.4} n={}",
            (dbgAttackSq.get() / dbgAttackN.get() as f64).sqrt(),
            dbgAttackPk.get(),
            dbgAttackN.get()
        );
    }
}

#[cfg(feature = "mp2kwav")]
pub fn mp2k_dump_voices() {
    println!("voice  comp   activeN     rawRMS   rawPeak     outRMS   outPeak");
    let (n, rsq, rpk, osq, opk, comp) = (
        dbgVoiceN.get(),
        dbgVoiceRawSq.get(),
        dbgVoiceRawPk.get(),
        dbgVoiceOutSq.get(),
        dbgVoiceOutPk.get(),
        dbgVoiceComp.get(),
    );
    for i in 0..12usize {
        if n[i] == 0 {
            continue;
        }
        let rr = (rsq[i] / n[i] as f64).sqrt();
        let orr = (osq[i] / n[i] as f64).sqrt();
        println!("{}\t{}\t{}\t{:.4}\t{:.3}\t{:.5}\t{:.4}", i, comp[i], n[i], rr, rpk[i], orr, opk[i]);
    }
    println!("kind   N          rawRMS(s8)   rawPeak(s8)");
    let (kn, ksq, kpk) = (dbgKindN.get(), dbgKindRawSq.get(), dbgKindRawPk.get());
    for k in 0..2usize {
        if kn[k] == 0 {
            continue;
        }
        let rr = (ksq[k] / kn[k] as f64).sqrt() * 128.0;
        println!(
            "{}\t{}\t{:.3}\t{:.2}",
            if k == 0 { "PCM " } else { "BDPCM" },
            kn[k],
            rr,
            (kpk[k] * 128.0) as f64
        );
    }
}

/// Dump the captured HLE stereo samples (32768 Hz, s16) as a WAV.
#[cfg(feature = "mp2kwav")]
pub fn mp2k_write_wav(path: &str) {
    let cap = mp2kWavCapture.with(|c| c.borrow().clone());
    let n = cap.len();
    let byte_rate: u32 = 32768 * 2 * 2;
    let mut s: Vec<u8> = Vec::new();
    s.extend_from_slice(b"RIFF");
    s.extend_from_slice(&((36 + n * 2) as u32).to_le_bytes());
    s.extend_from_slice(b"WAVE");
    s.extend_from_slice(b"fmt ");
    s.extend_from_slice(&16u32.to_le_bytes());
    s.extend_from_slice(&1u16.to_le_bytes());
    s.extend_from_slice(&2u16.to_le_bytes());
    s.extend_from_slice(&32768u32.to_le_bytes());
    s.extend_from_slice(&byte_rate.to_le_bytes());
    s.extend_from_slice(&4u16.to_le_bytes());
    s.extend_from_slice(&16u16.to_le_bytes());
    s.extend_from_slice(b"data");
    s.extend_from_slice(&((n * 2) as u32).to_le_bytes());
    for v in cap {
        s.extend_from_slice(&v.to_le_bytes());
    }
    let _ = std::fs::write(path, s);
}

pub fn new_mp2k(gba: &mut Gba) -> Mp2kHle {
    Mp2kHle { engaged: false, ..Default::default() }
}

pub fn mixer_live(gba: &mut Gba) -> bool {
    gba.mp2k_ref().hook_stale <= MP2K_HOOK_STALE_MAX
}

#[inline]
pub fn rd8(gba: &mut Gba, a: u32) -> u8 {
    read_byte_internal(gba, a)
}
#[inline]
pub fn rd16(gba: &mut Gba, a: u32) -> u16 {
    read_half_internal(gba, a)
}
#[inline]
pub fn rd32(gba: &mut Gba, a: u32) -> u32 {
    read_word_internal(gba, a)
}

#[inline]
pub fn wave_u8(gba: &mut Gba, s: &Mp2kSampler, rmask: u32, byteoff: u32) -> u8 {
    if s.in_rom {
        gba.cartridge.rom[((s.rom_off + byteoff) & rmask) as usize]
    } else {
        rd8(gba, s.wave_data + byteoff)
    }
}

pub fn bdpcm_decode_block(gba: &mut Gba, s: &mut Mp2kSampler, rmask: u32, blk: u32) {
    let base = blk * BDPCM_BLOCK_BYTES;
    let mut acc = (wave_u8(gba, s, rmask, base) as i8) as isize;
    s.blk[0] = acc as i8;
    let mut n: isize = 1;
    for k in 1u32..=32u32 {
        let d = wave_u8(gba, s, rmask, base + k);
        if k > 1u32 {
            acc = ((((acc + BDPCM_LUT[(d >> 4) as usize] as isize) & 0xFF) as u8) as i8) as isize;
            s.blk[n as usize] = acc as i8;
            n += 1;
        }
        acc = ((((acc + BDPCM_LUT[(d & 0x0F) as usize] as isize) & 0xFF) as u8) as i8) as isize;
        s.blk[n as usize] = acc as i8;
        n += 1;
    }
    s.blk_index = blk;
}

#[inline]
pub fn decode_at(gba: &mut Gba, s: &mut Mp2kSampler, rmask: u32, play_pos: u32) -> f32 {
    let pos = if s.reversed { s.sample_count - 1u32 - play_pos } else { play_pos };
    if s.compressed {
        if (pos >> 6) != s.blk_index {
            bdpcm_decode_block(gba, s, rmask, pos >> 6);
        }
        s.blk[(pos & (BDPCM_BLOCK_SAMPS - 1u32)) as usize] as f32
    } else {
        (wave_u8(gba, s, rmask, pos) as i8) as f32
    }
}

pub fn mp2k_state_loaded(gba: &mut Gba) {
    let m = gba.mp2k.as_deref_mut().expect("gba.mp2k is nil");
    for i in 0..MP2K_MAX_CHANNELS {
        m.samplers[i as usize] = Mp2kSampler::default();
    }
    m.pend_valid = false;
    m.armed = false;
    m.wsip = 0;
    gba.bus.snd_wlen = 0;
    m.fifo_r = 0;
    m.fifo_w = 0;
    m.fifo_acc = 0.0;
    m.fifo_err_avg = 0.0;
    m.lat_n = 0;
    m.cnt_max = 0;
    m.ring_copy_valid = false;
    m.ring_prev_slot = -1;
    m.fifo_last_a = 0.0;
    m.fifo_last_b = 0.0;
    m.fifo_primed = false;
    m.meas_valid = false;
    m.place_big = 0;
    let dc = &mut gba.apu.dma_channels;
    for k in 0..=3 {
        dc.watch_addr[k] = 0;
    }
    for ch in 0..=1 {
        for i in 0..=31 {
            dc.tags[ch][i] = 0;
        }
    }
    for v in m.reverb_ring.iter_mut() {
        *v = 0.0;
    }
    m.rev_slot = 0;
    m.rev_pos = 0;
    m.rev_phase = 0.0;
    m.rev_cell = -1;
    m.rev_seed = 0.0;
    m.resync_pending = true;
    m.foreign_streak = 0;
    m.fifo_cpu_last = m.fifo_cpu_bytes;
    m.real_abs_a = 0;
    m.real_abs_b = 0;
    m.hle_abs_l = 0;
    m.hle_abs_r = 0;
    m.ab_n = 0;
    m.overlay_hold = 0;
    m.unlatch_watch = false;
    m.unlatch_agree = 0;
    m.shadow_quiet_age = 0;
    m.hook_stale = 0;
}

pub fn fifo_topology(gba: &mut Gba, m: &mut Mp2kHle) -> isize {
    let mut fed_a = false;
    let mut fed_b = false;
    for c in 1..=2usize {
        if gba.dma.dmacnt_h[c].enable() && gba.dma.dmacnt_h[c].start_timing() == 3 {
            if gba.dma.dmadad[c] == 0x040000A0u32 {
                fed_a = true;
            } else if gba.dma.dmadad[c] == 0x040000A4u32 {
                fed_b = true;
            }
        }
    }
    if fed_a && !fed_b {
        1
    } else if fed_b && !fed_a {
        2
    } else {
        0
    }
}

pub fn timer_play_rate(gba: &mut Gba, m: &mut Mp2kHle) -> f32 {
    let nominal = m.pcm_sample_rate.max(1) as f32;
    let t = (if m.mono_mode == 2 {
        gba.apu.soundcnt_h.dma_sound_b_timer()
    } else {
        gba.apu.soundcnt_h.dma_sound_a_timer()
    }) as isize;
    let tc = gba.timer.tmcnt[t as usize];
    if !tc.enable() || tc.cascade() {
        return nominal;
    }
    const PRESCALE: [isize; 4] = [1, 64, 256, 1024];
    let cycles = (65536 - gba.timer.tmd[t as usize] as isize) * PRESCALE[tc.frequency() as usize];
    let r = (CPU_CLOCK_SPEED as f32) / (cycles as f32);
    if (r - nominal).abs() > nominal * 0.01f32 { nominal } else { r }
}

pub fn snapshot_pass(gba: &mut Gba, m: &mut Mp2kHle, sound_info: u32) {
    let mut maxc = rd8(gba, sound_info + SI_MAX_CHANS as u32) as isize;
    if maxc > MP2K_MAX_CHANNELS {
        maxc = MP2K_MAX_CHANNELS;
    }
    m.pend_maxc = maxc;
    for i in 0..MP2K_MAX_CHANNELS {
        let p = &mut m.pend[i as usize];
        if i >= maxc {
            p.status = 0;
            continue;
        }
        let base = sound_info + (SI_CHANNELS + i * SC_SIZE) as u32;
        p.status = rd8(gba, base + SC_STATUS as u32);
        p.ctype = rd8(gba, base + SC_TYPE as u32);
        p.wave = rd32(gba, base + SC_WAVE as u32);
        p.freq = rd32(gba, base + SC_FREQ as u32);
        p.ct = rd32(gba, base + SC_COUNT as u32);
    }
    m.pend_reverb = rd8(gba, sound_info + SI_REVERB as u32);
    m.pend_rate = rd32(gba, sound_info + SI_PCM_RATE as u32).min(0x7FFFFFFFu32) as isize;
    m.pend_period = rd8(gba, sound_info + SI_DMA_PERIOD as u32) as isize;
    m.pend_spv = rd16(gba, sound_info + SI_SPV as u32) as isize;
    m.pend_cnt = rd8(gba, sound_info + SI_DMA_COUNTER as u32) as isize;
    if m.pend_rate != m.cnt_rate || m.pend_spv != m.cnt_spv {
        m.cnt_rate = m.pend_rate;
        m.cnt_spv = m.pend_spv;
        m.cnt_max = 0;
        m.slot_locked = false;
        m.slot_off = 0;
        m.slot_votes = 0;
        m.ring_copy_valid = false;
    }
    if m.pend_cnt > m.cnt_max && m.pend_cnt <= 16 {
        m.cnt_max = m.pend_cnt;
    }
    if m.cnt_max > m.pend_period {
        m.pend_period = m.cnt_max;
    }
    m.pend_mono = fifo_topology(gba, m);
    m.pend_dma_src = gba.dma.src[1];
    m.pend_valid = true;
    if m.predict {
        let master = rd8(gba, sound_info + SI_MASTER_VOL as u32) as isize + 1;
        for i in 0..maxc {
            let p = &mut m.pend[i as usize];
            p.pvalid = false;
            if (p.status & CH_ON) == 0 {
                continue;
            }
            let base = sound_info + (SI_CHANNELS + i * SC_SIZE) as u32;
            let mut ev = rd8(gba, base + SC_ENV_VOL as u32) as isize;
            let atk = rd8(gba, base + SC_ATTACK as u32) as isize;
            let dec = rd8(gba, base + SC_DECAY as u32) as isize;
            let sus = rd8(gba, base + SC_SUSTAIN as u32) as isize;
            let rel = rd8(gba, base + SC_RELEASE as u32) as isize;
            let phase = p.status & CH_ENV;
            let echo = rd8(gba, base + SC_ECHO_VOL as u32) as isize;
            let echo_len = rd8(gba, base + SC_ECHO_LEN as u32) as isize;
            let env_rule = |ev: isize, phase: isize, status: u8| -> (isize, isize) {
                if (status & CH_START) != 0 {
                    let e = atk.min(255);
                    (e, if e >= 255 { 2 } else { 3 })
                } else if (status & CH_IEC) != 0 {
                    (if echo_len == 0 { 0 } else { echo }, phase)
                } else if (status & CH_STOP) != 0 {
                    let mut e = (ev * rel) >> 8;
                    if echo > 0 && e <= echo {
                        e = echo;
                    }
                    (e, phase)
                } else if phase == 3 {
                    let e = (ev + atk).min(255);
                    (e, if e >= 255 { 2 } else { 3 })
                } else if phase == 2 {
                    let e = (ev * dec) >> 8;
                    if e <= sus { (sus, 1) } else { (e, 2) }
                } else {
                    (ev, phase)
                }
            };
            let (ev1, phase1) = env_rule(ev, phase as isize, p.status);
            let (ev2, _) = env_rule(ev1, phase1, p.status & !CH_START);
            ev = ev1;
            let mvs = (ev * master) >> 4;
            let vr = rd8(gba, base + SC_VOL_R as u32) as isize;
            let vl = rd8(gba, base + SC_VOL_L as u32) as isize;
            let mvs_f = ((ev * master) as f32) * (1.0f32 / 16.0f32);
            let mvs_f2 = ((ev2 * master) as f32) * (1.0f32 / 16.0f32);
            if m.pend_mono != 0 {
                p.pr = ((mvs * ((vr + vl) >> 1)) >> 8) as u8;
                p.pl = 0;
                p.prf = mvs_f * ((vr + vl) as f32) * (1.0f32 / 131072.0f32);
                p.plf = 0.0;
                p.prf2 = mvs_f2 * ((vr + vl) as f32) * (1.0f32 / 131072.0f32);
                p.plf2 = 0.0;
            } else {
                p.pr = ((mvs * vr) >> 8) as u8;
                p.pl = ((mvs * vl) >> 8) as u8;
                p.prf = mvs_f * (vr as f32) * (1.0f32 / 65536.0f32);
                p.plf = mvs_f * (vl as f32) * (1.0f32 / 65536.0f32);
                p.prf2 = mvs_f2 * (vr as f32) * (1.0f32 / 65536.0f32);
                p.plf2 = mvs_f2 * (vl as f32) * (1.0f32 / 65536.0f32);
            }
            p.pvalid = true;
        }
    }
}

pub fn apply_pending(gba: &mut Gba, m: &mut Mp2kHle, sound_info: u32) {
    m.mono_mode = m.pend_mono;
    m.reverb_strength = m.pend_reverb;
    m.pcm_sample_rate = m.pend_rate;
    m.play_rate = timer_play_rate(gba, m);
    m.dbg_reverb = m.reverb_strength;
    m.dbg_pcm_rate = m.pcm_sample_rate;
    #[cfg(feature = "mp2kwav")]
    dbgMaster.set(rd8(gba, sound_info + SI_MASTER_VOL as u32) as isize);
    m.rev_period = m.pend_period;
    if m.rev_period < 1 {
        m.rev_period = 1;
    } else if m.rev_period > 16 {
        m.rev_period = 16;
    }
    m.rev_spv = m.pend_spv;
    if m.rev_spv < 16 {
        m.rev_spv = 16;
    } else if m.rev_spv > MP2K_REV_SLOT_LEN {
        m.rev_spv = MP2K_REV_SLOT_LEN;
    }
    if m.reverb_ring.len() as isize != m.rev_period * MP2K_REV_SLOT_LEN * 2 {
        m.reverb_ring = vec![0.0f32; (m.rev_period * MP2K_REV_SLOT_LEN * 2) as usize];
    }
    {
        let cnt = m.pend_cnt;
        m.rev_slot = if cnt <= 1 { 0 } else { m.rev_period - (cnt - 1) };
        if m.rev_slot < 0 || m.rev_slot >= m.rev_period {
            m.rev_slot = 0;
        }
    }
    m.rev_pos = 0;
    m.rev_phase = 0.0;
    m.rev_cell = -1;
    for i in 0..MP2K_MAX_CHANNELS {
        let s = &mut m.samplers[i as usize];
        let p = &m.pend[i as usize];
        if i >= m.pend_maxc || (p.status & CH_ON) == 0 {
            s.active = false;
            continue;
        }
        let wave = p.wave;
        if wave == 0 || (wave >> 24) == 0 {
            s.active = false;
            continue;
        }
        let base = sound_info + (SI_CHANNELS + i * SC_SIZE) as u32;
        let live = rd8(gba, base + SC_STATUS as u32);
        if !m.predict && (live & CH_ON) == 0 && (p.status & CH_STOP) != 0 {
            s.active = false;
            continue;
        }
        let vr: f32;
        let vl: f32;
        let vr_to: f32;
        let vl_to: f32;
        if m.predict && p.pvalid {
            if m.quality {
                vr = p.prf;
                vl = if m.mono_mode != 0 { vr } else { p.plf };
                vr_to = p.prf2;
                vl_to = if m.mono_mode != 0 { vr_to } else { p.plf2 };
            } else {
                vr = (p.pr as f32) / 256.0f32;
                vl = if m.mono_mode != 0 { vr } else { (p.pl as f32) / 256.0f32 };
                vr_to = vr;
                vl_to = vl;
            }
            if p.pr == 0 && (m.mono_mode != 0 || p.pl == 0) && (p.status & CH_STOP) != 0 {
                s.active = false;
                continue;
            }
        } else {
            vr = (rd8(gba, base + SC_ENV_VR as u32) as f32) / 256.0f32;
            vl = if m.mono_mode != 0 {
                vr
            } else {
                (rd8(gba, base + SC_ENV_VL as u32) as f32) / 256.0f32
            };
            vr_to = vr;
            vl_to = vl;
        }
        let ctype = p.ctype;
        let reversed = (ctype & TYPE_REV) != 0;
        let compressed = (ctype & (TYPE_CMP | TYPE_REV)) != 0 && rd16(gba, wave + 0) != 0u16;
        let loop_status = rd16(gba, wave + 2);
        let looping = (loop_status & 0xC000u16) != 0;
        let new_wave_data = wave + 16;
        let started = (p.status & CH_START) != 0;
        let retrig = started
            || !s.active
            || s.wave_data != new_wave_data
            || s.compressed != compressed
            || s.reversed != reversed;
        #[cfg(feature = "mp2kwav")]
        {
            let dumpsel = std::env::var("DINGBAT_CHDUMP").unwrap_or_default();
            if (dumpsel == i.to_string() || dumpsel == "all") && retrig && dbgRetrigLog.get() < 200 {
                println!(
                    "ch{} st={:02X} ct={} evr={} evl={} freq={} nsamp={}",
                    i,
                    p.status as isize & 0xFF,
                    p.ct as isize,
                    rd8(gba, base + SC_ENV_VR as u32) as isize,
                    rd8(gba, base + SC_ENV_VL as u32) as isize,
                    p.freq as isize,
                    rd32(gba, wave + 12) as isize
                );
                dbgRetrigLog.set(dbgRetrigLog.get() + 1);
            }
            if retrig {
                dbgRetrigCount.set(dbgRetrigCount.get() + 1);
            }
        }
        if retrig {
            if m.resync_pending && !started {
                s.phase_frac = 0.0;
                s.tap_i = 0xFFFFFFFFu32;
                s.start_off = 0;
                s.blk_index = 0xFFFFFFFFu32;
                s.active = true;
                s.ended = false;
                s.age = 1;
                let total = rd32(gba, wave + 12);
                let remaining = p.ct;
                s.src_index = if remaining >= 1u32 && remaining <= total { total - remaining } else { 0u32 };
            } else {
                #[cfg(feature = "mp2kwav")]
                {
                    s.chk_off = if started && p.ct < rd32(gba, wave + 12) { p.ct } else { 0u32 };
                }
                s.start_off = 0;
                s.src_index = 0;
                s.phase_frac = 0.0;
                s.tap_i = 0xFFFFFFFFu32;
                s.blk_index = 0xFFFFFFFFu32;
                s.active = true;
                s.ended = false;
                s.age = 0;
            }
        } else {
            s.age += 1;
            #[cfg(feature = "mp2kwav")]
            {
                if s.chk_off != 0u32 && s.age == 1 {
                    // One pass after a note-on that carried a count: where did the
                    // engine actually start? (see gba.rs dbgStartHonoured)
                    let total0 = rd32(gba, wave + 12);
                    if p.ct >= 1u32 && p.ct <= total0 {
                        let epos = (total0 - p.ct) as isize;
                        let adv = ((m.pend_spv as f32) * (s.freq as f32) / (m.pcm_sample_rate.max(1) as f32)) as isize;
                        let d_hon = (epos - (s.chk_off as isize + adv)).abs();
                        let d_ign = (epos - adv).abs();
                        if d_hon <= 4 && d_ign > 4 {
                            dbgStartHonoured.set(dbgStartHonoured.get() + 1);
                        } else if d_ign <= 4 && d_hon > 4 {
                            dbgStartIgnored.set(dbgStartIgnored.get() + 1);
                        } else {
                            dbgStartUnclear.set(dbgStartUnclear.get() + 1);
                        }
                    }
                    s.chk_off = 0;
                }
            }
            let ctv = p.ct;
            let total_sz = rd32(gba, wave + 12);
            if ctv >= 1u32 && ctv <= total_sz {
                let engine_pos = total_sz - ctv;
                let our_pos = if s.reversed { s.start_off + s.src_index } else { s.src_index };
                #[cfg(feature = "mp2kwav")]
                {
                    if std::env::var("DINGBAT_POSDUMP").unwrap_or_default() == i.to_string() && dbgRetrigLog.get() < 400 {
                        println!(
                            "pos ch{} pass={} engine={} ours={}+{:.2} diff={}",
                            i,
                            m.dbg_hook_fires,
                            engine_pos,
                            our_pos,
                            s.phase_frac,
                            engine_pos as isize - our_pos as isize
                        );
                        dbgRetrigLog.set(dbgRetrigLog.get() + 1);
                    }
                }
                let diff = if engine_pos > our_pos { engine_pos - our_pos } else { our_pos - engine_pos };
                let adv = ((m.pend_spv as f32) * (p.freq as f32) / (m.pcm_sample_rate.max(1) as f32)) as u32;
                if diff > (adv / 2).max(32u32) {
                    if s.reversed {
                        s.src_index = if engine_pos >= s.start_off { engine_pos - s.start_off } else { 0u32 };
                    } else {
                        s.src_index = engine_pos;
                    }
                    s.phase_frac = 0.0;
                    s.tap_i = 0xFFFFFFFFu32;
                    s.ended = false;
                    s.blk_index = 0xFFFFFFFFu32;
                }
            }
        }
        s.wave_data = new_wave_data;
        s.compressed = compressed;
        s.reversed = reversed;
        if compressed {
            m.dbg_compressed_used += 1;
        }
        s.use_pcm_rate = (ctype & TYPE_FIX) != 0;
        s.freq = p.freq;
        s.loop_start = rd32(gba, wave + 8);
        let total = rd32(gba, wave + 12);
        s.sample_count = if reversed && s.start_off < total { total - s.start_off } else { total };
        s.looping = looping && !reversed;
        let wave_region = new_wave_data >> 24;
        s.in_rom = wave_region >= 0x08u32 && wave_region <= 0x0Du32;
        if s.in_rom {
            s.rom_off = new_wave_data & 0x01FFFFFFu32;
        }
        s.vol_l = vl;
        s.vol_r = vr;
        s.vol_l_to = vl_to;
        s.vol_r_to = vr_to;
    }
    if !gba.apu.silent {
        render_frame(gba, m);
    }
}

pub fn fifo_dma(gba: &mut Gba, m: &mut Mp2kHle) -> isize {
    for k in 1..=2isize {
        let ku = k as usize;
        if gba.dma.dmacnt_h[ku].enable()
            && gba.dma.dmacnt_h[ku].start_timing() == 3
            && (gba.dma.dmadad[ku] == 0x040000A0u32 || gba.dma.dmadad[ku] == 0x040000A4u32)
        {
            return k;
        }
    }
    -1
}

pub fn ring_slot_bytes(gba: &mut Gba, m: &mut Mp2kHle) -> isize {
    let spv = m.pend_spv;
    let period = m.pend_period;
    if spv <= 0 || period <= 0 {
        return 0;
    }
    if gba.dma.dmacnt_h[1].enable()
        && gba.dma.dmacnt_h[2].enable()
        && gba.dma.dmacnt_h[1].start_timing() == 3
        && gba.dma.dmacnt_h[2].start_timing() == 3
    {
        let a = gba.dma.dmasad[1];
        let b = gba.dma.dmasad[2];
        if b > a && b - a <= 8192u32 && ((b - a) as isize) < spv * period {
            return ((b - a) as isize) / period;
        }
    }
    spv
}

pub fn dma_rate(gba: &mut Gba, m: &mut Mp2kHle, slot_bytes: isize) -> f32 {
    (slot_bytes as f32) * (APU_SAMPLE_RATE as f32) / 548.625f32
}

pub fn pipeline_src(gba: &mut Gba, m: &mut Mp2kHle) -> f32 {
    #[cfg(feature = "mp2kwav")]
    {
        let fixed = std::env::var("DINGBAT_MP2K_PIPE_SRC").unwrap_or_default();
        if fixed.len() > 0 {
            return fixed.trim().parse::<f64>().expect("parseFloat") as f32;
        }
    }
    let sb = ring_slot_bytes(gba, m);
    if sb > 0 && dma_rate(gba, m, sb) >= MP2K_FIFO_FAST_RATE {
        MP2K_FIFO_PIPELINE_FAST
    } else {
        MP2K_FIFO_PIPELINE
    }
}

pub fn pipeline_apu(gba: &mut Gba, m: &mut Mp2kHle, sb: isize) -> f32 {
    ((MP2K_FIFO_REFILL as f32) + pipeline_src(gba, m)) * (APU_SAMPLE_RATE as f32) / dma_rate(gba, m, sb)
}

/// PORT: exported in Nim but called only from on_frame; takes `(gba, m)`.
pub fn hw_latency(gba: &mut Gba, m: &mut Mp2kHle) -> isize {
    let period = m.pend_period;
    let sb = ring_slot_bytes(gba, m);
    if sb <= 0 || period <= 0 {
        return 0;
    }
    let c = fifo_dma(gba, m);
    if c < 0 {
        return 0;
    }
    let base = gba.dma.dmasad[c as usize];
    let src = if c == 1 { m.pend_dma_src } else { gba.dma.src[c as usize] };
    if src < base {
        return 0;
    }
    let ring = period * sb;
    let off = (src - base) as isize;
    if off >= ring {
        return 0;
    }
    let cnt = m.pend_cnt;
    let slot = ((if cnt <= 1 { 0 } else { period - (cnt - 1) }) + m.slot_off) % period;
    let ahead = ((slot * sb - off) % ring + ring) % ring;
    ((ahead as f32) * (APU_SAMPLE_RATE as f32) / dma_rate(gba, m, sb) + pipeline_apu(gba, m, sb)) as isize
}

pub fn learn_slot_offset(gba: &mut Gba, m: &mut Mp2kHle) {
    if m.slot_locked {
        return;
    }
    let sb = ring_slot_bytes(gba, m);
    let period = m.pend_period;
    if sb <= 0 || period <= 0 || sb * period > m.ring_copy.len() as isize {
        return;
    }
    let c = fifo_dma(gba, m);
    if c < 0 {
        return;
    }
    let base = gba.dma.dmasad[c as usize];
    let n = sb * period;
    if m.ring_copy_valid {
        let mut changed: isize = -1;
        let mut nchanged: isize = 0;
        for s in 0..period {
            let mut diff = false;
            for i in s * sb..(s + 1) * sb {
                if read_byte_internal(gba, base + i as u32) != m.ring_copy[i as usize] {
                    diff = true;
                    break;
                }
            }
            if diff {
                nchanged += 1;
                changed = s;
            }
        }
        if nchanged == 1 && m.ring_prev_slot >= 0 {
            let off = (changed - m.ring_prev_slot + period) % period;
            if off == m.slot_off_vote {
                m.slot_votes += 1;
                if m.slot_votes >= 8 {
                    m.slot_off = off;
                    m.slot_locked = true;
                }
            } else {
                m.slot_off_vote = off;
                m.slot_votes = 1;
            }
        }
    }
    for i in 0..n {
        m.ring_copy[i as usize] = read_byte_internal(gba, base + i as u32);
    }
    m.ring_copy_valid = true;
    let cnt = m.pend_cnt;
    m.ring_prev_slot = if cnt <= 1 { 0 } else { period - (cnt - 1) };
}

pub fn measure_latency(gba: &mut Gba, m: &mut Mp2kHle) {
    let c = fifo_dma(gba, m);
    let sb = ring_slot_bytes(gba, m);
    if c < 0 || sb <= 0 {
        return;
    }
    let base = gba.dma.dmasad[c as usize];
    let ring = (m.pend_period * sb) as u32;
    let cur = gba.dma.src[c as usize];
    if cur < base || cur - base >= ring {
        return;
    }
    let curoff = cur - base;
    let prevoff = if m.lat_prev_src >= base && m.lat_prev_src - base < ring {
        m.lat_prev_src - base
    } else {
        curoff
    };
    m.lat_prev_src = cur;
    let moved = (curoff + ring - prevoff) % ring;
    let rate = dma_rate(gba, m, sb);
    let src_cycles = (CPU_CLOCK_SPEED as f32) / rate;
    let now_cyc = gba.scheduler.cycles as i64;
    let mut i: isize = 0;
    while i < m.lat_n {
        let start = m.lat_slot[i as usize];
        let dist = (curoff + ring - start) % ring;
        let waited = now_cyc - m.lat_at[i as usize];
        if moved > 0u32 && dist < moved {
            let xoff = start - (start % MP2K_FIFO_REFILL);
            let past = (curoff + ring - xoff) % ring;
            let n: isize = if past == 0u32 {
                -1
            } else {
                ((past - MP2K_FIFO_REFILL) / MP2K_FIFO_REFILL) as isize
            };
            let cross = ((gba.dma.fifo_xfer_cycle[c as usize] - m.lat_at[i as usize]) as f32)
                - (n as f32) * (MP2K_FIFO_REFILL as f32) * src_cycles;
            let queue = ((MP2K_FIFO_REFILL - 1) as f32) + ((start - xoff) as f32) + pipeline_src(gba, m);
            let lat = cross / (APU_SAMPLE_PERIOD as f32) + queue * (APU_SAMPLE_RATE as f32) / rate;
            #[cfg(feature = "mp2kwav")]
            {
                if std::env::var("DINGBAT_LATDUMP").unwrap_or_default() == "1" && dbgLatDump.get() < 40 {
                    dbgLatDump.set(dbgLatDump.get() + 1);
                    println!(
                        "lat start={} curoff={} prevoff={} xoff={} n={} xfer-now={} hook-now={} cross={} queue={} lat={} ring={} sb={}",
                        start,
                        curoff,
                        prevoff,
                        xoff,
                        n,
                        gba.dma.fifo_xfer_cycle[c as usize] - now_cyc,
                        m.lat_at[i as usize] - now_cyc,
                        nim_float32_str(cross),
                        nim_float32_str(queue),
                        nim_float32_str(lat),
                        ring,
                        sb
                    );
                }
            }
            if lat > 0.0 {
                if m.lat_count == 0 {
                    m.lat_avg = lat;
                } else {
                    m.lat_avg += (lat - m.lat_avg) * 0.125f32;
                }
                m.lat_count += 1;
            }
            for j in i..m.lat_n - 1 {
                m.lat_slot[j as usize] = m.lat_slot[(j + 1) as usize];
                m.lat_at[j as usize] = m.lat_at[(j + 1) as usize];
            }
            m.lat_n -= 1;
        } else if waited > 6 * 550 * (APU_SAMPLE_PERIOD as i64) {
            for j in i..m.lat_n - 1 {
                m.lat_slot[j as usize] = m.lat_slot[(j + 1) as usize];
                m.lat_at[j as usize] = m.lat_at[(j + 1) as usize];
            }
            m.lat_n -= 1;
        } else {
            i += 1;
        }
    }
    let cnt = m.pend_cnt;
    let slot = ((if cnt <= 1 { 0 } else { m.pend_period - (cnt - 1) }) + m.slot_off) % m.pend_period;
    if m.lat_n < m.lat_slot.len() as isize {
        m.lat_slot[m.lat_n as usize] = (slot * sb) as u32;
        m.lat_at[m.lat_n as usize] = gba.scheduler.cycles as i64;
        m.lat_n += 1;
    }
}

pub fn check_predictions(gba: &mut Gba, m: &mut Mp2kHle, sound_info: u32) {
    for i in 0..m.pend_maxc {
        let p = &m.pend[i as usize];
        let base = sound_info + (SI_CHANNELS + i * SC_SIZE) as u32;
        let st = rd8(gba, base + SC_STATUS as u32);
        if (p.status & CH_ON) == 0 && (st & CH_ON) != 0 && (st & CH_START) == 0 {
            m.seq_late += 1;
        }
        if !p.pvalid {
            continue;
        }
        if (st & CH_START) != 0 || (st & CH_ON) == 0 {
            continue;
        }
        let r = rd8(gba, base + SC_ENV_VR as u32) as isize;
        let l = rd8(gba, base + SC_ENV_VL as u32) as isize;
        if (r - p.pr as isize).abs() <= 1 && (m.pend_mono != 0 || (l - p.pl as isize).abs() <= 1) {
            m.pred_ok += 1;
        } else {
            m.pred_bad += 1;
            #[cfg(feature = "mp2kwav")]
            {
                if std::env::var("DINGBAT_PREDDUMP").unwrap_or_default() == "1" && m.pred_bad <= 40 {
                    let b = |gba: &mut Gba, o: isize| rd8(gba, base + o as u32) as isize;
                    println!(
                        "predmiss ch{} snap st={:02X} pred r{} l{} actual r{} l{} now st={:02X} ev={} a{} d{} s{} r{} rV{} lV{} +C..F {}/{}/{}/{} +10..13 {}/{}/{}/{}",
                        i,
                        p.status,
                        p.pr as isize,
                        p.pl as isize,
                        r,
                        l,
                        b(gba, SC_STATUS),
                        b(gba, SC_ENV_VOL),
                        b(gba, SC_ATTACK),
                        b(gba, SC_DECAY),
                        b(gba, SC_SUSTAIN),
                        b(gba, SC_RELEASE),
                        b(gba, SC_VOL_R),
                        b(gba, SC_VOL_L),
                        b(gba, 0x0C),
                        b(gba, 0x0D),
                        b(gba, 0x0E),
                        b(gba, 0x0F),
                        b(gba, 0x10),
                        b(gba, 0x11),
                        b(gba, 0x12),
                        b(gba, 0x13)
                    );
                }
            }
        }
    }
    let failed = m.pred_bad >= 8 && m.pred_bad * 20 > m.pred_ok + m.pred_bad;
    if failed {
        m.predict = false;
    }
}
