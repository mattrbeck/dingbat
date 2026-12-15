//! gui_driver.nim's Objective-C runtime calls (macOS): messages to the
//! window's NSWindow, objc_msgSend cast to each one's signature. Owner:
//! bucket D2.

use std::ffi::{c_char, c_void};

use super::sdl::{Window, cocoa_window};

mod c {
    use super::*;
    #[link(name = "objc")]
    unsafe extern "C" {
        pub fn sel_registerName(name: *const c_char) -> *mut c_void;
        pub fn objc_msgSend();
    }
}

fn sel(name: &str) -> *mut c_void {
    let n = super::cstr(name);
    // SAFETY: a NUL-terminated name; the runtime interns it.
    unsafe { c::sel_registerName(n.as_ptr()) }
}

/// `[nswindow toggleFullScreen:nil]`; false if the window has no NSWindow.
pub fn ns_window_toggle_fullscreen(window: &Window) -> bool {
    let ns = cocoa_window(window);
    if ns.is_null() {
        return false;
    }
    type Send = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
    // SAFETY: objc_msgSend with the method's own signature (one object
    // argument, no result) on the window's live NSWindow.
    unsafe { std::mem::transmute::<unsafe extern "C" fn(), Send>(c::objc_msgSend)(ns, sel("toggleFullScreen:"), std::ptr::null_mut()) }
    true
}

/// `[nswindow setLevel:level]` then `[nswindow orderFrontRegardless]`;
/// false if the window has no NSWindow.
pub fn ns_window_float(window: &Window, level: isize) -> bool {
    let ns = cocoa_window(window);
    if ns.is_null() {
        return false;
    }
    type SetLevel = unsafe extern "C" fn(*mut c_void, *mut c_void, isize);
    type Send0 = unsafe extern "C" fn(*mut c_void, *mut c_void);
    // SAFETY: as above: one NSInteger argument, then none.
    unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), SetLevel>(c::objc_msgSend)(ns, sel("setLevel:"), level);
        std::mem::transmute::<unsafe extern "C" fn(), Send0>(c::objc_msgSend)(ns, sel("orderFrontRegardless"));
    }
    true
}
