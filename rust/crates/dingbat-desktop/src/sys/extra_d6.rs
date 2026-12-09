//! Bucket D6's ImGui/SDL wrappers that D1's imgui.rs/sdl.rs do not have yet
//! (rust/DESKTOP_SPLIT.md, "Who writes which sys/ file"). Re-exported from
//! both sys::imgui and sys::sdl. Grep sys/ before adding one; mark SDL ones
//! #[cfg(feature = "sdl")].
#[allow(unused_imports)]
use super::imgui::*;
#[cfg(feature = "sdl")]
#[allow(unused_imports)]
use super::sdl::*;

use super::cimgui_types::ImGuiStyle;

/// Nim's zero-initialised `var ui_base_style: ImGuiStyle` (dingbat.nim),
/// before main copies ImGui's dark style into it.
pub fn ImGuiStyle_zeroed() -> ImGuiStyle {
    // SAFETY: ImGuiStyle is a plain C struct of floats, ints, bools, enums
    // and ImVec2/ImVec4 arrays; all-zero bytes is a valid value of each, as
    // Nim's zeroed global is.
    unsafe { std::mem::zeroed() }
}

/// Nim `t.local` (std/times): the local month, day, hour and minute of a
/// Unix time, for `format("MM-dd  HH:mm")`.
#[cfg(unix)]
pub fn local_month_day_hour_min(secs: i64) -> (i32, i32, i32, i32) {
    let t: libc::time_t = secs as libc::time_t;
    // SAFETY: an all-zero `tm` is a valid out-parameter for localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to locals that outlive the call;
    // localtime_r is the thread-safe form.
    unsafe { libc::localtime_r(&t, &mut tm) };
    (tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

/// PORT: no local time zone without libc; Windows shows UTC.
#[cfg(not(unix))]
pub fn local_month_day_hour_min(secs: i64) -> (i32, i32, i32, i32) {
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
    (m as i32, d as i32, (rem / 3600) as i32, ((rem % 3600) / 60) as i32)
}
