//! The process-wide audio output queue.
//!
//! The core owns no audio device: samples go to the sink the platform
//! installs (`audio_set_sink`), or without one into a process-wide queue
//! nothing drains. Audio-sync pacing reads how much is still queued, so the
//! queue's depth is the clock emulation runs by. The desktop's SDL sink:
//! dingbat-desktop sys/audio.rs.

use crate::common::skim::FfSound;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

ord_enum! {
    pub enum SampleFormat { S16, F32 } // interleaved stereo: S16 the GBA APU, F32 the GB APU and the DS
}
struct Queue {
    open: bool,
    f32s: Vec<f32>,
    s16s: Vec<i16>,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { open: false, f32s: Vec::new(), s16s: Vec::new() });

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A platform with its own queue (the iOS ring, dingbat-ios) installs it
/// here, and the five calls go to it.
pub trait AudioSink: Sync {
    /// False when no sound can be played (no device): the core then stops
    /// owning audio.
    fn open(&self, format: SampleFormat, freq: isize, play: bool) -> bool;
    fn put_s16(&self, data: &[i16]);
    fn put_f32(&self, data: &[f32]);
    fn queued(&self) -> u32;
    fn clear(&self);
    fn wait(&self, ms: u32);
}

static SINK: std::sync::OnceLock<&'static dyn AudioSink> = std::sync::OnceLock::new();

/// The first sink installed stays for the process.
pub fn audio_set_sink(sink: &'static dyn AudioSink) {
    let _ = SINK.set(sink);
}

pub fn audio_open(format: SampleFormat, freq: isize, _play: bool) -> bool {
    {
        let mut k = ff();
        k.rate = freq;
        k.snd = None;
    }
    if let Some(s) = SINK.get() {
        return s.open(format, freq, _play);
    }
    let mut q = queue();
    q.open = true;
    q.f32s.clear();
    q.s16s.clear();
    true
}

pub fn audio_put_f32(data: &[f32]) {
    ff_leave();
    put_raw_f32(data)
}

pub fn audio_put_s16(data: &[i16]) {
    ff_leave();
    put_raw_s16(data)
}

/// Bytes queued, as the platform streams count them.
pub fn audio_queued() -> u32 {
    if let Some(s) = SINK.get() {
        return s.queued();
    }
    let q = queue();
    (q.f32s.len() * 4 + q.s16s.len() * 2) as u32
}

pub fn audio_clear() {
    ff_leave();
    if let Some(s) = SINK.get() {
        return s.clear();
    }
    let mut q = queue();
    q.f32s.clear();
    q.s16s.clear();
}

/// Gives the audio thread time to play: sleeps `ms`, or what the sink does.
pub fn audio_wait(ms: u32) {
    if let Some(s) = SINK.get() {
        return s.wait(ms);
    }
    // The bare wasm target has one thread and no blocking wait.
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::sleep(std::time::Duration::from_millis(ms as u64));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ms;
    }
}

// --- Fast forward (unsynced) ---
// A core running unsynced makes many seconds of sound a second. Each of its
// chunks goes to FfSound (skim.rs), and the queue is topped up from it to
// FF_TARGET_MS.

const FF_TARGET_MS: isize = 50;

struct Ff {
    snd: Option<FfSound>,
    rate: isize,
    out: Vec<f32>,
    out16: Vec<i16>,
}

static FF: Mutex<Ff> = Mutex::new(Ff { snd: None, rate: 32768, out: Vec::new(), out16: Vec::new() });
static FF_LIVE: AtomicBool = AtomicBool::new(false);

fn ff() -> MutexGuard<'static, Ff> {
    FF.lock().unwrap_or_else(|e| e.into_inner())
}

/// A synced put or a clear: the next unsynced chunk starts afresh.
fn ff_leave() {
    if FF_LIVE.swap(false, Ordering::Relaxed)
        && let Some(s) = ff().snd.as_mut()
    {
        s.reset();
    }
}

/// Push `push`'s frames and fill k.out with what tops the queue up.
fn ff_step(k: &mut Ff, bytes_per_frame: u32, push: impl FnOnce(&mut FfSound)) {
    let Ff { snd, rate, out, .. } = k;
    let snd = snd.get_or_insert_with(|| FfSound::new(*rate));
    push(snd);
    let have = (audio_queued() / bytes_per_frame) as isize;
    let want = (*rate * FF_TARGET_MS / 1000 - have).max(0) as usize;
    out.clear();
    snd.pull(want, out);
    FF_LIVE.store(true, Ordering::Relaxed);
}

/// A core's unsynced chunk (interleaved stereo float32).
pub fn audio_put_unsynced_f32(data: &[f32]) {
    let mut k = ff();
    ff_step(&mut k, 8, |s| s.push_f32(data));
    if !k.out.is_empty() {
        put_raw_f32(&k.out);
    }
}

/// As audio_put_unsynced_f32, for the GBA APU's int16 chunks.
pub fn audio_put_unsynced_s16(data: &[i16]) {
    let mut k = ff();
    ff_step(&mut k, 4, |s| s.push_s16(data));
    if !k.out.is_empty() {
        let Ff { out, out16, .. } = &mut *k;
        out16.clear();
        out16.extend(out.iter().map(|&v| v.clamp(-32768.0, 32767.0) as i16));
        put_raw_s16(out16);
    }
}

// The puts without ff_leave (fast forward's own output).
fn put_raw_f32(data: &[f32]) {
    if let Some(s) = SINK.get() {
        return s.put_f32(data);
    }
    let mut q = queue();
    if q.open {
        q.f32s.extend_from_slice(data)
    }
}

fn put_raw_s16(data: &[i16]) {
    if let Some(s) = SINK.get() {
        return s.put_s16(data);
    }
    let mut q = queue();
    if q.open {
        q.s16s.extend_from_slice(data)
    }
}
