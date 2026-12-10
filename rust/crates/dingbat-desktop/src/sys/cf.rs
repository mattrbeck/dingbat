//! window_restore.nim's CoreFoundation preferences calls. Owner: bucket D2.

use std::ffi::{c_char, c_void};
use std::ptr::{NonNull, null};

pub const kCFStringEncodingUTF8: u32 = 0x08000100;

mod c {
    use super::*;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        pub static kCFPreferencesCurrentApplication: *const c_void;
        pub fn CFStringCreateWithCString(alloc: *const c_void, cStr: *const c_char, encoding: u32) -> *const c_void;
        pub fn CFPreferencesGetAppBooleanValue(
            key: *const c_void,
            applicationID: *const c_void,
            keyExistsAndHasValidFormat: *mut u8,
        ) -> u8;
        pub fn CFRelease(cf: *const c_void);
    }
}

/// A CoreFoundation object the caller owns (a Create call's result) or a
/// constant CF keeps (kCFPreferencesCurrentApplication).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CFTypeRef(NonNull<c_void>);

pub fn kCFPreferencesCurrentApplication() -> CFTypeRef {
    // SAFETY: a constant CFString the framework defines and never frees.
    CFTypeRef(NonNull::new(unsafe { c::kCFPreferencesCurrentApplication } as *mut c_void).expect("CF constant"))
}

/// `alloc` is always nil (the default allocator) in the Nim: dropped.
/// `None` where CF returns NULL.
pub fn CFStringCreateWithCString(c_str: &str, encoding: u32) -> Option<CFTypeRef> {
    let s = super::cstr(c_str);
    // SAFETY: a NUL-terminated string CF copies; NULL allocator = default.
    NonNull::new(unsafe { c::CFStringCreateWithCString(null(), s.as_ptr(), encoding) } as *mut c_void).map(CFTypeRef)
}

pub fn CFPreferencesGetAppBooleanValue(
    key: CFTypeRef,
    application_id: CFTypeRef,
    key_exists_and_has_valid_format: &mut u8,
) -> u8 {
    // SAFETY: two live CFStrings and a local to write.
    unsafe {
        c::CFPreferencesGetAppBooleanValue(key.0.as_ptr(), application_id.0.as_ptr(), key_exists_and_has_valid_format)
    }
}

/// Takes the reference: the caller's copy is gone after this.
pub fn CFRelease(cf: CFTypeRef) {
    // SAFETY: an object the caller owns (from a Create call), released once.
    unsafe { c::CFRelease(cf.0.as_ptr()) }
}
