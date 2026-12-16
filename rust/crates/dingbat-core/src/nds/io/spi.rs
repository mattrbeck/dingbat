//! The ARM7's SPI bus: SPICNT 0x40001C0, SPIDATA 0x40001C2 (GBATEK "DS Serial
//! Peripheral Interface Bus (SPI)"), with the power manager (0), firmware
//! flash (1) and touchscreen controller (2) behind one chip select. The device
//! answers the byte at the transfer's start; only what the CPU sees waits for
//! the end. Timing and the Assumed parts: docs/nds/peripherals.md.

use crate::nds::*;

// Firmware flash busy times, GBATEK "DS Firmware Serial Flash Memory"
// (typical figures): page write 11 ms, page program 1.2 ms, page erase
// 10 ms, sector erase 1 s.
pub const FLASH_PW_CYCLES: i64 = sched::MASTER_HZ * 11 / 1000;
pub const FLASH_PP_CYCLES: i64 = sched::MASTER_HZ * 12 / 10000;
pub const FLASH_PE_CYCLES: i64 = sched::MASTER_HZ * 10 / 1000;
pub const FLASH_SE_CYCLES: i64 = sched::MASTER_HZ;
// TSC2046 temperature diodes (TI SBAS265G, "Temperature Measurement"): TEMP0
// 600 mV at 25 C, TEMP1 - TEMP0 = T / 2.573 mV (T in kelvin); at the DS's 3.33 V
// reference (GBATEK) 738 and 881 in 12 bits at 25 C (Assumed room temperature).
pub const TSC_TEMP0: u16 = 738;
pub const TSC_TEMP1: u16 = 881;
// Touch pressure: plate and contact resistances in ohms, Assumed (GBATEK gives
// the formulas, not the DS panel's values).
pub const PLATE_X: i64 = 400;
pub const PLATE_Y: i64 = 400;
pub const R_TOUCH: i64 = 1000;

impl Spi {
    pub fn new(firmware: Vec<u8>) -> Self {
        let mut result = Spi { firmware, selected: -1, pm_index: -1, ..Spi::default() };
        result.pm_ctrl = 0x0D; // sound amp, both backlights
        if result.firmware.len() < 256 * 1024 {
            result.firmware.resize(256 * 1024, 0);
        }
        // Firmware header 0x1D, console type (GBATEK "DS Firmware Header"): 20h
        // DS-Lite, 63h iQue DS-Lite, 57h DSi: the power managers with register 4
        // (GBATEK "DS Power Management Device").
        result.pm_lite = [0x20u8, 0x63, 0x57].contains(&result.firmware[0x1D]);
        result.mic = Mic::default();
        result
    }
}

impl Spi {
    #[inline]
    fn fw16(&self, a: usize) -> u16 {
        u16::from_le_bytes([self.firmware[a], self.firmware[a + 1]])
    }

    pub fn user_settings_offset(&self) -> usize {
        let o = self.fw16(0x20) as usize * 8;
        if o == 0 || o + 0x200 > self.firmware.len() { 0x3FE00 } else { o }
    }

    pub fn settings_crc_ok(&self, a: usize) -> bool {
        let mut crc = 0xFFFFu16;
        for &b in &self.firmware[a..a + 0x70] {
            crc ^= b as u16;
            for _ in 0..8 {
                crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u16 } else { crc >> 1 };
            }
        }
        crc == self.fw16(a + 0x72)
    }

    /// The current copy (GBATEK "DS Firmware User Settings"): of two valid
    /// ones the one whose update counter (70h) is one more; neither valid: the
    /// first (Assumed).
    pub fn user_settings(&self) -> usize {
        let a = self.user_settings_offset();
        let b = a + 0x100;
        let oka = self.settings_crc_ok(a);
        let okb = self.settings_crc_ok(b);
        if oka != okb {
            return if okb { b } else { a };
        }
        let ca = self.firmware[a + 0x70] & 0x7F;
        let cb = self.firmware[b + 0x70] & 0x7F;
        if ((ca + 1) & 0x7F) == cb { b } else { a }
    }

    /// A fresh mic and the firmware's backlight level.
    pub fn set_sched(&mut self) {
        self.mic = Mic::default();
        // DS-Lite backlight level as the firmware leaves it: user settings 0x64
        // bits 4-5 (GBATEK "DS Firmware User Settings"); that the boot applies
        // it is Assumed.
        self.bl_level = (self.firmware[self.user_settings() + 0x64] >> 4) & 3;
    }

    #[inline]
    pub fn now(&self, sched: &NdsScheduler) -> i64 {
        sched.now
    }
}

// --- touchscreen controller -------------------------------------------------

pub fn lerp(p: isize, s1: isize, s2: isize, a1: isize, a2: isize) -> isize {
    // The centre of pixel p's ADC span, the calibration points' screen
    // values taken as pixel numbers: libnds/calico convert it back to p
    // (touch_test reads 128,96 for a touch at 128,96). GBATEK's formula, with
    // its (scr1 - 1) term, lands half a pixel lower.
    if s2 == s1 {
        return a1;
    }
    a1 + ((2 * (p - s1) + 1) * (a2 - a1)) / (2 * (s2 - s1))
}

impl Spi {
    pub fn touch_adc(&self, input: &Input, channel: u8) -> u16 {
        if !input.touching {
            return if channel == 1 { 0xFFFu16 } else { 0 };
        }
        let u = self.user_settings();
        let adc = |o: usize| (self.fw16(u + o) & 0xFFF) as isize;
        let scr = |o: usize| self.firmware[u + o] as isize;
        let (adc_x1, adc_y1, scr_x1, scr_y1) = (adc(0x58), adc(0x5A), scr(0x5C), scr(0x5D));
        let (adc_x2, adc_y2, scr_x2, scr_y2) = (adc(0x5E), adc(0x60), scr(0x62), scr(0x63));
        let v = if channel == 5 {
            lerp(input.touch_x, scr_x1, scr_x2, adc_x1, adc_x2)
        } else {
            lerp(input.touch_y, scr_y1, scr_y2, adc_y1, adc_y2)
        };
        v.clamp(0, 0xFFF) as u16
    }

    /// Z1 (3) / Z2 (4), GBATEK "Touchscreen Pressure": Y+ at VREF, X- at
    /// ground; Z1 reads the X plate at the contact, Z2 the Y plate. Released,
    /// the X plate sits at ground and the Y plate floats up to VREF.
    pub fn touch_z(&self, input: &Input, channel: u8) -> u16 {
        if !input.touching {
            return if channel == 3 { 0u16 } else { 0xFFFu16 };
        }
        let rx = PLATE_X * self.touch_adc(input, 5) as i64; // x 4096
        let ry = PLATE_Y * (4096 - self.touch_adc(input, 1) as i64);
        let rt = R_TOUCH * 4096;
        let total = rx + ry + rt;
        let v = if channel == 3 { 4096 * rx / total } else { 4096 * (rx + rt) / total };
        v.clamp(0, 0xFFF) as u16
    }

    pub fn mic_adc(&mut self, sched: &mut NdsScheduler) -> u16 {
        if (self.mic_amp & 1) == 0 {
            return 0x800;
        }
        let v = 0x800 + (self.mic.sample(sched) << (self.mic_gain & 3)) / 128;
        v.clamp(0, 0xFFF) as u16
    }

    /// GBATEK "DS Touch Screen Controller (TSC)" channels. Differential mode
    /// (bit 2 = 0) has only X, Y, Z1, Z2; the others read 0 (Assumed).
    pub fn tsc_convert(&mut self, sched: &mut NdsScheduler, input: &Input, control: u8) -> u16 {
        let channel = (control >> 4) & 7;
        let single = (control & 4) != 0;
        match channel {
            1 | 5 => self.touch_adc(input, channel),
            3 | 4 => self.touch_z(input, channel),
            0 => {
                if single {
                    TSC_TEMP0
                } else {
                    0u16
                }
            }
            7 => {
                if single {
                    TSC_TEMP1
                } else {
                    0u16
                }
            }
            6 if single => self.mic_adc(sched),
            _ => 0u16, // 2: battery input, grounded on the DS
        }
    }

    pub fn tsc_byte_in(&mut self, sched: &mut NdsScheduler, input: &mut Input, v: u8) -> u8 {
        let bits: u32 = if self.tsc_8bit { 8 } else { 12 };
        let result = match self.tsc_byte {
            1 => ((self.tsc_value >> (bits - 7)) & 0xFF) as u8,
            2 => ((self.tsc_value << (15 - bits)) & 0xFF) as u8,
            _ => 0u8,
        };
        self.tsc_byte += 1;
        if (v & 0x80) != 0 {
            let mut r = self.tsc_convert(sched, input, v);
            self.tsc_8bit = (v & 8) != 0;
            if self.tsc_8bit {
                r >>= 4;
            }
            self.tsc_value = r;
            self.tsc_byte = 1;
            // power-down bits 0-1: /PENIRQ is enabled in modes 0 and 2 (GBATEK
            // "Power Down Mode"); EXTKEYIN bit 6 is that pin
            input.penirq_enabled = (v & 1) == 0;
        }
        result
    }

    // --- firmware flash -----------------------------------------------------------

    pub fn flash_erase(&mut self, a: u32, size: u32) {
        let base = (a & !(size - 1) & 0x3FFFF) as usize;
        self.firmware[base..base + size as usize].fill(0xFF);
    }

    #[inline]
    pub fn flash_busy(&self, sched: &mut NdsScheduler) -> bool {
        self.now(sched) < self.wip_until
    }

    /// ST M45PE20 (GBATEK "DS Firmware Serial Flash Memory"): a page write,
    /// program or erase runs when chip select drops; while it runs every
    /// command but RDSR is ignored, and deep power-down ignores all but its
    /// release.
    pub fn flash_byte(&mut self, sched: &mut NdsScheduler, v: u8) -> u8 {
        let mut result: u8 = 0;
        match self.fstate {
            fsIdle => {
                if self.deep_power_down {
                    if v == 0xAB {
                        self.deep_power_down = false;
                    }
                    self.fstate = fsOther;
                    return 0;
                }
                if self.flash_busy(sched) && v != 0x05 {
                    self.fstate = fsOther;
                    return 0;
                }
                match v {
                    0x03 | 0x0B | 0x0A | 0x02 | 0xDB | 0xD8 => {
                        self.fstate = fsAddr;
                        self.faddr = 0;
                        self.faddr_bytes = 0;
                        self.fcmd = v;
                        self.fid_idx = if v == 0x0B { 1 } else { 0 }; // fast read: one dummy byte
                        self.fwrote = false;
                    }
                    0x05 => self.fstate = fsStatus,
                    0x9F => {
                        self.fstate = fsId;
                        self.fid_idx = 0;
                    }
                    0x06 => self.write_enable = true,
                    0x04 => self.write_enable = false,
                    0xB9 => {
                        self.deep_power_down = true;
                        self.fstate = fsOther;
                    }
                    _ => self.fstate = fsOther, // release from deep power-down: no reply
                }
            }
            fsAddr => {
                self.faddr = (self.faddr << 8) | v as u32;
                self.faddr_bytes += 1;
                if self.faddr_bytes == 3 {
                    match self.fcmd {
                        0x03 | 0x0B => self.fstate = fsRead,
                        0x0A | 0x02 => self.fstate = if self.write_enable { fsWrite } else { fsOther },
                        0xDB | 0xD8 => self.fstate = if self.write_enable { fsErase } else { fsOther },
                        _ => self.fstate = fsOther,
                    }
                }
            }
            fsRead => {
                if self.fid_idx > 0 {
                    self.fid_idx -= 1;
                    return 0;
                }
                result = self.firmware[(self.faddr & 0x3FFFF) as usize];
                self.faddr += 1;
            }
            fsWrite => {
                // page write (0A) replaces, page program (02) can only clear bits; both
                // wrap inside the 256-byte page
                let i = (self.faddr & 0x3FFFF) as usize;
                self.firmware[i] = if self.fcmd == 0x02 { self.firmware[i] & v } else { v };
                self.faddr = (self.faddr & !0xFFu32) | ((self.faddr + 1) & 0xFF);
                self.fwrote = true;
            }
            fsErase => self.fstate = fsOther, // a byte past the address: not an erase
            fsStatus => {
                // WEL (bit 1) stays set until the write/erase it allowed has finished
                let busy = self.flash_busy(sched);
                result = (if self.write_enable || busy { 2u8 } else { 0u8 }) | (if busy { 1u8 } else { 0u8 });
            }
            fsId => {
                const ID: [u8; 3] = [0x20u8, 0x40, 0x12];
                result = if self.fid_idx < 3 { ID[self.fid_idx as usize] } else { 0 };
                self.fid_idx += 1;
            }
            fsOther => {}
        }
        result
    }

    pub fn flash_deselect(&mut self, sched: &mut NdsScheduler) {
        match self.fstate {
            fsWrite => {
                if self.fwrote {
                    self.wip_until =
                        self.now(sched) + (if self.fcmd == 0x0A { FLASH_PW_CYCLES } else { FLASH_PP_CYCLES });
                    self.firmware_dirty = true;
                }
                self.write_enable = false;
            }
            fsErase => {
                let sector = self.fcmd == 0xD8;
                let faddr = self.faddr;
                self.flash_erase(faddr, if sector { 0x10000u32 } else { 0x100u32 });
                self.firmware_dirty = true;
                self.wip_until = self.now(sched) + (if sector { FLASH_SE_CYCLES } else { FLASH_PE_CYCLES });
                self.write_enable = false;
            }
            fsIdle | fsAddr | fsRead | fsStatus | fsId | fsOther => {}
        }
        self.fstate = fsIdle;
    }

    // --- power manager ------------------------------------------------------------

    /// Old DS: registers 0-3, mirrored through 7Fh. DS-Lite: 0-4, 5-7 mirror
    /// 4, 8-7Fh mirror 0-7 (GBATEK "DS Power Management Device").
    pub fn pm_reg(&self, index: isize) -> u8 {
        (if self.pm_lite { core::cmp::min(index & 7, 4) } else { index & 3 }) as u8
    }

    pub fn pm_read(&self, reg: u8) -> u8 {
        match reg {
            0 => self.pm_ctrl & (if self.pm_lite { 0x7Du8 } else { 0x7Fu8 }), // Lite: no mute bit
            1 => {
                if self.battery_low {
                    1u8
                } else {
                    0u8
                }
            }
            2 => self.mic_amp & 1,
            3 => self.mic_gain & 3,
            _ => {
                // register 4: bits 4-7 read 4; forced maximum on external power reads 3
                let level = if self.bl_force_max && self.ext_power { 3u8 } else { self.bl_level };
                0x40u8 | level | (if self.bl_force_max { 4u8 } else { 0u8 }) | (if self.ext_power { 8u8 } else { 0u8 })
            }
        }
    }

    pub fn pm_write(&mut self, reg: u8, v: u8) {
        match reg {
            0 => {
                self.pm_ctrl = v & 0x7F;
                if (v & 0x40) != 0 {
                    self.power_off = true;
                }
            }
            1 => {} // battery status is read-only
            2 => self.mic_amp = v & 1,
            3 => self.mic_gain = v & 3,
            _ => {
                self.bl_level = v & 3;
                self.bl_force_max = (v & 4) != 0;
            }
        }
    }

    pub fn pm_byte(&mut self, v: u8) -> u8 {
        if self.pm_index < 0 {
            self.pm_index = v as isize;
            return 0;
        }
        let reg = self.pm_reg(self.pm_index & 0x7F);
        let result = if (self.pm_index & 0x80) != 0 {
            self.pm_read(reg)
        } else {
            self.pm_write(reg, v);
            0
        };
        self.pm_index = -1;
        result
    }

    pub fn backlight(&self, top: bool) -> bool {
        (self.pm_ctrl & (if top { 8u8 } else { 4u8 })) != 0
    }

    // --- the bus --------------------------------------------------------------------

    pub fn deselect(&mut self, sched: &mut NdsScheduler) {
        if self.selected == 1 {
            self.flash_deselect(sched);
        }
        self.selected = -1;
    }

    pub fn device_byte(&mut self, sched: &mut NdsScheduler, input: &mut Input, dev: isize, v: u8) -> u8 {
        match dev {
            0 => self.pm_byte(v),
            1 => self.flash_byte(sched, v),
            2 => self.tsc_byte_in(sched, input, v),
            _ => 0,
        }
    }

    pub fn transfer_end(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
        if !self.in_flight {
            return;
        }
        self.in_flight = false;
        self.data_out = self.pending;
        if !self.hold_at_start {
            self.deselect(sched);
        }
        if (self.cnt & 0x4000) != 0 {
            irq.raise_irq(IrqSource::Spi);
        }
    }

    /// An end not yet dispatched as an event is delivered here, so a read
    /// never sees idle with the old reply.
    pub fn busy(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl) -> bool {
        if sched.now < self.busy_until {
            return true;
        }
        if self.in_flight {
            self.transfer_end(sched, irq);
        }
        false
    }

    pub fn write_cnt(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, v: u32, mask: u32) {
        let _ = self.busy(sched, irq); // deliver a finished transfer first
        let m = (mask & 0xFFFF) as u16;
        self.cnt = (self.cnt & !m) | (v as u16 & m & 0xCF03);
        if (self.cnt & 0x8000) == 0 {
            self.deselect(sched);
        }
    }

    pub fn write_data(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, input: &mut Input, v: u8) {
        // A write while a transfer runs is ignored (Assumed).
        if (self.cnt & 0x8000) == 0 || self.busy(sched, irq) {
            return;
        }
        let dev = ((self.cnt >> 8) & 3) as isize;
        if self.selected != dev {
            // chip select edge: reset the device's command state
            if self.selected == 1 {
                self.flash_deselect(sched);
            }
            self.selected = dev;
            self.fstate = fsIdle;
            self.pm_index = -1;
            self.tsc_byte = 0;
        }
        self.pending = self.device_byte(sched, input, dev, v);
        let wide = (self.cnt & 0x400) != 0;
        if wide {
            // bugged 16-bit mode: two bytes move (the second sends 0, Assumed) and
            // only the second reply reaches SPIDATA
            self.pending = self.device_byte(sched, input, dev, 0);
        }
        self.hold_at_start = (self.cnt & 0x800) != 0;
        self.in_flight = true;
        const HZ: [i64; 4] = [4_000_000i64, 2_000_000, 1_000_000, 512 * 1024];
        let bits = if wide { 16i64 } else { 8i64 };
        let hz = HZ[(self.cnt & 3) as usize];
        self.busy_until = sched.now + (bits * sched::MASTER_HZ + hz - 1) / hz;
        sched.schedule(self.busy_until, evSpi);
    }

    pub fn read_reg(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, _offset: u32) -> u32 {
        let busy = if self.busy(sched, irq) { 0x80u32 } else { 0 };
        self.cnt as u32 | busy | ((self.data_out as u32) << 16)
    }
}
