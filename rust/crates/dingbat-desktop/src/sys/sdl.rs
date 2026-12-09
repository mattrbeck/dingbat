//! Safe wrappers for the SDL 3 calls the Nim makes. Names: the Nim sdl3
//! package's spelling (`SDL_` dropped, first letter lower case) in snake
//! case: `createWindow` -> `create_window`, `metal_CreateView` ->
//! `metal_create_view`. Arguments in C order; Nim `var` out-parameters are
//! `&mut`. Types and constants keep their C names from sdl3-sys
//! (`SDL_Event`, `SDL_EVENT_QUIT`, `SDL_WINDOW_RESIZABLE`): the Nim's
//! `EVENT_QUIT` is `SDL_EVENT_QUIT` here. Hint names are `&str` consts
//! under the Nim's names (`HINT_*`).
//!
//! Front-end code does `use crate::sys::sdl::*;`. The raw functions come
//! along with sdl3-sys's types but are `unsafe`, which the front-end
//! modules forbid: calling one is a compile error, the cue to add a wrapper.
//!
//! Owner: bucket D1 (DESKTOP_SPLIT.md), as for imgui.rs.

pub use sdl3_sys::everything::*;
pub use super::CPtr;

use super::{cstr, from_cstr};

// Other buckets' wrappers (extra_dN.rs), so one glob import finds them all.
pub use super::extra_d2::*;
pub use super::extra_d3::*;
pub use super::extra_d4::*;
pub use super::extra_d5::*;
pub use super::extra_d6::*;

// ---- hints (the Nim's HINT_* constants) ----

pub const HINT_VIDEO_DRIVER: &str = "SDL_VIDEO_DRIVER";
pub const HINT_AUDIO_DRIVER: &str = "SDL_AUDIO_DRIVER";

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

// ---- events ----

pub fn poll_event(event: &mut SDL_Event) -> bool {
    // SAFETY: a local event to fill.
    unsafe { SDL_PollEvent(event) }
}

/// The SDL_Event union's members, read as the Nim reads them
/// (`event.type`, `event.key.key`): `event.type_()`, `event.key().key`.
/// Check `type_()` first, as the Nim does.
pub trait EventExt {
    fn type_(&self) -> u32;
    fn key(&self) -> &SDL_KeyboardEvent;
    fn window(&self) -> &SDL_WindowEvent;
}

impl EventExt for SDL_Event {
    fn type_(&self) -> u32 {
        // SAFETY: every member starts with the Uint32 type.
        unsafe { self.r#type }
    }
    fn key(&self) -> &SDL_KeyboardEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.key }
    }
    fn window(&self) -> &SDL_WindowEvent {
        // SAFETY: plain-data member; any bit pattern is a valid value.
        unsafe { &self.window }
    }
}
