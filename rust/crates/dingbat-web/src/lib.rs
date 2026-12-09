//! The minimal web front end: the Rust core compiled to bare WebAssembly
//! (`wasm32-unknown-unknown`, no emscripten, no bindgen). The page in
//! `rust/web/` calls these exports and reads the pixel and audio buffers
//! straight out of linear memory.
//!
//! The only unsafe here is the `no_mangle` attribute on each export: no
//! pointer is ever dereferenced on the Rust side. JavaScript writes the ROM
//! into a buffer this module owns and reads results from buffers it owns.

use dingbat_core::common::host::set_unix_now_override;
use dingbat_core::common::input::Input;
use dingbat_core::common::web_audio::audioBuffer;
use dingbat_core::gb::*;
use std::cell::RefCell;

#[derive(Default)]
struct Page {
    gb: Option<Box<Gb>>,
    io: Vec<u8>,
    rgba: Vec<u8>,
    audio: Vec<f32>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
}

/// A buffer of `len` bytes for the page to fill (a ROM, a state) or read.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_io(len: usize) -> *mut u8 {
    PAGE.with_borrow_mut(|p| {
        p.io.resize(len, 0);
        p.io.as_mut_ptr()
    })
}

/// Boots the ROM in the io buffer. `model`: 0 auto, 1 DMG, 2 CGB.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_load_gb(model: u32, unix_secs: f64) -> u32 {
    set_unix_now_override(Some(unix_secs as i64));
    PAGE.with_borrow_mut(|p| {
        if p.io.len() < 0x150 {
            return 0;
        }
        let rom = std::mem::take(&mut p.io);
        let mut gb = new_gb_from_bytes(rom, None, true, false, model == 2, model == 1);
        post_init(&mut gb);
        p.gb = Some(gb);
        1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dbw_key(input: u32, pressed: u32) {
    PAGE.with_borrow_mut(|p| {
        if let (Some(gb), Some(inp)) = (p.gb.as_mut(), Input::ALL.get(input as usize)) {
            handle_input(gb, *inp, pressed != 0);
        }
    })
}

/// Runs one frame; the pixels and the frame's audio are then ready.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_frame(unix_secs: f64) {
    set_unix_now_override(Some(unix_secs as i64));
    PAGE.with_borrow_mut(|p| {
        let Some(gb) = p.gb.as_mut() else { return };
        step_frame(gb);
        p.rgba.resize(gb.ppu.framebuffer.len() * 4, 255);
        for (px, out) in gb.ppu.framebuffer.iter().zip(p.rgba.chunks_exact_mut(4)) {
            let c = |v: u16| ((v & 31) as u32 * 255 / 31) as u8;
            out[0] = c(*px);
            out[1] = c(*px >> 5);
            out[2] = c(*px >> 10);
        }
        p.audio = audioBuffer.take();
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dbw_rgba() -> *const u8 {
    PAGE.with_borrow(|p| p.rgba.as_ptr())
}

/// Interleaved stereo f32 at 32,768 Hz; `dbw_audio_len` counts floats.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_audio() -> *const f32 {
    PAGE.with_borrow(|p| p.audio.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn dbw_audio_len() -> usize {
    PAGE.with_borrow(|p| p.audio.len())
}

/// Writes a save state into the io buffer; returns its length.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_state_save() -> usize {
    PAGE.with_borrow_mut(|p| {
        let Some(gb) = p.gb.as_mut() else { return 0 };
        p.io = state_bytes(gb, false);
        p.io.len()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dbw_io_ptr() -> *const u8 {
    PAGE.with_borrow(|p| p.io.as_ptr())
}

/// Loads the save state in the io buffer.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_state_load() -> u32 {
    PAGE.with_borrow_mut(|p| {
        let data = std::mem::take(&mut p.io);
        let Some(gb) = p.gb.as_mut() else { return 0 };
        load_state_bytes(gb, &data) as u32
    })
}

/// FNV-1a of the raw framebuffer and of the state payload, as the lockstep
/// tracers print them: lets a page or node check this build against the
/// native cores.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_fb_hash() -> u32 {
    PAGE.with_borrow(|p| {
        let Some(gb) = p.gb.as_ref() else { return 0 };
        let mut fb = Vec::with_capacity(gb.ppu.framebuffer.len() * 2);
        for px in gb.ppu.framebuffer.iter() {
            fb.extend_from_slice(&px.to_le_bytes());
        }
        dingbat_core::common::serialize::fnv1a(&fb)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dbw_state_hash() -> u32 {
    PAGE.with_borrow_mut(|p| {
        let Some(gb) = p.gb.as_mut() else { return 0 };
        dingbat_core::common::serialize::fnv1a(&state_payload(gb))
    })
}

/// Freezes the cartridge clock the way the lockstep tracers do. Call before
/// `dbw_load_gb`; a page that wants a live clock never calls it.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_freeze_rtc(unix_secs: f64) {
    enable_deterministic_gb_rtc(unix_secs as i64);
}
