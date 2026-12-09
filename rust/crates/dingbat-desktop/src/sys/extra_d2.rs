//! Bucket D2's ImGui/SDL wrappers that D1's imgui.rs/sdl.rs do not have yet
//! (rust/DESKTOP_SPLIT.md, "Who writes which sys/ file"). Re-exported from
//! both sys::imgui and sys::sdl. Grep sys/ before adding one; mark SDL ones
//! #[cfg(feature = "sdl")].
#[allow(unused_imports)]
use super::imgui::*;
#[cfg(feature = "sdl")]
#[allow(unused_imports)]
use super::sdl::*;

#[allow(unused_imports)]
use super::{cstr, from_cstr, CPtr};
#[allow(unused_imports)]
use std::ffi::c_void;

mod sealed {
    pub trait Sealed {}
    impl Sealed for [u8] {}
    impl Sealed for [u16] {}
    impl Sealed for [u32] {}
}

/// Pixels handed to a texture upload (the Nim's `pointer`): a slice of
/// bytes, BGR555 words or RGBA8 words. The wrappers check its byte length
/// against what C reads.
pub trait PixelSlice: sealed::Sealed {
    fn byte_len(&self) -> usize;
    fn ptr(&self) -> *const c_void;
}

impl PixelSlice for [u8] {
    fn byte_len(&self) -> usize {
        self.len()
    }
    fn ptr(&self) -> *const c_void {
        self.as_ptr() as *const c_void
    }
}

impl PixelSlice for [u16] {
    fn byte_len(&self) -> usize {
        self.len() * 2
    }
    fn ptr(&self) -> *const c_void {
        self.as_ptr() as *const c_void
    }
}

impl PixelSlice for [u32] {
    fn byte_len(&self) -> usize {
        self.len() * 4
    }
    fn ptr(&self) -> *const c_void {
        self.as_ptr() as *const c_void
    }
}

/// Nim `now()` (std/times, local time) as (year, month, day, hour, minute,
/// second), for save_screenshot's `format("yyyyMMdd-HHmmss")`.
#[cfg(unix)]
pub fn local_now_ymdhms() -> (i32, i32, i32, i32, i32, i32) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let t: libc::time_t = secs as libc::time_t;
    // SAFETY: an all-zero `tm` is a valid out-parameter for localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to locals that outlive the call;
    // localtime_r is the thread-safe form.
    unsafe { libc::localtime_r(&t, &mut tm) };
    (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// PORT: no local time zone without libc; Windows names the file in UTC.
#[cfg(not(unix))]
pub fn local_now_ymdhms() -> (i32, i32, i32, i32, i32, i32) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // civil_from_days (proleptic Gregorian)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y as i32, m as i32, d as i32, (rem / 3600) as i32, ((rem % 3600) / 60) as i32, (rem % 60) as i32)
}
