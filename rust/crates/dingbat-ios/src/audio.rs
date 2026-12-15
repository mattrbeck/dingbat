//! Port of `src/dingbat_ios_audio.c`: the ring the CoreAudio render thread
//! drains. The cores reach it through `common/audio_out.rs`, where this
//! module installs itself as the sink (`IOS_SINK`); the shell's
//! AVAudioSourceNode render block calls `dingbat_audio_read`.
//!
//! PORT: the C file's statics are one `Ring` behind one `Mutex` (the C guards
//! the ring with a pthread mutex and leaves the mode, the capture buffer and
//! the stall count to the main thread; here they sit under the same lock).
//! The ring stays a fixed 256 KiB array, so the render thread's read
//! allocates nothing, as in C.

#![forbid(unsafe_code)]

use dingbat_core::common::audio_out::{AudioSink, SampleFormat};
use std::sync::{Mutex, MutexGuard};

/* audio_out.nim's SampleFormat */
const FMT_S16: i32 = 0;
const FMT_F32: i32 = 1;

/* 256 KiB ring: ~2 s of s16 stereo or ~1 s of f32 stereo at 32768 Hz. Pacing
 * keeps occupancy near two APU buffers; overflow drops the oldest bytes. */
const RING_CAP: usize = 256 * 1024;

const DRC_GAIN: f64 = 0.002; /* ratio change per unit of relative depth error */
const DRC_IGAIN: f64 = 0.00002; /* the integral's step per callback, per unit error */
const DRC_IMAX: f64 = 0.002; /* clock drift is far less; a stall must not wind it up */
const DRC_ICLAMP: f64 = 0.15; /* the error the integral sees, at most */
const DRC_MAX: f64 = 0.015; /* never more than 1.5% off pitch */
/* A gap must not click: sound fades out from the last sample when the ring
 * runs dry, and back in when it restarts (~3 ms each way). */
const FADE_FRAMES: i32 = 96;

struct Ring {
    ring: [u8; RING_CAP],
    head: usize, /* read position  */
    size: usize, /* bytes queued   */
    format: i32,
    freq: i32,
    paused: i32,
    stall_ms: i32, /* consecutive waited ms without a drain */
    stretch: i32,  /* slow motion: every frame queued twice */
    /* Where queued samples go: 0 the speakers (the ring), 1 the capture buffer
     * only (a clip's replay, which is not heard), 2 nowhere (its silent
     * pre-roll), 3 both (Record, which captures what is heard). */
    mode: i32,
    cap: Vec<f32>,       /* PORT: g_cap + g_cap_alloc */
    cap_frames: usize,   /* frames held */
    target: i32,         /* ~33 ms; slow motion asks for more (DRC_TARGET) */
    free: i32,           /* fast-forward: no rate control, play what is there */
    primed: i32,         /* playing; else waiting for the ring to refill */
    fill: f64,           /* smoothed depth */
    t: f64,              /* position between hist[1] and hist[2] */
    integ: f64,          /* the clocks' steady offset, learnt */
    hist: [[f32; 2]; 4], /* x[-1], x[0], x[1], x[2] for Catmull-Rom */
    underruns: u32,
    gain: f32,      /* of the sound being read, fading in */
    tail: [f32; 2], /* the sample a fade-out starts from */
    tail_left: i32, /* frames of it still to come */
}

static RING: Mutex<Ring> = Mutex::new(Ring {
    ring: [0u8; RING_CAP],
    head: 0,
    size: 0,
    format: FMT_S16,
    freq: 32768,
    paused: 1,
    stall_ms: 0,
    stretch: 0,
    mode: 0,
    cap: Vec::new(),
    cap_frames: 0,
    target: 1081,
    free: 0,
    primed: 0,
    fill: 1081.0,
    t: 0.0,
    integ: 0.0,
    hist: [[0.0; 2]; 4],
    underruns: 0,
    gain: 1.0,
    tail: [0.0; 2],
    tail_left: 0,
});

fn lock() -> MutexGuard<'static, Ring> {
    RING.lock().unwrap_or_else(|e| e.into_inner())
}

impl Ring {
    fn bytes_per_frame(&self) -> usize {
        if self.format == FMT_F32 { 8 } else { 4 } /* stereo */
    }

    fn fade_tail(&mut self, dst: &mut [f32], mut n: i32, max_frames: i32) -> i32 {
        while n < max_frames && self.tail_left > 0 {
            self.tail_left -= 1;
            let k = self.tail_left as f32 / FADE_FRAMES as f32;
            dst[2 * n as usize] = self.tail[0] * k;
            dst[2 * n as usize + 1] = self.tail[1] * k;
            n += 1;
        }
        n
    }

    /* Pop one stereo frame as float; 0 when the ring is empty. */
    fn pop_frame(&mut self, out: &mut [f32; 2]) -> i32 {
        let bpf = self.bytes_per_frame();
        if self.size < bpf {
            return 0;
        }
        for c in 0..2 {
            if self.format == FMT_F32 {
                let mut b = [0u8; 4];
                for i in 0..4 {
                    b[i] = self.ring[(self.head + i) % RING_CAP];
                }
                out[c] = f32::from_ne_bytes(b);
                self.head = (self.head + 4) % RING_CAP;
                self.size -= 4;
            } else {
                let lo = self.ring[self.head % RING_CAP];
                let hi = self.ring[(self.head + 1) % RING_CAP];
                out[c] = ((lo as u16) | ((hi as u16) << 8)) as i16 as f32 / 32768.0f32;
                self.head = (self.head + 2) % RING_CAP;
                self.size -= 2;
            }
        }
        1
    }

    fn drop_frames(&mut self, n: usize) {
        let mut bytes = n * self.bytes_per_frame();
        if bytes > self.size {
            bytes = self.size;
        }
        self.head = (self.head + bytes) % RING_CAP;
        self.size -= bytes;
    }

    /// PORT: `capture(data, len)`, the bytes given as the samples they are.
    fn capture(&mut self, data: Samples) {
        let bpf = if self.format == FMT_F32 { 8 } else { 4 };
        let n = data.byte_len() / bpf;
        let start = self.cap_frames * 2;
        if self.cap.len() < start + n * 2 {
            self.cap.resize(start + n * 2, 0.0);
        }
        let mut raw = vec![0u8; n * bpf];
        data.bytes(0, n * bpf, &mut raw);
        if self.format == FMT_F32 {
            for i in 0..n * 2 {
                let b = [raw[4 * i], raw[4 * i + 1], raw[4 * i + 2], raw[4 * i + 3]];
                self.cap[start + i] = f32::from_ne_bytes(b);
            }
        } else {
            for i in 0..n * 2 {
                self.cap[start + i] = i16::from_ne_bytes([raw[2 * i], raw[2 * i + 1]]) as f32 / 32768.0f32;
            }
        }
        self.cap_frames += n;
    }

    fn queue_locked(&mut self, data: &[u8]) {
        let len = data.len();
        if self.size + len > RING_CAP {
            /* drop oldest to make room */
            let drop = self.size + len - RING_CAP;
            self.head = (self.head + drop) % RING_CAP;
            self.size -= drop;
        }
        let tail = (self.head + self.size) % RING_CAP;
        let mut first = RING_CAP - tail;
        if first > len {
            first = len;
        }
        self.ring[tail..tail + first].copy_from_slice(&data[..first]);
        self.ring[..len - first].copy_from_slice(&data[first..]);
        self.size += len;
    }

    fn clear(&mut self) {
        self.head = 0;
        self.size = 0;
    }
}

/// What `dingbat_audio_put` is handed: the bytes the C takes (the export),
/// or the cores' typed samples (the sink).
#[derive(Clone, Copy)]
pub enum Samples<'a> {
    Bytes(&'a [u8]),
    S16(&'a [i16]),
    F32(&'a [f32]),
}

impl Samples<'_> {
    fn byte_len(&self) -> usize {
        match self {
            Samples::Bytes(s) => s.len(),
            Samples::S16(s) => s.len() * 2,
            Samples::F32(s) => s.len() * 4,
        }
    }
    /// Bytes [off, off + n) of the samples, as the C reads `data` (native order).
    fn bytes(&self, off: usize, n: usize, out: &mut [u8]) {
        if let Samples::Bytes(s) = self {
            out[..n].copy_from_slice(&s[off..off + n]);
            return;
        }
        for k in 0..n {
            let i = off + k;
            out[k] = match self {
                Samples::S16(s) => s[i / 2].to_ne_bytes()[i % 2],
                Samples::F32(s) => s[i / 4].to_ne_bytes()[i % 4],
                Samples::Bytes(s) => s[i],
            };
        }
    }
}

/* ---- The audio_out.nim calls the cores make ---- */

pub fn dingbat_audio_open(format: i32, freq: i32, play: i32) {
    let mut g = lock();
    g.format = format;
    g.freq = freq;
    g.head = 0;
    g.size = 0;
    g.paused = (play == 0) as i32;
}

pub fn dingbat_audio_put(data: Samples) {
    let len = data.byte_len();
    if len == 0 || len > RING_CAP / 2 {
        return;
    }
    let mut g = lock();
    if g.mode == 2 {
        return;
    }
    if g.mode == 1 || g.mode == 3 {
        g.capture(data);
    }
    if g.mode == 1 {
        return;
    }
    if g.stretch != 0 {
        /* Each stereo frame twice: the ring fills twice as fast, so audio-sync
         * pacing runs the core at half speed, an octave down. */
        let bpf = g.bytes_per_frame();
        let mut pair = [0u8; 16];
        let mut off = 0usize;
        while off + bpf <= len {
            data.bytes(off, bpf, &mut pair[..bpf]);
            let (a, b) = pair.split_at_mut(bpf);
            b[..bpf].copy_from_slice(a);
            g.queue_locked(&pair[..2 * bpf]);
            off += bpf;
        }
    } else {
        // PORT: the C queues the caller's bytes in place; here they are
        // gathered first (at most RING_CAP / 2, on the emulator thread).
        let mut buf = vec![0u8; len];
        data.bytes(0, len, &mut buf);
        g.queue_locked(&buf);
    }
}

pub fn dingbat_audio_queued() -> u32 {
    lock().size as u32
}

/* Drop whatever is queued (unsynced play keeps only the freshest; a frame
 * stepped while paused plays nothing). */
pub fn dingbat_audio_clear() {
    lock().clear();
}

pub fn dingbat_audio_wait(ms: u32) {
    /* Only reached from the cores' audio-sync backstop loops. Drop the queue
     * after 250 ms without a drain so the emulator thread cannot spin forever. */
    std::thread::sleep(std::time::Duration::from_micros(ms as u64 * 1000));
    let mut g = lock();
    g.stall_ms += ms as i32;
    if g.stall_ms >= 250 {
        g.clear();
        g.stall_ms = 0;
    }
}

/* ---- Pull API for the Swift shell (AVAudioSourceNode render block) ---- */

/* Fills dst with up to max_frames interleaved float32 stereo frames and
 * returns the count; the caller zero-fills the rest. Realtime-safe: one
 * mutex, no allocation. */
pub fn dingbat_audio_read(dst: &mut [f32], max_frames: i32) -> i32 {
    if max_frames <= 0 {
        return 0;
    }
    let mut guard = lock();
    let g = &mut *guard;
    if g.paused != 0 {
        return 0;
    }
    let bpf = g.bytes_per_frame();
    let mut depth = g.size / bpf;
    let mut n: i32 = 0;
    if g.free != 0 {
        /* Fast-forward: whatever the last chunk was, as it comes. */
        let mut f = [0f32; 2];
        while n < max_frames && g.pop_frame(&mut f) != 0 {
            dst[2 * n as usize] = f[0];
            dst[2 * n as usize + 1] = f[1];
            n += 1;
        }
        g.primed = 0;
        if n > 0 {
            g.stall_ms = 0;
        }
        return n;
    }
    let target = g.target; /* DRC_TARGET */
    if depth > (3 * target) as usize {
        /* DRC_CAP: beyond, drop back to the target (a stall's backlog) */
        g.drop_frames(depth - target as usize);
        depth = target as usize;
        g.fill = target as f64;
    }
    if g.primed == 0 {
        /* After a gap, wait until the target is back: one clean start, with the
         * depth the next refresh without a frame needs (the gentle control would
         * take many seconds to rebuild it). */
        if depth < target as usize {
            n = g.fade_tail(dst, 0, max_frames);
            return n;
        }
        for i in 1..4 {
            let mut h = g.hist[i];
            g.pop_frame(&mut h);
            g.hist[i] = h;
        }
        g.hist[0][0] = g.hist[1][0];
        g.hist[0][1] = g.hist[1][1];
        g.t = 0.0;
        g.fill = depth as f64;
        g.primed = 1;
        g.gain = 0.0;
        g.tail_left = 0;
    }
    /* Smoothed depth -> a ratio a fraction of a percent either side of 1.
     * Deeper than the target: consume a little faster, and the reverse. */
    g.fill += (depth as f64 - g.fill) * 0.08;
    let err = (g.fill - target as f64) / target as f64;
    g.integ += (if err > DRC_ICLAMP {
        DRC_ICLAMP
    } else if err < -DRC_ICLAMP {
        -DRC_ICLAMP
    } else {
        err
    }) * DRC_IGAIN;
    if g.integ > DRC_IMAX {
        g.integ = DRC_IMAX;
    }
    if g.integ < -DRC_IMAX {
        g.integ = -DRC_IMAX;
    }
    let mut step = 1.0 + err * DRC_GAIN + g.integ;
    if step > 1.0 + DRC_MAX {
        step = 1.0 + DRC_MAX;
    }
    if step < 1.0 - DRC_MAX {
        step = 1.0 - DRC_MAX;
    }
    while n < max_frames {
        /* Catmull-Rom between x[0] and x[1]. */
        let t = g.t as f32;
        let t2 = t * t;
        let t3 = t2 * t;
        for c in 0..2 {
            let (p0, p1, p2, p3) = (g.hist[0][c], g.hist[1][c], g.hist[2][c], g.hist[3][c]);
            dst[2 * n as usize + c] = 0.5f32
                * ((2.0f32 * p1)
                    + (-p0 + p2) * t
                    + (2.0f32 * p0 - 5.0f32 * p1 + 4.0f32 * p2 - p3) * t2
                    + (-p0 + 3.0f32 * p1 - 3.0f32 * p2 + p3) * t3)
                * g.gain;
        }
        if g.gain < 1.0 {
            g.gain += 1.0f32 / FADE_FRAMES as f32;
            if g.gain > 1.0 {
                g.gain = 1.0;
            }
        }
        g.t += step;
        let mut dry = 0;
        while g.t >= 1.0 {
            g.t -= 1.0;
            g.hist[0] = g.hist[1];
            g.hist[1] = g.hist[2];
            g.hist[2] = g.hist[3];
            let mut h = g.hist[3];
            let got = g.pop_frame(&mut h);
            g.hist[3] = h;
            if got == 0 {
                dry = 1;
                break;
            }
        }
        if dry != 0 {
            /* Ran dry: a short fade, silence, then a clean restart. */
            g.primed = 0;
            g.underruns += 1;
            g.tail[0] = dst[2 * n as usize];
            g.tail[1] = dst[2 * n as usize + 1];
            g.tail_left = FADE_FRAMES;
            n = g.fade_tail(dst, n + 1, max_frames);
            break;
        }
        n += 1;
    }
    if n > 0 {
        g.stall_ms = 0; /* consumer is alive */
    }
    n
}

/* The depth to hold, in frames: ~33 ms by default. Slow motion delivers a
 * frame's 33 ms of sound in one burst, so it needs more. Main thread. */
pub fn dingbat_audio_set_target(frames: i32) {
    lock().target = if frames < 256 { 256 } else { frames };
}

pub fn dingbat_audio_set_free(on: i32) {
    lock().free = (on != 0) as i32;
}

pub fn dingbat_audio_underruns() -> i32 {
    lock().underruns as i32
}

pub fn dingbat_audio_queued_frames() -> i32 {
    let g = lock();
    (g.size / g.bytes_per_frame()) as i32
}

pub fn dingbat_audio_sample_rate() -> i32 {
    lock().freq
}

pub fn dingbat_audio_set_stretch(on: i32) {
    lock().stretch = (on != 0) as i32;
}

pub fn dingbat_audio_set_mode(mode: i32) {
    lock().mode = mode;
}

pub fn dingbat_audio_get_mode() -> i32 {
    lock().mode
}

/* Move up to max_frames captured frames (float32 stereo, interleaved) into
 * dst; returns how many. Main thread. */
pub fn dingbat_audio_capture_take(dst: Option<&mut [f32]>, max_frames: i32) -> i32 {
    let mut g = lock();
    let n = if g.cap_frames < max_frames as usize { g.cap_frames } else { max_frames as usize };
    let Some(dst) = dst else { return 0 };
    if n == 0 {
        return 0;
    }
    dst[..n * 2].copy_from_slice(&g.cap[..n * 2]);
    let held = g.cap_frames * 2;
    g.cap.copy_within(n * 2..held, 0);
    g.cap_frames -= n;
    n as i32
}

pub fn dingbat_audio_captured_frames() -> i32 {
    lock().cap_frames as i32
}

pub fn dingbat_audio_capture_clear() {
    lock().cap_frames = 0;
}

/// audio_out.nim's iOS branch: the cores' five calls, onto the ring.
pub struct IosRing;

pub static IOS_SINK: IosRing = IosRing;

impl AudioSink for IosRing {
    fn open(&self, format: SampleFormat, freq: isize, play: bool) -> bool {
        dingbat_audio_open(format as i32, freq as i32, play as i32);
        true
    }
    fn put_s16(&self, data: &[i16]) {
        dingbat_audio_put(Samples::S16(data));
    }
    fn put_f32(&self, data: &[f32]) {
        dingbat_audio_put(Samples::F32(data));
    }
    fn queued(&self) -> u32 {
        dingbat_audio_queued()
    }
    fn clear(&self) {
        dingbat_audio_clear();
    }
    fn wait(&self, ms: u32) {
        dingbat_audio_wait(ms);
    }
}
