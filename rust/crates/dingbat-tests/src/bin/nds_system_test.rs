//! Port of tests/nds_system_test.nim: DS system devices (nds/io/): the maths
//! unit, the RTC's serial protocol, the card's save chip and its type
//! detection, the IPC FIFOs' IRQ edges and the card's timed transfers --
//! each driven through its registers as the CPUs would, checked against
//! GBATEK.
//!
//! PORT: the components' `sched`/`irq` cursors are parameters (PORT_NOTES.md
//! "Cursors"): the test owns the scheduler and IRQ controllers and passes
//! them. Where the Nim leaves a cursor nil (`new_rtc()`), a fresh scheduler
//! and IrqCtl stand in.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::host::unix_now;
use dingbat_core::gba::rtc_calendar::{from_bcd, from_calendar_seconds, local_zone_offset};
use dingbat_core::nds::backup::{deselect, image_len, new_backup, set_data, transfer};
use dingbat_core::nds::cart;
use dingbat_core::nds::cart::new_cart;
use dingbat_core::nds::divsqrt::{self, new_divsqrt};
use dingbat_core::nds::ipc::{self, new_ipc};
use dingbat_core::nds::rtc::{self, new_rtc};
use dingbat_core::nds::sched::{new_nds_scheduler, next_at, pop_due};
use dingbat_core::nds::types::*;
use std::cell::Cell;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        failures.set(failures.get() + 1);
    }
}

const ALL: u32 = 0xFFFF_FFFFu32;

fn to_hex(b: u8) -> String {
    format!("{:02X}", b)
}

// ---------------------------------------------------------------------------
// Maths unit

fn div64(d: &mut DivSqrt, s: &mut NdsScheduler, mode: u32, n: i64, m: i64) {
    divsqrt::write_reg(d, s, 0x280, mode, ALL);
    divsqrt::write_reg(d, s, 0x290, (n as u64) as u32, ALL);
    divsqrt::write_reg(d, s, 0x294, ((n as u64) >> 32) as u32, ALL);
    divsqrt::write_reg(d, s, 0x298, (m as u64) as u32, ALL);
    divsqrt::write_reg(d, s, 0x29C, ((m as u64) >> 32) as u32, ALL);
}

fn q64(d: &DivSqrt, s: &mut NdsScheduler) -> u64 {
    (divsqrt::read_reg(d, s, 0x2A0) as u64) | ((divsqrt::read_reg(d, s, 0x2A4) as u64) << 32)
}

fn r64(d: &DivSqrt, s: &mut NdsScheduler) -> u64 {
    (divsqrt::read_reg(d, s, 0x2A8) as u64) | ((divsqrt::read_reg(d, s, 0x2AC) as u64) << 32)
}

fn divsqrt_unit() {
    println!("maths unit");
    let mut s = new_nds_scheduler();
    let mut d = new_divsqrt();
    let s = &mut s;
    let d = &mut d;
    div64(d, s, 0, 100, -7);
    check(q64(d, s) == (-14i64) as u64 && r64(d, s) == 2u64, "32/32: 100 / -7 = -14 r 2", "");
    div64(d, s, 0, 5, 0);
    // DIV0: result -1 (sign opposite to the numerator), upper half inverted
    check(q64(d, s) == 0x0000_0000_FFFF_FFFFu64 && r64(d, s) == 5, "32/32 by zero: -1 with upper half inverted", "");
    check((divsqrt::read_reg(d, s, 0x280) & 0x4000) != 0, "DIV0 flag on a zero 64-bit denominator", "");
    div64(d, s, 0, i32::MIN as i64, -1);
    check(q64(d, s) == 0x0000_0000_8000_0000u64, "32/32 -MAX/-1: -MAX with upper half inverted", "");
    div64(d, s, 1, -1_000_000_000_000i64, 3);
    check(q64(d, s) as i64 == -333_333_333_333i64 && r64(d, s) as i64 == -1, "64/32: -10^12 / 3", "");
    div64(d, s, 2, i64::MIN, -1);
    check(q64(d, s) == 0x8000_0000_0000_0000u64, "64/64 -MAX/-1 = -MAX", "");
    div64(d, s, 1, 9, 0x1_0000_0000i64);
    check(
        (divsqrt::read_reg(d, s, 0x280) & 0x4000) == 0 && q64(d, s) == 0xFFFF_FFFF_FFFF_FFFFu64,
        "64/32 by a denominator whose low half is 0: -1, no DIV0 flag",
        "",
    );
    // busy: 34 bus cycles = 68 master
    s.now = 1000;
    div64(d, s, 2, 10, 3);
    check((divsqrt::read_reg(d, s, 0x280) & 0x8000) != 0, "busy right after the write", "");
    s.now = 1000 + 67;
    check((divsqrt::read_reg(d, s, 0x280) & 0x8000) != 0, "busy at 33.5 bus cycles", "");
    s.now = 1000 + 68;
    check((divsqrt::read_reg(d, s, 0x280) & 0x8000) == 0, "ready after 34 bus cycles", "");
    // roots
    divsqrt::write_reg(d, s, 0x2B0, 1, ALL);
    divsqrt::write_reg(d, s, 0x2B8, ALL, ALL);
    divsqrt::write_reg(d, s, 0x2BC, ALL, ALL);
    check(divsqrt::read_reg(d, s, 0x2B4) == 0xFFFF_FFFFu32, "sqrt(2^64 - 1) = 2^32 - 1", "");
    divsqrt::write_reg(d, s, 0x2B8, 0, ALL);
    divsqrt::write_reg(d, s, 0x2BC, 0x4000_0000u32, ALL);
    check(divsqrt::read_reg(d, s, 0x2B4) == 0x8000_0000u32, "sqrt(2^62) = 2^31", "");
    divsqrt::write_reg(d, s, 0x2B0, 0, ALL); // 32-bit mode ignores the upper word
    check(divsqrt::read_reg(d, s, 0x2B4) == 0, "32-bit root ignores PARAM's upper half", "");
    s.now = 5000;
    divsqrt::write_reg(d, s, 0x2B8, 99, ALL);
    check(
        divsqrt::read_reg(d, s, 0x2B4) == 9 && (divsqrt::read_reg(d, s, 0x2B0) & 0x8000) != 0,
        "sqrt(99) = 9, busy",
        "",
    );
    s.now = 5000 + 26;
    check((divsqrt::read_reg(d, s, 0x2B0) & 0x8000) == 0, "root ready after 13 bus cycles", "");
}

// ---------------------------------------------------------------------------
// RTC: bit-banged through the GPIO port as calico does

const CS: u16 = 4u16;
const SCK: u16 = 2u16;
const DIR: u16 = 0x70u16; // data, clock and select driven by the CPU
const DIR_IN: u16 = 0x60u16; // data as input

struct RtcRig {
    r: Rtc,
    sched: NdsScheduler,
    irq: IrqCtl,
}

fn rtc_write(g: &mut RtcRig, v: u16) {
    rtc::write_reg(&mut g.r, &mut g.sched, &mut g.irq, v);
}

fn rtc_begin(g: &mut RtcRig) {
    rtc_write(g, DIR | SCK);
    rtc_write(g, DIR | SCK | CS);
}

fn rtc_out(g: &mut RtcRig, b: u8, msb_first: bool) {
    for i in 0..=7 {
        let bit = if msb_first { (b >> (7 - i)) & 1 } else { (b >> i) & 1 };
        rtc_write(g, DIR | CS | bit as u16);
        rtc_write(g, DIR | CS | SCK | bit as u16);
    }
}

fn rtc_in(g: &mut RtcRig) -> u8 {
    let mut result = 0u8;
    for i in 0..=7 {
        rtc_write(g, DIR_IN | CS);
        rtc_write(g, DIR_IN | CS | SCK);
        result = result | (((rtc::read_reg(&g.r) & 1) as u8) << i);
    }
    result
}

fn rtc_end(g: &mut RtcRig) {
    rtc_write(g, DIR | SCK);
}

fn rtc_unit() {
    println!("RTC");
    // PORT: the Nim Rtc has nil cursors here; a fresh scheduler (no events
    // booked: no interrupt mode is selected) and IrqCtl stand in.
    let mut g = RtcRig { r: new_rtc(), sched: new_nds_scheduler(), irq: IrqCtl::default() };
    let g = &mut g;
    rtc_begin(g);
    rtc_out(g, 0x86, false); // status 1, read (LSB-first command)
    let st1 = rtc_in(g);
    rtc_end(g);
    check((st1 & 0x02) != 0, "status 1 reads 24-hour mode", &format!("0x{}", st1));
    // date+time read, command sent MSB first (0x65 = reg 2 read in that order)
    rtc_begin(g);
    rtc_out(g, 0x65, true);
    let mut t = [0u8; 7];
    for i in 0..=6 {
        t[i] = rtc_in(g);
    }
    rtc_end(g);
    let now = unix_now();
    let host = from_calendar_seconds(now + local_zone_offset(now));
    check(
        from_bcd(t[0]) == host.year % 100 && from_bcd(t[1]) == host.month,
        "date read gives the host's year and month (MSB-first command)",
        "",
    );
    // write 2031-07-04 23:59:58, read back
    rtc_begin(g);
    rtc_out(g, 0x26, false); // date+time write
    for b in [0x31u8, 0x07, 0x04, 0x05, 0x23, 0x59, 0x58] {
        rtc_out(g, b, false);
    }
    rtc_end(g);
    rtc_begin(g);
    rtc_out(g, 0xA6, false);
    for i in 0..=6 {
        t[i] = rtc_in(g);
    }
    rtc_end(g);
    check(t[0] == 0x31 && t[1] == 0x07 && t[2] == 0x04 && t[3] == 0x05, "written date reads back with its weekday", "");
    check(
        (t[4] & 0x3F) == 0x23 && (t[4] & 0x40) != 0 && t[5] == 0x59,
        "hour reads back with the PM flag (bit 6) in 24-hour mode",
        "",
    );
}

// ---------------------------------------------------------------------------
// Save chip

fn spi(b: &mut Backup, bytes: &[u8], pcs: &[u32]) -> Vec<u8> {
    let mut result = Vec::new();
    for (i, &v) in bytes.iter().enumerate() {
        result.push(transfer(b, v, pcs[std::cmp::min(i, pcs.len() - 1)]));
    }
    deselect(b);
    result
}

fn backup_unit() {
    println!("save chip");
    // EEPROM 64K detected from a write with 2 address bytes sent from one pc
    let mut b = new_backup();
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0x12, 0x34, 0xAA, 0xBB], &[0x100u32, 0x200, 0x200, 0x300, 0x300]);
    check(b.kind == bkEeprom && b.data.len() == 64 * 1024, "2 address bytes: 16-bit EEPROM", "");
    let r = spi(&mut b, &[0x03u8, 0x12, 0x34, 0, 0], &[0x100u32, 0x200, 0x200, 0x300, 0x300]);
    check(r[3] == 0xAA && r[4] == 0xBB, "EEPROM write then read back", "");
    let _ = spi(&mut b, &[0x02u8, 0x00, 0x00, 0x11], &[0x100u32, 0x200, 0x200, 0x300]);
    let r2 = spi(&mut b, &[0x03u8, 0x00, 0x00, 0], &[0x100u32, 0x200, 0x200, 0x300]);
    check(r2[3] == 0xFF, "a write without WREN is ignored (WEL dropped by the last write)", "");
    let st = spi(&mut b, &[0x05u8, 0], &[0x100u32]);
    check(st[1] == 0x00, "16-bit EEPROM status reads 0", "");
    // 0.5K EEPROM: one address byte, A8 in the command (0B = read high half)
    b = new_backup();
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x0Au8, 0x05, 0x77], &[0x100u32, 0x200, 0x300]);
    check(b.kind == bkEeprom512, "1 address byte: 0.5K EEPROM", "");
    check(b.data[0x105] == 0x77, "WRHI writes the upper 256 bytes", "");
    check((spi(&mut b, &[0x05u8, 0], &[0x100u32])[1] & 0xF0) == 0xF0, "0.5K EEPROM status has bits 4-7 set", "");
    // FLASH: RDID picks it; page program clears bits, page write replaces, erase
    b = new_backup();
    let id = spi(&mut b, &[0x9Fu8, 0, 0, 0], &[0x100u32]);
    check(
        b.kind == bkFlash && id[1] == 0x20 && id[2] == 0x40 && id[3] == 0x13,
        "RDID picks FLASH, 512K ST id 20 40 13",
        "",
    );
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x0Au8, 0x00, 0x01, 0x00, 0xF0, 0x0F], &[0x100u32]);
    check(b.data[0x100] == 0xF0 && b.data[0x101] == 0x0F, "FLASH page write", "");
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0x00, 0x01, 0x00, 0x3C], &[0x100u32]);
    check(b.data[0x100] == 0x30, "FLASH page program only clears bits", "");
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0xDBu8, 0x00, 0x01, 0x80], &[0x100u32]);
    check(b.data[0x100] == 0xFF && b.data[0x101] == 0xFF, "FLASH page erase", "");
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x0Au8, 0x00, 0x02, 0x00, 0x5A], &[0x100u32]);
    let fr = spi(&mut b, &[0x0Bu8, 0x00, 0x02, 0x00, 0xEE, 0], &[0x100u32]);
    check(fr[5] == 0x5A, "FLASH fast read skips one dummy byte", "");
    // a save file picks the chip by its size
    b = new_backup();
    let mut sv = vec![0u8; 8192];
    sv[5] = 0x42;
    set_data(&mut b, sv);
    check(
        b.kind == bkEeprom && spi(&mut b, &[0x03u8, 0, 5, 0], &[0x100u32])[3] == 0x42,
        "an 8K save loads as a 16-bit EEPROM",
        "",
    );
}

// GBATEK "DS Cartridge Backup": every chip type, status/ID replies, page
// wrap, write protect, and how save files of other sizes are fitted
// (docs/nds/saves.md).

const KB: isize = 1024;
// address bytes from one pc, data from another, as the SDK sends them
fn cmd_pcs(n: isize) -> Vec<u32> {
    let mut result = vec![0x100u32];
    for i in 0..n {
        result.push(0x200);
    }
    result.push(0x300);
    result
}

fn filled(n: isize, v: u8) -> Vec<u8> {
    let mut result = vec![0u8; n as usize];
    for x in result.iter_mut() {
        *x = v;
    }
    result
}

fn backup_chips() {
    println!("save chip types");
    // RDSR and RDID by type (GBATEK detection table: 0.5K F0h, 16-bit 00h,
    // EEPROM/FRAM RDID FFh; FLASH ids from the chip list)
    for (size, st, id) in [
        (512, 0xF0u8, [0xFFu8, 0xFF, 0xFF]),
        (8 * KB, 0x00u8, [0xFFu8, 0xFF, 0xFF]),
        (32 * KB, 0x00u8, [0xFFu8, 0xFF, 0xFF]),
        (64 * KB, 0x00u8, [0xFFu8, 0xFF, 0xFF]),
        (128 * KB, 0x00u8, [0xFFu8, 0xFF, 0xFF]),
        (256 * KB, 0x00u8, [0x20u8, 0x40, 0x12]),
        (512 * KB, 0x00u8, [0x20u8, 0x40, 0x13]),
        (1024 * KB, 0x00u8, [0x20u8, 0x40, 0x14]),
        (8192 * KB, 0x00u8, [0xC2u8, 0x20, 0x17]),
    ] {
        let mut b = new_backup();
        set_data(&mut b, filled(size, 0xFF));
        let s = spi(&mut b, &[0x05u8, 0], &[0x100u32]);
        let r = spi(&mut b, &[0x9Fu8, 0, 0, 0], &[0x100u32]);
        check(
            s[1] == st && r[1..=3] == id[..] && b.data.len() as isize == size,
            &format!("{}K: RDSR {}, RDID {}{}{}", size / KB, to_hex(st), to_hex(id[0]), to_hex(id[1]), to_hex(id[2])),
            &format!("{} {}{}{}", to_hex(s[1]), to_hex(r[1]), to_hex(r[2]), to_hex(r[3])),
        );
    }
    // an unformatted chip reads FFh, whatever the game asks first
    let mut b = new_backup();
    let blank = spi(&mut b, &[0x03u8, 0x00, 0x10, 0, 0], &cmd_pcs(2));
    check(blank[3] == 0xFF && blank[4] == 0xFF && !b.dirty, "an unformatted chip reads FFh", "");
    // page wrap: 8K EEPROM 32 bytes, 64K 128, 0.5K 16; FRAM none
    for (size, page) in [(8 * KB, 32isize), (64 * KB, 128)] {
        b = new_backup();
        set_data(&mut b, filled(size, 0xFF));
        let mut w = vec![0x02u8, 0x00, (page - 2) as u8];
        for i in 0..=3 {
            w.push((0xA0 + i) as u8);
        }
        let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
        let _ = spi(&mut b, &w, &[0x100u32]);
        let p = page as usize;
        check(
            b.data[p - 2] == 0xA0
                && b.data[p - 1] == 0xA1
                && b.data[0] == 0xA2
                && b.data[1] == 0xA3
                && b.data[p] == 0xFF,
            &format!("{}K EEPROM: a write wraps in its {}-byte page", size / KB, page),
            "",
        );
    }
    b = new_backup();
    set_data(&mut b, filled(512, 0xFF));
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x0Au8, 0x0F, 0x11, 0x22], &[0x100u32]);
    check(b.data[0x10F] == 0x11 && b.data[0x100] == 0x22, "0.5K EEPROM: WRHI wraps in its 16-byte page", "");
    b = new_backup();
    set_data(&mut b, filled(32 * KB, 0xFF));
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0x00, 0xFF, 0x11, 0x22], &[0x100u32]);
    check(b.kind == bkFram && b.data[0xFF] == 0x11 && b.data[0x100] == 0x22, "FRAM: no page limit", "");
    // write protect (status bits 2-3), WRSR needs WREN and drops WEL
    b = new_backup();
    set_data(&mut b, filled(64 * KB, 0xFF));
    let _ = spi(&mut b, &[0x01u8, 0x04], &[0x100u32]);
    check(spi(&mut b, &[0x05u8, 0], &[0x100u32])[1] == 0x00, "WRSR without WREN is ignored", "");
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x01u8, 0x04], &[0x100u32]);
    check(spi(&mut b, &[0x05u8, 0], &[0x100u32])[1] == 0x04, "WRSR sets WP = upper quarter, WEL drops", "");
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0xC0, 0x00, 0x55], &[0x100u32]);
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0xBF, 0xFF, 0x66], &[0x100u32]);
    check(b.data[0xC000] == 0xFF && b.data[0xBFFF] == 0x66, "WP: the upper quarter refuses writes", "");
    b = new_backup();
    set_data(&mut b, filled(512 * KB, 0xFF));
    let _ = spi(&mut b, &[0x9Fu8, 0, 0, 0], &[0x100u32]);
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x01u8, 0x0C], &[0x100u32]);
    check((spi(&mut b, &[0x05u8, 0], &[0x100u32])[1] & 0x0C) == 0, "FLASH has no WRSR", "");
    // FLASH page program wraps in its 256-byte page
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x0Au8, 0x00, 0x01, 0xFF, 0x11, 0x22], &[0x100u32]);
    check(b.data[0x1FF] == 0x11 && b.data[0x100] == 0x22, "FLASH page write wraps in its page", "");
}

fn backup_files() {
    println!("save files");
    // sizes that name a chip
    for (size, k) in
        [(512, bkEeprom512), (8 * KB, bkEeprom), (32 * KB, bkFram), (64 * KB, bkEeprom), (128 * KB, bkEeprom128k)]
    {
        let mut b = new_backup();
        set_data(&mut b, filled(size, 0x5A));
        check(b.kind == k && b.data.len() as isize == size && !b.dirty, &format!("{} bytes: {:?}", size, k), "");
    }
    // a FLASH-size file is a hint: the game's 3 address bytes confirm it
    let mut b = new_backup();
    let mut sv = filled(512 * KB, 0xFF);
    sv[0x40000] = 0x77;
    set_data(&mut b, sv);
    let r = spi(&mut b, &[0x03u8, 0x04, 0x00, 0x00, 0], &cmd_pcs(3));
    check(
        b.kind == bkFlash && b.data.len() as isize == 512 * KB && r[4] == 0x77 && !b.dirty,
        "512K file + 24-bit reads: FLASH 512K as loaded",
        "",
    );
    // padded: a 512K file of an EEPROM game (16-bit reads) keeps its first 64K
    b = new_backup();
    sv = filled(512 * KB, 0xFF);
    for i in 0..8 * KB {
        sv[i as usize] = (i & 0x7F) as u8;
    }
    set_data(&mut b, sv);
    let r2 = spi(&mut b, &[0x03u8, 0x00, 0x05, 0], &cmd_pcs(2));
    check(
        b.kind == bkEeprom && b.data.len() as isize == 64 * KB && r2[3] == 5 && b.dirty && b.dropped == 0,
        "512K FFh-padded file + 16-bit reads: 64K EEPROM, data kept, stored fitted",
        "",
    );
    // mirror padding: a 0.5K image repeated to 8K is also padding
    b = new_backup();
    sv = vec![0u8; 3 * 512];
    for i in 0..sv.len() {
        sv[i] = ((i % 512) ^ 0x33) as u8;
    }
    set_data(&mut b, sv);
    let _ = spi(&mut b, &[0x03u8, 0x07, 0], &cmd_pcs(1));
    check(
        b.kind == bkEeprom512 && b.data.len() == 512 && b.data[7] == (7 ^ 0x33) && b.dropped == 0,
        "a mirrored 0.5K image: 0.5K EEPROM",
        "",
    );
    // excess that is not padding is reported, and not stored until the game writes
    b = new_backup();
    sv = filled(300 * KB, 0x00);
    sv[(100 * KB) as usize] = 1;
    set_data(&mut b, sv);
    let _ = spi(&mut b, &[0x03u8, 0x00, 0x00, 0], &cmd_pcs(2));
    check(
        b.kind == bkEeprom && b.dropped == 300 * KB - 64 * KB && !b.dirty,
        "non-padding past the chip: counted in `dropped`, not stored",
        "",
    );
    // trimmed FLASH file: grows to the next FLASH size, erased
    b = new_backup();
    sv = filled(300 * KB, 0x12);
    set_data(&mut b, sv);
    let _ = spi(&mut b, &[0x03u8, 0x00, 0x00, 0x00, 0], &cmd_pcs(3));
    check(
        b.kind == bkFlash
            && b.data.len() as isize == 512 * KB
            && b.data[(300 * KB - 1) as usize] == 0x12
            && b.data[(300 * KB) as usize] == 0xFF
            && b.dirty,
        "a trimmed 300K file: FLASH 512K, FFh after",
        "",
    );
    // the .dsv text footer is stripped
    b = new_backup();
    sv = filled(8 * KB, 0x44);
    let footer = "|<--Snip above here to create a raw sav by excluding this savedata footer:";
    for ch in footer.bytes() {
        sv.push(ch);
    }
    for i in 0..32 {
        sv.push(i as u8);
    }
    for ch in "SAVE-|".bytes() {
        sv.push(ch);
    }
    check(image_len(&sv) == 8 * KB, "image_len finds the footer", "");
    set_data(&mut b, sv);
    check(b.kind == bkEeprom && b.data.len() as isize == 8 * KB && b.dirty, "8K + footer: 8K EEPROM, stored raw", "");
    // no file: a FLASH grows to what the game addresses (1M, 8M games)
    b = new_backup();
    let _ = spi(&mut b, &[0x03u8, 0x0F, 0x00, 0x00, 0], &cmd_pcs(3));
    check(b.kind == bkFlash && b.data.len() as isize == 1024 * KB, "no file, a read at 0F0000h: FLASH 1M", "");
    check(spi(&mut b, &[0x9Fu8, 0, 0, 0], &[0x100u32])[3] == 0x14, "... whose RDID says 1M", "");
    // 24-bit EEPROM (128K) vs FLASH: a 02h write that sets bits is the EEPROM
    b = new_backup();
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0x00, 0x00, 0x10, 0x55], &cmd_pcs(3));
    check(b.kind == bkFlash && b.data[0x10] == 0x55, "a first 24-bit write: FLASH so far", "");
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0x00, 0x00, 0x10, 0xAA], &cmd_pcs(3));
    check(
        b.kind == bkEeprom128k && b.data.len() as isize == 128 * KB && b.data[0x10] == 0xAA,
        "rewriting it with set bits: 128K EEPROM",
        "",
    );
    b = new_backup();
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x0Au8, 0x00, 0x00, 0x10, 0x55], &cmd_pcs(3));
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0x00, 0x00, 0x10, 0xAA], &cmd_pcs(3));
    check(b.kind == bkFlash && b.data[0x10] == 0x00, "after a page write it stays FLASH (02h ANDs)", "");
    // re-detection while unwritten (GBATEK: Over the Hedge, 8K then 0.5K)
    b = new_backup();
    let _ = spi(&mut b, &[0x03u8, 0x00, 0x00, 0], &cmd_pcs(2));
    check(b.kind == bkEeprom, "16-bit reads: EEPROM", "");
    let _ = spi(&mut b, &[0x03u8, 0x00, 0], &cmd_pcs(1));
    check(b.kind == bkEeprom512 && b.data.len() == 512, "then 8-bit reads: 0.5K EEPROM", "");
    let _ = spi(&mut b, &[0x06u8], &[0x100u32]);
    let _ = spi(&mut b, &[0x02u8, 0x01, 0x99], &cmd_pcs(1));
    let _ = spi(&mut b, &[0x03u8, 0x00, 0x00, 0], &cmd_pcs(2));
    check(b.kind == bkEeprom512 && b.data[1] == 0x99, "written: the kind stays", "");
    // Rune Factory (ARFx): 64K EEPROM forced (GBATEK)
    let mut rom = vec![0u8; 0x1000];
    for (i, ch) in "ARFE".bytes().enumerate() {
        rom[0x0C + i] = ch;
    }
    let mut c = new_cart(rom);
    check(c.backup.kind == bkEeprom && c.backup.data.len() as isize == 64 * KB, "ARFx: 64K EEPROM forced", "");
    set_data(&mut c.backup, filled(512 * KB, 0xFF));
    check(c.backup.kind == bkEeprom && c.backup.data.len() as isize == 64 * KB, "... whatever file it gets", "");
}

// ---------------------------------------------------------------------------
// IPC FIFO IRQ edges

fn ipc_unit() {
    println!("IPC");
    let mut i9 = IrqCtl::default();
    let mut i7 = IrqCtl::default();
    let mut p = new_ipc();
    ipc::write_fifocnt(&mut p, &mut i9, &mut i7, true, 0x8000 | 0x4, ALL); // ARM9: enable, send-empty IRQ
    check((i9.iff & (1u32 << 17)) != 0, "enabling send-empty IRQ over an empty FIFO raises IF.17", "");
    i9.iff = 0;
    ipc::write_fifocnt(&mut p, &mut i9, &mut i7, false, 0x8000 | 0x400, ALL); // ARM7: enable, recv IRQ
    ipc::send(&mut p, &mut i9, &mut i7, true, 0x1234);
    check((i7.iff & (1u32 << 18)) != 0, "a word into an empty FIFO raises the receiver's IF.18", "");
    check(
        ipc::recv(&mut p, &mut i9, &mut i7, false) == 0x1234 && (i9.iff & (1u32 << 17)) != 0,
        "emptying the FIFO raises the sender's IF.17",
        "",
    );
    check(
        ipc::recv(&mut p, &mut i9, &mut i7, false) == 0x1234 && (ipc::read_fifocnt(&p, false) & 0x4000) != 0,
        "reading an empty FIFO repeats the last word and sets the error bit",
        "",
    );
    i9.iff = 0;
    ipc::send(&mut p, &mut i9, &mut i7, true, 1);
    ipc::send(&mut p, &mut i9, &mut i7, true, 2);
    ipc::write_fifocnt(&mut p, &mut i9, &mut i7, true, 0x8000 | 0x4 | 0x8, ALL); // clear
    check(
        (i9.iff & (1u32 << 17)) != 0 && (ipc::read_fifocnt(&p, true) & 1) != 0,
        "clearing a non-empty send FIFO raises IF.17",
        "",
    );
    for k in 0..=16 {
        ipc::send(&mut p, &mut i9, &mut i7, true, k as u32);
    }
    check(
        (ipc::read_fifocnt(&p, true) & 0x4000) != 0 && (ipc::read_fifocnt(&p, true) & 2) != 0,
        "a 17th word sets the error bit and the FIFO reads full",
        "",
    );
}

// ---------------------------------------------------------------------------
// Card: timed KEY2 data reads

fn cart_unit() {
    println!("card");
    let mut s = new_nds_scheduler();
    let mut rom = vec![0u8; 0x10000];
    for k in 0..rom.len() {
        rom[k] = ((k & 0xFF) as u8) ^ ((k >> 8) as u8);
    }
    let mut irq9 = IrqCtl::default();
    let mut irq7 = IrqCtl::default();
    let mut c = new_cart(rom.clone());
    cart::write_reg(&mut c, &mut irq9, &mut irq7, &mut s, 0x1A0, 0x8000 | 0x4000, 0xFFFF, 0, false); // slot on, transfer IRQ
    cart::write_reg(&mut c, &mut irq9, &mut irq7, &mut s, 0x1A8, 0x8000_00B7u32, ALL, 0, false); // B7 00 00 80 00 -> 0x8000
    cart::write_reg(&mut c, &mut irq9, &mut irq7, &mut s, 0x1AC, 0, ALL, 0, false);
    s.now = 100;
    // start, 0x200 bytes, bus/5, KEY2 on commands and data (the card is in
    // KEY2 main mode, as after a boot, so the streams cancel)
    cart::write_reg(&mut c, &mut irq9, &mut irq7, &mut s, 0x1A4, 0xA140_6000u32, ALL, 0, false);
    check(!cart::data_ready(&c), "no word at the start of the transfer", "");
    // 8 command + 4 data bytes at 5 bus cycles (10 master) each
    check(next_at(&s) == 100 + 12 * 10, "first word due after 12 card bytes", &format!("{}", next_at(&s)));
    let mut ev = NdsEvent::default();
    let mut at: i64 = 0;
    s.now = next_at(&s);
    let _ = pop_due(&mut s, &mut ev, &mut at);
    cart::word_ready(&mut c);
    check(cart::data_ready(&c), "DRQ set when the word arrives", "");
    let w = cart::read_data(&mut c, &mut irq9, &mut irq7, &mut s);
    let want = (rom[0x8000] as u32)
        | ((rom[0x8001] as u32) << 8)
        | ((rom[0x8002] as u32) << 16)
        | ((rom[0x8003] as u32) << 24);
    check(w == want && !cart::data_ready(&c), "first word is ROM 0x8000, DRQ clears", "");
    check(next_at(&s) == s.now + 4 * 10, "next word 4 card bytes later", "");
    for k in 1..128 {
        s.now = next_at(&s);
        let _ = pop_due(&mut s, &mut ev, &mut at);
        cart::word_ready(&mut c);
        let _ = cart::read_data(&mut c, &mut irq9, &mut irq7, &mut s);
    }
    check(
        (cart::read_reg(&mut c, &mut s, 0x1A4) & 0x8000_0000u32) == 0 && (irq9.iff & (1u32 << 19)) != 0,
        "0x200 bytes end the transfer with IF.19",
        "",
    );
}

fn main() {
    divsqrt_unit();
    rtc_unit();
    backup_unit();
    backup_chips();
    backup_files();
    ipc_unit();
    cart_unit();

    if failures.get() > 0 {
        println!("{} failure(s)", failures.get());
        std::process::exit(1);
    }
    println!("all passed");
}
