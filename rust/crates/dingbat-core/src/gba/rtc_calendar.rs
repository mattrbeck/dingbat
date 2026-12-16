//! S-3511A calendar rules and the battery-save RTC trailer, over
//! common/calendar.rs. Year register 00..99 is
//! 2000..2099 (S-3511A datasheet Rev. 1.4: the auto calendar runs "till
//! 2,099"); other years show as `year % 100`. Clock policy and the trailer
//! format: docs/dev/gba-rtc.md.

use super::*;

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
// ~36,800 AD; a larger latch is noise, not a clock reading.
pub const MAX_PLAUSIBLE_LATCH: i64 = 1i64 << 40;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct TrailerClock {
    pub seconds: i64,
    pub weekday: isize,
    pub latch: i64,
    pub has_status: bool,
    pub status: u8,
}

// ---- S-3511A register semantics ----

/// Datasheet Table 11 *1 / GBATEK: PM is bit 7.
pub fn register_hour(h: isize, status: u8) -> u8 {
    hour_to_register(h, (status & S3511_STATUS_24H) != 0, 0x80)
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

/// Datasheet Table 11. That PM still applies to an out-of-range 12-hour value
/// (read as 00) is assumed: the table names only the hour.
pub fn written_hour(raw: u8, status: u8) -> u8 {
    hour_from_register(raw, (status & S3511_STATUS_24H) != 0, 0x80) as u8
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
