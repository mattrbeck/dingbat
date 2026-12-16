//! GBA cartridge RTC: the settable S-3511A clock and the battery-save RTC
//! trailer (gba/rtc_calendar.rs, rtc.rs, storage.rs), and the EEPROM's serial
//! frames (storage/eeprom.rs). Run from the repo root.
//!
//! Everything runs on synthetic ROMs (a few KB of zeros carrying the library
//! ID strings the loader scans for) and drives the RTC through the GPIO port
//! bit by bit, the way a game does, so the tests exercise the protocol and not
//! just the helpers. Reference trailers are real files: the 16 bytes mGBA
//! 0.10.5 appended to Pokemon Emerald's save in the playtest harness, and the
//! example in the format proposal (mGBA issue #2431).
//!
//! The core's `local_zone_offset` is UTC unless a host installs a hook
//! (common/calendar.rs); this test installs none, so its "host local time" is
//! UTC on both sides of each comparison.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use std::path::{Path, PathBuf};

struct T {
    failures: isize,
    dir: PathBuf,
}

fn check(t: &mut T, cond: bool, msg: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        t.failures += 1;
    }
}

fn hex(b: &[u8]) -> String {
    let mut result = String::new();
    for x in b {
        result.push_str(&format!("{:02X}", x));
    }
    result
}

fn unhex(s: &str) -> Vec<u8> {
    let t = s.replace(" ", "");
    let mut result = Vec::new();
    let mut i = 0;
    while i + 2 <= t.len() {
        result.push(u8::from_str_radix(&t[i..i + 2], 16).unwrap());
        i += 2;
    }
    result
}

/// A 4 KB ROM of zeros (ARM `andeq r0, r0, r0`) carrying library IDs.
fn make_rom(t: &T, name: &str, ids: &[&str]) -> String {
    let mut rom = vec![0u8; 0x1000];
    let mut off = 0x200;
    for id in ids {
        for (i, c) in id.bytes().enumerate() {
            rom[off + i] = c;
        }
        off += id.len() + 4;
    }
    let result = t.dir.join(format!("{}.gba", name));
    std::fs::write(&result, rom).expect("write rom");
    result.to_string_lossy().into_owned()
}

fn sav_path(rom: &str) -> String {
    Path::new(rom).with_extension("sav").to_string_lossy().into_owned()
}

fn rm(path: &str) {
    let _ = std::fs::remove_file(path);
}

fn read_file(path: &str) -> Vec<u8> {
    std::fs::read(path).expect("readFile")
}

fn boot(rom: &str, epoch: i64) -> Box<Gba> {
    let mut result = new_gba("", rom, false, true, false).expect("new_gba");
    result.post_init().expect("post_init");
    if epoch >= 0 {
        result.enable_deterministic_rtc(epoch);
    }
    result
}

// ---- GPIO bit-banging, as a game's RTC driver does (GBATEK "GBA Cart I/O
// Port (GPIO)" + "Real-Time Clock").

fn gpio_w(g: &mut Gba, reg: u32, v: u8) {
    g.gpio_write(0x08000000u32 + reg, v);
}
fn gpio_r(g: &mut Gba, reg: u32) -> u8 {
    g.gpio_read(0x08000000u32 + reg)
}

fn rtc_begin(g: &mut Gba, cmd: u8) {
    gpio_w(g, 0xC8, 1); // reads enabled
    gpio_w(g, 0xC6, 7); // all three pins out (data writes are masked by it)
    gpio_w(g, 0xC4, 1); // SCK high, CS low
    gpio_w(g, 0xC4, 5); // CS high
    for i in 0..=7 {
        let b = (cmd >> (7 - i)) & 1;
        gpio_w(g, 0xC4, 4u8 | (b << 1));
        gpio_w(g, 0xC4, 5u8 | (b << 1));
    }
}

fn rtc_end(g: &mut Gba) {
    gpio_w(g, 0xC6, 7);
    gpio_w(g, 0xC4, 1);
    gpio_w(g, 0xC4, 1);
}

fn rtc_read_bytes(g: &mut Gba, cmd: u8, n: isize) -> Vec<u8> {
    let mut result = Vec::new();
    rtc_begin(g, cmd);
    gpio_w(g, 0xC6, 5); // SIO in
    for _ in 0..n {
        let mut v = 0u8;
        for i in 0..=7 {
            gpio_w(g, 0xC4, 4);
            gpio_w(g, 0xC4, 5);
            v = v | (((gpio_r(g, 0xC4) >> 1) & 1) << i);
        }
        result.push(v);
    }
    rtc_end(g);
    result
}

fn rtc_write_bytes(g: &mut Gba, cmd: u8, data: &[u8]) {
    rtc_begin(g, cmd);
    for &v in data {
        for i in 0..=7 {
            let b = (v >> i) & 1;
            gpio_w(g, 0xC4, 4u8 | (b << 1));
            gpio_w(g, 0xC4, 5u8 | (b << 1));
        }
    }
    rtc_end(g);
}

// GBATEK command bytes, MSB-first form (FlashGBX uses the same values)
const CMD_RESET: u8 = 0x60;
const CMD_STATUS_W: u8 = 0x62;
const CMD_STATUS_R: u8 = 0x63;
const CMD_DATETIME_W: u8 = 0x64;
const CMD_DATETIME_R: u8 = 0x65;
const CMD_TIME_W: u8 = 0x66;
const CMD_TIME_R: u8 = 0x67;

fn datetime(g: &mut Gba) -> Vec<u8> {
    rtc_read_bytes(g, CMD_DATETIME_R, 7)
}
fn status(g: &mut Gba) -> u8 {
    rtc_read_bytes(g, CMD_STATUS_R, 1)[0]
}

fn cal(y: isize, mo: isize, d: isize, h: isize, mi: isize, s: isize) -> i64 {
    to_calendar_seconds(y, mo, d, h, mi, s)
}

/// Expected 24-hour DATE_TIME register bytes (PM flag per the datasheet).
fn regs(y: isize, mo: isize, d: isize, wd: isize, h: isize, mi: isize, s: isize) -> Vec<u8> {
    vec![bcd(y % 100), bcd(mo), bcd(d), wd as u8, bcd(h) | (if h >= 12 { 0x80u8 } else { 0u8 }), bcd(mi), bcd(s)]
}

fn chip_image(n: usize, seed: usize) -> Vec<u8> {
    let mut result = vec![0u8; n];
    for i in 0..n {
        result[i] = ((i * 7 + seed) & 0xFF) as u8;
    }
    result
}

fn trailer_of(file: &[u8]) -> Vec<u8> {
    file[file.len() - 16..].to_vec()
}

/// A CalendarTime as `(year: .., month: .., ...)`.
fn cal_str(c: &CalendarTime) -> String {
    format!(
        "(year: {}, month: {}, day: {}, hour: {}, minute: {}, second: {}, weekday: {})",
        c.year, c.month, c.day, c.hour, c.minute, c.second, c.weekday
    )
}

/// A set of EepromStateFlags as `{A, B}`.
fn state_str(s: u32) -> String {
    let names: Vec<String> =
        EepromStateFlag::ALL.iter().filter(|f| s & (1 << f.ord()) != 0).map(|f| format!("{:?}", f)).collect();
    format!("{{{}}}", names.join(", "))
}

/// An `Option<EepromSize>` as `some(X)` or `none(EepromSize)`.
fn size_str(s: Option<EepromSize>) -> String {
    match s {
        Some(v) => format!("some({:?})", v),
        None => "none(EepromSize)".to_string(),
    }
}

fn flag(f: EepromStateFlag) -> u32 {
    1 << f.ord()
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

const E: i64 = 1_136_073_600; // 2006-01-01 00:00:00 UTC, the playtest harness epoch

// EEPROM serial frames
fn ee_rom(t: &T, name: &str) -> String {
    let result = make_rom(t, name, &["EEPROM_V122"]);
    let mut rom = read_file(&result);
    for (i, b) in [0xFEu8, 0xFF, 0xFF, 0xEA].iter().enumerate() {
        rom[i] = *b;
    }
    std::fs::write(&result, rom).expect("write rom");
    result
}

const EE_BUF: u32 = 0x03000000; // bitstream out
const EE_IN: u32 = 0x03000400; // bitstream in

fn ee_dma(g: &mut Gba, src: u32, dst: u32, count: isize) {
    g.write_word(0x040000D4u32, src);
    g.write_word(0x040000D8u32, dst);
    g.write_half(0x040000DCu32, count as u16);
    g.write_half(0x040000DEu32, 0x8000u16); // enable, 16-bit, immediate
    g.step_frame(); // runs it, and settles a write
}

fn ee_send(g: &mut Gba, bits: &[isize]) {
    for (i, &b) in bits.iter().enumerate() {
        g.write_half(EE_BUF + (2 * i) as u32, b as u16);
    }
    ee_dma(g, EE_BUF, 0x0D000000u32, bits.len() as isize);
}

fn ee_addr_bits(a: isize, n: isize) -> Vec<isize> {
    let mut result = Vec::new();
    for i in (0..=n - 1).rev() {
        result.push((a >> i) & 1);
    }
    result
}

fn ee_read(g: &mut Gba, blk: isize, abits: isize) -> Vec<u8> {
    let mut bits = vec![1, 1];
    bits.extend(ee_addr_bits(blk, abits));
    bits.push(0);
    ee_send(g, &bits);
    ee_dma(g, 0x0D000000u32, EE_IN, 68);
    let mut result = Vec::new();
    for i in 0..8u32 {
        let mut v = 0u8;
        for b in 0..8u32 {
            let h = g.read_half(EE_IN + 2 * (4 + i * 8 + b));
            v = (v << 1) | (h & 1) as u8;
        }
        result.push(v);
    }
    result
}

fn ee_write(g: &mut Gba, blk: isize, data: &[u8], abits: isize) {
    let mut bits = vec![1, 0];
    bits.extend(ee_addr_bits(blk, abits));
    for &x in data {
        for b in (0..=7).rev() {
            bits.push(((x >> b) & 1) as isize);
        }
    }
    bits.push(0);
    ee_send(g, &bits);
}

/// Columns Crown's boot (0x08020344, then its routine at 0x08020324)
fn flash_probe(g: &mut Gba, half: bool) {
    if half {
        g.write_half(0x0DFFFFFEu32, 0xFF);
        g.write_half(0x0DFFFFFEu32, 0x90);
        let _ = g.read_word(0x09FFE000u32);
        g.write_half(0x0DFFFFFEu32, 0xFF);
    } else {
        g.write_byte(0x0DFFFFFEu32, 0xFFu8);
        g.write_byte(0x0DFFFFFFu32, 0x90u8);
        g.write_byte(0x0DFFFFFEu32, 0xFFu8);
    }
}

fn file_block(f: &[u8], blk: usize) -> Vec<u8> {
    f[blk * 8..blk * 8 + 8].to_vec()
}

fn main() {
    let dir = std::env::temp_dir().join(format!(
        "dingbat_gbartc_{}_{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("createTempDir");
    let mut t = T { failures: 0, dir };
    let t = &mut t;

    // ===========================================================================
    println!("=== rtc_calendar: format primitives ===");

    {
        check(t, trailer_offset(512 + 16) == Some(512), "trailer after a 4Kbit EEPROM", "");
        check(t, trailer_offset(8192 + 16) == Some(8192), "trailer after an 8192-byte EEPROM file", "");
        check(t, trailer_offset(32768 + 16) == Some(32768), "trailer after SRAM", "");
        check(t, trailer_offset(65536 + 16) == Some(65536), "trailer after FLASH512", "");
        check(t, trailer_offset(131072 + 16) == Some(131072), "trailer after FLASH1M", "");
        let mut none = true;
        for extra in [0, 1, 8, 15, 17, 32] {
            if trailer_offset(131072 + extra).is_some() {
                none = false;
            }
        }
        check(t, none, "no trailer for chip+0, +1..15, +17, +32", "");
        check(t, trailer_offset(15).is_none() && trailer_offset(0).is_none(), "no trailer in tiny files", "");
    }

    {
        // mGBA 0.10.5, Pokemon Emerald, --rtc 1136073600 (TZ=UTC)
        let tr = unhex("06010100000000 40 801BB74300000000");
        let p = parse_trailer(&tr);
        check(t, p.is_some(), "mGBA's Emerald trailer parses", "");
        let c = p.unwrap_or_default();
        check(
            t,
            c.seconds == E && c.latch == E && c.weekday == 0,
            "mGBA trailer: 2006-01-01 00:00:00, Sunday, latched at the epoch",
            "",
        );
        check(t, c.has_status && c.status == 0x40, "mGBA trailer: 24-hour status", "");
        check(
            t,
            hex(&encode_trailer(c.seconds, c.weekday, c.status, c.latch)) == hex(&tr),
            "dingbat encodes mGBA's trailer byte for byte",
            "",
        );
    }

    {
        // the proposal's example (mGBA issue #2431), FlashGBX-written
        let tr = unhex("04 05 31 01 97 14 15 01 A4 95 F2 61 00 00 00 00");
        let p = parse_trailer(&tr);
        check(t, p.is_some(), "FlashGBX example trailer parses", "");
        let c = p.unwrap_or_default();
        check(
            t,
            c.seconds == cal(2004, 5, 31, 17, 14, 15),
            "FlashGBX example: 2004-05-31 17:14:15 (hour 0x97 = PM flag + 17)",
            &cal_str(&from_calendar_seconds(c.seconds)),
        );
        check(t, c.weekday == 1 && c.latch == 1643287972, "FlashGBX example: Monday, latch 1643287972", "");
        check(t, !c.has_status, "FlashGBX 0x01 status byte is filler, not a status", "");
        let back = encode_trailer(c.seconds, c.weekday, 0x40, c.latch);
        check(t, back[4] == 0x17, "written hour is the 24-hour value without the PM flag", &format!("{:02X}", back[4]));
    }

    {
        // hour byte decoding
        let hour_of = |b: u8| -> isize {
            let mut tr = unhex("20 03 15 00 00 30 00 40 01 00 00 00 00 00 00 00");
            tr[4] = b;
            parse_trailer(&tr).map_or(-1, |c| from_calendar_seconds(c.seconds).hour)
        };
        let c1 = hour_of(0x17) == 17 && hour_of(0x97) == 17;
        let c2 = hour_of(0x85) == 17;
        let c3 = hour_of(0x92) == 12 && hour_of(0x00) == 0;
        let c4 = hour_of(0x24) == -1 && hour_of(0x1A) == -1;
        check(t, c1, "0x17 and 0x97 are 17:00", "");
        check(t, c2, "12-hour reading 05 + PM is 17:00", "");
        check(t, c3, "0x92 is 12:00, 0x00 is 00:00", "");
        check(t, c4, "0x24 and 0x1A are not hours", "");
    }

    {
        // implausible trailers
        let good = unhex("20 03 15 00 12 30 00 40 01 00 00 00 00 00 00 00");
        check(t, parse_trailer(&good).is_some(), "baseline trailer parses", "");
        let bad = |i: usize, v: u8| -> bool {
            let mut tr = good.clone();
            tr[i] = v;
            parse_trailer(&tr).is_none()
        };
        let c1 = bad(0, 0x1A);
        let c2 = bad(1, 0x00) && bad(1, 0x13);
        let c3 = bad(2, 0x00) && bad(2, 0x32);
        let c4 = bad(3, 7);
        let c5 = bad(5, 0x60) && bad(6, 0x5A);
        check(t, c1, "year nibble A is rejected", "");
        check(t, c2, "month 00 / 13 rejected", "");
        check(t, c3, "day 00 / 32 rejected", "");
        check(t, c4, "weekday 7 rejected", "");
        check(t, c5, "minute 60 / second 5A rejected", "");
        let mut feb30 = good.clone();
        feb30[1] = 0x02;
        feb30[2] = 0x30;
        check(t, parse_trailer(&feb30).is_none(), "February 30 rejected", "");
        let mut zero_latch = good.clone();
        zero_latch[8] = 0;
        check(t, parse_trailer(&zero_latch).is_none(), "latch 0 (clock never read) rejected", "");
        let mut huge = good.clone();
        huge[15] = 0x80;
        check(t, parse_trailer(&huge).is_none(), "latch beyond 2^40 rejected", "");
        check(t, parse_trailer(&vec![0u8; 16]).is_none(), "all-zero trailer rejected", "");
        let mut ff = vec![0u8; 16];
        for b in ff.iter_mut() {
            *b = 0xFF;
        }
        check(t, parse_trailer(&ff).is_none(), "erased (FF) trailer rejected", "");
    }

    {
        // datasheet Table 11 and end-of-month correction
        fn norm(y: u8, mo: u8, d: u8, h: u8, mi: u8, s: u8, wd: u8) -> (CalendarTime, isize) {
            let (sec, w) = normalize_datetime(y, mo, d, h, mi, s, wd);
            (from_calendar_seconds(sec), w)
        }
        let (mut tt, mut w) = norm(0x1A, 0x13, 0x00, 5, 0x60, 0x7A, 7);
        check(
            t,
            tt.year == 2000 && tt.month == 1 && tt.day == 1 && tt.minute == 0 && tt.second == 59 && w == 0,
            "invalid year/month/day/minute/second/weekday -> 00/01/01/00/59(carry)/0",
            &cal_str(&tt),
        );
        (tt, w) = norm(0x01, 0x02, 0x30, 0, 0, 0, 3);
        check(
            t,
            tt.year == 2001 && tt.month == 3 && tt.day == 1 && w == 3,
            "2001-02-30 -> 2001-03-01, weekday counter untouched",
            &cal_str(&tt),
        );
        (tt, w) = norm(0x04, 0x02, 0x29, 0, 0, 0, 0);
        check(t, tt.month == 2 && tt.day == 29, "2004-02-29 is kept (leap year)", "");
        (tt, w) = norm(0x06, 0x04, 0x31, 0, 0, 0, 0);
        check(t, tt.month == 5 && tt.day == 1, "2006-04-31 -> 2006-05-01", "");
        check(
            t,
            written_hour(0x23, 0x40) == 23 && written_hour(0x24, 0x40) == 0 && written_hour(0x3A, 0x40) == 0,
            "24-hour writes: 23 kept, 24 and 3A -> 00",
            "",
        );
        check(t, written_hour(0x97, 0x40) == 17, "24-hour write ignores the PM flag", "");
        check(
            t,
            written_hour(0x85, 0x00) == 17 && written_hour(0x05, 0x00) == 5,
            "12-hour write: 05 PM = 17, 05 AM = 5",
            "",
        );
        check(
            t,
            written_hour(0x12, 0x00) == 0 && written_hour(0x92, 0x00) == 12,
            "12-hour write: 12 is invalid -> 00 (+PM = 12)",
            "",
        );
        check(
            t,
            register_hour(17, 0x40) == 0x97
                && register_hour(17, 0x00) == 0x85
                && register_hour(12, 0x00) == 0x80
                && register_hour(0, 0x00) == 0x00,
            "hour register reads: PM flag in both modes, 12 o'clock is 00h",
            "",
        );
    }

    // ===========================================================================
    println!("=== RTC protocol: reads, writes, strobes ===");

    let rtc_rom = make_rom(t, "rtc_sram", &["SRAM_V113", "SIIRTC_V001"]);

    {
        // fresh cart, deterministic
        rm(&sav_path(&rtc_rom));
        let mut g = boot(&rtc_rom, E);
        let g = &mut *g;
        check(t, g.storage.rtc_cart && g.storage.rtc, "SIIRTC_V marks an RTC cart", "");
        check(t, status(g) == 0x40, "no battery record: status 40h (24-hour)", &format!("{:02X}", status(g)));
        check(
            t,
            datetime(g) == regs(2006, 1, 1, 0, 0, 0, 0),
            "deterministic clock reads the epoch (UTC)",
            &hex(&datetime(g)),
        );
        check(t, !g.storage.dirty, "reading the clock does not dirty the battery file", "");
        rtc_write_bytes(g, CMD_STATUS_W, &[0x40u8]);
        check(t, !g.storage.dirty, "rewriting the same status does not dirty the battery file", "");
    }

    {
        // set the clock, it runs from there
        let mut g = boot(&rtc_rom, E);
        let g = &mut *g;
        rtc_write_bytes(g, CMD_DATETIME_W, &regs(2031, 7, 14, 1, 21, 5, 9));
        check(t, datetime(g) == regs(2031, 7, 14, 1, 21, 5, 9), "DATE_TIME write reads back", &hex(&datetime(g)));
        check(t, g.storage.dirty, "setting the clock dirties the battery file", "");
        g.enable_deterministic_rtc(E + 3600 + 61);
        check(
            t,
            datetime(g) == regs(2031, 7, 14, 1, 22, 6, 10),
            "clock advances with the source (+1h01m01s)",
            &hex(&datetime(g)),
        );
        rtc_write_bytes(g, CMD_TIME_W, &[0x08u8, 0x30, 0x00]);
        check(
            t,
            datetime(g) == regs(2031, 7, 14, 1, 8, 30, 0),
            "TIME write keeps date and weekday",
            &hex(&datetime(g)),
        );
        check(t, rtc_read_bytes(g, CMD_TIME_R, 3) == vec![0x08u8, 0x30, 0x00], "TIME read", "");
        // a weekday counter the game sets out of step with the date is kept
        rtc_write_bytes(g, CMD_DATETIME_W, &regs(2031, 7, 14, 5, 23, 59, 58));
        g.enable_deterministic_rtc(E + 3600 + 61 + 3);
        check(
            t,
            datetime(g) == regs(2031, 7, 15, 6, 0, 0, 1),
            "midnight carries the date and the (custom) weekday counter together",
            &hex(&datetime(g)),
        );
        // invalid data is processed as the datasheet says
        rtc_write_bytes(g, CMD_DATETIME_W, &[0x09u8, 0x02, 0x30, 0x02, 0x10, 0x00, 0x00]);
        check(
            t,
            datetime(g) == regs(2009, 3, 1, 2, 10, 0, 0),
            "2009-02-30 is stored as 2009-03-01",
            &hex(&datetime(g)),
        );
        // 12-hour mode
        rtc_write_bytes(g, CMD_STATUS_W, &[0x00u8]);
        check(t, status(g) == 0x00, "12-hour status reads back", "");
        check(t, rtc_read_bytes(g, CMD_TIME_R, 3) == vec![0x10u8, 0x00, 0x00], "10:00 in 12-hour mode", "");
        rtc_write_bytes(g, CMD_TIME_W, &[0x83u8, 0x15, 0x00]);
        check(
            t,
            rtc_read_bytes(g, CMD_TIME_R, 3) == vec![0x83u8, 0x15, 0x00],
            "03:15 PM written and read in 12-hour mode",
            "",
        );
        rtc_write_bytes(g, CMD_STATUS_W, &[0xFFu8]);
        check(t, status(g) == 0x6A, "only the datasheet's R/W status bits stick", &format!("{:02X}", status(g)));
        check(t, rtc_read_bytes(g, CMD_TIME_R, 3) == vec![0x95u8, 0x15, 0x00], "15:15 in 24-hour mode", "");
        rtc_write_bytes(g, CMD_STATUS_W, &[0x40u8]);
    }

    {
        // RESET strobes on write AND read (GBATEK), and does not hang the bus
        rm(&sav_path(&rtc_rom));
        let mut g = boot(&rtc_rom, E);
        let g = &mut *g;
        rtc_write_bytes(g, CMD_DATETIME_W, &regs(2031, 7, 14, 1, 21, 5, 9));
        let _ = rtc_read_bytes(g, 0x61, 1); // read-form reset command
        check(t, g.bus.gpio.rtc.state == RtcState::Waiting, "a read of the reset register leaves the RTC idle", "");
        check(t, status(g) == 0x00, "reset: status 00h", "");
        check(
            t,
            datetime(g) == regs(2006, 1, 1, 0, 0, 0, 0),
            "reset: back to the source clock, not 2000-01-01",
            &hex(&datetime(g)),
        );
        check(t, !g.bus.gpio.rtc.bias_set, "reset: the clock follows the source again", "");
        rtc_write_bytes(g, CMD_STATUS_W, &[0x40u8]);
        rtc_write_bytes(g, CMD_DATETIME_W, &regs(2031, 7, 14, 1, 21, 5, 9));
        g.storage.dirty = false;
        rtc_write_bytes(g, CMD_RESET, &[]);
        check(t, datetime(g) == regs(2006, 1, 1, 0, 0, 0, 0), "reset by write", "");
        check(t, g.storage.dirty, "a reset that drops a set clock rewrites the battery file", "");
        g.enable_deterministic_rtc(E + 90);
        check(t, datetime(g) == regs(2006, 1, 1, 0, 0, 1, 30), "after a reset the clock runs with the source", "");
    }

    {
        // a trailer that recorded host time keeps following the host
        let then = now_unix() - 86400;
        let mut f = chip_image(0x8000, 3);
        let local_then = then + local_zone_offset(then);
        for b in encode_trailer(local_then, calendar_weekday(local_then), 0x40, then) {
            f.push(b);
        }
        std::fs::write(sav_path(&rtc_rom), &f).unwrap();
        let mut g = boot(&rtc_rom, -1);
        let g = &mut *g;
        check(t, g.bus.gpio.rtc.bias_host, "a host-time trailer is recognised", "");
        let local_now = now_unix() + local_zone_offset(now_unix());
        let want = datetime_registers(local_now, calendar_weekday(local_now), 0x40);
        check(
            t,
            datetime(g)[0..=4] == want[0..=4],
            "host-time trailer: shows host local time now",
            &(hex(&datetime(g)) + " vs " + &hex(&want)),
        );
        // the same file in a deterministic session uses the stored offset, which
        // every peer derives from the same bytes whatever its own zone
        let mut p = boot(&rtc_rom, then + 60);
        let p = &mut *p;
        let wp = datetime_registers(local_then + 60, calendar_weekday(local_then + 60), 0x40);
        check(
            t,
            datetime(p) == wp.to_vec(),
            "deterministic: saved + (now - latch), zone-independent",
            &(hex(&datetime(p)) + " vs " + &hex(&wp)),
        );
        // a game setting the clock turns it into a set clock
        rtc_write_bytes(g, CMD_DATETIME_W, &regs(2031, 7, 14, 1, 21, 5, 9));
        check(t, !g.bus.gpio.rtc.bias_host && g.bus.gpio.rtc.bias_set, "a game write replaces host-following", "");
    }

    {
        // a trailer with a set clock stays set
        let then = now_unix() - 3600;
        let mut f = chip_image(0x8000, 4);
        for b in encode_trailer(cal(2012, 3, 4, 5, 6, 7), 0, 0x40, then) {
            f.push(b);
        }
        std::fs::write(sav_path(&rtc_rom), &f).unwrap();
        let g = boot(&rtc_rom, -1);
        check(t, g.bus.gpio.rtc.bias_set && !g.bus.gpio.rtc.bias_host, "a set-clock trailer is not host time", "");
        rm(&sav_path(&rtc_rom));
    }

    {
        // Nintendo's RTC library order: data before direction, from power-on
        let mut g = boot(&rtc_rom, E);
        let g = &mut *g;
        check(t, g.bus.gpio.direction == 0, "GPIO direction resets to all-In", "");
        gpio_w(g, 0xC8, 1);
        gpio_w(g, 0xC4, 1); // SCK high (latched; the pins are still inputs)
        gpio_w(g, 0xC4, 5); // SCK|CS (latched)
        gpio_w(g, 0xC6, 7); // outputs on: SCK and CS rise together
        for i in 0..=7 {
            let b = (CMD_STATUS_R >> (7 - i)) & 1;
            gpio_w(g, 0xC4, 4u8 | (b << 1));
            gpio_w(g, 0xC4, 5u8 | (b << 1));
        }
        gpio_w(g, 0xC6, 5);
        let mut v = 0u8;
        for i in 0..=7 {
            gpio_w(g, 0xC4, 4);
            gpio_w(g, 0xC4, 5);
            v = v | (((gpio_r(g, 0xC4) >> 1) & 1) << i);
        }
        check(
            t,
            v == 0x40,
            "the first transaction after power-on is seen (status probe reads 40h)",
            &format!("{:02X}", v),
        );
        // CS still high after the last bit: the read loops and starts no command
        // (gba-rtc-test "Status Read Loop" on an S-3511A)
        let mut again = 0u8;
        for i in 0..=7 {
            gpio_w(g, 0xC4, 4);
            gpio_w(g, 0xC4, 5);
            again = again | (((gpio_r(g, 0xC4) >> 1) & 1) << i);
        }
        check(
            t,
            g.bus.gpio.rtc.state == RtcState::Reading && again == 0x40,
            "clocking with CS held high after a read repeats the register",
            &format!("{:02X}", again),
        );
        gpio_w(g, 0xC6, 7);
        gpio_w(g, 0xC4, 1);
        check(t, datetime(g) == regs(2006, 1, 1, 0, 0, 0, 0), "next transaction after CS low works", "");
        // a data write with the direction still In does not reach the chip
        let mut g2 = boot(&rtc_rom, E);
        let g2 = &mut *g2;
        gpio_w(g2, 0xC4, 1);
        gpio_w(g2, 0xC4, 5);
        check(t, g2.bus.gpio.rtc.state == RtcState::Waiting, "latched levels do not drive pins set to In", "");
    }

    // ===========================================================================
    println!("=== Battery file: trailer read and write ===");

    {
        // write -> read round trip (deterministic)
        let chip = chip_image(0x8000, 3);
        std::fs::write(sav_path(&rtc_rom), &chip).unwrap();
        let mut g = boot(&rtc_rom, E);
        let g = &mut *g;
        check(t, g.storage.memory == chip, "plain chip-size save loads unchanged", "");
        check(t, datetime(g) == regs(2006, 1, 1, 0, 0, 0, 0), "plain save: clock is the source clock", "");
        g.write_save();
        check(t, read_file(&sav_path(&rtc_rom)).len() == 0x8000, "boot without changes rewrites nothing", "");
        rtc_write_bytes(g, CMD_DATETIME_W, &regs(2024, 2, 29, 4, 23, 59, 30));
        g.enable_deterministic_rtc(E + 100);
        g.write_save();
        let file = read_file(&sav_path(&rtc_rom));
        check(t, file.len() == 0x8000 + 16, "an RTC write appends the trailer", &format!("{}", file.len()));
        check(t, file[0..0x8000] == chip[..], "chip bytes are unchanged before the trailer", "");
        let mut c = TrailerClock::default();
        check(t, parse_trailer(&trailer_of(&file)).map(|p| c = p).is_some(), "the written trailer parses", "");
        check(
            t,
            c.latch == E + 100 && c.seconds == cal(2024, 2, 29, 23, 59, 30) + 100,
            "trailer = current clock, latched at the source clock",
            &(cal_str(&from_calendar_seconds(c.seconds)) + " @" + &c.latch.to_string()),
        );
        check(t, c.weekday == 5, "trailer weekday is the weekday counter (carried past midnight)", "");
        check(t, file[0x8000 + 7] == 0x40, "trailer status byte", "");
        // a later boot at a later source time resumes saved + elapsed
        let mut g2 = boot(&rtc_rom, E + 100 + 86400);
        let g2 = &mut *g2;
        check(
            t,
            datetime(g2) == regs(2024, 3, 2, 6, 0, 1, 10),
            "boot one day later: saved + elapsed",
            &hex(&datetime(g2)),
        );
        check(t, g2.storage.memory == chip, "chip bytes intact after reload", "");
        // repeated writes at the same deterministic instant are byte-identical
        g2.storage.dirty = true;
        g2.write_save();
        let a = read_file(&sav_path(&rtc_rom));
        g2.storage.dirty = true;
        g2.write_save();
        check(t, read_file(&sav_path(&rtc_rom)) == a, "deterministic trailer writes are byte-identical", "");
        // two peers booting the same file at the same epoch agree
        let mut p1 = boot(&rtc_rom, E + 5000);
        let mut p2 = boot(&rtc_rom, E + 5000);
        check(t, datetime(&mut p1) == datetime(&mut p2), "two deterministic peers read the same clock", "");
    }

    {
        // host clock mode
        std::fs::write(sav_path(&rtc_rom), chip_image(0x8000, 1)).unwrap();
        let mut g = boot(&rtc_rom, -1);
        let local_now = now_unix() + local_zone_offset(now_unix());
        let got = datetime(&mut g);
        let want = datetime_registers(local_now, calendar_weekday(local_now), 0x40);
        check(
            t,
            got[0..=4] == want[0..=4],
            "no trailer, host mode: the RTC shows host local time",
            &(hex(&got) + " vs " + &hex(&want)),
        );
        // a trailer latched long ago resumes with the real elapsed time
        let then = now_unix() - 3 * 86400;
        let mut f = chip_image(0x8000, 1);
        for b in encode_trailer(cal(2010, 6, 1, 8, 0, 0), 2, 0x40, then) {
            f.push(b);
        }
        std::fs::write(sav_path(&rtc_rom), &f).unwrap();
        let mut h = boot(&rtc_rom, -1);
        let r = datetime(&mut h);
        check(
            t,
            r[0..=3] == [0x10u8, 0x06, 0x04, 0x05] && r[4] == 0x08,
            "host mode: saved 2010-06-01 08:00 + 3 days of wall time",
            &hex(&r),
        );
    }

    {
        // FlashGBX example trailer on an RTC cart
        let mut f = chip_image(0x8000, 9);
        for b in unhex("04 05 31 01 97 14 15 01 A4 95 F2 61 00 00 00 00") {
            f.push(b);
        }
        std::fs::write(sav_path(&rtc_rom), &f).unwrap();
        let mut g = boot(&rtc_rom, 1643287972 + 45);
        let g = &mut *g;
        check(t, status(g) == 0x40, "FlashGBX 0x01 filler keeps 24-hour mode", "");
        check(
            t,
            datetime(g) == regs(2004, 5, 31, 1, 17, 15, 0),
            "FlashGBX save resumes at 17:14:15 + 45 s",
            &hex(&datetime(g)),
        );
        check(t, g.storage.memory[..] == f[0..0x8000], "FlashGBX save: chip bytes intact", "");
    }

    {
        // a trailer's 12-hour status is honoured
        let mut f = chip_image(0x8000, 9);
        for b in encode_trailer(cal(2020, 1, 1, 15, 0, 0), 3, 0x00, E) {
            f.push(b);
        }
        std::fs::write(sav_path(&rtc_rom), &f).unwrap();
        let mut g = boot(&rtc_rom, E);
        let g = &mut *g;
        check(
            t,
            status(g) == 0x00 && rtc_read_bytes(g, CMD_TIME_R, 1)[0] == 0x83,
            "status 00h from the trailer: 15:00 reads 03 PM",
            "",
        );
    }

    {
        // garbage and short trailers
        for extra in [1usize, 7, 15] {
            let mut f = chip_image(0x8000, extra);
            for _ in 0..extra {
                f.push(0xAB);
            }
            std::fs::write(sav_path(&rtc_rom), &f).unwrap();
            let mut g = boot(&rtc_rom, E);
            let g = &mut *g;
            check(
                t,
                g.storage.memory[..] == f[0..0x8000]
                    && !g.storage.has_trailer
                    && datetime(g) == regs(2006, 1, 1, 0, 0, 0, 0),
                &format!("chip+{} bytes: no trailer, chip intact, source clock", extra),
                "",
            );
        }
        let mut f = chip_image(0x8000, 4);
        for i in 0..16u8 {
            f.push(0x5A + i);
        }
        std::fs::write(sav_path(&rtc_rom), &f).unwrap();
        let mut g = boot(&rtc_rom, E);
        let g = &mut *g;
        check(
            t,
            g.storage.memory[..] == f[0..0x8000],
            "invalid trailer: chip bytes intact (not read as chip data)",
            "",
        );
        check(t, datetime(g) == regs(2006, 1, 1, 0, 0, 0, 0), "invalid trailer: source clock", "");
        g.storage.dirty = true;
        g.write_save();
        let mut c = TrailerClock::default();
        let w = read_file(&sav_path(&rtc_rom));
        check(
            t,
            w.len() == 0x8000 + 16 && parse_trailer(&trailer_of(&w)).map(|p| c = p).is_some(),
            "invalid trailer is replaced by a valid one on write",
            "",
        );
    }

    {
        // trailer on a cart without an RTC
        let plain = make_rom(t, "plain_sram", &["SRAM_V113"]);
        let mut f = chip_image(0x8000, 2);
        let tr = encode_trailer(cal(2015, 5, 5, 5, 5, 5), 2, 0x40, E);
        for b in tr {
            f.push(b);
        }
        std::fs::write(sav_path(&plain), &f).unwrap();
        let mut g = boot(&plain, E);
        let g = &mut *g;
        check(t, !g.storage.rtc_cart && !g.storage.rtc, "no SIIRTC_V: not an RTC cart", "");
        check(t, g.storage.memory[..] == f[0..0x8000], "chip bytes intact", "");
        check(t, datetime(g) == regs(2006, 1, 1, 0, 0, 0, 0), "trailer ignored for the clock", "");
        g.storage.memory[0] = 0x11;
        g.storage.dirty = true;
        g.write_save();
        let w = read_file(&sav_path(&plain));
        check(
            t,
            w.len() == 0x8000 + 16 && trailer_of(&w) == tr.to_vec(),
            "trailer preserved verbatim when the save is rewritten",
            "",
        );
        std::fs::write(sav_path(&plain), chip_image(0x8000, 2)).unwrap();
        let mut g2 = boot(&plain, E);
        g2.storage.dirty = true;
        g2.write_save();
        check(t, read_file(&sav_path(&plain)).len() == 0x8000, "no trailer is invented for a cart without an RTC", "");
    }

    {
        // EEPROM: trailer after an 8192-byte file for a 4Kbit game
        let ee = make_rom(t, "rtc_eeprom", &["EEPROM_V124", "SIIRTC_V001"]);
        let mut f = chip_image(0x2000, 6);
        for b in encode_trailer(cal(2012, 12, 12, 12, 12, 12), 3, 0x40, E) {
            f.push(b);
        }
        std::fs::write(sav_path(&ee), &f).unwrap();
        let mut g = boot(&ee, E + 60);
        let g = &mut *g;
        check(
            t,
            g.storage.is_eeprom() && g.storage.memory[..] == f[0..0x2000],
            "8192+16 file: all 8192 chip bytes, no trailer bytes",
            "",
        );
        check(t, datetime(g) == regs(2012, 12, 12, 3, 12, 13, 12), "8192+16 file: clock resumed", &hex(&datetime(g)));
        // the game's first command reveals a 4Kbit part: the buffer shrinks, the
        // file does not (eeprom_file_tail)
        g.storage.memory.resize(0x200, 0);
        g.storage.memory[0] = 0xA5;
        g.storage.dirty = true;
        g.write_save();
        let w = read_file(&sav_path(&ee));
        check(
            t,
            w.len() == 0x2000 + 16,
            "4Kbit part from an 8192+16 file: 8192 bytes + trailer",
            &format!("{}", w.len()),
        );
        check(
            t,
            w[0] == 0xA5 && w[1..0x2000] == f[1..0x2000],
            "the chip's bytes as the game left them, the rest of the file as loaded",
            "",
        );
        let mut g2 = boot(&ee, E + 120);
        let g2 = &mut *g2;
        check(t, g2.storage.memory[1..0x200] == f[1..0x200], "8192+16 file again: chip bytes intact", "");
        check(
            t,
            datetime(g2) == regs(2012, 12, 12, 3, 12, 14, 12),
            "8192+16 file again: clock resumed",
            &hex(&datetime(g2)),
        );
        // a 512+16 file stays 512+16
        let mut f5 = chip_image(0x200, 9);
        for b in encode_trailer(cal(2012, 12, 12, 12, 12, 12), 3, 0x40, E) {
            f5.push(b);
        }
        std::fs::write(sav_path(&ee), &f5).unwrap();
        let mut g3 = boot(&ee, E + 60);
        g3.storage.memory.resize(0x200, 0);
        g3.storage.dirty = true;
        g3.write_save();
        check(
            t,
            read_file(&sav_path(&ee)).len() == 0x200 + 16,
            "4Kbit part from a 512+16 file: 512 bytes + trailer",
            "",
        );
    }

    {
        // EEPROM, no RTC: an 8192-byte file for a 4Kbit game keeps its length
        let ee = make_rom(t, "plain_eeprom", &["EEPROM_V124"]);
        let f = chip_image(0x2000, 5);
        std::fs::write(sav_path(&ee), &f).unwrap();
        let mut g = boot(&ee, -1);
        g.storage.memory.resize(0x200, 0); // what the first 4Kbit command does
        g.storage.memory[0x1FF] = 0x3C;
        g.storage.dirty = true;
        g.write_save();
        let w = read_file(&sav_path(&ee));
        check(
            t,
            w.len() == 0x2000 && w[0..0x1FF] == f[0..0x1FF] && w[0x1FF] == 0x3C && w[0x200..0x2000] == f[0x200..0x2000],
            "8192-byte file, 4Kbit part: 8192 bytes back, the game's write in the chip's",
            &format!("{}", w.len()),
        );
        std::fs::write(sav_path(&ee), chip_image(0x200, 5)).unwrap();
        let mut g2 = boot(&ee, -1);
        g2.storage.memory.resize(0x200, 0);
        g2.storage.dirty = true;
        g2.write_save();
        check(t, read_file(&sav_path(&ee)).len() == 0x200, "512-byte file, 4Kbit part: 512 bytes back", "");
        rm(&sav_path(&ee));
        let mut g3 = boot(&ee, -1);
        g3.storage.dirty = true;
        g3.write_save();
        check(t, read_file(&sav_path(&ee)).len() == 0x2000, "no file, size undetected: 8192 bytes as before", "");
    }

    // ===========================================================================
    println!("=== EEPROM: serial frames (CPU stores vs DMA bursts) ===");

    {
        // stray stores, then a 4 Kbit read: sized by the command's own DMA
        let ee = ee_rom(t, "ee_stray");
        let f = chip_image(0x200, 11);
        std::fs::write(sav_path(&ee), &f).unwrap();
        let mut g = boot(&ee, -1);
        let g = &mut *g;
        flash_probe(g, true);
        {
            let ep = g.storage.eeprom_ref();
            check(
                t,
                ep.state == flag(EepromStateFlag::Ready) && ep.buffer.size == 0 && ep.eeprom_size.is_none(),
                "three CPU stores leave the chip ready and unsized",
                &(state_str(ep.state) + " " + &ep.buffer.size.to_string()),
            );
        }
        g.write_half(0x040000DCu32, 0x1234); // an unrelated DMA3 count, as in the game
        let got = ee_read(g, 5, 6);
        check(
            t,
            g.storage.eeprom_ref().eeprom_size == Some(EepromSize::Kbit4) && g.storage.memory.len() == 0x200,
            "the 9-bit read request sizes the chip as 4 Kbit",
            &size_str(g.storage.eeprom_ref().eeprom_size),
        );
        check(
            t,
            got == file_block(&f, 5),
            "block 5 reads back from a 512-byte file",
            &(hex(&got) + " want " + &hex(&file_block(&f, 5))),
        );
        // a write after more stray stores lands on its block and nowhere else
        flash_probe(g, true);
        let data = [0xDEu8, 0xAD, 0xBE, 0xEF, 0x01, 0x23, 0x45, 0x67];
        ee_write(g, 9, &data, 6);
        let mut want = f.clone();
        for i in 0..8 {
            want[72 + i] = data[i];
        }
        check(t, g.storage.memory == want, "a write after stray stores changes block 9 only", "");
        check(t, ee_read(g, 9, 6) == data.to_vec(), "and reads back", "");
        g.write_save();
        check(t, read_file(&sav_path(&ee)) == want, "the file is the 512 bytes the game wrote", "");
        // a command cut short by its DMA, then a CPU store: the chip is ready again
        ee_send(g, &[1, 0, 0, 1]);
        check(
            t,
            g.storage.eeprom_ref().state & flag(EepromStateFlag::Address) != 0,
            "a 4-bit DMA leaves a write command addressing",
            "",
        );
        g.write_half(0x0D000000u32, 1);
        {
            let ep = g.storage.eeprom_ref();
            check(
                t,
                ep.state == flag(EepromStateFlag::Ready) && ep.buffer.size == 0,
                "a CPU store drops the command in progress",
                &state_str(ep.state),
            );
        }
        check(
            t,
            ee_read(g, 9, 6) == data.to_vec() && g.storage.memory == want,
            "the next command is parsed from its first bit, nothing written",
            "",
        );
        // a read already addressed survives a stray store
        let mut bits = vec![1, 1];
        bits.extend(ee_addr_bits(5, 6));
        bits.push(0);
        ee_send(g, &bits);
        g.write_half(0x0D000000u32, 1);
        ee_dma(g, 0x0D000000u32, EE_IN, 68);
        let mut v = 0u8;
        for b in 0..8u32 {
            v = (v << 1) | (g.read_half(EE_IN + 2 * (4 + b)) & 1) as u8;
        }
        check(t, v == f[40], "an addressed read keeps its data across a CPU store", "");
    }

    {
        // byte stores are stores too (they used to clock a read bit)
        let ee = ee_rom(t, "ee_stray_b");
        rm(&sav_path(&ee));
        let mut g = boot(&ee, -1);
        let g = &mut *g;
        flash_probe(g, false);
        check(t, g.storage.eeprom_ref().state == flag(EepromStateFlag::Ready), "three STRBs leave the chip ready", "");
        let data = [1u8, 2, 3, 4, 5, 6, 7, 8];
        ee_write(g, 0, &data, 6);
        check(
            t,
            g.storage.eeprom_ref().eeprom_size == Some(EepromSize::Kbit4) && ee_read(g, 0, 6) == data.to_vec(),
            "a blank 4 Kbit chip: sized by the 73-bit write, which reads back",
            "",
        );
        g.write_save();
        check(t, read_file(&sav_path(&ee)).len() == 0x200, "and saves 512 bytes", "");
    }

    {
        // a 64 Kbit chip is still sized by its 17-bit read request
        let ee = ee_rom(t, "ee_64k");
        let f = chip_image(0x2000, 3);
        std::fs::write(sav_path(&ee), &f).unwrap();
        let mut g = boot(&ee, -1);
        let g = &mut *g;
        flash_probe(g, true);
        let got = ee_read(g, 0x155, 14);
        check(
            t,
            g.storage.eeprom_ref().eeprom_size == Some(EepromSize::Kbit64) && got == file_block(&f, 0x155),
            "64 Kbit: block 0x155 reads back",
            &hex(&got),
        );
    }

    // ===========================================================================
    println!("=== Save states ===");

    {
        rm(&sav_path(&rtc_rom));
        let mut g = boot(&rtc_rom, E);
        let g = &mut *g;
        rtc_write_bytes(g, CMD_DATETIME_W, &regs(2040, 10, 10, 3, 10, 10, 10));
        rtc_write_bytes(g, CMD_STATUS_W, &[0x42u8]);
        let img = g.state_bytes(false);
        rtc_write_bytes(g, CMD_DATETIME_W, &regs(2001, 1, 1, 1, 1, 1, 1));
        rtc_write_bytes(g, CMD_STATUS_W, &[0x40u8]);
        check(t, g.load_state_bytes(&img), "state loads", "");
        check(
            t,
            datetime(g) == regs(2040, 10, 10, 3, 10, 10, 10) && status(g) == 0x42,
            "state restores the set clock and status",
            &hex(&datetime(g)),
        );
        // a fresh core (no .sav) loading it gets the same clock
        let mut g2 = boot(&rtc_rom, E);
        let g2 = &mut *g2;
        check(
            t,
            g2.load_state_bytes(&img) && datetime(g2) == regs(2040, 10, 10, 3, 10, 10, 10),
            "state carries the clock to another core",
            "",
        );
    }

    {
        // a clock set EARLIER than the source clock: the bias is negative
        rm(&sav_path(&rtc_rom));
        let mut g = boot(&rtc_rom, E);
        rtc_write_bytes(&mut g, CMD_DATETIME_W, &regs(2001, 2, 3, 6, 4, 5, 6));
        let img = g.state_bytes(false);
        let mut g2 = boot(&rtc_rom, E);
        let g2 = &mut *g2;
        check(
            t,
            g2.load_state_bytes(&img) && datetime(g2) == regs(2001, 2, 3, 6, 4, 5, 6),
            "a state with a negative clock bias loads",
            &hex(&datetime(g2)),
        );
    }

    {
        // an older payload revision (tests/states corpus): status migrates, clock unset
        const corpus: &str = "tests/states/inputrec.gba.v7.state";
        if Path::new(corpus).is_file() && Path::new("tests/roms/inputrec.gba").is_file() {
            let data = read_file(corpus);
            check(t, (1u8..=6u8).contains(&data[13]), "corpus entry predates GBA payload revision 7", "");
            let mut g = new_gba("", "tests/roms/inputrec.gba", false, true, false).expect("new_gba");
            g.post_init().expect("post_init");
            check(t, g.load_state_bytes(&data), "pre-revision-7 state loads", "");
            let rtc = &g.bus.gpio.rtc;
            check(
                t,
                rtc.status == 0x42 && !rtc.irq && !rtc.bias_set,
                "pre-7: status = old reads (bit 1 + 24h), clock follows the source",
                &format!("{:02X}", rtc.status),
            );
        } else {
            check(t, false, "corpus state and ROM present (run from the repo root)", "");
        }
    }

    // ===========================================================================
    println!("=== Solar sensor (Boktai) ===");

    {
        let mut rom = read_file(&make_rom(t, "boktai", &["SIIRTC_V001"]));
        for (i, c) in "U3IE".bytes().enumerate() {
            rom[0xAC + i] = c;
        }
        let path = t.dir.join("boktai.gba").to_string_lossy().into_owned();
        std::fs::write(&path, rom).unwrap();
        let mut g = boot(&path, E);
        let g = &mut *g;
        check(t, g.bus.gpio.solar_present, "a U3I* cart has the solar sensor", "");
        /// The game's loop: reset, then clock until the flag reads 1
        fn measure(g: &mut Gba) -> isize {
            gpio_w(g, 0xC8, 1);
            gpio_w(g, 0xC6, 7); // bits 0-2 out, bit 3 (flag) in
            gpio_w(g, 0xC4, 2); // reset
            gpio_w(g, 0xC4, 0);
            for n in 0..=0x100 {
                if (gpio_r(g, 0xC4) & 8u8) != 0 {
                    return n;
                }
                gpio_w(g, 0xC4, 1);
                gpio_w(g, 0xC4, 0);
            }
            -1
        }
        check(
            t,
            measure(g) == SOLAR_DARK as isize,
            "no sunlight: the flag rises at the dark level",
            &format!("{}", measure(g)),
        );
        g.bus.gpio.solar_level = 0x50;
        check(t, measure(g) == 0x50, "sunlight: the flag rises sooner", &format!("{}", measure(g)));
        let plainrtc = make_rom(t, "plainrtc", &["SIIRTC_V001"]);
        let plain = boot(&plainrtc, E);
        check(t, !plain.bus.gpio.solar_present, "other RTC carts have no solar sensor", "");
    }

    println!("=== A save with no clock record, first written in an online session ===");
    {
        let rom = make_rom(t, "rtcnorecord", &["SIIRTC_V001", "FLASH512_V131"]);
        std::fs::write(sav_path(&rom), chip_image(0x10000, 5)).unwrap();
        set_local_zone_offset_hook(Some(|_| 9 * 3600));
        let mut g = boot(&rom, E);
        g.storage.dirty = true;
        g.write_save();
        set_local_zone_offset_hook(None);
        let c = parse_trailer(&trailer_of(&read_file(&sav_path(&rom)))).expect("a trailer");
        check(t, c.seconds - c.latch == 9 * 3600, "the record is in the host's local time", &cal_str(&from_calendar_seconds(c.seconds)));
    }

    let _ = std::fs::remove_dir_all(&t.dir);
    if t.failures > 0 {
        println!("\n{} failure(s)", t.failures);
        std::process::exit(1);
    }
    println!("\nall GBA RTC tests passed");
}
