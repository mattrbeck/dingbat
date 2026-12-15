//! The host's local time zone for the cores' RTCs: Nim's cores read it from
//! std/times (`localtime`); the Rust core asks the host through a hook.

use super::localtime::local_time;

/// Nim std/times' local offset, as rtc_calendar's `local_zone_offset`
/// returns it: the local civil time of `unix` read back as if UTC, minus
/// `unix` (what `-local(fromUnix(unix)).utcOffset` computes); 0 if
/// localtime fails, as std/times.
fn host_local_zone_offset(unix: i64) -> i64 {
    let Some(t) = local_time(unix) else {
        return 0;
    };
    use dingbat_core::gba::rtc_calendar::days_from_civil;
    let adj = days_from_civil(t.year as i64, t.month as i64, t.day as i64) * 86400
        + t.hour as i64 * 3600
        + t.min as i64 * 60
        + t.sec as i64;
    adj - unix
}

/// Installs the hook on this thread (the one that runs the cores).
pub fn host_time_install() {
    dingbat_core::gba::rtc_calendar::set_local_zone_offset_hook(Some(host_local_zone_offset));
}
