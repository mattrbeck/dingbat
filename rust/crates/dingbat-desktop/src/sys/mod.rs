//! The desktop's C boundary: the only place in the crate with `unsafe`.
//! Every other module starts with `#![forbid(unsafe_code)]` and calls the
//! safe wrappers here, which keep the C function's name (ImGui) or the Nim
//! binding's name in snake case (SDL) and its argument order
//! (rust/DESKTOP_SPLIT.md, "The binding layer").
//!
//! Each file has one owner; see DESKTOP_SPLIT.md for who writes which.
#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code)]
#![allow(clippy::all)]

use std::ffi::CString;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;

// Generated (rust/tools/gen-cimgui); never edited by hand.
#[cfg(feature = "imgui")]
#[allow(warnings, unsafe_op_in_unsafe_fn)]
mod cimgui_fns;
#[cfg(feature = "imgui")]
#[allow(warnings, unsafe_op_in_unsafe_fn)]
pub mod cimgui_types;
#[cfg(feature = "imgui")]
pub mod extra_d2;
#[cfg(feature = "imgui")]
pub mod extra_d3;
#[cfg(feature = "imgui")]
pub mod extra_d4;
#[cfg(feature = "imgui")]
pub mod extra_d5;
#[cfg(feature = "imgui")]
pub mod extra_d6;
#[cfg(feature = "imgui")]
pub mod imgui;

#[cfg(feature = "sdl")]
pub mod imgui_sdl3;
#[cfg(feature = "sdl")]
pub mod sdl;

#[cfg(feature = "sdl")]
pub mod audio;
#[cfg(all(feature = "sdl", any(not(target_os = "macos"), feature = "opengl")))]
pub mod gl;
#[cfg(all(feature = "sdl", target_os = "macos", not(feature = "opengl")))]
pub mod metal;
#[cfg(all(feature = "gui_driver", target_os = "macos"))]
pub mod objc;

#[cfg(target_os = "macos")]
pub mod cf;
pub mod host_time;
pub mod localtime;
pub mod net;
pub mod rtc;
// D3: desktop_persist_test's rlimit/signal calls (headless, so not extra_d3)
#[cfg(unix)]
pub mod posix;

/// A pointer C hands out and keeps owning (`ImGuiIO*`, `ImGuiStyle*`,
/// `ImGuiViewport*`, `ImFont*`, `ImDrawList*`): what Nim holds as
/// `ptr T`. Copyable like the Nim pointer; every field access goes through
/// the pointer afresh (`io.WantCaptureKeyboard` after `igNewFrame()` reads
/// the new value). Never keep a `&`/`&mut` taken from one across a call
/// into C.
pub struct CPtr<T>(NonNull<T>);

// Not derived: a derive would need T: Copy, and the opaque C types
// (SDL_Window, SDL_Joystick, c_void) are not.
impl<T> Clone for CPtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for CPtr<T> {}
impl<T> PartialEq for CPtr<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl<T> Eq for CPtr<T> {}

impl<T> CPtr<T> {
    /// `None` for a NULL pointer (Nim's `== nil`).
    pub(crate) fn new(p: *mut T) -> Option<Self> {
        NonNull::new(p).map(CPtr)
    }
    pub(crate) fn as_ptr(self) -> *mut T {
        self.0.as_ptr()
    }
}

impl<T> Deref for CPtr<T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: the pointer came non-null from the C library, which keeps
        // the object alive for as long as its context (the app's lifetime);
        // the reference lives for one expression.
        unsafe { self.0.as_ref() }
    }
}

impl<T> DerefMut for CPtr<T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as for deref; single-threaded, and no other Rust reference
        // to the object is held across this one.
        unsafe { self.0.as_mut() }
    }
}

/// A Rust string as C reads `cstring(s)`: up to the first NUL.
pub(crate) fn cstr(s: &str) -> CString {
    let b = s.as_bytes();
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    CString::new(&b[..n]).unwrap()
}

/// A C string the library owns, copied (Nim's `$p`); "" for NULL.
///
/// # Safety
/// `p` is NULL or a live NUL-terminated string.
pub(crate) unsafe fn from_cstr(p: *const std::ffi::c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise.
    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()
}
