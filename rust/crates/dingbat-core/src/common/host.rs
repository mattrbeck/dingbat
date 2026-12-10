//! What the cores ask of the machine they run on. Nim reads `std/times`
//! directly; here the clock is one function so a front end (or a test) can
//! pin it.
//!
//! Host settings are process-wide, as Nim's globals are: a machine stepped on
//! a thread other than the one that set them sees them too.

use std::sync::atomic::{AtomicI64, Ordering};

/// An `i64` setting shared by every thread, read and written like a `Cell`.
pub struct SharedI64(AtomicI64);

impl SharedI64 {
    pub const fn new(v: i64) -> Self {
        SharedI64(AtomicI64::new(v))
    }
    #[inline]
    pub fn get(&self) -> i64 {
        self.0.load(Ordering::Relaxed)
    }
    #[inline]
    pub fn set(&self, v: i64) {
        self.0.store(v, Ordering::Relaxed)
    }
}

// i64::MIN stands for "not pinned": no host clock reads it.
const NOT_PINNED: i64 = i64::MIN;
static NOW_OVERRIDE: SharedI64 = SharedI64::new(NOT_PINNED);

fn pinned_now() -> Option<i64> {
    let t = NOW_OVERRIDE.get();
    if t == NOT_PINNED { None } else { Some(t) }
}

/// Unix time in seconds (Nim: `getTime().toUnix()`).
pub fn unix_now() -> i64 {
    if let Some(t) = pinned_now() {
        return t;
    }
    // The bare wasm target has no clock: the page pins the time each frame.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        0
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
    }
}

/// Pins `unix_now` (None releases it).
pub fn set_unix_now_override(t: Option<i64>) {
    NOW_OVERRIDE.set(t.unwrap_or(NOT_PINNED));
}

/// Unix time as (seconds, nanoseconds within the second) (Nim: `getTime()`
/// with `.toUnix` and `.nanosecond`). A pinned clock reads as a whole second.
pub fn unix_now_parts() -> (i64, u32) {
    if let Some(t) = pinned_now() {
        return (t, 0);
    }
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        (0, 0)
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_nanos()))
    }
}
