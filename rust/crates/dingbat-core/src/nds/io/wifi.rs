//! Port of src/dingbat/nds/io/wifi.nim.
//!
//! PORT: the `sched` and `irq` cursors are parameters (PORT_NOTES "Cursors"):
//! each proc takes the ones it or its callees use, in that order. The Air
//! (air.rs) reaches other machines through `Air.mail`: `post`
//! and `deliver`'s ACK push mail that the AirLink hands to the receivers
//! (`queue_rx`, `got_ack`) after the sending machine has run.
//! wifilog (`trace`, `log_last`, `log_repeat`): dropped with its `when`.

#![allow(non_upper_case_globals)]

use crate::nds::*;

// PORT: WIFI_REGS is in types.rs.

// Writable bits per register (GBATEK "DS Wifi I/O Map", r/w column);
// registers absent from the table keep every written bit.
pub const MASK_TABLE: [(isize, u16); 79] = [
    (0x004, 0x9FFFu16),
    (0x006, 0x007Fu16),
    (0x028, 0x000Fu16),
    (0x02A, 0x07FFu16),
    (0x02E, 0x0001u16),
    (0x030, 0xFF0Eu16),
    (0x034, 0x0000u16),
    (0x036, 0x0003u16),
    (0x038, 0x0007u16),
    (0x03C, 0x0002u16),
    (0x040, 0x8001u16),
    (0x044, 0x0000u16),
    (0x048, 0x0003u16),
    (0x054, 0x0000u16),
    (0x056, 0x0FFFu16),
    (0x058, 0x1FFEu16),
    (0x05A, 0x0FFFu16),
    (0x05C, 0x0FFFu16),
    (0x062, 0x1FFEu16),
    (0x064, 0x0FFFu16),
    (0x068, 0x1FFEu16),
    (0x06C, 0x0FFFu16),
    (0x074, 0x1FFEu16),
    (0x076, 0x0FFFu16),
    (0x084, 0x00FFu16),
    (0x088, 0x00FFu16),
    (0x08C, 0x03FFu16),
    (0x08E, 0x00FFu16),
    (0x098, 0x0000u16),
    (0x0B0, 0x0000u16),
    (0x0B6, 0x0000u16),
    (0x0B8, 0x0000u16),
    (0x0BC, 0x0003u16),
    (0x0D0, 0x1FFFu16),
    (0x0D4, 0x0003u16),
    (0x0D8, 0x0FFFu16),
    (0x0E0, 0x000Fu16),
    (0x0E8, 0x0001u16),
    (0x0EA, 0x0001u16),
    (0x0EC, 0x3F1Fu16),
    (0x0EE, 0x0001u16),
    (0x0F0, 0xFC00u16),
    (0x120, 0x81FFu16),
    (0x130, 0x0FFFu16),
    (0x132, 0x8FFFu16),
    (0x144, 0x00FFu16),
    (0x146, 0x00FFu16),
    (0x148, 0x00FFu16),
    (0x14A, 0x00FFu16),
    (0x150, 0xFF3Fu16),
    (0x154, 0x7A7Fu16),
    (0x15C, 0x0000u16),
    (0x15E, 0x0000u16),
    (0x160, 0x4100u16),
    (0x168, 0x800Fu16),
    (0x180, 0x0000u16),
    (0x184, 0x413Fu16),
    (0x194, 0x0007u16),
    (0x198, 0x000Fu16),
    (0x19C, 0x0000u16),
    (0x1A0, 0x0933u16),
    (0x1A2, 0x0003u16),
    (0x1A8, 0x0000u16),
    (0x1AC, 0x0000u16),
    (0x1B0, 0x00FFu16),
    (0x1B8, 0x00FFu16),
    (0x1BA, 0x00FFu16),
    (0x1C0, 0x00FFu16),
    (0x1C4, 0x0000u16),
    (0x1D0, 0xFF00u16),
    (0x1F0, 0x0003u16),
    (0x210, 0x0000u16),
    (0x214, 0x0000u16),
    (0x224, 0x0003u16),
    (0x230, 0x00FFu16),
    (0x234, 0x0EFFu16),
    (0x254, 0x0000u16),
    (0x268, 0x0000u16),
    (0x2C0, 0x0001u16),
];

pub const RESET_VALUES: [(isize, u16); 51] = [
    (0x02C, 0x0707u16),
    (0x036, 0x0001u16),
    (0x038, 0x0003u16),
    (0x03C, 0x0200u16),
    (0x050, 0x4000u16),
    (0x052, 0x4800u16),
    (0x08C, 0x0064u16),
    (0x09C, 0x0050u16),
    (0x0B0, 0x0010u16),
    (0x0BC, 0x0001u16),
    (0x0D0, 0x0401u16),
    (0x0D4, 0x0001u16),
    (0x0D8, 0x0004u16),
    (0x0DA, 0x0602u16),
    (0x0E0, 0x0008u16),
    (0x0EC, 0x3F03u16),
    (0x0EE, 0x0001u16),
    (0x0F0, 0xFC00u16),
    (0x0F2, 0xFFFFu16),
    (0x0F4, 0xFFFFu16),
    (0x0F6, 0xFFFFu16),
    (0x120, 0x0048u16),
    (0x122, 0x4840u16),
    (0x130, 0x0142u16),
    (0x132, 0x8064u16),
    (0x134, 0xFFFFu16),
    (0x142, 0x2443u16),
    (0x144, 0x0042u16),
    (0x146, 0x0016u16),
    (0x148, 0x0016u16),
    (0x14A, 0x0016u16),
    (0x14C, 0x162Cu16),
    (0x150, 0x0204u16),
    (0x154, 0x0058u16),
    (0x15C, 0x00B5u16),
    (0x160, 0x0100u16),
    (0x168, 0x800Du16),
    (0x17C, 0x0800u16),
    (0x17E, 0xC008u16),
    (0x184, 0x0018u16),
    (0x19C, 0x0004u16),
    (0x1A2, 0x0001u16),
    (0x214, 0x0009u16),
    (0x224, 0x0003u16),
    (0x230, 0x0047u16),
    (0x234, 0x0EFFu16),
    (0x254, 0xFFFFu16),
    (0x268, 0x0005u16),
    (0x278, 0x000Fu16),
    (0x290, 0xFFFFu16),
    (0x2A2, 0x7FFFu16),
];

// W_MODE_RST bit 14 resets these to their reset values (GBATEK, Control)
pub const MODE_RST14: [isize; 26] = [
    0x006, 0x008, 0x00A, 0x018, 0x01A, 0x01C, 0x020, 0x022, 0x024, 0x028, 0x02A, 0x02C, 0x02E, 0x050, 0x052, 0x084,
    0x0BC, 0x0D0, 0x0D4, 0x0E0, 0x0EC, 0x194, 0x198, 0x1A2, 0x224, 0x230,
];

// W_RXSTAT counter n (W_RXSTAT_INC_IF bit n) lives at this byte address
// (GBATEK "DS Wifi Receive Statistics")
pub const RXSTAT_BYTES: [isize; 13] =
    [0x1B0, 0x1B2, 0x1B3, 0x1B4, 0x1B5, 0x1B6, 0x1B7, 0x1B8, 0x1BA, 0x1BC, 0x1BD, 0x1BE, 0x1BF];
pub const STAT_RXBUF_FULL: isize = 3;
pub const STAT_RX_OK: isize = 6;

pub const US_PER_MS: i64 = 1024;

pub const LONG_PREAMBLE_US: i64 = 192;
pub const SHORT_PREAMBLE_US: i64 = 96;
pub const SIFS_US: i64 = 10;
pub const ACK_BYTES: isize = 14;
pub const MP_REPLY_LEAD_US: i64 = 16;
pub const MP_REPLY_GAP_US: i64 = 10;
pub const RX_RSSI: u16 = 0x30C1;

pub const MP_CMD_ACK_DA: [u8; 6] = [0x03u8, 0x09, 0xBF, 0x00, 0x00, 0x03];
pub const MP_REPLY_DA: [u8; 6] = [0x03u8, 0x09, 0xBF, 0x00, 0x00, 0x10];

/// Nim `template reg(w; o) = w.regs[o shr 1]` (read).
#[inline(always)]
pub fn reg(w: &Wifi, o: isize) -> u16 {
    w.regs[(o >> 1) as usize]
}

/// Nim `w.reg(o) = v` (the template as an lvalue).
#[inline(always)]
pub fn reg_mut(w: &mut Wifi, o: isize) -> &mut u16 {
    &mut w.regs[(o >> 1) as usize]
}

pub fn us_to_cycles(us: i64) -> i64 {
    (us * sched::MASTER_HZ as i64 + 999_999) / 1_000_000
}

pub fn cycles_to_us(c: i64) -> i64 {
    let hz = sched::MASTER_HZ as i64;
    (c / hz) * 1_000_000 + ((c % hz) * 1_000_000) / hz
}

pub fn reset_value(o: isize) -> u16 {
    for (r, v) in RESET_VALUES {
        if r == o {
            return v;
        }
    }
    0
}

pub fn new_wifi() -> Wifi {
    // PORT: the sched/irq cursors are not stored.
    let mut result = Wifi { random: 1, irq15_at: -1, tx_src: -1, reply_at: -1, ..Wifi::default() };
    for i in 0..WIFI_REGS {
        result.masks[i] = 0xFFFF;
    }
    for (o, m) in MASK_TABLE {
        result.masks[(o >> 1) as usize] = m;
    }
    for (o, v) in RESET_VALUES {
        result.regs[(o >> 1) as usize] = v;
    }
    result.bb[0x00] = 0x6D;
    result.bb[0x5D] = 0x01;
    result
}

// ---------------------------------------------------------------------------
// Wifi RAM and addresses

pub fn ram8(w: &Wifi, b: isize) -> u8 {
    let h = w.ram[((b >> 1) & 0xFFF) as usize];
    (if (b & 1) == 0 { h & 0xFF } else { h >> 8 }) as u8
}

pub fn set_ram8(w: &mut Wifi, b: isize, v: u8) {
    let i = ((b >> 1) & 0xFFF) as usize;
    w.ram[i] = if (b & 1) == 0 { (w.ram[i] & 0xFF00) | v as u16 } else { (w.ram[i] & 0x00FF) | ((v as u16) << 8) };
}

pub fn reg_mac(w: &Wifi, o: isize) -> [u8; 6] {
    let mut result = [0u8; 6];
    for i in 0..=2isize {
        let h = reg(w, o + 2 * i);
        result[(2 * i) as usize] = (h & 0xFF) as u8;
        result[(2 * i + 1) as usize] = (h >> 8) as u8;
    }
    result
}

pub fn addr_is(b: &[u8], at: isize, a: &[u8]) -> bool {
    if (b.len() as isize) < at + 6 {
        return false;
    }
    for i in 0..=5usize {
        if b[at as usize + i] != a[i] {
            return false;
        }
    }
    true
}

pub fn put_addr(b: &mut [u8], at: isize, a: &[u8]) {
    for i in 0..=5usize {
        b[at as usize + i] = a[i];
    }
}

pub fn put16(b: &mut [u8], at: isize, v: u16) {
    b[at as usize] = (v & 0xFF) as u8;
    b[at as usize + 1] = (v >> 8) as u8;
}

pub fn get16(b: &[u8], at: isize) -> u16 {
    if (b.len() as isize) < at + 2 { 0u16 } else { b[at as usize] as u16 | ((b[at as usize + 1] as u16) << 8) }
}

// ---------------------------------------------------------------------------
// Interrupts

pub fn update_irq(w: &mut Wifi, irq: &mut IrqCtl) {
    let active = (reg(w, 0x010) & reg(w, 0x012)) != 0;
    if active && !w.irq_active {
        irq::raise_irq(irq, irqWifi);
    }
    w.irq_active = active;
}

pub fn set_if(w: &mut Wifi, irq: &mut IrqCtl, bits: u16) {
    *reg_mut(w, 0x010) = reg(w, 0x010) | (bits & 0xFBFF);
    update_irq(w, irq);
}

pub fn stat_inc(w: &mut Wifi, irq: &mut IrqCtl, n: isize) {
    let a = RXSTAT_BYTES[n as usize];
    let sh = (a & 1) * 8;
    let mut v = (reg(w, a & !1) >> sh) & 0xFF;
    if v < 0xFF {
        v += 1;
    }
    *reg_mut(w, a & !1) = (reg(w, a & !1) & !(0xFFu16 << sh)) | (v << sh);
    let bit = 1u16 << n;
    *reg_mut(w, 0x1A8) = reg(w, 0x1A8) | bit;
    if (reg(w, 0x1AA) & bit) != 0 {
        set_if(w, irq, 1u16 << 2);
    }
    if v >= 0x80 {
        *reg_mut(w, 0x1AC) = reg(w, 0x1AC) | bit;
        if (reg(w, 0x1AE) & bit) != 0 {
            set_if(w, irq, 1u16 << 4);
        }
    }
}

pub fn tx_error(w: &mut Wifi, irq: &mut IrqCtl) {
    if reg(w, 0x1C0) < 0xFF {
        *reg_mut(w, 0x1C0) = reg(w, 0x1C0) + 1;
    }
    let mut bits = 1u16 << 3;
    if reg(w, 0x1C0) > 0x7F {
        bits = bits | (1u16 << 5);
    }
    set_if(w, irq, bits);
}

// ---------------------------------------------------------------------------
// Microsecond counter, the beacon timers and W_CMD_COUNT

pub fn us_now(w: &Wifi, sched: &mut NdsScheduler) -> u64 {
    if !w.us_running {
        return w.us_base;
    }
    w.us_base + (cycles_to_us(sched.now) - cycles_to_us(w.us_base_at)) as u64
}

pub fn counter_on(w: &Wifi) -> bool {
    (reg(w, 0x0E8) & 1) != 0 && (reg(w, 0x036) & 1) == 0
}

pub fn reschedule(w: &mut Wifi, sched: &mut NdsScheduler) {
    let mut at = i64::MAX;
    if w.us_running {
        at = at.min(w.next_ms);
    }
    if w.irq15_at >= 0 {
        at = at.min(w.irq15_at);
    }
    if w.tx_stage != tsIdle {
        at = at.min(w.tx_at);
    }
    if w.reply_at >= 0 {
        at = at.min(w.reply_at);
    }
    for s in w.rx.iter() {
        at = at.min(if s.started { s.end_at } else { s.start_at });
    }
    if at == i64::MAX {
        sched::cancel(sched, evWifi);
    } else {
        let now = sched.now;
        sched::schedule(sched, at.max(now), evWifi);
    }
}

pub fn latch_counter(w: &mut Wifi, sched: &mut NdsScheduler) {
    let v = us_now(w, sched);
    w.us_base = v;
    w.us_base_at = sched.now;
    w.us_running = counter_on(w);
    if w.us_running {
        // next boundary where the low 10 bits wrap
        let left = US_PER_MS - (v & 0x3FF) as i64;
        w.next_ms = sched.now + us_to_cycles(left);
    }
    reschedule(w, sched);
}

pub fn cmd_count(w: &Wifi, sched: &mut NdsScheduler) -> u16 {
    let v = reg(w, 0x118);
    if (reg(w, 0x0EE) & 1) == 0 || v == 0 {
        return v;
    }
    let steps = (cycles_to_us(sched.now) - cycles_to_us(w.cmd_count_at)) / 10;
    0i64.max(v as i64 - steps) as u16
}

pub fn latch_cmd_count(w: &mut Wifi, sched: &mut NdsScheduler) {
    *reg_mut(w, 0x118) = cmd_count(w, sched);
    w.cmd_count_at = sched.now;
}

pub fn wake_rx(w: &mut Wifi) {
    *reg_mut(w, 0x19C) = 0x0084;
    *reg_mut(w, 0x214) = 1;
}

pub fn beacon_irq(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl, forced: bool) {
    if !forced {
        *reg_mut(w, 0x11C) = reg(w, 0x08C);
    }
    if (reg(w, 0x0EA) & 1) != 0 || forced {
        *reg_mut(w, 0x134) = 0xFFFF;
        *reg_mut(w, 0x0B0) = reg(w, 0x0B0) & 0xFFF2u16;
        if reg(w, 0x088) == 0 {
            *reg_mut(w, 0x088) = reg(w, 0x08E);
        }
        *reg_mut(w, 0x088) = (reg(w, 0x088) - 1) & 0xFF;
        set_if(w, irq, 1u16 << 14);
        if (reg(w, 0x080) & 0x8000) != 0 {
            // the beacon goes out in this timeslot
            *reg_mut(w, 0x0B6) = reg(w, 0x0B6) | 0x0010;
            w.beacon_due = true;
            start_tx(w, sched);
        }
    }
}

pub fn post_beacon_irq(w: &mut Wifi, irq: &mut IrqCtl) {
    set_if(w, irq, 1u16 << 13);
    if (reg(w, 0x038) & 2) == 0 {
        // auto sleep (GBATEK "IRQ13 Notes")
        *reg_mut(w, 0x034) = 2;
        *reg_mut(w, 0x03C) = reg(w, 0x03C) | 0x0200;
        *reg_mut(w, 0x19C) = 0x0046;
        *reg_mut(w, 0x214) = 9;
    }
}

pub fn pre_beacon_irq(w: &mut Wifi, irq: &mut IrqCtl) {
    if (reg(w, 0x0EA) & 1) != 0 {
        set_if(w, irq, 1u16 << 15);
    }
    if (reg(w, 0x038) & 1) != 0 && (reg(w, 0x004) & 1) != 0 && (reg(w, 0x036) & 1) == 0 && w.tx_src < 0 {
        *reg_mut(w, 0x03C) = reg(w, 0x03C) & !0x0300u16;
        wake_rx(w);
    }
}

pub fn millisecond(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    let us = us_now(w, sched);
    if (reg(w, 0x0EA) & 1) != 0 {
        let cmp = ((reg(w, 0x0F6) as u64) << 48)
            | ((reg(w, 0x0F4) as u64) << 32)
            | ((reg(w, 0x0F2) as u64) << 16)
            | (reg(w, 0x0F0) & 0xFC00) as u64;
        if (us & !0x3FFu64) == cmp {
            beacon_irq(w, sched, irq, false);
        }
    }
    if reg(w, 0x11C) != 0 {
        *reg_mut(w, 0x11C) = reg(w, 0x11C) - 1;
        if reg(w, 0x11C) == 0 {
            if reg(w, 0x110) == 0 {
                pre_beacon_irq(w, irq);
            }
            beacon_irq(w, sched, irq, false);
        } else if reg(w, 0x11C) == 1 && reg(w, 0x110) != 0 {
            // IRQ15 comes W_PRE_BEACON microseconds before the next boundary
            let lead = (reg(w, 0x110) as i64).min(US_PER_MS);
            w.irq15_at = w.next_ms + us_to_cycles(US_PER_MS - lead);
        }
    }
    if reg(w, 0x134) != 0 {
        *reg_mut(w, 0x134) = reg(w, 0x134) - 1;
        if reg(w, 0x134) == 0 {
            post_beacon_irq(w, irq);
        }
    }
}

// ---------------------------------------------------------------------------
// The Air

pub fn new_air() -> Air {
    Air::default()
}

pub fn air_now(w: &Wifi, sched: &mut NdsScheduler) -> i64 {
    sched.now + w.air_offset
}

/// PORT: Nim's `air.stations.add w` adds the Wifi object; here its station
/// number (types.rs `Air`).
pub fn attach(w: &mut Wifi, air: Rc<RefCell<Air>>, firmware: Vec<u8>, offset: i64) {
    w.station = air.borrow().stations.len() as isize;
    w.air_offset = offset;
    w.firmware = firmware;
    air.borrow_mut().stations.push(w.station);
    w.air = Some(air);
}

pub fn queue_rx(w: &mut Wifi, sched: &mut NdsScheduler, f: Rc<AirFrame>) {
    if f.channel != 0 && w.channel != 0 && f.channel != w.channel {
        return;
    }
    let mut s = RxSlot { start_at: f.data_at - w.air_offset, end_at: f.stop - w.air_offset, started: false, f };
    if s.start_at < sched.now {
        w.air.as_ref().unwrap().borrow_mut().late += 1;
        s.start_at = sched.now;
        s.end_at = s.end_at.max(s.start_at);
    }
    w.rx.push(s);
    reschedule(w, sched);
}

/// PORT: Nim calls `queue_rx` on every other station at once; here the
/// frame goes into `air.mail` and the AirLink hands it to every station but
/// `f.sender` (types.rs `AirMail`).
pub fn post(air: &mut Air, f: Rc<AirFrame>) {
    air.frames += 1;
    air.mail.push(AirMail::amFrame(f));
}

pub fn got_ack(w: &mut Wifi, serial: isize) {
    if w.tx_frame.is_some() && w.tx_frame.as_ref().unwrap().serial == serial {
        w.tx_acked = true;
    }
}

// ---------------------------------------------------------------------------
// Transmit

pub fn loc_reg(i: isize) -> isize {
    match i {
        0 => 0x0A0,
        1 => 0x090,
        2 => 0x0A4,
        _ => 0x0A8,
    }
}

pub fn air_us(rate: u16, nbytes: isize) -> i64 {
    if rate == 0x14 { nbytes as i64 * 4 } else { nbytes as i64 * 8 }
}

pub fn preamble_us(w: &Wifi, rate: u16) -> i64 {
    if rate == 0x14 && w.short_preamble { SHORT_PREAMBLE_US } else { LONG_PREAMBLE_US }
}

/// Nim's `tuple[bytes: seq[uint8], rate: uint16]`.
pub fn frame_at(w: &Wifi, hdr: isize) -> (Vec<u8>, u16) {
    let base = hdr * 2;
    let rate = ram8(w, base + 8) as u16;
    let n = 0isize.max((w.ram[((hdr + 5) & 0xFFF) as usize] & 0x3FFF) as isize - 4);
    let mut bytes = vec![0u8; n as usize];
    for k in 0..n {
        bytes[k as usize] = ram8(w, base + 12 + k);
    }
    (bytes, rate)
}

pub fn next_seqno(w: &mut Wifi) -> u16 {
    let result = (reg(w, 0x210) & 0xFFF) << 4;
    *reg_mut(w, 0x210) = (reg(w, 0x210) + 1) & 0xFFF;
    result
}

pub fn begin_tx(
    w: &mut Wifi,
    sched: &mut NdsScheduler,
    src: isize,
    hdr: isize,
    bytes: Vec<u8>,
    rate: u16,
    kind: FrameKind,
) {
    let now = sched.now;
    let pre = preamble_us(w, rate);
    w.tx_serial += 1;
    let mut b = bytes;
    if b.len() >= 1 {
        b[0] = b[0] & 0xFC; // protocol version forced to 0 (GBATEK, IEEE Header)
    }
    let mut f = AirFrame {
        sender: w.station,
        serial: w.tx_serial,
        kind,
        channel: w.channel,
        rate,
        aid: (reg(w, 0x028) & 0xF) as isize,
        bytes: b,
        ..AirFrame::default()
    };
    f.start = now + w.air_offset;
    f.data_at = f.start + us_to_cycles(pre);
    f.stop = f.data_at + us_to_cycles(air_us(rate, f.bytes.len() as isize + 4));
    let f = Rc::new(f);
    w.tx_src = src;
    w.tx_hdr = hdr;
    w.tx_frame = Some(f.clone());
    w.tx_acked = false;
    w.tx_stage = tsPreamble;
    w.tx_at = f.data_at - w.air_offset;
    w.tx_frames += 1;
    *reg_mut(w, 0x214) = 3; // W_RF_STATUS: TX
    *reg_mut(w, 0x19C) = 0x0044; // TX.ON, RX.ON low (data phase not yet)
    if w.air.is_some() {
        post(&mut w.air.as_ref().unwrap().borrow_mut(), f);
    }
    reschedule(w, sched);
}

pub fn start_tx(w: &mut Wifi, sched: &mut NdsScheduler) {
    if w.tx_src >= 0 {
        return;
    }
    if (reg(w, 0x004) & 1) == 0 || (reg(w, 0x03C) & 0x0200) != 0 {
        return;
    }
    if w.beacon_due {
        w.beacon_due = false;
        if (reg(w, 0x080) & 0x8000) != 0 {
            let hdr = (reg(w, 0x080) & 0xFFF) as isize;
            let (mut b, rate) = frame_at(w, hdr);
            if b.len() >= 24 {
                let s = next_seqno(w);
                set_ram8(w, hdr * 2 + 12 + 22, (s & 0xFF) as u8);
                set_ram8(w, hdr * 2 + 12 + 23, (s >> 8) as u8);
                put16(&mut b, 22, s);
            }
            if b.len() >= 32 {
                // the 64-bit timestamp: the sender's W_US_COUNT, in the sent copy
                // only (GBATEK, IEEE Header 3). Assumed: as the data starts.
                let ts = us_now(w, sched) + preamble_us(w, rate) as u64;
                for k in 0..=7usize {
                    b[24 + k] = ((ts >> (8 * k)) & 0xFF) as u8;
                }
            }
            begin_tx(w, sched, 4, hdr, b, rate, fkBeacon);
            return;
        }
        *reg_mut(w, 0x0B6) = reg(w, 0x0B6) & !0x0010u16;
    }
    let req = reg(w, 0x0B0);
    for i in [3isize, 2, 1, 0] {
        let lr = loc_reg(i);
        if (req & (1u16 << i)) == 0 || (reg(w, lr) & 0x8000) == 0 {
            continue;
        }
        if i == 1 && cmd_count(w, sched) == 0 {
            continue;
        }
        let hdr = (reg(w, lr) & 0xFFF) as isize;
        let (mut b, rate) = frame_at(w, hdr);
        // sequence control from W_TX_SEQNO unless LOCn bit 13, TXHDR[04h] or
        // W_TX_HDR_CNT bit 2 say otherwise (GBATEK W_TX_SEQNO)
        if b.len() >= 24 && (reg(w, lr) & 0x2000) == 0 && ram8(w, hdr * 2 + 4) == 0 && (reg(w, 0x194) & 4) == 0 {
            let s = next_seqno(w);
            set_ram8(w, hdr * 2 + 12 + 22, (s & 0xFF) as u8);
            set_ram8(w, hdr * 2 + 12 + 23, (s >> 8) as u8);
            put16(&mut b, 22, s);
        }
        *reg_mut(w, 0x0B6) = reg(w, 0x0B6) | (1u16 << i);
        begin_tx(w, sched, i, hdr, b, rate, if i == 1 { fkCmd } else { fkLoc });
        return;
    }
}

pub fn tx_idle(w: &mut Wifi, sched: &mut NdsScheduler) {
    w.tx_src = -1;
    w.tx_stage = tsIdle;
    wake_rx(w);
    start_tx(w, sched);
}

pub fn needs_ack(f: &AirFrame) -> bool {
    f.bytes.len() >= 10 && (f.bytes[4] & 1) == 0 && ((f.bytes[0] >> 2) & 3) != 1
}

pub fn loc_done(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl, ok: bool) {
    let i = w.tx_src;
    let lr = loc_reg(i);
    let hdr = w.tx_hdr;
    if !ok {
        tx_error(w, irq);
        let left = reg(w, 0x02C) & 0xFF;
        if left > 0 {
            *reg_mut(w, 0x02C) = (reg(w, 0x02C) & 0xFF00) | (left - 1);
            set_if(w, irq, 1u16 << 1); // IRQ01 for every attempt
            let f = w.tx_frame.clone().unwrap();
            w.tx_src = -1;
            begin_tx(w, sched, i, hdr, f.bytes.clone(), f.rate, fkLoc);
            return;
        }
    }
    w.ram[(hdr & 0xFFF) as usize] = if ok { 0x0001u16 } else { 0x0003u16 };
    w.ram[((hdr + 2) & 0xFFF) as usize] = w.ram[((hdr + 2) & 0xFFF) as usize] & 0x00FFu16; // [05h] = 0
    let mut stat = 0x0001u16 | (if ok { 0u16 } else { 2u16 });
    if i == 2 {
        stat = stat | 0x1000;
    } else if i == 3 {
        stat = stat | 0x2000;
    }
    if (reg(w, lr) & 0x1000) != 0 {
        stat = stat | 0x0700;
    }
    *reg_mut(w, 0x0B8) = stat;
    *reg_mut(w, lr) = reg(w, lr) & 0x7FFF;
    *reg_mut(w, 0x0B6) = reg(w, 0x0B6) & !(1u16 << i);
    set_if(w, irq, 1u16 << 1);
    tx_idle(w, sched);
}

pub fn send_mp_ack(w: &mut Wifi, sched: &mut NdsScheduler) {
    let mac = reg_mac(w, 0x018);
    let mut b = vec![0u8; 28];
    put16(&mut b, 0, 0x0218);
    put_addr(&mut b, 4, &MP_CMD_ACK_DA);
    put_addr(&mut b, 10, &mac);
    put_addr(&mut b, 16, &mac);
    put16(&mut b, 22, (reg(w, 0x210) & 0xFFF) << 4);
    put16(&mut b, 26, w.mp_mask & !w.mp_replied);
    let rate = w.tx_frame.as_ref().unwrap().rate;
    w.tx_src = -1;
    let hdr = w.tx_hdr;
    begin_tx(w, sched, 6, hdr, b, rate, fkCmdAck);
}

pub fn tx_data_done(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    let f = w.tx_frame.clone().unwrap();
    let stat_cnt = reg(w, 0x008);
    match w.tx_src {
        0 | 2 | 3 => {
            if needs_ack(&f) {
                // the ACK would come a SIFS later at this rate (long preamble)
                w.tx_stage = tsAckWait;
                w.tx_at = sched.now + us_to_cycles(SIFS_US + LONG_PREAMBLE_US + air_us(f.rate, ACK_BYTES));
                wake_rx(w);
                reschedule(w, sched);
            } else {
                loc_done(w, sched, irq, true);
            }
        }
        1 => {
            // multiplay CMD (GBATEK "Multiplay Master" flowchart): optional IRQ01,
            // then the replies' time, slaves from the frame body's second halfword
            if (stat_cnt & 0x4000) != 0 {
                *reg_mut(w, 0x0B8) = 0x0800;
                set_if(w, irq, 1u16 << 1);
            }
            w.mp_mask = get16(&f.bytes, 26) & 0xFFFE;
            w.mp_replied = 0;
            let n = count_set_bits(w.mp_mask) as i64;
            wake_rx(w);
            *reg_mut(w, 0x214) = 5;
            w.tx_stage = tsReplies;
            w.tx_at = sched.now + us_to_cycles(MP_REPLY_LEAD_US + (MP_REPLY_GAP_US + reg(w, 0x0C4) as i64) * n);
            reschedule(w, sched);
        }
        4 => {
            w.ram[(w.tx_hdr & 0xFFF) as usize] = 0x0001;
            if (stat_cnt & 0x8000) != 0 {
                *reg_mut(w, 0x0B8) = 0x0301;
                set_if(w, irq, 1u16 << 1);
            }
            *reg_mut(w, 0x0B6) = reg(w, 0x0B6) & !0x0010u16;
            tx_idle(w, sched);
        }
        5 => {
            let r2 = reg(w, 0x098);
            if (stat_cnt & 0x1000) != 0 && (r2 & 0x8000) != 0 {
                *reg_mut(w, 0x0B8) = 0x0401;
                set_if(w, irq, 1u16 << 1);
            }
            if (r2 & 0x8000) == 0 {
                let _ = next_seqno(w);
            }
            tx_idle(w, sched);
        }
        6 => {
            // the round is over: IRQ01 (optional), CMD header status, IRQ12
            if (stat_cnt & 0x2000) != 0 {
                *reg_mut(w, 0x0B8) = 0x0B01;
                set_if(w, irq, 1u16 << 1);
            }
            let errors = w.mp_mask & !w.mp_replied;
            let hdr = w.tx_hdr;
            w.ram[(hdr & 0xFFF) as usize] = if errors == 0 { 0x0001u16 } else { 0x0005u16 };
            w.ram[((hdr + 1) & 0xFFF) as usize] = errors;
            for slave in 1..=15isize {
                if (errors & (1u16 << slave)) != 0 {
                    // W_CMD_STAT: per-slave missing-reply counters at 1D0h + slave
                    let a = 0x1D0 + slave;
                    let sh = (a & 1) * 8;
                    let v = (reg(w, a & !1) >> sh) & 0xFF;
                    if v < 0xFF {
                        *reg_mut(w, a & !1) = (reg(w, a & !1) & !(0xFFu16 << sh)) | ((v + 1) << sh);
                    }
                }
            }
            *reg_mut(w, 0x090) = reg(w, 0x090) & 0x7FFF;
            *reg_mut(w, 0x0B6) = reg(w, 0x0B6) & !0x0002u16;
            let _ = next_seqno(w);
            set_if(w, irq, 1u16 << 12);
            tx_idle(w, sched);
        }
        _ => {
            tx_idle(w, sched);
        }
    }
}

pub fn tx_step(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    match w.tx_stage {
        tsPreamble => {
            // IRQ07: the preamble is out, data starts (TX.MAIN)
            *reg_mut(w, 0x19C) = 0x0046;
            set_if(w, irq, 1u16 << 7);
            w.tx_stage = tsData;
            w.tx_at = w.tx_frame.as_ref().unwrap().stop - w.air_offset;
        }
        tsData => tx_data_done(w, sched, irq),
        tsAckWait => {
            let ok = w.tx_acked;
            loc_done(w, sched, irq, ok)
        }
        tsReplies => send_mp_ack(w, sched),
        tsIdle => {}
    }
}

pub fn send_reply(w: &mut Wifi, sched: &mut NdsScheduler) {
    w.reply_at = -1;
    if w.tx_src >= 0 {
        return;
    }
    let r2 = reg(w, 0x098);
    if (r2 & 0x8000) != 0 {
        let hdr = (r2 & 0xFFF) as isize;
        let (mut b, rate) = frame_at(w, hdr);
        if b.len() >= 24 {
            put16(&mut b, 22, (reg(w, 0x210) & 0xFFF) << 4);
        }
        begin_tx(w, sched, 5, hdr, b, rate, fkReply);
    } else {
        let mut b = vec![0u8; 24];
        put16(&mut b, 0, 0x0158);
        put_addr(&mut b, 4, &w.reply_bssid);
        put_addr(&mut b, 10, &reg_mac(w, 0x018));
        put_addr(&mut b, 16, &MP_REPLY_DA);
        put16(&mut b, 22, (reg(w, 0x210) & 0xFFF) << 4);
        begin_tx(w, sched, 5, -1, b, 0x14, fkReply);
    }
}

// ---------------------------------------------------------------------------
// Receive

pub fn rx_on(w: &Wifi) -> bool {
    (reg(w, 0x19C) & 0x80) != 0 && (reg(w, 0x030) & 0x8000) != 0
}

pub fn rx_store(w: &mut Wifi, irq: &mut IrqCtl, f: &AirFrame, flags: u16) -> bool {
    let lo = ((reg(w, 0x050) >> 1) & 0xFFF) as isize;
    let hi = ((reg(w, 0x052) >> 1) & 0xFFF) as isize;
    if hi <= lo {
        return false;
    }
    let mut wr = (reg(w, 0x054) & 0xFFF) as isize;
    let rd = (reg(w, 0x05A) & 0xFFF) as isize;
    let n = f.bytes.len() as isize;
    let total = (12 + ((n + 3) & !3)) / 2;
    let size = hi - lo;
    let used = if wr >= rd { wr - rd } else { size - (rd - wr) };
    if total >= size - used {
        stat_inc(w, irq, STAT_RXBUF_FULL);
        return false;
    }
    macro_rules! put {
        ($v:expr) => {{
            let v: u16 = $v;
            w.ram[(wr & 0xFFF) as usize] = v;
            wr += 1;
            if wr == hi {
                wr = lo;
            }
        }};
    }
    put!(flags);
    put!(0x0040); // [02h]: 0040h normal (GBATEK RXHDR)
    wr += 1; // [04h]: not written by the hardware
    if wr == hi {
        wr = lo;
    }
    put!(f.rate); // [06h]: rate in 100 kbit/s units
    put!(n as u16); // [08h]: IEEE header + body, no FCS
    put!(RX_RSSI); // [0Ah] max RSSI, [0Bh] min RSSI
    let mut k = 0isize;
    while k < n {
        let hi8 = if k + 1 < n { f.bytes[(k + 1) as usize] as u16 } else { 0u16 };
        put!(f.bytes[k as usize] as u16 | (hi8 << 8));
        k += 2;
    }
    if ((n + 1) / 2) % 2 == 1 {
        // pad to a word
        wr += 1;
        if wr == hi {
            wr = lo;
        }
    }
    *reg_mut(w, 0x054) = wr as u16;
    true
}

pub fn mp_slave_cmd(w: &mut Wifi, sched: &mut NdsScheduler, f: &AirFrame, at: i64) {
    *reg_mut(w, 0x214) = 5;
    let old2 = reg(w, 0x098);
    if (old2 & 0x8000) != 0 {
        let h = (old2 & 0xFFF) as usize;
        w.ram[h] = ((w.ram[h] & 0xFF) << 8) | 0x01; // TXHDR[1] = TXHDR[0], [0] = 01h
    }
    let r1 = reg(w, 0x094);
    *reg_mut(w, 0x098) = r1;
    *reg_mut(w, 0x094) = 0;
    if (r1 & 0x8000) != 0 {
        let h = (((r1 & 0xFFF) as isize + 2) & 0xFFF) as usize;
        w.ram[h] = 0xFFu16.min((w.ram[h] & 0xFF) + 1); // [04h] + 1, [05h] = 0
        let _ = next_seqno(w);
    }
    let b = &f.bytes;
    if b.len() < 28 {
        return;
    }
    let aid = (reg(w, 0x028) & 0xF) as isize;
    let mask = get16(b, 26);
    if (mask & (1u16 << aid)) == 0 {
        return;
    }
    let per = get16(b, 24) as i64;
    let k = count_set_bits(mask & ((1u16 << aid) - 1) & 0xFFFE) as i64;
    for i in 0..=5usize {
        w.reply_bssid[i] = b[10 + i];
    }
    w.reply_at = at + us_to_cycles(SIFS_US + k * (per + MP_REPLY_GAP_US));
    reschedule(w, sched);
}

pub fn deliver(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl, f: &AirFrame, at: i64) {
    let b = &f.bytes;
    if b.len() < 10 || !rx_on(w) {
        return;
    }
    let fc = get16(b, 0);
    let ftype = ((fc >> 2) & 3) as isize;
    let sub = ((fc >> 4) & 0xF) as isize;
    let tods = (fc & 0x0100) != 0;
    let fromds = (fc & 0x0200) != 0;
    // receiver address: own MAC, or a group address (GBATEK W_MACADDR)
    let own = addr_is(b, 4, &reg_mac(w, 0x018));
    let group = (b[4] & 1) != 0;
    if !own && !group {
        return;
    }
    if own && f.kind == fkReply && w.tx_src == 1 && w.tx_stage == tsReplies {
        w.mp_replied = w.mp_replied | ((1u16 << f.aid) & w.mp_mask);
    }
    // RXHDR[00h] frame type (GBATEK "Hardware RX Header")
    let t: u16;
    match ftype {
        0 => t = if sub == 8 { 1 } else { 0 },
        1 => {
            if sub != 0xA {
                return; // only PS-poll is stored; ACKs and the like are not
            }
            t = 5;
        }
        2 => match fc & 0x03FC {
            0x0228 => t = 0xC, // CMD
            0x0218 => t = 0xD, // CMD ACK
            0x0118 => t = 0xE, // REPLY
            0x0158 => t = 0xF, // empty REPLY
            _ => t = if b.len() <= 24 { 0xF } else { 8 },
        },
        _ => return,
    }
    // BSSID by the DS bits: none set addr3, FromDS addr2, ToDS addr1
    let bss_at: isize = if ftype == 1 {
        4
    } else if !tods && !fromds {
        16
    } else if fromds && !tods {
        10
    } else if tods && !fromds {
        4
    } else {
        -1
    };
    let bss_match = bss_at >= 0 && addr_is(b, bss_at, &reg_mac(w, 0x020));
    let filt = reg(w, 0x0D0);
    if group && !bss_match {
        // another BSS's broadcast: W_RXFILTER bit 0 (GBATEK), or the per-type
        // bits 9/10 (management) and 11 (control/data) of dswifi's registers.h
        let typebit = if ftype == 0 { if sub == 8 { 0u16 } else { 0x0600u16 } } else { 0x0800u16 };
        if (filt & (1u16 | typebit)) == 0 {
            return;
        }
    }
    if t == 0xD && (filt & 0x0080) == 0 {
        return;
    }
    if t == 0xF && (filt & 0x0100) == 0 {
        return;
    }
    if ftype == 2 {
        // W_RXFILTER2: drop data frames by their DS direction (dswifi registers.h)
        let bit = if tods && fromds {
            8u16
        } else if fromds {
            4u16
        } else if tods {
            2u16
        } else {
            1u16
        };
        if (reg(w, 0x0E0) & bit) != 0 {
            return;
        }
    }
    if t == 0xC && (reg(w, 0x028) & 0xF) != 0 {
        mp_slave_cmd(w, sched, f, at);
    }
    let mut flags = t | 0x0010;
    if bss_match {
        flags = flags | 0x8000;
    }
    if (get16(b, 22) & 0xF) != 0 || (fc & 0x0400) != 0 {
        flags = flags | 0x0200;
    }
    if (fc & 0x0400) != 0 {
        flags = flags | 0x0100;
    }
    if !rx_store(w, irq, f, flags) {
        return;
    }
    w.rx_frames += 1;
    stat_inc(w, irq, STAT_RX_OK);
    *reg_mut(w, 0x1C4) = (reg(w, 0x1C4) & 0xFF00) | 0xFFu16.min((reg(w, 0x1C4) & 0xFF) + 1);
    if (reg(w, 0x220) & 0x20) == 0 {
        // the hardware's log at 5F6Eh..5F77h (GBATEK, Wifi RAM)
        w.ram[0xFB7] = 0x0F01;
        for i in 0..=2isize {
            w.ram[(0xFB8 + i) as usize] = get16(b, 10 + 2 * i);
        }
        w.ram[0xFBB] = get16(b, 22);
    }
    set_if(w, irq, 1u16 << 0);
    if own
        && ftype != 1
        && ![0xCu16, 0xD, 0xE, 0xF].contains(&t)
        && w.air.is_some()
        && f.sender < w.air.as_ref().unwrap().borrow().stations.len() as isize
    {
        // the hardware ACKs a station frame by itself
        // PORT: Nim calls `got_ack` on the sender's Wifi at once; here mail
        // for the AirLink (types.rs `AirMail`).
        w.air.as_ref().unwrap().borrow_mut().mail.push(AirMail::amAck { station: f.sender, serial: f.serial });
    }
}

// ---------------------------------------------------------------------------
// Events

pub fn on_event(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    let now = sched.now;
    let mut i = 0usize;
    while i < w.rx.len() {
        if !w.rx[i].started && w.rx[i].start_at <= now {
            w.rx[i].started = true;
            if rx_on(w) {
                set_if(w, irq, 1u16 << 6); // IRQ06: receive starts
            }
        }
        if w.rx[i].started && w.rx[i].end_at <= now {
            let s = w.rx.remove(i);
            deliver(w, sched, irq, &s.f, s.end_at);
        } else {
            i += 1;
        }
    }
    if w.reply_at >= 0 && w.reply_at <= now {
        send_reply(w, sched);
    }
    if w.tx_stage != tsIdle && w.tx_at <= now {
        tx_step(w, sched, irq);
    }
    if w.irq15_at >= 0 && w.irq15_at <= now {
        w.irq15_at = -1;
        pre_beacon_irq(w, irq);
    }
    while w.us_running && w.next_ms <= now {
        millisecond(w, sched, irq);
        w.next_ms += us_to_cycles(US_PER_MS);
    }
    reschedule(w, sched);
}

// ---------------------------------------------------------------------------
// Serial chips

pub fn fw24(fw: &[u8], o: isize) -> u32 {
    let o = o as usize;
    fw[o] as u32 | ((fw[o + 1] as u32) << 8) | ((fw[o + 2] as u32) << 16)
}

pub fn note_rf_write(w: &mut Wifi, index: isize, data: u32) {
    if w.firmware.len() < 0x200 || w.firmware[0x40] == 3 {
        return;
    }
    for ch in 1..=14isize {
        let e = fw24(&w.firmware, 0xF2 + (ch - 1) * 6);
        if e != 0 && e != 0xFFFFFF && (e >> 18) as isize == index && (e & 0x3FFFF) == data {
            w.channel = ch;
            return;
        }
    }
}

pub fn bb_writable(i: isize) -> bool {
    (0x01..=0x0C).contains(&i)
        || (0x13..=0x15).contains(&i)
        || (0x1B..=0x26).contains(&i)
        || (0x28..=0x4C).contains(&i)
        || (0x4E..=0x5C).contains(&i)
        || (0x62..=0x63).contains(&i)
        || i == 0x65
        || (0x67..=0x68).contains(&i)
}

pub fn bb_transfer(w: &mut Wifi, cnt: u16) {
    let i = (cnt & 0xFF) as isize;
    match cnt >> 12 {
        5 => {
            if bb_writable(i) {
                w.bb[i as usize] = reg(w, 0x15A) as u8;
            }
        }
        6 => *reg_mut(w, 0x15C) = w.bb[i as usize] as u16,
        _ => {}
    }
}

pub fn rf_transfer(w: &mut Wifi) {
    let d2 = reg(w, 0x17C);
    let d1 = reg(w, 0x17E);
    if (reg(w, 0x184) & 0x100) != 0 {
        // type 3: command in DATA2 bits 0-3, index/data in DATA1
        let i = ((d1 >> 8) & 0x3F) as usize;
        match d2 & 0xF {
            5 => w.rf[i] = (d1 & 0xFF) as u32,
            6 => *reg_mut(w, 0x17E) = (d1 & 0xFF00) | (w.rf[i] & 0xFF) as u16,
            _ => {}
        }
    } else {
        let i = ((d2 >> 2) & 0x1F) as isize;
        if (d2 & 0x80) == 0 {
            w.rf[i as usize] = (((d2 & 3) as u32) << 16) | d1 as u32;
            let data = w.rf[i as usize];
            note_rf_write(w, i, data);
        } else {
            *reg_mut(w, 0x17E) = (w.rf[i as usize] & 0xFFFF) as u16;
            *reg_mut(w, 0x17C) = (d2 & !3u16) | ((w.rf[i as usize] >> 16) & 3) as u16;
        }
    }
}

// ---------------------------------------------------------------------------
// Register ports

pub fn step_random(w: &mut Wifi, sched: &mut NdsScheduler) {
    let steps = ((sched.now - w.random_at) / 2) % 0x5FD;
    w.random_at = sched.now;
    let mut x = w.random;
    for _ in 0..steps {
        x = (x & 1) ^ (((x << 1) | (x >> 10)) & 0x7FF);
    }
    w.random = x;
}

// PORT: dropped `trace` (when defined(wifilog)).

pub fn read16_raw(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl, a: u32) -> u16 {
    let r = a & 0x7FFF;
    if r >= 0x4000 {
        // 0x4000-0x5FFF: wifi RAM; 0x6000-0x7FFF unused (Assumed: reads FFFFh)
        return if r < 0x6000 { w.ram[((r - 0x4000) >> 1) as usize] } else { 0xFFFF };
    }
    let o = (a & 0x0FFE) as isize;
    let result: u16;
    match o {
        0x000 => result = 0x1440, // W_ID (DS)
        0x044 => {
            result = w.random;
            step_random(w, sched);
        }
        0x060 => {
            // W_RXBUF_RD_DATA: read and advance, wrapping END -> BEGIN, then the gap
            // (GBATEK W_RXBUF_GAP)
            let ra = reg(w, 0x058) as isize;
            result = w.ram[((ra >> 1) & 0xFFF) as usize];
            let mut na = (ra + 2) & 0x1FFE;
            if na == (reg(w, 0x052) & 0x1FFE) as isize {
                na = (reg(w, 0x050) & 0x1FFE) as isize;
            }
            if na == reg(w, 0x062) as isize {
                na = (na + 2 * reg(w, 0x064) as isize) & 0x1FFE;
            }
            *reg_mut(w, 0x058) = na as u16;
            if reg(w, 0x05C) > 0 {
                *reg_mut(w, 0x05C) = reg(w, 0x05C) - 1;
                if reg(w, 0x05C) == 0 {
                    set_if(w, irq, 1u16 << 9);
                }
            }
        }
        0x078 => result = reg(w, 0x068), // mirror of W_TXBUF_WR_ADDR
        0x0F8 | 0x0FA | 0x0FC | 0x0FE => {
            result = ((us_now(w, sched) >> ((o - 0x0F8) * 8)) & 0xFFFF) as u16;
        }
        0x118 => result = cmd_count(w, sched),
        0x1B0..=0x1BE | 0x1C0 | 0x1C4 | 0x1D0..=0x1DE => {
            // statistics and multiplay error counters clear when read (GBATEK)
            result = reg(w, o);
            *reg_mut(w, o) = 0;
            if o <= 0x1BE {
                for (n, ba) in RXSTAT_BYTES.iter().enumerate() {
                    if (ba & !1) == o {
                        *reg_mut(w, 0x1AC) = reg(w, 0x1AC) & !(1u16 << n);
                    }
                }
            }
        }
        _ => result = reg(w, o),
    }
    result
}

pub fn read16(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl, a: u32) -> u16 {
    // PORT: dropped when defined(wifilog)
    read16_raw(w, sched, irq, a)
}

pub fn write16(w: &mut Wifi, sched: &mut NdsScheduler, irq: &mut IrqCtl, a: u32, v: u16) {
    let r = a & 0x7FFF;
    // PORT: dropped when defined(wifilog)
    if r >= 0x4000 {
        if r < 0x6000 {
            w.ram[((r - 0x4000) >> 1) as usize] = v;
        }
        return;
    }
    let o = (a & 0x0FFE) as isize;
    let old = reg(w, o);
    match o {
        0x004 => {
            *reg_mut(w, o) = (old & !0x9FFFu16) | (v & 0x9FFF);
            if (v & 1) != 0 && (old & 1) == 0 {
                *reg_mut(w, 0x034) = 2;
                *reg_mut(w, 0x19C) = 0x0046;
                *reg_mut(w, 0x214) = 9;
                *reg_mut(w, 0x27C) = 5;
            } else if (v & 1) == 0 && (old & 1) != 0 {
                *reg_mut(w, 0x27C) = 0x000A;
            }
            if (v & 0x2000) != 0 {
                for r in [0x056isize, 0x0C0, 0x0C4, 0x1A4] {
                    *reg_mut(w, r) = 0;
                }
                *reg_mut(w, 0x278) = 0x000F;
            }
            if (v & 0x4000) != 0 {
                for r in MODE_RST14 {
                    *reg_mut(w, r) = reset_value(r);
                }
                w.short_preamble = false;
            }
            start_tx(w, sched);
        }
        0x010 => {
            *reg_mut(w, o) = old & !v;
            update_irq(w, irq);
        }
        0x012 => {
            *reg_mut(w, o) = v;
            update_irq(w, irq);
        }
        0x21C => set_if(w, irq, v),
        0x030 => {
            *reg_mut(w, o) = (old & !0xFF0Eu16) | (v & 0xFF0E);
            if (v & 1) != 0 {
                *reg_mut(w, 0x054) = reg(w, 0x056);
            }
            if (v & 0x80) != 0 {
                *reg_mut(w, 0x098) = reg(w, 0x094);
                *reg_mut(w, 0x094) = 0;
            }
        }
        0x036 => {
            *reg_mut(w, o) = v & 3;
            latch_counter(w, sched);
        }
        0x03C => {
            *reg_mut(w, o) = (old & !2u16) | (v & 2);
            if (v & 2) != 0 && (reg(w, 0x036) & 1) == 0 {
                // queued power-up; applied at once (Assumed: no measured delay), the
                // RF then listening (Assumed: RX.ON, which drivers wait for)
                *reg_mut(w, o) = reg(w, o) & !0x0302u16;
                if w.tx_src < 0 {
                    wake_rx(w);
                }
                set_if(w, irq, 1u16 << 11);
                start_tx(w, sched);
            }
        }
        0x040 => {
            *reg_mut(w, o) = v & 0x8001;
            if (v & 0x8000) != 0 {
                if (v & 1) != 0 {
                    *reg_mut(w, 0x03C) = reg(w, 0x03C) | 0x0200;
                    *reg_mut(w, 0x034) = 2;
                    *reg_mut(w, 0x0B0) = 0;
                    *reg_mut(w, 0x19C) = 0x0046;
                    *reg_mut(w, 0x214) = 9;
                } else {
                    *reg_mut(w, 0x03C) = reg(w, 0x03C) & !0x0200u16;
                }
            }
        }
        0x070 => {
            // W_TXBUF_WR_DATA: store and advance
            let wa = reg(w, 0x068) as isize;
            w.ram[((wa >> 1) & 0xFFF) as usize] = v;
            let mut na = (wa + 2) & 0x1FFE;
            if na == reg(w, 0x074) as isize {
                na = (na + 2 * reg(w, 0x076) as isize) & 0x1FFE;
            }
            *reg_mut(w, 0x068) = na as u16;
            if reg(w, 0x06C) > 0 {
                *reg_mut(w, 0x06C) = reg(w, 0x06C) - 1;
                if reg(w, 0x06C) == 0 {
                    set_if(w, irq, 1u16 << 8);
                }
            }
        }
        0x0AC => {
            *reg_mut(w, 0x0B0) = reg(w, 0x0B0) & !(v & 0xF);
        }
        0x0AE => {
            *reg_mut(w, 0x0B0) = reg(w, 0x0B0) | (v & 0xF);
            start_tx(w, sched);
        }
        0x0B4 => {
            for (bit, r) in [(0isize, 0x0A0isize), (1, 0x090), (2, 0x0A4), (3, 0x0A8), (6, 0x098), (7, 0x094)] {
                if (v & (1u16 << bit)) != 0 {
                    *reg_mut(w, r) = reg(w, r) & 0x7FFF;
                }
            }
        }
        0x090 => {
            // bit 15 only sticks while W_CMD_COUNT is running (GBATEK W_TXBUF_CMD)
            *reg_mut(w, o) = if cmd_count(w, sched) == 0 { v & 0x7FFF } else { v };
            start_tx(w, sched);
        }
        0x0A0 | 0x0A4 | 0x0A8 => {
            *reg_mut(w, o) = v;
            start_tx(w, sched);
        }
        0x0BC => {
            *reg_mut(w, o) = v & 3;
            w.short_preamble = (v & 4) != 0;
        }
        0x0E8 => {
            *reg_mut(w, o) = v & 1;
            latch_counter(w, sched);
        }
        0x0EA => {
            *reg_mut(w, o) = v & 1;
            if (v & 2) != 0 {
                beacon_irq(w, sched, irq, true);
            }
        }
        0x0EE => {
            latch_cmd_count(w, sched);
            *reg_mut(w, o) = v & 1;
        }
        0x118 => {
            *reg_mut(w, o) = v;
            w.cmd_count_at = sched.now;
        }
        0x0F8 | 0x0FA | 0x0FC | 0x0FE => {
            let sh = ((o - 0x0F8) * 8) as u64;
            let cur = us_now(w, sched);
            w.us_base = (cur & !(0xFFFFu64 << sh)) | ((v as u64) << sh);
            w.us_base_at = sched.now;
            latch_counter(w, sched);
        }
        0x158 => {
            *reg_mut(w, o) = v;
            bb_transfer(w, v);
        }
        0x17C => {
            *reg_mut(w, o) = v;
            rf_transfer(w);
        }
        _ => {
            let m = w.masks[(o >> 1) as usize];
            *reg_mut(w, o) = (old & !m) | (v & m);
        }
    }
}
