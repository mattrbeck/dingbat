//! MP2K / M4A ("Sappy") sound-engine HLE: re-renders the common MP2K music
//! mixer at the APU's 32768 Hz instead of the game's ~13 kHz FIFO stream. Off
//! by default (gba.mp2k_hle); not cycle-accurate. The engine and each mixer
//! pass are detected at runtime from the driver's own writes to its SoundInfo
//! work area, with no ROM signature or code address (mp2k_sound_write_m,
//! mp2k_b.rs); SoundInfo is re-read every pass. Shadow state is not
//! serialized, so save states are identical with the HLE on or off; every
//! state or rollback load rebuilds it from RAM (mp2k_state_loaded).
//!
//! Provenance: this project's own MIT-licensed code. Every driver behaviour it
//! models was established by running the driver in this emulator: the probe
//! songs P1..P11 and the rig scenarios of tools/mp2kprobe, read back from the
//! driver's own pcmBuffer by the mp2k_probe harness (dingbat-tests). The P and
//! rig names below cite them; tools/mp2kprobe/README.md "What the driver does"
//! tabulates the laws. Public documentation names things and cross-checks:
//! loveemu vgmdocs, "Summary of GBA Standard Sound Driver MusicPlayer2000"
//! (https://loveemu.github.io/vgmdocs/Summary_of_GBA_Standard_Sound_Driver_MusicPlayer2000.html);
//! Bregalad and ipatix, 'GBA "Sappy" sound engine information' (song and wave
//! formats); GBATEK for the DirectSound FIFO this substitutes for. Field names
//! follow the pret decompilation's, as labels only: the offsets are what the
//! driver reads and writes at runtime (rig `side`, `offs`, `env`, `iec`).
//!
//! Shadow mode: the real mixer still runs. Its channel table is snapshotted as
//! the pass starts (snapshot_pass), the envelope the pass is about to compute
//! is predicted by the P3 rules, and the frame is rendered at once into a FIFO
//! that holds it until the hardware plays that slot (slot_timing; before a
//! slot has been heard, measure_latency's estimate). Every prediction is
//! checked against the real bytes one pass later; a vintage that misses falls
//! back to rendering each pass one pass late from the bytes it left. Known
//! limitations and what was tried against them: tools/mp2kprobe/README.md
//! "Known limitations".
//!
//! Port of `src/dingbat/gba/mp2k.nim` (MP2K / M4A sound-engine HLE), up to
//! `on_frame`, where mp2k_b.rs starts.
//!
//! The object is `gba.mp2k: Option<Box<Mp2kHle>>`. The exported procs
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

// ---- Runtime detection constants ----
// Every m4a build publishes its SoundInfo pointer at IWRAM 0x03007FF0 (inside
// the 0x03007F00..FF system area GBATEK reserves; the loveemu summary's RAM map
// shows the work area). SoundInfo.ident is ID_NUMBER ("Smsh") at rest and
// doubles as the lock word: SoundMain holds ID_NUMBER+1 for the whole pass
// (sequencer, CGB update, PCM mixer) and restores it afterwards.
pub const MP2K_SOUNDINFO_PTR_ADDR: u32 = 0x03007FF0;
pub const MP2K_IDENT_IDLE: u32 = 0x68736D53;
pub const MP2K_IDENT_LOCK: u32 = 0x68736D54;
// VSyncOff parks ident at +10 (VSyncOn subtracts it back). A stock SoundMain
// does not run then, but modified vintages (Mother 3) run the whole engine
// parked, locking +10 <-> +11. Both forms are accepted everywhere; a stock
// driver never mixes at +10, so this cannot mislearn.
pub const MP2K_IDENT_IDLE_VOFF: u32 = 0x68736D5D;
pub const MP2K_IDENT_LOCK_VOFF: u32 = 0x68736D5E;
pub const MP2K_MAX_CHANNELS: usize = 12;
// Bytes in each half of pcmBuffer (one FIFO's ring): the most a sound DMA
// replays, pcmDmaPeriod * pcmSamplesPerVBlank at most.
pub const MP2K_PCM_HALF: u32 = 1584;
// Frames without a pass before substitution steps aside (mixer_live). A live
// SoundMain runs every V-blank, so the counter swings 0..1; the grace covers
// lag frames that skip a pass.
pub const MP2K_HOOK_STALE_MAX: i32 = 4;

// SoundChannel field offsets
pub const SC_STATUS: u32 = 0x00;
pub const SC_TYPE: u32 = 0x01;
pub const SC_VOL_R: u32 = 0x02;
pub const SC_VOL_L: u32 = 0x03;
pub const SC_ATTACK: u32 = 0x04;
pub const SC_DECAY: u32 = 0x05;
pub const SC_SUSTAIN: u32 = 0x06;
pub const SC_RELEASE: u32 = 0x07;
pub const SC_ENV_VOL: u32 = 0x09; // envelopeVolume, the pass's ADSR state
pub const SC_ECHO_VOL: u32 = 0x0C; // pseudoEchoVolume: the release floors here (IEC)
pub const SC_ECHO_LEN: u32 = 0x0D; // pseudoEchoLength: passes the floor is held
pub const SC_ENV_VR: u32 = 0x0A; // envelopeVolumeRight / Left: the pass's per-side
pub const SC_ENV_VL: u32 = 0x0B; // bytes, written by the mixer only
// ct: source samples left to the sample / loop end (position resync,
// apply_pending); stale while START is set.
pub const SC_COUNT: u32 = 0x18;
pub const SC_FREQ: u32 = 0x20; // per-note playback rate, Hz
pub const SC_WAVE: u32 = 0x24;
pub const SC_SIZE: u32 = 64;

// SoundInfo field offsets
pub const SI_MAGIC: u32 = 0x00;
// pcmDmaCounter: V-blanks left before the DMA restarts at pcmBuffer start (the
// V-blank handler reloads it from pcmDmaPeriod at 0).
pub const SI_DMA_COUNTER: u32 = 0x04;
pub const SI_REVERB: u32 = 0x05;
pub const SI_MAX_CHANS: u32 = 0x06;
pub const SI_MASTER_VOL: u32 = 0x07;
pub const SI_DMA_PERIOD: u32 = 0x0B; // pcmDmaPeriod: ring length in V-blanks
pub const SI_SPV: u32 = 0x10; // pcmSamplesPerVBlank
pub const SI_PCM_RATE: u32 = 0x14; // pcmFreq
pub const SI_CHANNELS: u32 = 0x50;
// s8 pcmBuffer, after the 12 64-byte chans: the DMA1SAD every standard driver
// programs.
pub const SI_PCM_BUFFER: u32 = 0x350;

// channel.type bits, as the rig `types` scenario shows the mixer treating them
// (a looping ramp, a compressed sine and a one-shot ramp under every
// combination at three rates; every combination is mixed here):
//   0x07: a PSG note; such notes never occupy a DirectSound channel.
//   FIX: plays at pcmFreq whatever the frequency field says.
//   REV: plays the data backward from its end, loop fields ignored (one-shot);
//     combines with FIX and CMP.
//   CMP: BDPCM when the WaveData type word (wave+0) is nonzero, else plain.
//     Forward CMP loops; CMP+REV is one-shot.
//   0x40 / 0x80: instrument-table flags the sequencer leaves; the mixer
//     ignores them.
pub const TYPE_CGB: u8 = 0x07;
pub const TYPE_FIX: u8 = 0x08;
pub const TYPE_REV: u8 = 0x10;
pub const TYPE_CMP: u8 = 0x20;
pub const TYPE_SPL: u8 = 0x40;
pub const TYPE_RHY: u8 = 0x80;

// status bits, as the probe songs and the rig show the pass treating them:
//   START: note-on; the pass consumes it and starts the sample at 0 (P7).
//   STOP: note-off; the envelope enters release (P3).
//   IEC: pseudo-echo hold, the release floored at pseudoEchoVolume for
//     pseudoEchoLength passes, then the channel is dropped (rig `iec`).
//   ENV: envelope phase, 3 attack / 2 decay / 1 sustain / 0 release.
//   0x20 and 0x10 are the mixer's own bookkeeping, not read here.
pub const CH_START: u8 = 0x80;
pub const CH_STOP: u8 = 0x40;
pub const CH_IEC: u8 = 0x04;
pub const CH_ENV: u8 = 0x03;
pub const CH_ON: u8 = 0xC7;

// BDPCM ("compressed waveform") deltas, as this project's own encoder's blocks
// play back through the driver (rig `types`, P8: a four-cycle sine encoded here
// comes out of the driver's buffer as that sine): nibble n < 8 adds n^2, n >= 8
// subtracts (16-n)^2, on a wrapping s8 accumulator.
pub const BDPCM_LUT: [i8; 16] = {
    let mut t = [0i8; 16];
    let mut n: usize = 0;
    while n < 16 {
        t[n] = if n < 8 { (n * n) as i8 } else { (-(((16 - n) * (16 - n)) as isize)) as i8 };
        n += 1;
    }
    t
};
// Block format, likewise: 33 bytes carry 64 samples, a raw s8 base byte
// (sample 0) then 32 delta bytes read high nibble first, except that the first
// delta byte's high nibble is skipped (sample 1 takes its low nibble).
pub const BDPCM_BLOCK_BYTES: u32 = 33;
pub const BDPCM_BLOCK_SAMPS: u32 = 64;

// Reverb ring slot capacity in cells. A pass spans one V-blank, 32768 /
// 59.7275 Hz ~ 549 output samples; cells past a pass's real length are never
// read back (intra-frame indexing).
pub const MP2K_REV_SLOT_LEN: isize = 1024;
// Output FIFO (render_frame), stereo samples. The hardware plays a pass's frame
// one V-blank after the pass plus a few samples of FIFO pipeline (P2: 553 APU
// samples on Emerald).
pub const MP2K_FIFO_CAP: isize = 4096;
// Frames the level control converges from any error after priming or a target
// move: four EMA time constants, about 2 s.
pub const MP2K_FIFO_SETTLE: isize = 128;
// Level error (1/32 EMA, samples) past which the trim engages outside a settle
// window; mp2kwav builds take DINGBAT_MP2K_BAND.
pub const MP2K_FIFO_BAND: f32 = 1.5f32;
// Headroom that keeps a late V-blank handler from running the FIFO dry, for
// half a millisecond of latency; a later one holds the last sample.
pub const MP2K_FIFO_GUARD: isize = 16;
// Used only until a pass's slot has been heard (slot_timing): from a byte's
// FIFO transfer to its sample at the DAC, beyond its place in the queue (the
// DMA refills 16 bytes when 15 remain, so a transfer's first byte plays 15
// samples later), in DMA-rate samples. Fitted on the library sweep (lag-0
// correlation against the emulator's cubic FIFO reconstruction): 3.5 beats 3
// and 4 from 5.7 to 21 kHz; above 35 kHz (Castlevania's 42 kHz configuration)
// 2 wins. Probably a sample off: tools/mp2kprobe/README.md "Known limitations".
pub const MP2K_FIFO_PIPELINE: f32 = 3.5f32;
pub const MP2K_FIFO_PIPELINE_FAST: f32 = 2.0f32;
pub const MP2K_FIFO_FAST_RATE: f32 = 35000.0f32;
// Sampler tap window: taps[k] holds the source sample at cursor + k -
// MP2K_TAP_OFF. Catmull-Rom uses the four around the cursor; the quality
// tier's windowed sinc is 8 source samples wide at the sample's own rate and
// stretches with the playback step (a voice played at three source samples per
// output sample needs a kernel three times as wide to keep its cutoff below
// the output Nyquist), up to MP2K_SINC_MAX_STEP.
pub const MP2K_TAPS: usize = 64;
pub const MP2K_TAP_BUF: usize = 128; // the window slides through twice its length
pub const MP2K_TAP_OFF: usize = 31;
pub const MP2K_SINC_HALF: f32 = 8.0f32; // kernel half-width, source samples, at step <= 1
pub const MP2K_SINC_MAX_STEP: f32 = 4.0f32; // 8 * 4 = 32 = the window's reach
pub const MP2K_SINC_CUTOFF: f32 = 0.46f32; // of the narrower rate: 92 % of its Nyquist
pub const MP2K_SINC_RES: usize = 512; // prototype table points per source sample
pub const MP2K_FIFO_REFILL: u32 = 16; // bytes per FIFO DMA transfer (GBATEK)

/// How a voice reads between source samples.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mp2kInterp {
    Cubic,
    Linear,
    Hold,
    Sinc,
}

pub const MP2K_SINC_PHASE_TAPS: usize = 2 * (MP2K_SINC_HALF as usize);

/// The windowed-sinc prototype and its per-phase normalised rows. Sinc at
/// MP2K_SINC_CUTOFF under a Hann window of half-width MP2K_SINC_HALF. At step
/// <= 1 it reconstructs the sample's own band, none of the images the driver's
/// linear interpolation and the DAC's hold leave above it; at step > 1 (Breath
/// of Fire plays voices at up to three source samples per output sample) it is
/// stretched by the step, cutting at the OUTPUT Nyquist, so decimation does not
/// fold the top octaves back as the driver's does. Weights are normalised per
/// output sample: DC gain is exact at every phase and step.
pub struct Mp2kSinc {
    pub proto: Vec<f32>,
    pub phase: Vec<f32>,
}

pub static MP2K_SINC: std::sync::LazyLock<Mp2kSinc> = std::sync::LazyLock::new(make_sinc_table);

/// Nim `min(x, y)` on float32 (system/comparisons.nim).
#[inline(always)]
pub fn mp2k_fmin(x: f32, y: f32) -> f32 {
    if x <= y || y.is_nan() { x } else { y }
}

/// Nim `max(x, y)` on float32 (system/comparisons.nim).
#[inline(always)]
pub fn mp2k_fmax(x: f32, y: f32) -> f32 {
    if y <= x || y.is_nan() { x } else { y }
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

fn make_sinc_table() -> Mp2kSinc {
    let mut proto = vec![0.0f32; (MP2K_SINC_HALF as usize) * MP2K_SINC_RES + 2];
    let mut phase = vec![0.0f32; MP2K_SINC_RES * MP2K_SINC_PHASE_TAPS];
    // Nim folds float64(MP2K_SINC_CUTOFF) at compile time from the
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
    const H: usize = MP2K_SINC_HALF as usize;
    for p in 0..MP2K_SINC_RES {
        let mut wsum = 0.0f32;
        let row = p * MP2K_SINC_PHASE_TAPS;
        for j in 0..MP2K_SINC_PHASE_TAPS {
            let dist = if j < H { (H - 1 - j) * MP2K_SINC_RES + p } else { (j - (H - 1)) * MP2K_SINC_RES - p };
            let w = proto[dist];
            phase[row + j] = w;
            wsum += w;
        }
        let inv = 1.0f32 / wsum;
        for j in 0..MP2K_SINC_PHASE_TAPS {
            phase[row + j] *= inv;
        }
    }
    Mp2kSinc { proto, phase }
}

pub fn build_sinc_table() {
    std::sync::LazyLock::force(&MP2K_SINC);
}

/// Nim `dot4(taps: ptr UncheckedArray[float32]; t0; w: ptr UncheckedArray[float32]; w0, n)`.
#[inline]
/// Samples per second the FIFO DMA delivers for `slot_bytes` bytes a sound frame.
pub fn dma_rate(slot_bytes: isize) -> f32 {
    (slot_bytes as f32) * (APU_SAMPLE_RATE as f32) / 548.625f32
}

pub fn dot4(taps: &[f32], t0: usize, w: &[f32], w0: usize, n: usize) -> f32 {
    let mut a0 = 0.0f32;
    let mut a1 = 0.0f32;
    let mut a2 = 0.0f32;
    let mut a3 = 0.0f32;
    let mut j: usize = 0;
    while j + 4 <= n {
        a0 += taps[t0 + j] * w[w0 + j];
        a1 += taps[t0 + j + 1] * w[w0 + j + 1];
        a2 += taps[t0 + j + 2] * w[w0 + j + 2];
        a3 += taps[t0 + j + 3] * w[w0 + j + 3];
        j += 4;
    }
    let mut acc = (a0 + a1) + (a2 + a3);
    while j < n {
        acc += taps[t0 + j] * w[w0 + j];
        j += 1;
    }
    acc
}

impl Mp2kSampler {
    /// The quality tier's sample at the cursor's phase: a tabulated row at step
    /// <= 1, else the prototype stretched by min(step, MP2K_SINC_MAX_STEP) and
    /// looked up tap by tap.
    #[inline]
    pub fn sinc_sample(&self, step: f32) -> f32 {
        let frac = self.phase_frac;
        let tb = self.tap_base;
        let taps: &[f32] = &self.taps[..];
        if step <= 1.0f32 {
            let row = ((frac * (MP2K_SINC_RES as f32)) as usize) * MP2K_SINC_PHASE_TAPS;
            let t0 = tb + MP2K_TAP_OFF - ((MP2K_SINC_HALF as usize) - 1);
            return dot4(taps, t0, &MP2K_SINC.phase[..], row, MP2K_SINC_PHASE_TAPS);
        }
        let st = mp2k_fmin(step, MP2K_SINC_MAX_STEP);
        let inv = 1.0f32 / st;
        let half = MP2K_SINC_HALF * st;
        let sc = inv * (MP2K_SINC_RES as f32);
        let nl = (((half - frac) as isize) + 1).min(MP2K_TAP_OFF as isize + 1) as usize;
        let nr = ((half + frac) as isize).min((MP2K_TAPS - 1 - MP2K_TAP_OFF) as isize) as usize;
        let mut w = [0.0f32; MP2K_TAPS];
        let mut wsum = 0.0f32;
        let mut x = frac * sc;
        let proto = &MP2K_SINC.proto;
        for j in 0..nl {
            let v = proto[(x as isize) as usize];
            w[nl - 1 - j] = v;
            wsum += v;
            x += sc;
        }
        x = (1.0f32 - frac) * sc;
        for j in 0..nr {
            let v = proto[(x as isize) as usize];
            w[nl + j] = v;
            wsum += v;
            x += sc;
        }
        let acc = dot4(taps, tb + MP2K_TAP_OFF + 1 - nl, &w[..], 0, nl + nr);
        if wsum > 1e-6f32 { acc / wsum } else { self.taps[tb + MP2K_TAP_OFF] }
    }
}

#[cfg(feature = "mp2kwav")]
thread_local! {
    static DBG_RETRIG_LOG: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

impl Gba {
    pub fn new_mp2k(&self) -> Mp2kHle {
        Mp2kHle { engaged: false, ..Default::default() }
    }

    /// A pass ran within MP2K_HOOK_STALE_MAX frames. A stopped SoundMain (stock
    /// VSyncOff, or an engine torn down without touching ident) is not making
    /// the FIFO stream, so substitution steps aside for the game's own (Lilo &
    /// Stitch VSyncOffs its idle m4a at the title and streams the soundtrack
    /// through its own DMA1 buffer). Unlike fifo_foreign this is reversible:
    /// the next pass re-latches every channel.
    pub fn mixer_live(&self) -> bool {
        self.mp2k_ref().hook_stale <= MP2K_HOOK_STALE_MAX
    }

    #[inline]
    pub fn rd8(&mut self, a: u32) -> u8 {
        self.read_byte_internal(a)
    }
    #[inline]
    pub fn rd16(&mut self, a: u32) -> u16 {
        self.read_half_internal(a)
    }
    #[inline]
    pub fn rd32(&mut self, a: u32) -> u32 {
        self.read_word_internal(a)
    }

    #[inline]
    pub fn wave_u8(&mut self, s: &Mp2kSampler, rmask: u32, byteoff: u32) -> u8 {
        if s.in_rom {
            self.cartridge.rom[((s.rom_off + byteoff) & rmask) as usize]
        } else {
            self.rd8(s.wave_data + byteoff)
        }
    }

    pub fn bdpcm_decode_block(&mut self, s: &mut Mp2kSampler, rmask: u32, blk: u32) {
        let base = blk * BDPCM_BLOCK_BYTES;
        let mut acc = (self.wave_u8(s, rmask, base) as i8) as isize;
        s.blk[0] = acc as i8;
        let mut n: usize = 1;
        for k in 1u32..33u32 {
            let d = self.wave_u8(s, rmask, base + k);
            if k > 1u32 {
                acc = ((((acc + BDPCM_LUT[(d >> 4) as usize] as isize) & 0xFF) as u8) as i8) as isize;
                s.blk[n] = acc as i8;
                n += 1;
            }
            acc = ((((acc + BDPCM_LUT[(d & 0x0F) as usize] as isize) & 0xFF) as u8) as i8) as isize;
            s.blk[n] = acc as i8;
            n += 1;
        }
        s.blk_index = blk;
    }

    /// Source sample at a play position, raw s8 units. Reversed (TYPE_REV): play
    /// position p reads index sample_count-1-p. Compressed data decodes a whole
    /// block at a time, so every access pattern (decimating, reversed, loop
    /// wrap-back) is a lookup into the cache.
    #[inline]
    pub fn decode_at(&mut self, s: &mut Mp2kSampler, rmask: u32, play_pos: u32) -> f32 {
        let pos = if s.reversed { s.sample_count - 1u32 - play_pos } else { play_pos };
        if s.compressed {
            if (pos >> 6) != s.blk_index {
                self.bdpcm_decode_block(s, rmask, pos >> 6);
            }
            s.blk[(pos & (BDPCM_BLOCK_SAMPS - 1u32)) as usize] as f32
        } else {
            (self.wave_u8(s, rmask, pos) as i8) as f32
        }
    }

    /// State / rollback load. Everything timeline-derived is dropped and a
    /// resync marked: the next pass re-latches every channel, resuming mid-note
    /// ones at the engine's position (apply_pending). The sound window closes
    /// and a pass the state was saved inside is not armed; `engaged` is kept and
    /// render_sample emits silence until the first pass.
    pub fn mp2k_state_loaded(&mut self) {
        let m = self.mp2k.as_deref_mut().expect("gba.mp2k is nil");
        for i in 0..MP2K_MAX_CHANNELS {
            m.samplers[i] = Mp2kSampler::default();
        }
        m.pend_valid = false;
        m.armed = false;
        m.wsip = 0;
        self.bus.snd_wlen = 0;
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
        let dc = &mut self.apu.dma_channels;
        for k in 0..4 {
            dc.watch_addr[k] = 0;
        }
        for ch in 0..2 {
            for i in 0..32 {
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
        // The foreign-feeder streak is timeline-derived; the fifo_foreign latch
        // describes the ROM's driver use and stays (re-latching would put
        // silence over the game's streamed music for frames after every load).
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
        // The restored pcmBuffer may hold audio the reset shadow does not: give
        // it the drain-tail grace.
        m.shadow_quiet_age = 0;
        // Assume a live engine; a parked one regrows the count within the grace.
        m.hook_stale = 0;
    }

    /// Which FIFO(s) the engine feeds, from the live sound-DMA registers (DMA1/2,
    /// the only FIFO-capable channels: GBATEK). The standard driver runs
    /// DMA1->FIFO A and DMA2->FIFO B; some vintages mix MONO, one pcmBuffer
    /// through one FIFO with one volume per channel (Minish Cap: DMA1->FIFO A
    /// routed to both speakers, DMA2 off). Keying on the DMA registers, as the
    /// real signal path does, is vintage-independent.
    pub fn fifo_topology(&self) -> Mp2kMono {
        let mut fed_a = false;
        let mut fed_b = false;
        for c in 1..3usize {
            if self.dma.dmacnt_h[c].enable() && self.dma.dmacnt_h[c].start_timing() == 3 {
                if self.dma.dmadad[c] == 0x040000A0u32 {
                    fed_a = true;
                } else if self.dma.dmadad[c] == 0x040000A4u32 {
                    fed_b = true;
                }
            }
        }
        if fed_a && !fed_b {
            Mp2kMono::FifoA
        } else if fed_b && !fed_a {
            Mp2kMono::FifoB
        } else {
            Mp2kMono::Stereo
        }
    }

    /// The rate the FIFO's timer really replays the ring at. pcmFreq is nominal;
    /// the timer reload is whole cycles, which for every standard rate makes a
    /// slot exactly one frame (18157 Hz: 924 cycles a byte, 304 bytes = 280896
    /// cycles), so voices play a few parts in 10^5 sharp and a frame lasts
    /// 548.625 output samples, not spv * 32768 / pcmFreq (rendering at pcmFreq
    /// makes the level control trim a sample every 100 to 300 frames). A timer
    /// that is off, cascaded or more than 1 % from pcmFreq gives pcmFreq.
    pub fn timer_play_rate(&self, m: &mut Mp2kHle) -> f32 {
        let nominal = m.pcm_sample_rate.max(1) as f32;
        let t = (if m.mono_mode == Mp2kMono::FifoB {
            self.apu.soundcnt_h.dma_sound_b_timer()
        } else {
            self.apu.soundcnt_h.dma_sound_a_timer()
        }) as usize;
        let tc = self.timer.tmcnt[t];
        if !tc.enable() || tc.cascade() {
            return nominal;
        }
        const PRESCALE: [isize; 4] = [1, 64, 256, 1024];
        let cycles = (65536 - self.timer.tmd[t] as isize) * PRESCALE[tc.frequency() as usize];
        let r = (CPU_CLOCK_SPEED as f32) / (cycles as f32);
        if (r - nominal).abs() > nominal * 0.01f32 { nominal } else { r }
    }

    /// At the mixer entry, the state the pass about to run mixes from (note-on,
    /// sample and rate fields; pass-wide SoundInfo fields), applied one pass
    /// later (apply_pending) when the envelope it computes can be read back.
    pub fn snapshot_pass(&mut self, m: &mut Mp2kHle, sound_info: u32) {
        let mut maxc = self.rd8(sound_info + SI_MAX_CHANS) as usize;
        if maxc > MP2K_MAX_CHANNELS {
            maxc = MP2K_MAX_CHANNELS;
        }
        m.pend_maxc = maxc;
        for i in 0..MP2K_MAX_CHANNELS {
            let p = &mut m.pend[i];
            if i >= maxc {
                p.status = 0;
                continue;
            }
            let base = sound_info + (SI_CHANNELS + i as u32 * SC_SIZE);
            p.status = self.rd8(base + SC_STATUS);
            p.ctype = self.rd8(base + SC_TYPE);
            p.wave = self.rd32(base + SC_WAVE);
            p.freq = self.rd32(base + SC_FREQ);
            p.ct = self.rd32(base + SC_COUNT);
        }
        m.pend_reverb = self.rd8(sound_info + SI_REVERB);
        m.pend_rate = self.rd32(sound_info + SI_PCM_RATE).min(0x7FFFFFFFu32) as isize;
        m.pend_period = self.rd8(sound_info + SI_DMA_PERIOD) as isize;
        m.pend_spv = self.rd16(sound_info + SI_SPV) as isize;
        m.pend_cnt = self.rd8(sound_info + SI_DMA_COUNTER) as isize;
        // The ring's real length is what pcmDmaCounter cycles through, learnt
        // per configuration: a rate change starts it over (Castlevania's intro
        // runs nine 176-byte slots at 10.5 kHz, then two 704-byte slots at
        // 42 kHz in the same half).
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
        m.pend_mono = self.fifo_topology();
        m.pend_dma_src = self.dma.src[1];
        m.pend_valid = true;
        if m.predict {
            let master = self.rd8(sound_info + SI_MASTER_VOL) as isize + 1;
            for i in 0..maxc {
                let p = &mut m.pend[i];
                p.pvalid = false;
                if (p.status & CH_ON) == 0 {
                    continue;
                }
                let base = sound_info + (SI_CHANNELS + i as u32 * SC_SIZE);
                let mut ev = self.rd8(base + SC_ENV_VOL) as isize;
                let atk = self.rd8(base + SC_ATTACK) as isize;
                let dec = self.rd8(base + SC_DECAY) as isize;
                let sus = self.rd8(base + SC_SUSTAIN) as isize;
                let rel = self.rd8(base + SC_RELEASE) as isize;
                let phase = p.status & CH_ENV;
                let echo = self.rd8(base + SC_ECHO_VOL) as isize;
                let echo_len = self.rd8(base + SC_ECHO_LEN) as isize;
                // The pass's envelope step (P3, nine vintages): note-on starts at
                // the attack rate; attack adds it and clamps at 255 (into decay);
                // decay multiplies by rate/256 down to sustain; STOP multiplies
                // by release/256 and drops the channel at 0, unless the
                // pseudo-echo volume catches it first: it then holds there (IEC)
                // for pseudo-echo-length passes, and the pass that finds the
                // length at 0 drops it (rig `iec`: length 8 holds 8 passes;
                // Beast Shooter's voices). Applied for this pass (checked one
                // pass later) and once more for the next, the far end of the
                // quality tier's ramp.
                let env_rule =|ev: isize, phase: isize, status: u8| -> (isize, isize) {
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
                let vr = self.rd8(base + SC_VOL_R) as isize;
                let vl = self.rd8(base + SC_VOL_L) as isize;
                // The bytes the driver computes and, for the quality tier, the
                // same product without its two truncations (on the byte grid a
                // quiet tail steps 5-10 % a frame).
                let mvs_f =((ev * master) as f32) * (1.0f32 / 16.0f32);
                let mvs_f2 = ((ev2 * master) as f32) * (1.0f32 / 16.0f32);
                if m.pend_mono != Mp2kMono::Stereo {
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

    /// The pending snapshot plus the envelope its pass left behind, turned into
    /// sampler state for the frame. The pass mixes its whole frame FLAT at the
    /// per-side volumes it computes, with no ramp from the previous frame on
    /// attack, decay or release, and a note-on starts at sample 0 of that frame
    /// (probe ROMs against the driver's pcmBuffer). At the entry hook
    /// +0x0A/+0x0B still hold the PREVIOUS pass's values: unpredicted, the frame
    /// renders one hook late, which is also the hardware's double-buffer
    /// latency.
    pub fn apply_pending(&mut self, m: &mut Mp2kHle, sound_info: u32) {
        m.mono_mode = m.pend_mono;
        m.reverb_strength = m.pend_reverb;
        m.pcm_sample_rate = m.pend_rate;
        m.play_rate = self.timer_play_rate(m);
        m.dbg_reverb = m.reverb_strength;
        m.dbg_pcm_rate = m.pcm_sample_rate;
        // The reverb ring shadows the engine's pcmBuffer slot ring (render_one).
        // It is kept whenever engaged, not just while reverb > 0: pcmBuffer
        // always holds the last pcmDmaPeriod frames, so a mid-song reverb-on
        // echoes real history. Real drivers use periods 2..12; cells per slot =
        // spv, the ENGINE rate.
        m.rev_period = m.pend_period.clamp(1, 16);
        m.rev_spv = m.pend_spv.clamp(16, MP2K_REV_SLOT_LEN);
        if m.reverb_ring.len() as isize != m.rev_period * MP2K_REV_SLOT_LEN * 2 {
            m.reverb_ring = vec![0.0f32; (m.rev_period * MP2K_REV_SLOT_LEN * 2) as usize];
        }
        // Slot cursor as SoundMain derives its frame cursor: pcmDmaPeriod -
        // (pcmDmaCounter - 1), or 0 when the counter is below 2. It tracks the
        // real ring phase across skipped passes too (probe harness, Emerald: no
        // mismatch against the slot whose bytes changed).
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
            let s = &mut m.samplers[i];
            let p = &m.pend[i];
            if i >= m.pend_maxc || (p.status & CH_ON) == 0 {
                s.active = false;
                continue;
            }
            let wave = p.wave;
            if wave == 0 || (wave >> 24) == 0 {
                s.active = false;
                continue;
            }
            let base = sound_info + (SI_CHANNELS + i as u32 * SC_SIZE);
            let live = self.rd8(base + SC_STATUS);
            if !m.predict && (live & CH_ON) == 0 && (p.status & CH_STOP) != 0 {
                // The pass killed a note-off with nothing to release and mixed
                // nothing. (A sample that ran out also goes off, but its pass
                // mixed the tail; the sampler ends on its own.)
                s.active = false;
                continue;
            }
            // +0x0A/+0x0B, the pass's per-side volumes, are envelopeVolume *
            // (masterVolume+1)/16 * side >> 8, master folded in. The pass's byte
            // per channel is floor(sample * side / 256) (P1: DC 64 at 101 -> 25,
            // 127 at 100 -> 49), so the gain is side/256 on the s8 scale. MONO
            // vintages fold pan away: one volume, envelopeVolume * avg(rV, lV)
            // >> 8, at +0x0A, with +0x0B left 0 (observed live).
            let vr: f32;
            let vl: f32;
            let vr_to: f32;
            let vl_to: f32;
            if m.predict && p.pvalid {
                if m.quality {
                    vr = p.prf;
                    vl = if m.mono_mode != Mp2kMono::Stereo { vr } else { p.plf };
                    vr_to = p.prf2;
                    vl_to = if m.mono_mode != Mp2kMono::Stereo { vr_to } else { p.plf2 };
                } else {
                    vr = (p.pr as f32) / 256.0f32;
                    vl = if m.mono_mode != Mp2kMono::Stereo { vr } else { (p.pl as f32) / 256.0f32 };
                    vr_to = vr;
                    vl_to = vl;
                }
                if p.pr == 0 && (m.mono_mode != Mp2kMono::Stereo || p.pl == 0) && (p.status & CH_STOP) != 0 {
                    s.active = false;
                    continue;
                }
            } else {
                vr = (self.rd8(base + SC_ENV_VR) as f32) / 256.0f32;
                vl = if m.mono_mode != Mp2kMono::Stereo { vr } else { (self.rd8(base + SC_ENV_VL) as f32) / 256.0f32 };
                vr_to = vr;
                vl_to = vl;
            }
            let ctype = p.ctype;
            // Compressed decode is chosen by a nonzero WaveData type word under
            // CMP or REV, not by the channel bit alone.
            let reversed = (ctype & TYPE_REV) != 0;
            let compressed = (ctype & (TYPE_CMP | TYPE_REV)) != 0 && self.rd16(wave) != 0u16;
            let loop_status = self.rd16(wave + 2);
            let looping = (loop_status & 0xC000u16) != 0;
            let new_wave_data = wave + 16;
            // Note-on is START, which MUST restart the sample: a drum pattern
            // re-keys the SAME sample every beat, so keying on a wave change
            // alone drops repeated hits.
            let started = (p.status & CH_START) != 0;
            let retrig = started
                || !s.active
                || s.wave_data != new_wave_data
                || s.compressed != compressed
                || s.reversed != reversed;
            #[cfg(feature = "mp2kwav")]
            {
                let dumpsel = std::env::var("DINGBAT_CHDUMP").unwrap_or_default();
                if (dumpsel == i.to_string() || dumpsel == "all") && retrig && DBG_RETRIG_LOG.get() < 200 {
                    println!(
                        "ch{} st={:02X} ct={} evr={} evl={} freq={} nsamp={}",
                        i,
                        p.status as isize & 0xFF,
                        p.ct as isize,
                        self.rd8(base + SC_ENV_VR) as isize,
                        self.rd8(base + SC_ENV_VL) as isize,
                        p.freq as isize,
                        self.rd32(wave + 12) as isize
                    );
                    DBG_RETRIG_LOG.set(DBG_RETRIG_LOG.get() + 1);
                }
                if retrig {
                    DBG_RETRIG_COUNT.set(DBG_RETRIG_COUNT.get() + 1);
                }
            }
            if retrig {
                if m.resync_pending && !started {
                    // First pass after a load: the channel is mid-note and must
                    // not restart (an audible burst). ct counts down from size
                    // per source sample consumed, so size - ct is the cursor (a
                    // reversed channel's start offset is lost: assume 0).
                    s.phase_frac = 0.0;
                    s.tap_i = 0xFFFFFFFFu32;
                    s.start_off = 0;
                    s.blk_index = 0xFFFFFFFFu32;
                    s.active = true;
                    s.ended = false;
                    s.age = 1;
                    let total = self.rd32(wave + 12);
                    let remaining = p.ct;
                    s.src_index = if remaining >= 1u32 && remaining <= total { total - remaining } else { 0u32 };
                } else {
                    // The count field at note-on is whatever the previous note
                    // left, so every note starts at sample 0 (Minish Cap carries
                    // such counts and its engine ignores them; Emerald's mixer
                    // would honour one, rig `offs`, but no sequencer in the
                    // library sets one). The mp2k_sweep census (start_honoured /
                    // start_ignored) keeps watch.
                    #[cfg(feature = "mp2kwav")]
                    {
                        s.chk_off =if started && p.ct < self.rd32(wave + 12) { p.ct } else { 0u32 };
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
                        // engine actually start? (see gba.rs DBG_START_HONOURED)
                        let total0 = self.rd32(wave + 12);
                        if p.ct >= 1u32 && p.ct <= total0 {
                            let epos = (total0 - p.ct) as isize;
                            let adv =
                                ((m.pend_spv as f32) * (s.freq as f32) / (m.pcm_sample_rate.max(1) as f32)) as isize;
                            let d_hon = (epos - (s.chk_off as isize + adv)).abs();
                            let d_ign = (epos - adv).abs();
                            if d_hon <= 4 && d_ign > 4 {
                                DBG_START_HONOURED.set(DBG_START_HONOURED.get() + 1);
                            } else if d_ign <= 4 && d_hon > 4 {
                                DBG_START_IGNORED.set(DBG_START_IGNORED.get() + 1);
                            } else {
                                DBG_START_UNCLEAR.set(DBG_START_UNCLEAR.get() + 1);
                            }
                        }
                        s.chk_off = 0;
                    }
                }
                // Continuous resync: after the note-on ct is ground truth every
                // pass (consumed = size - ct, the same coordinate across the
                // loop reload).
                let ctv = p.ct;
                let total_sz = self.rd32(wave + 12);
                if ctv >= 1u32 && ctv <= total_sz {
                    let engine_pos = total_sz - ctv;
                    let our_pos = if s.reversed { s.start_off + s.src_index } else { s.src_index };
                    #[cfg(feature = "mp2kwav")]
                    {
                        if std::env::var("DINGBAT_POSDUMP").unwrap_or_default() == i.to_string()
                            && DBG_RETRIG_LOG.get() < 400
                        {
                            println!(
                                "pos ch{} pass={} engine={} ours={}+{:.2} diff={}",
                                i,
                                m.dbg_hook_fires,
                                engine_pos,
                                our_pos,
                                s.phase_frac,
                                engine_pos as isize - our_pos as isize
                            );
                            DBG_RETRIG_LOG.set(DBG_RETRIG_LOG.get() + 1);
                        }
                    }
                    // Snap at half a pass (at least 32 samples) off: a note
                    // latched a pass late otherwise stays a pass behind for its
                    // life; resampler jitter is a sample or two.
                    let diff = engine_pos.abs_diff(our_pos);
                    let adv = ((m.pend_spv as f32) * (p.freq as f32) / (m.pcm_sample_rate.max(1) as f32)) as u32;
                    if diff > (adv / 2).max(32u32) {
                        if s.reversed {
                            s.src_index = engine_pos.saturating_sub(s.start_off);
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
            // The rate is the CHANNEL's per-note frequency (Hz), not the sample
            // header's base frequency at wave+4 (fixed point, other units). P2:
            // 26758 -> every other source sample, 6689 -> each one twice.
            s.freq = p.freq;
            s.loop_start = self.rd32(wave + 8);
            // WaveData.size is the sample count (P7: a 128-sample wave plays
            // 0..127, then the loop returns to loopStart).
            let total = self.rd32(wave + 12);
            s.sample_count = if reversed && s.start_off < total { total - s.start_off } else { total };
            s.looping = looping && !reversed;
            // Sample banks live in ROM (0x08000000..0x0DFFFFFF): a direct offset
            // skips the bus decoder.
            let wave_region = new_wave_data >> 24;
            s.in_rom = (0x08u32..=0x0Du32).contains(&wave_region);
            if s.in_rom {
                s.rom_off = new_wave_data & 0x01FFFFFFu32;
            }
            // Quality tier: the frame runs from this pass's gain to the next's
            // (render_voices), the continuous curve through the driver's
            // per-frame values, down to zero on the frame before a released note
            // is dropped. A (re)triggered note starts at its attack value, as
            // the driver's does.
            s.vol_l = vl;
            s.vol_r = vr;
            s.vol_l_to = vl_to;
            s.vol_r_to = vr_to;
        }
        // Silent: nobody hears the render; set_audio_silent re-latches the
        // voices when sound comes back.
        if !self.apu.silent {
            self.render_frame(m);
        }
    }

    pub fn fifo_dma(&self) -> Option<usize> {
        (1..=2usize).find(|&k| {
            self.dma.dmacnt_h[k].enable()
                && self.dma.dmacnt_h[k].start_timing() == 3
                && (self.dma.dmadad[k] == 0x040000A0u32 || self.dma.dmadad[k] == 0x040000A4u32)
        })
    }

    /// Bytes per V-blank slot of the sound DMA's ring: normally spv. Castlevania
    /// mixes 704 samples a frame at 42 kHz but feeds the FIFO from nine 176-byte
    /// slots (a 4:1 downsample), so when period * spv overflows the half (the
    /// two DMA sources' spacing) the slot is the half split by the period.
    pub fn ring_slot_bytes(&self, m: &mut Mp2kHle) -> isize {
        let spv = m.pend_spv;
        let period = m.pend_period;
        if spv <= 0 || period <= 0 {
            return 0;
        }
        if self.dma.dmacnt_h[1].enable()
            && self.dma.dmacnt_h[2].enable()
            && self.dma.dmacnt_h[1].start_timing() == 3
            && self.dma.dmacnt_h[2].start_timing() == 3
        {
            let a = self.dma.dmasad[1];
            let b = self.dma.dmasad[2];
            if b > a && b - a <= 8192u32 && ((b - a) as isize) < spv * period {
                return ((b - a) as isize) / period;
            }
        }
        spv
    }

    /// The residual FIFO pipeline, DMA-rate samples (MP2K_FIFO_PIPELINE);
    /// mp2kwav builds take DINGBAT_MP2K_PIPE_SRC for A/B sweeps.
    pub fn pipeline_src(&self, m: &mut Mp2kHle) -> f32 {
        #[cfg(feature = "mp2kwav")]
        {
            let fixed = std::env::var("DINGBAT_MP2K_PIPE_SRC").unwrap_or_default();
            if fixed.len() > 0 {
                return fixed.trim().parse::<f64>().expect("parseFloat") as f32;
            }
        }
        let sb = self.ring_slot_bytes(m);
        if sb > 0 && dma_rate(sb) >= MP2K_FIFO_FAST_RATE { MP2K_FIFO_PIPELINE_FAST } else { MP2K_FIFO_PIPELINE }
    }

    /// Cursor to DAC in APU samples: a byte the cursor just passed sits about a
    /// refill deep in the queue.
    pub fn pipeline_apu(&self, m: &mut Mp2kHle, sb: isize) -> f32 {
        ((MP2K_FIFO_REFILL as f32) + self.pipeline_src(m)) * (APU_SAMPLE_RATE as f32) / dma_rate(sb)
    }

    /// Estimated pass-to-DAC latency in APU samples, from where the DMA's replay
    /// cursor sits in the ring at the hook: the samples left before the slot
    /// this pass fills, plus the FIFO pipeline. Against the real stream:
    /// Emerald 553 = 208 + 18 source samples, Minish Cap 228 = 88 + 22.
    /// 0 = unknown (no FIFO DMA yet).
    pub fn hw_latency(&self, m: &mut Mp2kHle) -> isize {
        let period = m.pend_period;
        let sb = self.ring_slot_bytes(m);
        if sb <= 0 || period <= 0 {
            return 0;
        }
        let Some(c) = self.fifo_dma() else {
            return 0;
        };
        let base = self.dma.dmasad[c];
        let src = if c == 1 { m.pend_dma_src } else { self.dma.src[c] };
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
        ((ahead as f32) * (APU_SAMPLE_RATE as f32) / dma_rate(sb) + self.pipeline_apu(m, sb)) as isize
    }

    /// Which ring slot the pass writes, against the counter formula: the DMA
    /// half is copied at every hook and diffed at the next, and exactly one
    /// changed slot names the previous pass's. Castlevania writes two slots
    /// ahead of the formula (its 42 kHz mix is downsampled into the ring
    /// later); Emerald, Minish Cap and Ochaken write the formula's slot. Eight
    /// agreeing votes lock the offset.
    pub fn learn_slot_offset(&mut self, m: &mut Mp2kHle) {
        if m.slot_locked {
            return;
        }
        let sb = self.ring_slot_bytes(m);
        let period = m.pend_period;
        if sb <= 0 || period <= 0 || sb * period > m.ring_copy.len() as isize {
            return;
        }
        let Some(c) = self.fifo_dma() else {
            return;
        };
        let base = self.dma.dmasad[c];
        let n = sb * period;
        if m.ring_copy_valid {
            let mut changed: isize = -1;
            let mut nchanged: isize = 0;
            for s in 0..period {
                let mut diff = false;
                for i in s * sb..(s + 1) * sb {
                    if self.read_byte_internal(base + i as u32) != m.ring_copy[i as usize] {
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
            m.ring_copy[i as usize] = self.read_byte_internal(base + i as u32);
        }
        m.ring_copy_valid = true;
        let cnt = m.pend_cnt;
        m.ring_prev_slot = if cnt <= 1 { 0 } else { period - (cnt - 1) };
    }

    /// Measured latency: remembers the start of the slot each pass fills and,
    /// at later hooks, watches for the DMA's replay cursor to cross it; the APU
    /// samples from that pass's hook to the crossing, less the cursor's
    /// overshoot, are what the hardware gives it, whatever the vintage's DMA
    /// arrangement (Emerald lets the DMA run round the ring, Ochaken reprograms
    /// it every V-blank). Averaged; hw_latency seeds the target until four
    /// crossings are in.
    pub fn measure_latency(&self, m: &mut Mp2kHle) {
        let fifo = self.fifo_dma();
        let sb = self.ring_slot_bytes(m);
        let Some(c) = fifo else {
            return;
        };
        if sb <= 0 {
            return;
        }
        let base = self.dma.dmasad[c];
        let ring = (m.pend_period * sb) as u32;
        let cur = self.dma.src[c];
        if cur < base || cur - base >= ring {
            return;
        }
        let curoff = cur - base;
        let prevoff =
            if m.lat_prev_src >= base && m.lat_prev_src - base < ring { m.lat_prev_src - base } else { curoff };
        m.lat_prev_src = cur;
        let moved = (curoff + ring - prevoff) % ring;
        let rate = dma_rate(sb);
        let src_cycles = (CPU_CLOCK_SPEED as f32) / rate;
        let now_cyc = self.scheduler.cycles as i64;
        let mut i: isize = 0;
        while i < m.lat_n {
            let start = m.lat_slot[i as usize];
            let dist = (curoff + ring - start) % ring;
            let waited = now_cyc - m.lat_at[i as usize];
            if moved > 0u32 && dist < moved {
                // The cursor moves a refill at a time: the transfer that carried
                // byte `start` began at the refill grid below it, `n` transfers
                // before the last (whose cycle the DMA recorded), a refill of
                // timer periods apart; the byte then sits behind the 15 the
                // refill found. A vintage that reprograms the DMA every V-blank
                // (Estopolis, Metal Max, Beast Shooter) is seen with the cursor
                // AT the slot start: the carrying transfer is the NEXT one
                // (n = -1). The cadence survives the restart: refill requests
                // are the timer's, not the DMA's.
                let xoff =start - (start % MP2K_FIFO_REFILL);
                let past = (curoff + ring - xoff) % ring;
                let n: isize = if past == 0u32 { -1 } else { ((past - MP2K_FIFO_REFILL) / MP2K_FIFO_REFILL) as isize };
                let cross = ((self.dma.fifo_xfer_cycle[c] - m.lat_at[i as usize]) as f32)
                    - (n as f32) * (MP2K_FIFO_REFILL as f32) * src_cycles;
                let queue = ((MP2K_FIFO_REFILL - 1) as f32) + ((start - xoff) as f32) + self.pipeline_src(m);
                let lat = cross / (APU_SAMPLE_PERIOD as f32) + queue * (APU_SAMPLE_RATE as f32) / rate;
                #[cfg(feature = "mp2kwav")]
                {
                    if std::env::var("DINGBAT_LATDUMP").unwrap_or_default() == "1" && DBG_LAT_DUMP.get() < 40 {
                        DBG_LAT_DUMP.set(DBG_LAT_DUMP.get() + 1);
                        println!(
                            "lat start={} curoff={} prevoff={} xoff={} n={} xfer-now={} hook-now={} cross={} queue={} lat={} ring={} sb={}",
                            start,
                            curoff,
                            prevoff,
                            xoff,
                            n,
                            self.dma.fifo_xfer_cycle[c] - now_cyc,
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
            m.lat_at[m.lat_n as usize] = self.scheduler.cycles as i64;
            m.lat_n += 1;
        }
    }
}

impl Gba {
    /// One hook after a predicted pass its per-side bytes are readable: count
    /// hits and misses, and give up predicting for the session once eight or
    /// more misses exceed 5 % of the checks (a game that pokes a channel struct
    /// itself misses once).
    pub fn check_predictions(&mut self, m: &mut Mp2kHle, sound_info: u32) {
        let gba = self;
        for i in 0..m.pend_maxc {
            let p = &m.pend[i];
            let base = sound_info + (SI_CHANNELS + i as u32 * SC_SIZE);
            let st = gba.rd8(base + SC_STATUS);
            // The sequencer raises START and the mixer clears it, so a note is
            // first seen with START set. Off at the last pass and ON without
            // START now: started outside the sequencer's run (diagnostic).
            if (p.status & CH_ON) == 0 && (st & CH_ON) != 0 && (st & CH_START) == 0 {
                m.seq_late += 1;
            }
            if !p.pvalid {
                continue;
            }
            if (st & CH_START) != 0 || (st & CH_ON) == 0 {
                // Re-keyed by the next sequencer run, or dropped by the pass:
                // the bytes are stale.
                continue;
            }
            let r = gba.rd8(base + SC_ENV_VR) as isize;
            let l = gba.rd8(base + SC_ENV_VL) as isize;
            if (r - p.pr as isize).abs() <= 1 && (m.pend_mono != Mp2kMono::Stereo || (l - p.pl as isize).abs() <= 1) {
                m.pred_ok += 1;
            } else {
                m.pred_bad += 1;
                #[cfg(feature = "mp2kwav")]
                {
                    if std::env::var("DINGBAT_PREDDUMP").unwrap_or_default() == "1" && m.pred_bad <= 40 {
                        let b = |gba: &mut Gba, o: u32| gba.rd8(base + o) as isize;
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
}
