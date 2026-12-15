//! common/audio_out.nim's desktop branch: an SDL 3 audio stream bound to the
//! default playback device, behind the five calls the cores make. The stream
//! converts to whatever the device wants, so what is queued is always played
//! at the rate and format it was opened with (otherwise Windows WASAPI hands
//! back float32 44.1/48 kHz and pacing runs at ~2x).
//!
//! PORT: the Rust core's audio_out.rs routes those calls to an installed
//! `AudioSink` (as its iOS branch does); `audio_install()` installs this one,
//! once, before the first core is built (the app's main). The queue's depth
//! is then SDL's stream depth, as in Nim. Not DESKTOP_SPLIT.md rule 9's pull
//! (a get-callback draining the core's queue): the sink is the Nim branch
//! line for line and needs no change to the core.
//! Owner: bucket D3.

use super::sdl::*;
use dingbat_core::common::audio_out::{AudioSink, SampleFormat, audio_set_sink};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{Mutex, MutexGuard};

/// The Nim's `HINT_AUDIO_DEVICE_SAMPLE_FRAMES`.
pub const HINT_AUDIO_DEVICE_SAMPLE_FRAMES: &str = "SDL_AUDIO_DEVICE_SAMPLE_FRAMES";

/// An open device stream, destroyed (its device closed) when dropped.
struct Stream(CPtr<SDL_AudioStream>);

// SAFETY: an SDL audio stream may be used from any thread (SDL locks each
// stream internally); it is only handed to SDL's stream calls, under the
// mutex below.
unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: a stream Stream::open returned, destroyed once, here.
        unsafe { SDL_DestroyAudioStream(self.0.as_ptr()) }
    }
}

impl Stream {
    /// The default playback device's stream, paused; None if it would not open.
    fn open(spec: &SDL_AudioSpec) -> Option<Stream> {
        // SAFETY: a valid spec read during the call; no callback, so no user data.
        CPtr::new(unsafe { SDL_OpenAudioDeviceStream(SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, spec, None, null_mut()) })
            .map(Stream)
    }
    fn resume(&self) {
        // SAFETY: a live stream.
        let _ = unsafe { SDL_ResumeAudioStreamDevice(self.0.as_ptr()) };
    }
    /// # Safety
    /// `bytes` is readable for `len` bytes.
    unsafe fn put(&self, bytes: *const c_void, len: usize) {
        // SAFETY: the caller's promise; SDL copies the bytes.
        let _ = unsafe { SDL_PutAudioStreamData(self.0.as_ptr(), bytes, len as i32) };
    }
    fn queued(&self) -> u32 {
        // SAFETY: a live stream.
        core::cmp::max(0, unsafe { SDL_GetAudioStreamQueued(self.0.as_ptr()) }) as u32
    }
    fn clear(&self) {
        // SAFETY: a live stream.
        let _ = unsafe { SDL_ClearAudioStream(self.0.as_ptr()) };
    }
}

/// The Nim module's `var stream: AudioStream = nil`.
static STREAM: Mutex<Option<Stream>> = Mutex::new(None);

fn stream() -> MutexGuard<'static, Option<Stream>> {
    STREAM.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct SdlAudio;

pub static SDL_AUDIO: SdlAudio = SdlAudio;

/// Route the cores' sound to SDL (see the top of this file).
pub fn audio_install() {
    audio_set_sink(&SDL_AUDIO);
}

impl AudioSink for SdlAudio {
    /// Replace the queue with a fresh one for this core; false (and no
    /// sound) if the device would not open.
    fn open(&self, format: SampleFormat, freq: isize, play: bool) -> bool {
        let mut s = stream();
        *s = None;
        // The device takes this many frames from the stream at a time (3.9 ms
        // at 32768 Hz), so the queue the pacing reads drains in fine steps. Its
        // default (a 10-20 ms period) holds the next frame back a whole period.
        let _ = set_hint(HINT_AUDIO_DEVICE_SAMPLE_FRAMES, "128");
        let spec = SDL_AudioSpec {
            format: if format == SampleFormat::S16 { SDL_AUDIO_S16 } else { SDL_AUDIO_F32 },
            channels: 2,
            freq: freq as i32,
        };
        *s = Stream::open(&spec);
        let Some(st) = s.as_ref() else {
            return false;
        };
        // A device stream opens paused
        if play {
            st.resume();
        }
        true
    }

    fn put_s16(&self, data: &[i16]) {
        if let Some(st) = stream().as_ref() {
            // SAFETY: the slice's own pointer and byte length.
            unsafe { st.put(data.as_ptr() as *const c_void, data.len() * 2) };
        }
    }

    fn put_f32(&self, data: &[f32]) {
        if let Some(st) = stream().as_ref() {
            // SAFETY: the slice's own pointer and byte length.
            unsafe { st.put(data.as_ptr() as *const c_void, data.len() * 4) };
        }
    }

    /// Bytes queued and not yet taken by the device
    fn queued(&self) -> u32 {
        stream().as_ref().map_or(0, Stream::queued)
    }

    fn clear(&self) {
        if let Some(st) = stream().as_ref() {
            st.clear();
        }
    }

    fn wait(&self, ms: u32) {
        delay(ms);
    }
}
