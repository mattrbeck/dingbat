//! ARM7 RTC port 0x4000138: a Seiko S-35180 bit-banged through three GPIO
//! lines (GBATEK "DS Real-Time Clock"): bit 0 data, bit 1 /SCK, bit 2 CS,
//! bits 4-6 their directions (1 = the CPU drives the line). A transfer starts
//! on CS rising; bytes go LSB first. The first byte is `0110 ccc r` (fixed
//! code 6, register, 7 = read). Software that sends MSB first (the Seiko
//! datasheet's order) numbers the registers bit-reversed; the fixed code reads
//! the same either way. Calendar arithmetic is shared with the GBA cart RTC
//! (same family; the DS hour register keeps AM/PM in bit 6). Interrupts, RCNT
//! and the clock-adjust rate: docs/nds/peripherals.md, "RTC interrupts and
//! RCNT". DSi extended commands are not modelled.

use crate::gba::rtc_calendar::*;
use crate::nds::*;

pub const TICK_HZ: i64 = 32768i64;
pub const MINUTE_TICKS: i64 = 60 * TICK_HZ;
// Minute-periodical 2 holds /INT low 7.81 ms.
pub const PULSE_TICKS: i64 = 256;
pub const STAT1_RESET: u8 = 0x01u8;
pub const STAT1_24H: u8 = 0x02u8;
pub const STAT1_RW: u8 = 0x0Eu8;
pub const STAT1_INT1: u8 = 0x10u8;
pub const STAT1_INT2: u8 = 0x20u8;
// INT flags, power-low, power-off.
pub const STAT1_READ_CLEARS: u8 = 0xF0u8;
pub const STAT2_INT2AE: u8 = 0x40u8;

pub fn cycles_to_ticks(c: i64) -> i64 {
    let m = sched::MASTER_HZ;
    (c / m) * TICK_HZ + (c % m) * TICK_HZ / m
}

pub fn host_ticks() -> i64 {
    let (s, nanosecond) = unix_now_parts();
    (s + local_zone_offset(s)) * TICK_HZ + (nanosecond as i64) * TICK_HZ / 1_000_000_000
}

impl Rtc {
    pub fn new() -> Self {
        Rtc { stat1: STAT1_24H, rcnt: 0x8000, si_high: true, next_due: i64::MAX, last_ticks: -1, ..Default::default() }
    }
}

impl Rtc {
    #[inline]
    pub fn clock_cycles(&self, sched: &NdsScheduler) -> i64 {
        sched.now + self.slept
    }

    pub fn base_ticks(&mut self, sched: &mut NdsScheduler) -> i64 {
        if self.fixed { self.fixed_start + cycles_to_ticks(self.clock_cycles(sched)) } else { host_ticks() }
    }

    /// Clock-adjust rate (datasheet "Function of Clock Correction", Tables
    /// 14/15): one step is one tick per 10 s (bit 7: 30 s). The chip corrects
    /// in jumps every 20 s (60 s); spread evenly here.
    pub fn correction(&self, elapsed: i64) -> i64 {
        let n = (self.adjust & 0x7F) as i64;
        if n == 0 {
            return 0;
        }
        let steps = if n < 64 { n } else { n - 128 };
        let per = if (self.adjust & 0x80) != 0 { 30 * TICK_HZ } else { 10 * TICK_HZ };
        elapsed * steps / per
    }

    pub fn now_ticks(&mut self, sched: &mut NdsScheduler) -> i64 {
        let b = self.base_ticks(sched);
        b + self.offset + self.correction(b - self.adj_since)
    }

    pub fn now_seconds(&mut self, sched: &mut NdsScheduler) -> i64 {
        self.now_ticks(sched) / TICK_HZ
    }

    pub fn rebase(&mut self, sched: &mut NdsScheduler) {
        let b = self.base_ticks(sched);
        self.offset += self.correction(b - self.adj_since);
        self.adj_since = b;
    }

    pub fn set_fixed_clock(&mut self, sched: &mut NdsScheduler, calendar_seconds: i64) {
        self.fixed = true;
        self.fixed_start = calendar_seconds * TICK_HZ - cycles_to_ticks(self.clock_cycles(sched));
        self.offset = 0;
        self.adj_since = self.base_ticks(sched);
        self.last_ticks = self.now_ticks(sched);
    }
}

pub fn param_bytes(cmd: isize, stat2: u8) -> isize {
    match cmd {
        0 | 4 | 3 | 7 => 1,
        2 => 7,
        6 | 5 => 3,
        // INT1: alarm while stat2 bit 2 is set (GBATEK), else frequency.
        1 if (stat2 & 0x04) != 0 => 3,
        _ => 1,
    }
}

impl Rtc {
    pub fn hour_reg(&self, h: isize) -> u8 {
        let pm = if h >= 12 { 0x40u8 } else { 0u8 };
        if (self.stat1 & STAT1_24H) != 0 { bcd(h) | pm } else { bcd(h % 12) | pm }
    }

    pub fn hour_written(&self, v: u8) -> isize {
        let h = from_bcd(v & 0x3F);
        if (self.stat1 & STAT1_24H) != 0 {
            if !(0..=23).contains(&h) { 0 } else { h }
        } else {
            let base = if !(0..=11).contains(&h) { 0 } else { h };
            if (v & 0x40) != 0 { base + 12 } else { base }
        }
    }

    // --- /INT and SI ------------------------------------------------------------

    /// Status 2 bits 0-3 = INT1FE, INT1ME, INT1AE, 32kE (datasheet Table 11).
    pub fn int1_mode(&self) -> IntMode {
        let m = self.stat2 & 0x0F;
        if (m & 8) != 0 {
            return IntMode::Hz32k;
        }
        match m & 7 {
            1 | 5 => IntMode::Freq,
            2 | 6 => IntMode::MinuteEdge,
            3 => IntMode::MinuteSteady1,
            4 => IntMode::Alarm,
            7 => IntMode::MinuteSteady2,
            _ => IntMode::None,
        }
    }

    pub fn alarm_match(&self, a: [u8; 3], t: i64) -> bool {
        let c = from_calendar_seconds(t / TICK_HZ);
        let wd = (c.weekday + self.weekday_offset + 7) % 7;
        if (a[0] & 0x80) != 0 && (a[0] & 7) as isize != wd {
            return false;
        }
        if (a[1] & 0x80) != 0 && (a[1] & 0x7F) != (self.hour_reg(c.hour) & 0x7F) {
            return false;
        }
        if (a[2] & 0x80) != 0 && (a[2] & 0x7F) != bcd(c.minute) {
            return false;
        }
        true
    }

    /// The seconds counter wrapped to 00: alarms compare, and the per-minute
    /// modes start, at minute-carry processing (datasheet).
    pub fn minute_carry(&mut self, t: i64) {
        let mode = self.int1_mode();
        if mode == IntMode::MinuteEdge || mode == IntMode::MinuteSteady1 || mode == IntMode::MinuteSteady2 {
            self.minute_started = true;
        }
        if mode == IntMode::MinuteEdge {
            self.int1_latch = true;
        }
        if mode == IntMode::Alarm && self.alarm_match(self.alarm1, t) {
            self.int1_latch = true;
            self.stat1 |= STAT1_INT1;
        }
        if (self.stat2 & STAT2_INT2AE) != 0 && self.alarm_match(self.alarm2, t) {
            self.int2_latch = true;
            self.stat1 |= STAT1_INT2;
        }
    }

    pub fn int_low(&mut self, sched: &mut NdsScheduler, t: i64) -> bool {
        let mut result = self.int2_latch;
        match self.int1_mode() {
            IntMode::None => {}
            // Each k Hz wave is low for the first half of its period, aligned to
            // the seconds counter (datasheet Figures 19/20).
            IntMode::Freq => {
                let f = t % TICK_HZ;
                let sel = self.alarm1[2] & 0x1F;
                for k in 0..5 {
                    if (sel & (1u8 << k)) != 0 {
                        let period = TICK_HZ >> k;
                        if f % period < period / 2 {
                            result = true;
                        }
                    }
                }
            }
            IntMode::MinuteEdge | IntMode::Alarm => result = result || self.int1_latch,
            IntMode::MinuteSteady1 => {
                if self.minute_started && (t / TICK_HZ) % 60 < 30 {
                    result = true;
                }
            }
            IntMode::MinuteSteady2 => {
                if self.minute_started && t % MINUTE_TICKS < PULSE_TICKS {
                    result = true;
                }
            }
            IntMode::Hz32k => {
                result = result || ((self.clock_cycles(sched) * 2 * TICK_HZ / sched::MASTER_HZ) & 1) == 0;
            }
        }
        result
    }

    #[inline]
    pub fn gp_mode(&self) -> bool {
        (self.rcnt & 0xC000) == 0x8000
    }

    /// Open-drain /INT against SI's pull-up, ANDed with the CPU's drive when
    /// RCNT makes SI an output (GBATEK: RCNT=8144h works as a pull-up).
    pub fn si_level(&self, int_low: bool) -> bool {
        let mut result = !int_low;
        if self.gp_mode() && (self.rcnt & 0x40) != 0 {
            result = result && (self.rcnt & 4) != 0;
        }
        result
    }

    /// Only a falling SI raises IF.7: turning RCNT.8 on while SI is already
    /// low is not an edge (GBATEK "DS Real-Time Clock", Interrupt).
    pub fn si_edge(&mut self, irq: &mut IrqCtl, high: bool) {
        if self.si_high && !high && self.gp_mode() && (self.rcnt & 0x100) != 0 {
            irq.raise_irq(IrqSource::Serial);
        }
        self.si_high = high;
    }

    pub fn update(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        let t = self.now_ticks(sched);
        if self.last_ticks >= 0 && t / MINUTE_TICKS > self.last_ticks / MINUTE_TICKS {
            self.minute_carry(t);
        }
        self.last_ticks = t;
        let low = self.int_low(sched, t);
        let level = self.si_level(low);
        self.si_edge(irq, level);
    }

    #[inline]
    pub fn irq_wanted(&self) -> bool {
        self.gp_mode() && (self.rcnt & 0x100) != 0
    }

    /// Ticks become master cycles at the nominal rate; the event re-reads the
    /// clock, so drift or a host clock only re-polls.
    pub fn schedule_next(&mut self, sched: &mut NdsScheduler) {
        self.next_due = i64::MAX;
        let t = self.last_ticks;
        let mut next = i64::MAX;
        let mode = self.int1_mode();
        if mode == IntMode::MinuteEdge
            || mode == IntMode::MinuteSteady1
            || mode == IntMode::MinuteSteady2
            || mode == IntMode::Alarm
            || (self.stat2 & STAT2_INT2AE) != 0
        {
            next = (t / MINUTE_TICKS + 1) * MINUTE_TICKS;
        }
        match mode {
            // Every selected wave changes on a multiple of 1/32 s.
            IntMode::Freq => {
                if (self.alarm1[2] & 0x1F) != 0 {
                    next = core::cmp::min(next, (t / 1024 + 1) * 1024);
                }
            }
            IntMode::MinuteSteady1 => next = core::cmp::min(next, (t / (30 * TICK_HZ) + 1) * 30 * TICK_HZ),
            IntMode::MinuteSteady2 => {
                if t % MINUTE_TICKS < PULSE_TICKS {
                    next = core::cmp::min(next, t - t % MINUTE_TICKS + PULSE_TICKS);
                }
            }
            IntMode::Hz32k if self.irq_wanted() => {
                next = core::cmp::min(next, t + 1);
            }
            IntMode::None | IntMode::MinuteEdge | IntMode::Alarm | IntMode::Hz32k => {}
        }
        if next == i64::MAX {
            sched.cancel(evRtc);
            return;
        }
        let cycles = ((next - t) * sched::MASTER_HZ + TICK_HZ - 1) / TICK_HZ;
        self.next_due = self.clock_cycles(sched) + core::cmp::max(cycles, 1);
        let at = self.next_due - self.slept;
        sched.schedule(at, evRtc);
    }

    pub fn on_event(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        self.update(sched, irq);
        if self.int1_mode() == IntMode::Hz32k && self.irq_wanted() {
            irq.raise_irq(IrqSource::Serial);
        }
        self.schedule_next(sched);
    }

    pub fn refresh(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        self.update(sched, irq);
        self.schedule_next(sched);
    }

    /// General-purpose mode: an input line other than SI reads its pull-up
    /// (GBATEK "SIO General-Purpose Mode"; pull-ups Assumed).
    pub fn read_rcnt(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) -> u16 {
        self.update(sched, irq);
        let mut result = self.rcnt;
        if self.gp_mode() {
            for i in 0..4 {
                if (self.rcnt & (0x10u16 << i)) == 0 {
                    let high = if i == 2 { self.si_high } else { true };
                    result = (result & !(1u16 << i)) | (if high { 1u16 << i } else { 0 });
                }
            }
        }
        result
    }

    pub fn write_rcnt(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, v: u16, mask: u16) {
        self.rcnt = (self.rcnt & !mask) | (v & mask & 0xC1FFu16);
        self.refresh(sched, irq);
    }

    // --- registers ---------------------------------------------------------------

    pub fn load_read(&mut self, sched: &mut NdsScheduler) {
        match self.command {
            0 => {
                self.buf[0] = self.stat1 & !STAT1_RESET;
                self.stat1 &= !STAT1_READ_CLEARS;
            }
            4 => self.buf[0] = self.stat2,
            2 | 6 => {
                let s = self.now_seconds(sched);
                let c = from_calendar_seconds(s);
                let wd = (c.weekday + self.weekday_offset + 7) % 7;
                let t = [
                    bcd(c.year % 100),
                    bcd(c.month),
                    bcd(c.day),
                    wd as u8,
                    self.hour_reg(c.hour),
                    bcd(c.minute),
                    bcd(c.second),
                ];
                if self.command == 2 {
                    self.buf[..7].copy_from_slice(&t);
                } else {
                    self.buf[..3].copy_from_slice(&t[4..7]);
                }
            }
            1 => {
                if self.count == 3 {
                    for i in 0..3 {
                        self.buf[i] = self.alarm1[i];
                    }
                } else {
                    // The frequency register is alarm 1's minute byte.
                    self.buf[0] = self.alarm1[2];
                }
            }
            5 => {
                for i in 0..3 {
                    self.buf[i] = self.alarm2[i];
                }
            }
            3 => self.buf[0] = self.adjust,
            _ => self.buf[0] = self.free,
        }
    }

    /// Datasheet "Register Status After Initialization": all 00h, 2000-01-01
    /// 00:00:00; status 1 keeps the bits written with the reset.
    pub fn reset_chip(&mut self, sched: &mut NdsScheduler) {
        self.stat1 = 0;
        self.stat2 = 0;
        self.alarm1 = [0u8, 0, 0];
        self.alarm2 = [0u8, 0, 0];
        self.adjust = 0;
        self.free = 0;
        self.int1_latch = false;
        self.int2_latch = false;
        self.minute_started = false;
        self.adj_since = self.base_ticks(sched);
        self.offset = CAL_2000_01_01 * TICK_HZ - self.adj_since;
        self.weekday_offset = 0;
        self.last_ticks = self.now_ticks(sched);
    }

    /// The sub-second divider restarts at the write (Assumed).
    pub fn set_datetime(&mut self, sched: &mut NdsScheduler, date: bool) {
        let secs = self.now_seconds(sched);
        let cur = from_calendar_seconds(secs);
        let mut year = cur.year;
        let mut month = cur.month;
        let mut day = cur.day;
        let mut t0: usize = 0;
        if date {
            let y = from_bcd(self.buf[0]);
            year = 2000 + core::cmp::max(y, 0);
            month = from_bcd(self.buf[1] & 0x1F).clamp(1, 12);
            day = from_bcd(self.buf[2] & 0x3F).clamp(1, days_in_month(year, month));
            t0 = 4;
        }
        let h = self.hour_written(self.buf[t0]);
        let mi = from_bcd(self.buf[t0 + 1] & 0x7F).clamp(0, 59);
        let se = from_bcd(self.buf[t0 + 2] & 0x7F).clamp(0, 59);
        let s = to_calendar_seconds(year, month, day, h, mi, se);
        self.rebase(sched);
        self.offset = s * TICK_HZ - self.adj_since;
        if date {
            self.weekday_offset = (self.buf[3] & 7) as isize - calendar_weekday(s);
        }
        self.last_ticks = self.now_ticks(sched);
    }

    pub fn store_write(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        match self.command {
            0 => {
                if (self.buf[0] & STAT1_RESET) != 0 {
                    self.reset_chip(sched);
                }
                self.stat1 = (self.stat1 & !STAT1_RW) | (self.buf[0] & STAT1_RW);
            }
            4 => {
                let old_mode = self.int1_mode();
                self.stat2 = self.buf[0];
                // Leaving alarm / edge mode is what releases the pin
                // (datasheet: "set 0 in INT1AE / INT1ME").
                if self.int1_mode() != old_mode {
                    self.int1_latch = false;
                    self.minute_started = false;
                }
                if (self.stat2 & STAT2_INT2AE) == 0 {
                    self.int2_latch = false;
                }
            }
            2 => self.set_datetime(sched, true),
            6 => self.set_datetime(sched, false),
            1 => {
                if self.count == 3 {
                    self.alarm1.copy_from_slice(&self.buf[..3]);
                } else {
                    self.alarm1[2] = self.buf[0];
                }
            }
            5 => self.alarm2.copy_from_slice(&self.buf[..3]),
            3 => {
                self.rebase(sched);
                self.adjust = self.buf[0];
            }
            _ => self.free = self.buf[0],
        }
        if self.command != 7 {
            self.refresh(sched, irq);
        }
    }

    pub fn byte_in(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, b: u8) {
        match self.state {
            rsCommand => {
                let c = b;
                if (c & 0x0F) != 0x06 {
                    self.state = rsIdle;
                    return;
                }
                self.command = ((c >> 4) & 7) as isize;
                self.count = param_bytes(self.command, self.stat2);
                self.index = 0;
                self.update(sched, irq);
                if (c & 0x80) != 0 {
                    self.state = rsRead;
                    self.load_read(sched);
                } else {
                    self.state = rsWrite;
                }
            }
            rsWrite if self.index < self.count => {
                self.buf[self.index as usize] = b;
                self.index += 1;
                if self.index == self.count {
                    self.store_write(sched, irq);
                }
            }
            rsIdle | rsWrite | rsRead => {}
        }
    }

    pub fn read_reg(&self) -> u16 {
        let mut result = self.reg;
        if (self.reg & 0x10) == 0 {
            result = (result & !1u16) | self.out_bit as u16;
        }
        result
    }

    pub fn write_reg(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, v: u16) {
        let old = self.reg;
        self.reg = v;
        let cs = (v & 4) != 0;
        let sck = (v & 2) != 0;
        let was_cs = (old & 4) != 0;
        let was_sck = (old & 2) != 0;
        if !cs {
            self.state = rsIdle;
            return;
        }
        if !was_cs {
            self.state = rsCommand;
            self.bit = 0;
            self.shift = 0;
            return;
        }
        if was_sck && !sck {
            if self.state == rsRead {
                let i = core::cmp::min(self.index, self.count - 1);
                self.out_bit = (self.buf[i as usize] >> self.bit) & 1;
            }
        } else if sck && !was_sck {
            if self.state == rsCommand || self.state == rsWrite {
                self.shift |= ((v & 1) as u8) << self.bit;
            }
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                if self.state == rsRead {
                    if self.index < self.count - 1 {
                        self.index += 1;
                    }
                } else {
                    let b = self.shift;
                    self.shift = 0;
                    self.byte_in(sched, irq, b);
                }
            }
        }
    }
}

impl Nds {
    /// Runs the RTC alone for `cycles` while the machine sleeps, until `stop`
    /// says the machine wakes.
    pub fn sleep_advance(&mut self, cycles: i64, stop: fn(&mut Nds) -> bool) {
        let stop_at = self.rtc.slept + cycles;
        while self.rtc.next_due <= self.sched.now + stop_at {
            self.rtc.slept = core::cmp::max(self.rtc.slept, self.rtc.next_due - self.sched.now);
            self.rtc.on_event(&mut self.sched, &mut self.irq7);
            if stop(self) {
                break;
            }
        }
        if !stop(self) {
            self.rtc.slept = stop_at;
        }
        if !self.rtc.fixed {
            self.rtc.update(&mut self.sched, &mut self.irq7);
        }
        if self.rtc.next_due != i64::MAX {
            let at = self.rtc.next_due - self.rtc.slept;
            self.sched.schedule(at, evRtc);
        }
    }
}
