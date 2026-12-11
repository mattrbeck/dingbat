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

/// The Nim module's `var stream: AudioStream = nil`.
struct Stream(*mut SDL_AudioStream);

// SAFETY: an SDL audio stream may be used from any thread (SDL locks each
// stream internally); the pointer is only handed to SDL's stream calls, under
// the mutex below.
unsafe impl Send for Stream {}

static STREAM: Mutex<Stream> = Mutex::new(Stream(null_mut()));

fn stream() -> MutexGuard<'static, Stream> {
    STREAM.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct SdlAudio;

pub static SDL_AUDIO: SdlAudio = SdlAudio;

/// Route the cores' sound to SDL (see the top of this file).
pub fn audio_install() {
    audio_set_sink(&SDL_AUDIO);
}

impl AudioSink for SdlAudio {
    /// Replace the queue with a fresh one for this core; no sound if the
    /// device would not open.
    // PORT: Nim's `audio_open` returns false then (the APU or DS front end
    // says so and stops owning audio); the trait's open returns nothing, so
    // the core goes on with a queue that stays empty (`queued` 0).
    fn open(&self, format: SampleFormat, freq: isize, play: bool) {
        let mut s = stream();
        if !s.0.is_null() {
            // SAFETY: a stream this module opened, destroyed once.
            unsafe { SDL_DestroyAudioStream(s.0) };
            s.0 = null_mut();
        }
        // The device takes this many frames from the stream at a time (3.9 ms
        // at 32768 Hz), so the queue the pacing reads drains in fine steps. Its
        // default (a 10-20 ms period) holds the next frame back a whole period.
        let _ = set_hint(HINT_AUDIO_DEVICE_SAMPLE_FRAMES, "128");
        let spec = SDL_AudioSpec {
            format: if format == SampleFormat::S16 { SDL_AUDIO_S16 } else { SDL_AUDIO_F32 },
            channels: 2,
            freq: freq as i32,
        };
        // SAFETY: a valid spec read during the call; no callback, so no user data.
        s.0 = unsafe { SDL_OpenAudioDeviceStream(SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, &spec, None, null_mut()) };
        if s.0.is_null() {
            return;
        }
        // A device stream opens paused
        if play {
            // SAFETY: the stream just opened.
            let _ = unsafe { SDL_ResumeAudioStreamDevice(s.0) };
        }
    }

    fn put_s16(&self, data: &[i16]) {
        let s = stream();
        if !s.0.is_null() {
            // SAFETY: `data` is valid for its byte length; SDL copies it.
            let _ = unsafe { SDL_PutAudioStreamData(s.0, data.as_ptr() as *const c_void, (data.len() * 2) as i32) };
        }
    }

    fn put_f32(&self, data: &[f32]) {
        let s = stream();
        if !s.0.is_null() {
            // SAFETY: `data` is valid for its byte length; SDL copies it.
            let _ = unsafe { SDL_PutAudioStreamData(s.0, data.as_ptr() as *const c_void, (data.len() * 4) as i32) };
        }
    }

    /// Bytes queued and not yet taken by the device
    fn queued(&self) -> u32 {
        let s = stream();
        if s.0.is_null() {
            0u32
        } else {
            // SAFETY: a live stream this module opened.
            core::cmp::max(0, unsafe { SDL_GetAudioStreamQueued(s.0) }) as u32
        }
    }

    fn clear(&self) {
        let s = stream();
        if !s.0.is_null() {
            // SAFETY: a live stream this module opened.
            let _ = unsafe { SDL_ClearAudioStream(s.0) };
        }
    }

    fn wait(&self, ms: u32) {
        delay(ms);
    }
}
