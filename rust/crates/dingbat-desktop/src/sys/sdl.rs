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
//! Owner: bucket D1 (DESKTOP_SPLIT.md), as for imgui.rs.

pub use super::CPtr;
pub use sdl3_sys::everything::*;

use super::cstr;
pub(crate) use super::from_cstr;
use std::ffi::c_void;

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
    // sdl3-sys declares this one `safe`; the message is copied at once.
    from_cstr(SDL_GetError())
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
    window: Option<CPtr<SDL_Window>>,
) -> bool {
    let (t, m) = (cstr(title), cstr(message));
    // SAFETY: NUL-terminated strings read during the call; NULL or a live window.
    unsafe { SDL_ShowSimpleMessageBox(flags, t.as_ptr(), m.as_ptr(), window.map_or(std::ptr::null_mut(), |w| w.as_ptr())) }
}

// ---- windows ----

pub fn create_window(title: &str, w: i32, h: i32, flags: SDL_WindowFlags) -> Option<CPtr<SDL_Window>> {
    let t = cstr(title);
    // SAFETY: a NUL-terminated title; the window is SDL's until destroy_window.
    CPtr::new(unsafe { SDL_CreateWindow(t.as_ptr(), w, h, flags) })
}

pub fn destroy_window(window: CPtr<SDL_Window>) {
    // SAFETY: a window create_window returned, destroyed once.
    unsafe { SDL_DestroyWindow(window.as_ptr()) }
}

pub fn get_window_size_in_pixels(window: CPtr<SDL_Window>, w: &mut i32, h: &mut i32) -> bool {
    // SAFETY: a live window and two locals to write.
    unsafe { SDL_GetWindowSizeInPixels(window.as_ptr(), w, h) }
}

pub fn get_window_size(window: CPtr<SDL_Window>, w: &mut i32, h: &mut i32) -> bool {
    // SAFETY: a live window and two locals to write.
    unsafe { SDL_GetWindowSize(window.as_ptr(), w, h) }
}

pub fn set_window_size(window: CPtr<SDL_Window>, w: i32, h: i32) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_SetWindowSize(window.as_ptr(), w, h) }
}

pub fn set_window_position(window: CPtr<SDL_Window>, x: i32, y: i32) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_SetWindowPosition(window.as_ptr(), x, y) }
}

pub fn set_window_title(window: CPtr<SDL_Window>, title: &str) -> bool {
    let t = cstr(title);
    // SAFETY: a live window and a NUL-terminated title SDL copies.
    unsafe { SDL_SetWindowTitle(window.as_ptr(), t.as_ptr()) }
}

pub fn set_window_fullscreen(window: CPtr<SDL_Window>, fullscreen: bool) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_SetWindowFullscreen(window.as_ptr(), fullscreen) }
}

pub fn show_window(window: CPtr<SDL_Window>) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_ShowWindow(window.as_ptr()) }
}

pub fn raise_window(window: CPtr<SDL_Window>) -> bool {
    // SAFETY: a live window.
    unsafe { SDL_RaiseWindow(window.as_ptr()) }
}

pub fn get_window_flags(window: CPtr<SDL_Window>) -> SDL_WindowFlags {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowFlags(window.as_ptr()) }
}

pub fn get_window_id(window: CPtr<SDL_Window>) -> SDL_WindowID {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowID(window.as_ptr()) }
}

pub fn get_window_pixel_density(window: CPtr<SDL_Window>) -> f32 {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowPixelDensity(window.as_ptr()) }
}

pub fn get_window_display_scale(window: CPtr<SDL_Window>) -> f32 {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowDisplayScale(window.as_ptr()) }
}

pub fn get_window_properties(window: CPtr<SDL_Window>) -> SDL_PropertiesID {
    // SAFETY: a live window.
    unsafe { SDL_GetWindowProperties(window.as_ptr()) }
}

/// The pointer is SDL's (gui_driver passes it to the Objective-C runtime).
pub fn get_pointer_property(props: SDL_PropertiesID, name: &str, default_value: *mut c_void) -> *mut c_void {
    let n = cstr(name);
    // SAFETY: a NUL-terminated name; the default is only handed back.
    unsafe { SDL_GetPointerProperty(props, n.as_ptr(), default_value) }
}

/// Nim `getMouseFocus() == app.window`: compare the `Option`s.
pub fn get_mouse_focus() -> Option<CPtr<SDL_Window>> {
    // SAFETY: plain call.
    CPtr::new(unsafe { SDL_GetMouseFocus() })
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

pub fn get_display_for_window(window: CPtr<SDL_Window>) -> SDL_DisplayID {
    // SAFETY: a live window.
    unsafe { SDL_GetDisplayForWindow(window.as_ptr()) }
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

/// `MetalView` is `void*`: `None` for NULL.
pub fn metal_create_view(window: CPtr<SDL_Window>) -> Option<CPtr<c_void>> {
    // SAFETY: a live window; the view is SDL's until metal_destroy_view.
    CPtr::new(unsafe { SDL_Metal_CreateView(window.as_ptr()) })
}

pub fn metal_destroy_view(view: CPtr<c_void>) {
    // SAFETY: a view metal_create_view returned, destroyed once.
    unsafe { SDL_Metal_DestroyView(view.as_ptr()) }
}

/// The view's CAMetalLayer, handed on to the Metal presenter.
pub fn metal_get_layer(view: CPtr<c_void>) -> *mut c_void {
    // SAFETY: a live view from metal_create_view.
    unsafe { SDL_Metal_GetLayer(view.as_ptr()) }
}

// ---- OpenGL (presenter_gl.nim) ----

pub fn gl_set_attribute(attr: SDL_GLAttr, value: i32) -> bool {
    // SAFETY: plain call.
    unsafe { SDL_GL_SetAttribute(attr, value) }
}

/// NULL on failure, as the Nim tests (`ctx == nil`).
pub fn gl_create_context(window: CPtr<SDL_Window>) -> SDL_GLContext {
    // SAFETY: a live window created with SDL_WINDOW_OPENGL.
    unsafe { SDL_GL_CreateContext(window.as_ptr()) }
}

pub fn gl_destroy_context(context: SDL_GLContext) -> bool {
    // SAFETY: a context gl_create_context returned (the Nim checks nil
    // first), destroyed once.
    unsafe { SDL_GL_DestroyContext(context) }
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

pub fn gl_swap_window(window: CPtr<SDL_Window>) -> bool {
    // SAFETY: a live window with a current GL context.
    unsafe { SDL_GL_SwapWindow(window.as_ptr()) }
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
    // SAFETY: plain call; SDL's string is copied at once.
    from_cstr(unsafe { SDL_GetKeyName(key) })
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

pub fn open_gamepad(instance_id: SDL_JoystickID) -> Option<CPtr<SDL_Gamepad>> {
    // SAFETY: plain call; the pad is SDL's until close_gamepad.
    CPtr::new(unsafe { SDL_OpenGamepad(instance_id) })
}

pub fn close_gamepad(gamepad: CPtr<SDL_Gamepad>) {
    // SAFETY: a pad open_gamepad returned, closed once.
    unsafe { SDL_CloseGamepad(gamepad.as_ptr()) }
}

pub fn rumble_gamepad(
    gamepad: CPtr<SDL_Gamepad>,
    low_frequency_rumble: u16,
    high_frequency_rumble: u16,
    duration_ms: u32,
) -> bool {
    // SAFETY: a live pad.
    unsafe { SDL_RumbleGamepad(gamepad.as_ptr(), low_frequency_rumble, high_frequency_rumble, duration_ms) }
}

/// gui_driver's virtual pad. SDL reads `desc` (and the strings and
/// callbacks it points to, which gui_driver leaves NULL) during the call.
pub fn attach_virtual_joystick(desc: &SDL_VirtualJoystickDesc) -> SDL_JoystickID {
    // SAFETY: a live, initialised descriptor (SDL_INIT_INTERFACE) read
    // during the call.
    unsafe { SDL_AttachVirtualJoystick(desc) }
}

pub fn detach_virtual_joystick(instance_id: SDL_JoystickID) -> bool {
    // SAFETY: plain call.
    unsafe { SDL_DetachVirtualJoystick(instance_id) }
}

pub fn open_joystick(instance_id: SDL_JoystickID) -> Option<CPtr<SDL_Joystick>> {
    // SAFETY: plain call; the joystick is SDL's until close_joystick.
    CPtr::new(unsafe { SDL_OpenJoystick(instance_id) })
}

pub fn close_joystick(joystick: CPtr<SDL_Joystick>) {
    // SAFETY: a joystick open_joystick returned, closed once.
    unsafe { SDL_CloseJoystick(joystick.as_ptr()) }
}

pub fn set_joystick_virtual_axis(joystick: CPtr<SDL_Joystick>, axis: i32, value: i16) -> bool {
    // SAFETY: a live virtual joystick.
    unsafe { SDL_SetJoystickVirtualAxis(joystick.as_ptr(), axis, value) }
}

pub fn set_joystick_virtual_button(joystick: CPtr<SDL_Joystick>, button: i32, down: bool) -> bool {
    // SAFETY: a live virtual joystick.
    unsafe { SDL_SetJoystickVirtualButton(joystick.as_ptr(), button, down) }
}

// ---- events ----

pub fn poll_event(event: &mut SDL_Event) -> bool {
    // SAFETY: a local event to fill.
    unsafe { SDL_PollEvent(event) }
}

/// SDL copies the event; a text event's `text` must stay valid until it is
/// read back (gui_driver keeps the strings).
pub fn push_event(event: &mut SDL_Event) -> bool {
    // SAFETY: a live event, copied into SDL's queue.
    unsafe { SDL_PushEvent(event) }
}

/// The SDL_Event union's members, read as the Nim reads them
/// (`event.type`, `event.key.key`): `event.type_()`, `event.key().key`.
/// Check `type_()` first, as the Nim does. The `_mut` forms are for the
/// events gui_driver builds (`e.key.type = ...`).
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
    fn drop(&self) -> &SDL_DropEvent;
    fn text(&self) -> &SDL_TextInputEvent;
    fn key_mut(&mut self) -> &mut SDL_KeyboardEvent;
    fn window_mut(&mut self) -> &mut SDL_WindowEvent;
    fn motion_mut(&mut self) -> &mut SDL_MouseMotionEvent;
    fn button_mut(&mut self) -> &mut SDL_MouseButtonEvent;
    fn wheel_mut(&mut self) -> &mut SDL_MouseWheelEvent;
    fn drop_mut(&mut self) -> &mut SDL_DropEvent;
    fn text_mut(&mut self) -> &mut SDL_TextInputEvent;
    fn quit_mut(&mut self) -> &mut SDL_QuitEvent;
    /// Nim `$evt.drop.data` (SDL owns the string).
    fn drop_data(&self) -> String;
}

impl EventExt for SDL_Event {
    fn type_(&self) -> SDL_EventType {
        // SAFETY: every member starts with the Uint32 type.
        SDL_EventType(unsafe { self.r#type })
    }
    fn key(&self) -> &SDL_KeyboardEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.key }
    }
    fn window(&self) -> &SDL_WindowEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.window }
    }
    fn gdevice(&self) -> &SDL_GamepadDeviceEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.gdevice }
    }
    fn gbutton(&self) -> &SDL_GamepadButtonEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.gbutton }
    }
    fn gaxis(&self) -> &SDL_GamepadAxisEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.gaxis }
    }
    fn motion(&self) -> &SDL_MouseMotionEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.motion }
    }
    fn button(&self) -> &SDL_MouseButtonEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.button }
    }
    fn wheel(&self) -> &SDL_MouseWheelEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.wheel }
    }
    fn drop(&self) -> &SDL_DropEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.drop }
    }
    fn text(&self) -> &SDL_TextInputEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.text }
    }
    fn key_mut(&mut self) -> &mut SDL_KeyboardEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &mut self.key }
    }
    fn window_mut(&mut self) -> &mut SDL_WindowEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &mut self.window }
    }
    fn motion_mut(&mut self) -> &mut SDL_MouseMotionEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &mut self.motion }
    }
    fn button_mut(&mut self) -> &mut SDL_MouseButtonEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &mut self.button }
    }
    fn wheel_mut(&mut self) -> &mut SDL_MouseWheelEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &mut self.wheel }
    }
    fn drop_mut(&mut self) -> &mut SDL_DropEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &mut self.drop }
    }
    fn text_mut(&mut self) -> &mut SDL_TextInputEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &mut self.text }
    }
    fn quit_mut(&mut self) -> &mut SDL_QuitEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &mut self.quit }
    }
    fn drop_data(&self) -> String {
        // SAFETY: as drop(); `data` is NULL or SDL's NUL-terminated string,
        // valid while the event is being handled.
        from_cstr(unsafe { self.drop.data })
    }
}
