//! The web app's GB/GBC/GBA core (`web/em.js` + `em.wasm`): the C exports
//! of `src/dingbat_wasm.nim`, same names and C signatures, built for
//! wasm32-unknown-emscripten and linked by emcc (`rust/web-em/build.sh`).
//!
//! This file is the boundary only: raw pointers from JS become slices here
//! and every export hands its work to the safe port in `dingbat_wasm.rs`.
//! `#[unsafe(no_mangle)]` on each export: the name is the C symbol emcc's
//! EXPORTED_FUNCTIONS list asks for, and none clashes with libc's.
#![allow(non_snake_case, non_upper_case_globals, clippy::missing_safety_doc)]

pub mod dingbat_wasm;

use core::ffi::{CStr, c_char, c_int, c_void};
use core::sync::atomic::AtomicI32;
use dingbat_wasm as w;
use dingbat_wasm::with_em;

/// Nim `var frameCount {.exportc.}: cint`: an exported C int (AtomicI32 has
/// i32's layout; the core is single-threaded).
#[unsafe(no_mangle)]
pub static frameCount: AtomicI32 = AtomicI32::new(0);

/// `data[0..len]` as a slice; None for a nil pointer or len <= 0 (every
/// export that takes a buffer checks both first).
fn bytes_in<'a>(data: *const c_void, len: c_int) -> Option<&'a [u8]> {
    if data.is_null() || len <= 0 {
        return None;
    }
    // SAFETY: JS passes a pointer into this module's memory to `len` bytes it
    // has just written (malloc'd by JS or a buffer this module handed out),
    // and nothing frees it before the export returns.
    Some(unsafe { core::slice::from_raw_parts(data as *const u8, len as usize) })
}

/// A C string from JS as text (Nim's `$cstring`); invalid UTF-8 is replaced.
fn str_in(s: *const c_char) -> String {
    if s.is_null() {
        return String::new();
    }
    // SAFETY: ccall passes a NUL-terminated string on the stack that lives
    // until the export returns.
    unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
}

/// An out-array of N u32 from JS; None for nil.
fn out_u32<'a, const N: usize>(p: *mut c_void) -> Option<&'a mut [u32; N]> {
    if p.is_null() {
        return None;
    }
    // SAFETY: JS passes a pointer to N u32s of scratch it allocated in this
    // module's memory (4-aligned: malloc or the stack), not aliased by any
    // Rust reference.
    Some(unsafe { &mut *(p as *mut [u32; N]) })
}

#[inline]
fn ptr_out(p: *const c_void) -> *mut c_void {
    p as *mut c_void
}

// PORT: std links two libc calls the Nim build never makes, and emscripten's
// libc answers both with a JS import the Nim glue does not have:
// `getentropy` (HashMap seeds, -> random_get) and `getcwd` (the panic
// hook's path printing, -> __syscall_getcwd). These definitions win over
// libc's at link time, so the module asks JS for nothing new. The core's
// maps need no secret seed, and no JS ever leaves emscripten's cwd "/".

#[cfg(target_os = "emscripten")]
#[unsafe(no_mangle)]
pub extern "C" fn getentropy(buf: *mut c_void, len: usize) -> c_int {
    if buf.is_null() || len > 256 {
        return -1;
    }
    // SAFETY: the caller (std) passes `len` writable bytes.
    unsafe { core::ptr::write_bytes(buf as *mut u8, 0x5A, len) };
    0
}

#[cfg(target_os = "emscripten")]
#[unsafe(no_mangle)]
pub extern "C" fn getcwd(buf: *mut c_char, size: usize) -> *mut c_char {
    if buf.is_null() || size < 2 {
        return core::ptr::null_mut();
    }
    // SAFETY: the caller passes `size` (>= 2) writable bytes.
    unsafe {
        *buf = b'/' as c_char;
        *buf.add(1) = 0;
    }
    buf
}

#[cfg(target_os = "emscripten")]
/// emscripten libc's `struct tm` (wasm32: `long` is 32 bits).
#[repr(C)]
struct Tm {
    tm_sec: c_int,
    tm_min: c_int,
    tm_hour: c_int,
    tm_mday: c_int,
    tm_mon: c_int,
    tm_year: c_int,
    tm_wday: c_int,
    tm_yday: c_int,
    tm_isdst: c_int,
    tm_gmtoff: core::ffi::c_long,
    tm_zone: *const c_char,
}

#[cfg(target_os = "emscripten")]
unsafe extern "C" {
    fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
}

#[cfg(target_os = "emscripten")]
/// Nim std/times' local offset, as rtc_calendar's `local_zone_offset`
/// returns it: the local civil time of `unix` read back as if UTC, minus
/// `unix` (what `-local(fromUnix(unix)).utcOffset` computes).
pub fn host_local_zone_offset(unix: i64) -> i64 {
    let mut tm = Tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: core::ptr::null(),
    };
    // SAFETY: both pointers name live locals of the right C types.
    if unsafe { localtime_r(&unix, &mut tm) }.is_null() {
        return 0;
    }
    use dingbat_core::gba::rtc_calendar::days_from_civil;
    let adj = days_from_civil(tm.tm_year as i64 + 1900, tm.tm_mon as i64 + 1, tm.tm_mday as i64) * 86400
        + tm.tm_hour as i64 * 3600
        + tm.tm_min as i64 * 60
        + tm.tm_sec as i64;
    // Nim's offset is an `int` (32 bits on wasm).
    -(((unix - adj) as i32) as i64)
}

/// Emscripten calls main once after instantiation: the Nim module's
/// top-level statements (`build_color_luts(colorCorrect)`).
#[cfg(target_os = "emscripten")]
#[unsafe(no_mangle)]
pub extern "C" fn main(_argc: c_int, _argv: *mut *mut c_char) -> c_int {
    // PORT: the core asks its host for the local time zone (Nim asks
    // std/times, which on emscripten is this same localtime call).
    dingbat_core::gba::rtc_calendar::set_local_zone_offset_hook(Some(host_local_zone_offset));
    with_em(|em| w::module_init(em));
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_set_speculative(on: c_int) {
    with_em(|em| w::netlink_set_speculative(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_color_lut_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_color_lut_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_color_correction(on: c_int) {
    with_em(|em| w::wasm_set_color_correction(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_gba_bios_mode(mode: c_int) {
    with_em(|em| w::wasm_set_gba_bios_mode(em, mode))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_gba_run_bios(on: c_int) {
    with_em(|em| w::wasm_set_gba_run_bios(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_lcd_response(on: c_int) {
    with_em(|em| w::wasm_set_lcd_response(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_mp2k_hle(on: c_int) {
    with_em(|em| w::wasm_set_mp2k_hle(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_fifo_interp(on: c_int) {
    with_em(|em| w::wasm_set_fifo_interp(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_mp2k_available() -> c_int {
    with_em(|em| w::wasm_mp2k_available(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_hle_audio_active() -> c_int {
    with_em(|em| w::wasm_hle_audio_active(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_game_fb_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_game_fb_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_native_fb_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_native_fb_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_sgb_enable(on: c_int) {
    with_em(|em| w::wasm_sgb_enable(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_sgb_active() -> c_int {
    with_em(|em| w::wasm_sgb_active(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_sgb_border() -> c_int {
    with_em(|em| w::wasm_sgb_border(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_sgb_border_show(on: c_int) {
    with_em(|em| w::wasm_sgb_border_show(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_sgb_border_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_sgb_border_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_sgb_border_gen() -> c_int {
    with_em(|em| w::wasm_sgb_border_gen(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_sgb_backdrop() -> c_int {
    with_em(|em| w::wasm_sgb_backdrop(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_out_w() -> c_int {
    with_em(|em| w::wasm_out_w(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_out_h() -> c_int {
    with_em(|em| w::wasm_out_h(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_panel_gbc() -> c_int {
    with_em(|em| w::wasm_panel_gbc(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_glow_sample(
    gw: c_int,
    gh: c_int,
    remap: c_int,
    p0: u32,
    p1: u32,
    p2: u32,
    p3: u32,
) -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_glow_sample(em, gw, gh, remap, p0, p1, p2, p3)))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_fb_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_fb_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn getAudioBufferPtr() -> *mut c_void {
    ptr_out(w::get_audio_buffer_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn getAudioBufferLen() -> c_int {
    w::get_audio_buffer_len()
}

#[unsafe(no_mangle)]
pub extern "C" fn clearAudioBuffer() {
    w::clear_audio_buffer()
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_state_size() -> c_int {
    with_em(|em| w::wasm_state_size(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_state_plain_size() -> c_int {
    with_em(|em| w::wasm_state_plain_size(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_state_data() -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_state_data(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_pack_state(data: *mut c_void, len: c_int) -> c_int {
    let d = bytes_in(data, len);
    with_em(|em| w::wasm_pack_state(em, d))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_flush_save() {
    with_em(|em| w::wasm_flush_save(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_turbo(on: c_int) {
    with_em(|em| w::wasm_set_turbo(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_slowmo(on: c_int) {
    with_em(|em| w::wasm_set_slowmo(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_pitch_correct_ff(on: c_int) {
    with_em(|em| w::wasm_set_pitch_correct_ff(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_channel_mutes(bits: c_int) {
    with_em(|em| w::wasm_set_channel_mutes(em, bits))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_audio_silent(on: c_int) {
    with_em(|em| w::wasm_set_audio_silent(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_state_error() -> *const c_char {
    with_em(|em| w::wasm_state_error(em) as *const c_char)
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_state_error_kind() -> c_int {
    with_em(|em| w::wasm_state_error_kind(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_load_state(data: *mut c_void, len: c_int, keepRewind: c_int) -> c_int {
    let d = bytes_in(data, len);
    with_em(|em| w::wasm_load_state(em, d, keepRewind))
}

#[unsafe(no_mangle)]
pub extern "C" fn benchFrames(n: c_int) {
    with_em(|em| w::bench_frames(em, n))
}

#[unsafe(no_mangle)]
pub extern "C" fn isStopped() -> c_int {
    with_em(|em| w::is_stopped(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rumble() -> c_int {
    with_em(|em| w::wasm_rumble(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_set_tilt(x: f64, y: f64) {
    with_em(|em| w::wasm_set_tilt(em, x, y))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_cart_has_tilt() -> c_int {
    with_em(|em| w::wasm_cart_has_tilt(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn setClipCapBytes(n: c_int) {
    with_em(|em| w::set_clip_cap_bytes(em, n))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_history_frames() -> c_int {
    with_em(|em| w::clip_history_frames(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_scrub_generate(maxSamples: c_int) -> c_int {
    with_em(|em| w::clip_scrub_generate(em, maxSamples))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_scrub_count() -> c_int {
    with_em(|em| w::clip_scrub_count(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_scrub_thumb_w() -> c_int {
    with_em(|em| w::clip_scrub_thumb_w(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_scrub_thumb_h() -> c_int {
    with_em(|em| w::clip_scrub_thumb_h(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_scrub_thumbs_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::clip_scrub_thumbs_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_scrub_release() {
    with_em(|em| w::clip_scrub_release(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_scrub_frames_ago(sample: c_int) -> c_int {
    with_em(|em| w::clip_scrub_frames_ago(em, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_begin(startAgo: c_int, endAgo: c_int) -> c_int {
    with_em(|em| w::clip_begin(em, startAgo, endAgo))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_tick() -> c_int {
    with_em(|em| w::clip_tick(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn clip_abort() {
    with_em(|em| w::clip_abort(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn printer_log_len() -> c_int {
    with_em(|em| w::printer_log_len(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn printer_log_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::printer_log_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn printer_disconnect() {
    with_em(|em| w::printer_disconnect(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn printer_poll() -> c_int {
    with_em(|em| w::printer_poll(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn printer_take() -> c_int {
    with_em(|em| w::printer_take(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn printer_take_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::printer_take_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_cart_has_camera() -> c_int {
    with_em(|em| w::wasm_cart_has_camera(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_camera_attach() -> c_int {
    with_em(|em| w::wasm_camera_attach(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_camera_frame_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_camera_frame_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn setInput(inputId: c_int, pressed: c_int) {
    with_em(|em| w::set_input(em, inputId, pressed))
}

#[unsafe(no_mangle)]
pub extern "C" fn setRewindCapBytes(n: c_int) {
    with_em(|em| w::set_rewind_cap_bytes(em, n))
}

#[unsafe(no_mangle)]
pub extern "C" fn setRewindEnabled(on: c_int) {
    with_em(|em| w::set_rewind_enabled(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn loop_tick() {
    with_em(|em| w::loop_tick(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn runahead_tick(n: c_int) {
    with_em(|em| w::runahead_tick(em, n))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_pop() -> c_int {
    with_em(|em| w::wasm_rewind_pop(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_generate(maxSamples: c_int) -> c_int {
    with_em(|em| w::wasm_rewind_scrub_generate(em, maxSamples))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_count() -> c_int {
    with_em(|em| w::wasm_rewind_scrub_count(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_thumb_w() -> c_int {
    with_em(|em| w::wasm_rewind_scrub_thumb_w(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_thumb_h() -> c_int {
    with_em(|em| w::wasm_rewind_scrub_thumb_h(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_thumbs_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::wasm_rewind_scrub_thumbs_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_release() {
    with_em(|em| w::wasm_rewind_scrub_release(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_seconds_ago(sample: c_int) -> c_int {
    with_em(|em| w::wasm_rewind_scrub_seconds_ago(em, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_state_size(sample: c_int) -> c_int {
    with_em(|em| w::wasm_rewind_scrub_state_size(em, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_scrub_save_differs(sample: c_int) -> c_int {
    with_em(|em| w::wasm_rewind_scrub_save_differs(em, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_rewind_commit(sample: c_int) -> c_int {
    with_em(|em| w::wasm_rewind_commit(em, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn link_set_shades(player: c_int, on: c_int, p0: u32, p1: u32, p2: u32, p3: u32) {
    with_em(|em| w::link_set_shades(em, player, on, p0, p1, p2, p3))
}

#[unsafe(no_mangle)]
pub extern "C" fn link_exit() {
    with_em(|em| w::link_exit(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn link_init(rom1_path: *const c_char, rom2_path: *const c_char) -> c_int {
    let (a, b) = (str_in(rom1_path), str_in(rom2_path));
    with_em(|em| w::link_init(em, &a, &b))
}

#[unsafe(no_mangle)]
pub extern "C" fn link_tick() {
    with_em(|em| w::link_tick(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn link_fb_ptr(player: c_int) -> *mut c_void {
    with_em(|em| ptr_out(w::link_fb_ptr(em, player)))
}

#[unsafe(no_mangle)]
pub extern "C" fn link_input(player: c_int, inputId: c_int, pressed: c_int) {
    with_em(|em| w::link_input(em, player, inputId, pressed))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_exit() {
    with_em(|em| w::rollback_exit(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_exit_to_single() -> c_int {
    with_em(|em| w::rollback_exit_to_single(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_init(
    rom1_path: *const c_char,
    rom2_path: *const c_char,
    localPlayer: c_int,
    epoch: f64,
) -> c_int {
    let (a, b) = (str_in(rom1_path), str_in(rom2_path));
    with_em(|em| w::rollback_init(em, &a, &b, localPlayer, epoch))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_tick(localBits: c_int) -> c_int {
    with_em(|em| w::rollback_tick(em, localBits))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_feed(frame: c_int, bits: c_int) {
    with_em(|em| w::rollback_feed(em, frame, bits))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_fb_ptr() -> *mut c_void {
    with_em(|em| ptr_out(w::rollback_fb_ptr(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_head() -> c_int {
    with_em(|em| w::rollback_head(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_confirmed() -> c_int {
    with_em(|em| w::rollback_confirmed(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_load_state(player: c_int, data: *mut c_void, len: c_int) -> c_int {
    let d = bytes_in(data, len);
    with_em(|em| w::rollback_load_state(em, player, d))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_dump_size(player: c_int) -> c_int {
    with_em(|em| w::rollback_dump_size(em, player))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_dump_data() -> *mut c_void {
    with_em(|em| ptr_out(w::rollback_dump_data(em)))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_dump_packed(player: c_int) -> c_int {
    with_em(|em| w::rollback_dump_packed(em, player))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_sync_poll(outRaw: *mut c_void) -> c_int {
    let o = out_u32::<3>(outRaw);
    with_em(|em| w::rollback_sync_poll(em, o))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_set_sync_every(frames: c_int) {
    with_em(|em| w::rollback_set_sync_every(em, frames))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_fingerprint_live(outRaw: *mut c_void) -> c_int {
    let o = out_u32::<2>(outRaw);
    with_em(|em| w::rollback_fingerprint_live(em, o))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_bios_identity(outRaw: *mut c_void) {
    let o = out_u32::<2>(outRaw);
    with_em(|em| w::rollback_bios_identity(em, o))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_set_bios_hle(on: c_int) {
    with_em(|em| w::rollback_set_bios_hle(em, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn core_id(outRaw: *mut c_void) {
    w::core_id(out_u32::<2>(outRaw))
}

#[unsafe(no_mangle)]
pub extern "C" fn rollback_transfers() -> c_int {
    with_em(|em| w::rollback_transfers(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn load_cheats(text: *const c_char) -> *const c_char {
    let t = str_in(text);
    with_em(|em| w::load_cheats(em, &t) as *const c_char)
}

#[unsafe(no_mangle)]
pub extern "C" fn initFromEmscripten(rom_path: *const c_char) {
    let p = str_in(rom_path);
    with_em(|em| w::init_from_emscripten(em, &p))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_init(rom_path: *const c_char, is_host: c_int, allow_crc_mismatch: c_int) -> c_int {
    let p = str_in(rom_path);
    with_em(|em| w::netlink_init(em, &p, is_host, allow_crc_mismatch))
}

#[unsafe(no_mangle)]
pub extern "C" fn gba_awaiting_link() -> c_int {
    with_em(|em| w::gba_awaiting_link(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_attach(is_host: c_int, allow_crc_mismatch: c_int) -> c_int {
    with_em(|em| w::netlink_attach(em, is_host, allow_crc_mismatch))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_exit() {
    with_em(|em| w::netlink_exit(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_feed(data: *mut c_void, len: c_int) -> c_int {
    let d = bytes_in(data, len);
    with_em(|em| w::netlink_feed(em, d))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_drain(buf: *mut c_void, cap: c_int) -> c_int {
    let b: Option<&mut [u8]> = if buf.is_null() || cap <= 0 {
        None
    } else {
        // SAFETY: JS passes `cap` bytes of scratch it allocated in this
        // module's memory, written here and read back after the call.
        Some(unsafe { core::slice::from_raw_parts_mut(buf as *mut u8, cap as usize) })
    };
    with_em(|em| w::netlink_drain(em, b))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_tick() -> c_int {
    with_em(|em| w::netlink_tick(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_stalled() -> c_int {
    with_em(|em| w::netlink_stalled(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_peer_done() -> c_int {
    with_em(|em| w::netlink_peer_done(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_crc_mismatch() -> c_int {
    with_em(|em| w::netlink_crc_mismatch(em))
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_error_msg() -> *const c_char {
    with_em(|em| w::netlink_error_msg(em) as *const c_char)
}

#[unsafe(no_mangle)]
pub extern "C" fn netlink_debug() -> *const c_char {
    with_em(|em| w::netlink_debug(em) as *const c_char)
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_ew16(offset: c_int) -> c_int {
    with_em(|em| w::wasm_ew16(em, offset))
}
