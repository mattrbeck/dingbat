//! Safe wrappers for the cimgui functions the Nim calls, under their C
//! names, arguments in C order (rust/DESKTOP_SPLIT.md, "The binding
//! layer"). Front-end code does `use crate::sys::imgui::*;`: that brings
//! every ImGui type and constant (cimgui_types.rs) and these wrappers; the
//! raw functions (cimgui_fns.rs) are private to `sys`.
//!
//! Owner: bucket D1 (DESKTOP_SPLIT.md). Only D1 edits this file; another
//! bucket that needs a wrapper D1 has not written yet puts it in its own
//! `extra_dN.rs` (re-exported below), after grepping sys/ for it.

pub use super::cimgui_types::*;
pub use super::CPtr;

use super::cimgui_fns as c;
use super::cstr;
use std::ptr::{null, null_mut};

// Other buckets' wrappers (extra_dN.rs), so one glob import finds them all.
pub use super::extra_d2::*;
pub use super::extra_d3::*;
pub use super::extra_d4::*;
pub use super::extra_d5::*;
pub use super::extra_d6::*;

/// Nim's `nil` for an optional `bool*`.
fn opt_bool(p: Option<&mut bool>) -> *mut bool {
    match p {
        Some(b) => b as *mut bool,
        None => null_mut(),
    }
}

// ---- context, frame ----

pub fn igCreateContext(shared_font_atlas: Option<CPtr<ImFontAtlas>>) -> Option<CPtr<ImGuiContext>> {
    // SAFETY: NULL or an atlas ImGui made; returns the new context.
    CPtr::new(unsafe { c::igCreateContext(shared_font_atlas.map_or(null_mut(), |a| a.as_ptr())) })
}

pub fn igDestroyContext(ctx: Option<CPtr<ImGuiContext>>) {
    // SAFETY: NULL (the current context) or one igCreateContext returned.
    unsafe { c::igDestroyContext(ctx.map_or(null_mut(), |p| p.as_ptr())) }
}

/// Panics without a current context, where ImGui itself would crash.
pub fn igGetIO_Nil() -> CPtr<ImGuiIO> {
    // SAFETY: plain call; the IO lives as long as the context.
    CPtr::new(unsafe { c::igGetIO_Nil() }).expect("no ImGui context")
}

pub fn igGetStyle() -> CPtr<ImGuiStyle> {
    // SAFETY: plain call; the style lives as long as the context.
    CPtr::new(unsafe { c::igGetStyle() }).expect("no ImGui context")
}

pub fn igStyleColorsDark(dst: Option<CPtr<ImGuiStyle>>) {
    // SAFETY: NULL (the current style) or a live style.
    unsafe { c::igStyleColorsDark(dst.map_or(null_mut(), |p| p.as_ptr())) }
}

pub fn igNewFrame() {
    // SAFETY: plain call on the current context.
    unsafe { c::igNewFrame() }
}

pub fn igRender() {
    // SAFETY: plain call on the current context.
    unsafe { c::igRender() }
}

pub fn igGetDrawData() -> Option<CPtr<ImDrawData>> {
    // SAFETY: plain call; the draw data lives until the next frame.
    CPtr::new(unsafe { c::igGetDrawData() })
}

pub fn ImGuiIO_AddKeyEvent(self_: CPtr<ImGuiIO>, key: ImGuiKey, down: bool) {
    // SAFETY: a live IO from igGetIO_Nil.
    unsafe { c::ImGuiIO_AddKeyEvent(self_.as_ptr(), key, down) }
}

pub fn ImFontAtlas_AddFontDefault(self_: CPtr<ImFontAtlas>, font_cfg: Option<&ImFontConfig>) -> Option<CPtr<ImFont>> {
    // SAFETY: a live atlas (io.Fonts); the config is copied by ImGui.
    CPtr::new(unsafe { c::ImFontAtlas_AddFontDefault(self_.as_ptr(), font_cfg.map_or(null(), |f| f as *const ImFontConfig)) })
}

/// `io.Fonts` as a handle (the field is a raw pointer).
pub fn io_fonts(io: CPtr<ImGuiIO>) -> CPtr<ImFontAtlas> {
    CPtr::new(io.Fonts).expect("no font atlas")
}

// ---- windows, popups ----

pub fn igBegin(name: &str, p_open: Option<&mut bool>, flags: ImGuiWindowFlags) -> bool {
    let n = cstr(name);
    // SAFETY: a NUL-terminated name and NULL or a live bool.
    unsafe { c::igBegin(n.as_ptr(), opt_bool(p_open), flags) }
}

pub fn igEnd() {
    // SAFETY: plain call.
    unsafe { c::igEnd() }
}

pub fn igIsWindowAppearing() -> bool {
    // SAFETY: plain call.
    unsafe { c::igIsWindowAppearing() }
}

pub fn igIsPopupOpen_Str(str_id: &str, flags: ImGuiPopupFlags) -> bool {
    let s = cstr(str_id);
    // SAFETY: a NUL-terminated id.
    unsafe { c::igIsPopupOpen_Str(s.as_ptr(), flags) }
}

pub fn igOpenPopup_Str(str_id: &str, popup_flags: ImGuiPopupFlags) {
    let s = cstr(str_id);
    // SAFETY: a NUL-terminated id.
    unsafe { c::igOpenPopup_Str(s.as_ptr(), popup_flags) }
}

pub fn igBeginPopupModal(name: &str, p_open: Option<&mut bool>, flags: ImGuiWindowFlags) -> bool {
    let n = cstr(name);
    // SAFETY: a NUL-terminated name and NULL or a live bool.
    unsafe { c::igBeginPopupModal(n.as_ptr(), opt_bool(p_open), flags) }
}

pub fn igEndPopup() {
    // SAFETY: plain call.
    unsafe { c::igEndPopup() }
}

pub fn igCloseCurrentPopup() {
    // SAFETY: plain call.
    unsafe { c::igCloseCurrentPopup() }
}

pub fn igGetMainViewport() -> Option<CPtr<ImGuiViewport>> {
    // SAFETY: plain call.
    CPtr::new(unsafe { c::igGetMainViewport() })
}

/// cimgui's out-pointer (`pOut`) returned, as for every ImVec2 getter.
pub fn ImGuiViewport_GetCenter(self_: CPtr<ImGuiViewport>) -> ImVec2 {
    let mut out = ImVec2 { x: 0.0, y: 0.0 };
    // SAFETY: a live viewport and a local to write.
    unsafe { c::ImGuiViewport_GetCenter(&mut out, self_.as_ptr()) };
    out
}

pub fn igSetNextWindowPos(pos: ImVec2, cond: ImGuiCond, pivot: ImVec2) {
    // SAFETY: plain call.
    unsafe { c::igSetNextWindowPos(pos, cond, pivot) }
}

pub fn igSetNextWindowSizeConstraints(
    size_min: ImVec2,
    size_max: ImVec2,
    custom_callback: ImGuiSizeCallback,
    custom_callback_data: *mut std::ffi::c_void,
) {
    // SAFETY: the Nim passes nil, nil; a callback given gets its own data.
    unsafe { c::igSetNextWindowSizeConstraints(size_min, size_max, custom_callback, custom_callback_data) }
}

// ---- text, items ----

pub fn igPushTextWrapPos(wrap_local_pos_x: f32) {
    // SAFETY: plain call.
    unsafe { c::igPushTextWrapPos(wrap_local_pos_x) }
}

pub fn igPopTextWrapPos() {
    // SAFETY: plain call.
    unsafe { c::igPopTextWrapPos() }
}

/// `text_end` is dropped: every Nim call passes nil (the text to its NUL).
pub fn igTextUnformatted(text: &str) {
    let t = cstr(text);
    // SAFETY: a NUL-terminated text, NULL end.
    unsafe { c::igTextUnformatted(t.as_ptr(), null()) }
}

/// printf-style: the wrapper takes the finished text (passed as "%s").
pub fn igText(text: &str) {
    let t = cstr(text);
    // SAFETY: "%s" with one C string argument.
    unsafe { c::igText(c"%s".as_ptr(), t.as_ptr()) }
}

/// printf-style: the wrapper takes the finished text (passed as "%s").
pub fn igTextDisabled(text: &str) {
    let t = cstr(text);
    // SAFETY: "%s" with one C string argument.
    unsafe { c::igTextDisabled(c"%s".as_ptr(), t.as_ptr()) }
}

pub fn igSpacing() {
    // SAFETY: plain call.
    unsafe { c::igSpacing() }
}

pub fn igButton(label: &str, size: ImVec2) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label.
    unsafe { c::igButton(l.as_ptr(), size) }
}

pub fn igIsItemHovered(flags: ImGuiHoveredFlags) -> bool {
    // SAFETY: plain call.
    unsafe { c::igIsItemHovered(flags) }
}

pub fn igBeginTooltip() -> bool {
    // SAFETY: plain call.
    unsafe { c::igBeginTooltip() }
}

pub fn igEndTooltip() {
    // SAFETY: plain call.
    unsafe { c::igEndTooltip() }
}

// ---- input ----

pub fn igIsKeyPressed_Bool(key: ImGuiKey, repeat: bool) -> bool {
    // SAFETY: plain call.
    unsafe { c::igIsKeyPressed_Bool(key, repeat) }
}

// ---- fonts ----

pub fn igGetFont() -> CPtr<ImFont> {
    // SAFETY: plain call; the font lives as long as its atlas.
    CPtr::new(unsafe { c::igGetFont() }).expect("no font")
}

pub fn igGetFontSize() -> f32 {
    // SAFETY: plain call.
    unsafe { c::igGetFontSize() }
}

pub fn ImFont_IsGlyphInFont(self_: CPtr<ImFont>, c_: ImWchar) -> bool {
    // SAFETY: a live font.
    unsafe { c::ImFont_IsGlyphInFont(self_.as_ptr(), c_) }
}
