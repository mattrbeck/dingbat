//! Safe wrappers for the cimgui functions the Nim calls, under their C
//! names, arguments in C order (rust/DESKTOP_SPLIT.md, "The binding
//! layer"). Front-end code does `use crate::sys::imgui::*;`: that brings
//! every ImGui type and constant (cimgui_types.rs) and these wrappers; the
//! raw functions (cimgui_fns.rs) are private to `sys`.
//!
//! Every ig*/Im*_ call in src/dingbat.nim, src/dingbat/frontend/*.nim and
//! tests/desktop_modal_test.nim is here, except the renderer backends
//! (ImGui_ImplOpenGL3_*: gl.rs; Metal: metal.rs) and the SDL 3 platform
//! backend (imgui_sdl3.rs).
//!
//! Owner: bucket D1 (DESKTOP_SPLIT.md). Only D1 edits this file; another
//! bucket that needs a wrapper D1 has not written yet puts it in its own
//! `extra_dN.rs` (re-exported below), after grepping sys/ for it.

pub use super::CPtr;
pub use super::cimgui_types::*;

use super::cimgui_fns as c;
use super::cstr;
use std::ffi::{CString, c_char, c_void};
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

/// Nim's `nil` for an optional `const char*`.
fn opt_cstr(s: Option<&str>) -> Option<CString> {
    s.map(cstr)
}

fn opt_ptr(s: &Option<CString>) -> *const c_char {
    match s {
        Some(c) => c.as_ptr(),
        None => null(),
    }
}

/// A `char* buf, size_t size` ImGui edits in place: it reads the text up to
/// its NUL, so there must be one inside the buffer.
fn text_buf(buf: &mut [u8]) -> (*mut c_char, usize) {
    assert!(buf.contains(&0), "ImGui text buffer without a NUL");
    (buf.as_mut_ptr() as *mut c_char, buf.len())
}

const V0: ImVec2 = ImVec2 { x: 0.0, y: 0.0 };

// ---- context, frame, IO, style ----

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

pub fn ImGuiStyle_ScaleAllSizes(self_: CPtr<ImGuiStyle>, scale_factor: f32) {
    // SAFETY: a live style from igGetStyle.
    unsafe { c::ImGuiStyle_ScaleAllSizes(self_.as_ptr(), scale_factor) }
}

/// `igGetStyleColorVec4`: a pointer into the style's colors (NULL never in
/// practice; the Nim checks).
pub fn igGetStyleColorVec4(idx: ImGuiCol) -> Option<CPtr<ImVec4>> {
    // SAFETY: plain call; the color lives in the current style.
    CPtr::new(unsafe { c::igGetStyleColorVec4(idx) } as *mut ImVec4)
}

pub fn igGetColorU32_Vec4(col: ImVec4) -> ImU32 {
    // SAFETY: plain call.
    unsafe { c::igGetColorU32_Vec4(col) }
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

pub fn ImGuiIO_ClearEventsQueue(self_: CPtr<ImGuiIO>) {
    // SAFETY: a live IO from igGetIO_Nil.
    unsafe { c::ImGuiIO_ClearEventsQueue(self_.as_ptr()) }
}

pub fn ImGuiIO_ClearInputKeys(self_: CPtr<ImGuiIO>) {
    // SAFETY: a live IO from igGetIO_Nil.
    unsafe { c::ImGuiIO_ClearInputKeys(self_.as_ptr()) }
}

pub fn ImGuiIO_ClearInputMouse(self_: CPtr<ImGuiIO>) {
    // SAFETY: a live IO from igGetIO_Nil.
    unsafe { c::ImGuiIO_ClearInputMouse(self_.as_ptr()) }
}

// ---- fonts ----

pub fn ImFontAtlas_AddFontDefault(self_: CPtr<ImFontAtlas>, font_cfg: Option<&ImFontConfig>) -> Option<CPtr<ImFont>> {
    // SAFETY: a live atlas (io.Fonts); the config is copied by ImGui.
    CPtr::new(unsafe {
        c::ImFontAtlas_AddFontDefault(self_.as_ptr(), font_cfg.map_or(null(), |f| f as *const ImFontConfig))
    })
}

/// `io.Fonts` as a handle (the field is a raw pointer).
pub fn io_fonts(io: CPtr<ImGuiIO>) -> CPtr<ImFontAtlas> {
    CPtr::new(io.Fonts).expect("no font atlas")
}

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

/// `nil` for the font: keep the current one at another size.
pub fn igPushFont(font: Option<CPtr<ImFont>>, font_size_base_unscaled: f32) {
    // SAFETY: NULL or a live font of the current atlas.
    unsafe { c::igPushFont(font.map_or(null_mut(), |f| f.as_ptr()), font_size_base_unscaled) }
}

pub fn igPopFont() {
    // SAFETY: plain call after a igPushFont.
    unsafe { c::igPopFont() }
}

// ---- windows, children, popups ----

pub fn igBegin(name: &str, p_open: Option<&mut bool>, flags: ImGuiWindowFlags) -> bool {
    let n = cstr(name);
    // SAFETY: a NUL-terminated name and NULL or a live bool.
    unsafe { c::igBegin(n.as_ptr(), opt_bool(p_open), flags) }
}

pub fn igEnd() {
    // SAFETY: plain call.
    unsafe { c::igEnd() }
}

pub fn igBeginChild_Str(
    str_id: &str,
    size: ImVec2,
    child_flags: ImGuiChildFlags,
    window_flags: ImGuiWindowFlags,
) -> bool {
    let s = cstr(str_id);
    // SAFETY: a NUL-terminated id.
    unsafe { c::igBeginChild_Str(s.as_ptr(), size, child_flags, window_flags) }
}

pub fn igEndChild() {
    // SAFETY: plain call.
    unsafe { c::igEndChild() }
}

pub fn igIsWindowAppearing() -> bool {
    // SAFETY: plain call.
    unsafe { c::igIsWindowAppearing() }
}

pub fn igGetWindowDrawList() -> CPtr<ImDrawList> {
    // SAFETY: plain call inside a window; the list lives for the frame.
    CPtr::new(unsafe { c::igGetWindowDrawList() }).expect("no window draw list")
}

/// cimgui's out-pointer (`pOut`) returned.
pub fn igGetWindowSize() -> ImVec2 {
    let mut out = V0;
    // SAFETY: a local to write.
    unsafe { c::igGetWindowSize(&mut out) };
    out
}

pub fn igGetWindowWidth() -> f32 {
    // SAFETY: plain call.
    unsafe { c::igGetWindowWidth() }
}

/// cimgui's out-pointer (`pOut`) returned.
pub fn igGetContentRegionAvail() -> ImVec2 {
    let mut out = V0;
    // SAFETY: a local to write.
    unsafe { c::igGetContentRegionAvail(&mut out) };
    out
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
    let mut out = V0;
    // SAFETY: a live viewport and a local to write.
    unsafe { c::ImGuiViewport_GetCenter(&mut out, self_.as_ptr()) };
    out
}

pub fn igSetNextWindowPos(pos: ImVec2, cond: ImGuiCond, pivot: ImVec2) {
    // SAFETY: plain call.
    unsafe { c::igSetNextWindowPos(pos, cond, pivot) }
}

pub fn igSetNextWindowSize(size: ImVec2, cond: ImGuiCond) {
    // SAFETY: plain call.
    unsafe { c::igSetNextWindowSize(size, cond) }
}

pub fn igSetNextWindowSizeConstraints(
    size_min: ImVec2,
    size_max: ImVec2,
    custom_callback: ImGuiSizeCallback,
    custom_callback_data: *mut c_void,
) {
    // SAFETY: the Nim passes nil, nil; a callback given gets its own data.
    unsafe { c::igSetNextWindowSizeConstraints(size_min, size_max, custom_callback, custom_callback_data) }
}

pub fn igSetNextWindowBgAlpha(alpha: f32) {
    // SAFETY: plain call.
    unsafe { c::igSetNextWindowBgAlpha(alpha) }
}

pub fn igBeginTooltip() -> bool {
    // SAFETY: plain call.
    unsafe { c::igBeginTooltip() }
}

pub fn igEndTooltip() {
    // SAFETY: plain call.
    unsafe { c::igEndTooltip() }
}

// ---- menus ----

pub fn igBeginMainMenuBar() -> bool {
    // SAFETY: plain call.
    unsafe { c::igBeginMainMenuBar() }
}

pub fn igEndMainMenuBar() {
    // SAFETY: plain call.
    unsafe { c::igEndMainMenuBar() }
}

pub fn igBeginMenu(label: &str, enabled: bool) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label.
    unsafe { c::igBeginMenu(l.as_ptr(), enabled) }
}

pub fn igEndMenu() {
    // SAFETY: plain call.
    unsafe { c::igEndMenu() }
}

pub fn igMenuItem_Bool(label: &str, shortcut: Option<&str>, selected: bool, enabled: bool) -> bool {
    let l = cstr(label);
    let s = opt_cstr(shortcut);
    // SAFETY: NUL-terminated strings (NULL shortcut for none).
    unsafe { c::igMenuItem_Bool(l.as_ptr(), opt_ptr(&s), selected, enabled) }
}

pub fn igMenuItem_BoolPtr(label: &str, shortcut: Option<&str>, p_selected: &mut bool, enabled: bool) -> bool {
    let l = cstr(label);
    let s = opt_cstr(shortcut);
    // SAFETY: NUL-terminated strings (NULL shortcut for none), a live bool.
    unsafe { c::igMenuItem_BoolPtr(l.as_ptr(), opt_ptr(&s), p_selected, enabled) }
}

// ---- tabs, tables, lists, combos ----

pub fn igBeginTabBar(str_id: &str, flags: ImGuiTabBarFlags) -> bool {
    let s = cstr(str_id);
    // SAFETY: a NUL-terminated id.
    unsafe { c::igBeginTabBar(s.as_ptr(), flags) }
}

pub fn igEndTabBar() {
    // SAFETY: plain call.
    unsafe { c::igEndTabBar() }
}

pub fn igBeginTabItem(label: &str, p_open: Option<&mut bool>, flags: ImGuiTabItemFlags) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label and NULL or a live bool.
    unsafe { c::igBeginTabItem(l.as_ptr(), opt_bool(p_open), flags) }
}

pub fn igEndTabItem() {
    // SAFETY: plain call.
    unsafe { c::igEndTabItem() }
}

pub fn igBeginTable(str_id: &str, columns: i32, flags: ImGuiTableFlags, outer_size: ImVec2, inner_width: f32) -> bool {
    let s = cstr(str_id);
    // SAFETY: a NUL-terminated id.
    unsafe { c::igBeginTable(s.as_ptr(), columns, flags, outer_size, inner_width) }
}

pub fn igEndTable() {
    // SAFETY: plain call.
    unsafe { c::igEndTable() }
}

pub fn igTableSetupColumn(label: &str, flags: ImGuiTableColumnFlags, init_width_or_weight: f32, user_id: ImGuiID) {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label.
    unsafe { c::igTableSetupColumn(l.as_ptr(), flags, init_width_or_weight, user_id) }
}

pub fn igTableHeadersRow() {
    // SAFETY: plain call.
    unsafe { c::igTableHeadersRow() }
}

pub fn igTableNextRow(row_flags: ImGuiTableRowFlags, min_row_height: f32) {
    // SAFETY: plain call.
    unsafe { c::igTableNextRow(row_flags, min_row_height) }
}

pub fn igTableSetColumnIndex(column_n: i32) -> bool {
    // SAFETY: plain call.
    unsafe { c::igTableSetColumnIndex(column_n) }
}

pub fn igBeginListBox(label: &str, size: ImVec2) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label.
    unsafe { c::igBeginListBox(l.as_ptr(), size) }
}

pub fn igEndListBox() {
    // SAFETY: plain call.
    unsafe { c::igEndListBox() }
}

pub fn igBeginCombo(label: &str, preview_value: &str, flags: ImGuiComboFlags) -> bool {
    let (l, p) = (cstr(label), cstr(preview_value));
    // SAFETY: NUL-terminated strings.
    unsafe { c::igBeginCombo(l.as_ptr(), p.as_ptr(), flags) }
}

pub fn igEndCombo() {
    // SAFETY: plain call.
    unsafe { c::igEndCombo() }
}

pub fn igSelectable_Bool(label: &str, selected: bool, flags: ImGuiSelectableFlags, size: ImVec2) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label.
    unsafe { c::igSelectable_Bool(l.as_ptr(), selected, flags, size) }
}

pub fn igCollapsingHeader_TreeNodeFlags(label: &str, flags: ImGuiTreeNodeFlags) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label.
    unsafe { c::igCollapsingHeader_TreeNodeFlags(l.as_ptr(), flags) }
}

// ---- layout ----

pub fn igSameLine(offset_from_start_x: f32, spacing: f32) {
    // SAFETY: plain call.
    unsafe { c::igSameLine(offset_from_start_x, spacing) }
}

pub fn igSeparator() {
    // SAFETY: plain call.
    unsafe { c::igSeparator() }
}

pub fn igSpacing() {
    // SAFETY: plain call.
    unsafe { c::igSpacing() }
}

pub fn igIndent(indent_w: f32) {
    // SAFETY: plain call.
    unsafe { c::igIndent(indent_w) }
}

pub fn igUnindent(indent_w: f32) {
    // SAFETY: plain call.
    unsafe { c::igUnindent(indent_w) }
}

pub fn igBeginGroup() {
    // SAFETY: plain call.
    unsafe { c::igBeginGroup() }
}

pub fn igEndGroup() {
    // SAFETY: plain call.
    unsafe { c::igEndGroup() }
}

pub fn igBeginDisabled(disabled: bool) {
    // SAFETY: plain call.
    unsafe { c::igBeginDisabled(disabled) }
}

pub fn igEndDisabled() {
    // SAFETY: plain call.
    unsafe { c::igEndDisabled() }
}

pub fn igGetCursorPosX() -> f32 {
    // SAFETY: plain call.
    unsafe { c::igGetCursorPosX() }
}

pub fn igSetCursorPosX(local_x: f32) {
    // SAFETY: plain call.
    unsafe { c::igSetCursorPosX(local_x) }
}

pub fn igSetCursorPos(local_pos: ImVec2) {
    // SAFETY: plain call.
    unsafe { c::igSetCursorPos(local_pos) }
}

/// cimgui's out-pointer (`pOut`) returned.
pub fn igGetCursorScreenPos() -> ImVec2 {
    let mut out = V0;
    // SAFETY: a local to write.
    unsafe { c::igGetCursorScreenPos(&mut out) };
    out
}

/// cimgui's out-pointer (`pOut`) returned.
pub fn igGetItemRectMin() -> ImVec2 {
    let mut out = V0;
    // SAFETY: a local to write.
    unsafe { c::igGetItemRectMin(&mut out) };
    out
}

/// cimgui's out-pointer (`pOut`) returned.
pub fn igGetItemRectMax() -> ImVec2 {
    let mut out = V0;
    // SAFETY: a local to write.
    unsafe { c::igGetItemRectMax(&mut out) };
    out
}

pub fn igGetFrameHeightWithSpacing() -> f32 {
    // SAFETY: plain call.
    unsafe { c::igGetFrameHeightWithSpacing() }
}

pub fn igGetTextLineHeightWithSpacing() -> f32 {
    // SAFETY: plain call.
    unsafe { c::igGetTextLineHeightWithSpacing() }
}

pub fn igSetNextItemWidth(item_width: f32) {
    // SAFETY: plain call.
    unsafe { c::igSetNextItemWidth(item_width) }
}

pub fn igSetItemDefaultFocus() {
    // SAFETY: plain call.
    unsafe { c::igSetItemDefaultFocus() }
}

pub fn igPushID_Int(int_id: i32) {
    // SAFETY: plain call.
    unsafe { c::igPushID_Int(int_id) }
}

pub fn igPopID() {
    // SAFETY: plain call.
    unsafe { c::igPopID() }
}

pub fn igPushStyleColor_Vec4(idx: ImGuiCol, col: ImVec4) {
    // SAFETY: plain call.
    unsafe { c::igPushStyleColor_Vec4(idx, col) }
}

pub fn igPopStyleColor(count: i32) {
    // SAFETY: plain call.
    unsafe { c::igPopStyleColor(count) }
}

pub fn igPushStyleVar_Vec2(idx: ImGuiStyleVar, val: ImVec2) {
    // SAFETY: plain call.
    unsafe { c::igPushStyleVar_Vec2(idx, val) }
}

pub fn igPopStyleVar(count: i32) {
    // SAFETY: plain call.
    unsafe { c::igPopStyleVar(count) }
}

/// `text_end` dropped (the Nim passes nil); cimgui's out-pointer returned.
pub fn igCalcTextSize(text: &str, hide_text_after_double_hash: bool, wrap_width: f32) -> ImVec2 {
    let t = cstr(text);
    let mut out = V0;
    // SAFETY: a NUL-terminated text, NULL end, a local to write.
    unsafe { c::igCalcTextSize(&mut out, t.as_ptr(), null(), hide_text_after_double_hash, wrap_width) };
    out
}

// ---- text ----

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

/// printf-style: the wrapper takes the finished text (passed as "%s").
pub fn igTextColored(col: ImVec4, text: &str) {
    let t = cstr(text);
    // SAFETY: "%s" with one C string argument.
    unsafe { c::igTextColored(col, c"%s".as_ptr(), t.as_ptr()) }
}

/// printf-style: the wrapper takes the finished text (passed as "%s").
pub fn igTextWrapped(text: &str) {
    let t = cstr(text);
    // SAFETY: "%s" with one C string argument.
    unsafe { c::igTextWrapped(c"%s".as_ptr(), t.as_ptr()) }
}

// ---- widgets ----

pub fn igButton(label: &str, size: ImVec2) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label.
    unsafe { c::igButton(l.as_ptr(), size) }
}

pub fn igSmallButton(label: &str) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label.
    unsafe { c::igSmallButton(l.as_ptr()) }
}

pub fn igColorButton(desc_id: &str, col: ImVec4, flags: ImGuiColorEditFlags, size: ImVec2) -> bool {
    let d = cstr(desc_id);
    // SAFETY: a NUL-terminated id.
    unsafe { c::igColorButton(d.as_ptr(), col, flags, size) }
}

pub fn igCheckbox(label: &str, v: &mut bool) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label and a live bool.
    unsafe { c::igCheckbox(l.as_ptr(), v) }
}

pub fn igRadioButton_IntPtr(label: &str, v: &mut i32, v_button: i32) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label and a live int.
    unsafe { c::igRadioButton_IntPtr(l.as_ptr(), v, v_button) }
}

/// `format` is ImGui's own format for the value ("%d%%" shows "50%").
pub fn igSliderInt(label: &str, v: &mut i32, v_min: i32, v_max: i32, format: &str, flags: ImGuiSliderFlags) -> bool {
    let (l, f) = (cstr(label), cstr(format));
    // SAFETY: NUL-terminated strings and a live int.
    unsafe { c::igSliderInt(l.as_ptr(), v, v_min, v_max, f.as_ptr(), flags) }
}

pub fn igInputInt(label: &str, v: &mut i32, step: i32, step_fast: i32, flags: ImGuiInputTextFlags) -> bool {
    let l = cstr(label);
    // SAFETY: a NUL-terminated label and a live int.
    unsafe { c::igInputInt(l.as_ptr(), v, step, step_fast, flags) }
}

/// `buf` is the Nim's `char` array with its size; it must hold a NUL.
pub fn igInputTextWithHint(
    label: &str,
    hint: &str,
    buf: &mut [u8],
    flags: ImGuiInputTextFlags,
    callback: ImGuiInputTextCallback,
    user_data: *mut c_void,
) -> bool {
    let (l, h) = (cstr(label), cstr(hint));
    let (p, n) = text_buf(buf);
    // SAFETY: NUL-terminated strings, a NUL-terminated buffer of n bytes
    // ImGui writes within; the Nim passes nil, nil for the callback.
    unsafe { c::igInputTextWithHint(l.as_ptr(), h.as_ptr(), p, n, flags, callback, user_data) }
}

/// `buf` is the Nim's `char` array with its size; it must hold a NUL.
pub fn igInputTextMultiline(
    label: &str,
    buf: &mut [u8],
    size: ImVec2,
    flags: ImGuiInputTextFlags,
    callback: ImGuiInputTextCallback,
    user_data: *mut c_void,
) -> bool {
    let l = cstr(label);
    let (p, n) = text_buf(buf);
    // SAFETY: a NUL-terminated label, a NUL-terminated buffer of n bytes
    // ImGui writes within; the Nim passes nil, nil for the callback.
    unsafe { c::igInputTextMultiline(l.as_ptr(), p, n, size, flags, callback, user_data) }
}

pub fn igProgressBar(fraction: f32, size_arg: ImVec2, overlay: Option<&str>) {
    let o = opt_cstr(overlay);
    // SAFETY: NULL or a NUL-terminated overlay.
    unsafe { c::igProgressBar(fraction, size_arg, opt_ptr(&o)) }
}

pub fn igImage(tex_ref: ImTextureRef, image_size: ImVec2, uv0: ImVec2, uv1: ImVec2) {
    // SAFETY: a texture id the renderer made (ImGui only records it).
    unsafe { c::igImage(tex_ref, image_size, uv0, uv1) }
}

/// Nim's `ImTextureRef(internal_TexData: nil, internal_TexID: ImTextureID(tex))`.
pub fn tex_ref(tex: ImTextureID) -> ImTextureRef {
    ImTextureRef { _TexData: null_mut(), _TexID: tex }
}

// ---- items, mouse, keys ----

pub fn igIsItemHovered(flags: ImGuiHoveredFlags) -> bool {
    // SAFETY: plain call.
    unsafe { c::igIsItemHovered(flags) }
}

pub fn igIsItemDeactivatedAfterEdit() -> bool {
    // SAFETY: plain call.
    unsafe { c::igIsItemDeactivatedAfterEdit() }
}

pub fn igIsMouseDoubleClicked_Nil(button: ImGuiMouseButton) -> bool {
    // SAFETY: plain call.
    unsafe { c::igIsMouseDoubleClicked_Nil(button) }
}

pub fn igIsKeyPressed_Bool(key: ImGuiKey, repeat: bool) -> bool {
    // SAFETY: plain call.
    unsafe { c::igIsKeyPressed_Bool(key, repeat) }
}

// ---- draw lists ----

pub fn ImDrawList_AddImage(
    self_: CPtr<ImDrawList>,
    tex_ref: ImTextureRef,
    p_min: ImVec2,
    p_max: ImVec2,
    uv_min: ImVec2,
    uv_max: ImVec2,
    col: ImU32,
) {
    // SAFETY: a live draw list; the texture id is only recorded.
    unsafe { c::ImDrawList_AddImage(self_.as_ptr(), tex_ref, p_min, p_max, uv_min, uv_max, col) }
}

pub fn ImDrawList_AddRect(
    self_: CPtr<ImDrawList>,
    p_min: ImVec2,
    p_max: ImVec2,
    col: ImU32,
    rounding: f32,
    flags: ImDrawFlags,
    thickness: f32,
) {
    // SAFETY: a live draw list.
    unsafe { c::ImDrawList_AddRect(self_.as_ptr(), p_min, p_max, col, rounding, flags, thickness) }
}

pub fn ImDrawList_PushClipRect(
    self_: CPtr<ImDrawList>,
    clip_rect_min: ImVec2,
    clip_rect_max: ImVec2,
    intersect_with_current_clip_rect: bool,
) {
    // SAFETY: a live draw list.
    unsafe {
        c::ImDrawList_PushClipRect(self_.as_ptr(), clip_rect_min, clip_rect_max, intersect_with_current_clip_rect)
    }
}

pub fn ImDrawList_PopClipRect(self_: CPtr<ImDrawList>) {
    // SAFETY: a live draw list with a pushed clip rect.
    unsafe { c::ImDrawList_PopClipRect(self_.as_ptr()) }
}

/// The Nim passes `nil, 0` for the user data; a pointer given must be
/// readable for `userdata_size` bytes (ImGui copies them).
pub fn ImDrawList_AddCallback(
    self_: CPtr<ImDrawList>,
    callback: ImDrawCallback,
    userdata: *mut c_void,
    userdata_size: usize,
) {
    assert!(userdata_size == 0 || !userdata.is_null());
    // SAFETY: a live draw list; the callback is called by the renderer
    // backend with this list, or is one of ImGui's markers.
    unsafe { c::ImDrawList_AddCallback(self_.as_ptr(), callback, userdata, userdata_size) }
}

/// imgui.h's `ImDrawCallback_ResetRenderState`, `(ImDrawCallback)(-8)`: a
/// marker the backend tests for, never called.
pub fn ImDrawCallback_ResetRenderState() -> ImDrawCallback {
    // SAFETY: a non-null function-pointer value that is only compared,
    // never called (imgui_impl_*'s RenderDrawData checks for it first).
    Some(unsafe { std::mem::transmute::<isize, unsafe extern "C" fn(*const ImDrawList, *const ImDrawCmd)>(-8) })
}
