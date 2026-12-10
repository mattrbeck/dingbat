//! Port of src/dingbat/nds/io/rtc.nim.
//!
//! PORT: the `sched` and `irq` cursors are parameters (PORT_NOTES.md,
//! "Cursors"); in a machine they are n.sched and n.irq7, never nil, so
//! `r.sched == nil` is false and `r.irq != nil` true. `sleep_advance` takes
//! the machine.

use crate::gba::rtc_calendar::*;
use crate::nds::*;

pub const TICK_HZ: i64 = 32768i64;
pub const MINUTE_TICKS: i64 = 60 * TICK_HZ;
pub const PULSE_TICKS: i64 = 256;
pub const STAT1_RESET: u8 = 0x01u8;
pub const STAT1_24H: u8 = 0x02u8;
pub const STAT1_RW: u8 = 0x0Eu8;
pub const STAT1_INT1: u8 = 0x10u8;
pub const STAT1_INT2: u8 = 0x20u8;
pub const STAT1_READ_CLEARS: u8 = 0xF0u8;
pub const STAT2_INT2AE: u8 = 0x40u8;

pub fn cycles_to_ticks(c: i64) -> i64 {
    let m = sched::MASTER_HZ as i64;
    (c / m) * TICK_HZ + (c % m) * TICK_HZ / m
}

pub fn host_ticks() -> i64 {
    let (s, nanosecond) = unix_now_parts();
    (s + local_zone_offset(s)) * TICK_HZ + (nanosecond as i64) * TICK_HZ / 1_000_000_000
}

pub fn new_rtc() -> Rtc {
    Rtc { stat1: STAT1_24H, rcnt: 0x8000, si_high: true, next_due: i64::MAX, last_ticks: -1, ..Default::default() }
}

#[inline]
pub fn clock_cycles(r: &mut Rtc, sched: &mut NdsScheduler) -> i64 {
    sched.now + r.slept
}

pub fn base_ticks(r: &mut Rtc, sched: &mut NdsScheduler) -> i64 {
    if r.fixed { r.fixed_start + cycles_to_ticks(clock_cycles(r, sched)) } else { host_ticks() }
}

pub fn correction(r: &Rtc, elapsed: i64) -> i64 {
    let n = (r.adjust & 0x7F) as i64;
    if n == 0 {
        return 0;
    }
    let steps = if n < 64 { n } else { n - 128 };
    let per = if (r.adjust & 0x80) != 0 { 30 * TICK_HZ } else { 10 * TICK_HZ };
    elapsed * steps / per
}

pub fn now_ticks(r: &mut Rtc, sched: &mut NdsScheduler) -> i64 {
    let b = base_ticks(r, sched);
    b + r.offset + correction(r, b - r.adj_since)
}

pub fn now_seconds(r: &mut Rtc, sched: &mut NdsScheduler) -> i64 {
    now_ticks(r, sched) / TICK_HZ
}

pub fn rebase(r: &mut Rtc, sched: &mut NdsScheduler) {
    let b = base_ticks(r, sched);
    r.offset += correction(r, b - r.adj_since);
    r.adj_since = b;
}

pub fn set_fixed_clock(r: &mut Rtc, sched: &mut NdsScheduler, calendar_seconds: i64) {
    // PORT: `r.sched = sched` (the cursor) dropped.
    r.fixed = true;
    r.fixed_start = calendar_seconds * TICK_HZ - cycles_to_ticks(clock_cycles(r, sched));
    r.offset = 0;
    r.adj_since = base_ticks(r, sched);
    r.last_ticks = now_ticks(r, sched);
}

pub fn param_bytes(cmd: isize, stat2: u8) -> isize {
    match cmd {
        0 | 4 | 3 | 7 => 1,
        2 => 7,
        6 | 5 => 3,
        1 => {
            if (stat2 & 0x04) != 0 {
                3
            } else {
                1
            }
        }
        _ => 1,
    }
}

pub fn hour_reg(r: &Rtc, h: isize) -> u8 {
    let pm = if h >= 12 { 0x40u8 } else { 0u8 };
    if (r.stat1 & STAT1_24H) != 0 { bcd(h) | pm } else { bcd(h % 12) | pm }
}

pub fn hour_written(r: &Rtc, v: u8) -> isize {
    let h = from_bcd(v & 0x3F);
    if (r.stat1 & STAT1_24H) != 0 {
        if h < 0 || h > 23 { 0 } else { h }
    } else {
        let base = if h < 0 || h > 11 { 0 } else { h };
        if (v & 0x40) != 0 { base + 12 } else { base }
    }
}

// --- /INT and SI ------------------------------------------------------------

pub fn int1_mode(r: &Rtc) -> IntMode {
    let m = r.stat2 & 0x0F;
    if (m & 8) != 0 {
        return im32k;
    }
    match m & 7 {
        1 | 5 => imFreq,
        2 | 6 => imMinuteEdge,
        3 => imMinuteSteady1,
        4 => imAlarm,
        7 => imMinuteSteady2,
        _ => imNone,
    }
}

pub fn alarm_match(r: &Rtc, a: [u8; 3], t: i64) -> bool {
    let c = from_calendar_seconds(t / TICK_HZ);
    let wd = (c.weekday + r.weekday_offset + 7) % 7;
    if (a[0] & 0x80) != 0 && (a[0] & 7) as isize != wd {
        return false;
    }
    if (a[1] & 0x80) != 0 && (a[1] & 0x7F) != (hour_reg(r, c.hour) & 0x7F) {
        return false;
    }
    if (a[2] & 0x80) != 0 && (a[2] & 0x7F) != bcd(c.minute) {
        return false;
    }
    true
}

pub fn minute_carry(r: &mut Rtc, t: i64) {
    let mode = int1_mode(r);
    if mode == imMinuteEdge || mode == imMinuteSteady1 || mode == imMinuteSteady2 {
        r.minute_started = true;
    }
    if mode == imMinuteEdge {
        r.int1_latch = true;
    }
    if mode == imAlarm && alarm_match(r, r.alarm1, t) {
        r.int1_latch = true;
        r.stat1 = r.stat1 | STAT1_INT1;
    }
    if (r.stat2 & STAT2_INT2AE) != 0 && alarm_match(r, r.alarm2, t) {
        r.int2_latch = true;
        r.stat1 = r.stat1 | STAT1_INT2;
    }
}

pub fn int_low(r: &mut Rtc, sched: &mut NdsScheduler, t: i64) -> bool {
    let mut result = r.int2_latch;
    match int1_mode(r) {
        imNone => {}
        imFreq => {
            let f = t % TICK_HZ;
            let sel = r.alarm1[2] & 0x1F;
            for k in 0..=4 {
                if (sel & (1u8 << k)) != 0 {
                    let period = TICK_HZ >> k;
                    if f % period < period / 2 {
                        result = true;
                    }
                }
            }
        }
        imMinuteEdge | imAlarm => result = result || r.int1_latch,
        imMinuteSteady1 => {
            if r.minute_started && (t / TICK_HZ) % 60 < 30 {
                result = true;
            }
        }
        imMinuteSteady2 => {
            if r.minute_started && t % MINUTE_TICKS < PULSE_TICKS {
                result = true;
            }
        }
        im32k => {
            // PORT: `r.sched != nil` is true.
            result = result || ((clock_cycles(r, sched) * 2 * TICK_HZ / sched::MASTER_HZ as i64) & 1) == 0;
        }
    }
    result
}

#[inline]
pub fn gp_mode(r: &Rtc) -> bool {
    (r.rcnt & 0xC000) == 0x8000
}

pub fn si_level(r: &Rtc, int_low: bool) -> bool {
    let mut result = !int_low;
    if gp_mode(r) && (r.rcnt & 0x40) != 0 {
        result = result && (r.rcnt & 4) != 0;
    }
    result
}

pub fn si_edge(r: &mut Rtc, irq: &mut IrqCtl, high: bool) {
    // PORT: `r.irq != nil` is true.
    if r.si_high && !high && gp_mode(r) && (r.rcnt & 0x100) != 0 {
        irq::raise_irq(irq, irqSerial);
    }
    r.si_high = high;
}

pub fn update(r: &mut Rtc, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    let t = now_ticks(r, sched);
    if r.last_ticks >= 0 && t / MINUTE_TICKS > r.last_ticks / MINUTE_TICKS {
        minute_carry(r, t);
    }
    r.last_ticks = t;
    let low = int_low(r, sched, t);
    let level = si_level(r, low);
    si_edge(r, irq, level);
}

#[inline]
pub fn irq_wanted(r: &Rtc) -> bool {
    gp_mode(r) && (r.rcnt & 0x100) != 0
}

pub fn schedule_next(r: &mut Rtc, sched: &mut NdsScheduler) {
    r.next_due = i64::MAX;
    // PORT: `if r.sched == nil: return` (false) dropped.
    let t = r.last_ticks;
    let mut next = i64::MAX;
    let mode = int1_mode(r);
    if mode == imMinuteEdge
        || mode == imMinuteSteady1
        || mode == imMinuteSteady2
        || mode == imAlarm
        || (r.stat2 & STAT2_INT2AE) != 0
    {
        next = (t / MINUTE_TICKS + 1) * MINUTE_TICKS;
    }
    match mode {
        imFreq => {
            if (r.alarm1[2] & 0x1F) != 0 {
                next = core::cmp::min(next, (t / 1024 + 1) * 1024);
            }
        }
        imMinuteSteady1 => next = core::cmp::min(next, (t / (30 * TICK_HZ) + 1) * 30 * TICK_HZ),
        imMinuteSteady2 => {
            if t % MINUTE_TICKS < PULSE_TICKS {
                next = core::cmp::min(next, t - t % MINUTE_TICKS + PULSE_TICKS);
            }
        }
        im32k => {
            if irq_wanted(r) {
                next = core::cmp::min(next, t + 1);
            }
        }
        _ => {}
    }
    if next == i64::MAX {
        sched::cancel(sched, evRtc);
        return;
    }
    let cycles = ((next - t) * sched::MASTER_HZ as i64 + TICK_HZ - 1) / TICK_HZ;
    r.next_due = clock_cycles(r, sched) + core::cmp::max(cycles, 1);
    let at = r.next_due - r.slept;
    sched::schedule(sched, at, evRtc);
}

pub fn on_event(r: &mut Rtc, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    update(r, sched, irq);
    // PORT: `r.irq != nil` is true.
    if int1_mode(r) == im32k && irq_wanted(r) {
        irq::raise_irq(irq, irqSerial);
    }
    schedule_next(r, sched);
}

pub fn refresh(r: &mut Rtc, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    update(r, sched, irq);
    schedule_next(r, sched);
}

pub fn read_rcnt(r: &mut Rtc, sched: &mut NdsScheduler, irq: &mut IrqCtl) -> u16 {
    // PORT: `if r.sched != nil` is true.
    update(r, sched, irq);
    let mut result = r.rcnt;
    if gp_mode(r) {
        for i in 0..=3 {
            if (r.rcnt & (0x10u16 << i)) == 0 {
                let high = if i == 2 { r.si_high } else { true };
                result = (result & !(1u16 << i)) | (if high { 1u16 << i } else { 0 });
            }
        }
    }
    result
}

pub fn write_rcnt(r: &mut Rtc, sched: &mut NdsScheduler, irq: &mut IrqCtl, v: u16, mask: u16) {
    r.rcnt = (r.rcnt & !mask) | (v & mask & 0xC1FFu16);
    refresh(r, sched, irq);
}

// --- registers ---------------------------------------------------------------

pub fn load_read(r: &mut Rtc, sched: &mut NdsScheduler) {
    match r.command {
        0 => {
            r.buf[0] = r.stat1 & !STAT1_RESET;
            r.stat1 = r.stat1 & !STAT1_READ_CLEARS;
        }
        4 => r.buf[0] = r.stat2,
        2 | 6 => {
            let s = now_seconds(r, sched);
            let c = from_calendar_seconds(s);
            let wd = (c.weekday + r.weekday_offset + 7) % 7;
            let t = [
                bcd(c.year % 100),
                bcd(c.month),
                bcd(c.day),
                wd as u8,
                hour_reg(r, c.hour),
                bcd(c.minute),
                bcd(c.second),
            ];
            if r.command == 2 {
                for i in 0..=6 {
                    r.buf[i] = t[i];
                }
            } else {
                for i in 0..=2 {
                    r.buf[i] = t[4 + i];
                }
            }
        }
        1 => {
            if r.count == 3 {
                for i in 0..=2 {
                    r.buf[i] = r.alarm1[i];
                }
            } else {
                r.buf[0] = r.alarm1[2];
            }
        }
        5 => {
            for i in 0..=2 {
                r.buf[i] = r.alarm2[i];
            }
        }
        3 => r.buf[0] = r.adjust,
        _ => r.buf[0] = r.free,
    }
}

pub fn reset_chip(r: &mut Rtc, sched: &mut NdsScheduler) {
    r.stat1 = 0;
    r.stat2 = 0;
    r.alarm1 = [0u8, 0, 0];
    r.alarm2 = [0u8, 0, 0];
    r.adjust = 0;
    r.free = 0;
    r.int1_latch = false;
    r.int2_latch = false;
    r.minute_started = false;
    r.adj_since = base_ticks(r, sched);
    r.offset = CAL_2000_01_01 * TICK_HZ - r.adj_since;
    r.weekday_offset = 0;
    r.last_ticks = now_ticks(r, sched);
}

pub fn set_datetime(r: &mut Rtc, sched: &mut NdsScheduler, date: bool) {
    let secs = now_seconds(r, sched);
    let cur = from_calendar_seconds(secs);
    let mut year = cur.year;
    let mut month = cur.month;
    let mut day = cur.day;
    let mut t0: usize = 0;
    if date {
        let y = from_bcd(r.buf[0]);
        year = 2000 + core::cmp::max(y, 0);
        month = from_bcd(r.buf[1] & 0x1F).clamp(1, 12);
        day = from_bcd(r.buf[2] & 0x3F).clamp(1, days_in_month(year, month));
        t0 = 4;
    }
    let h = hour_written(r, r.buf[t0]);
    let mi = from_bcd(r.buf[t0 + 1] & 0x7F).clamp(0, 59);
    let se = from_bcd(r.buf[t0 + 2] & 0x7F).clamp(0, 59);
    let s = to_calendar_seconds(year, month, day, h, mi, se);
    rebase(r, sched);
    r.offset = s * TICK_HZ - r.adj_since;
    if date {
        r.weekday_offset = (r.buf[3] & 7) as isize - calendar_weekday(s);
    }
    r.last_ticks = now_ticks(r, sched);
}

pub fn store_write(r: &mut Rtc, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    match r.command {
        0 => {
            if (r.buf[0] & STAT1_RESET) != 0 {
                reset_chip(r, sched);
            }
            r.stat1 = (r.stat1 & !STAT1_RW) | (r.buf[0] & STAT1_RW);
        }
        4 => {
            let old_mode = int1_mode(r);
            r.stat2 = r.buf[0];
            if int1_mode(r) != old_mode {
                r.int1_latch = false;
                r.minute_started = false;
            }
            if (r.stat2 & STAT2_INT2AE) == 0 {
                r.int2_latch = false;
            }
        }
        2 => set_datetime(r, sched, true),
        6 => set_datetime(r, sched, false),
        1 => {
            if r.count == 3 {
                for i in 0..=2 {
                    r.alarm1[i] = r.buf[i];
                }
            } else {
                r.alarm1[2] = r.buf[0];
            }
        }
        5 => {
            for i in 0..=2 {
                r.alarm2[i] = r.buf[i];
            }
        }
        3 => {
            rebase(r, sched);
            r.adjust = r.buf[0];
        }
        _ => r.free = r.buf[0],
    }
    if r.command != 7 {
        refresh(r, sched, irq);
    }
}

pub fn byte_in(r: &mut Rtc, sched: &mut NdsScheduler, irq: &mut IrqCtl, b: u8) {
    match r.state {
        rsCommand => {
            let c = b;
            if (c & 0x0F) != 0x06 {
                r.state = rsIdle;
                return;
            }
            r.command = ((c >> 4) & 7) as isize;
            r.count = param_bytes(r.command, r.stat2);
            r.index = 0;
            // PORT: `if r.sched != nil` is true.
            update(r, sched, irq);
            if (c & 0x80) != 0 {
                r.state = rsRead;
                load_read(r, sched);
            } else {
                r.state = rsWrite;
            }
        }
        rsWrite => {
            if r.index < r.count {
                r.buf[r.index as usize] = b;
                r.index += 1;
                if r.index == r.count {
                    store_write(r, sched, irq);
                }
            }
        }
        _ => {}
    }
}

pub fn read_reg(r: &Rtc) -> u16 {
    let mut result = r.reg;
    if (r.reg & 0x10) == 0 {
        result = (result & !1u16) | r.out_bit as u16;
    }
    result
}

pub fn write_reg(r: &mut Rtc, sched: &mut NdsScheduler, irq: &mut IrqCtl, v: u16) {
    let old = r.reg;
    r.reg = v;
    let cs = (v & 4) != 0;
    let sck = (v & 2) != 0;
    let was_cs = (old & 4) != 0;
    let was_sck = (old & 2) != 0;
    if !cs {
        r.state = rsIdle;
        return;
    }
    if !was_cs {
        r.state = rsCommand;
        r.bit = 0;
        r.shift = 0;
        return;
    }
    if was_sck && !sck {
        if r.state == rsRead {
            let i = core::cmp::min(r.index, r.count - 1);
            r.out_bit = (r.buf[i as usize] >> r.bit) & 1;
        }
    } else if sck && !was_sck {
        if r.state == rsCommand || r.state == rsWrite {
            r.shift = r.shift | (((v & 1) as u8) << r.bit);
        }
        r.bit += 1;
        if r.bit == 8 {
            r.bit = 0;
            if r.state == rsRead {
                if r.index < r.count - 1 {
                    r.index += 1;
                }
            } else {
                let b = r.shift;
                r.shift = 0;
                byte_in(r, sched, irq, b);
            }
        }
    }
}

/// PORT: Nim `r.sleep_advance(cycles, stop)`: `r.` -> `n.rtc.`, its cursors
/// are n.sched and n.irq7, and `stop` (a closure over the machine in Nim)
/// takes the machine.
pub fn sleep_advance(n: &mut Nds, cycles: i64, stop: fn(&mut Nds) -> bool) {
    // PORT: `if r.sched == nil` (false) dropped.
    let stop_at = n.rtc.slept + cycles;
    while n.rtc.next_due <= n.sched.now + stop_at {
        n.rtc.slept = core::cmp::max(n.rtc.slept, n.rtc.next_due - n.sched.now);
        on_event(&mut n.rtc, &mut n.sched, &mut n.irq7);
        if stop(n) {
            break;
        }
    }
    if !stop(n) {
        n.rtc.slept = stop_at;
    }
    if !n.rtc.fixed {
        update(&mut n.rtc, &mut n.sched, &mut n.irq7);
    }
    if n.rtc.next_due != i64::MAX {
        let at = n.rtc.next_due - n.rtc.slept;
        sched::schedule(&mut n.sched, at, evRtc);
    }
}
