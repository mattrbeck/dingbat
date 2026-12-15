//! Port of `src/dingbat/gba/rtc_calendar.nim`: S-3511A calendar rules and the
//! battery-save RTC trailer. Clock values are "calendar seconds": the chip's
//! date and time read as a UTC civil time, counted from 1970-01-01.
//! `CalendarTime` and `TrailerClock` are in types.rs. Year register 00..99 is
//! 2000..2099 (S-3511A datasheet Rev. 1.4: the auto calendar runs "till
//! 2,099"); other years show as `year % 100`. Clock policy and the trailer
//! format: docs/dev/gba-rtc.md.

use super::*;
use std::sync::RwLock;

// FlashGBX's RTC battery backup: chip bytes, then the cart's 7 date/time bytes
// as read, the status register and the u64 LE unix time of the read
// (FlashGBX LK_Device.py `_BackupRestoreRAM`, Mapper.py `AGB_GPIO.ReadRTC`).
// Proposed for emulators in mGBA issue #2431; mGBA reads it since 0.10.
pub const RTC_TRAILER_LEN: usize = 16;
// Older FlashGBX writes 0x01 in the status byte (mGBA issue #2431); FlashGBX's
// own restore maps it to 0x40.
pub const RTC_TRAILER_CONTROL_FILLER: u8 = 0x01u8;
// Datasheet 2.2: B6 12/24, B5 INTAE, B3 INTME, B1 INTFE are R/W; B7 POWER is
// read-only; B4, B2, B0 ignore writes and read 0.
pub const S3511_STATUS_RW_BITS: u8 = 0x6Au8;
pub const S3511_STATUS_24H: u8 = 0x40u8;
pub const CAL_2000_01_01: i64 = 946_684_800i64;
// ~36,800 AD; a larger latch is noise, not a clock reading.
pub const MAX_PLAUSIBLE_LATCH: i64 = 1i64 << 40;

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

pub fn days_in_month(year: isize, month: isize) -> isize {
    match month {
        2 => {
            if is_leap(year) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

// Nim goes through std/times (`dateTime(..., zone = utc()).toTime
// .toUnix` and `utc(fromUnix(s))`); these two are that conversion for the
// proleptic Gregorian calendar, which is what std/times uses.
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

/// Rust's std cannot read the host's time zone. Nim's
/// `local_zone_offset` asks std/times; here a host installs a hook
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

// ---- S-3511A register semantics ----

/// The hour register for a 24-hour value. Datasheet Table 11 *1 / GBATEK:
/// bit 7 (PM) reads 1 for 12..23 o'clock in both modes; in 12-hour mode the
/// field is 00..11 ("12 o'clock is 00h").
pub fn register_hour(h: isize, status: u8) -> u8 {
    let pm = if h >= 12 { 0x80u8 } else { 0u8 };
    if (status & S3511_STATUS_24H) != 0 { bcd(h) | pm } else { bcd(h % 12) | pm }
}

pub fn datetime_registers(s: i64, weekday: isize, status: u8) -> [u8; 7] {
    let c = from_calendar_seconds(s);
    [
        bcd(c.year % 100),
        bcd(c.month),
        bcd(c.day),
        weekday as u8,
        register_hour(c.hour, status),
        bcd(c.minute),
        bcd(c.second),
    ]
}

/// The hour a register write sets, 0..=23. Datasheet Table 11: 24-hour mode
/// takes 00..23 and ignores PM, 12-hour mode 00..11 plus PM; anything else
/// becomes 00. That the flag still selects PM on such a value is assumed (the
/// table names only the hour).
pub fn written_hour(raw: u8, status: u8) -> u8 {
    let h = from_bcd(raw & 0x3F);
    let h = if (status & S3511_STATUS_24H) != 0 {
        if !(0..=23).contains(&h) { 0 } else { h }
    } else {
        let base = if !(0..=11).contains(&h) { 0 } else { h };
        if (raw & 0x80) != 0 { base + 12 } else { base }
    };
    h as u8
}

/// A date/time write as the chip stores it (datasheet section 4, "Processing
/// of none-existent data and end-of-month"), after dropping the bits Figure 10
/// marks fixed 0: bad year -> 00, month -> 01, day -> 01, weekday 7 -> 0,
/// minute -> 00. A bad second is carried "one second after the end of
/// writing ... to the minute counter": stored as 59, so the next tick is :00
/// of the next minute. A day past the month's end becomes the 1st of the next
/// month ("February 30 is changed to March 1"). `hour` comes from written_hour.
pub fn normalize_datetime(
    year_b: u8,
    month_b: u8,
    day_b: u8,
    hour: u8,
    minute_b: u8,
    second_b: u8,
    weekday_b: u8,
) -> (i64, isize) {
    let mut year = from_bcd(year_b);
    if year < 0 {
        year = 0;
    }
    let mut month = from_bcd(month_b & 0x1F);
    if !(1..=12).contains(&month) {
        month = 1;
    }
    let mut day = from_bcd(day_b & 0x3F);
    if !(1..=31).contains(&day) {
        day = 1;
    }
    let mut weekday = (weekday_b & 0x07) as isize;
    if weekday == 7 {
        weekday = 0;
    }
    let mut minute = from_bcd(minute_b & 0x7F);
    if !(0..=59).contains(&minute) {
        minute = 0;
    }
    let mut second = from_bcd(second_b & 0x7F);
    if !(0..=59).contains(&second) {
        second = 59;
    }
    let mut full_year = 2000 + year;
    if day > days_in_month(full_year, month) {
        day = 1;
        month += 1;
        if month > 12 {
            month = 1;
            // 2099 -> 00: the chip's two-digit counter
            full_year = if year == 99 { 2000 } else { full_year + 1 };
        }
    }
    (to_calendar_seconds(full_year, month, day, hour as isize, minute, second), weekday)
}

// ---- Trailer ----

/// Where a battery file's RTC trailer starts, if it has one. Every backup size
/// is a multiple of 512 and writers append to the size they use, which for
/// EEPROM is not always the chip's (8192-byte files for 4 Kbit games are
/// common), so the test is the length mod 512, not a chip size.
pub fn trailer_offset(file_len: usize) -> Option<usize> {
    if file_len >= RTC_TRAILER_LEN && file_len % 512 == RTC_TRAILER_LEN {
        Some(file_len - RTC_TRAILER_LEN)
    } else {
        None
    }
}

/// FlashGBX stores the register as read, PM bit set for 12..23 even in 24-hour
/// mode; other writers store the plain 24-hour value. A PM bit on a value
/// below 12 is a 12-hour-mode reading.
pub fn trailer_hour(raw: u8) -> Option<isize> {
    let h = from_bcd(raw & 0x3F);
    if !(0..=23).contains(&h) {
        return None;
    }
    Some(if (raw & 0x80) != 0 && h < 12 { h + 12 } else { h })
}

/// The clock a trailer records; None if the bytes are not a clock reading (a
/// latch of 0 is a writer that never read the clock). The date/time is local
/// time on the writing host: FlashGBX reads a clock its owner set locally, and
/// mGBA formats with localtime.
pub fn parse_trailer(t: &[u8]) -> Option<TrailerClock> {
    if t.len() != RTC_TRAILER_LEN {
        return None;
    }
    let year = from_bcd(t[0]);
    let month = from_bcd(t[1]);
    let day = from_bcd(t[2]);
    let weekday = t[3] as isize;
    let hour = trailer_hour(t[4])?;
    let minute = from_bcd(t[5]);
    let second = from_bcd(t[6]);
    if year < 0
        || !(1..=12).contains(&month)
        || day < 1
        || weekday > 6
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
    {
        return None;
    }
    if day > days_in_month(2000 + year, month) {
        return None;
    }
    let mut latch = 0u64;
    for i in 0..8 {
        latch |= (t[8 + i] as u64) << (8 * i);
    }
    if latch == 0 || latch >= MAX_PLAUSIBLE_LATCH as u64 {
        return None;
    }
    Some(TrailerClock {
        seconds: to_calendar_seconds(2000 + year, month, day, hour, minute, second),
        weekday,
        latch: latch as i64,
        has_status: t[7] != RTC_TRAILER_CONTROL_FILLER,
        status: t[7] & S3511_STATUS_RW_BITS,
    })
}

/// The hour goes out as plain 24-hour BCD without the PM bit: mGBA 0.10.5
/// decodes plain BCD and would read 0x97 as hour 97.
pub fn encode_trailer(seconds: i64, weekday: isize, status: u8, latch: i64) -> [u8; RTC_TRAILER_LEN] {
    let mut result = [0u8; RTC_TRAILER_LEN];
    let c = from_calendar_seconds(seconds);
    result[0] = bcd(c.year % 100);
    result[1] = bcd(c.month);
    result[2] = bcd(c.day);
    result[3] = (weekday % 7) as u8;
    result[4] = bcd(c.hour);
    result[5] = bcd(c.minute);
    result[6] = bcd(c.second);
    result[7] = status & S3511_STATUS_RW_BITS;
    for i in 0..8 {
        result[8 + i] = (((latch as u64) >> (8 * i)) & 0xFF) as u8;
    }
    result
}
