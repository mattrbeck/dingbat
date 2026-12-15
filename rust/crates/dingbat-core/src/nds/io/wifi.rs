//! The ARM7 wifi block at 0x04800000-0x0480FFFF: MAC registers, 8 KB of wifi
//! RAM at 0x04804000, the baseband (BB) and RF chips behind their serial
//! ports, a transmitter that puts frames on an `Air` and a receiver that takes
//! them off it. GBATEK "DS Wifi ..."; docs/nds/wifi.md maps what is modelled,
//! its sources and its Assumed parts. A frame acts on a receiver only after its
//! preamble (96 us at the least), so consoles stepped in shorter quanta see
//! each other's frames at their exact times. Without an Air nothing is
//! received and unicast frames run out of retries, as on a console alone.
//!
//! The Air (air.rs) reaches other machines
//! through `Air.mail`: `post` and `deliver`'s ACK push mail that the AirLink
//! hands to the receivers (`queue_rx`, `got_ack`) after the sending machine
//! has run.

use crate::nds::*;

// Writable bits per register (GBATEK "DS Wifi I/O Map", r/w column);
// registers absent from the table keep every written bit.
pub const MASK_TABLE: [(usize, u16); 79] = [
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

pub const RESET_VALUES: [(usize, u16); 51] = [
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
pub const MODE_RST14: [usize; 26] = [
    0x006, 0x008, 0x00A, 0x018, 0x01A, 0x01C, 0x020, 0x022, 0x024, 0x028, 0x02A, 0x02C, 0x02E, 0x050, 0x052, 0x084,
    0x0BC, 0x0D0, 0x0D4, 0x0E0, 0x0EC, 0x194, 0x198, 0x1A2, 0x224, 0x230,
];

// W_RXSTAT counter n (W_RXSTAT_INC_IF bit n) lives at this byte address
// (GBATEK "DS Wifi Receive Statistics")
pub const RXSTAT_BYTES: [usize; 13] =
    [0x1B0, 0x1B2, 0x1B3, 0x1B4, 0x1B5, 0x1B6, 0x1B7, 0x1B8, 0x1BA, 0x1BC, 0x1BD, 0x1BE, 0x1BF];
pub const STAT_RXBUF_FULL: u32 = 3;
pub const STAT_RX_OK: u32 = 6;

pub const US_PER_MS: i64 = 1024;

// Preambles and bit rates: GBATEK (W_PREAMBLE, TX header rate). SIFS spaces an
// ACK or a multiplay reply from the frame before it: 802.11b's, Assumed (GBATEK
// gives no gap).
pub const LONG_PREAMBLE_US: i64 = 192;
pub const SHORT_PREAMBLE_US: i64 = 96;
pub const SIFS_US: i64 = 10;
pub const ACK_BYTES: usize = 14;
// Multiplay host: replies are awaited 16 + (10 + W_CMD_REPLYTIME) us per slave
// after the CMD (GBATEK "DS Wifi Multiplay Master").
pub const MP_REPLY_LEAD_US: i64 = 16;
pub const MP_REPLY_GAP_US: i64 = 10;
// RX header RSSI bytes (max, min). Assumed: a strong, steady signal.
pub const RX_RSSI: u16 = 0x30C1;

// GBATEK, Download Play.
pub const MP_CMD_ACK_DA: [u8; 6] = [0x03u8, 0x09, 0xBF, 0x00, 0x00, 0x03];
pub const MP_REPLY_DA: [u8; 6] = [0x03u8, 0x09, 0xBF, 0x00, 0x00, 0x10];

impl Wifi {
    /// The register at byte offset `o`.
    #[inline(always)]
    pub fn reg(&self, o: usize) -> u16 {
        self.regs[o >> 1]
    }

    #[inline(always)]
    pub fn reg_mut(&mut self, o: usize) -> &mut u16 {
        &mut self.regs[o >> 1]
    }
}

/// The counter's 1 MHz is the RFU board's 22 MHz / 22, not derived from the
/// system clock.
pub fn us_to_cycles(us: i64) -> i64 {
    (us * sched::MASTER_HZ + 999_999) / 1_000_000
}

pub fn cycles_to_us(c: i64) -> i64 {
    let hz = sched::MASTER_HZ;
    (c / hz) * 1_000_000 + ((c % hz) * 1_000_000) / hz
}

pub fn reset_value(o: usize) -> u16 {
    RESET_VALUES.iter().find(|&&(r, _)| r == o).map_or(0, |&(_, v)| v)
}

impl Wifi {
    pub fn new() -> Self {
        let mut result = Wifi { random: 1, irq15_at: -1, tx_src: -1, reply_at: -1, ..Wifi::default() };
        result.masks.fill(0xFFFF);
        for (o, m) in MASK_TABLE {
            result.masks[o >> 1] = m;
        }
        for (o, v) in RESET_VALUES {
            result.regs[o >> 1] = v;
        }
        // BB chip ID at 00h, 01h at 5Dh (GBATEK BB table); the firmware
        // bootcode's other settings are not reproduced (Assumed: 0).
        result.bb[0x00] = 0x6D;
        result.bb[0x5D] = 0x01;
        result
    }
}

// ---------------------------------------------------------------------------
// Wifi RAM and addresses

impl Wifi {
    pub fn ram8(&self, b: usize) -> u8 {
        let h = self.ram[(b >> 1) & 0xFFF];
        (if (b & 1) == 0 { h & 0xFF } else { h >> 8 }) as u8
    }

    pub fn set_ram8(&mut self, b: usize, v: u8) {
        let i = (b >> 1) & 0xFFF;
        self.ram[i] =
            if (b & 1) == 0 { (self.ram[i] & 0xFF00) | v as u16 } else { (self.ram[i] & 0x00FF) | ((v as u16) << 8) };
    }

    pub fn reg_mac(&self, o: usize) -> [u8; 6] {
        let mut result = [0u8; 6];
        for (i, pair) in result.chunks_exact_mut(2).enumerate() {
            pair.copy_from_slice(&self.reg(o + 2 * i).to_le_bytes());
        }
        result
    }
}

/// Whether `b` holds the 6-byte address `a` at `at`.
pub fn addr_is(b: &[u8], at: usize, a: &[u8]) -> bool {
    b.get(at..at + 6) == Some(&a[..6])
}

pub fn put_addr(b: &mut [u8], at: usize, a: &[u8]) {
    b[at..at + 6].copy_from_slice(&a[..6]);
}

pub fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

/// The little-endian halfword at `at`; 0 past the end of `b`.
pub fn get16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |h| u16::from_le_bytes([h[0], h[1]]))
}

// ---------------------------------------------------------------------------
// Interrupts

impl Wifi {
    pub fn update_irq(&mut self, irq: &mut IrqCtl) {
        let active = (self.reg(0x010) & self.reg(0x012)) != 0;
        if active && !self.irq_active {
            irq.raise_irq(IrqSource::Wifi);
        }
        self.irq_active = active;
    }

    pub fn set_if(&mut self, irq: &mut IrqCtl, bits: u16) {
        *self.reg_mut(0x010) = self.reg(0x010) | (bits & 0xFBFF);
        self.update_irq(irq);
    }

    pub fn stat_inc(&mut self, irq: &mut IrqCtl, n: u32) {
        let a = RXSTAT_BYTES[n as usize];
        let sh = (a & 1) * 8;
        let mut v = (self.reg(a & !1) >> sh) & 0xFF;
        if v < 0xFF {
            v += 1;
        }
        *self.reg_mut(a & !1) = (self.reg(a & !1) & !(0xFFu16 << sh)) | (v << sh);
        let bit = 1u16 << n;
        *self.reg_mut(0x1A8) = self.reg(0x1A8) | bit;
        if (self.reg(0x1AA) & bit) != 0 {
            self.set_if(irq, 1u16 << 2);
        }
        if v >= 0x80 {
            *self.reg_mut(0x1AC) = self.reg(0x1AC) | bit;
            if (self.reg(0x1AE) & bit) != 0 {
                self.set_if(irq, 1u16 << 4);
            }
        }
    }

    /// W_TX_ERR_COUNT: IRQ03 per increment, IRQ05 past 7Fh (GBATEK, Transmit
    /// Errors).
    pub fn tx_error(&mut self, irq: &mut IrqCtl) {
        if self.reg(0x1C0) < 0xFF {
            *self.reg_mut(0x1C0) = self.reg(0x1C0) + 1;
        }
        let mut bits = 1u16 << 3;
        if self.reg(0x1C0) > 0x7F {
            bits |= 1u16 << 5;
        }
        self.set_if(irq, bits);
    }

    // ---------------------------------------------------------------------------
    // Microsecond counter, the beacon timers and W_CMD_COUNT

    pub fn us_now(&self, sched: &NdsScheduler) -> u64 {
        if !self.us_running {
            return self.us_base;
        }
        self.us_base + (cycles_to_us(sched.now) - cycles_to_us(self.us_base_at)) as u64
    }

    pub fn counter_on(&self) -> bool {
        (self.reg(0x0E8) & 1) != 0 && (self.reg(0x036) & 1) == 0
    }

    pub fn reschedule(&self, sched: &mut NdsScheduler) {
        let mut at = i64::MAX;
        if self.us_running {
            at = at.min(self.next_ms);
        }
        if self.irq15_at >= 0 {
            at = at.min(self.irq15_at);
        }
        if self.tx_stage != tsIdle {
            at = at.min(self.tx_at);
        }
        if self.reply_at >= 0 {
            at = at.min(self.reply_at);
        }
        for s in self.rx.iter() {
            at = at.min(if s.started { s.end_at } else { s.start_at });
        }
        if at == i64::MAX {
            sched.cancel(evWifi);
        } else {
            let now = sched.now;
            sched.schedule(at.max(now), evWifi);
        }
    }

    pub fn latch_counter(&mut self, sched: &mut NdsScheduler) {
        let v = self.us_now(sched);
        self.us_base = v;
        self.us_base_at = sched.now;
        self.us_running = self.counter_on();
        if self.us_running {
            // next boundary where the low 10 bits wrap
            let left = US_PER_MS - (v & 0x3FF) as i64;
            self.next_ms = sched.now + us_to_cycles(left);
        }
        self.reschedule(sched);
    }

    /// Down one every 10 us while W_CMD_COUNTCNT is set, stopping at zero
    /// (GBATEK "DS Wifi Multiplay Master").
    pub fn cmd_count(&self, sched: &NdsScheduler) -> u16 {
        let v = self.reg(0x118);
        if (self.reg(0x0EE) & 1) == 0 || v == 0 {
            return v;
        }
        let steps = (cycles_to_us(sched.now) - cycles_to_us(self.cmd_count_at)) / 10;
        0i64.max(v as i64 - steps) as u16
    }

    pub fn latch_cmd_count(&mut self, sched: &mut NdsScheduler) {
        *self.reg_mut(0x118) = self.cmd_count(sched);
        self.cmd_count_at = sched.now;
    }

    /// RF on and listening: W_RF_PINS RX.ON (bit 7; bit 2 reads high) and
    /// W_RF_STATUS 1 (GBATEK "DS Wifi Status", IRQ01 notes).
    pub fn wake_rx(&mut self) {
        *self.reg_mut(0x19C) = 0x0084;
        *self.reg_mut(0x214) = 1;
    }

    /// IRQ14 (GBATEK "IRQ14 Notes").
    pub fn beacon_irq(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, forced: bool) {
        if !forced {
            *self.reg_mut(0x11C) = self.reg(0x08C);
        }
        if (self.reg(0x0EA) & 1) != 0 || forced {
            *self.reg_mut(0x134) = 0xFFFF;
            *self.reg_mut(0x0B0) = self.reg(0x0B0) & 0xFFF2u16;
            if self.reg(0x088) == 0 {
                *self.reg_mut(0x088) = self.reg(0x08E);
            }
            *self.reg_mut(0x088) = (self.reg(0x088) - 1) & 0xFF;
            self.set_if(irq, 1u16 << 14);
            if (self.reg(0x080) & 0x8000) != 0 {
                // the beacon goes out in this timeslot
                *self.reg_mut(0x0B6) = self.reg(0x0B6) | 0x0010;
                self.beacon_due = true;
                self.start_tx(sched);
            }
        }
    }

    pub fn post_beacon_irq(&mut self, irq: &mut IrqCtl) {
        self.set_if(irq, 1u16 << 13);
        if (self.reg(0x038) & 2) == 0 {
            // auto sleep (GBATEK "IRQ13 Notes")
            *self.reg_mut(0x034) = 2;
            *self.reg_mut(0x03C) = self.reg(0x03C) | 0x0200;
            *self.reg_mut(0x19C) = 0x0046;
            *self.reg_mut(0x214) = 9;
        }
    }

    /// IRQ15 (GBATEK "IRQ15 Notes"): with W_POWER_TX bit 0 the RF also wakes
    /// to receive the coming beacon (Assumed: at once, the power state with it).
    pub fn pre_beacon_irq(&mut self, irq: &mut IrqCtl) {
        if (self.reg(0x0EA) & 1) != 0 {
            self.set_if(irq, 1u16 << 15);
        }
        if (self.reg(0x038) & 1) != 0 && (self.reg(0x004) & 1) != 0 && (self.reg(0x036) & 1) == 0 && self.tx_src < 0 {
            *self.reg_mut(0x03C) = self.reg(0x03C) & !0x0300u16;
            self.wake_rx();
        }
    }

    pub fn millisecond(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        let us = self.us_now(sched);
        if (self.reg(0x0EA) & 1) != 0 {
            let cmp = ((self.reg(0x0F6) as u64) << 48)
                | ((self.reg(0x0F4) as u64) << 32)
                | ((self.reg(0x0F2) as u64) << 16)
                | (self.reg(0x0F0) & 0xFC00) as u64;
            if (us & !0x3FFu64) == cmp {
                self.beacon_irq(sched, irq, false);
            }
        }
        if self.reg(0x11C) != 0 {
            *self.reg_mut(0x11C) = self.reg(0x11C) - 1;
            if self.reg(0x11C) == 0 {
                if self.reg(0x110) == 0 {
                    self.pre_beacon_irq(irq);
                }
                self.beacon_irq(sched, irq, false);
            } else if self.reg(0x11C) == 1 && self.reg(0x110) != 0 {
                // IRQ15 comes W_PRE_BEACON microseconds before the next boundary
                let lead = (self.reg(0x110) as i64).min(US_PER_MS);
                self.irq15_at = self.next_ms + us_to_cycles(US_PER_MS - lead);
            }
        }
        if self.reg(0x134) != 0 {
            *self.reg_mut(0x134) = self.reg(0x134) - 1;
            if self.reg(0x134) == 0 {
                self.post_beacon_irq(irq);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The Air

/// The Air the machines share, locked. Machines on one Air step one after
/// another (air.rs), so the lock is never contended; it is what lets a
/// machine move to another thread. A panic while it was held leaves the Air
/// as it was, so a poisoned lock is taken as is.
pub fn lock_air(air: &Mutex<Air>) -> MutexGuard<'_, Air> {
    air.lock().unwrap_or_else(|e| e.into_inner())
}

impl Wifi {
    /// Joins `air` as its next station.
    pub fn attach(&mut self, air: Arc<Mutex<Air>>, firmware: Vec<u8>, offset: i64) {
        self.station = lock_air(&air).stations.len() as isize;
        self.air_offset = offset;
        self.firmware = firmware;
        lock_air(&air).stations.push(self.station);
        self.air = Some(air);
    }

    pub fn queue_rx(&mut self, sched: &mut NdsScheduler, f: Arc<AirFrame>) {
        if f.channel != 0 && self.channel != 0 && f.channel != self.channel {
            return;
        }
        let mut s =
            RxSlot { start_at: f.data_at - self.air_offset, end_at: f.stop - self.air_offset, started: false, f };
        if s.start_at < sched.now {
            lock_air(self.air.as_ref().unwrap()).late += 1;
            s.start_at = sched.now;
            s.end_at = s.end_at.max(s.start_at);
        }
        self.rx.push(s);
        self.reschedule(sched);
    }
}

impl Air {
    /// Puts `f` on the air: the AirLink hands it to every station but
    /// `f.sender` (types.rs `AirMail`).
    pub fn post(&mut self, f: Arc<AirFrame>) {
        self.frames += 1;
        self.mail.push(AirMail::Frame(f));
    }
}

impl Wifi {
    pub fn got_ack(&mut self, serial: isize) {
        if self.tx_frame.is_some() && self.tx_frame.as_ref().unwrap().serial == serial {
            self.tx_acked = true;
        }
    }
}

// ---------------------------------------------------------------------------
// Transmit

pub fn loc_reg(i: isize) -> usize {
    match i {
        0 => 0x0A0,
        1 => 0x090,
        2 => 0x0A4,
        _ => 0x0A8,
    }
}

/// GBATEK: rate 14h = 2 Mbit/s, anything else 1 Mbit/s.
pub fn air_us(rate: u16, nbytes: usize) -> i64 {
    if rate == 0x14 { nbytes as i64 * 4 } else { nbytes as i64 * 8 }
}

impl Wifi {
    /// Short only at 2 Mbit/s with W_PREAMBLE bit 2 (GBATEK).
    pub fn preamble_us(&self, rate: u16) -> i64 {
        if rate == 0x14 && self.short_preamble { SHORT_PREAMBLE_US } else { LONG_PREAMBLE_US }
    }

    /// The IEEE frame behind TX header `hdr` (halfwords) and its rate:
    /// [08h] rate, [0Ah] length including the 4-byte FCS (GBATEK "DS Wifi
    /// Hardware Headers"). The FCS is the hardware's; receivers get the rest.
    pub fn frame_at(&self, hdr: usize) -> (Vec<u8>, u16) {
        let base = hdr * 2;
        let rate = self.ram8(base + 8) as u16;
        let n = ((self.ram[(hdr + 5) & 0xFFF] & 0x3FFF) as usize).saturating_sub(4);
        let bytes: Vec<u8> = (0..n).map(|k| self.ram8(base + 12 + k)).collect();
        (bytes, rate)
    }

    pub fn next_seqno(&mut self) -> u16 {
        let result = (self.reg(0x210) & 0xFFF) << 4;
        *self.reg_mut(0x210) = (self.reg(0x210) + 1) & 0xFFF;
        result
    }

    pub fn begin_tx(
        &mut self,
        sched: &mut NdsScheduler,
        src: isize,
        hdr: Option<usize>,
        bytes: Vec<u8>,
        rate: u16,
        kind: FrameKind,
    ) {
        let now = sched.now;
        let pre = self.preamble_us(rate);
        self.tx_serial += 1;
        let mut b = bytes;
        if !b.is_empty() {
            b[0] &= 0xFC; // protocol version forced to 0 (GBATEK, IEEE Header)
        }
        let mut f = AirFrame {
            sender: self.station,
            serial: self.tx_serial,
            kind,
            channel: self.channel,
            rate,
            aid: (self.reg(0x028) & 0xF) as isize,
            bytes: b,
            ..AirFrame::default()
        };
        f.start = now + self.air_offset;
        f.data_at = f.start + us_to_cycles(pre);
        f.stop = f.data_at + us_to_cycles(air_us(rate, f.bytes.len() + 4));
        let f = Arc::new(f);
        self.tx_src = src;
        self.tx_hdr = hdr.map_or(-1, |h| h as isize);
        self.tx_frame = Some(f.clone());
        self.tx_acked = false;
        self.tx_stage = tsPreamble;
        self.tx_at = f.data_at - self.air_offset;
        self.tx_frames += 1;
        *self.reg_mut(0x214) = 3; // W_RF_STATUS: TX
        *self.reg_mut(0x19C) = 0x0044; // TX.ON, RX.ON low (data phase not yet)
        if let Some(air) = &self.air {
            lock_air(air).post(f);
        }
        self.reschedule(sched);
    }

    /// A beacon in its timeslot first, then LOC3, LOC2, CMD, LOC1 (GBATEK
    /// W_TXREQ_READ).
    pub fn start_tx(&mut self, sched: &mut NdsScheduler) {
        if self.tx_src >= 0 {
            return;
        }
        if (self.reg(0x004) & 1) == 0 || (self.reg(0x03C) & 0x0200) != 0 {
            return;
        }
        if self.beacon_due {
            self.beacon_due = false;
            if (self.reg(0x080) & 0x8000) != 0 {
                let hdr = (self.reg(0x080) & 0xFFF) as usize;
                let (mut b, rate) = self.frame_at(hdr);
                if b.len() >= 24 {
                    let s = self.next_seqno();
                    self.set_ram8(hdr * 2 + 12 + 22, (s & 0xFF) as u8);
                    self.set_ram8(hdr * 2 + 12 + 23, (s >> 8) as u8);
                    put16(&mut b, 22, s);
                }
                if b.len() >= 32 {
                    // the 64-bit timestamp: the sender's W_US_COUNT, in the sent copy
                    // only (GBATEK, IEEE Header 3). Assumed: as the data starts.
                    let ts = self.us_now(sched) + self.preamble_us(rate) as u64;
                    b[24..32].copy_from_slice(&ts.to_le_bytes());
                }
                self.begin_tx(sched, 4, Some(hdr), b, rate, fkBeacon);
                return;
            }
            *self.reg_mut(0x0B6) = self.reg(0x0B6) & !0x0010u16;
        }
        let req = self.reg(0x0B0);
        for i in [3isize, 2, 1, 0] {
            let lr = loc_reg(i);
            if (req & (1u16 << i)) == 0 || (self.reg(lr) & 0x8000) == 0 {
                continue;
            }
            if i == 1 && self.cmd_count(sched) == 0 {
                continue;
            }
            let hdr = (self.reg(lr) & 0xFFF) as usize;
            let (mut b, rate) = self.frame_at(hdr);
            // sequence control from W_TX_SEQNO unless LOCn bit 13, TXHDR[04h] or
            // W_TX_HDR_CNT bit 2 say otherwise (GBATEK W_TX_SEQNO)
            if b.len() >= 24
                && (self.reg(lr) & 0x2000) == 0
                && self.ram8(hdr * 2 + 4) == 0
                && (self.reg(0x194) & 4) == 0
            {
                let s = self.next_seqno();
                self.set_ram8(hdr * 2 + 12 + 22, (s & 0xFF) as u8);
                self.set_ram8(hdr * 2 + 12 + 23, (s >> 8) as u8);
                put16(&mut b, 22, s);
            }
            *self.reg_mut(0x0B6) = self.reg(0x0B6) | (1u16 << i);
            self.begin_tx(sched, i, Some(hdr), b, rate, if i == 1 { fkCmd } else { fkLoc });
            return;
        }
    }

    pub fn tx_idle(&mut self, sched: &mut NdsScheduler) {
        self.tx_src = -1;
        self.tx_stage = tsIdle;
        self.wake_rx();
        self.start_tx(sched);
    }
}

impl AirFrame {
    /// Frames to a station (not a group address) wait for its ACK, control
    /// frames excepted (GBATEK "DS Wifi Transmit Errors").
    pub fn needs_ack(&self) -> bool {
        self.bytes.len() >= 10 && (self.bytes[4] & 1) == 0 && ((self.bytes[0] >> 2) & 3) != 1
    }
}

impl Wifi {
    pub fn loc_done(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, ok: bool) {
        let i = self.tx_src;
        let lr = loc_reg(i);
        let hdr = self.tx_hdr as usize;
        if !ok {
            self.tx_error(irq);
            let left = self.reg(0x02C) & 0xFF;
            if left > 0 {
                *self.reg_mut(0x02C) = (self.reg(0x02C) & 0xFF00) | (left - 1);
                self.set_if(irq, 1u16 << 1); // IRQ01 for every attempt
                let f = self.tx_frame.clone().unwrap();
                self.tx_src = -1;
                self.begin_tx(sched, i, Some(hdr), f.bytes.clone(), f.rate, fkLoc);
                return;
            }
        }
        self.ram[hdr & 0xFFF] = if ok { 0x0001u16 } else { 0x0003u16 };
        self.ram[(hdr + 2) & 0xFFF] &= 0x00FFu16; // [05h] = 0
        let mut stat = 0x0001u16 | (if ok { 0u16 } else { 2u16 });
        if i == 2 {
            stat |= 0x1000;
        } else if i == 3 {
            stat |= 0x2000;
        }
        if (self.reg(lr) & 0x1000) != 0 {
            stat |= 0x0700;
        }
        *self.reg_mut(0x0B8) = stat;
        *self.reg_mut(lr) = self.reg(lr) & 0x7FFF;
        *self.reg_mut(0x0B6) = self.reg(0x0B6) & !(1u16 << i);
        self.set_if(irq, 1u16 << 1);
        self.tx_idle(sched);
    }

    /// The host's hardware ACK, body [02h] = slaves that did not answer
    /// (GBATEK "CMD ACK"; body [00h] Assumed 0).
    pub fn send_mp_ack(&mut self, sched: &mut NdsScheduler) {
        let mac = self.reg_mac(0x018);
        let mut b = vec![0u8; 28];
        put16(&mut b, 0, 0x0218);
        put_addr(&mut b, 4, &MP_CMD_ACK_DA);
        put_addr(&mut b, 10, &mac);
        put_addr(&mut b, 16, &mac);
        put16(&mut b, 22, (self.reg(0x210) & 0xFFF) << 4);
        put16(&mut b, 26, self.mp_mask & !self.mp_replied);
        let rate = self.tx_frame.as_ref().unwrap().rate;
        self.tx_src = -1;
        self.begin_tx(sched, 6, Some(self.tx_hdr as usize), b, rate, fkCmdAck);
    }

    pub fn tx_data_done(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        let f = self.tx_frame.clone().unwrap();
        let stat_cnt = self.reg(0x008);
        match self.tx_src {
            0 | 2 | 3 => {
                if f.needs_ack() {
                    // the ACK would come a SIFS later at this rate (long preamble)
                    self.tx_stage = tsAckWait;
                    self.tx_at = sched.now + us_to_cycles(SIFS_US + LONG_PREAMBLE_US + air_us(f.rate, ACK_BYTES));
                    self.wake_rx();
                    self.reschedule(sched);
                } else {
                    self.loc_done(sched, irq, true);
                }
            }
            1 => {
                // multiplay CMD (GBATEK "Multiplay Master" flowchart): optional IRQ01,
                // then the replies' time, slaves from the frame body's second halfword
                if (stat_cnt & 0x4000) != 0 {
                    *self.reg_mut(0x0B8) = 0x0800;
                    self.set_if(irq, 1u16 << 1);
                }
                self.mp_mask = get16(&f.bytes, 26) & 0xFFFE;
                self.mp_replied = 0;
                let n = self.mp_mask.count_ones() as i64;
                self.wake_rx();
                *self.reg_mut(0x214) = 5;
                self.tx_stage = tsReplies;
                self.tx_at =
                    sched.now + us_to_cycles(MP_REPLY_LEAD_US + (MP_REPLY_GAP_US + self.reg(0x0C4) as i64) * n);
                self.reschedule(sched);
            }
            4 => {
                self.ram[self.tx_hdr as usize & 0xFFF] = 0x0001;
                if (stat_cnt & 0x8000) != 0 {
                    *self.reg_mut(0x0B8) = 0x0301;
                    self.set_if(irq, 1u16 << 1);
                }
                *self.reg_mut(0x0B6) = self.reg(0x0B6) & !0x0010u16;
                self.tx_idle(sched);
            }
            5 => {
                let r2 = self.reg(0x098);
                if (stat_cnt & 0x1000) != 0 && (r2 & 0x8000) != 0 {
                    *self.reg_mut(0x0B8) = 0x0401;
                    self.set_if(irq, 1u16 << 1);
                }
                if (r2 & 0x8000) == 0 {
                    let _ = self.next_seqno();
                }
                self.tx_idle(sched);
            }
            6 => {
                // the round is over: IRQ01 (optional), CMD header status, IRQ12
                if (stat_cnt & 0x2000) != 0 {
                    *self.reg_mut(0x0B8) = 0x0B01;
                    self.set_if(irq, 1u16 << 1);
                }
                let errors = self.mp_mask & !self.mp_replied;
                let hdr = self.tx_hdr as usize;
                self.ram[hdr & 0xFFF] = if errors == 0 { 0x0001u16 } else { 0x0005u16 };
                self.ram[(hdr + 1) & 0xFFF] = errors;
                for slave in 1..16usize {
                    if (errors & (1u16 << slave)) != 0 {
                        // W_CMD_STAT: per-slave missing-reply counters at 1D0h + slave
                        let a = 0x1D0 + slave;
                        let sh = (a & 1) * 8;
                        let v = (self.reg(a & !1) >> sh) & 0xFF;
                        if v < 0xFF {
                            *self.reg_mut(a & !1) = (self.reg(a & !1) & !(0xFFu16 << sh)) | ((v + 1) << sh);
                        }
                    }
                }
                *self.reg_mut(0x090) = self.reg(0x090) & 0x7FFF;
                *self.reg_mut(0x0B6) = self.reg(0x0B6) & !0x0002u16;
                let _ = self.next_seqno();
                self.set_if(irq, 1u16 << 12);
                self.tx_idle(sched);
            }
            _ => {
                self.tx_idle(sched);
            }
        }
    }

    pub fn tx_step(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        match self.tx_stage {
            tsPreamble => {
                // IRQ07: the preamble is out, data starts (TX.MAIN)
                *self.reg_mut(0x19C) = 0x0046;
                self.set_if(irq, 1u16 << 7);
                self.tx_stage = tsData;
                self.tx_at = self.tx_frame.as_ref().unwrap().stop - self.air_offset;
            }
            tsData => self.tx_data_done(sched, irq),
            tsAckWait => {
                let ok = self.tx_acked;
                self.loc_done(sched, irq, ok)
            }
            tsReplies => self.send_mp_ack(sched),
            tsIdle => {}
        }
    }

    /// REPLY2's frame, or the hardware's empty reply (FC 0158h) without one
    /// (GBATEK "Multiplay Slave"). A slot that finds the transmitter busy is
    /// missed (Assumed).
    pub fn send_reply(&mut self, sched: &mut NdsScheduler) {
        self.reply_at = -1;
        if self.tx_src >= 0 {
            return;
        }
        let r2 = self.reg(0x098);
        if (r2 & 0x8000) != 0 {
            let hdr = (r2 & 0xFFF) as usize;
            let (mut b, rate) = self.frame_at(hdr);
            if b.len() >= 24 {
                put16(&mut b, 22, (self.reg(0x210) & 0xFFF) << 4);
            }
            self.begin_tx(sched, 5, Some(hdr), b, rate, fkReply);
        } else {
            let mut b = vec![0u8; 24];
            put16(&mut b, 0, 0x0158);
            put_addr(&mut b, 4, &self.reply_bssid);
            put_addr(&mut b, 10, &self.reg_mac(0x018));
            put_addr(&mut b, 16, &MP_REPLY_DA);
            put16(&mut b, 22, (self.reg(0x210) & 0xFFF) << 4);
            self.begin_tx(sched, 5, None, b, 0x14, fkReply);
        }
    }

    // ---------------------------------------------------------------------------
    // Receive

    pub fn rx_on(&self) -> bool {
        (self.reg(0x19C) & 0x80) != 0 && (self.reg(0x030) & 0x8000) != 0
    }

    /// A frame that would reach W_RXBUF_READCSR is dropped (GBATEK "DS Wifi
    /// Receive Buffer"); one halfword stays free so a full ring never reads as
    /// empty (Assumed).
    pub fn rx_store(&mut self, irq: &mut IrqCtl, f: &AirFrame, flags: u16) -> bool {
        let lo = ((self.reg(0x050) >> 1) & 0xFFF) as isize;
        let hi = ((self.reg(0x052) >> 1) & 0xFFF) as isize;
        if hi <= lo {
            return false;
        }
        let mut wr = (self.reg(0x054) & 0xFFF) as isize;
        let rd = (self.reg(0x05A) & 0xFFF) as isize;
        let n = f.bytes.len() as isize;
        let total = (12 + ((n + 3) & !3)) / 2;
        let size = hi - lo;
        let used = if wr >= rd { wr - rd } else { size - (rd - wr) };
        if total >= size - used {
            self.stat_inc(irq, STAT_RXBUF_FULL);
            return false;
        }
        macro_rules! put {
            ($v:expr) => {{
                let v: u16 = $v;
                self.ram[(wr & 0xFFF) as usize] = v;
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
        for pair in f.bytes.chunks(2) {
            let hi8 = pair.get(1).map_or(0, |&b| b as u16);
            put!(pair[0] as u16 | (hi8 << 8));
        }
        if ((n + 1) / 2) % 2 == 1 {
            // pad to a word
            wr += 1;
            if wr == hi {
                wr = lo;
            }
        }
        *self.reg_mut(0x054) = wr as u16;
        true
    }

    /// REPLY1 moves to REPLY2 and the reply goes in this slave's slot (GBATEK
    /// "Multiplay Slave" flowchart). Slot k (slaves with a lower number in the
    /// CMD's mask) starts SIFS + k * (per-slave time + 10 us) after the CMD
    /// (Assumed: the host's wait leaves room for it).
    pub fn mp_slave_cmd(&mut self, sched: &mut NdsScheduler, f: &AirFrame, at: i64) {
        *self.reg_mut(0x214) = 5;
        let old2 = self.reg(0x098);
        if (old2 & 0x8000) != 0 {
            let h = (old2 & 0xFFF) as usize;
            self.ram[h] = ((self.ram[h] & 0xFF) << 8) | 0x01; // TXHDR[1] = TXHDR[0], [0] = 01h
        }
        let r1 = self.reg(0x094);
        *self.reg_mut(0x098) = r1;
        *self.reg_mut(0x094) = 0;
        if (r1 & 0x8000) != 0 {
            let h = ((r1 & 0xFFF) as usize + 2) & 0xFFF;
            self.ram[h] = 0xFFu16.min((self.ram[h] & 0xFF) + 1); // [04h] + 1, [05h] = 0
            let _ = self.next_seqno();
        }
        let b = &f.bytes;
        if b.len() < 28 {
            return;
        }
        let aid = self.reg(0x028) & 0xF;
        let mask = get16(b, 26);
        if (mask & (1u16 << aid)) == 0 {
            return;
        }
        let per = get16(b, 24) as i64;
        let k = (mask & ((1u16 << aid) - 1) & 0xFFFE).count_ones() as i64;
        self.reply_bssid.copy_from_slice(&b[10..16]);
        self.reply_at = at + us_to_cycles(SIFS_US + k * (per + MP_REPLY_GAP_US));
        self.reschedule(sched);
    }

    pub fn deliver(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, f: &AirFrame, at: i64) {
        let b = &f.bytes;
        if b.len() < 10 || !self.rx_on() {
            return;
        }
        let fc = get16(b, 0);
        let ftype = (fc >> 2) & 3;
        let sub = (fc >> 4) & 0xF;
        let tods = (fc & 0x0100) != 0;
        let fromds = (fc & 0x0200) != 0;
        // receiver address: own MAC, or a group address (GBATEK W_MACADDR)
        let own = addr_is(b, 4, &self.reg_mac(0x018));
        let group = (b[4] & 1) != 0;
        if !own && !group {
            return;
        }
        if own && f.kind == fkReply && self.tx_src == 1 && self.tx_stage == tsReplies {
            self.mp_replied |= (1u16 << f.aid) & self.mp_mask;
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
        let bss_at = if ftype == 1 {
            Some(4)
        } else if !tods && !fromds {
            Some(16)
        } else if fromds && !tods {
            Some(10)
        } else if tods && !fromds {
            Some(4)
        } else {
            None
        };
        let bss_match = bss_at.is_some_and(|at| addr_is(b, at, &self.reg_mac(0x020)));
        let filt = self.reg(0x0D0);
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
            if (self.reg(0x0E0) & bit) != 0 {
                return;
            }
        }
        if t == 0xC && (self.reg(0x028) & 0xF) != 0 {
            self.mp_slave_cmd(sched, f, at);
        }
        let mut flags = t | 0x0010;
        if bss_match {
            flags |= 0x8000;
        }
        if (get16(b, 22) & 0xF) != 0 || (fc & 0x0400) != 0 {
            flags |= 0x0200;
        }
        if (fc & 0x0400) != 0 {
            flags |= 0x0100;
        }
        if !self.rx_store(irq, f, flags) {
            return;
        }
        self.rx_frames += 1;
        self.stat_inc(irq, STAT_RX_OK);
        *self.reg_mut(0x1C4) = (self.reg(0x1C4) & 0xFF00) | 0xFFu16.min((self.reg(0x1C4) & 0xFF) + 1);
        if (self.reg(0x220) & 0x20) == 0 {
            // the hardware's log at 5F6Eh..5F77h (GBATEK, Wifi RAM)
            self.ram[0xFB7] = 0x0F01;
            for i in 0..3 {
                self.ram[0xFB8 + i] = get16(b, 10 + 2 * i);
            }
            self.ram[0xFBB] = get16(b, 22);
        }
        self.set_if(irq, 1u16 << 0);
        if own
            && ftype != 1
            && ![0xCu16, 0xD, 0xE, 0xF].contains(&t)
            && let Some(air) = &self.air
        {
            let mut air = lock_air(air);
            if f.sender < air.stations.len() as isize {
                // the hardware ACKs a station frame by itself: mail for the
                // AirLink to hand the sender (types.rs `AirMail`)
                air.mail.push(AirMail::Ack { station: f.sender, serial: f.serial });
            }
        }
    }

    // ---------------------------------------------------------------------------
    // Events

    pub fn on_event(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        let now = sched.now;
        let mut i = 0usize;
        while i < self.rx.len() {
            if !self.rx[i].started && self.rx[i].start_at <= now {
                self.rx[i].started = true;
                if self.rx_on() {
                    self.set_if(irq, 1u16 << 6); // IRQ06: receive starts
                }
            }
            if self.rx[i].started && self.rx[i].end_at <= now {
                let s = self.rx.remove(i);
                self.deliver(sched, irq, &s.f, s.end_at);
            } else {
                i += 1;
            }
        }
        if self.reply_at >= 0 && self.reply_at <= now {
            self.send_reply(sched);
        }
        if self.tx_stage != tsIdle && self.tx_at <= now {
            self.tx_step(sched, irq);
        }
        if self.irq15_at >= 0 && self.irq15_at <= now {
            self.irq15_at = -1;
            self.pre_beacon_irq(irq);
        }
        while self.us_running && self.next_ms <= now {
            self.millisecond(sched, irq);
            self.next_ms += us_to_cycles(US_PER_MS);
        }
        self.reschedule(sched);
    }
}

// ---------------------------------------------------------------------------
// Serial chips

pub fn fw24(fw: &[u8], o: usize) -> u32 {
    fw[o] as u32 | ((fw[o + 1] as u32) << 8) | ((fw[o + 2] as u32) << 16)
}

impl Wifi {
    /// Tracks the channel from RF writes that match the firmware's per-channel
    /// RF values: a type-2 RF (firmware[040h] != 3) gets two writes per channel
    /// from firmware[0F2h + (ch-1)*6] (GBATEK "Change Channels"); the first,
    /// RF[05h], differs on every channel.
    pub fn note_rf_write(&mut self, index: usize, data: u32) {
        if self.firmware.len() < 0x200 || self.firmware[0x40] == 3 {
            return;
        }
        for ch in 1..15usize {
            let e = fw24(&self.firmware, 0xF2 + (ch - 1) * 6);
            if e != 0 && e != 0xFFFFFF && (e >> 18) as usize == index && (e & 0x3FFFF) == data {
                self.channel = ch as isize;
                return;
            }
        }
    }
}

pub fn bb_writable(i: usize) -> bool {
    (0x01..=0x0C).contains(&i)
        || (0x13..=0x15).contains(&i)
        || (0x1B..=0x26).contains(&i)
        || (0x28..=0x4C).contains(&i)
        || (0x4E..=0x5C).contains(&i)
        || (0x62..=0x63).contains(&i)
        || i == 0x65
        || (0x67..=0x68).contains(&i)
}

impl Wifi {
    pub fn bb_transfer(&mut self, cnt: u16) {
        let i = (cnt & 0xFF) as usize;
        match cnt >> 12 {
            5 => {
                if bb_writable(i) {
                    self.bb[i] = self.reg(0x15A) as u8;
                }
            }
            6 => *self.reg_mut(0x15C) = self.bb[i] as u16,
            _ => {}
        }
    }

    pub fn rf_transfer(&mut self) {
        let d2 = self.reg(0x17C);
        let d1 = self.reg(0x17E);
        if (self.reg(0x184) & 0x100) != 0 {
            // type 3: command in DATA2 bits 0-3, index/data in DATA1
            let i = ((d1 >> 8) & 0x3F) as usize;
            match d2 & 0xF {
                5 => self.rf[i] = (d1 & 0xFF) as u32,
                6 => *self.reg_mut(0x17E) = (d1 & 0xFF00) | (self.rf[i] & 0xFF) as u16,
                _ => {}
            }
        } else {
            let i = ((d2 >> 2) & 0x1F) as usize;
            if (d2 & 0x80) == 0 {
                self.rf[i] = (((d2 & 3) as u32) << 16) | d1 as u32;
                let data = self.rf[i];
                self.note_rf_write(i, data);
            } else {
                *self.reg_mut(0x17E) = (self.rf[i] & 0xFFFF) as u16;
                *self.reg_mut(0x17C) = (d2 & !3u16) | ((self.rf[i] >> 16) & 3) as u16;
            }
        }
    }

    // ---------------------------------------------------------------------------
    // Register ports

    /// X = (X and 1) xor (X rol 1) in 11 bits at the bus clock; a read returns
    /// the value latched at the previous read (GBATEK W_RANDOM).
    pub fn step_random(&mut self, sched: &NdsScheduler) {
        let steps = ((sched.now - self.random_at) / 2) % 0x5FD;
        self.random_at = sched.now;
        let mut x = self.random;
        for _ in 0..steps {
            x = (x & 1) ^ (((x << 1) | (x >> 10)) & 0x7FF);
        }
        self.random = x;
    }

    pub fn read16_raw(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, a: u32) -> u16 {
        let r = a & 0x7FFF;
        if r >= 0x4000 {
            // 0x4000-0x5FFF: wifi RAM; 0x6000-0x7FFF unused (Assumed: reads FFFFh)
            return if r < 0x6000 { self.ram[((r - 0x4000) >> 1) as usize] } else { 0xFFFF };
        }
        let o = (a & 0x0FFE) as usize;
        let result: u16;
        match o {
            0x000 => result = 0x1440, // W_ID (DS)
            0x044 => {
                result = self.random;
                self.step_random(sched);
            }
            0x060 => {
                // W_RXBUF_RD_DATA: read and advance, wrapping END -> BEGIN, then the gap
                // (GBATEK W_RXBUF_GAP)
                let ra = self.reg(0x058) as usize;
                result = self.ram[(ra >> 1) & 0xFFF];
                let mut na = (ra + 2) & 0x1FFE;
                if na == (self.reg(0x052) & 0x1FFE) as usize {
                    na = (self.reg(0x050) & 0x1FFE) as usize;
                }
                if na == self.reg(0x062) as usize {
                    na = (na + 2 * self.reg(0x064) as usize) & 0x1FFE;
                }
                *self.reg_mut(0x058) = na as u16;
                if self.reg(0x05C) > 0 {
                    *self.reg_mut(0x05C) = self.reg(0x05C) - 1;
                    if self.reg(0x05C) == 0 {
                        self.set_if(irq, 1u16 << 9);
                    }
                }
            }
            0x078 => result = self.reg(0x068), // mirror of W_TXBUF_WR_ADDR
            0x0F8 | 0x0FA | 0x0FC | 0x0FE => {
                result = ((self.us_now(sched) >> ((o - 0x0F8) * 8)) & 0xFFFF) as u16;
            }
            0x118 => result = self.cmd_count(sched),
            0x1B0..=0x1BE | 0x1C0 | 0x1C4 | 0x1D0..=0x1DE => {
                // statistics and multiplay error counters clear when read (GBATEK)
                result = self.reg(o);
                *self.reg_mut(o) = 0;
                if o <= 0x1BE {
                    for (n, ba) in RXSTAT_BYTES.iter().enumerate() {
                        if (ba & !1) == o {
                            *self.reg_mut(0x1AC) = self.reg(0x1AC) & !(1u16 << n);
                        }
                    }
                }
            }
            _ => result = self.reg(o),
        }
        result
    }

    pub fn read16(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, a: u32) -> u16 {
        self.read16_raw(sched, irq, a)
    }

    pub fn write16(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, a: u32, v: u16) {
        let r = a & 0x7FFF;
        if r >= 0x4000 {
            if r < 0x6000 {
                self.ram[((r - 0x4000) >> 1) as usize] = v;
            }
            return;
        }
        let o = (a & 0x0FFE) as usize;
        let old = self.reg(o);
        match o {
            0x004 => {
                *self.reg_mut(o) = (old & !0x9FFFu16) | (v & 0x9FFF);
                if (v & 1) != 0 && (old & 1) == 0 {
                    *self.reg_mut(0x034) = 2;
                    *self.reg_mut(0x19C) = 0x0046;
                    *self.reg_mut(0x214) = 9;
                    *self.reg_mut(0x27C) = 5;
                } else if (v & 1) == 0 && (old & 1) != 0 {
                    *self.reg_mut(0x27C) = 0x000A;
                }
                if (v & 0x2000) != 0 {
                    for r in [0x056, 0x0C0, 0x0C4, 0x1A4] {
                        *self.reg_mut(r) = 0;
                    }
                    *self.reg_mut(0x278) = 0x000F;
                }
                if (v & 0x4000) != 0 {
                    for r in MODE_RST14 {
                        *self.reg_mut(r) = reset_value(r);
                    }
                    self.short_preamble = false;
                }
                self.start_tx(sched);
            }
            0x010 => {
                *self.reg_mut(o) = old & !v;
                self.update_irq(irq);
            }
            0x012 => {
                *self.reg_mut(o) = v;
                self.update_irq(irq);
            }
            0x21C => self.set_if(irq, v),
            0x030 => {
                *self.reg_mut(o) = (old & !0xFF0Eu16) | (v & 0xFF0E);
                if (v & 1) != 0 {
                    *self.reg_mut(0x054) = self.reg(0x056);
                }
                if (v & 0x80) != 0 {
                    *self.reg_mut(0x098) = self.reg(0x094);
                    *self.reg_mut(0x094) = 0;
                }
            }
            0x036 => {
                *self.reg_mut(o) = v & 3;
                self.latch_counter(sched);
            }
            0x03C => {
                *self.reg_mut(o) = (old & !2u16) | (v & 2);
                if (v & 2) != 0 && (self.reg(0x036) & 1) == 0 {
                    // queued power-up; applied at once (Assumed: no measured delay), the
                    // RF then listening (Assumed: RX.ON, which drivers wait for)
                    *self.reg_mut(o) = self.reg(o) & !0x0302u16;
                    if self.tx_src < 0 {
                        self.wake_rx();
                    }
                    self.set_if(irq, 1u16 << 11);
                    self.start_tx(sched);
                }
            }
            0x040 => {
                *self.reg_mut(o) = v & 0x8001;
                if (v & 0x8000) != 0 {
                    if (v & 1) != 0 {
                        *self.reg_mut(0x03C) = self.reg(0x03C) | 0x0200;
                        *self.reg_mut(0x034) = 2;
                        *self.reg_mut(0x0B0) = 0;
                        *self.reg_mut(0x19C) = 0x0046;
                        *self.reg_mut(0x214) = 9;
                    } else {
                        *self.reg_mut(0x03C) = self.reg(0x03C) & !0x0200u16;
                    }
                }
            }
            0x070 => {
                // W_TXBUF_WR_DATA: store and advance
                let wa = self.reg(0x068) as usize;
                self.ram[(wa >> 1) & 0xFFF] = v;
                let mut na = (wa + 2) & 0x1FFE;
                if na == self.reg(0x074) as usize {
                    na = (na + 2 * self.reg(0x076) as usize) & 0x1FFE;
                }
                *self.reg_mut(0x068) = na as u16;
                if self.reg(0x06C) > 0 {
                    *self.reg_mut(0x06C) = self.reg(0x06C) - 1;
                    if self.reg(0x06C) == 0 {
                        self.set_if(irq, 1u16 << 8);
                    }
                }
            }
            0x0AC => {
                *self.reg_mut(0x0B0) = self.reg(0x0B0) & !(v & 0xF);
            }
            0x0AE => {
                *self.reg_mut(0x0B0) = self.reg(0x0B0) | (v & 0xF);
                self.start_tx(sched);
            }
            0x0B4 => {
                for (bit, r) in [(0, 0x0A0), (1, 0x090), (2, 0x0A4), (3, 0x0A8), (6, 0x098), (7, 0x094)] {
                    if (v & (1u16 << bit)) != 0 {
                        *self.reg_mut(r) = self.reg(r) & 0x7FFF;
                    }
                }
            }
            0x090 => {
                // bit 15 only sticks while W_CMD_COUNT is running (GBATEK W_TXBUF_CMD)
                *self.reg_mut(o) = if self.cmd_count(sched) == 0 { v & 0x7FFF } else { v };
                self.start_tx(sched);
            }
            0x0A0 | 0x0A4 | 0x0A8 => {
                *self.reg_mut(o) = v;
                self.start_tx(sched);
            }
            0x0BC => {
                *self.reg_mut(o) = v & 3;
                self.short_preamble = (v & 4) != 0;
            }
            0x0E8 => {
                *self.reg_mut(o) = v & 1;
                self.latch_counter(sched);
            }
            0x0EA => {
                *self.reg_mut(o) = v & 1;
                if (v & 2) != 0 {
                    self.beacon_irq(sched, irq, true);
                }
            }
            0x0EE => {
                self.latch_cmd_count(sched);
                *self.reg_mut(o) = v & 1;
            }
            0x118 => {
                *self.reg_mut(o) = v;
                self.cmd_count_at = sched.now;
            }
            0x0F8 | 0x0FA | 0x0FC | 0x0FE => {
                let sh = ((o - 0x0F8) * 8) as u64;
                let cur = self.us_now(sched);
                self.us_base = (cur & !(0xFFFFu64 << sh)) | ((v as u64) << sh);
                self.us_base_at = sched.now;
                self.latch_counter(sched);
            }
            0x158 => {
                *self.reg_mut(o) = v;
                self.bb_transfer(v);
            }
            0x17C => {
                *self.reg_mut(o) = v;
                self.rf_transfer();
            }
            _ => {
                let m = self.masks[o >> 1];
                *self.reg_mut(o) = (old & !m) | (v & m);
            }
        }
    }
}
