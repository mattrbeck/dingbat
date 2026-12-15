//! The local civil time of a Unix time, as Nim's std/times `local` reads it:
//! `localtime_r` on Unix, the C runtime's `_localtime64_s` on Windows (what
//! MinGW's `localtime_s` calls). The RTCs' zone, the save-state slot times
//! and screenshot names all come from here.

/// Year, month 1-12, day, hour, minute, second.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LocalTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub min: i32,
    pub sec: i32,
}

#[cfg(unix)]
pub fn local_time(unix: i64) -> Option<LocalTime> {
    let t: libc::time_t = unix as libc::time_t;
    // SAFETY: an all-zero `tm` is a valid out-parameter for localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to locals that outlive the call;
    // localtime_r is the thread-safe form.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return None;
    }
    Some(LocalTime {
        year: tm.tm_year + 1900,
        month: tm.tm_mon + 1,
        day: tm.tm_mday,
        hour: tm.tm_hour,
        min: tm.tm_min,
        sec: tm.tm_sec,
    })
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct Tm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
}

#[cfg(windows)]
unsafe extern "C" {
    fn _localtime64_s(tm: *mut Tm, time: *const i64) -> i32;
}

#[cfg(windows)]
pub fn local_time(unix: i64) -> Option<LocalTime> {
    let mut tm = Tm::default();
    // SAFETY: both pointers are to locals that outlive the call; the
    // function fills `tm` and returns 0, or an errno and leaves it.
    if unsafe { _localtime64_s(&mut tm, &unix) } != 0 {
        return None;
    }
    Some(LocalTime {
        year: tm.tm_year + 1900,
        month: tm.tm_mon + 1,
        day: tm.tm_mday,
        hour: tm.tm_hour,
        min: tm.tm_min,
        sec: tm.tm_sec,
    })
}

#[cfg(not(any(unix, windows)))]
pub fn local_time(_unix: i64) -> Option<LocalTime> {
    None
}

/// `unix` in UTC: what a failed `local_time` falls back to.
pub fn utc_time(unix: i64) -> LocalTime {
    let days = unix.div_euclid(86400);
    let rem = unix.rem_euclid(86400);
    // civil_from_days (proleptic Gregorian)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    LocalTime {
        year: y as i32,
        month: m as i32,
        day: d as i32,
        hour: (rem / 3600) as i32,
        min: ((rem % 3600) / 60) as i32,
        sec: (rem % 60) as i32,
    }
}

/// Local time, else UTC.
pub fn local_or_utc(unix: i64) -> LocalTime {
    local_time(unix).unwrap_or_else(|| utc_time(unix))
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
