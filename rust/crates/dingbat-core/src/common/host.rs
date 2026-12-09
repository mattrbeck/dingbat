//! What the cores ask of the machine they run on. Nim reads `std/times`
//! directly; here the clock is one function so a front end (or a test) can
//! pin it.

use std::cell::Cell;

thread_local! {
    static NOW_OVERRIDE: Cell<Option<i64>> = const { Cell::new(None) };
}

/// Unix time in seconds (Nim: `getTime().toUnix()`).
pub fn unix_now() -> i64 {
    if let Some(t) = NOW_OVERRIDE.get() {
        return t;
    }
    // The bare wasm target has no clock: the page pins the time each frame.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        0
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    }
}

/// Pins `unix_now` (None releases it).
pub fn set_unix_now_override(t: Option<i64>) {
    NOW_OVERRIDE.set(t);
}

/// Unix time as (seconds, nanoseconds within the second) (Nim: `getTime()`
/// with `.toUnix` and `.nanosecond`). A pinned clock reads as a whole second.
pub fn unix_now_parts() -> (i64, u32) {
    if let Some(t) = NOW_OVERRIDE.get() {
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
