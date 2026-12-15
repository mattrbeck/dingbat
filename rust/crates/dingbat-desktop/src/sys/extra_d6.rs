//! More ImGui/SDL wrappers, re-exported from both sys::imgui and sys::sdl.
//! Grep sys/ before adding one; mark SDL ones #[cfg(feature = "sdl")].
#[allow(unused_imports)]
use super::imgui::*;
#[cfg(feature = "sdl")]
#[allow(unused_imports)]
use super::sdl::*;

use super::cimgui_types::ImGuiStyle;

/// An all-zero ImGuiStyle: the app's `ui_base_style` before main copies
/// ImGui's dark style into it.
pub fn ImGuiStyle_zeroed() -> ImGuiStyle {
    // SAFETY: ImGuiStyle is a plain C struct of floats, ints, bools, enums
    // and ImVec2/ImVec4 arrays; all-zero bytes is a valid value of each.
    unsafe { std::mem::zeroed() }
}

/// The local month, day, hour and minute of a Unix time, for `MM-dd  HH:mm`; UTC if the C library fails.
pub fn local_month_day_hour_min(secs: i64) -> (i32, i32, i32, i32) {
    let t = super::localtime::local_or_utc(secs);
    (t.month, t.day, t.hour, t.min)
}
