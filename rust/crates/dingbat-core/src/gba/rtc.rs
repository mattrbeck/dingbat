//! The Seiko S-3511A on the cartridge GPIO port. Every function takes the
//! machine and reaches the clock as `gba.bus.gpio.rtc`.
//!
//! Sources: GBATEK "GBA Cart Real-Time Clock (RTC)" (register map, strobes,
//! PM on hour bit 7) and the S-3511A datasheet Rev. 1.4 (status bits, reset
//! values, validation of written data). Clock: calendar seconds = source
//! seconds (host unix clock, or the frozen `epoch` when deterministic) + bias.
//! A date/time write or a set-clock trailer moves `bias`; otherwise the RTC
//! shows host local time (UTC when deterministic: a zone would make peers
//! disagree). A set clock counts real seconds, deaf to host daylight-saving.
//! Why host time and not the chip's 2000-01-01: docs/dev/gba-rtc.md.

use super::*;

/// Per-minute IRQ poll interval: one emulated second. The chip asserts /INT at
/// second 00 of each minute; the poll compares whole minutes rather than
/// `second == 0`, so turbo or slowdown cannot step over the boundary.
pub const RTC_IRQ_POLL_CYCLES: isize = 1 << 24;

/// Status with no battery-file record: 24-hour mode, interrupts off. The chip
/// powers on at 82h (datasheet 3.1), but RTC games reset it and select 24-hour
/// mode on the POWER flag, leaving 40h.
pub const RTC_STATUS_DEFAULT: u8 = S3511_STATUS_24H;

impl Gba {
    /// Unix seconds the clock runs from: the frozen epoch, or the host clock.
    pub fn rtc_source_seconds(&self) -> i64 {
        if self.bus.gpio.rtc.deterministic { self.bus.gpio.rtc.epoch } else { unix_now() }
    }

    /// A trailer that recorded host time tracks the host zone on a live clock;
    /// deterministic sessions use the stored offset, from bytes every peer shares.
    pub fn rtc_bias_at(&self, source: i64) -> i64 {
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
    pub fn rtc_calendar_now(&self) -> i64 {
        let src = self.rtc_source_seconds();
        src + self.rtc_bias_at(src)
    }

    pub fn rtc_weekday_of(&self, cal: i64) -> isize {
        (calendar_weekday(cal) + self.bus.gpio.rtc.wday_bias) % 7
    }

    /// Whole minutes on the RTC's own clock.
    pub fn rtc_minutes(&self) -> i64 {
        self.rtc_calendar_now().div_euclid(60i64)
    }

    /// EventType::RtcSecond handler: raises the Game Pak IRQ once per minute boundary.
    /// Deterministic mode freezes the clock, so it never fires there.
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
        self.scheduler.schedule(RTC_IRQ_POLL_CYCLES, EventType::RtcSecond);
    }

    /// Freeze the RTC's source clock to a shared unix epoch; both peers must pass
    /// the same one. A set clock stays an offset from it (from shared state or .sav).
    pub fn enable_deterministic_rtc(&mut self, epoch: i64) {
        self.bus.gpio.rtc.deterministic = true;
        self.bus.gpio.rtc.epoch = epoch;
    }

    /// The clock back on the host's.
    pub fn thaw_rtc(&mut self) {
        if self.bus.gpio.rtc.deterministic {
            self.bus.gpio.rtc.deterministic = false;
            self.bus.gpio.rtc.irq_minute = self.rtc_minutes(); // a jump, not a minute carry
        }
    }

    /// A player's state into an online session's core: the state carries
    /// the solo wall clock, so the shared one goes back after. False, the
    /// core untouched, when the state is refused.
    pub fn load_session_state(&mut self, image: &[u8], epoch: i64) -> bool {
        let ok = self.load_state_bytes(image);
        if ok {
            self.enable_deterministic_rtc(epoch);
        }
        ok
    }

    /// This player's core out of an online session, to play on alone: its
    /// clock the host's again, its battery written, the cable unplugged.
    pub fn leave_session(&mut self) {
        self.thaw_rtc();
        self.write_save();
        self.set_sio_driver(crate::gba::SioDriver { kind: crate::gba::SioDriverKind::Null });
    }

    /// Store the R/W status bits and (re)arm the per-minute IRQ poll.
    pub fn rtc_set_status(&mut self, value: u8) {
        let was_irq = self.bus.gpio.rtc.irq;
        self.bus.gpio.rtc.status = value & S3511_STATUS_RW_BITS;
        self.bus.gpio.rtc.irq = (self.bus.gpio.rtc.status & 0x08u8) != 0;
        if self.bus.gpio.rtc.irq != was_irq {
            self.scheduler.clear(EventType::RtcSecond);
            if self.bus.gpio.rtc.irq {
                // Enabled mid-minute: the chip fires at second 00, so the first
                // IRQ comes at the NEXT boundary
                self.bus.gpio.rtc.irq_minute = self.rtc_minutes();
                self.scheduler.schedule(RTC_IRQ_POLL_CYCLES, EventType::RtcSecond);
            }
        }
    }

    /// The clock is battery-backed cart state: persist the new trailer.
    pub fn rtc_mark_battery_dirty(&mut self) {
        if self.storage.rtc {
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
        let Some(clock) = parse_trailer(t) else { return false };
        let rtc = &mut self.bus.gpio.rtc;
        rtc.bias = clock.seconds - clock.latch;
        rtc.bias_set = true;
        rtc.wday_bias = ((clock.weekday - calendar_weekday(clock.seconds)) % 7 + 7) % 7;
        // The zone test only steers a live host clock (rtc_bias_at): peers in
        // different zones loading the same file still agree when deterministic.
        rtc.bias_host =
            rtc.wday_bias == 0 && (rtc.bias - local_zone_offset(clock.latch)).abs() <= RTC_HOST_TRAILER_SLACK;
        if clock.has_status {
            self.rtc_set_status(clock.status);
        }
        true
    }

    /// The trailer for the clock as it stands now, latched at the source clock
    /// (the epoch when deterministic, so a replay writes identical bytes).
    /// A clock nobody set is recorded in host local time, even when an online
    /// session shows it in UTC: the file outlives the session.
    pub fn rtc_trailer_bytes(&self) -> [u8; 16] {
        let src = self.rtc_source_seconds();
        let bias = if self.bus.gpio.rtc.bias_set { self.rtc_bias_at(src) } else { local_zone_offset(src) };
        let cal = src + bias;
        let wd = self.rtc_weekday_of(cal);
        encode_trailer(cal, wd, self.bus.gpio.rtc.status, src)
    }
}

pub fn rtc_register_bytes(reg: usize) -> usize {
    match reg {
        1 => 1, // CONTROL
        2 => 7, // DATE_TIME
        3 => 3, // TIME
        _ => 0,
    }
}

// ==================== Serial interface ====================
//
// The chip's side of the GPIO pins (SCK bit 0, SIO bit 1, CS bit 2), as
// gba-rtc-test ("RTC Basic Tests") pins it down on a real S-3511A:
//   * CS high starts a command, CS low ends whatever runs; CS rising needs no
//     SCK level.
//   * While CS is low the chip sees SCK high, so CS rising with SCK high is
//     not a clock edge.
//   * A bit is taken on SCK rising from the SIO level of the port write BEFORE
//     the edge (raising SCK and changing SIO together delivers the old SIO),
//     not from a level seen at a falling edge.
//   * The command byte is MSB first; a top nibble other than 0110 drops it and
//     the next eight bits are a new command.
//   * Read data leaves LSB first on SCK falling, from a rotating register:
//     reading past the end repeats it. SIO floats high until the first falling
//     edge and whenever the chip is not reading.
//   * The CPU pulling SIO low during a read clears, at the next falling edge,
//     the bit last shifted out (in the register, not the status itself).
//   * A status write lands on the 8th bit, then on every 8k+1st (the byte is
//     the last eight bits), or when CS drops a whole number of bytes past the
//     first.
// Fields (also the save-state layout): `sck` / `cs` are the levels the chip
// sees, `sio` its own output; `buffer.value` holds the command bits, the bits
// written so far or the rotating read register, `buffer.size` the bit count
// (9..16 cycling after a status write's first byte; a read's register length).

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
                for i in 4..7 {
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
            rtc.buffer.value |= (b as u64) << (8 * i);
        }
        rtc.buffer.size = 8 * bytes.len();
        rtc.sio = true;
    }

    pub fn rtc_written_byte(&self, i: usize) -> u8 {
        ((self.bus.gpio.rtc.buffer.value >> (8 * i)) & 0xFFu64) as u8
    }

    /// The force-reset and force-IRQ registers are strobed by any access
    /// (GBATEK: "by both writing to, as well as reading from"; datasheet, of
    /// reset: "Don't care the R/W bit"). True if `reg` was one of them.
    pub fn rtc_strobe(&mut self) -> bool {
        match self.bus.gpio.rtc.reg {
            0 => {
                // RESET: status 00h (datasheet 3.3). The chip also loads
                // 2000-01-01 00:00:00; dingbat returns to the host clock so a
                // new game shows today (docs/dev/gba-rtc.md)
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
                for i in 0..7 {
                    b[i] = self.rtc_written_byte(i);
                }
                let status = self.bus.gpio.rtc.status;
                let (cal, wday) = normalize_datetime(b[0], b[1], b[2], written_hour(b[4], status), b[5], b[6], b[3]);
                self.rtc_set_clock(cal, wday);
            }
            3 => {
                // TIME: hour, minute, second on the current date
                let mut b = [0u8; 3];
                for i in 0..3 {
                    b[i] = self.rtc_written_byte(i);
                }
                let now = self.rtc_calendar_now();
                let c = from_calendar_seconds(now);
                let status = self.bus.gpio.rtc.status;
                let (cal, _) = normalize_datetime(
                    bcd(c.year % 100),
                    bcd(c.month),
                    bcd(c.day),
                    written_hour(b[0], status),
                    b[1],
                    b[2],
                    0u8,
                );
                // The weekday counter is not part of a TIME write; the date is unchanged
                let wd = self.rtc_weekday_of(now);
                self.rtc_set_clock(cal, wd);
            }
            _ => {}
        }
    }

    pub fn new_rtc(&self) -> RTC {
        RTC {
            sck: true, // CS low: the chip sees SCK high
            sio: true,
            cs: false,
            state: RtcState::Waiting,
            reg: 1, // CONTROL default
            status: RTC_STATUS_DEFAULT,
            irq: false,
            ..Default::default()
        }
    }

    /// What the chip puts on SIO: its data bit while a read runs, else high.
    pub fn rtc_sio_level(&self) -> bool {
        let rtc = &self.bus.gpio.rtc;
        !rtc.cs || rtc.state != RtcState::Reading || rtc.sio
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
        rtc.reg = ((cmd >> 1) & 7u8) as usize;
        if rtc.reg == 0 || rtc.reg == 6 {
            // Strobes take no parameter in either direction
            let _ = self.rtc_strobe();
            self.bus.gpio.rtc.state = RtcState::Done;
        } else if (cmd & 1u8) != 0 {
            rtc.state = RtcState::Reading;
            self.rtc_load_read();
        } else {
            rtc.state = RtcState::Writing;
        }
    }

    pub fn rtc_rising(&mut self, level: bool) {
        let b = if level { 1u64 } else { 0u64 };
        match self.bus.gpio.rtc.state {
            RtcState::Command => {
                let rtc = &mut self.bus.gpio.rtc;
                rtc.buffer.value = (rtc.buffer.value << 1) | b;
                rtc.buffer.size += 1;
                if rtc.buffer.size == 8 {
                    self.rtc_command_byte();
                }
            }
            RtcState::Writing => {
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
                    rtc.buffer.value |= b << rtc.buffer.size;
                    rtc.buffer.size += 1;
                    if rtc.buffer.size == rtc_register_bytes(rtc.reg) * 8 {
                        self.rtc_execute_write();
                        self.bus.gpio.rtc.state = RtcState::Done;
                    }
                }
                // ALARM / command 5 / 7: the bits go nowhere and the command stays active
            }
            RtcState::Waiting | RtcState::Reading | RtcState::Done => {}
        }
    }

    pub fn rtc_falling(&mut self, pulled_low: bool) {
        let rtc = &mut self.bus.gpio.rtc;
        if rtc.state != RtcState::Reading {
            return;
        }
        let top = rtc.buffer.size.wrapping_sub(1);
        if pulled_low {
            rtc.buffer.value &= !(1u64 << top);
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
            if rtc.cs
                && rtc.state == RtcState::Writing
                && rtc.reg == 1
                && (rtc.buffer.size == 8 || rtc.buffer.size == 16)
            {
                let v = rtc.buffer.value as u8;
                self.rtc_commit_status(v);
            }
            let rtc = &mut self.bus.gpio.rtc;
            rtc.cs = false;
            rtc.sck = true;
            rtc.sio = true;
            rtc.state = RtcState::Waiting;
            rtc.pulled_low = false;
            rtc.buffer.clear_rtc_buffer();
            return;
        }
        {
            let rtc = &mut self.bus.gpio.rtc;
            if !rtc.cs {
                rtc.cs = true;
                rtc.state = RtcState::Command;
                rtc.buffer.clear_rtc_buffer();
            }
            // The CPU holding SIO low against a read; the next falling edge takes it.
            if rtc.state == RtcState::Reading && bit(direction, 1) && !bit(value, 1) {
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
