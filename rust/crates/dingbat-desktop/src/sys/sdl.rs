//! Safe wrappers for the SDL 3 calls the Nim makes. Names: the Nim sdl3
//! package's spelling (`SDL_` dropped, first letter lower case) in snake
//! case: `createWindow` -> `create_window`, `metal_CreateView` ->
//! `metal_create_view`. Arguments in C order; Nim `var` out-parameters are
//! `&mut`. Types and constants keep their C names from sdl3-sys
//! (`SDL_Event`, `SDL_EVENT_QUIT`, `SDL_WINDOW_RESIZABLE`): the Nim's
//! `EVENT_QUIT` is `SDL_EVENT_QUIT` here. Hint and property names are `&str`
//! consts under the Nim's names (`HINT_*`, `PROP_*`).
//!
//! Every sdl3 proc src/dingbat.nim and src/dingbat/frontend/*.nim call is
//! here; common/audio_out.nim's audio stream calls are in audio.rs (D3).
//!
//! Front-end code does `use crate::sys::sdl::*;`. The raw functions come
//! along with sdl3-sys's types but are `unsafe`, which the front-end
//! modules forbid: calling one is a compile error, the cue to add a wrapper.
//!
//! What SDL creates and the app destroys is owned: `Window`, `GlContext`,
//! `MetalView`, `Gamepad`, `Joystick` close themselves when dropped, and
//! no raw pointer leaves this file.
//!
//! Owner: bucket D1 (DESKTOP_SPLIT.md), as for imgui.rs.

pub use super::CPtr;
pub use sdl3_sys::everything::*;

use super::{cstr, from_cstr};
use std::cell::RefCell;
use std::ffi::{CString, c_void};

// Other buckets' wrappers (extra_dN.rs), so one glob import finds them all.
pub use super::extra_d2::*;
pub use super::extra_d3::*;
pub use super::extra_d4::*;
pub use super::extra_d5::*;
pub use super::extra_d6::*;

// ---- hints and properties (the Nim's HINT_* / PROP_* constants) ----

pub const HINT_VIDEO_DRIVER: &str = "SDL_VIDEO_DRIVER";
pub const HINT_AUDIO_DRIVER: &str = "SDL_AUDIO_DRIVER";
pub const HINT_AUDIO_DEVICE_SAMPLE_FRAMES: &str = "SDL_AUDIO_DEVICE_SAMPLE_FRAMES";
pub const HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS: &str = "SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS";
pub const PROP_WINDOW_COCOA_WINDOW_POINTER: &str = "SDL.window.cocoa.window";

// ---- init, errors, time ----

pub fn init(flags: SDL_InitFlags) -> bool {
    // SAFETY: plain call.
    unsafe { SDL_Init(flags) }
}

pub fn quit() {
    // SAFETY: plain call.
    unsafe { SDL_Quit() }
}

/// Nim `$getError()`.
pub fn get_error() -> String {
    // SAFETY: SDL's message, NUL-terminated, copied at once.
    unsafe { from_cstr(SDL_GetError()) }
}

pub fn set_hint(name: &str, value: &str) -> bool {
    let (n, v) = (cstr(name), cstr(value));
    // SAFETY: NUL-terminated strings; SDL copies them.
    unsafe { SDL_SetHint(n.as_ptr(), v.as_ptr()) }
}

pub fn get_ticks() -> u64 {
    // SAFETY: plain call.
    unsafe { SDL_GetTicks() }
}

pub fn get_performance_counter() -> u64 {
    // SAFETY: plain call.
    unsafe { SDL_GetPerformanceCounter() }
}

pub fn get_performance_frequency() -> u64 {
    // SAFETY: plain call.
    unsafe { SDL_GetPerformanceFrequency() }
}

pub fn delay(ms: u32) {
    // SAFETY: plain call.
    unsafe { SDL_Delay(ms) }
}

pub fn delay_precise(ns: u64) {
    // SAFETY: plain call.
    unsafe { SDL_DelayPrecise(ns) }
}

/// Blocks until the box is closed; false where there is no way to show one.
pub fn show_simple_message_box(
    flags: SDL_MessageBoxFlags,
    title: &str,
    message: &str,
    window: Option<&Window>,
) -> bool {
    let (t, m) = (cstr(title), cstr(message));
    // SAFETY: NUL-terminated strings read during the call; NULL or a live window.
    unsafe { SDL_ShowSimpleMessageBox(flags, t.as_ptr(), m.as_ptr(), window.map_or(std::ptr::null_mut(), |w| w.0.as_ptr())) }
}

// ---- windows ----

/// An SDL window, destroyed when dropped.
pub struct Window(CPtr<SDL_Window>);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: a window create_window returned, destroyed once, here.
        unsafe { SDL_DestroyWindow(self.0.as_ptr()) }
    }
}

impl Window {
    /// For the C backends in sys/ that take the window.
    pub(crate) fn raw(&self) -> *mut SDL_Window {
        self.0.as_ptr()
    }
}

pub fn create_window(title: &str, w: i32, h: i32, flags: SDL_WindowFlags) -> Option<Window> {
    let t = cstr(title);
    // SAFETY: a NUL-terminated title; the Window owns what comes back.
    CPtr::new(unsafe { SDL_CreateWindow(t.as_ptr(), w, h, flags) }).map(Window)
}

pub fn get_window_size_in_pixels(window: &Window, w: &mut i32, h: &mut i32) -> bool {
    // SAFETY: a live window and two locals to write.
    unsafe { SDL_GetWindowSizeInPixels(window.0.as_ptr(), w, h) }
}

pub fn get_window_size(window: &Window, w: &mut i32, h: &mut i32) -> bool {
    // SAFETY: a live window and two locals to write.
    unsafe { SDL_GetWindowSize(window.0.as_ptr(), w, h) }
}

pub fn set_window_size(window: &Window, w: i32, h: i32) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_SetWindowSize(window.0.as_ptr(), w, h) }
}

pub fn set_window_position(window: &Window, x: i32, y: i32) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_SetWindowPosition(window.0.as_ptr(), x, y) }
}

pub fn set_window_title(window: &Window, title: &str) -> bool {
    let t = cstr(title);
    // SAFETY: a live window and a NUL-terminated title SDL copies.
    unsafe { SDL_SetWindowTitle(window.0.as_ptr(), t.as_ptr()) }
}

pub fn set_window_fullscreen(window: &Window, fullscreen: bool) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_SetWindowFullscreen(window.0.as_ptr(), fullscreen) }
}

pub fn show_window(window: &Window) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_ShowWindow(window.0.as_ptr()) }
}

pub fn raise_window(window: &Window) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_RaiseWindow(window.0.as_ptr()) }
}

pub fn get_window_flags(window: &Window) -> SDL_WindowFlags {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowFlags(window.0.as_ptr()) }
}

pub fn get_window_id(window: &Window) -> SDL_WindowID {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowID(window.0.as_ptr()) }
}

pub fn get_window_pixel_density(window: &Window) -> f32 {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowPixelDensity(window.0.as_ptr()) }
}

pub fn get_window_display_scale(window: &Window) -> f32 {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowDisplayScale(window.0.as_ptr()) }
}

/// The window's NSWindow (macOS), NULL if it has none: for the
/// Objective-C calls in objc.rs only.
#[cfg(target_os = "macos")]
pub(crate) fn cocoa_window(window: &Window) -> *mut c_void {
    let n = cstr(PROP_WINDOW_COCOA_WINDOW_POINTER);
    // SAFETY: a live window's properties and a NUL-terminated name.
    unsafe { SDL_GetPointerProperty(SDL_GetWindowProperties(window.0.as_ptr()), n.as_ptr(), std::ptr::null_mut()) }
}

/// Nim `getMouseFocus() == app.window`.
pub fn has_mouse_focus(window: &Window) -> bool {
    // SAFETY: plain call; the pointer is only compared.
    unsafe { SDL_GetMouseFocus() == window.0.as_ptr() }
}

pub fn show_cursor() -> bool {
    // SAFETY: plain call.
    unsafe { SDL_ShowCursor() }
}

pub fn hide_cursor() -> bool {
    // SAFETY: plain call.
    unsafe { SDL_HideCursor() }
}

// ---- displays ----

pub fn get_display_for_window(window: &Window) -> SDL_DisplayID {
    // SAFETY: a live window.
    unsafe { SDL_GetDisplayForWindow(window.0.as_ptr()) }
}

pub fn get_display_usable_bounds(display_id: SDL_DisplayID, rect: &mut SDL_Rect) -> bool {
    // SAFETY: a local rect to write.
    unsafe { SDL_GetDisplayUsableBounds(display_id, rect) }
}

/// SDL's own mode record (read only), `None` for NULL.
pub fn get_current_display_mode(display_id: SDL_DisplayID) -> Option<CPtr<SDL_DisplayMode>> {
    // SAFETY: plain call; SDL keeps the mode while the display exists.
    CPtr::new(unsafe { SDL_GetCurrentDisplayMode(display_id) } as *mut SDL_DisplayMode)
}

// ---- Metal (presenter.nim) ----

/// A window's Metal view, destroyed when dropped (before its window).
pub struct MetalView(CPtr<c_void>);

impl Drop for MetalView {
    fn drop(&mut self) {
        // SAFETY: a view metal_create_view returned, destroyed once, here.
        unsafe { SDL_Metal_DestroyView(self.0.as_ptr()) }
    }
}

pub fn metal_create_view(window: &Window) -> Option<MetalView> {
    // SAFETY: a live window; the MetalView owns what comes back.
    CPtr::new(unsafe { SDL_Metal_CreateView(window.0.as_ptr()) }).map(MetalView)
}

impl MetalView {
    /// The view's CAMetalLayer, for the Metal presenter (metal.rs) only.
    pub(crate) fn layer(&self) -> *mut c_void {
        // SAFETY: a live view.
        unsafe { SDL_Metal_GetLayer(self.0.as_ptr()) }
    }
}

// ---- OpenGL (presenter_gl.nim) ----

pub fn gl_set_attribute(attr: SDL_GLAttr, value: i32) -> bool {
    // SAFETY: plain call.
    unsafe { SDL_GL_SetAttribute(attr, value) }
}

/// An OpenGL context, destroyed when dropped (before its window).
pub struct GlContext(SDL_GLContext);

impl Drop for GlContext {
    fn drop(&mut self) {
        // SAFETY: a context gl_create_context returned, destroyed once, here.
        let _ = unsafe { SDL_GL_DestroyContext(self.0) };
    }
}

impl GlContext {
    /// For ImGui's SDL 3 backend (imgui_sdl3.rs).
    pub(crate) fn raw(&self) -> SDL_GLContext {
        self.0
    }
}

/// `None` on failure, as the Nim tests (`ctx == nil`).
pub fn gl_create_context(window: &Window) -> Option<GlContext> {
    // SAFETY: a live window created with SDL_WINDOW_OPENGL.
    let c = unsafe { SDL_GL_CreateContext(window.0.as_ptr()) };
    if c.is_null() { None } else { Some(GlContext(c)) }
}

pub fn gl_get_proc_address(procname: &str) -> SDL_FunctionPointer {
    let p = cstr(procname);
    // SAFETY: a NUL-terminated name; the result is only called through
    // the GL loader's typed declarations.
    unsafe { SDL_GL_GetProcAddress(p.as_ptr()) }
}

pub fn gl_set_swap_interval(interval: i32) -> bool {
    // SAFETY: plain call with a current GL context.
    unsafe { SDL_GL_SetSwapInterval(interval) }
}

pub fn gl_swap_window(window: &Window) -> bool {
    // SAFETY: a live window with a current GL context.
    unsafe { SDL_GL_SwapWindow(window.0.as_ptr()) }
}

// ---- keyboard ----

pub fn get_key_from_scancode(scancode: SDL_Scancode, modstate: SDL_Keymod, key_event: bool) -> SDL_Keycode {
    // SAFETY: plain call.
    unsafe { SDL_GetKeyFromScancode(scancode, modstate, key_event) }
}

pub fn get_scancode_from_key(key: SDL_Keycode, modstate: &mut SDL_Keymod) -> SDL_Scancode {
    // SAFETY: a local keymod to write.
    unsafe { SDL_GetScancodeFromKey(key, modstate) }
}

/// Nim `$getKeyName(k)`.
pub fn get_key_name(key: SDL_Keycode) -> String {
    // SAFETY: SDL's NUL-terminated name, copied at once.
    unsafe { from_cstr(SDL_GetKeyName(key)) }
}

pub fn get_key_from_name(name: &str) -> SDL_Keycode {
    let n = cstr(name);
    // SAFETY: a NUL-terminated name.
    unsafe { SDL_GetKeyFromName(n.as_ptr()) }
}

// ---- gamepads, joysticks ----

pub fn has_gamepad() -> bool {
    // SAFETY: plain call.
    unsafe { SDL_HasGamepad() }
}

/// An open gamepad, closed when dropped.
pub struct Gamepad(CPtr<SDL_Gamepad>);

impl Drop for Gamepad {
    fn drop(&mut self) {
        // SAFETY: a pad open_gamepad returned, closed once, here.
        unsafe { SDL_CloseGamepad(self.0.as_ptr()) }
    }
}

pub fn open_gamepad(instance_id: SDL_JoystickID) -> Option<Gamepad> {
    // SAFETY: plain call; the Gamepad owns what comes back.
    CPtr::new(unsafe { SDL_OpenGamepad(instance_id) }).map(Gamepad)
}

pub fn rumble_gamepad(
    gamepad: &Gamepad,
    low_frequency_rumble: u16,
    high_frequency_rumble: u16,
    duration_ms: u32,
) -> bool {
    // SAFETY: a live pad.
    unsafe { SDL_RumbleGamepad(gamepad.0.as_ptr(), low_frequency_rumble, high_frequency_rumble, duration_ms) }
}

/// A virtual gamepad's rumble: (low, high) motor speeds. SDL passes the
/// descriptor's NULL userdata.
pub type VirtualRumble = extern "C" fn(userdata: *mut c_void, low: u16, high: u16) -> bool;

/// gui_driver's virtual gamepad: `naxes` axes, `nbuttons` buttons, all
/// used, and `rumble` called for its rumble requests. 0 on failure.
pub fn attach_virtual_gamepad(name: &str, naxes: u16, nbuttons: u16, rumble: VirtualRumble) -> SDL_JoystickID {
    // SDL keeps the name pointer for as long as the joystick exists
    static NAMES: std::sync::Mutex<Vec<CString>> = std::sync::Mutex::new(Vec::new());
    let n = cstr(name);
    let desc = SDL_VirtualJoystickDesc {
        version: std::mem::size_of::<SDL_VirtualJoystickDesc>() as u32,
        r#type: SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16,
        naxes,
        nbuttons,
        button_mask: if nbuttons >= 32 { u32::MAX } else { (1u32 << nbuttons) - 1 },
        axis_mask: if naxes >= 32 { u32::MAX } else { (1u32 << naxes) - 1 },
        name: n.as_ptr(),
        Rumble: Some(rumble),
        ..Default::default()
    };
    NAMES.lock().unwrap_or_else(|e| e.into_inner()).push(n);
    // SAFETY: an initialised descriptor (its version set) whose name lives
    // in NAMES from here on; the callback has the C signature SDL calls.
    unsafe { SDL_AttachVirtualJoystick(&desc) }
}

pub fn detach_virtual_joystick(instance_id: SDL_JoystickID) -> bool {
    // SAFETY: plain call.
    unsafe { SDL_DetachVirtualJoystick(instance_id) }
}

/// An open joystick, closed when dropped.
pub struct Joystick(CPtr<SDL_Joystick>);

impl Drop for Joystick {
    fn drop(&mut self) {
        // SAFETY: a joystick open_joystick returned, closed once, here.
        unsafe { SDL_CloseJoystick(self.0.as_ptr()) }
    }
}

pub fn open_joystick(instance_id: SDL_JoystickID) -> Option<Joystick> {
    // SAFETY: plain call; the Joystick owns what comes back.
    CPtr::new(unsafe { SDL_OpenJoystick(instance_id) }).map(Joystick)
}

pub fn set_joystick_virtual_axis(joystick: &Joystick, axis: i32, value: i16) -> bool {
    // SAFETY: a live joystick (SDL refuses one that is not virtual).
    unsafe { SDL_SetJoystickVirtualAxis(joystick.0.as_ptr(), axis, value) }
}

pub fn set_joystick_virtual_button(joystick: &Joystick, button: i32, down: bool) -> bool {
    // SAFETY: a live joystick (SDL refuses one that is not virtual).
    unsafe { SDL_SetJoystickVirtualButton(joystick.0.as_ptr(), button, down) }
}

// ---- events ----

pub fn poll_event(event: &mut SDL_Event) -> bool {
    // SAFETY: a local event to fill.
    unsafe { SDL_PollEvent(event) }
}

/// Events whose members are plain values. A text or drop event carries a
/// string pointer: those are pushed by push_text_input, or (a drop) with no
/// string; any other pointer is refused.
pub fn push_event(event: &mut SDL_Event) -> bool {
    let t = event.type_();
    let carries_text = t == SDL_EVENT_TEXT_INPUT
        || t == SDL_EVENT_TEXT_EDITING
        || (t.0 >= SDL_EVENT_DROP_FILE.0 && t.0 <= SDL_EVENT_DROP_POSITION.0);
    // SAFETY: the type was just read; drop events' `data` and text events'
    // `text` are the only pointers in the members checked.
    if carries_text && !unsafe { event.drop.data.is_null() && event.text.text.is_null() } {
        return false;
    }
    // SAFETY: a live event, copied into SDL's queue.
    unsafe { SDL_PushEvent(event) }
}

/// A text input event for `window_id`; SDL reads the text when the event
/// is handled, so the string is kept until 256 newer ones have been pushed
/// (gui_driver's few, each handled the next frame).
pub fn push_text_input(window_id: SDL_WindowID, text: &str) -> bool {
    thread_local! {
        static TEXTS: RefCell<Vec<CString>> = const { RefCell::new(Vec::new()) };
    }
    let cs = cstr(text);
    let mut e = SDL_Event::default();
    {
        let t = e.text_mut();
        t.r#type = SDL_EVENT_TEXT_INPUT;
        t.windowID = window_id;
        t.text = cs.as_ptr();
    }
    TEXTS.with_borrow_mut(|v| {
        if v.len() >= 256 {
            v.remove(0);
        }
        v.push(cs)
    });
    // SAFETY: a text event whose string lives in TEXTS until 256 more have
    // been pushed, long after the event loop has read it.
    unsafe { SDL_PushEvent(&mut e) }
}

/// The SDL_Event union's members, read as the Nim reads them
/// (`event.type`, `event.key.key`): `event.type_()`, `event.key().key`.
/// Each checks the event's type and panics on another kind (a member with
/// a `bool` field read from another's bytes would be undefined). The `_mut`
/// forms are for the events gui_driver builds from `SDL_Event::default()`
/// (`e.key.type = ...`): a zeroed event, or one of the member's own kind.
pub trait EventExt {
    fn type_(&self) -> SDL_EventType;
    fn key(&self) -> &SDL_KeyboardEvent;
    fn window(&self) -> &SDL_WindowEvent;
    fn gdevice(&self) -> &SDL_GamepadDeviceEvent;
    fn gbutton(&self) -> &SDL_GamepadButtonEvent;
    fn gaxis(&self) -> &SDL_GamepadAxisEvent;
    fn motion(&self) -> &SDL_MouseMotionEvent;
    fn button(&self) -> &SDL_MouseButtonEvent;
    fn wheel(&self) -> &SDL_MouseWheelEvent;
    fn key_mut(&mut self) -> &mut SDL_KeyboardEvent;
    fn window_mut(&mut self) -> &mut SDL_WindowEvent;
    fn motion_mut(&mut self) -> &mut SDL_MouseMotionEvent;
    fn button_mut(&mut self) -> &mut SDL_MouseButtonEvent;
    fn wheel_mut(&mut self) -> &mut SDL_MouseWheelEvent;
    fn drop_mut(&mut self) -> &mut SDL_DropEvent;
    fn quit_mut(&mut self) -> &mut SDL_QuitEvent;
    /// Nim `$evt.drop.data` (SDL owns the string): "" for a drop event
    /// without one.
    fn drop_data(&self) -> String;
}

fn is_key(t: SDL_EventType) -> bool {
    t == SDL_EVENT_KEY_DOWN || t == SDL_EVENT_KEY_UP
}
fn is_window(t: SDL_EventType) -> bool {
    t.0 >= SDL_EVENT_WINDOW_FIRST.0 && t.0 <= SDL_EVENT_WINDOW_LAST.0
}
fn is_gdevice(t: SDL_EventType) -> bool {
    t == SDL_EVENT_GAMEPAD_ADDED
        || t == SDL_EVENT_GAMEPAD_REMOVED
        || t == SDL_EVENT_GAMEPAD_REMAPPED
        || t == SDL_EVENT_GAMEPAD_UPDATE_COMPLETE
        || t == SDL_EVENT_GAMEPAD_STEAM_HANDLE_UPDATED
}
fn is_gbutton(t: SDL_EventType) -> bool {
    t == SDL_EVENT_GAMEPAD_BUTTON_DOWN || t == SDL_EVENT_GAMEPAD_BUTTON_UP
}
fn is_button(t: SDL_EventType) -> bool {
    t == SDL_EVENT_MOUSE_BUTTON_DOWN || t == SDL_EVENT_MOUSE_BUTTON_UP
}
fn is_drop(t: SDL_EventType) -> bool {
    t.0 >= SDL_EVENT_DROP_FILE.0 && t.0 <= SDL_EVENT_DROP_POSITION.0
}

/// Reading a member: the event is of its kind.
macro_rules! member {
    ($self:ident, $field:ident, $ok:expr) => {{
        let t = $self.type_();
        assert!($ok(t), concat!("SDL event {} read as ", stringify!($field)), t.0);
        // SAFETY: the member of this event's own kind, which SDL (or a
        // `_mut` writer below) filled.
        unsafe { &$self.$field }
    }};
}

/// Writing a member: a zeroed event (every member's bytes valid) or one
/// of its kind.
macro_rules! member_mut {
    ($self:ident, $field:ident, $ok:expr) => {{
        let t = $self.type_();
        assert!(t.0 == 0 || $ok(t), concat!("SDL event {} written as ", stringify!($field)), t.0);
        // SAFETY: as above; a zeroed member is a valid value too.
        unsafe { &mut $self.$field }
    }};
}

impl EventExt for SDL_Event {
    fn type_(&self) -> SDL_EventType {
        // SAFETY: every member starts with the Uint32 type.
        SDL_EventType(unsafe { self.r#type })
    }
    fn key(&self) -> &SDL_KeyboardEvent {
        member!(self, key, is_key)
    }
    fn window(&self) -> &SDL_WindowEvent {
        member!(self, window, is_window)
    }
    fn gdevice(&self) -> &SDL_GamepadDeviceEvent {
        member!(self, gdevice, is_gdevice)
    }
    fn gbutton(&self) -> &SDL_GamepadButtonEvent {
        member!(self, gbutton, is_gbutton)
    }
    fn gaxis(&self) -> &SDL_GamepadAxisEvent {
        member!(self, gaxis, |t| t == SDL_EVENT_GAMEPAD_AXIS_MOTION)
    }
    fn motion(&self) -> &SDL_MouseMotionEvent {
        member!(self, motion, |t| t == SDL_EVENT_MOUSE_MOTION)
    }
    fn button(&self) -> &SDL_MouseButtonEvent {
        member!(self, button, is_button)
    }
    fn wheel(&self) -> &SDL_MouseWheelEvent {
        member!(self, wheel, |t| t == SDL_EVENT_MOUSE_WHEEL)
    }
    fn key_mut(&mut self) -> &mut SDL_KeyboardEvent {
        member_mut!(self, key, is_key)
    }
    fn window_mut(&mut self) -> &mut SDL_WindowEvent {
        member_mut!(self, window, is_window)
    }
    fn motion_mut(&mut self) -> &mut SDL_MouseMotionEvent {
        member_mut!(self, motion, |t| t == SDL_EVENT_MOUSE_MOTION)
    }
    fn button_mut(&mut self) -> &mut SDL_MouseButtonEvent {
        member_mut!(self, button, is_button)
    }
    fn wheel_mut(&mut self) -> &mut SDL_MouseWheelEvent {
        member_mut!(self, wheel, |t| t == SDL_EVENT_MOUSE_WHEEL)
    }
    fn drop_mut(&mut self) -> &mut SDL_DropEvent {
        member_mut!(self, drop, is_drop)
    }
    fn quit_mut(&mut self) -> &mut SDL_QuitEvent {
        member_mut!(self, quit, |t| t == SDL_EVENT_QUIT)
    }
    fn drop_data(&self) -> String {
        let d = member!(self, drop, is_drop);
        // SAFETY: a drop event's `data` is NULL or SDL's NUL-terminated
        // string, valid while the event is handled (push_event lets no
        // other pointer in).
        unsafe { from_cstr(d.data) }
    }
}

/// `SDL_Event::text_mut` for push_text_input only (the one writer of a
/// text pointer).
trait TextMut {
    fn text_mut(&mut self) -> &mut SDL_TextInputEvent;
}
impl TextMut for SDL_Event {
    fn text_mut(&mut self) -> &mut SDL_TextInputEvent {
        member_mut!(self, text, |t| t == SDL_EVENT_TEXT_INPUT)
    }
}
