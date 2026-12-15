//! Camelot "Bon" sound-driver HLE for Golden Sun: a shadow of Camelot's own PCM
//! mixer, built only with the `gsbon` feature (`gba.gs_bon` stays None
//! otherwise). The game runs the stock m4a sequencer and SoundInfo /
//! SoundChannel work area ("Smsh" at GS_SOUNDINFO_PTR_ADDR) but replaces
//! SoundMain, so the m4a lock is never taken (the MP2K HLE never engages) and
//! the envelope outputs that HLE reads are never written: per-side gains come
//! from the raw fields instead (gs_on_frame).
//!
//! Sources: the stock m4a struct layout (mp2k.rs) for the offsets;
//! ipatix/gba-hq-mixer (MIT) and ipatix/agbplay (LGPL-3) read for facts about
//! this mixer family (the reverb and saw-wave descriptions, checked against the
//! game's own mixer), no code copied; this project's runtime probing and
//! disassembly of the game's IWRAM mixer copy for everything else; GBATEK for
//! the DirectSound FIFO/DMA.
//!
//! Driver facts (GS1 USA, disassembly):
//! * The mixer is copied at boot from ROM (file 0x770, 0xC88 bytes) to IWRAM.
//!   Block bytes 0x380..0x828 never change at runtime (the self-modifying inner
//!   loops start at +0x828): the detection fingerprint. Per-channel processing
//!   (Thumb, block +0x658) is entered once a frame from the VBlank handler with
//!   START bits intact and envelopes not yet stepped, hence gs_env_step.
//! * Resample step = freq (+0x20, integer Hz) * SoundInfo.divFreq (+0x18), 9.23
//!   fixed point per source sample. divFreq 399 for 21024 Hz is ~143 ppm sharp;
//!   the integer product is replicated to stay phase-locked.
//! * Camelot 4-bit ADPCM (negative WaveData.size; Mario Tennis) is not handled.
//!
//! Every function takes the machine and reaches the HLE through
//! `gba.gs_bon()`. A sampler is a copy of the (Copy) sampler, written back at
//! the end of the loop body.

use super::*;

pub const GS_SOUNDINFO_PTR_ADDR: u32 = 0x03007FF0u32;
pub const GS_IDENT: u32 = 0x68736D53u32;
pub const GS_MAX_CHANNELS: usize = 12;
pub const GS_REV_SLOT_LEN: isize = 1024;

/// Constants for one known Bon-driver build. A ROM whose block matches no row
/// is left alone: do not guess values for unprobed builds. Offsets are from the
/// fingerprint match (`fp_addr`): regional builds link the byte-identical block
/// at different IWRAM addresses.
#[derive(Clone, Copy)]
pub struct GsBonBuild {
    pub name: &'static str,
    /// Length of the never-modified range (the CRC window).
    pub fp_len: isize,
    pub fp_first: u32,
    /// CRC-32 (IEEE, reflected) of the range.
    pub fp_crc: u32,
    /// Per-channel processing entry, Thumb bit set (the CPU's PC compare).
    pub entry_off: u32,
    pub max_chans: usize,
    pub rev_model: GsRevModel,
    /// First of the two reverb seed instructions (gs_parse_reverb); 0 = none.
    pub rev_insn_off: u32,
    /// Output calibration, A/B against the real FIFO on the build's title
    /// music: double-buffer latency in video frames, and makeup gain on the
    /// *128 FIFO-latch mapping.
    pub db_delay_frames: f32,
    pub makeup: f32,
}

// Golden Sun: USA links the block at 0x03000000 (fingerprint at block +0x380).
// The UE/F/G/I/S releases carry a byte-identical block; J differs in one
// instruction at block +0x214 (a sequencer-side table bound outside every path
// the HLE reads); translation patches leave the block untouched. Mario Golf:
// Advance Tour and Mario Tennis: Power Tour ship a related but different build,
// deliberately unsupported (the CRC rejects them; fp_give_up stops the scan).
pub const GS_BUILDS: [GsBonBuild; 1] = [GsBonBuild {
    name: "GS1",
    fp_len: 0x4A8,
    fp_first: 0xE020C001u32,
    fp_crc: 0x7CB231ADu32,
    entry_off: 0x2D9u32, // block +0x658 | Thumb
    max_chans: 8,
    rev_model: GsRevModel::ParsedShift,
    rev_insn_off: 0x858u32, // block +0xBD8
    db_delay_frames: 1.0f32,
    makeup: 1.0f32,
}];

pub const GSC_STATUS: u32 = 0x00;
pub const GSC_TYPE: u32 = 0x01;
// The stock layout calls +2 rightVolume, but this driver's packer feeds +2 to
// the FIFO A lane: per-side RMS matches the real FIFO A/B this way round.
pub const GSC_VOL_A: u32 = 0x02;
pub const GSC_VOL_B: u32 = 0x03;
pub const GSC_ATTACK: u32 = 0x04;
pub const GSC_DECAY: u32 = 0x05;
pub const GSC_SUSTAIN: u32 = 0x06;
pub const GSC_RELEASE: u32 = 0x07;
pub const GSC_ENV_VOL: u32 = 0x09;
pub const GSC_ECHO_VOL: u32 = 0x0C;
pub const GSC_ECHO_LEN: u32 = 0x0D;
pub const GSC_CT: u32 = 0x18;
pub const GSC_FREQ: u32 = 0x20;
pub const GSC_WAVE: u32 = 0x24;
pub const GSC_CUR: u32 = 0x28;
pub const GSC_SIZE: u32 = 64;

pub const GSI_REVERB: u32 = 0x05;
pub const GSI_MAX_CHANS: u32 = 0x06;
pub const GSI_MASTER_VOL: u32 = 0x07;
pub const GSI_DMA_PERIOD: u32 = 0x0B;
pub const GSI_SPV: u32 = 0x10;
pub const GSI_PCM_RATE: u32 = 0x14;
pub const GSI_DIV_FREQ: u32 = 0x18;

pub const GS_START: u8 = 0x80u8;
pub const GS_STOP: u8 = 0x40u8;
pub const GS_LOOP: u8 = 0x10u8;
pub const GS_IEC: u8 = 0x04u8;
pub const GS_ON: u8 = 0xC7u8;

impl Gba {
    pub fn new_gs_bon(&self) -> GsBonHle {
        let _ = self;
        GsBonHle { hook_addr: 0xFFFFFFFFu32, ..Default::default() }
    }

    #[inline]
    pub fn grd8(&mut self, a: u32) -> u8 {
        self.read_byte_internal(a)
    }
    #[inline]
    pub fn grd32(&mut self, a: u32) -> u32 {
        self.read_word_internal(a)
    }

    pub fn gs_state_loaded(&mut self) {
        let g = self.gs_bon();
        for i in 0..GS_MAX_CHANNELS {
            g.samplers[i] = GsBonSampler::default();
        }
        for v in g.out_delay.iter_mut() {
            *v = 0;
        }
        g.out_delay_w = 0;
        for v in g.rev_ring.iter_mut() {
            *v = 0.0;
        }
        g.rev_slot = 0;
        g.rev_pos = 0;
        g.frame_pos = 0;
        g.resync_pending = true;
    }

    // ---- Detection: SoundInfo ident + code fingerprint of the IWRAM mixer ----
    // Exclusive with the MP2K HLE: stock m4a games never carry the Bon code
    // bytes, and Bon games never take the m4a lock.

    pub fn gs_crc32(&mut self, base: u32, len: isize) -> u32 {
        let mut crc = 0xFFFFFFFFu32;
        for i in 0..len {
            crc ^= self.grd8(base + i as u32) as u32;
            for _ in 0..8 {
                if (crc & 1u32) != 0 {
                    crc = (crc >> 1) ^ 0xEDB88320u32;
                } else {
                    crc >>= 1;
                }
            }
        }
        !crc
    }

    pub fn gs_frame_poll(&mut self) {
        let sip = self.grd32(GS_SOUNDINFO_PTR_ADDR);
        let plausible = (sip >> 24) == 0x02u32 || (sip >> 24) == 0x03u32;
        let mut ident = 0u32;
        if plausible {
            ident = self.grd32(sip);
        }
        if self.gs_bon().engaged {
            let g = self.gs_bon();
            if ident != GS_IDENT {
                g.engaged = false;
                for i in 0..GS_MAX_CHANNELS {
                    g.samplers[i].active = false;
                }
            } else {
                g.sound_info = sip;
            }
            return;
        }
        if ident != GS_IDENT {
            return;
        }
        if self.mp2k.is_some() && self.mp2k_ref().engaged {
            return;
        }
        if self.gs_bon().fp_give_up {
            return;
        }
        // Word-aligned IWRAM scan, prefiltered on the range's first word: 8K
        // reads a frame while an unclaimed "Smsh" area exists, until 32 failed
        // frames mark it as no known Bon build.
        let mut any_prefilter = false;
        let mut off = 0u32;
        while off < 0x8000u32 {
            let w = self.grd32(0x03000000u32 + off);
            for bi in 0..GS_BUILDS.len() {
                let b = GS_BUILDS[bi];
                if w != b.fp_first || off as isize + b.fp_len > 0x8000 {
                    continue;
                }
                any_prefilter = true;
                let base = 0x03000000u32 + off;
                if self.gs_crc32(base, b.fp_len) == b.fp_crc {
                    let g = self.gs_bon();
                    g.sound_info = sip;
                    g.build = bi;
                    g.fp_addr = base;
                    g.hook_addr = base + b.entry_off;
                    g.rev_insn_addr = if b.rev_insn_off != 0 { base + b.rev_insn_off } else { 0u32 };
                    g.rev_model = b.rev_model;
                    g.engaged = true;
                    g.resync_pending = true;
                    g.frame_pos = 0;
                    let want = (b.db_delay_frames * (g.frame_len as f32)) as isize;
                    if !g.db_delay_ovr && want != g.db_delay {
                        g.db_delay = want;
                        g.out_delay = vec![0i16; core::cmp::max(2, want * 2) as usize];
                        g.out_delay_w = 0;
                    }
                    return;
                }
            }
            off += 4;
        }
        if any_prefilter {
            let g = self.gs_bon();
            g.fp_fails += 1;
            if g.fp_fails > 32 {
                g.fp_give_up = true;
            }
        }
    }

    // ---- Per-frame channel refresh at the mixer-entry hook ----

    /// The driver's per-frame envelope step (block +0x658), predicted from last
    /// frame's RAM env since the hook runs first; nothing is written back.
    /// Stock m4a statusFlags (START 0x80 / STOP 0x40 / LOOP 0x10 / IEC 0x04 /
    /// phase 0..3): attack additive, decay and release multiplicative (x/256),
    /// pseudo-echo hold at pseudoEchoVolume for pseudoEchoLength frames;
    /// note-on sets ct = size, env = 0 and applies the attack step the same
    /// frame. Returns (env, alive, started).
    pub fn gs_env_step(&mut self, base: u32, status: u8) -> (u8, bool, bool) {
        let env = self.grd8(base + GSC_ENV_VOL);
        let started = (status & GS_START) != 0;
        if started {
            if (status & GS_STOP) != 0 {
                return (0u8, false, false);
            }
            let mut e = self.grd8(base + GSC_ATTACK) as isize;
            if e > 255 {
                e = 255;
            }
            return (e as u8, true, true);
        }
        if (status & GS_IEC) != 0 {
            let el = self.grd8(base + GSC_ECHO_LEN);
            if el <= 1u8 {
                return (0u8, false, false);
            }
            return (env, true, false);
        }
        if (status & GS_STOP) != 0 {
            let rel = self.grd8(base + GSC_RELEASE) as u32;
            let echo = self.grd8(base + GSC_ECHO_VOL);
            let e = ((env as u32) * rel) >> 8;
            if e > echo as u32 {
                return (e as u8, true, false);
            }
            if echo == 0 {
                return (0u8, false, false);
            }
            return (echo, true, false);
        }
        match status & 3u8 {
            2u8 => {
                let dec = self.grd8(base + GSC_DECAY) as u32;
                let e = ((env as u32) * dec) >> 8;
                let sus = self.grd8(base + GSC_SUSTAIN);
                if e > sus as u32 {
                    return (e as u8, true, false);
                }
                if sus == 0u8 {
                    let echo = self.grd8(base + GSC_ECHO_VOL);
                    if echo == 0 {
                        return (0u8, false, false);
                    }
                    return (echo, true, false);
                }
                (sus, true, false)
            }
            3u8 => {
                let mut e = env as isize + self.grd8(base + GSC_ATTACK) as isize;
                if e > 255 {
                    e = 255;
                }
                (e as u8, true, false)
            }
            _ => (env, true, false),
        }
    }

    /// The reverb shift amounts A and B, runtime-patched into the two seed
    /// instructions (shift-immediate, bits 11..7), so read from the live code
    /// every frame; any other opcode turns reverb off. SoundInfo.reverb is not
    /// consulted. Mechanism: the reverb block in gs_render_sample.
    pub fn gs_parse_reverb(&mut self) {
        self.gs_bon().rev_coef_new = 0.0;
        self.gs_bon().rev_coef_old = 0.0;
        let rev_insn_addr = self.gs_bon().rev_insn_addr;
        if rev_insn_addr == 0 {
            return;
        }
        let i0 = self.grd32(rev_insn_addr);
        let i1 = self.grd32(rev_insn_addr + 4);
        if (i0 & 0xFFFFF07Fu32) == 0xE1B06044u32 && (i1 & 0xFFFFF07Fu32) == 0xE096604Bu32 {
            let a = ((i0 >> 7) & 31) as isize;
            let b = ((i1 >> 7) & 31) as isize;
            if (17..=30).contains(&a) && (17..=30).contains(&b) {
                let g = self.gs_bon();
                g.rev_coef_new = 1.0f32 / ((1isize << (a - 16)) as f32);
                g.rev_coef_old = 1.0f32 / ((1isize << (b - 17)) as f32);
            }
        }
    }

    pub fn gs_on_frame(&mut self) {
        let sound_info = self.gs_bon().sound_info;
        let mut maxc = self.grd8(sound_info + GSI_MAX_CHANS) as usize;
        let build = self.gs_bon().build;
        if maxc > GS_BUILDS[build].max_chans {
            maxc = GS_BUILDS[build].max_chans;
        }
        let v = self.grd8(sound_info + GSI_REVERB);
        self.gs_bon().reverb_strength = v;
        let v = self.grd8(sound_info + GSI_DMA_PERIOD) as isize;
        self.gs_bon().rev_period = v;
        {
            let g = self.gs_bon();
            g.rev_period = g.rev_period.clamp(1, 16);
        }
        let v = self.grd32(sound_info + GSI_PCM_RATE) as isize;
        self.gs_bon().src_rate = v;
        {
            let g = self.gs_bon();
            if g.src_rate < 1024 || g.src_rate > 65536 {
                g.src_rate = 21024;
            }
        }
        let v = self.grd32(sound_info + GSI_DIV_FREQ);
        self.gs_bon().div_freq = v;
        {
            let g = self.gs_bon();
            if g.div_freq == 0 || g.div_freq > 0xFFFFu32 {
                g.div_freq = (8388608 / g.src_rate) as u32;
            }
        }
        match self.gs_bon().rev_model {
            GsRevModel::ParsedShift => {
                // A ring of rev_period+1 one-frame slots: the cross tap reads
                // the slot about to be overwritten, read before write like the
                // real loop. Kept while engaged so a mid-song reverb change
                // echoes real history.
                self.gs_parse_reverb();
                let g = self.gs_bon();
                let want = (g.rev_period + 1) * GS_REV_SLOT_LEN * 2;
                if g.rev_ring.len() as isize != want {
                    g.rev_ring = vec![0.0f32; want as usize];
                    g.rev_slot = 0;
                }
                g.rev_slot = if g.rev_slot + 1 > g.rev_period { 0 } else { g.rev_slot + 1 };
                g.rev_pos = 0;
            }
        }
        self.gs_bon().frame_pos = 0;
        for i in 0..GS_MAX_CHANNELS {
            let mut s = self.gs_bon().samplers[i];
            'body: {
                if i >= maxc {
                    s.active = false;
                    break 'body;
                }
                let base = sound_info + 0x50 + i as u32 * GSC_SIZE;
                let status = self.grd8(base + GSC_STATUS);
                if (status & GS_ON) == 0 {
                    s.active = false;
                    break 'body;
                }
                let ctype = self.grd8(base + GSC_TYPE);
                if (ctype & 0x07u8) != 0 {
                    // CGB-routed note: never a PCM channel
                    s.active = false;
                    break 'body;
                }
                let wave = self.grd32(base + GSC_WAVE);
                if wave == 0 || (wave >> 24) == 0 {
                    s.active = false;
                    break 'body;
                }
                let (env, alive, started) = self.gs_env_step(base, status);
                if !alive {
                    s.active = false;
                    break 'body;
                }
                let size = self.grd32(wave + 12);
                let loop_start = self.grd32(wave + 8);
                if (size & 0x80000000u32) != 0 {
                    s.active = false;
                    break 'body;
                }
                // Synth instrument: one period = 64 source samples at the
                // channel frequency (32-bit wrapping phase); data[1] picks the
                // generator (gs_synth_sample).
                let synth = size == 0 && loop_start == 0;
                if synth {
                    self.gs_bon().dbg_synth_chframes += 1;
                }
                #[cfg(feature = "mp2kwav")]
                {
                    let g = self.gs_bon();
                    let mut seen = false;
                    for &w in g.dbg_waves.iter() {
                        if w == wave {
                            seen = true;
                            break;
                        }
                    }
                    if !seen && g.dbg_waves.len() < 512 {
                        g.dbg_waves.push(wave);
                    }
                }
                let data = wave + 16;
                let looping = (self.grd8(wave + 3) >> 6) != 0; // high byte of the u16 at +2
                let retrig = started || !s.active || s.wave_data != data || s.synth != synth;
                if retrig {
                    if self.gs_bon().resync_pending && !started && !synth {
                        // After a state load: resume mid-note at the engine's
                        // position (ct = source samples remaining).
                        let remaining = self.grd32(base + GSC_CT);
                        s.src_index = if remaining >= 1u32 && remaining <= size { size - remaining } else { 0u32 };
                        s.age = 1;
                    } else {
                        s.src_index = 0;
                        s.age = 0;
                    }
                    s.phase_frac = 0.0;
                    s.need_fetch = true;
                    s.tap0 = 0.0;
                    s.tap1 = 0.0;
                    s.tap2 = 0.0;
                    s.tap3 = 0.0;
                    s.phase_u = 0;
                    s.saw_iir = 0;
                    s.src_carry = 0.0;
                    s.active = true;
                    if synth {
                        s.synth_kind = self.grd8(data + 1);
                        s.duty_base = self.grd8(data + 2);
                        s.duty_step = self.grd8(data + 3);
                        s.duty_depth = self.grd8(data + 4);
                        s.duty_phase0 = self.grd8(data + 5);
                        s.duty_acc = 0; // the driver keeps it in ct, zeroed at note-on
                    }
                } else {
                    s.age += 1;
                }
                s.wave_data = data;
                s.synth = synth;
                s.freq = self.grd32(base + GSC_FREQ);
                s.loop_start = loop_start;
                s.sample_count = size;
                s.looping = looping && !synth;
                let div_freq = self.gs_bon().div_freq;
                let src_rate = self.gs_bon().src_rate;
                let eff_hz = (s.freq as f64) * (div_freq as f64) * (src_rate as f64) / 8388608.0;
                s.freq_step = (eff_hz / (APU_SAMPLE_RATE as f64)) as f32;
                if synth {
                    // 2^32 = one period. synth_step runs at the render rate,
                    // saw_step at the driver's (the saw shaper is a source-rate
                    // IIR). The square's duty threshold is recomputed once a
                    // frame from a wrapping u8 accumulator (data[3] step,
                    // data[5] offset) folded into a triangle, scaled by data[4]
                    // over the base data[2]; the u32 multiply-add wraps.
                    s.synth_step = (eff_hz * 4294967296.0 / (64.0 * (APU_SAMPLE_RATE as f64))) as u32;
                    s.saw_step = (eff_hz * 4294967296.0 / (64.0 * (src_rate as f64))) as u32;
                    s.duty_acc += s.duty_step;
                    let u = s.duty_acc + s.duty_phase0;
                    let f24 = if u >= 128u8 { ((255u8 - u) as u32) << 16 | 0xFFFFu32 } else { (u as u32) << 16 };
                    s.duty_thresh = f24 * (s.duty_depth as u32) + ((s.duty_base as u32) << 24);
                }
                let wave_region = data >> 24;
                s.in_rom = (0x08u32..=0x0Du32).contains(&wave_region);
                if s.in_rom {
                    s.rom_off = data & 0x01FFFFFFu32;
                }
                // Per-side gain = sideVolume * env >> 9 (0..63), over 64; ramped
                // from last frame's value across the frame (gs_ramp).
                let enveff = env as u32;
                let gl = (((self.grd8(base + GSC_VOL_A) as u32) * enveff) >> 9) as f32 / 64.0f32;
                let gr = (((self.grd8(base + GSC_VOL_B) as u32) * enveff) >> 9) as f32 / 64.0f32;
                if retrig && !self.gs_bon().resync_pending {
                    s.vol_l0 = gl;
                    s.vol_r0 = gr;
                } else {
                    s.vol_l0 = s.vol_l1;
                    s.vol_r0 = s.vol_r1;
                }
                s.vol_l1 = gl;
                s.vol_r1 = gr;
            }
            self.gs_bon().samplers[i] = s;
        }
        self.gs_bon().engaged_frames += 1;
        self.gs_bon().resync_pending = false;
    }
}

// ---- Rendering: one stereo sample per APU tick at 32768 Hz ----
// The MP2K HLE's forward-stepping shape: per channel a 4-sample history plus a
// fractional phase, a source sample fetched only when the cursor crosses a
// boundary, Catmull-Rom through the history. The cursor helpers are this
// module's own: GsBonSampler has no backfill, so a decimating step skips source
// samples.

impl GsBonSampler {
    #[inline]
    pub fn gs_push_tap(&mut self, v: f32) {
        (self.tap3, self.tap2, self.tap1, self.tap0) = (self.tap2, self.tap1, self.tap0, v);
    }

    pub fn gs_advance(&mut self) {
        let p = self.phase_frac + self.freq_step;
        let whole = p as u32;
        self.phase_frac = p - whole as f32;
        if whole == 0u32 {
            return;
        }
        self.src_index += whole;
        self.need_fetch = true;
        if self.src_index < self.sample_count {
            return;
        }
        if self.looping && self.loop_start < self.sample_count {
            let span = self.sample_count - self.loop_start;
            self.src_index = self.loop_start + (self.src_index - self.sample_count) % span;
        } else {
            self.src_index = self.sample_count;
            self.need_fetch = false;
        }
    }
}

/// Linear gain ramp from last frame's value, so per-frame envelope steps do not
/// zipper.
#[inline]
pub fn gs_ramp(last: f32, now: f32, t: f32) -> f32 {
    last + (now - last) * t
}

impl Gba {
    #[inline]
    pub fn gs_wave_s8(&mut self, s: &GsBonSampler, rmask: u32, idx: u32) -> f32 {
        if s.in_rom {
            (self.cartridge.rom[((s.rom_off + idx) & rmask) as usize] as i8) as f32
        } else {
            (self.grd8(s.wave_data + idx) as i8) as f32
        }
    }
}

impl GsBonSampler {
    /// Oscillator output in s8 units, advanced one 32768 Hz output sample:
    /// data[1] 0 = duty-modulated square, 1 = saw shaped through a one-pole
    /// IIR, else the phase folded into a triangle at the half period.
    #[inline]
    pub fn gs_synth_sample(&mut self, src_ratio: f32) -> f32 {
        let result: f32;
        match self.synth_kind {
            0u8 => {
                result = if self.phase_u < self.duty_thresh { 64.0f32 } else { -64.0f32 };
                self.phase_u += self.synth_step;
            }
            1u8 => {
                // The IIR pole is tied to the driver's rate: run it on a
                // source-sample clock and hold between ticks, as the FIFO does.
                self.src_carry += src_ratio;
                while self.src_carry >= 1.0f32 {
                    self.src_carry -= 1.0f32;
                    self.phase_u += self.saw_step;
                    let p = self.phase_u;
                    let ramp = ((p >> 24) as i32) - 112i32 - (((p >> 26) & 31) as i32);
                    self.saw_iir = ramp + (self.saw_iir >> 1);
                }
                result = (self.saw_iir as f32) * 0.5f32;
            }
            _ => {
                self.phase_u += self.synth_step;
                let p = self.phase_u;
                result = if p < 0x80000000u32 {
                    (((p >> 23) as i32) as f32) - 128.0f32
                } else {
                    384.0f32 - (((p >> 23) as i32) as f32)
                };
            }
        }
        result
    }
}

impl Gba {
    /// Stands in for the DirectSound FIFO A/B latches (A = left, B = right).
    pub fn gs_render_sample(&mut self) -> (i16, i16) {
        if !self.gs_bon().engaged {
            return (0i16, 0i16);
        }
        let outl: i16;
        let outr: i16;
        {
            let mut accl = 0.0f32;
            let mut accr = 0.0f32;
            let (frame_len, frame_pos, src_rate) = {
                let g = self.gs_bon();
                (g.frame_len, g.frame_pos, g.src_rate)
            };
            let t = if frame_len > 0 { (frame_pos as f32) / (frame_len as f32) } else { 0.0f32 };
            let src_ratio = if src_rate > 0 {
                (src_rate as f32) / (APU_SAMPLE_RATE as f32)
            } else {
                21024.0f32 / (APU_SAMPLE_RATE as f32)
            };
            let rmask = self.cartridge.rom_mask;
            for i in 0..GS_MAX_CHANNELS {
                let mut s = self.gs_bon().samplers[i];
                if !s.active {
                    continue;
                }
                let mut sample: f32;
                if s.synth {
                    sample = s.gs_synth_sample(src_ratio);
                } else {
                    if s.need_fetch && s.src_index < s.sample_count {
                        let v = self.gs_wave_s8(&s, rmask, s.src_index);
                        s.gs_push_tap(v);
                        s.need_fetch = false;
                    }
                    // The real mixer is linear; one sample of extra latency buys
                    // a neighbour on each side of the segment (tap2 -> tap1).
                    sample = catmull_rom(s.tap3, s.tap2, s.tap1, s.tap0, s.phase_frac);
                    s.gs_advance();
                }
                sample /= 128.0f32;
                let vl = gs_ramp(s.vol_l0, s.vol_l1, t);
                let vr = gs_ramp(s.vol_r0, s.vol_r1, t);
                accl += sample * vl;
                accr += sample * vr;
                self.gs_bon().samplers[i] = s;
            }
            let g = self.gs_bon();
            g.frame_pos += 1;
            if g.frame_len > 0 && g.frame_pos >= g.frame_len {
                g.frame_pos = g.frame_len;
            }
            // Reverb (the driver's output loop, block +0xB60..+0xC78): after
            // clamping, the mixer packs the 16-bit mix into s8 FIFO bytes,
            // first reading the old bytes it overwrites (pcmDmaPeriod frames
            // ago), then seeds the next frame's mix buffer with a same-side tap
            // one frame back (gain 2^-(A-16), rev_coef_new) plus a cross-side
            // tap pcmDmaPeriod+1 frames back quantized through the s8 byte
            // (gain 2^-(B-17), rev_coef_old). Norm units: FIFO byte = norm * 64,
            // so the quantization is floor(x*64)/64 and the halfword
            // saturation +-2.0.
            let mut outl_f = accl;
            let mut outr_f = accr;
            if !g.rev_ring.is_empty() {
                let cap = GS_REV_SLOT_LEN;
                let i = if g.rev_pos < cap { g.rev_pos } else { cap - 1 };
                let nslots = g.rev_ring.len() as isize / (cap * 2);
                let cur = ((g.rev_slot * cap + i) * 2) as usize;
                let prevs = if g.rev_slot == 0 { nslots - 1 } else { g.rev_slot - 1 };
                let prev = ((prevs * cap + i) * 2) as usize;
                if g.rev_coef_new > 0.0f32 || g.rev_coef_old > 0.0f32 {
                    let oldl = ((g.rev_ring[cur] * 64.0f32).floor() as isize).clamp(-128, 127) as f32 / 64.0f32;
                    let oldr = ((g.rev_ring[cur + 1] * 64.0f32).floor() as isize).clamp(-128, 127) as f32 / 64.0f32;
                    outl_f = accl + g.rev_coef_new * g.rev_ring[prev] + g.rev_coef_old * oldr;
                    outr_f = accr + g.rev_coef_new * g.rev_ring[prev + 1] + g.rev_coef_old * oldl;
                }
                outl_f = outl_f.clamp(-2.0f32, 2.0f32);
                outr_f = outr_f.clamp(-2.0f32, 2.0f32);
                g.rev_ring[cur] = outl_f;
                g.rev_ring[cur + 1] = outr_f;
                g.rev_pos += 1;
            }
            // FIFO byte = norm * 64 and the APU latches bytes << 1: *128, clamped
            // to the byte range << 1.
            let mk = if g.makeup > 0.0f32 { g.makeup } else { GS_BUILDS[g.build].makeup };
            let li = (outl_f * 128.0f32 * mk) as i32;
            let ri = (outr_f * 128.0f32 * mk) as i32;
            outl = li.clamp(-256, 254) as i16;
            outr = ri.clamp(-256, 254) as i16;
        }
        // Double-buffer latency: the FIFO DMA drains the chunk mixed at V-blank
        // N later; delay the stream to line up.
        let g = self.gs_bon();
        let mut eoutl = outl;
        let mut eoutr = outr;
        if g.db_delay > 0 && g.out_delay.len() >= 2 {
            let slots = (g.out_delay.len() >> 1) as isize;
            if g.out_delay_w >= slots {
                g.out_delay_w = 0;
            }
            let wi = (g.out_delay_w << 1) as usize;
            eoutl = g.out_delay[wi];
            eoutr = g.out_delay[wi + 1];
            g.out_delay[wi] = outl;
            g.out_delay[wi + 1] = outr;
            g.out_delay_w += 1;
        }
        #[cfg(feature = "mp2kwav")]
        MP2K_WAV_CAPTURE.with(|c| {
            let mut c = c.borrow_mut();
            c.push(eoutl);
            c.push(eoutr);
        });
        (eoutl, eoutr)
    }

    pub fn init_gs_bon(&mut self) {
        let g = self.gs_bon();
        g.frame_len = APU_SAMPLE_RATE / 60;
        g.db_delay = g.frame_len;
        g.out_delay = vec![0i16; (g.db_delay * 2) as usize];
        g.out_delay_w = 0;
    }
}
