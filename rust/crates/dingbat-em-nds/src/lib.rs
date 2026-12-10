//! The web app's DS core (`web/nds/nds.js` + `nds.wasm`, MODULARIZE'd as
//! `createNdsCore`): the C exports of `src/dingbat_nds_wasm.nim`, same names
//! and C signatures, built for wasm32-unknown-emscripten and linked by emcc
//! (`rust/web-em/build.sh`).
//!
//! This file is the boundary only: raw pointers from JS become slices here
//! and every export hands its work to the safe port in `dingbat_nds_wasm.rs`.
#![allow(non_snake_case, clippy::missing_safety_doc)]

pub mod dingbat_nds_wasm;

use core::ffi::{c_char, c_int, c_uint, c_void};
use dingbat_nds_wasm as w;
use dingbat_nds_wasm::with_ds;

/// `p[0..len]` as bytes; empty for nil or len <= 0 (Nim's `copy_in`).
fn bytes_in<'a>(p: *const c_void, len: c_int) -> &'a [u8] {
    if p.is_null() || len <= 0 {
        return &[];
    }
    // SAFETY: JS passes a pointer into this module's memory to `len` bytes it
    // has written, alive until the export returns.
    unsafe { core::slice::from_raw_parts(p as *const u8, len as usize) }
}

fn opt_bytes<'a>(p: *const c_void, len: c_int) -> Option<&'a [u8]> {
    let b = bytes_in(p, len);
    if b.is_empty() { None } else { Some(b) }
}

#[inline]
fn ptr_out(p: *const c_void) -> *mut c_void {
    p as *mut c_void
}

// PORT: as in dingbat-em: std links `getentropy` and `getcwd`, which
// emscripten's libc answers with JS imports the Nim build lacks. These win
// at link time; no secret seed is needed and the cwd is emscripten's "/".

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
/// Nim std/times' local offset (see dingbat-em's lib.rs).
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
    -(((unix - adj) as i32) as i64)
}

#[cfg(target_os = "emscripten")]
#[unsafe(no_mangle)]
pub extern "C" fn main(_argc: c_int, _argv: *mut *mut c_char) -> c_int {
    // PORT: the core asks its host for the local time zone (the DS RTC).
    dingbat_core::gba::rtc_calendar::set_local_zone_offset_hook(Some(host_local_zone_offset));
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rom_alloc(len: c_int) -> *mut c_void {
    with_ds(|ds| w::nds_rom_alloc(ds, len))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_boot(
    b9: *mut c_void,
    b9_len: c_int,
    b7: *mut c_void,
    b7_len: c_int,
    fw: *mut c_void,
    fw_len: c_int,
    save: *mut c_void,
    save_len: c_int,
) -> c_int {
    let (b9, b7, fw, save) =
        (bytes_in(b9, b9_len), bytes_in(b7, b7_len), bytes_in(fw, fw_len), bytes_in(save, save_len));
    with_ds(|ds| w::nds_boot(ds, b9, b7, fw, save))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_reboot(save: *mut c_void, save_len: c_int) -> c_int {
    let save = bytes_in(save, save_len);
    with_ds(|ds| w::nds_reboot(ds, save))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_unload() {
    with_ds(|ds| w::nds_unload(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_load(
    rom: *mut c_void,
    rom_len: c_int,
    b9: *mut c_void,
    b9_len: c_int,
    b7: *mut c_void,
    b7_len: c_int,
    fw: *mut c_void,
    fw_len: c_int,
) -> c_int {
    let (rom, b9, b7, fw) = (bytes_in(rom, rom_len), bytes_in(b9, b9_len), bytes_in(b7, b7_len), bytes_in(fw, fw_len));
    with_ds(|ds| w::nds_load(ds, rom, b9, b7, fw))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_run_frame() {
    with_ds(|ds| w::nds_run_frame(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_frame_count() -> c_int {
    with_ds(|ds| w::nds_frame_count(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_powered_off() -> c_int {
    with_ds(|ds| w::nds_powered_off(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_fb555_top() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_fb555_top(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_fb555_bottom() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_fb555_bottom(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_set_hd(k: c_int) {
    with_ds(|ds| w::nds_set_hd(ds, k))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_hd_scale() -> c_int {
    with_ds(|ds| w::nds_hd_scale(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_hd_fb555_top() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_hd_fb555_top(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_hd_fb555_bottom() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_hd_fb555_bottom(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_set_gpu(on: c_int) {
    with_ds(|ds| w::nds_set_gpu(ds, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_set_gpu_skip(on: c_int) {
    with_ds(|ds| w::nds_set_gpu_skip(ds, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_set_gpu_handback(on: c_int) {
    with_ds(|ds| w::nds_set_gpu_handback(ds, on))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_frame_cpu() -> c_int {
    with_ds(|ds| w::nds_gpu_frame_cpu(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_frames() -> c_int {
    with_ds(|ds| w::nds_gpu_frames(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_scene() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_gpu_scene(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_scene_len() -> c_int {
    with_ds(|ds| w::nds_gpu_scene_len(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_late_count() -> c_int {
    with_ds(|ds| w::nds_gpu_late_count(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_late(i: c_int) -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_gpu_late(ds, i)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_late_len(i: c_int) -> c_int {
    with_ds(|ds| w::nds_gpu_late_len(ds, i))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_late_line(i: c_int) -> c_int {
    with_ds(|ds| w::nds_gpu_late_line(ds, i))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_tex() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_gpu_tex(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_pal() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_gpu_pal(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_plane() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_gpu_plane(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_plane2() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_gpu_plane2(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_epoch() -> c_uint {
    w::nds_gpu_epoch()
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_rows(second: c_int) -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_gpu_rows(ds, second)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_lines() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_gpu_lines(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_fb_top() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_fb_top(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_fb_bottom() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_fb_bottom(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_set_button(id: c_int, pressed: c_int) {
    with_ds(|ds| w::nds_set_button(ds, id, pressed))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_set_touch(x: c_int, y: c_int, down: c_int) {
    with_ds(|ds| w::nds_set_touch(ds, x, y, down))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_set_lid(closed: c_int) {
    with_ds(|ds| w::nds_set_lid(ds, closed))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_push_mic(samples: *mut i16, n: c_int, rate: c_int) {
    if samples.is_null() || n <= 0 {
        return;
    }
    // SAFETY: JS passes `n` int16 samples it wrote into this module's memory
    // (2-aligned: malloc'd), alive until the export returns.
    let s = unsafe { core::slice::from_raw_parts(samples as *const i16, n as usize) };
    with_ds(|ds| w::nds_push_mic(ds, s, rate))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_audio_frames() -> c_int {
    with_ds(|ds| w::nds_audio_frames(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_audio_ptr() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_audio_ptr(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_audio_clear() {
    with_ds(|ds| w::nds_audio_clear(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_insert_slot2(
    kind: c_int,
    rom: *mut c_void,
    rom_len: c_int,
    save: *mut c_void,
    save_len: c_int,
) -> c_int {
    let (rom, save) = (bytes_in(rom, rom_len), bytes_in(save, save_len));
    with_ds(|ds| w::nds_insert_slot2(ds, kind, rom, save))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_slot2_save_len() -> c_int {
    with_ds(|ds| w::nds_slot2_save_len(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_slot2_save_ptr() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_slot2_save_ptr(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_slot2_save_dirty() -> c_int {
    with_ds(|ds| w::nds_slot2_save_dirty(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rumble() -> c_int {
    with_ds(|ds| w::nds_rumble(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_save_size() -> c_int {
    with_ds(|ds| w::nds_save_size(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_save_ptr() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_save_ptr(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_save_dirty() -> c_int {
    with_ds(|ds| w::nds_save_dirty(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_save_clean() {
    with_ds(|ds| w::nds_save_clean(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_firmware_len() -> c_int {
    with_ds(|ds| w::nds_firmware_len(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_firmware_ptr() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_firmware_ptr(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_firmware_dirty() -> c_int {
    with_ds(|ds| w::nds_firmware_dirty(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_firmware_clean() {
    with_ds(|ds| w::nds_firmware_clean(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_synth_firmware() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_synth_firmware(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_status() -> *const c_char {
    with_ds(|ds| w::nds_status(ds) as *const c_char)
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_state_size(thumbnail: c_int) -> c_int {
    with_ds(|ds| w::nds_state_size(ds, thumbnail))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_state_plain_size() -> c_int {
    with_ds(|ds| w::nds_state_plain_size(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_state_data() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_state_data(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_gpu_current() -> c_int {
    with_ds(|ds| w::nds_gpu_current(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_put_screens(top: *mut c_void, bottom: *mut c_void) {
    let (t, b) = (opt_bytes(top, 256 * 192 * 2), opt_bytes(bottom, 256 * 192 * 2));
    with_ds(|ds| w::nds_put_screens(ds, t, b))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_state_load_keep(data: *mut c_void, len: c_int, keep_rewind: c_int) -> c_int {
    let d = opt_bytes(data, len);
    with_ds(|ds| w::nds_state_load_keep(ds, d, keep_rewind))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_state_load(data: *mut c_void, len: c_int) -> c_int {
    let d = opt_bytes(data, len);
    with_ds(|ds| w::nds_state_load(ds, d))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_state_error_kind() -> c_int {
    w::nds_state_error_kind()
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_state_error() -> *const c_char {
    with_ds(|ds| w::nds_state_error(ds) as *const c_char)
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_load_cheats(text: *mut c_void, len: c_int) -> *const c_char {
    // Nim copies `len` bytes into a string as is; invalid UTF-8 is replaced.
    let t = String::from_utf8_lossy(bytes_in(text, len)).into_owned();
    with_ds(|ds| w::nds_load_cheats(ds, &t) as *const c_char)
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_enable(on: c_int, cap_bytes: c_int) {
    with_ds(|ds| w::nds_rewind_enable(ds, on, cap_bytes))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_pop() -> c_int {
    with_ds(|ds| w::nds_rewind_pop(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_depth() -> c_int {
    with_ds(|ds| w::nds_rewind_depth(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_bytes() -> c_int {
    with_ds(|ds| w::nds_rewind_bytes(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_scrub_generate(max_samples: c_int) -> c_int {
    with_ds(|ds| w::nds_rewind_scrub_generate(ds, max_samples))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_scrub_thumb_w() -> c_int {
    w::nds_rewind_scrub_thumb_w()
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_scrub_thumb_h() -> c_int {
    w::nds_rewind_scrub_thumb_h()
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_scrub_thumbs_ptr() -> *mut c_void {
    with_ds(|ds| ptr_out(w::nds_rewind_scrub_thumbs_ptr(ds)))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_scrub_release() {
    with_ds(|ds| w::nds_rewind_scrub_release(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_scrub_seconds_ago(sample: c_int) -> c_int {
    with_ds(|ds| w::nds_rewind_scrub_seconds_ago(ds, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_scrub_state_size(sample: c_int) -> c_int {
    with_ds(|ds| w::nds_rewind_scrub_state_size(ds, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_scrub_save_differs(sample: c_int) -> c_int {
    with_ds(|ds| w::nds_rewind_scrub_save_differs(ds, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_rewind_commit(sample: c_int) -> c_int {
    with_ds(|ds| w::nds_rewind_commit(ds, sample))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_runahead(n: c_int) -> c_int {
    with_ds(|ds| w::nds_runahead(ds, n))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_payload_take() -> c_int {
    with_ds(|ds| w::nds_payload_take(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_payload_restore() -> c_int {
    with_ds(|ds| w::nds_payload_restore(ds))
}

#[unsafe(no_mangle)]
pub extern "C" fn nds_payload_restore_checked() -> c_int {
    with_ds(|ds| w::nds_payload_restore_checked(ds))
}
