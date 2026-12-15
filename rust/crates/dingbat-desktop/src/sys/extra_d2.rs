//! Bucket D2's ImGui/SDL wrappers that D1's imgui.rs/sdl.rs do not have yet
//! (rust/DESKTOP_SPLIT.md, "Who writes which sys/ file"). Re-exported from
//! both sys::imgui and sys::sdl. Grep sys/ before adding one; mark SDL ones
//! #[cfg(feature = "sdl")].
#[allow(unused_imports)]
use super::imgui::*;
#[cfg(feature = "sdl")]
#[allow(unused_imports)]
use super::sdl::*;

#[allow(unused_imports)]
use super::{CPtr, cstr, from_cstr};
#[allow(unused_imports)]
use std::ffi::c_void;

mod sealed {
    pub trait Sealed {}
    impl Sealed for [u8] {}
    impl Sealed for [u16] {}
    impl Sealed for [u32] {}
}

/// Pixels handed to a texture upload (the Nim's `pointer`): a slice of
/// bytes, BGR555 words or RGBA8 words. The wrappers check its byte length
/// against what C reads.
pub trait PixelSlice: sealed::Sealed {
    fn byte_len(&self) -> usize;
    fn ptr(&self) -> *const c_void;
}

impl PixelSlice for [u8] {
    fn byte_len(&self) -> usize {
        self.len()
    }
    fn ptr(&self) -> *const c_void {
        self.as_ptr() as *const c_void
    }
}

impl PixelSlice for [u16] {
    fn byte_len(&self) -> usize {
        self.len() * 2
    }
    fn ptr(&self) -> *const c_void {
        self.as_ptr() as *const c_void
    }
}

impl PixelSlice for [u32] {
    fn byte_len(&self) -> usize {
        self.len() * 4
    }
    fn ptr(&self) -> *const c_void {
        self.as_ptr() as *const c_void
    }
}

/// Nim `now()` (std/times, local time) as (year, month, day, hour, minute,
/// second), for save_screenshot's `format("yyyyMMdd-HHmmss")`.
pub fn local_now_ymdhms() -> (i32, i32, i32, i32, i32, i32) {
    let t = super::localtime::local_or_utc(super::localtime::unix_now());
    (t.year, t.month, t.day, t.hour, t.min, t.sec)
}
