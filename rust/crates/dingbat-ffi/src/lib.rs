//! The C ABI the Nim build links while the port is in progress. This crate is
//! the only place `unsafe` is allowed: it turns raw pointers into slices at the
//! boundary and hands everything else to safe code in `dingbat-core`.
//!
//! Conventions:
//! - every export is `dbr_*`, `extern "C"`, and never unwinds (panic = abort);
//! - input bytes come as (ptr, len) and are only read for the call's duration;
//! - output bytes go back as an owned `DbrBuf` the caller frees with
//!   `dbr_buf_free`, so neither side frees the other allocator's memory.

use dingbat_core::common::lz4;

/// An owned byte buffer handed across the boundary.
pub struct DbrBuf(Vec<u8>);

fn buf_out(v: Vec<u8>) -> *mut DbrBuf {
    Box::into_raw(Box::new(DbrBuf(v)))
}

/// The one raw-pointer read in the crate.
///
/// # Safety
/// `p` must point at `len` readable bytes that stay unchanged for `'a`, or
/// `len` must be 0.
unsafe fn bytes_in<'a>(p: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || p.is_null() {
        &[]
    } else {
        // SAFETY: the caller's contract above.
        unsafe { core::slice::from_raw_parts(p, len) }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn dbr_buf_ptr(b: Option<&DbrBuf>) -> *const u8 {
    b.map_or(core::ptr::null(), |b| b.0.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn dbr_buf_len(b: Option<&DbrBuf>) -> usize {
    b.map_or(0, |b| b.0.len())
}

/// # Safety
/// `b` must be a pointer a `dbr_*` call returned, freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_buf_free(b: *mut DbrBuf) {
    if !b.is_null() {
        // SAFETY: the caller's contract above.
        drop(unsafe { Box::from_raw(b) });
    }
}

/// # Safety
/// (`src`, `len`) must be readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_lz4_compress(src: *const u8, len: usize) -> *mut DbrBuf {
    // SAFETY: the caller's contract above.
    let s = unsafe { bytes_in(src, len) };
    buf_out(lz4::lz4_compress(s))
}

/// Null on a malformed block; `*err` then holds 1..3 (`Lz4Error` order).
///
/// # Safety
/// (`src`, `len`) must be readable bytes; `err` null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbr_lz4_decompress(
    src: *const u8,
    len: usize,
    hint: usize,
    err: Option<&mut i32>,
) -> *mut DbrBuf {
    // SAFETY: the caller's contract above.
    let s = unsafe { bytes_in(src, len) };
    match lz4::lz4_decompress(s, hint) {
        Ok(v) => buf_out(v),
        Err(e) => {
            if let Some(err) = err {
                *err = e as i32 + 1;
            }
            core::ptr::null_mut()
        }
    }
}
