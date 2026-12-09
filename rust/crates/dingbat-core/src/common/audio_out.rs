//! Port of `src/dingbat/common/audio_out.nim`.
//!
//! PORT: the Nim module owns a platform audio stream (SDL, or the iOS queue).
//! The Rust core owns no device: samples go into one process-wide queue with the
//! same five calls, and the front end drains it (`audio_take_*`) into
//! whatever the platform plays.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

nim_enum! {
    pub enum SampleFormat { sfS16, sfF32 }
}
pub use SampleFormat::*;

struct Queue {
    format: SampleFormat,
    freq: isize,
    open: bool,
    f32s: Vec<f32>,
    s16s: Vec<i16>,
}

// One queue for the process, as in Nim: the emulator thread fills it and the
// platform's audio thread drains it.
static QUEUE: Mutex<Queue> =
    Mutex::new(Queue { format: sfS16, freq: 0, open: false, f32s: Vec::new(), s16s: Vec::new() });
static DRAINED: Condvar = Condvar::new();

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn audio_open(format: SampleFormat, freq: isize, _play: bool) -> bool {
    let mut q = queue();
    q.format = format;
    q.freq = freq;
    q.open = true;
    q.f32s.clear();
    q.s16s.clear();
    true
}

pub fn audio_put_f32(data: &[f32]) {
    let mut q = queue();
    if q.open {
        q.f32s.extend_from_slice(data)
    }
}

pub fn audio_put_s16(data: &[i16]) {
    let mut q = queue();
    if q.open {
        q.s16s.extend_from_slice(data)
    }
}

/// Bytes queued, as the platform streams count them.
pub fn audio_queued() -> u32 {
    let q = queue();
    (q.f32s.len() * 4 + q.s16s.len() * 2) as u32
}

pub fn audio_clear() {
    let mut q = queue();
    q.f32s.clear();
    q.s16s.clear();
}

/// Sleeps until the audio thread drains the queue, `ms` at most.
pub fn audio_wait(ms: u32) {
    // The bare wasm target has one thread and no blocking wait.
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = DRAINED.wait_timeout(queue(), Duration::from_millis(ms as u64));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ms;
    }
}

pub fn audio_freq() -> isize {
    queue().freq
}

/// Front end: everything queued since the last call.
pub fn audio_take_f32() -> Vec<f32> {
    let v = core::mem::take(&mut queue().f32s);
    DRAINED.notify_all();
    v
}

pub fn audio_take_s16() -> Vec<i16> {
    let v = core::mem::take(&mut queue().s16s);
    DRAINED.notify_all();
    v
}
