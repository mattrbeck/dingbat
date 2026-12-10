//! Port of `src/dingbat/gba/rtc.nim`: the Seiko S-3511A on the cartridge GPIO
//! port. The RTC had a `gba` back-reference, so every proc takes the machine
//! and reaches the clock as `gba.bus.gpio.rtc`.

use super::*;

/// Per-minute IRQ poll interval: one emulated second.
pub const RTC_IRQ_POLL_CYCLES: isize = 1 << 24;

/// Status with no battery-file record: 24-hour mode, interrupts off.
pub const RTC_STATUS_DEFAULT: u8 = S3511_STATUS_24H;

impl Gba {
    /// Unix seconds the clock runs from: the frozen epoch, or the host clock.
    pub fn rtc_source_seconds(&mut self) -> i64 {
        if self.bus.gpio.rtc.deterministic { self.bus.gpio.rtc.epoch } else { unix_now() }
    }

    pub fn rtc_bias_at(&mut self, source: i64) -> i64 {
        let rtc = &self.bus.gpio.rtc;
        if rtc.bias_set {
            if rtc.bias_host && !rtc.deterministic { local_zone_offset(source) } else { rtc.bias }
        } else if rtc.deterministic {
            0i64
        } else {
            local_zone_offset(source)
        }
    }

    /// The date/time the chip holds right now, as calendar seconds.
    pub fn rtc_calendar_now(&mut self) -> i64 {
        let src = self.rtc_source_seconds();
        src + self.rtc_bias_at(src)
    }

    pub fn rtc_weekday_of(&mut self, cal: i64) -> isize {
        (calendar_weekday(cal) + self.bus.gpio.rtc.wday_bias) % 7
    }

    /// Whole minutes on the RTC's own clock.
    pub fn rtc_minutes(&mut self) -> i64 {
        self.rtc_calendar_now().div_euclid(60i64)
    }

    /// etRtcSecond handler: raises the Game Pak IRQ once per minute boundary.
    pub fn rtc_irq_poll(&mut self) {
        if !self.bus.gpio.rtc.irq {
            return; // disabled since scheduling; drop the poll chain
        }
        let m = self.rtc_minutes();
        if m != self.bus.gpio.rtc.irq_minute {
            self.bus.gpio.rtc.irq_minute = m;
            self.interrupts.reg_if.set_game_pak(true);
            self.schedule_interrupt_check(0);
        }
        self.scheduler.schedule(RTC_IRQ_POLL_CYCLES, etRtcSecond);
    }

    /// Freeze the RTC's source clock to a shared unix epoch.
    pub fn enable_deterministic_rtc(&mut self, epoch: i64) {
        self.bus.gpio.rtc.deterministic = true;
        self.bus.gpio.rtc.epoch = epoch;
    }

    /// Store the R/W status bits and (re)arm the per-minute IRQ poll.
    pub fn rtc_set_status(&mut self, value: u8) {
        let was_irq = self.bus.gpio.rtc.irq;
        self.bus.gpio.rtc.status = value & S3511_STATUS_RW_BITS;
        self.bus.gpio.rtc.irq = (self.bus.gpio.rtc.status & 0x08u8) != 0;
        // PORT: always non-nil (rtc.gba, rtc.gba.scheduler)
        if self.bus.gpio.rtc.irq != was_irq && true && true {
            self.scheduler.clear(etRtcSecond);
            if self.bus.gpio.rtc.irq {
                // Enabled mid-minute: the first IRQ comes at the NEXT boundary
                self.bus.gpio.rtc.irq_minute = self.rtc_minutes();
                self.scheduler.schedule(RTC_IRQ_POLL_CYCLES, etRtcSecond);
            }
        }
    }

    /// The clock is battery-backed cart state: persist the new trailer.
    pub fn rtc_mark_battery_dirty(&mut self) {
        // PORT: always non-nil (rtc.gba, gba.storage); `storage.rtc == rtc` is
        // the flag (the only RTC there is).
        if true && true && self.storage.rtc {
            self.storage.dirty = true;
        }
    }

    /// The chip now holds `cal` with weekday counter `weekday`.
    pub fn rtc_set_clock(&mut self, cal: i64, weekday: isize) {
        let src = self.rtc_source_seconds();
        let new_bias = cal - src;
        let new_wday = ((weekday - calendar_weekday(cal)) % 7 + 7) % 7;
        let rtc = &mut self.bus.gpio.rtc;
        let changed = !rtc.bias_set || new_bias != rtc.bias || new_wday != rtc.wday_bias;
        rtc.bias = new_bias;
        rtc.bias_set = true;
        rtc.bias_host = false;
        rtc.wday_bias = new_wday;
        self.bus.gpio.rtc.irq_minute = self.rtc_minutes(); // a set is not a minute carry
        if changed {
            self.rtc_mark_battery_dirty();
        }
    }

    /// Back to the source clock: host local time (UTC when deterministic).
    pub fn rtc_follow_host(&mut self) {
        let rtc = &mut self.bus.gpio.rtc;
        let changed = rtc.bias_set || rtc.wday_bias != 0;
        rtc.bias = 0;
        rtc.bias_set = false;
        rtc.bias_host = false;
        rtc.wday_bias = 0;
        self.bus.gpio.rtc.irq_minute = self.rtc_minutes();
        if changed {
            self.rtc_mark_battery_dirty();
        }
    }
}

/// Seconds a trailer's clock may sit from the source clock's own reading at
/// its latch instant and still count as "was following the host".
pub const RTC_HOST_TRAILER_SLACK: i64 = 2i64;

impl Gba {
    /// Resume the clock from a battery-file trailer; false (RTC untouched) if
    /// the bytes are not a clock reading.
    pub fn rtc_apply_trailer(&mut self, t: &[u8]) -> bool {
        let mut clock = TrailerClock::default();
        if !parse_trailer(t, &mut clock) {
            return false;
        }
        let rtc = &mut self.bus.gpio.rtc;
        rtc.bias = clock.seconds - clock.latch;
        rtc.bias_set = true;
        rtc.wday_bias = ((clock.weekday - calendar_weekday(clock.seconds)) % 7 + 7) % 7;
        rtc.bias_host =
            rtc.wday_bias == 0 && (rtc.bias - local_zone_offset(clock.latch)).abs() <= RTC_HOST_TRAILER_SLACK;
        if clock.has_status {
            self.rtc_set_status(clock.status);
        }
        true
    }

    /// The trailer for the clock as it stands now, latched at the source clock.
    pub fn rtc_trailer_bytes(&mut self) -> [u8; 16] {
        let src = self.rtc_source_seconds();
        let cal = src + self.rtc_bias_at(src);
        let wd = self.rtc_weekday_of(cal);
        encode_trailer(cal, wd, self.bus.gpio.rtc.status, src)
    }
}

pub fn rtc_register_bytes(reg: isize) -> isize {
    match reg {
        1 => 1, // CONTROL
        2 => 7, // DATE_TIME
        3 => 3, // TIME
        _ => 0,
    }
}

// ==================== Serial interface ====================

impl RtcBuffer {
    /// RtcBuffer's `clear`.
    pub fn clear_rtc_buffer(&mut self) {
        self.size = 0;
        self.value = 0;
    }
}

impl Gba {
    /// Latch the register the read command names into the rotating register.
    pub fn rtc_load_read(&mut self) {
        let mut bytes: Vec<u8> = Vec::new();
        match self.bus.gpio.rtc.reg {
            1 => {
                // CONTROL
                bytes.push(self.bus.gpio.rtc.status);
            }
            2 => {
                // DATE_TIME
                let cal = self.rtc_calendar_now();
                let wd = self.rtc_weekday_of(cal);
                for b in datetime_registers(cal, wd, self.bus.gpio.rtc.status) {
                    bytes.push(b);
                }
            }
            3 => {
                // TIME
                let cal = self.rtc_calendar_now();
                let wd = self.rtc_weekday_of(cal);
                let r = datetime_registers(cal, wd, self.bus.gpio.rtc.status);
                for i in 4..=6 {
                    bytes.push(r[i]);
                }
            }
            _ => {
                // GBATEK: the alarm/free registers read "always FFh".
                bytes.push(0xFFu8);
            }
        }
        let rtc = &mut self.bus.gpio.rtc;
        rtc.buffer.value = 0;
        for (i, &b) in bytes.iter().enumerate() {
            rtc.buffer.value = rtc.buffer.value | ((b as u64) << (8 * i));
        }
        rtc.buffer.size = 8 * bytes.len() as isize;
        rtc.sio = true;
        // PORT: dropped when defined(rtc_trace)
    }

    pub fn rtc_written_byte(&mut self, i: isize) -> u8 {
        ((self.bus.gpio.rtc.buffer.value >> (8 * i)) & 0xFFu64) as u8
    }

    /// The force-reset and force-IRQ registers are strobed by any access. True
    /// if `reg` was one of them.
    pub fn rtc_strobe(&mut self) -> bool {
        match self.bus.gpio.rtc.reg {
            0 => {
                // RESET: status 00h; dingbat returns to the host clock
                let before = self.bus.gpio.rtc.status;
                self.rtc_set_status(0u8);
                self.rtc_follow_host();
                if before != 0 {
                    self.rtc_mark_battery_dirty();
                }
                true
            }
            6 => {
                // IRQ
                self.interrupts.reg_if.set_game_pak(true);
                self.schedule_interrupt_check(0);
                true
            }
            _ => false,
        }
    }

    pub fn rtc_commit_status(&mut self, value: u8) {
        // PORT: dropped when defined(rtc_trace)
        let before = self.bus.gpio.rtc.status;
        self.rtc_set_status(value);
        if self.bus.gpio.rtc.status != before {
            self.rtc_mark_battery_dirty();
        }
    }

    /// A DATE_TIME / TIME parameter block is complete.
    pub fn rtc_execute_write(&mut self) {
        match self.bus.gpio.rtc.reg {
            2 => {
                // DATE_TIME: year, month, day, weekday, hour, minute, second
                let mut b = [0u8; 7];
                for i in 0..=6 {
                    b[i] = self.rtc_written_byte(i as isize);
                }
                let status = self.bus.gpio.rtc.status;
                let (cal, wday) =
                    normalize_datetime(b[0], b[1], b[2], written_hour(b[4], status) as u8, b[5], b[6], b[3]);
                self.rtc_set_clock(cal, wday);
            }
            3 => {
                // TIME: hour, minute, second on the current date
                let mut b = [0u8; 3];
                for i in 0..=2 {
                    b[i] = self.rtc_written_byte(i as isize);
                }
                let now = self.rtc_calendar_now();
                let c = from_calendar_seconds(now);
                let status = self.bus.gpio.rtc.status;
                let (cal, _) = normalize_datetime(
                    bcd(c.year % 100),
                    bcd(c.month),
                    bcd(c.day),
                    written_hour(b[0], status) as u8,
                    b[1],
                    b[2],
                    0u8,
                );
                // The weekday counter is not part of a TIME write
                let wd = self.rtc_weekday_of(now);
                self.rtc_set_clock(cal, wd);
            }
            _ => {}
        }
    }

    pub fn new_rtc(&mut self) -> RTC {
        RTC {
            sck: true, // CS low: the chip sees SCK high
            sio: true,
            cs: false,
            state: rtcWaiting,
            reg: 1, // CONTROL default
            status: RTC_STATUS_DEFAULT,
            irq: false,
            ..Default::default()
        }
    }

    /// What the chip puts on SIO: its data bit while a read runs, else high.
    pub fn rtc_sio_level(&mut self) -> bool {
        let rtc = &self.bus.gpio.rtc;
        !rtc.cs || rtc.state != rtcReading || rtc.sio
    }

    /// Eight command bits are in: start the transfer they name.
    pub fn rtc_command_byte(&mut self) {
        let rtc = &mut self.bus.gpio.rtc;
        let cmd = (rtc.buffer.value & 0xFFu64) as u8;
        rtc.buffer.value = 0;
        rtc.buffer.size = 0;
        if (cmd >> 4) != 0b0110u8 {
            return; // not a command: the next eight bits are
        }
        rtc.reg = ((cmd >> 1) & 7u8) as isize;
        // PORT: dropped when defined(rtc_trace)
        if rtc.reg == 0 || rtc.reg == 6 {
            // Strobes take no parameter in either direction
            let _ = self.rtc_strobe();
            self.bus.gpio.rtc.state = rtcDone;
        } else if (cmd & 1u8) != 0 {
            rtc.state = rtcReading;
            self.rtc_load_read();
        } else {
            rtc.state = rtcWriting;
        }
    }

    pub fn rtc_rising(&mut self, level: bool) {
        let b = if level { 1u64 } else { 0u64 };
        match self.bus.gpio.rtc.state {
            rtcCommand => {
                let rtc = &mut self.bus.gpio.rtc;
                rtc.buffer.value = (rtc.buffer.value << 1) | b;
                rtc.buffer.size += 1;
                if rtc.buffer.size == 8 {
                    self.rtc_command_byte();
                }
            }
            rtcWriting => {
                if self.bus.gpio.rtc.reg == 1 {
                    // CONTROL: an 8-bit shift register, newest bit at the top
                    let rtc = &mut self.bus.gpio.rtc;
                    rtc.buffer.value = ((rtc.buffer.value >> 1) | (b << 7)) & 0xFFu64;
                    rtc.buffer.size = if rtc.buffer.size == 16 { 9 } else { rtc.buffer.size + 1 };
                    if rtc.buffer.size == 8 || rtc.buffer.size == 9 {
                        let v = rtc.buffer.value as u8;
                        self.rtc_commit_status(v);
                    }
                } else if rtc_register_bytes(self.bus.gpio.rtc.reg) > 0 {
                    let rtc = &mut self.bus.gpio.rtc;
                    rtc.buffer.value = rtc.buffer.value | (b << rtc.buffer.size);
                    rtc.buffer.size += 1;
                    if rtc.buffer.size == rtc_register_bytes(rtc.reg) * 8 {
                        self.rtc_execute_write();
                        self.bus.gpio.rtc.state = rtcDone;
                    }
                }
                // ALARM / command 5 / 7: the bits go nowhere and the command stays active
            }
            _ => {}
        }
    }

    pub fn rtc_falling(&mut self, pulled_low: bool) {
        let rtc = &mut self.bus.gpio.rtc;
        if rtc.state != rtcReading {
            return;
        }
        let top = rtc.buffer.size - 1;
        if pulled_low {
            rtc.buffer.value = rtc.buffer.value & !(1u64 << top);
        }
        let o = rtc.buffer.value & 1u64;
        rtc.sio = o != 0;
        rtc.buffer.value = (rtc.buffer.value >> 1) | (o << top);
    }

    /// `value` is the pin levels the port drives now, `prev` before this port
    /// write; an input pin is not driven and reads as low here.
    pub fn rtc_write(&mut self, value: u8, prev: u8, direction: u8) {
        let cs = bit(value, 2);
        if !cs {
            let rtc = &self.bus.gpio.rtc;
            if rtc.cs && rtc.state == rtcWriting && rtc.reg == 1 && (rtc.buffer.size == 8 || rtc.buffer.size == 16) {
                let v = rtc.buffer.value as u8;
                self.rtc_commit_status(v);
            }
            let rtc = &mut self.bus.gpio.rtc;
            rtc.cs = false;
            rtc.sck = true;
            rtc.sio = true;
            rtc.state = rtcWaiting;
            rtc.pulled_low = false;
            rtc.buffer.clear_rtc_buffer();
            return;
        }
        {
            let rtc = &mut self.bus.gpio.rtc;
            if !rtc.cs {
                rtc.cs = true;
                rtc.state = rtcCommand;
                rtc.buffer.clear_rtc_buffer();
            }
            // The CPU holding SIO low against a read; the next falling edge takes it.
            if rtc.state == rtcReading && bit(direction, 1) && !bit(value, 1) {
                rtc.pulled_low = true;
            }
        }
        let sck = bit(value, 0);
        if sck && !self.bus.gpio.rtc.sck {
            self.rtc_rising(bit(prev, 1));
        } else if self.bus.gpio.rtc.sck && !sck {
            let pl = self.bus.gpio.rtc.pulled_low;
            self.rtc_falling(pl);
            self.bus.gpio.rtc.pulled_low = false;
        }
        self.bus.gpio.rtc.sck = sck;
    }
}
