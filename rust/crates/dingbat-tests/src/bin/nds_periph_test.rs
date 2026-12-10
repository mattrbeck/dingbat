//! Port of tests/nds_periph_test.nim: DS system peripherals
//! (nds/io/{rtc,spi,mic,input} and sleep in nds): RTC interrupts through
//! RCNT/SI, the clock adjustment, SPI transfer timing, the power manager, the
//! touchscreen controller's channels and microphone, firmware flash busy
//! times, sleep and the lid -- each driven through its registers as the ARM7
//! would, checked against GBATEK, the Seiko S-35190A and TI TSC2046
//! datasheets, or the values docs/nds/peripherals.md marks Assumed.
//!
//! PORT: the components' `sched`/`irq`/`input` cursors are parameters
//! (PORT_NOTES.md "Cursors"): each block owns the scheduler, IrqCtl and
//! Input the Nim wires in, and passes them.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::rtc_calendar::to_calendar_seconds;
use dingbat_core::nds::input;
use dingbat_core::nds::mic;
use dingbat_core::nds::nds::{new_nds, push_mic, run_frame, set_button, set_lid, set_touch};
use dingbat_core::nds::rtc::{self, TICK_HZ, new_rtc};
use dingbat_core::nds::sched::{self, MASTER_HZ, is_scheduled, new_nds_scheduler, next_at, pop_due};
use dingbat_core::nds::spi::{self, new_spi};
use dingbat_core::nds::types::*;
use dingbat_core::nim::nim_float_str;
use std::cell::Cell;
use std::f64::consts::PI;
use std::path::Path;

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

const IRQ_SIO: u32 = 1u32 << 7;
const IRQ_KEY: u32 = 1u32 << 12;
const IRQ_LID: u32 = 1u32 << 22;
const IRQ_SPI: u32 = 1u32 << 23;
const SEC: i64 = MASTER_HZ as i64;

/// Nim's `$` on a `seq[uint8]`.
fn seq_str(v: &[u8]) -> String {
    format!("@[{}]", v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", "))
}

// ---------------------------------------------------------------------------
// RTC: bit-banged as the ARM7 does (LSB-first commands)

const CS: u16 = 4u16;
const SCK: u16 = 2u16;
const DIR: u16 = 0x70u16;
const DIR_IN: u16 = 0x60u16;

fn rtc_cmd(r: &mut Rtc, s: &mut NdsScheduler, i: &mut IrqCtl, cmd: u8, params: &[u8]) {
    rtc::write_reg(r, s, i, DIR | SCK);
    rtc::write_reg(r, s, i, DIR | SCK | CS);
    for b in [vec![cmd], params.to_vec()].concat() {
        for k in 0..=7 {
            let bit = ((b >> k) & 1) as u16;
            rtc::write_reg(r, s, i, DIR | CS | bit);
            rtc::write_reg(r, s, i, DIR | CS | SCK | bit);
        }
    }
    rtc::write_reg(r, s, i, DIR | SCK);
}

fn rtc_read(r: &mut Rtc, s: &mut NdsScheduler, i: &mut IrqCtl, cmd: u8, n: isize) -> Vec<u8> {
    let mut result = Vec::new();
    rtc::write_reg(r, s, i, DIR | SCK);
    rtc::write_reg(r, s, i, DIR | SCK | CS);
    for k in 0..=7 {
        let bit = ((cmd >> k) & 1) as u16;
        rtc::write_reg(r, s, i, DIR | CS | bit);
        rtc::write_reg(r, s, i, DIR | CS | SCK | bit);
    }
    for _ in 0..n {
        let mut v = 0u8;
        for k in 0..=7 {
            rtc::write_reg(r, s, i, DIR_IN | CS);
            rtc::write_reg(r, s, i, DIR_IN | CS | SCK);
            v = v | (((rtc::read_reg(r) & 1) as u8) << k);
        }
        result.push(v);
    }
    rtc::write_reg(r, s, i, DIR | SCK);
    result
}

// command bytes: 0110 ccc r, LSB first
fn wcmd(reg: isize) -> u8 {
    (0x06 | (reg << 4)) as u8
}
fn rcmd(reg: isize) -> u8 {
    wcmd(reg) | 0x80
}

/// Advance the timeline to `t`, dispatching the RTC's events.
fn run_to(s: &mut NdsScheduler, r: &mut Rtc, i: &mut IrqCtl, t: i64) {
    let mut ev = NdsEvent::default();
    let mut at: i64 = 0;
    while next_at(s) <= t {
        s.now = next_at(s);
        while pop_due(s, &mut ev, &mut at) {
            if ev == evRtc {
                rtc::on_event(r, s, i);
            }
        }
    }
    s.now = t;
}

fn new_test_rtc(s: &mut NdsScheduler, start: i64) -> Rtc {
    let mut result = new_rtc();
    // PORT: `result.sched = s; result.irq = i` are the parameters of each call.
    rtc::set_fixed_clock(&mut result, s, start);
    result
}

fn rtc_freq() {
    println!("RTC: selected-frequency interrupt");
    let mut s = new_nds_scheduler();
    let mut i = IrqCtl::default();
    let mut r = new_test_rtc(&mut s, to_calendar_seconds(2024, 5, 6, 12, 0, 0));
    let (s, i, r) = (&mut s, &mut i, &mut r);
    rtc::write_rcnt(r, s, i, 0x8100, 0xFFFF); // GP mode, SI IRQ on
    rtc_cmd(r, s, i, wcmd(1), &[0x01u8]); // INT1 frequency register: 1 Hz
    rtc_cmd(r, s, i, wcmd(4), &[0x01u8]); // stat2: frequency steady interrupt
    // 1 Hz is low for the first half of each second: the next fall is 12:00:01
    let mut edges = 0;
    let mut t = s.now;
    for k in 1..=4 {
        t = k as i64 * SEC + 10_000;
        run_to(s, r, i, t);
        if (i.iff & IRQ_SIO) != 0 {
            edges += 1;
            i.iff = 0;
        }
    }
    check(edges == 4, "1 Hz: one SI fall (IF.7) per second", &format!("{}", edges));
    check((rtc::read_rcnt(r, s, i) & 4) == 0, "SI reads low just after the second turns", "");
    run_to(s, r, i, t + SEC / 2);
    check((rtc::read_rcnt(r, s, i) & 4) != 0, "SI reads high in the second half-second", "");
    // 2 Hz + 8 Hz ANDed: low while either is low -> falls at 0, 1/8, ..
    rtc_cmd(r, s, i, wcmd(1), &[0x0Au8]);
    i.iff = 0;
    let base = (s.now / SEC + 1) * SEC;
    run_to(s, r, i, base - 100);
    i.iff = 0;
    let mut falls = 0;
    for k in 0..64 {
        run_to(s, r, i, base + k as i64 * SEC / 64 + 2000);
        if (i.iff & IRQ_SIO) != 0 {
            falls += 1;
            i.iff = 0;
        }
    }
    // 8 Hz falls 8 times a second; 2 Hz's falls coincide with 8 Hz ones, and
    // while 2 Hz is low the 8 Hz falls don't show: 2 + 2 visible falls
    check(falls == 4, "2 Hz AND 8 Hz: four falls a second (datasheet Figure 19)", &format!("{}", falls));
    rtc_cmd(r, s, i, wcmd(4), &[0x00u8]);
    check(!is_scheduled(s, evRtc), "no event with no interrupt selected", "");
}

fn rtc_alarm() {
    println!("RTC: alarms and per-minute interrupts");
    let mut s = new_nds_scheduler();
    let mut i = IrqCtl::default();
    let mut r = new_test_rtc(&mut s, to_calendar_seconds(2024, 5, 6, 12, 34, 58));
    let (s, i, r) = (&mut s, &mut i, &mut r);
    rtc::write_rcnt(r, s, i, 0x8100, 0xFFFF);
    rtc_cmd(r, s, i, wcmd(4), &[0x04u8]); // alarm 1
    rtc_cmd(r, s, i, wcmd(1), &[0x00u8, 0x80 | 0x52, 0x80 | 0x35]); // any day, 12 PM, :35
    check(rtc::read_rcnt(r, s, i) == 0x8105 || (rtc::read_rcnt(r, s, i) & 4) != 0, "SI high before the alarm", "");
    let t = s.now + SEC;
    run_to(s, r, i, t);
    check((i.iff & IRQ_SIO) == 0, "no IRQ at 12:34:59", "");
    let t = s.now + SEC + 1000;
    run_to(s, r, i, t);
    check((i.iff & IRQ_SIO) != 0, "alarm 1 at 12:35:00 raises IF.7", "");
    let st = rtc_read(r, s, i, rcmd(0), 1)[0];
    check((st & 0x10) != 0, "status 1 INT1 flag set", &format!("{}", st));
    check((rtc_read(r, s, i, rcmd(0), 1)[0] & 0x10) == 0, "INT1 flag clears on read", "");
    check((rtc::read_rcnt(r, s, i) & 4) == 0, "/INT stays low after the flag is read", "");
    rtc_cmd(r, s, i, wcmd(4), &[0x00u8]);
    check((rtc::read_rcnt(r, s, i) & 4) != 0, "clearing INT1AE releases /INT", "");
    // alarm 2 with the hour compare off: every :36
    i.iff = 0;
    rtc_cmd(r, s, i, wcmd(4), &[0x40u8]);
    rtc_cmd(r, s, i, wcmd(5), &[0x00u8, 0x00, 0x80 | 0x36]);
    let t = s.now + 61 * SEC;
    run_to(s, r, i, t);
    check(
        (i.iff & IRQ_SIO) != 0 && (rtc_read(r, s, i, rcmd(0), 1)[0] & 0x20) != 0,
        "alarm 2 (minute only) raises IF.7 and the INT2 flag",
        "",
    );
    rtc_cmd(r, s, i, wcmd(4), &[0x00u8]);
    // per-minute edge: low from the next minute carry until the mode is left
    i.iff = 0;
    rtc_cmd(r, s, i, wcmd(4), &[0x02u8]);
    let t = s.now + 61 * SEC;
    run_to(s, r, i, t);
    check((i.iff & IRQ_SIO) != 0 && (rtc::read_rcnt(r, s, i) & 4) == 0, "per-minute edge: low after the carry", "");
    rtc_cmd(r, s, i, wcmd(4), &[0x00u8]);
    // minute-periodical 2: 7.81 ms pulse at each carry
    rtc_cmd(r, s, i, wcmd(4), &[0x07u8]);
    i.iff = 0;
    let carry = ((rtc::now_ticks(r, s) / (60 * TICK_HZ)) + 1) * 60 * TICK_HZ;
    let to_carry = (carry - rtc::now_ticks(r, s)) * SEC / TICK_HZ;
    let t = s.now + to_carry + SEC / 1000;
    run_to(s, r, i, t); // 1 ms into the minute
    check((i.iff & IRQ_SIO) != 0 && (rtc::read_rcnt(r, s, i) & 4) == 0, "minute-periodical 2: low at the carry", "");
    let t = s.now + SEC / 100;
    run_to(s, r, i, t); // 11 ms in
    check((rtc::read_rcnt(r, s, i) & 4) != 0, "minute-periodical 2: high again after 7.81 ms", "");
    // RCNT.8 off: the line still moves, no IRQ
    rtc::write_rcnt(r, s, i, 0x8000, 0xFFFF);
    i.iff = 0;
    let t = s.now + 60 * SEC;
    run_to(s, r, i, t);
    check((i.iff & IRQ_SIO) == 0, "RCNT.8 = 0: no IRQ", "");
}

fn rtc_rcnt_adjust() {
    println!("RTC: RCNT lines, clock adjustment, reset");
    let mut s = new_nds_scheduler();
    let mut i = IrqCtl::default();
    let mut r = new_test_rtc(&mut s, to_calendar_seconds(2030, 1, 1, 0, 0, 0));
    let (s, i, r) = (&mut s, &mut i, &mut r);
    rtc::write_rcnt(r, s, i, 0x8000, 0xFFFF);
    check(rtc::read_rcnt(r, s, i) == 0x800F, "GP mode, all inputs: pulled-up lines read 1", "");
    rtc::write_rcnt(r, s, i, 0x80F2, 0xFFFF);
    check(rtc::read_rcnt(r, s, i) == 0x80F2, "outputs read what they drive", "");
    rtc::write_rcnt(r, s, i, 0x0123, 0xFFFF);
    check(rtc::read_rcnt(r, s, i) == 0x0123, "outside GP mode RCNT reads back", "");
    // adjust: N = 63 every 20 s -> +63 * 3.052 ppm
    let t0 = rtc::now_ticks(r, s);
    rtc_cmd(r, s, i, wcmd(3), &[63u8]);
    let t = s.now + 1000 * SEC;
    run_to(s, r, i, t);
    let gained = rtc::now_ticks(r, s) - t0 - 1000 * TICK_HZ;
    check((gained - 6300).abs() <= 2, "adjust 63: +192.3 ppm (6300 ticks in 1000 s)", &format!("{}", gained));
    rtc_cmd(r, s, i, wcmd(3), &[0x80u8 | 127]); // every 60 s, N = 127: -1.017 ppm
    let t1 = rtc::now_ticks(r, s);
    let t = s.now + 10_000 * SEC;
    run_to(s, r, i, t);
    let lost = rtc::now_ticks(r, s) - t1 - 10_000 * TICK_HZ;
    check((lost + 333).abs() <= 2, "adjust FFh: -1.017 ppm", &format!("{}", lost));
    check(rtc_read(r, s, i, rcmd(3), 1)[0] == 0xFF, "adjust register reads back", "");
    // reset: 2000-01-01, 24-hour bit from the reset write
    rtc_cmd(r, s, i, wcmd(0), &[0x03u8]);
    let d = rtc_read(r, s, i, rcmd(2), 7);
    check(d[0] == 0 && d[1] == 1 && d[2] == 1 && d[4] == 0 && d[5] == 0, "reset: 2000-01-01 00:00", &seq_str(&d));
    check(rtc_read(r, s, i, rcmd(3), 1)[0] == 0, "reset clears the adjust register", "");
}

// ---------------------------------------------------------------------------
// SPI bus

/// PORT: the cursor targets the Nim Spi holds (`sched`, `irq`, `input`).
struct Wires {
    s: NdsScheduler,
    i: IrqCtl,
    inp: Input,
}

fn new_wires() -> Wires {
    Wires { s: new_nds_scheduler(), i: IrqCtl::default(), inp: Input::default() }
}

fn new_test_spi(lite: bool) -> Spi {
    let mut fw = vec![0u8; 256 * 1024];
    fw[0x1D] = if lite { 0x20 } else { 0xFF };
    // user settings at 0x3FE00 with the synthesized calibration
    fw[0x20] = ((0x3FE00 / 8) & 0xFF) as u8;
    fw[0x21] = ((0x3FE00 / 8) >> 8) as u8;
    let u = 0x3FE00;
    fw[u + 0x58] = 0x00;
    fw[u + 0x59] = 0x02;
    fw[u + 0x5A] = 0x00;
    fw[u + 0x5B] = 0x02;
    fw[u + 0x5C] = 1;
    fw[u + 0x5D] = 1;
    fw[u + 0x5E] = 0x00;
    fw[u + 0x5F] = 0x0E;
    fw[u + 0x60] = 0x00;
    fw[u + 0x61] = 0x0A;
    fw[u + 0x62] = 255;
    fw[u + 0x63] = 191;
    fw[u + 0x64] = 0x21; // backlight level 2
    fw[u + 0x170] = 0x7F; // copy 2 older
    let mut result = new_spi(fw);
    spi::set_sched(&mut result);
    result
}

fn xfer(sp: &mut Spi, w: &mut Wires, cnt: u16, v: u8) -> u8 {
    spi::write_cnt(sp, &mut w.s, &mut w.i, cnt as u32, 0xFFFF);
    spi::write_data(sp, &mut w.s, &mut w.i, &mut w.inp, v);
    while (spi::read_reg(sp, &mut w.s, &mut w.i, 0x1C0) & 0x80) != 0 {
        w.s.now += 2;
    }
    (spi::read_reg(sp, &mut w.s, &mut w.i, 0x1C0) >> 16) as u8
}

const PM: u16 = 0x8802u16; // power manager, hold, 1 MHz
const PM_LAST: u16 = 0x8002u16;
const TSC: u16 = 0x8A01u16; // touchscreen, hold, 2 MHz
const TSC_LAST: u16 = 0x8201u16;
const FL: u16 = 0x8900u16; // firmware, hold, 4 MHz
const FL_LAST: u16 = 0x8100u16;

fn pm_read(sp: &mut Spi, w: &mut Wires, reg: isize) -> u8 {
    let _ = xfer(sp, w, PM, (0x80 | reg) as u8);
    xfer(sp, w, PM_LAST, 0)
}

fn pm_write(sp: &mut Spi, w: &mut Wires, reg: isize, v: u8) {
    let _ = xfer(sp, w, PM, reg as u8);
    let _ = xfer(sp, w, PM_LAST, v);
}

fn tsc_read(sp: &mut Spi, w: &mut Wires, control: u8) -> isize {
    let _ = xfer(sp, w, TSC, control);
    let hi = xfer(sp, w, TSC, 0);
    let lo = xfer(sp, w, TSC_LAST, 0);
    if (control & 8) != 0 {
        ((hi as isize) << 1 | (lo as isize) >> 7) & 0xFF
    } else {
        ((hi as isize) << 5 | (lo as isize) >> 3) & 0xFFF
    }
}

fn spi_timing() {
    println!("SPI transfer timing");
    let mut w = new_wires();
    let w = &mut w;
    let mut sp = new_test_spi(false);
    let sp = &mut sp;
    for (baud, hz) in [(0isize, 4_000_000i64), (1, 2_000_000), (2, 1_000_000), (3, 524_288)] {
        let t = 1000 + baud as i64 * 10_000;
        w.s.now = t;
        spi::write_cnt(sp, &mut w.s, &mut w.i, (0xC000u16 | baud as u16) as u32, 0xFFFF); // PM, IRQ on
        spi::write_data(sp, &mut w.s, &mut w.i, &mut w.inp, 0x80);
        let want = (8 * MASTER_HZ as i64 + hz - 1) / hz;
        w.s.now = t + want - 1;
        let busy_before = (spi::read_reg(sp, &mut w.s, &mut w.i, 0x1C0) & 0x80) != 0;
        let irq_before = (w.i.iff & IRQ_SPI) != 0;
        w.s.now = t + want;
        let busy_after = (spi::read_reg(sp, &mut w.s, &mut w.i, 0x1C0) & 0x80) != 0;
        check(
            busy_before && !irq_before && !busy_after && (w.i.iff & IRQ_SPI) != 0,
            &format!("baud {}: busy {} cycles, IF.23 at the end", baud, want),
            "",
        );
        w.i.iff = 0;
    }
    // the reply shows at the end, not the start
    w.s.now += 50_000;
    let _ = pm_read(sp, w, 0);
    spi::write_cnt(sp, &mut w.s, &mut w.i, 0x8802, 0xFFFF);
    spi::write_data(sp, &mut w.s, &mut w.i, &mut w.inp, 0x80);
    w.s.now += 1000;
    spi::write_cnt(sp, &mut w.s, &mut w.i, 0x8002, 0xFFFF);
    spi::write_data(sp, &mut w.s, &mut w.i, &mut w.inp, 0);
    w.s.now += 10;
    let mid = (spi::read_reg(sp, &mut w.s, &mut w.i, 0x1C0) >> 16) as u8;
    w.s.now += 1000;
    let fin = (spi::read_reg(sp, &mut w.s, &mut w.i, 0x1C0) >> 16) as u8;
    check(mid == 0 && fin == 0x0D, "SPIDATA keeps the old byte until the transfer ends", &format!("{}/{}", mid, fin));
    // 16-bit mode takes 16 bits
    let w0 = w.s.now + 10_000;
    w.s.now = w0;
    spi::write_cnt(sp, &mut w.s, &mut w.i, 0x8402, 0xFFFF);
    spi::write_data(sp, &mut w.s, &mut w.i, &mut w.inp, 0x80);
    w.s.now = w0 + 1000;
    check((spi::read_reg(sp, &mut w.s, &mut w.i, 0x1C0) & 0x80) != 0, "16-bit mode: still busy after 8 bits", "");
    w.s.now = w0 + 1073;
    check((spi::read_reg(sp, &mut w.s, &mut w.i, 0x1C0) & 0x80) == 0, "16-bit mode: done after 16 bits", "");
}

fn power_manager() {
    println!("power manager");
    let mut w = new_wires();
    let w = &mut w;
    let mut sp = new_test_spi(false);
    check(
        pm_read(&mut sp, w, 0) == 0x0D && pm_read(&mut sp, w, 4) == 0x0D && pm_read(&mut sp, w, 0x7C) == 0x0D,
        "old DS: register 0, mirrored at 4 and 7Ch",
        "",
    );
    pm_write(&mut sp, w, 0, 0xFF);
    check(pm_read(&mut sp, w, 0) == 0x7F, "old DS: bit 7 reads 0 (mute bit kept)", "");
    sp = new_test_spi(false);
    pm_write(&mut sp, w, 2, 0xFF);
    pm_write(&mut sp, w, 3, 0xFF);
    check(pm_read(&mut sp, w, 2) == 1 && pm_read(&mut sp, w, 3) == 3, "mic amp / gain keep bits 0 / 0-1", "");
    check(pm_read(&mut sp, w, 1) == 0, "battery good", "");
    sp.battery_low = true;
    pm_write(&mut sp, w, 1, 0);
    check(pm_read(&mut sp, w, 1) == 1, "battery low reads 1, register 1 read-only", "");
    pm_write(&mut sp, w, 0, 0x0C | 0x40);
    check(sp.power_off, "register 0 bit 6 shuts the DS down", "");
    // PORT: Nim gives each Spi its own fresh Input(); the power manager never
    // reads it, so the block's one Input serves both.
    let mut lite = new_test_spi(true);
    check(
        pm_read(&mut lite, w, 4) == 0x42 && pm_read(&mut lite, w, 7) == 0x42,
        "DS-Lite: register 4 = 40h + firmware backlight level, mirrored at 5-7",
        "",
    );
    check(pm_read(&mut lite, w, 8) == 0x0D, "DS-Lite: 8 mirrors 0", "");
    pm_write(&mut lite, w, 0, 0x0F);
    check(pm_read(&mut lite, w, 0) == 0x0D, "DS-Lite: no mute bit", "");
    pm_write(&mut lite, w, 4, 0x05);
    check(pm_read(&mut lite, w, 4) == 0x45, "level 1, force-max without external power", "");
    lite.ext_power = true;
    check(pm_read(&mut lite, w, 4) == 0x4F, "force-max on external power reads level 3 and bit 3", "");
    check(spi::backlight(&lite, true) && spi::backlight(&lite, false), "both backlights on", "");
}

fn touchscreen() {
    println!("touchscreen controller");
    let mut w = new_wires();
    let w = &mut w;
    let mut sp = new_test_spi(false);
    let sp = &mut sp;
    check(tsc_read(sp, w, 0x84) == 738 && tsc_read(sp, w, 0xF4) == 881, "temperatures TEMP0 / TEMP1 at 25 C", "");
    let t0 = tsc_read(sp, w, 0x84);
    let t1 = tsc_read(sp, w, 0xF4);
    let kelvin = (t1 - t0) * 8568 / 4096;
    check((295..=302).contains(&kelvin), "GBATEK's TP1-TP0 formula gives room temperature", &format!("{}", kelvin));
    check(tsc_read(sp, w, 0xA4) == 0, "battery input grounded", "");
    check(tsc_read(sp, w, 0x8C) == 738 >> 4, "8-bit conversion", "");
    check(tsc_read(sp, w, 0x90) == 0xFFF && tsc_read(sp, w, 0xD0) == 0, "released: Y FFFh, X 0", "");
    check(tsc_read(sp, w, 0xB0) == 0 && tsc_read(sp, w, 0xC0) == 0xFFF, "released: Z1 0, Z2 FFFh", "");
    w.inp.touching = true;
    w.inp.touch_x = 128;
    w.inp.touch_y = 96;
    let x = tsc_read(sp, w, 0xD0);
    let y = tsc_read(sp, w, 0x90);
    let z1 = tsc_read(sp, w, 0xB0);
    let z2 = tsc_read(sp, w, 0xC0);
    // (adc - adc1) * (scr2 - scr1) / (adc2 - adc1) + scr1, as libnds converts
    check(
        (x - 0x200) * 254 / 0xC00 + 1 == 128 && (y - 0x200) * 190 / 0x800 + 1 == 96,
        "X/Y convert back to the pixel",
        &format!("{} {}", x, y),
    );
    check(z1 > 0 && z2 > z1 && z2 < 0xFFF, "pressed: 0 < Z1 < Z2 < FFFh", &format!("{} {}", z1, z2));
    // GBATEK formula 1 recovers R_TOUCH (1000 ohm) with Rx_plate = 400
    let rt = 400.0 * x as f64 / 4096.0 * (z2 as f64 / z1 as f64 - 1.0);
    check((rt - 1000.0).abs() < 20.0, "Rtouch from X, Z1, Z2 ~ 1000 ohm", &nim_float_str(rt));
    check((input::extkeyin(&w.inp) & 0x40) == 0, "pen down in EXTKEYIN (PENIRQ enabled, mode 0)", "");
    let _ = tsc_read(sp, w, 0xD1); // power-down mode 1
    check((input::extkeyin(&w.inp) & 0x40) != 0, "power-down mode 1 disables PENIRQ", "");
    let _ = tsc_read(sp, w, 0x84);
    check((input::extkeyin(&w.inp) & 0x40) == 0, "mode 0 enables it again", "");
    check(tsc_read(sp, w, 0x60 | 0x80) == 0, "AUX in differential mode reads 0", "");
}

fn microphone() {
    println!("microphone");
    let mut w = new_wires();
    let w = &mut w;
    let mut sp = new_test_spi(false);
    let sp = &mut sp;
    check(tsc_read(sp, w, 0xE4) == 0x800, "amp off: mid-scale", "");
    pm_write(sp, w, 2, 1);
    pm_write(sp, w, 3, 3);
    check(
        tsc_read(sp, w, 0xE4) == 0x800 && tsc_read(sp, w, 0xEC) == 0x80,
        "nothing queued: silence (12-bit 800h, 8-bit 80h)",
        "",
    );
    // 1 kHz sine at 16 kHz, full scale
    let mut wave: Vec<i16> = Vec::new();
    for k in 0..16000 {
        wave.push((32767.0 * (2.0 * PI * k as f64 / 16.0).sin()).round() as i16);
    }
    w.s.now = 100_000;
    mic::push(&mut sp.mic, &mut w.s, &wave, 16000);
    let mut lo: isize = 0xFFF;
    let mut hi: isize = 0;
    let mut prev: isize = -1;
    let mut crossings = 0;
    let start = w.s.now;
    while w.s.now < start + SEC / 10 {
        // 100 ms, sampled at 32 kHz
        let v = tsc_read(sp, w, 0xE4);
        lo = lo.min(v);
        hi = hi.max(v);
        if prev >= 0 && prev < 0x800 && v >= 0x800 {
            crossings += 1;
        }
        prev = v;
        w.s.now = w.s.now.max(start) + SEC / 32000 - (w.s.now - start) % (SEC / 32000);
    }
    check(lo < 0x40 && hi > 0xFC0, "gain 160: full-scale input swings the full 12 bits", &format!("{}..{}", lo, hi));
    check((99..=101).contains(&crossings), "1 kHz played against emulated time", &format!("{}", crossings));
    pm_write(sp, w, 3, 0);
    let v = tsc_read(sp, w, 0xE4);
    check((v - 0x800).abs() <= 0x100, "gain 20: an eighth of the swing", &format!("{}", v));
    w.s.now += 2 * SEC;
    check(tsc_read(sp, w, 0xE4) == 0x800 && mic::queued(&sp.mic) == 0, "run dry: silence again", "");
}

fn status(sp: &mut Spi, w: &mut Wires) -> u8 {
    let _ = xfer(sp, w, FL, 0x05);
    xfer(sp, w, FL_LAST, 0)
}

fn flash() {
    println!("firmware flash");
    let mut w = new_wires();
    let w = &mut w;
    let mut sp = new_test_spi(false);
    let sp = &mut sp;
    let _ = xfer(sp, w, FL_LAST, 0x06); // WREN
    check(status(sp, w) == 2, "WREN sets WEL", "");
    check(!sp.firmware_dirty, "nothing written yet", "");
    for b in [0x02u8, 0x03, 0xFD, 0x00] {
        let _ = xfer(sp, w, FL, b); // PP 3FD00
    }
    let _ = xfer(sp, w, FL_LAST, 0x5A);
    check(sp.firmware_dirty, "a page program marks the image for the frontend to save", "");
    let t0 = w.s.now;
    check(status(sp, w) == 3, "page program: WIP and WEL while it runs", "");
    let mut t = w.s.now;
    while (status(sp, w) & 1) != 0 {
        t = w.s.now;
    }
    let ms = (t - t0) as f64 * 1000.0 / MASTER_HZ as f64;
    check((ms - 1.2).abs() < 0.05, "page program busy 1.2 ms", &nim_float_str(ms));
    check(status(sp, w) == 0, "WEL clears when it finishes", "");
    let _ = xfer(sp, w, FL_LAST, 0x06);
    for b in [0xDBu8, 0x03, 0xFD] {
        let _ = xfer(sp, w, FL, b);
    }
    let _ = xfer(sp, w, FL_LAST, 0x00); // PE 3FD00
    let e0 = w.s.now;
    for b in [0x03u8, 0x03, 0xFD] {
        let _ = xfer(sp, w, FL, b);
    }
    let during = xfer(sp, w, FL_LAST, 0x00);
    check(during == 0, "a read while erasing is ignored", "");
    while (status(sp, w) & 1) != 0 {}
    let ems = (w.s.now - e0) as f64 * 1000.0 / MASTER_HZ as f64;
    check((ems - 10.0).abs() < 0.1, "page erase busy 10 ms", &nim_float_str(ems));
    check(sp.firmware[0x3FD00] == 0xFF, "page erased", "");
    let _ = xfer(sp, w, FL_LAST, 0xB9); // deep power-down
    let _ = xfer(sp, w, FL, 0x9F);
    check(xfer(sp, w, FL_LAST, 0) == 0, "deep power-down: RDID ignored", "");
    let _ = xfer(sp, w, FL_LAST, 0xAB);
    let _ = xfer(sp, w, FL, 0x9F);
    check(xfer(sp, w, FL_LAST, 0) == 0x20, "released: RDID answers 20h", "");
}

// ---------------------------------------------------------------------------
// Sleep and the lid, on a whole machine (no ROM: the CPUs idle)

fn sleep_lid() {
    println!("sleep and lid");
    let mut nb = new_nds(vec![0u8; 0x200], Vec::new(), Vec::new(), Vec::new(), true, nbDirect);
    let n = &mut *nb;
    n.unmapped_log = 32; // no ROM: quiet the idle CPUs
    rtc::set_fixed_clock(&mut n.rtc, &mut n.sched, to_calendar_seconds(2024, 1, 1, 0, 0, 0));
    run_frame(n);
    n.irq7.ie = IRQ_LID;
    n.arm7.halted = true;
    n.sleeping = true;
    n.irq7.iff = 0;
    let t0 = n.sched.now;
    let f0 = n.gpu.frame_count;
    for k in 0..=9 {
        run_frame(n);
    }
    check(
        n.sleeping && n.sched.now == t0 && n.gpu.frame_count == f0,
        "asleep: the master clock and video stand still",
        "",
    );
    n.irq7.iff = 1; // a V-blank flag doesn't wake
    n.irq7.ie = n.irq7.ie | 1;
    run_frame(n);
    check(n.sleeping, "a pending non-wake IRQ doesn't end sleep", "");
    set_lid(n, true);
    check((input::extkeyin(&n.input) & 0x80) != 0, "lid closed: EXTKEYIN bit 7", "");
    run_frame(n);
    check(n.sleeping, "closing the lid doesn't wake", "");
    set_lid(n, false);
    check((n.irq7.iff & IRQ_LID) != 0, "opening raises IF.22", "");
    run_frame(n);
    check(!n.sleeping && n.sched.now > t0, "opening the lid ends sleep", "");
    // keypad wake
    n.irq7.ie = IRQ_KEY;
    n.input.keycnt7 = 0x4001; // A, IRQ on
    n.irq7.iff = 0;
    n.sleeping = true;
    n.arm7.halted = true;
    run_frame(n);
    set_button(n, nbA, true);
    run_frame(n);
    check(!n.sleeping, "a KEYCNT keypad IRQ ends sleep", "");
    set_button(n, nbA, false);
    // RTC alarm wake: the RTC's time runs on while asleep
    n.irq7.ie = IRQ_SIO;
    n.irq7.iff = 0;
    rtc::write_rcnt(&mut n.rtc, &mut n.sched, &mut n.irq7, 0x8100, 0xFFFF);
    rtc_cmd(&mut n.rtc, &mut n.sched, &mut n.irq7, wcmd(4), &[0x02u8]); // per-minute edge
    let ticks0 = rtc::now_ticks(&mut n.rtc, &mut n.sched);
    n.sleeping = true;
    n.arm7.halted = true;
    let t1 = n.sched.now;
    let mut frames = 0;
    while n.sleeping && frames < 5000 {
        run_frame(n);
        frames += 1;
    }
    let slept = (rtc::now_ticks(&mut n.rtc, &mut n.sched) - ticks0) as f64 / TICK_HZ as f64;
    check(!n.sleeping && n.sched.now >= t1, "the minute carry's SI IRQ ends sleep", "");
    check(
        slept > 1.0 && slept < 61.0 && frames > 50,
        "the RTC counted the sleep",
        &format!("{} s", nim_float_str(slept)),
    );
    // power off
    n.spi.power_off = true;
    let t2 = n.sched.now;
    run_frame(n);
    check(n.sched.now == t2, "powered off: nothing runs", "");
}

// ---------------------------------------------------------------------------
// periph_suite.nds (tests/nds/src/periph_suite, built by
// tests/nds/tools/build_periph.sh): the same checks from the ARM7's side

fn res(n: &Nds, i: isize) -> u32 {
    let a = (0x200000 + i * 4) as usize; // 0x02200000 in main RAM
    (n.main_ram[a] as u32)
        | ((n.main_ram[a + 1] as u32) << 8)
        | ((n.main_ram[a + 2] as u32) << 16)
        | ((n.main_ram[a + 3] as u32) << 24)
}

fn periph_rom() {
    println!("periph_suite ROM");
    let dir = std::env::var("DINGBAT_NDS_ROMS")
        .unwrap_or_else(|_| format!("{}/{}", std::env::var("HOME").unwrap_or_default(), ".cache/dingbat-nds/roms"));
    let path = format!("{}/{}", dir, "periph_suite.nds");
    if !Path::new(&path).is_file() {
        println!("  [SKIP] {} not built (tests/nds/tools/build_periph.sh)", path);
    } else {
        // synthesized firmware (old-DS power manager), HLE BIOS: no dumps needed
        let rom = std::fs::read(&path).unwrap();
        let mut nb = new_nds(rom, Vec::new(), Vec::new(), Vec::new(), true, nbDirect);
        let n = &mut *nb;
        rtc::set_fixed_clock(&mut n.rtc, &mut n.sched, to_calendar_seconds(2004, 1, 1, 0, 0, 0));
        let mut wave: Vec<i16> = Vec::new();
        for k in 0..32000 * 5 {
            wave.push((20000.0 * (2.0 * PI * 1000.0 * k as f64 / 32000.0).sin()).round() as i16);
        }
        push_mic(n, &wave, 32000);
        for f in 0..720 {
            if f == 50 {
                set_touch(n, 128, 96, true);
            }
            if f == 80 {
                set_touch(n, 128, 96, false);
            }
            if f == 600 {
                set_button(n, nbA, true);
            }
            if f == 604 {
                set_button(n, nbA, false);
            }
            if f == 660 {
                set_lid(n, true);
            }
            if f == 700 {
                set_lid(n, false);
            }
            run_frame(n);
        }
        let n: &Nds = n;
        check(res(n, 0) == 0x49524550u32 && res(n, 47) == 0x5344494Cu32, "every section ran", "");
        // polling overhead is ~27 bus cycles on top of the transfer
        for b in 0..=3 {
            let want = [67isize, 134, 268, 511][b as usize];
            check(
                (20..=35).contains(&(res(n, 1 + b) as isize - want)),
                &format!("SPI baud {} busy", b),
                &format!("{}", res(n, 1 + b)),
            );
        }
        check(res(n, 5) == res(n, 3) && (res(n, 6) & 0x80) == 0, "IF.23 when busy drops", "");
        check(res(n, 7) == 0x0D, "SPIDATA keeps the last reply during a transfer", "");
        check((20..=35).contains(&(res(n, 8) as isize - 2 * 268)), "16-bit mode: 16 bits", &format!("{}", res(n, 8)));
        check(
            res(n, 10) == 0x810F800Fu32 && res(n, 11) == 0x80FF80F0u32,
            "RCNT: inputs pulled up, outputs as driven",
            "",
        );
        check(
            res(n, 12) == 0x0D && res(n, 13) == 0x0D && res(n, 15) == 0x0F0D0301u32,
            "power manager registers (old DS)",
            "",
        );
        check(
            res(n, 16) == (881u32 << 16 | 738) && (res(n, 17) & 0xFFFF) == 0 && res(n, 18) == 0,
            "TSC temperatures, battery, differential channels",
            "",
        );
        check(
            res(n, 19) == 0xFFF && res(n, 20) == 0x0FFF0000u32 && res(n, 22) == 0x007F007Fu32,
            "TSC released: Y FFFh, X 0, Z1 0, Z2 FFFh, no pen",
            "",
        );
        check(res(n, 25) == 0x007F003Fu32, "pen down only while PENIRQ is enabled", "");
        check(
            (res(n, 26) as isize - 33513982).abs() < 100
                && (res(n, 27) as isize - 2094624).abs() < 100
                && res(n, 28) == 4,
            "RTC 1 Hz / 16 Hz periods, 2+8 Hz falls",
            &format!("{} {}", res(n, 26), res(n, 27)),
        );
        check(
            (res(n, 29) as isize - 2 * 33513982).abs() < 2000 && res(n, 30) == 0x0212 && res(n, 31) == 0x810F810Bu32,
            "alarm 1 two seconds after 23:59:58, INT1 flag, SI low until INT1AE clears",
            "",
        );
        check(
            res(n, 33) == 0x124020 && res(n, 34) == 2 && res(n, 36) == 3 && (res(n, 35) as isize - 40217).abs() < 200,
            "flash ID, WEL, page program 1.2 ms",
            &format!("{}", res(n, 35)),
        );
        check(
            res(n, 38) == 0 && res(n, 39) == 0x1000 && res(n, 40) == 0 && res(n, 41) == 0x400000,
            "sleep: no ARM9 frames pass; A wakes with IF.12, the lid with IF.22",
            "",
        );
        let mic = res(n, 42);
        check(
            (mic & 0xFF) < 0x38 && ((mic >> 8) & 0xFF) > 0xC8 && (mic >> 16) == 16,
            "mic: 1 kHz at 16 kHz sampling, +-78",
            &format!("0x{}", mic),
        );
    }
}

fn main() {
    rtc_freq();
    rtc_alarm();
    rtc_rcnt_adjust();
    spi_timing();
    power_manager();
    touchscreen();
    microphone();
    flash();
    sleep_lid();
    periph_rom();

    if failures.get() > 0 {
        println!("{} failure(s)", failures.get());
        std::process::exit(1);
    }
    println!("all passed");
}
