//! Port of `src/dingbat/common/audio_out.nim`.
//!
//! PORT: the Nim module owns a platform audio stream (SDL, or the iOS queue).
//! The Rust core owns no device: samples go into a per-thread queue with the
//! same five calls, and the front end drains it (`audio_take_*`) into
//! whatever the platform plays.

use std::cell::RefCell;

nim_enum! {
    pub enum SampleFormat { sfS16, sfF32 }
}
pub use SampleFormat::*;

#[derive(Default)]
struct Queue {
    format: SampleFormat,
    freq: isize,
    open: bool,
    f32s: Vec<f32>,
    s16s: Vec<i16>,
}

thread_local! {
    static QUEUE: RefCell<Queue> = RefCell::new(Queue::default());
}

pub fn audio_open(format: SampleFormat, freq: isize, _play: bool) -> bool {
    QUEUE.with_borrow_mut(|q| {
        q.format = format;
        q.freq = freq;
        q.open = true;
        q.f32s.clear();
        q.s16s.clear();
    });
    true
}

pub fn audio_put_f32(data: &[f32]) {
    QUEUE.with_borrow_mut(|q| {
        if q.open {
            q.f32s.extend_from_slice(data)
        }
    });
}

pub fn audio_put_s16(data: &[i16]) {
    QUEUE.with_borrow_mut(|q| {
        if q.open {
            q.s16s.extend_from_slice(data)
        }
    });
}

/// Bytes queued, as the platform streams count them.
pub fn audio_queued() -> u32 {
    QUEUE.with_borrow(|q| (q.f32s.len() * 4 + q.s16s.len() * 2) as u32)
}

pub fn audio_clear() {
    QUEUE.with_borrow_mut(|q| {
        q.f32s.clear();
        q.s16s.clear();
    });
}

pub fn audio_wait(_ms: u32) {}

pub fn audio_freq() -> isize {
    QUEUE.with_borrow(|q| q.freq)
}

/// Front end: everything queued since the last call.
pub fn audio_take_f32() -> Vec<f32> {
    QUEUE.with_borrow_mut(|q| core::mem::take(&mut q.f32s))
}

pub fn audio_take_s16() -> Vec<i16> {
    QUEUE.with_borrow_mut(|q| core::mem::take(&mut q.s16s))
}
