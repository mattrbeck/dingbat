//! gui_driver.nim's Objective-C runtime calls (macOS): sel_registerName and
//! objc_msgSend cast to the three signatures it sends with. Owner: bucket
//! D2. The receivers are NSWindow pointers from SDL's window properties.

#[cfg(target_os = "macos")]
use std::ffi::{c_char, c_void};

#[cfg(target_os = "macos")]
mod c {
    use super::*;
    #[link(name = "objc")]
    unsafe extern "C" {
        pub fn sel_registerName(name: *const c_char) -> *mut c_void;
        pub fn objc_msgSend();
    }
}

/// A selector (SEL).
#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
pub struct Sel(*mut c_void);

#[cfg(target_os = "macos")]
pub fn sel_registerName(name: &str) -> Sel {
    let n = super::cstr(name);
    // SAFETY: a NUL-terminated name; the runtime interns it.
    Sel(unsafe { c::sel_registerName(n.as_ptr()) })
}

/// `cast[proc (self, op, arg: pointer) {.cdecl.}](objc_msgSend)(self, op, arg)`.
/// `self_`: a live object (the NSWindow SDL reports).
#[cfg(target_os = "macos")]
pub fn objc_msgSend_ptr(self_: *mut c_void, op: Sel, arg: *mut c_void) {
    type Send = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
    // SAFETY: objc_msgSend called with the method's own signature (one
    // object argument, no result), on a live receiver.
    unsafe { std::mem::transmute::<unsafe extern "C" fn(), Send>(c::objc_msgSend)(self_, op.0, arg) }
}

/// `cast[proc (self, op: pointer; level: int) {.cdecl.}](objc_msgSend)(...)`.
#[cfg(target_os = "macos")]
pub fn objc_msgSend_int(self_: *mut c_void, op: Sel, level: isize) {
    type SetLevel = unsafe extern "C" fn(*mut c_void, *mut c_void, isize);
    // SAFETY: as above, with one NSInteger argument.
    unsafe { std::mem::transmute::<unsafe extern "C" fn(), SetLevel>(c::objc_msgSend)(self_, op.0, level) }
}

/// `cast[proc (self, op: pointer) {.cdecl.}](objc_msgSend)(self, op)`.
#[cfg(target_os = "macos")]
pub fn objc_msgSend0(self_: *mut c_void, op: Sel) {
    type Send0 = unsafe extern "C" fn(*mut c_void, *mut c_void);
    // SAFETY: as above, with no arguments.
    unsafe { std::mem::transmute::<unsafe extern "C" fn(), Send0>(c::objc_msgSend)(self_, op.0) }
}
