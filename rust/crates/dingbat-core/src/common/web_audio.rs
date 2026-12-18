//! The web build's audio sink. The APUs append; the page reads and clears the
//! buffer after each frame.

use std::cell::{Cell, RefCell};

thread_local! {
    pub static AUDIO_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    // True while a muted core's sample event is dispatched: the sample is still
    // computed and rescheduled, only the append is dropped, so linked cores
    // stay bit-identical.
    pub static AUDIO_SUPPRESSED: Cell<bool> = const { Cell::new(false) };
    // Slow motion: JS doubles the wall-clock step, so the core makes half the
    // samples the AudioContext consumes; emitting each twice restores the rate
    // an octave down.
    pub static SLOWMO_STRETCH: Cell<bool> = const { Cell::new(false) };
}

pub fn append_audio_sample(left: f32, right: f32) {
    if AUDIO_SUPPRESSED.get() {
        return;
    }
    AUDIO_BUFFER.with_borrow_mut(|b| {
        b.push(left);
        b.push(right);
        if SLOWMO_STRETCH.get() {
            b.push(left);
            b.push(right);
        }
    });
}

// Fast forward: every frame's sound goes to FfSound (skim.rs); the page
// pulls realtime-rate sound from it into AUDIO_BUFFER as its lead runs low.
thread_local! {
    static FF: RefCell<Option<crate::common::skim::FfSound>> = const { RefCell::new(None) };
}

/// Move this frame's sound into FfSound.
pub fn skim_feed() {
    AUDIO_BUFFER.with_borrow_mut(|b| {
        FF.with_borrow_mut(|s| s.get_or_insert_with(|| crate::common::skim::FfSound::new(32768)).push_f32(b));
        b.clear();
    });
}

/// Up to `frames` frames from FfSound into AUDIO_BUFFER; how many.
pub fn skim_pull(frames: usize) -> usize {
    FF.with_borrow_mut(|s| match s.as_mut() {
        Some(s) => AUDIO_BUFFER.with_borrow_mut(|b| s.pull(frames, b)),
        None => 0,
    })
}

/// Fast forward begins: start from the newest sound.
pub fn skim_reset() {
    FF.with_borrow_mut(|s| {
        if let Some(s) = s.as_mut() {
            s.reset();
        }
    });
}
