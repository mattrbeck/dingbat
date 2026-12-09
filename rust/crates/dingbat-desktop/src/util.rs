#![forbid(unsafe_code)]

use crate::sys::imgui::*;
use std::cell::Cell;

thread_local! {
    /// The menus' and windows' scale: the display's content scale where SDL
    /// sizes windows in pixels (Windows at 125% or 150%, X11 with Xft.dpi),
    /// 1 on a Mac, whose pixel density covers it. The app sets it
    /// (apply_ui_scale); ImGui's own sizes and font follow from the style.
    static UI_SCALE: Cell<f32> = const { Cell::new(1.0f32) };
}

// PORT: the Nim's module `var ui_scale*` (DESKTOP_SPLIT.md rule 2).
pub fn ui_scale() -> f32 {
    UI_SCALE.with(|c| c.get())
}

pub fn set_ui_scale(v: f32) {
    UI_SCALE.with(|c| c.set(v))
}

/// A size the UI code spells in pixels at 100%, at the current scale.
pub fn ui_px(v: f32) -> f32 {
    v * ui_scale()
}

pub fn help_marker(desc: &str) {
    igTextDisabled("(?)");
    if igIsItemHovered(0) {
        if igBeginTooltip() {
            igPushTextWrapPos(igGetFontSize() * 35.0f32);
            igTextUnformatted(desc);
            igPopTextWrapPos();
            igEndTooltip();
        }
    }
}
