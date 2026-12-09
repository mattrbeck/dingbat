//! Port of `src/dingbat/common/web_audio.nim`: the web build's audio sink.
//! The APUs append; the page reads and clears the buffer after each frame.

use std::cell::{Cell, RefCell};

thread_local! {
    pub static audioBuffer: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    pub static audioSuppressed: Cell<bool> = const { Cell::new(false) };
    pub static slowmoStretch: Cell<bool> = const { Cell::new(false) };
}

pub fn append_audio_sample(left: f32, right: f32) {
    if audioSuppressed.get() {
        return;
    }
    audioBuffer.with_borrow_mut(|b| {
        b.push(left);
        b.push(right);
        if slowmoStretch.get() {
            b.push(left);
            b.push(right);
        }
    });
}
