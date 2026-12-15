//! The C boundary: every symbol of `ios/include/dingbat.h` (and the audio
//! ring's calls the C file exported). Each reads its C arguments and calls
//! the safe function of the same name in `api.rs` / `audio.rs`; the
//! pointers it returns point into the API state and stay valid until the
//! call that replaces them, as the header says. Each body runs under
//! `api::exported` (the audio ring's under `api::exported_audio`): a panic
//! returns the export's `Unwound` value, or the one its line names.

use crate::api::{self, exported, exported_any, exported_audio, with_state};
use crate::audio;
use core::ffi::{CStr, c_char, c_long, c_void};
use std::cell::RefCell;
use std::ffi::CString;

/// A C string argument; None for NULL.
///
/// # Safety
/// `p` is NULL or a NUL-terminated string that outlives the call.
unsafe fn str_in(p: *const c_char) -> Option<String> {
    if p.is_null() {
        None
    } else {
        // SAFETY: the caller's contract above.
        Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }
}

/// `len` elements at `p`; None for NULL, empty for len <= 0.
///
/// # Safety
/// `p` is NULL or points to `len` readable `T`s that outlive the call.
unsafe fn slice_in<'a, T>(p: *const T, len: i32) -> Option<&'a [T]> {
    if p.is_null() {
        None
    } else if len <= 0 {
        Some(&[])
    } else {
        // SAFETY: the caller's contract above.
        Some(unsafe { core::slice::from_raw_parts(p, len as usize) })
    }
}

thread_local! {
    // The returned strings: one per export, valid until its next call.
    static CSTRS: RefCell<[CString; 4]> = RefCell::new(Default::default());
}

/// Nim's `cstring(s)`: the text up to a NUL, kept for the caller.
fn cstr_out(slot: usize, s: String) -> *const c_char {
    let mut b = s.into_bytes();
    if let Some(i) = b.iter().position(|&c| c == 0) {
        b.truncate(i);
    }
    CSTRS.with_borrow_mut(|c| {
        c[slot] = CString::new(b).unwrap_or_default();
        c[slot].as_ptr()
    })
}

// <time.h>'s struct tm as Darwin (and glibc) lay it out.
#[cfg(unix)]
#[repr(C)]
struct Tm {
    tm_sec: core::ffi::c_int,
    tm_min: core::ffi::c_int,
    tm_hour: core::ffi::c_int,
    tm_mday: core::ffi::c_int,
    tm_mon: core::ffi::c_int,
    tm_year: core::ffi::c_int,
    tm_wday: core::ffi::c_int,
    tm_yday: core::ffi::c_int,
    tm_isdst: core::ffi::c_int,
    tm_gmtoff: core::ffi::c_long,
    tm_zone: *const c_char,
}

#[cfg(unix)]
unsafe extern "C" {
    fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
}

/// Nim std/times' local offset, as rtc_calendar's `local_zone_offset`
/// returns it: the local civil time of `unix` read back as if UTC, minus
/// `unix` (what `-local(fromUnix(unix)).utcOffset` computes); 0 if
/// localtime fails, as std/times.
#[cfg(unix)]
fn host_local_zone_offset(unix: i64) -> i64 {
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
    // SAFETY: both pointers name live locals of the right C types; time_t is 64-bit here.
    if unsafe { localtime_r(&unix, &mut tm) }.is_null() {
        return 0;
    }
    use dingbat_core::gba::rtc_calendar::days_from_civil;
    let adj = days_from_civil(tm.tm_year as i64 + 1900, tm.tm_mon as i64 + 1, tm.tm_mday as i64) * 86400
        + tm.tm_hour as i64 * 3600
        + tm.tm_min as i64 * 60
        + tm.tm_sec as i64;
    adj - unix
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_init() {
    exported((), || {
        dingbat_applepack::install();
        // PORT: the core asks its host for the local time zone (Nim's RTCs ask
        // std/times, i.e. this localtime call). Installed on the API's thread.
        #[cfg(unix)]
        dingbat_core::gba::rtc_calendar::set_local_zone_offset_hook(Some(host_local_zone_offset));
        with_state(|st| {
            st.perf_cores = host_perf_cores();
            api::dingbat_init(st)
        })
    })
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn sysctlbyname(
        name: *const c_char,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *mut c_void,
        newlen: usize,
    ) -> core::ffi::c_int;
}

/// The performance cores (an iPhone's two, an M-series iPad's four or more);
/// 0 when the host does not say.
pub fn host_perf_cores() -> isize {
    #[cfg(target_vendor = "apple")]
    {
        let mut n: i32 = 0;
        let mut len = core::mem::size_of::<i32>();
        // SAFETY: a NUL-terminated name, and an i32 out-buffer whose size is in `len`.
        let r = unsafe {
            sysctlbyname(c"hw.perflevel0.physicalcpu".as_ptr(), (&raw mut n).cast(), &mut len, core::ptr::null_mut(), 0)
        };
        if r == 0 && len == core::mem::size_of::<i32>() && n > 0 {
            return n as isize;
        }
    }
    0
}

/// What an export returns when a panic cut it short: "nothing" (no
/// picture, no count, false).
trait Unwound {
    fn unwound() -> Self;
}

impl Unwound for () {
    fn unwound() {}
}

impl Unwound for i32 {
    fn unwound() -> i32 {
        0
    }
}

impl Unwound for u32 {
    fn unwound() -> u32 {
        0
    }
}

impl<T> Unwound for *const T {
    fn unwound() -> *const T {
        core::ptr::null()
    }
}

impl<T> Unwound for *mut T {
    fn unwound() -> *mut T {
        core::ptr::null_mut()
    }
}

// `name(args) -> type = value;`: `value` after a panic instead of Unwound's.
macro_rules! export {
    (@unwound) => { Unwound::unwound() };
    (@unwound $fb:expr) => { $fb };
    ($($name:ident($($a:ident: $t:ty),*) $(-> $r:ty $(= $fb:expr)?)?;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name($($a: $t),*) $(-> $r)? {
            exported(export!(@unwound $($($fb)?)?), || with_state(|st| api::$name(st $(, $a)*)))
        }
    )*};
}

export! {
    dingbat_unload(flush: i32);
    dingbat_reset() -> i32 = -2;
    dingbat_loaded() -> i32;
    dingbat_is_gb() -> i32;
    dingbat_is_cgb() -> i32;
    dingbat_is_nds() -> i32;
    dingbat_set_gba_bios_mode(mode: i32);
    dingbat_set_gba_run_bios(on: i32);
    dingbat_set_gb_model(model: i32);
    dingbat_set_sgb(on: i32);
    dingbat_run_frame();
    dingbat_run_frame_ahead(n: i32);
    dingbat_game_fb() -> *const u16;
    dingbat_framebuffer() -> *const u16;
    dingbat_framebuffer_rgba() -> *const u32;
    dingbat_color_lut() -> *const u32;
    dingbat_nds_top_rgba() -> *const u32;
    dingbat_nds_set_hd(k: i32);
    dingbat_nds_set_raster_threads(n: i32);
    dingbat_nds_raster_threads() -> i32 = 1;
    dingbat_nds_hd_scale() -> i32;
    dingbat_nds_hd_fb() -> *const u16;
    dingbat_nds_hd_fb_width() -> i32;
    dingbat_nds_hd_fb_height() -> i32;
    dingbat_nds_set_gpu(on: i32);
    dingbat_nds_set_gpu_skip(on: i32);
    dingbat_nds_set_gpu_handback(on: i32);
    dingbat_nds_gpu_frames() -> i32;
    dingbat_nds_gpu_frame_cpu() -> i32;
    dingbat_nds_gpu_scene() -> *const u32;
    dingbat_nds_gpu_scene_len() -> i32;
    dingbat_nds_gpu_late_count() -> i32;
    dingbat_nds_gpu_late(i: i32) -> *const u32;
    dingbat_nds_gpu_late_len(i: i32) -> i32;
    dingbat_nds_gpu_late_line(i: i32) -> i32;
    dingbat_nds_gpu_tex() -> *const u8;
    dingbat_nds_gpu_pal() -> *const u8;
    dingbat_nds_gpu_plane(second: i32) -> *const u32;
    dingbat_nds_gpu_epoch() -> u32;
    dingbat_nds_gpu_rows(second: i32) -> *const u32;
    dingbat_nds_gpu_lines() -> *const u32;
    dingbat_nds_gpu_current() -> i32;
    dingbat_nds_frame_count() -> i32;
    dingbat_fb_width() -> i32;
    dingbat_fb_height() -> i32;
    dingbat_glow_sample(gw: i32, gh: i32, remap: i32, p0: u32, p1: u32, p2: u32, p3: u32) -> *const u32;
    dingbat_out_width() -> i32;
    dingbat_out_height() -> i32;
    dingbat_frame_static() -> i32;
    dingbat_panel_gbc() -> i32;
    dingbat_set_color_correction(on: i32);
    dingbat_set_lcd_response(on: i32);
    dingbat_set_sgb_border(on: i32);
    dingbat_sgb_active() -> i32;
    dingbat_sgb_border() -> i32;
    dingbat_sgb_border_ptr() -> *const u16;
    dingbat_sgb_border_gen() -> i32;
    dingbat_sgb_backdrop() -> i32;
    dingbat_set_input(input_id: i32, pressed: i32);
    dingbat_is_stopped() -> i32;
    dingbat_rumble() -> i32;
    dingbat_nds_touch(x: i32, y: i32, down: i32);
    dingbat_nds_set_lid(closed: i32);
    dingbat_nds_powered_off() -> i32;
    dingbat_set_tilt(x: f64, y: f64);
    dingbat_cart_has_tilt() -> i32;
    dingbat_cart_has_camera() -> i32;
    dingbat_camera_attach() -> i32;
    dingbat_camera_frame() -> *mut u8;
    dingbat_printer_poll() -> i32;
    dingbat_printer_take() -> i32;
    dingbat_printer_take_ptr() -> *const u8;
    dingbat_flush_save();
    dingbat_flush_save_queued();
    dingbat_set_volume(volume: i32, mute: i32);
    dingbat_set_channel_mutes(bits: i32);
    dingbat_set_fast_forward(enabled: i32);
    dingbat_set_turbo(on: i32);
    dingbat_set_slowmo(on: i32);
    dingbat_set_pitch_correct_ff(on: i32);
    dingbat_set_mp2k_hle(on: i32);
    dingbat_set_fifo_interp(on: i32);
    dingbat_mp2k_available() -> i32;
    dingbat_hle_audio_active() -> i32;
    dingbat_audio_ahead() -> i32;
    dingbat_state_size() -> i32;
    dingbat_state_open() -> i32;
    dingbat_state_error_kind() -> i32;
    dingbat_set_rewind(on: i32, cap_bytes: i32);
    dingbat_rewind_pop() -> i32;
    dingbat_rewind_scrub_generate(max_samples: i32) -> i32;
    dingbat_rewind_scrub_thumb_w() -> i32;
    dingbat_rewind_scrub_thumb_h() -> i32;
    dingbat_rewind_scrub_release();
    dingbat_rewind_scrub_seconds_ago(sample: i32) -> i32;
    dingbat_rewind_scrub_save_differs(sample: i32) -> i32;
    dingbat_rewind_scrub_state_size(sample: i32) -> i32;
    dingbat_rewind_commit(sample: i32) -> i32;
    dingbat_set_clip_cap(bytes: i32);
    dingbat_clip_history_frames() -> i32;
    dingbat_clip_scrub_generate(max_samples: i32) -> i32;
    dingbat_clip_scrub_thumb_w() -> i32;
    dingbat_clip_scrub_thumb_h() -> i32;
    dingbat_clip_scrub_release();
    dingbat_clip_scrub_frames_ago(sample: i32) -> i32;
    dingbat_clip_begin(start_ago: i32, end_ago: i32) -> i32;
    dingbat_clip_tick() -> i32 = -1;
    dingbat_clip_abort();
    dingbat_fault() -> i32 = 1;
    dingbat_fault_frame() -> i32 = -1;
    dingbat_fault_count() -> i32;
    dingbat_fault_same() -> i32;
    dingbat_fault_history() -> i32;
    dingbat_fault_go_back(seconds: i32) -> i32 = -1;
    dingbat_fault_report_size(seconds: i32) -> i32 = -1;
    dingbat_fault_report_power_on() -> i32;
    dingbat_fault_report_from() -> i32;
    dingbat_fault_report_input_count() -> i32;
    dingbat_fault_report_runs_size() -> i32;
    dingbat_debug_fault_after(frames: i32);
    dingbat_rollback_tick(local_bits: i32) -> i32 = -1;
    dingbat_rollback_feed(frame: i32, bits: i32);
    dingbat_rollback_active() -> i32;
    dingbat_rollback_transfers() -> i32;
    dingbat_rollback_exit();
    dingbat_rollback_exit_to_single() -> i32;
    dingbat_rollback_head() -> i32;
    dingbat_rollback_confirmed() -> i32;
    dingbat_rollback_dump_size(player: i32) -> i32;
    dingbat_rollback_dump_packed(player: i32) -> i32;
    dingbat_rollback_set_bios_hle(on: i32);
    dingbat_link_tick();
    dingbat_link_fb(player: i32) -> *const u16;
    dingbat_link_rgba(player: i32) -> *const u32;
    dingbat_link_mono(player: i32) -> i32;
    dingbat_link_input(player: i32, input_id: i32, pressed: i32);
    dingbat_link_active() -> i32;
    dingbat_link_flush_saves();
    dingbat_link_exit();
}

// --- Any thread's: no API state ---

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_writer_drain() {
    exported_any((), crate::writer::drain)
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_state_seal_bound(len: c_long) -> c_long {
    exported_any(0, || api::dingbat_state_seal_bound(len as isize) as c_long)
}

/// The sealed state's length; copied to `out` only when it fits in `cap`
/// (else call again with that much room). 0: `image` is not an open state.
#[unsafe(no_mangle)]
pub extern "C" fn dingbat_state_seal(image: *const c_void, len: c_long, out: *mut c_void, cap: c_long) -> c_long {
    exported_any(0, || {
        let Ok(len) = i32::try_from(len) else { return 0 };
        // SAFETY: the header's contract: `image` holds `len` readable bytes.
        let Some(image) = (unsafe { slice_in(image.cast::<u8>(), len) }) else { return 0 };
        let sealed = api::dingbat_state_seal(image);
        let n = sealed.len() as c_long;
        if n > 0 && n <= cap && !out.is_null() {
            // SAFETY: `out` has `cap` writable bytes (the header's contract), n of
            // them written; a fresh Vec cannot overlap the caller's buffer.
            unsafe { core::ptr::copy_nonoverlapping(sealed.as_ptr(), out.cast::<u8>(), sealed.len()) };
        }
        n
    })
}

// --- The ones returning `const void *` ---

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_state_data() -> *const c_void {
    exported(core::ptr::null(), || with_state(api::dingbat_state_data).cast())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_rewind_scrub_thumbs() -> *const c_void {
    exported(core::ptr::null(), || with_state(api::dingbat_rewind_scrub_thumbs).cast())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_clip_scrub_thumbs() -> *const c_void {
    exported(core::ptr::null(), || with_state(api::dingbat_clip_scrub_thumbs).cast())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_fault_report_runs() -> *const c_void {
    exported(core::ptr::null(), || with_state(api::dingbat_fault_report_runs).cast())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_rollback_dump_data() -> *const c_void {
    exported(core::ptr::null(), || with_state(api::dingbat_rollback_dump_data).cast())
}

// --- Strings out ---

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_state_error() -> *const c_char {
    exported(c"".as_ptr(), || cstr_out(0, with_state(api::dingbat_state_error)))
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_fault_message() -> *const c_char {
    exported(c"".as_ptr(), || cstr_out(1, with_state(api::dingbat_fault_message)))
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_fault_report_checks() -> *const c_char {
    exported(c"".as_ptr(), || cstr_out(2, with_state(api::dingbat_fault_report_checks)))
}

/// # Safety
/// `text` is NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_load_cheats(text: *const c_char) -> *const c_char {
    exported(c"".as_ptr(), || {
        // SAFETY: the caller's contract above.
        let text = unsafe { str_in(text) }.unwrap_or_default();
        cstr_out(3, with_state(|st| api::dingbat_load_cheats(st, &text)))
    })
}

// --- Pointers in ---

/// # Safety
/// Each path is NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_load_rom(rom_path: *const c_char, bios_path: *const c_char) -> i32 {
    exported(-2, || {
        // SAFETY: the caller's contract above.
        let (rom, bios) = unsafe { (str_in(rom_path), str_in(bios_path)) };
        with_state(|st| api::dingbat_load_rom(st, &rom.unwrap_or_default(), bios.as_deref()))
    })
}

/// # Safety
/// `data` is NULL or `len` readable bytes; each path NULL or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_load_rom_bytes(
    data: *const c_void,
    len: i32,
    persist_path: *const c_char,
    bios_path: *const c_char,
) -> i32 {
    exported(-2, || {
        // SAFETY: the caller's contract above.
        let (data, persist, bios) =
            unsafe { (slice_in(data.cast::<u8>(), len), str_in(persist_path), str_in(bios_path)) };
        with_state(|st| api::dingbat_load_rom_bytes(st, data, persist.as_deref(), bios.as_deref()))
    })
}

/// # Safety
/// Each path is NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_set_nds_bios(bios9: *const c_char, bios7: *const c_char, firmware: *const c_char) {
    exported((), || {
        // SAFETY: the caller's contract above.
        let (b9, b7, fw) = unsafe { (str_in(bios9), str_in(bios7), str_in(firmware)) };
        with_state(|st| api::dingbat_set_nds_bios(st, b9.as_deref(), b7.as_deref(), fw.as_deref()))
    })
}

/// # Safety
/// `path` is NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_set_nds_flash_path(path: *const c_char) {
    exported((), || {
        // SAFETY: the caller's contract above.
        let path = unsafe { str_in(path) };
        with_state(|st| api::dingbat_set_nds_flash_path(st, path.as_deref()))
    })
}

/// # Safety
/// `top` and `bottom` are NULL or 256 x 192 readable `uint16_t`s each.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_nds_put_screens(top: *const u16, bottom: *const u16) {
    exported((), || {
        const N: i32 = (api::NDS_W * api::NDS_SCREEN_H) as i32;
        // SAFETY: the caller's contract above.
        let (top, bottom) = unsafe { (slice_in(top, N), slice_in(bottom, N)) };
        with_state(|st| api::dingbat_nds_put_screens(st, top, bottom))
    })
}

/// # Safety
/// `samples` is NULL or `n` readable `int16_t`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_nds_push_mic(samples: *const i16, n: i32, rate: i32) {
    exported((), || {
        // SAFETY: the caller's contract above.
        let samples = unsafe { slice_in(samples, n) };
        with_state(|st| api::dingbat_nds_push_mic(st, samples, rate))
    })
}

/// # Safety
/// `data` is NULL or `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_load_state(data: *const c_void, len: i32, keep_rewind: i32) -> i32 {
    exported(0, || {
        // SAFETY: the caller's contract above.
        let data = unsafe { slice_in(data.cast::<u8>(), len) };
        with_state(|st| api::dingbat_load_state(st, data, keep_rewind))
    })
}

/// # Safety
/// Each ROM path is NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_rollback_init(
    rom0: *const c_char,
    rom1: *const c_char,
    local_player: i32,
    epoch: f64,
) -> i32 {
    exported(0, || {
        // SAFETY: the caller's contract above.
        let (r0, r1) = unsafe { (str_in(rom0), str_in(rom1)) };
        with_state(|st| api::dingbat_rollback_init(st, r0.as_deref(), r1.as_deref(), local_player, epoch))
    })
}

/// # Safety
/// `data` is NULL or `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_rollback_load_state(player: i32, data: *const c_void, len: i32) -> i32 {
    exported(0, || {
        // SAFETY: the caller's contract above.
        let data = unsafe { slice_in(data.cast::<u8>(), len) };
        with_state(|st| api::dingbat_rollback_load_state(st, player, data))
    })
}

/// # Safety
/// `outp` is NULL or 3 writable `uint32_t`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_rollback_sync_poll(outp: *mut u32) -> i32 {
    exported(0, || {
        if outp.is_null() {
            return 0;
        }
        let Some(v) = with_state(api::dingbat_rollback_sync_poll) else { return 0 };
        // SAFETY: the caller's contract above; `outp` is not NULL.
        unsafe { core::slice::from_raw_parts_mut(outp, 3) }.copy_from_slice(&v);
        1
    })
}

/// # Safety
/// `outp` is 2 writable `uint32_t`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_rollback_bios_identity(outp: *mut u32) {
    exported((), || {
        let v = with_state(api::dingbat_rollback_bios_identity);
        // SAFETY: the caller's contract above.
        unsafe { core::slice::from_raw_parts_mut(outp, 2) }.copy_from_slice(&v);
    })
}

/// # Safety
/// `outp` is 2 writable `uint32_t`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_core_id(outp: *mut u32) {
    exported((), || {
        let v = with_state(api::dingbat_core_id);
        // SAFETY: the caller's contract above.
        unsafe { core::slice::from_raw_parts_mut(outp, 2) }.copy_from_slice(&v);
    })
}

/// # Safety
/// Each ROM path is NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_link_init(rom0: *const c_char, rom1: *const c_char) -> i32 {
    exported(0, || {
        // SAFETY: the caller's contract above.
        let (r0, r1) = unsafe { (str_in(rom0), str_in(rom1)) };
        with_state(|st| api::dingbat_link_init(st, r0.as_deref(), r1.as_deref()))
    })
}

// --- The audio ring (src/dingbat_ios_audio.c's exports) ---

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_open(format: i32, freq: i32, play: i32) {
    exported_audio((), || audio::dingbat_audio_open(format, freq, play))
}

/// # Safety
/// `data` is NULL or `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_audio_put(data: *const c_void, len: u32) {
    exported_audio((), || {
        if data.is_null() || len == 0 {
            return;
        }
        // SAFETY: the caller's contract above; `data` is not NULL.
        let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), len as usize) };
        audio::dingbat_audio_put(audio::Samples::Bytes(bytes))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_queued() -> u32 {
    exported_audio(0, || audio::dingbat_audio_queued())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_clear() {
    exported_audio((), || audio::dingbat_audio_clear())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_wait(ms: u32) {
    exported_audio((), || audio::dingbat_audio_wait(ms))
}

/// # Safety
/// `dst` is NULL or `2 * max_frames` writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_audio_read(dst: *mut f32, max_frames: i32) -> i32 {
    exported_audio(0, || {
        if dst.is_null() || max_frames <= 0 {
            return 0;
        }
        // SAFETY: the caller's contract above; `dst` is not NULL.
        let dst = unsafe { core::slice::from_raw_parts_mut(dst, 2 * max_frames as usize) };
        audio::dingbat_audio_read(dst, max_frames)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_set_target(frames: i32) {
    exported_audio((), || audio::dingbat_audio_set_target(frames))
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_set_free(on: i32) {
    exported_audio((), || audio::dingbat_audio_set_free(on))
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_underruns() -> i32 {
    exported_audio(0, || audio::dingbat_audio_underruns())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_queued_frames() -> i32 {
    exported_audio(0, || audio::dingbat_audio_queued_frames())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_sample_rate() -> i32 {
    exported_audio(0, || audio::dingbat_audio_sample_rate())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_set_stretch(on: i32) {
    exported_audio((), || audio::dingbat_audio_set_stretch(on))
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_set_mode(mode: i32) {
    exported_audio((), || audio::dingbat_audio_set_mode(mode))
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_get_mode() -> i32 {
    exported_audio(0, || audio::dingbat_audio_get_mode())
}

/// # Safety
/// `dst` is NULL or `2 * max_frames` writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dingbat_audio_capture_take(dst: *mut f32, max_frames: i32) -> i32 {
    exported_audio(0, || {
        let dst = if dst.is_null() || max_frames <= 0 {
            None
        } else {
            // SAFETY: the caller's contract above; `dst` is not NULL.
            Some(unsafe { core::slice::from_raw_parts_mut(dst, 2 * max_frames as usize) })
        };
        audio::dingbat_audio_capture_take(dst, max_frames)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_captured_frames() -> i32 {
    exported_audio(0, || audio::dingbat_audio_captured_frames())
}

#[unsafe(no_mangle)]
pub extern "C" fn dingbat_audio_capture_clear() {
    exported_audio((), || audio::dingbat_audio_capture_clear())
}
