//! The process-wide audio output queue.
//!
//! The core owns no audio device: samples go to the sink the platform
//! installs (`audio_set_sink`), or without one into a process-wide queue
//! nothing drains. Audio-sync pacing reads how much is still queued, so the
//! queue's depth is the clock emulation runs by. The desktop's SDL sink:
//! dingbat-desktop sys/audio.rs.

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
    if let Some(s) = SINK.get() {
        return s.put_f32(data);
    }
    let mut q = queue();
    if q.open {
        q.f32s.extend_from_slice(data)
    }
}

pub fn audio_put_s16(data: &[i16]) {
    if let Some(s) = SINK.get() {
        return s.put_s16(data);
    }
    let mut q = queue();
    if q.open {
        q.s16s.extend_from_slice(data)
    }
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
