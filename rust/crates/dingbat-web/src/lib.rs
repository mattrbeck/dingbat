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
use dingbat_core::gb::{self, Gb};
use dingbat_core::gba::{self, Gba};
use std::cell::RefCell;

#[derive(Default)]
struct Page {
    gb: Option<Box<Gb>>,
    gba: Option<Box<Gba>>,
    io: Vec<u8>,
    rgba: Vec<u8>,
    audio: Vec<f32>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
    static FROZEN_RTC: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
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
        let mut g = gb::new_gb_from_bytes(rom, None, true, false, model == 2, model == 1);
        gb::post_init(&mut g);
        p.gb = Some(g);
        p.gba = None;
        1
    })
}

/// Boots the GBA ROM in the io buffer on the built-in BIOS replacement.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_load_gba(unix_secs: f64) -> u32 {
    set_unix_now_override(Some(unix_secs as i64));
    PAGE.with_borrow_mut(|p| {
        if p.io.len() < 0xC0 {
            return 0;
        }
        let rom = std::mem::take(&mut p.io);
        let mut g = gba::new_gba_from_bytes(rom, None, None, false, true, false);
        if gba::post_init(&mut g).is_err() {
            return 0;
        }
        if let Some(t) = FROZEN_RTC.get() {
            gba::enable_deterministic_rtc(&mut g, t);
        }
        p.gba = Some(g);
        p.gb = None;
        1
    })
}

/// Width of the running core's screen in pixels (0 with nothing loaded).
#[unsafe(no_mangle)]
pub extern "C" fn dbw_width() -> u32 {
    PAGE.with_borrow(|p| if p.gba.is_some() { 240 } else if p.gb.is_some() { 160 } else { 0 })
}

#[unsafe(no_mangle)]
pub extern "C" fn dbw_height() -> u32 {
    PAGE.with_borrow(|p| if p.gba.is_some() { 160 } else if p.gb.is_some() { 144 } else { 0 })
}

/// Audio sample rate of the running core.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_rate() -> u32 {
    PAGE.with_borrow(|p| if p.gba.is_some() { 32768 } else { gb::GB_SAMPLE_RATE as u32 })
}

#[unsafe(no_mangle)]
pub extern "C" fn dbw_key(input: u32, pressed: u32) {
    PAGE.with_borrow_mut(|p| {
        let Some(inp) = Input::ALL.get(input as usize) else { return };
        if let Some(g) = p.gb.as_mut() {
            gb::handle_input(g, *inp, pressed != 0);
        } else if let Some(g) = p.gba.as_mut() {
            gba::handle_input(g, *inp, pressed != 0);
        }
    })
}

/// Runs one frame; the pixels and the frame's audio are then ready.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_frame(unix_secs: f64) {
    set_unix_now_override(Some(unix_secs as i64));
    PAGE.with_borrow_mut(|p| {
        let fb = if let Some(g) = p.gb.as_mut() {
            gb::step_frame(g);
            &g.ppu.framebuffer
        } else if let Some(g) = p.gba.as_mut() {
            gba::step_frame(g);
            &g.ppu.framebuffer
        } else {
            return;
        };
        p.rgba.resize(fb.len() * 4, 255);
        for (px, out) in fb.iter().zip(p.rgba.chunks_exact_mut(4)) {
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

/// Interleaved stereo f32 at `dbw_rate` Hz; `dbw_audio_len` counts floats.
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
        if let Some(g) = p.gb.as_mut() {
            p.io = gb::state_bytes(g, false);
        } else if let Some(g) = p.gba.as_mut() {
            p.io = gba::state_bytes(g, false);
        } else {
            return 0;
        }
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
        if let Some(g) = p.gb.as_mut() {
            gb::load_state_bytes(g, &data) as u32
        } else if let Some(g) = p.gba.as_mut() {
            gba::load_state_bytes(g, &data) as u32
        } else {
            0
        }
    })
}

/// FNV-1a of the raw framebuffer and of the state payload, as the lockstep
/// tracers print them: lets a page or node check this build against the
/// native cores.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_fb_hash() -> u32 {
    PAGE.with_borrow(|p| {
        let src = if let Some(g) = p.gb.as_ref() {
            &g.ppu.framebuffer
        } else if let Some(g) = p.gba.as_ref() {
            &g.ppu.framebuffer
        } else {
            return 0;
        };
        let mut fb = Vec::with_capacity(src.len() * 2);
        for px in src.iter() {
            fb.extend_from_slice(&px.to_le_bytes());
        }
        dingbat_core::common::serialize::fnv1a(&fb)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dbw_state_hash() -> u32 {
    PAGE.with_borrow_mut(|p| {
        let st = if let Some(g) = p.gb.as_mut() {
            gb::state_payload(g)
        } else if let Some(g) = p.gba.as_mut() {
            gba::state_payload(g)
        } else {
            return 0;
        };
        dingbat_core::common::serialize::fnv1a(&st)
    })
}

/// Freezes the cartridge clock the way the lockstep tracers do. Call before
/// loading; a page that wants a live clock never calls it.
#[unsafe(no_mangle)]
pub extern "C" fn dbw_freeze_rtc(unix_secs: f64) {
    gb::enable_deterministic_gb_rtc(unix_secs as i64);
    FROZEN_RTC.set(Some(unix_secs as i64));
}
