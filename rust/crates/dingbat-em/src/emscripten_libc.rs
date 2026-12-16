//! libc pieces emscripten's libc answers with JS imports the glue
//! (web/em.js, web/nds/nds.js) does not have, for both web modules
//! (dingbat-em-nds includes this file by path).
#![cfg(target_os = "emscripten")]

use core::ffi::{c_char, c_int, c_void};

// std links `getentropy` (HashMap seeds, -> random_get) and `getcwd` (the
// panic hook's path printing, -> __syscall_getcwd). These definitions win
// over libc's at link time, so the module asks JS for nothing new. The
// core's maps need no secret seed, and no JS ever leaves emscripten's cwd
// "/".

#[unsafe(no_mangle)]
pub extern "C" fn getentropy(buf: *mut c_void, len: usize) -> c_int {
    if buf.is_null() || len > 256 {
        return -1;
    }
    // SAFETY: the caller (std) passes `len` writable bytes.
    unsafe { core::ptr::write_bytes(buf as *mut u8, 0x5A, len) };
    0
}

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

unsafe extern "C" {
    fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
}

/// The local zone offset as calendar.rs's `local_zone_offset` returns it:
/// the local civil time of `unix` read back as if UTC, minus `unix`.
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
    use dingbat_core::common::calendar::days_from_civil;
    let adj = days_from_civil(tm.tm_year as i64 + 1900, tm.tm_mon as i64 + 1, tm.tm_mday as i64) * 86400
        + tm.tm_hour as i64 * 3600
        + tm.tm_min as i64 * 60
        + tm.tm_sec as i64;
    // the offset is a 32-bit int here, and wraps as one
    -(((unix - adj) as i32) as i64)
}
