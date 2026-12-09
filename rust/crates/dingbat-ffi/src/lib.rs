//! The C ABI the Nim build links while the port is in progress. This crate is
//! the only place `unsafe` is allowed: it turns raw pointers into slices at the
//! boundary and hands everything else to safe code in `dingbat-core`.
//!
//! Conventions:
//! - every export is `dbr_*`, `extern "C"`, and never unwinds (panic = abort);
//! - input bytes come as (ptr, len) and are only read for the call's duration;
//! - output bytes go back as an owned `DbrBuf` the caller frees with
//!   `dbr_buf_free`, so neither side frees the other allocator's memory.

use dingbat_core::common::lz4;

/// An owned byte buffer handed across the boundary.
pub struct DbrBuf(Vec<u8>);

fn buf_out(v: Vec<u8>) -> *mut DbrBuf {
    Box::into_raw(Box::new(DbrBuf(v)))
}

/// The one raw-pointer read in the crate.
///
/// # Safety
/// `p` must point at `len` readable bytes that stay unchanged for `'a`, or
/// `len` must be 0.
unsafe fn bytes_in<'a>(p: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || p.is_null() {
        &[]
    } else {
        // SAFETY: the caller's contract above.
        unsafe { core::slice::from_raw_parts(p, len) }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn dbr_buf_ptr(b: Option<&DbrBuf>) -> *const u8 {
    b.map_or(core::ptr::null(), |b| b.0.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn dbr_buf_len(b: Option<&DbrBuf>) -> usize {
    b.map_or(0, |b| b.0.len())
}

/// # Safety
/// `b` must be a pointer a `dbr_*` call returned, freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_buf_free(b: *mut DbrBuf) {
    if !b.is_null() {
        // SAFETY: the caller's contract above.
        drop(unsafe { Box::from_raw(b) });
    }
}

/// # Safety
/// (`src`, `len`) must be readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_lz4_compress(src: *const u8, len: usize) -> *mut DbrBuf {
    // SAFETY: the caller's contract above.
    let s = unsafe { bytes_in(src, len) };
    buf_out(lz4::lz4_compress(s))
}

/// Null on a malformed block; `*err` then holds 1..3 (`Lz4Error` order).
///
/// # Safety
/// (`src`, `len`) must be readable bytes; `err` null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_lz4_decompress(
    src: *const u8,
    len: usize,
    hint: usize,
    err: Option<&mut i32>,
) -> *mut DbrBuf {
    // SAFETY: the caller's contract above.
    let s = unsafe { bytes_in(src, len) };
    match lz4::lz4_decompress(s, hint) {
        Ok(v) => buf_out(v),
        Err(e) => {
            if let Some(err) = err {
                *err = e as i32 + 1;
            }
            core::ptr::null_mut()
        }
    }
}

// ---- GB core -------------------------------------------------------------
//
// The whole-core seam: a front end holds an opaque `DbrGb` and drives it
// through these calls. Pixels are read in place (`dbr_gb_fb`), valid until
// the next call on the same handle.

use dingbat_core::common::input::Input;
use dingbat_core::gb;

/// One Game Boy. Opaque to C.
pub struct DbrGb(Box<gb::Gb>);

/// The one handle dereference in the crate.
///
/// # Safety
/// `h` must be a live handle from `dbr_gb_new`, used by one thread at a time.
unsafe fn gb_of<'a>(h: *mut DbrGb) -> &'a mut gb::Gb {
    // SAFETY: the caller's contract above.
    unsafe { &mut (*h).0 }
}

/// Boots a ROM image. `model`: 0 auto, 1 DMG, 2 CGB. Null if the image is
/// too short to hold a header.
///
/// # Safety
/// (`rom`, `len`) must be readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gb_new(rom: *const u8, len: usize, model: u32) -> *mut DbrGb {
    // SAFETY: the caller's contract above.
    let rom = unsafe { bytes_in(rom, len) };
    if rom.len() < 0x150 {
        return core::ptr::null_mut();
    }
    let mut g = gb::new_gb_from_bytes(rom.to_vec(), None, true, false, model == 2, model == 1);
    gb::post_init(&mut g);
    Box::into_raw(Box::new(DbrGb(g)))
}

/// # Safety
/// `h` must be a handle from `dbr_gb_new`, freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gb_free(h: *mut DbrGb) {
    if !h.is_null() {
        // SAFETY: the caller's contract above.
        drop(unsafe { Box::from_raw(h) });
    }
}

/// # Safety
/// `h`: see `gb_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gb_step_frame(h: *mut DbrGb) {
    // SAFETY: the caller's contract above.
    gb::step_frame(unsafe { gb_of(h) });
}

/// `input` is the ordinal of Nim's `Input` (UP, DOWN, LEFT, RIGHT, A, B,
/// SELECT, START).
///
/// # Safety
/// `h`: see `gb_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gb_input(h: *mut DbrGb, input: u32, pressed: u32) {
    if let Some(inp) = Input::ALL.get(input as usize) {
        // SAFETY: the caller's contract above.
        gb::handle_input(unsafe { gb_of(h) }, *inp, pressed != 0);
    }
}

/// The 160x144 BGR555 framebuffer.
///
/// # Safety
/// `h`: see `gb_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gb_fb(h: *mut DbrGb) -> *const u16 {
    // SAFETY: the caller's contract above.
    unsafe { gb_of(h) }.ppu.framebuffer.as_ptr()
}

/// # Safety
/// `h`: see `gb_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gb_state_payload(h: *mut DbrGb) -> *mut DbrBuf {
    // SAFETY: the caller's contract above.
    buf_out(gb::state_payload(unsafe { gb_of(h) }))
}

/// 1 on success, 0 if the payload was refused.
///
/// # Safety
/// `h`: see `gb_of`; (`data`, `len`) must be readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gb_apply_state_payload(h: *mut DbrGb, data: *const u8, len: usize) -> u32 {
    // SAFETY: the caller's contract above.
    let (g, data) = unsafe { (gb_of(h), bytes_in(data, len)) };
    gb::apply_state_payload(g, data).is_ok() as u32
}

/// Freezes the cartridge clock (tests). Call before `dbr_gb_new`.
#[unsafe(no_mangle)]
pub extern "C" fn dbr_gb_freeze_rtc(unix_secs: i64) {
    gb::enable_deterministic_gb_rtc(unix_secs);
}

/// Interleaved stereo f32 samples queued since the last call, as bytes. Any
/// thread may call it: the platform's audio callback is the intended caller.
#[unsafe(no_mangle)]
pub extern "C" fn dbr_audio_take_f32() -> *mut DbrBuf {
    let v = dingbat_core::common::audio_out::audio_take_f32();
    buf_out(v.iter().flat_map(|s| s.to_ne_bytes()).collect())
}
