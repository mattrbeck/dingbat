//! Port of `src/dingbat/common/web_audio.nim`: the web build's audio sink.
//! The APUs append; the page reads and clears the buffer after each frame.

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
