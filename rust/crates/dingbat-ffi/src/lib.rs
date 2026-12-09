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

// ---------------------------------------------------------------------------
// GBA and DS behind the same kind of handle.

use dingbat_core::gba;
use dingbat_core::nds::{nds as ds, savestate as ds_state, types::Nds, types::NdsBoot, types::NdsButton};

/// One Game Boy Advance. Opaque to C.
pub struct DbrGba(Box<gba::Gba>);

/// # Safety
/// `h` must be a live handle from `dbr_gba_new`, used by one thread at a time.
unsafe fn gba_of<'a>(h: *mut DbrGba) -> &'a mut gba::Gba {
    // SAFETY: the caller's contract above.
    unsafe { &mut (*h).0 }
}

/// Boots a ROM image on the built-in BIOS replacement. Null if the image is
/// too short or cannot start.
///
/// # Safety
/// (`rom`, `len`) must be readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_new(rom: *const u8, len: usize) -> *mut DbrGba {
    // SAFETY: the caller's contract above.
    let rom = unsafe { bytes_in(rom, len) };
    if rom.len() < 0xC0 {
        return core::ptr::null_mut();
    }
    let mut g = gba::new_gba_from_bytes(rom.to_vec(), None, None, false, true, false);
    if gba::post_init(&mut g).is_err() {
        return core::ptr::null_mut();
    }
    Box::into_raw(Box::new(DbrGba(g)))
}

/// # Safety
/// `h` must be a handle from `dbr_gba_new`, freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_free(h: *mut DbrGba) {
    if !h.is_null() {
        // SAFETY: the caller's contract above.
        drop(unsafe { Box::from_raw(h) });
    }
}

/// # Safety
/// `h`: see `gba_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_step_frame(h: *mut DbrGba) {
    // SAFETY: the caller's contract above.
    gba::step_frame(unsafe { gba_of(h) });
}

/// `input` is the ordinal of Nim's `Input`.
///
/// # Safety
/// `h`: see `gba_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_input(h: *mut DbrGba, input: u32, pressed: u32) {
    if let Some(inp) = Input::ALL.get(input as usize) {
        // SAFETY: the caller's contract above.
        gba::handle_input(unsafe { gba_of(h) }, *inp, pressed != 0);
    }
}

/// The 240x160 BGR555 framebuffer.
///
/// # Safety
/// `h`: see `gba_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_fb(h: *mut DbrGba) -> *const u16 {
    // SAFETY: the caller's contract above.
    unsafe { gba_of(h) }.ppu.framebuffer.as_ptr()
}

/// # Safety
/// `h`: see `gba_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_state_payload(h: *mut DbrGba) -> *mut DbrBuf {
    // SAFETY: the caller's contract above.
    buf_out(gba::state_payload(unsafe { gba_of(h) }))
}

/// 1 on success, 0 if the payload was refused.
///
/// # Safety
/// `h`: see `gba_of`; (`data`, `len`) must be readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_apply_state_payload(h: *mut DbrGba, data: *const u8, len: usize) -> u32 {
    // SAFETY: the caller's contract above.
    let (g, data) = unsafe { (gba_of(h), bytes_in(data, len)) };
    gba::apply_state_payload(g, data).is_ok() as u32
}

/// Freezes the cartridge clock (tests).
///
/// # Safety
/// `h`: see `gba_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_freeze_rtc(h: *mut DbrGba, unix_secs: i64) {
    // SAFETY: the caller's contract above.
    gba::enable_deterministic_rtc(unsafe { gba_of(h) }, unix_secs);
}

/// One DS. Opaque to C.
pub struct DbrNds(Box<Nds>);

/// # Safety
/// `h` must be a live handle from `dbr_nds_new`, used by one thread at a time.
unsafe fn nds_of<'a>(h: *mut DbrNds) -> &'a mut Nds {
    // SAFETY: the caller's contract above.
    unsafe { &mut (*h).0 }
}

/// Boots a ROM image: built-in BIOS replacement, direct boot.
///
/// # Safety
/// (`rom`, `len`) must be readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_new(rom: *const u8, len: usize) -> *mut DbrNds {
    // SAFETY: the caller's contract above.
    let rom = unsafe { bytes_in(rom, len) };
    if rom.len() < 0x200 {
        return core::ptr::null_mut();
    }
    let n = ds::new_nds(rom.to_vec(), vec![], vec![], vec![], true, NdsBoot::nbDirect);
    Box::into_raw(Box::new(DbrNds(n)))
}

/// # Safety
/// `h` must be a handle from `dbr_nds_new`, freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_free(h: *mut DbrNds) {
    if !h.is_null() {
        // SAFETY: the caller's contract above.
        drop(unsafe { Box::from_raw(h) });
    }
}

/// # Safety
/// `h`: see `nds_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_run_frame(h: *mut DbrNds) {
    // SAFETY: the caller's contract above.
    ds::run_frame(unsafe { nds_of(h) });
}

/// `button` is the ordinal of Nim's `NdsButton`.
///
/// # Safety
/// `h`: see `nds_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_button(h: *mut DbrNds, button: u32, pressed: u32) {
    if let Some(b) = NdsButton::ALL.get(button as usize) {
        // SAFETY: the caller's contract above.
        ds::set_button(unsafe { nds_of(h) }, *b, pressed != 0);
    }
}

/// # Safety
/// `h`: see `nds_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_touch(h: *mut DbrNds, x: i32, y: i32, down: u32) {
    // SAFETY: the caller's contract above.
    ds::set_touch(unsafe { nds_of(h) }, x as isize, y as isize, down != 0);
}

/// A 256x192 BGR555 screen: `bottom` 0 for the top one.
///
/// # Safety
/// `h`: see `nds_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_screen(h: *mut DbrNds, bottom: u32) -> *const u16 {
    // SAFETY: the caller's contract above.
    let n = unsafe { nds_of(h) };
    if bottom != 0 { n.gpu.bottom.as_ptr() } else { n.gpu.top.as_ptr() }
}

/// # Safety
/// `h`: see `nds_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_state_payload(h: *mut DbrNds) -> *mut DbrBuf {
    // SAFETY: the caller's contract above.
    buf_out(ds_state::state_payload(unsafe { nds_of(h) }, false))
}

/// 1 on success; on refusal the machine is left as it was.
///
/// # Safety
/// `h`: see `nds_of`; (`data`, `len`) must be readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_load_state_payload(h: *mut DbrNds, data: *const u8, len: usize) -> u32 {
    // SAFETY: the caller's contract above.
    let (n, data) = unsafe { (nds_of(h), bytes_in(data, len)) };
    ds_state::load_state_payload(n, data) as u32
}

/// Pins the clock to a calendar time (tests).
///
/// # Safety
/// `h`: see `nds_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_fixed_clock(h: *mut DbrNds, calendar_seconds: i64) {
    // SAFETY: the caller's contract above.
    ds::set_fixed_clock(unsafe { nds_of(h) }, calendar_seconds);
}

/// The frame's interleaved stereo f32 samples, as bytes.
///
/// # Safety
/// `h`: see `nds_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_nds_audio_take(h: *mut DbrNds) -> *mut DbrBuf {
    // SAFETY: the caller's contract above.
    let v = dingbat_core::nds::spu::take_samples(&mut unsafe { nds_of(h) }.spu);
    buf_out(v.iter().flat_map(|s| s.to_ne_bytes()).collect())
}

/// Whether this GBA feeds the shared audio queue. A host with no audio
/// thread draining it (a test, a batch run) must pass 0, or the core's
/// pacing waits on a full queue forever.
///
/// # Safety
/// `h`: see `gba_of`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_gba_set_audio_owner(h: *mut DbrGba, on: u32) {
    // SAFETY: the caller's contract above.
    unsafe { gba_of(h) }.apu.owns_audio = on != 0;
}
