//! The host's local time zone for the cores' RTCs: Nim's cores read it from
//! std/times (`localtime`); the Rust core asks the host through a hook.

/// Nim std/times' local offset, as rtc_calendar's `local_zone_offset`
/// returns it: the local civil time of `unix` read back as if UTC, minus
/// `unix` (what `-local(fromUnix(unix)).utcOffset` computes); 0 if
/// localtime fails, as std/times.
#[cfg(unix)]
fn host_local_zone_offset(unix: i64) -> i64 {
    let t: libc::time_t = unix as libc::time_t;
    // SAFETY: an all-zero `tm` is a valid out-parameter for localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to locals that outlive the call;
    // localtime_r is the thread-safe form.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return 0;
    }
    use dingbat_core::gba::rtc_calendar::days_from_civil;
    let adj = days_from_civil(tm.tm_year as i64 + 1900, tm.tm_mon as i64 + 1, tm.tm_mday as i64) * 86400
        + tm.tm_hour as i64 * 3600
        + tm.tm_min as i64 * 60
        + tm.tm_sec as i64;
    adj - unix
}

/// Installs the hook on this thread (the one that runs the cores).
pub fn host_time_install() {
    #[cfg(unix)]
    dingbat_core::gba::rtc_calendar::set_local_zone_offset_hook(Some(host_local_zone_offset));
    // PORT: no libc on Windows here: the RTCs run on UTC there.
}
