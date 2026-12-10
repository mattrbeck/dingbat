//! Port of src/dingbat/nds/io/spi.nim.
//!
//! PORT: the `sched`, `irq` (n.irq7) and `input` cursors are parameters, in
//! that order, on every proc that uses them directly or through a callee.
//! Nim's `s.sched == nil` ("no time passes", before set_sched) does not
//! occur in a machine: `s.sched != nil` is true.

use crate::nds::*;

// Firmware flash busy times, GBATEK "DS Firmware Serial Flash Memory"
// (typical figures): page write 11 ms, page program 1.2 ms, page erase
// 10 ms, sector erase 1 s.
pub const FLASH_PW_CYCLES: i64 = sched::MASTER_HZ as i64 * 11 / 1000;
pub const FLASH_PP_CYCLES: i64 = sched::MASTER_HZ as i64 * 12 / 10000;
pub const FLASH_PE_CYCLES: i64 = sched::MASTER_HZ as i64 * 10 / 1000;
pub const FLASH_SE_CYCLES: i64 = sched::MASTER_HZ as i64;
// TSC2046 temperature diodes: 738 and 881 in 12 bits at 25 C (Assumed room temperature).
pub const TSC_TEMP0: u16 = 738;
pub const TSC_TEMP1: u16 = 881;
// Touch pressure: plate and contact resistances in ohms, Assumed.
pub const PLATE_X: isize = 400;
pub const PLATE_Y: isize = 400;
pub const R_TOUCH: isize = 1000;

pub fn new_spi(firmware: Vec<u8>) -> Spi {
    // PORT: the `irq` and `input` cursors are dropped (parameters).
    let mut result = Spi { firmware, selected: -1, pm_index: -1, ..Spi::default() };
    result.pm_ctrl = 0x0D; // sound amp, both backlights
    if result.firmware.len() < 256 * 1024 {
        result.firmware.resize(256 * 1024, 0);
    }
    // Firmware header 0x1D, console type: 20h DS-Lite, 63h iQue DS-Lite, 57h DSi.
    result.pm_lite = [0x20u8, 0x63, 0x57].contains(&result.firmware[0x1D]);
    result.mic = mic::new_mic();
    result
}

impl Spi {
    pub fn user_settings_offset(&self) -> isize {
        let o = (self.firmware[0x20] as isize | ((self.firmware[0x21] as isize) << 8)) * 8;
        if o <= 0 || o + 0x200 > self.firmware.len() as isize { 0x3FE00 } else { o }
    }

    pub fn settings_crc_ok(&self, a: isize) -> bool {
        let mut crc = 0xFFFFu16;
        for i in a..a + 0x70 {
            crc = crc ^ self.firmware[i as usize] as u16;
            for _ in 0..=7 {
                crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u16 } else { crc >> 1 };
            }
        }
        crc == (self.firmware[(a + 0x72) as usize] as u16 | ((self.firmware[(a + 0x73) as usize] as u16) << 8))
    }

    pub fn user_settings(&self) -> isize {
        let a = self.user_settings_offset();
        let b = a + 0x100;
        let oka = self.settings_crc_ok(a);
        let okb = self.settings_crc_ok(b);
        if oka != okb {
            return if okb { b } else { a };
        }
        let ca = self.firmware[(a + 0x70) as usize] as isize & 0x7F;
        let cb = self.firmware[(b + 0x70) as usize] as isize & 0x7F;
        if ((ca + 1) & 0x7F) == cb { b } else { a }
    }

    /// PORT: Nim's `set_sched(s, sched)` without the cursor: the fresh mic and
    /// the backlight level. nds.rs's new_nds calls it where Nim does.
    pub fn set_sched(&mut self) {
        self.mic = mic::new_mic();
        // DS-Lite backlight level as the firmware leaves it: user settings 0x64
        // bits 4-5; that the boot applies it is Assumed.
        self.bl_level = (self.firmware[(self.user_settings() + 0x64) as usize] >> 4) & 3;
    }

    #[inline]
    pub fn now(&self, sched: &mut NdsScheduler) -> i64 {
        sched.now
    }
}

// --- touchscreen controller -------------------------------------------------

pub fn lerp(p: isize, s1: isize, s2: isize, a1: isize, a2: isize) -> isize {
    // The centre of pixel p's ADC span, the calibration points' screen
    // values taken as pixel numbers.
    if s2 == s1 {
        return a1;
    }
    a1 + ((2 * (p - s1) + 1) * (a2 - a1)) / (2 * (s2 - s1))
}

impl Spi {
    pub fn touch_adc(&self, input: &mut Input, channel: isize) -> u16 {
        if !input.touching {
            return if channel == 1 { 0xFFFu16 } else { 0 };
        }
        let u = self.user_settings();
        let rd16 = |o: isize| -> isize {
            self.firmware[(u + o) as usize] as isize | ((self.firmware[(u + o + 1) as usize] as isize) << 8)
        };
        let adc_x1 = rd16(0x58) & 0xFFF;
        let adc_y1 = rd16(0x5A) & 0xFFF;
        let scr_x1 = self.firmware[(u + 0x5C) as usize] as isize;
        let scr_y1 = self.firmware[(u + 0x5D) as usize] as isize;
        let adc_x2 = rd16(0x5E) & 0xFFF;
        let adc_y2 = rd16(0x60) & 0xFFF;
        let scr_x2 = self.firmware[(u + 0x62) as usize] as isize;
        let scr_y2 = self.firmware[(u + 0x63) as usize] as isize;
        let v = if channel == 5 {
            lerp(input.touch_x, scr_x1, scr_x2, adc_x1, adc_x2)
        } else {
            lerp(input.touch_y, scr_y1, scr_y2, adc_y1, adc_y2)
        };
        v.clamp(0, 0xFFF) as u16
    }

    pub fn touch_z(&self, input: &mut Input, channel: isize) -> u16 {
        if !input.touching {
            return if channel == 3 { 0u16 } else { 0xFFFu16 };
        }
        let rx = PLATE_X as i64 * self.touch_adc(input, 5) as i64; // x 4096
        let ry = PLATE_Y as i64 * (4096 - self.touch_adc(input, 1) as isize) as i64;
        let rt = R_TOUCH as i64 * 4096;
        let total = rx + ry + rt;
        let v = if channel == 3 { 4096 * rx / total } else { 4096 * (rx + rt) / total };
        v.clamp(0, 0xFFF) as u16
    }

    pub fn mic_adc(&mut self, sched: &mut NdsScheduler) -> u16 {
        if (self.mic_amp & 1) == 0 {
            return 0x800;
        }
        let v = 0x800 + (self.mic.sample(sched) << ((self.mic_gain & 3) as isize)) / 128;
        v.clamp(0, 0xFFF) as u16
    }

    pub fn tsc_convert(&mut self, sched: &mut NdsScheduler, input: &mut Input, control: u8) -> u16 {
        let channel = ((control >> 4) & 7) as isize;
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
            6 => {
                if single {
                    self.mic_adc(sched)
                } else {
                    0u16
                }
            }
            _ => 0u16, // 2: battery input, grounded on the DS
        }
    }

    pub fn tsc_byte_in(&mut self, sched: &mut NdsScheduler, input: &mut Input, v: u8) -> u8 {
        let bits: isize = if self.tsc_8bit { 8 } else { 12 };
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
                r = r >> 4;
            }
            self.tsc_value = r;
            self.tsc_byte = 1;
            // power-down bits 0-1: /PENIRQ is enabled in modes 0 and 2; EXTKEYIN
            // bit 6 is that pin
            input.penirq_enabled = (v & 1) == 0;
        }
        result
    }

    // --- firmware flash -----------------------------------------------------------

    pub fn flash_erase(&mut self, a: u32, size: u32) {
        let base = (a & !(size - 1) & 0x3FFFF) as isize;
        for i in 0..size as isize {
            self.firmware[(base + i) as usize] = 0xFF;
        }
    }

    #[inline]
    pub fn flash_busy(&self, sched: &mut NdsScheduler) -> bool {
        self.now(sched) < self.wip_until
    }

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
            _ => {}
        }
        self.fstate = fsIdle;
    }

    // --- power manager ------------------------------------------------------------

    pub fn pm_reg(&self, index: isize) -> isize {
        if self.pm_lite { core::cmp::min(index & 7, 4) } else { index & 3 }
    }

    pub fn pm_read(&self, reg: isize) -> u8 {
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

    pub fn pm_write(&mut self, reg: isize, v: u8) {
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
        let mut result: u8 = 0;
        if self.pm_index < 0 {
            self.pm_index = v as isize;
            return 0;
        }
        let reg = self.pm_reg(self.pm_index & 0x7F);
        if (self.pm_index & 0x80) != 0 {
            result = self.pm_read(reg);
        } else {
            self.pm_write(reg, v);
        }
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
            irq.raise_irq(irqSpi);
        }
    }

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
        // PORT: `if s.sched == nil: transfer_end; return` is dead in a machine.
        const HZ: [i64; 4] = [4_000_000i64, 2_000_000, 1_000_000, 512 * 1024];
        let bits = if wide { 16i64 } else { 8i64 };
        let hz = HZ[(self.cnt & 3) as usize];
        self.busy_until = sched.now + (bits * sched::MASTER_HZ as i64 + hz - 1) / hz;
        sched::schedule(sched, self.busy_until, evSpi);
    }

    pub fn read_reg(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, _offset: u32) -> u32 {
        let busy = if self.busy(sched, irq) { 0x80u32 } else { 0 };
        self.cnt as u32 | busy | ((self.data_out as u32) << 16)
    }
}
