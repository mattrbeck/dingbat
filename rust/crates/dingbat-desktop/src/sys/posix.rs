//! The std/posix calls tests/desktop_persist_test.nim makes to cut a write
//! short part way (RLIMIT_FSIZE, with SIGXFSZ ignored so the write fails
//! with EFBIG instead of killing the process). Unix only. Owner: bucket D3.
#![allow(dead_code)]

pub use libc::{RLIMIT_FSIZE, SIGXFSZ, rlim_t, rlimit as RLimit};

/// `signal(sig, SIG_IGN)`.
pub fn signal_ign(sig: i32) {
    // SAFETY: installs the SIG_IGN disposition; no handler code runs.
    unsafe {
        libc::signal(sig, libc::SIG_IGN);
    }
}

/// `getrlimit(resource, old)`; -1 on failure (`old` untouched).
pub fn getrlimit(resource: i32, old: &mut RLimit) -> i32 {
    // SAFETY: `old` is a valid struct rlimit to fill.
    unsafe { libc::getrlimit(resource as _, old) }
}

/// `setrlimit(resource, lim)`; -1 on failure.
pub fn setrlimit(resource: i32, lim: &RLimit) -> i32 {
    // SAFETY: `lim` is a valid struct rlimit, read only.
    unsafe { libc::setrlimit(resource as _, lim) }
}
