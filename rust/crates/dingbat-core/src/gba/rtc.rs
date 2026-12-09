//! Port of `src/dingbat/gba/rtc.nim`: the Seiko S-3511A on the cartridge GPIO
//! port. The RTC had a `gba` back-reference, so every proc takes the machine
//! and reaches the clock as `gba.bus.gpio.rtc`.

use super::*;

/// Per-minute IRQ poll interval: one emulated second.
pub const RTC_IRQ_POLL_CYCLES: isize = 1 << 24;

/// Status with no battery-file record: 24-hour mode, interrupts off.
pub const RTC_STATUS_DEFAULT: u8 = S3511_STATUS_24H;

/// Unix seconds the clock runs from: the frozen epoch, or the host clock.
pub fn rtc_source_seconds(gba: &mut Gba) -> i64 {
    if gba.bus.gpio.rtc.deterministic { gba.bus.gpio.rtc.epoch } else { unix_now() }
}

pub fn rtc_bias_at(gba: &mut Gba, source: i64) -> i64 {
    let rtc = &gba.bus.gpio.rtc;
    if rtc.bias_set {
        if rtc.bias_host && !rtc.deterministic { local_zone_offset(source) } else { rtc.bias }
    } else if rtc.deterministic {
        0i64
    } else {
        local_zone_offset(source)
    }
}

/// The date/time the chip holds right now, as calendar seconds.
pub fn rtc_calendar_now(gba: &mut Gba) -> i64 {
    let src = rtc_source_seconds(gba);
    src + rtc_bias_at(gba, src)
}

pub fn rtc_weekday_of(gba: &mut Gba, cal: i64) -> isize {
    (calendar_weekday(cal) + gba.bus.gpio.rtc.wday_bias) % 7
}

/// Whole minutes on the RTC's own clock.
pub fn rtc_minutes(gba: &mut Gba) -> i64 {
    rtc_calendar_now(gba).div_euclid(60i64)
}

/// etRtcSecond handler: raises the Game Pak IRQ once per minute boundary.
pub fn rtc_irq_poll(gba: &mut Gba) {
    if !gba.bus.gpio.rtc.irq {
        return; // disabled since scheduling; drop the poll chain
    }
    let m = rtc_minutes(gba);
    if m != gba.bus.gpio.rtc.irq_minute {
        gba.bus.gpio.rtc.irq_minute = m;
        gba.interrupts.reg_if.set_game_pak(true);
        schedule_interrupt_check(gba, 0);
    }
    gba.scheduler.schedule(RTC_IRQ_POLL_CYCLES, etRtcSecond);
}

/// Freeze the RTC's source clock to a shared unix epoch.
pub fn enable_deterministic_rtc(gba: &mut Gba, epoch: i64) {
    gba.bus.gpio.rtc.deterministic = true;
    gba.bus.gpio.rtc.epoch = epoch;
}

/// Store the R/W status bits and (re)arm the per-minute IRQ poll.
pub fn rtc_set_status(gba: &mut Gba, value: u8) {
    let was_irq = gba.bus.gpio.rtc.irq;
    gba.bus.gpio.rtc.status = value & S3511_STATUS_RW_BITS;
    gba.bus.gpio.rtc.irq = (gba.bus.gpio.rtc.status & 0x08u8) != 0;
    // PORT: always non-nil (rtc.gba, rtc.gba.scheduler)
    if gba.bus.gpio.rtc.irq != was_irq && true && true {
        gba.scheduler.clear(etRtcSecond);
        if gba.bus.gpio.rtc.irq {
            // Enabled mid-minute: the first IRQ comes at the NEXT boundary
            gba.bus.gpio.rtc.irq_minute = rtc_minutes(gba);
            gba.scheduler.schedule(RTC_IRQ_POLL_CYCLES, etRtcSecond);
        }
    }
}

/// The clock is battery-backed cart state: persist the new trailer.
pub fn rtc_mark_battery_dirty(gba: &mut Gba) {
    // PORT: always non-nil (rtc.gba, gba.storage); `storage.rtc == rtc` is
    // the flag (the only RTC there is).
    if true && true && gba.storage.rtc {
        gba.storage.dirty = true;
    }
}

/// The chip now holds `cal` with weekday counter `weekday`.
pub fn rtc_set_clock(gba: &mut Gba, cal: i64, weekday: isize) {
    let src = rtc_source_seconds(gba);
    let new_bias = cal - src;
    let new_wday = ((weekday - calendar_weekday(cal)) % 7 + 7) % 7;
    let rtc = &mut gba.bus.gpio.rtc;
    let changed = !rtc.bias_set || new_bias != rtc.bias || new_wday != rtc.wday_bias;
    rtc.bias = new_bias;
    rtc.bias_set = true;
    rtc.bias_host = false;
    rtc.wday_bias = new_wday;
    gba.bus.gpio.rtc.irq_minute = rtc_minutes(gba); // a set is not a minute carry
    if changed {
        rtc_mark_battery_dirty(gba);
    }
}

/// Back to the source clock: host local time (UTC when deterministic).
pub fn rtc_follow_host(gba: &mut Gba) {
    let rtc = &mut gba.bus.gpio.rtc;
    let changed = rtc.bias_set || rtc.wday_bias != 0;
    rtc.bias = 0;
    rtc.bias_set = false;
    rtc.bias_host = false;
    rtc.wday_bias = 0;
    gba.bus.gpio.rtc.irq_minute = rtc_minutes(gba);
    if changed {
        rtc_mark_battery_dirty(gba);
    }
}

/// Seconds a trailer's clock may sit from the source clock's own reading at
/// its latch instant and still count as "was following the host".
pub const RTC_HOST_TRAILER_SLACK: i64 = 2i64;

/// Resume the clock from a battery-file trailer; false (RTC untouched) if
/// the bytes are not a clock reading.
pub fn rtc_apply_trailer(gba: &mut Gba, t: &[u8]) -> bool {
    let mut clock = TrailerClock::default();
    if !parse_trailer(t, &mut clock) {
        return false;
    }
    let rtc = &mut gba.bus.gpio.rtc;
    rtc.bias = clock.seconds - clock.latch;
    rtc.bias_set = true;
    rtc.wday_bias = ((clock.weekday - calendar_weekday(clock.seconds)) % 7 + 7) % 7;
    rtc.bias_host = rtc.wday_bias == 0
        && (rtc.bias - local_zone_offset(clock.latch)).abs() <= RTC_HOST_TRAILER_SLACK;
    if clock.has_status {
        rtc_set_status(gba, clock.status);
    }
    true
}

/// The trailer for the clock as it stands now, latched at the source clock.
pub fn rtc_trailer_bytes(gba: &mut Gba) -> [u8; 16] {
    let src = rtc_source_seconds(gba);
    let cal = src + rtc_bias_at(gba, src);
    let wd = rtc_weekday_of(gba, cal);
    encode_trailer(cal, wd, gba.bus.gpio.rtc.status, src)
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

/// RtcBuffer's `clear`.
pub fn clear_rtc_buffer(buf: &mut RtcBuffer) {
    buf.size = 0;
    buf.value = 0;
}

/// Latch the register the read command names into the rotating register.
pub fn rtc_load_read(gba: &mut Gba) {
    let mut bytes: Vec<u8> = Vec::new();
    match gba.bus.gpio.rtc.reg {
        1 => {
            // CONTROL
            bytes.push(gba.bus.gpio.rtc.status);
        }
        2 => {
            // DATE_TIME
            let cal = rtc_calendar_now(gba);
            let wd = rtc_weekday_of(gba, cal);
            for b in datetime_registers(cal, wd, gba.bus.gpio.rtc.status) {
                bytes.push(b);
            }
        }
        3 => {
            // TIME
            let cal = rtc_calendar_now(gba);
            let wd = rtc_weekday_of(gba, cal);
            let r = datetime_registers(cal, wd, gba.bus.gpio.rtc.status);
            for i in 4..=6 {
                bytes.push(r[i]);
            }
        }
        _ => {
            // GBATEK: the alarm/free registers read "always FFh".
            bytes.push(0xFFu8);
        }
    }
    let rtc = &mut gba.bus.gpio.rtc;
    rtc.buffer.value = 0;
    for (i, &b) in bytes.iter().enumerate() {
        rtc.buffer.value = rtc.buffer.value | ((b as u64) << (8 * i));
    }
    rtc.buffer.size = 8 * bytes.len() as isize;
    rtc.sio = true;
    // PORT: dropped when defined(rtc_trace)
}

pub fn rtc_written_byte(gba: &mut Gba, i: isize) -> u8 {
    ((gba.bus.gpio.rtc.buffer.value >> (8 * i)) & 0xFFu64) as u8
}

/// The force-reset and force-IRQ registers are strobed by any access. True
/// if `reg` was one of them.
pub fn rtc_strobe(gba: &mut Gba) -> bool {
    match gba.bus.gpio.rtc.reg {
        0 => {
            // RESET: status 00h; dingbat returns to the host clock
            let before = gba.bus.gpio.rtc.status;
            rtc_set_status(gba, 0u8);
            rtc_follow_host(gba);
            if before != 0 {
                rtc_mark_battery_dirty(gba);
            }
            true
        }
        6 => {
            // IRQ
            gba.interrupts.reg_if.set_game_pak(true);
            schedule_interrupt_check(gba, 0);
            true
        }
        _ => false,
    }
}

pub fn rtc_commit_status(gba: &mut Gba, value: u8) {
    // PORT: dropped when defined(rtc_trace)
    let before = gba.bus.gpio.rtc.status;
    rtc_set_status(gba, value);
    if gba.bus.gpio.rtc.status != before {
        rtc_mark_battery_dirty(gba);
    }
}

/// A DATE_TIME / TIME parameter block is complete.
pub fn rtc_execute_write(gba: &mut Gba) {
    match gba.bus.gpio.rtc.reg {
        2 => {
            // DATE_TIME: year, month, day, weekday, hour, minute, second
            let mut b = [0u8; 7];
            for i in 0..=6 {
                b[i] = rtc_written_byte(gba, i as isize);
            }
            let status = gba.bus.gpio.rtc.status;
            let (cal, wday) = normalize_datetime(
                b[0],
                b[1],
                b[2],
                written_hour(b[4], status) as u8,
                b[5],
                b[6],
                b[3],
            );
            rtc_set_clock(gba, cal, wday);
        }
        3 => {
            // TIME: hour, minute, second on the current date
            let mut b = [0u8; 3];
            for i in 0..=2 {
                b[i] = rtc_written_byte(gba, i as isize);
            }
            let now = rtc_calendar_now(gba);
            let c = from_calendar_seconds(now);
            let status = gba.bus.gpio.rtc.status;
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
            let wd = rtc_weekday_of(gba, now);
            rtc_set_clock(gba, cal, wd);
        }
        _ => {}
    }
}

pub fn new_rtc(gba: &mut Gba) -> RTC {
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
pub fn rtc_sio_level(gba: &mut Gba) -> bool {
    let rtc = &gba.bus.gpio.rtc;
    !rtc.cs || rtc.state != rtcReading || rtc.sio
}

/// Eight command bits are in: start the transfer they name.
pub fn rtc_command_byte(gba: &mut Gba) {
    let rtc = &mut gba.bus.gpio.rtc;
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
        let _ = rtc_strobe(gba);
        gba.bus.gpio.rtc.state = rtcDone;
    } else if (cmd & 1u8) != 0 {
        rtc.state = rtcReading;
        rtc_load_read(gba);
    } else {
        rtc.state = rtcWriting;
    }
}

pub fn rtc_rising(gba: &mut Gba, level: bool) {
    let b = if level { 1u64 } else { 0u64 };
    match gba.bus.gpio.rtc.state {
        rtcCommand => {
            let rtc = &mut gba.bus.gpio.rtc;
            rtc.buffer.value = (rtc.buffer.value << 1) | b;
            rtc.buffer.size += 1;
            if rtc.buffer.size == 8 {
                rtc_command_byte(gba);
            }
        }
        rtcWriting => {
            if gba.bus.gpio.rtc.reg == 1 {
                // CONTROL: an 8-bit shift register, newest bit at the top
                let rtc = &mut gba.bus.gpio.rtc;
                rtc.buffer.value = ((rtc.buffer.value >> 1) | (b << 7)) & 0xFFu64;
                rtc.buffer.size = if rtc.buffer.size == 16 { 9 } else { rtc.buffer.size + 1 };
                if rtc.buffer.size == 8 || rtc.buffer.size == 9 {
                    let v = rtc.buffer.value as u8;
                    rtc_commit_status(gba, v);
                }
            } else if rtc_register_bytes(gba.bus.gpio.rtc.reg) > 0 {
                let rtc = &mut gba.bus.gpio.rtc;
                rtc.buffer.value = rtc.buffer.value | (b << rtc.buffer.size);
                rtc.buffer.size += 1;
                if rtc.buffer.size == rtc_register_bytes(rtc.reg) * 8 {
                    rtc_execute_write(gba);
                    gba.bus.gpio.rtc.state = rtcDone;
                }
            }
            // ALARM / command 5 / 7: the bits go nowhere and the command stays active
        }
        _ => {}
    }
}

pub fn rtc_falling(gba: &mut Gba, pulled_low: bool) {
    let rtc = &mut gba.bus.gpio.rtc;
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
pub fn rtc_write(gba: &mut Gba, value: u8, prev: u8, direction: u8) {
    let cs = bit(value, 2);
    if !cs {
        let rtc = &gba.bus.gpio.rtc;
        if rtc.cs
            && rtc.state == rtcWriting
            && rtc.reg == 1
            && (rtc.buffer.size == 8 || rtc.buffer.size == 16)
        {
            let v = rtc.buffer.value as u8;
            rtc_commit_status(gba, v);
        }
        let rtc = &mut gba.bus.gpio.rtc;
        rtc.cs = false;
        rtc.sck = true;
        rtc.sio = true;
        rtc.state = rtcWaiting;
        rtc.pulled_low = false;
        clear_rtc_buffer(&mut rtc.buffer);
        return;
    }
    {
        let rtc = &mut gba.bus.gpio.rtc;
        if !rtc.cs {
            rtc.cs = true;
            rtc.state = rtcCommand;
            clear_rtc_buffer(&mut rtc.buffer);
        }
        // The CPU holding SIO low against a read; the next falling edge takes it.
        if rtc.state == rtcReading && bit(direction, 1) && !bit(value, 1) {
            rtc.pulled_low = true;
        }
    }
    let sck = bit(value, 0);
    if sck && !gba.bus.gpio.rtc.sck {
        rtc_rising(gba, bit(prev, 1));
    } else if gba.bus.gpio.rtc.sck && !sck {
        let pl = gba.bus.gpio.rtc.pulled_low;
        rtc_falling(gba, pl);
        gba.bus.gpio.rtc.pulled_low = false;
    }
    gba.bus.gpio.rtc.sck = sck;
}
