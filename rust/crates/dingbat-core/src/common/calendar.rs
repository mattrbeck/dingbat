//! Calendar arithmetic shared by the cores' clocks. Clock values are
//! "calendar seconds": a date and time read as a UTC civil time, counted from
//! 1970-01-01.

use std::sync::RwLock;

pub const CAL_2000_01_01: i64 = 946_684_800i64;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct CalendarTime {
    pub year: isize,
    pub month: isize,
    pub day: isize,
    pub hour: isize,
    pub minute: isize,
    pub second: isize,
    pub weekday: isize,
}

// ---- BCD ----

pub fn bcd(v: isize) -> u8 {
    ((((v / 10) % 10) << 4) as u8) | ((v % 10) as u8)
}

pub fn from_bcd(b: u8) -> isize {
    let hi = (b >> 4) as isize;
    let lo = (b & 0x0F) as isize;
    if hi > 9 || lo > 9 { -1 } else { hi * 10 + lo }
}

// ---- Calendar arithmetic ----

pub fn is_leap(year: isize) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Days in `month` (1..=12) of a leap year or a common one.
pub fn month_days(month: isize, leap: bool) -> isize {
    match month {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub fn days_in_month(year: isize, month: isize) -> isize {
    month_days(month, is_leap(year))
}

// Civil date <-> days since 1970-01-01, in the proleptic Gregorian calendar.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// (year, month, day) of a day count from 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (if m <= 2 { 1 } else { 0 });
    (y, m, d)
}

pub fn to_calendar_seconds(year: isize, month: isize, day: isize, hour: isize, minute: isize, second: isize) -> i64 {
    days_from_civil(year as i64, month as i64, day as i64) * 86400
        + hour as i64 * 3600
        + minute as i64 * 60
        + second as i64
}

pub fn from_calendar_seconds(s: i64) -> CalendarTime {
    let days = s.div_euclid(86400);
    let secs = s.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    CalendarTime {
        year: y as isize,
        month: m as isize,
        day: d as isize,
        hour: (secs / 3600) as isize,
        minute: ((secs / 60) % 60) as isize,
        second: (secs % 60) as isize,
        // 1970-01-01 was a Thursday; 0 = Sunday
        weekday: (days + 4).rem_euclid(7) as isize,
    }
}

pub fn calendar_weekday(s: i64) -> isize {
    from_calendar_seconds(s).weekday
}

/// Rust's std cannot read the host's time zone, so a host installs a hook
/// (unix seconds -> seconds to add for local civil time). None = UTC (0).
/// Process-wide: a core on any thread sees the hook its host installed.
type ZoneOffsetHook = fn(i64) -> i64;
static LOCAL_ZONE_OFFSET_HOOK: RwLock<Option<ZoneOffsetHook>> = RwLock::new(None);

/// Installs (or with None removes) the host's UTC-offset hook.
pub fn set_local_zone_offset_hook(f: Option<ZoneOffsetHook>) {
    *LOCAL_ZONE_OFFSET_HOOK.write().unwrap_or_else(|e| e.into_inner()) = f;
}

pub fn local_zone_offset(unix: i64) -> i64 {
    // through the host hook; 0 (UTC) when none is installed.
    let hook = *LOCAL_ZONE_OFFSET_HOOK.read().unwrap_or_else(|e| e.into_inner());
    match hook {
        Some(f) => f(unix),
        None => 0,
    }
}

// ---- Hour registers ----
// The Seiko RTCs keep the hour in BCD with a PM flag: the GBA cart's S-3511A
// in bit 7, the DS's in bit 6.

/// The hour register for a 24-hour value: the PM flag reads 1 for 12..23
/// o'clock in both modes; in 12-hour mode the field is 00..11 ("12 o'clock is
/// 00h").
pub fn hour_to_register(h: isize, h24: bool, pm_bit: u8) -> u8 {
    let pm = if h >= 12 { pm_bit } else { 0u8 };
    if h24 { bcd(h) | pm } else { bcd(h % 12) | pm }
}

/// The hour a register write sets, 0..=23: 24-hour mode takes 00..23 and
/// ignores PM, 12-hour mode 00..11 plus PM; anything else becomes 00.
pub fn hour_from_register(raw: u8, h24: bool, pm_bit: u8) -> isize {
    let h = from_bcd(raw & 0x3F);
    if h24 {
        if !(0..=23).contains(&h) { 0 } else { h }
    } else {
        let base = if !(0..=11).contains(&h) { 0 } else { h };
        if (raw & pm_bit) != 0 { base + 12 } else { base }
    }
}
