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
/// Unix time, for `format("MM-dd  HH:mm")`; UTC if the C library fails.
pub fn local_month_day_hour_min(secs: i64) -> (i32, i32, i32, i32) {
    let t = super::localtime::local_or_utc(secs);
    (t.month, t.day, t.hour, t.min)
}
