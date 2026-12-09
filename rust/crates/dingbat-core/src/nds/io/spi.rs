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

pub fn user_settings_offset(s: &Spi) -> isize {
    let o = (s.firmware[0x20] as isize | ((s.firmware[0x21] as isize) << 8)) * 8;
    if o <= 0 || o + 0x200 > s.firmware.len() as isize { 0x3FE00 } else { o }
}

pub fn settings_crc_ok(s: &Spi, a: isize) -> bool {
    let mut crc = 0xFFFFu16;
    for i in a..a + 0x70 {
        crc = crc ^ s.firmware[i as usize] as u16;
        for _ in 0..=7 {
            crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u16 } else { crc >> 1 };
        }
    }
    crc == (s.firmware[(a + 0x72) as usize] as u16 | ((s.firmware[(a + 0x73) as usize] as u16) << 8))
}

pub fn user_settings(s: &Spi) -> isize {
    let a = user_settings_offset(s);
    let b = a + 0x100;
    let oka = settings_crc_ok(s, a);
    let okb = settings_crc_ok(s, b);
    if oka != okb {
        return if okb { b } else { a };
    }
    let ca = s.firmware[(a + 0x70) as usize] as isize & 0x7F;
    let cb = s.firmware[(b + 0x70) as usize] as isize & 0x7F;
    if ((ca + 1) & 0x7F) == cb { b } else { a }
}

/// PORT: Nim's `set_sched(s, sched)` without the cursor: the fresh mic and
/// the backlight level. nds.rs's new_nds calls it where Nim does.
pub fn set_sched(s: &mut Spi) {
    s.mic = mic::new_mic();
    // DS-Lite backlight level as the firmware leaves it: user settings 0x64
    // bits 4-5; that the boot applies it is Assumed.
    s.bl_level = (s.firmware[(user_settings(s) + 0x64) as usize] >> 4) & 3;
}

#[inline]
pub fn now(_s: &Spi, sched: &mut NdsScheduler) -> i64 {
    sched.now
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

pub fn touch_adc(s: &Spi, input: &mut Input, channel: isize) -> u16 {
    if !input.touching {
        return if channel == 1 { 0xFFFu16 } else { 0 };
    }
    let u = user_settings(s);
    let rd16 = |o: isize| -> isize {
        s.firmware[(u + o) as usize] as isize | ((s.firmware[(u + o + 1) as usize] as isize) << 8)
    };
    let adc_x1 = rd16(0x58) & 0xFFF;
    let adc_y1 = rd16(0x5A) & 0xFFF;
    let scr_x1 = s.firmware[(u + 0x5C) as usize] as isize;
    let scr_y1 = s.firmware[(u + 0x5D) as usize] as isize;
    let adc_x2 = rd16(0x5E) & 0xFFF;
    let adc_y2 = rd16(0x60) & 0xFFF;
    let scr_x2 = s.firmware[(u + 0x62) as usize] as isize;
    let scr_y2 = s.firmware[(u + 0x63) as usize] as isize;
    let v = if channel == 5 {
        lerp(input.touch_x, scr_x1, scr_x2, adc_x1, adc_x2)
    } else {
        lerp(input.touch_y, scr_y1, scr_y2, adc_y1, adc_y2)
    };
    v.clamp(0, 0xFFF) as u16
}

pub fn touch_z(s: &Spi, input: &mut Input, channel: isize) -> u16 {
    if !input.touching {
        return if channel == 3 { 0u16 } else { 0xFFFu16 };
    }
    let rx = PLATE_X as i64 * touch_adc(s, input, 5) as i64; // x 4096
    let ry = PLATE_Y as i64 * (4096 - touch_adc(s, input, 1) as isize) as i64;
    let rt = R_TOUCH as i64 * 4096;
    let total = rx + ry + rt;
    let v = if channel == 3 { 4096 * rx / total } else { 4096 * (rx + rt) / total };
    v.clamp(0, 0xFFF) as u16
}

pub fn mic_adc(s: &mut Spi, sched: &mut NdsScheduler) -> u16 {
    if (s.mic_amp & 1) == 0 {
        return 0x800;
    }
    let v = 0x800 + (mic::sample(&mut s.mic, sched) << ((s.mic_gain & 3) as isize)) / 128;
    v.clamp(0, 0xFFF) as u16
}

pub fn tsc_convert(s: &mut Spi, sched: &mut NdsScheduler, input: &mut Input, control: u8) -> u16 {
    let channel = ((control >> 4) & 7) as isize;
    let single = (control & 4) != 0;
    match channel {
        1 | 5 => touch_adc(s, input, channel),
        3 | 4 => touch_z(s, input, channel),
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
                mic_adc(s, sched)
            } else {
                0u16
            }
        }
        _ => 0u16, // 2: battery input, grounded on the DS
    }
}

pub fn tsc_byte_in(s: &mut Spi, sched: &mut NdsScheduler, input: &mut Input, v: u8) -> u8 {
    let bits: isize = if s.tsc_8bit { 8 } else { 12 };
    let result = match s.tsc_byte {
        1 => ((s.tsc_value >> (bits - 7)) & 0xFF) as u8,
        2 => ((s.tsc_value << (15 - bits)) & 0xFF) as u8,
        _ => 0u8,
    };
    s.tsc_byte += 1;
    if (v & 0x80) != 0 {
        let mut r = tsc_convert(s, sched, input, v);
        s.tsc_8bit = (v & 8) != 0;
        if s.tsc_8bit {
            r = r >> 4;
        }
        s.tsc_value = r;
        s.tsc_byte = 1;
        // power-down bits 0-1: /PENIRQ is enabled in modes 0 and 2; EXTKEYIN
        // bit 6 is that pin
        input.penirq_enabled = (v & 1) == 0;
    }
    result
}

// --- firmware flash -----------------------------------------------------------

pub fn flash_erase(s: &mut Spi, a: u32, size: u32) {
    let base = (a & !(size - 1) & 0x3FFFF) as isize;
    for i in 0..size as isize {
        s.firmware[(base + i) as usize] = 0xFF;
    }
}

#[inline]
pub fn flash_busy(s: &Spi, sched: &mut NdsScheduler) -> bool {
    now(s, sched) < s.wip_until
}

pub fn flash_byte(s: &mut Spi, sched: &mut NdsScheduler, v: u8) -> u8 {
    let mut result: u8 = 0;
    match s.fstate {
        fsIdle => {
            if s.deep_power_down {
                if v == 0xAB {
                    s.deep_power_down = false;
                }
                s.fstate = fsOther;
                return 0;
            }
            if flash_busy(s, sched) && v != 0x05 {
                s.fstate = fsOther;
                return 0;
            }
            match v {
                0x03 | 0x0B | 0x0A | 0x02 | 0xDB | 0xD8 => {
                    s.fstate = fsAddr;
                    s.faddr = 0;
                    s.faddr_bytes = 0;
                    s.fcmd = v;
                    s.fid_idx = if v == 0x0B { 1 } else { 0 }; // fast read: one dummy byte
                    s.fwrote = false;
                }
                0x05 => s.fstate = fsStatus,
                0x9F => {
                    s.fstate = fsId;
                    s.fid_idx = 0;
                }
                0x06 => s.write_enable = true,
                0x04 => s.write_enable = false,
                0xB9 => {
                    s.deep_power_down = true;
                    s.fstate = fsOther;
                }
                _ => s.fstate = fsOther, // release from deep power-down: no reply
            }
        }
        fsAddr => {
            s.faddr = (s.faddr << 8) | v as u32;
            s.faddr_bytes += 1;
            if s.faddr_bytes == 3 {
                match s.fcmd {
                    0x03 | 0x0B => s.fstate = fsRead,
                    0x0A | 0x02 => s.fstate = if s.write_enable { fsWrite } else { fsOther },
                    0xDB | 0xD8 => s.fstate = if s.write_enable { fsErase } else { fsOther },
                    _ => s.fstate = fsOther,
                }
            }
        }
        fsRead => {
            if s.fid_idx > 0 {
                s.fid_idx -= 1;
                return 0;
            }
            result = s.firmware[(s.faddr & 0x3FFFF) as usize];
            s.faddr += 1;
        }
        fsWrite => {
            // page write (0A) replaces, page program (02) can only clear bits; both
            // wrap inside the 256-byte page
            let i = (s.faddr & 0x3FFFF) as usize;
            s.firmware[i] = if s.fcmd == 0x02 { s.firmware[i] & v } else { v };
            s.faddr = (s.faddr & !0xFFu32) | ((s.faddr + 1) & 0xFF);
            s.fwrote = true;
        }
        fsErase => s.fstate = fsOther, // a byte past the address: not an erase
        fsStatus => {
            // WEL (bit 1) stays set until the write/erase it allowed has finished
            let busy = flash_busy(s, sched);
            result = (if s.write_enable || busy { 2u8 } else { 0u8 }) | (if busy { 1u8 } else { 0u8 });
        }
        fsId => {
            const ID: [u8; 3] = [0x20u8, 0x40, 0x12];
            result = if s.fid_idx < 3 { ID[s.fid_idx as usize] } else { 0 };
            s.fid_idx += 1;
        }
        fsOther => {}
    }
    result
}

pub fn flash_deselect(s: &mut Spi, sched: &mut NdsScheduler) {
    match s.fstate {
        fsWrite => {
            if s.fwrote {
                s.wip_until = now(s, sched) + (if s.fcmd == 0x0A { FLASH_PW_CYCLES } else { FLASH_PP_CYCLES });
                s.firmware_dirty = true;
            }
            s.write_enable = false;
        }
        fsErase => {
            let sector = s.fcmd == 0xD8;
            let faddr = s.faddr;
            flash_erase(s, faddr, if sector { 0x10000u32 } else { 0x100u32 });
            s.firmware_dirty = true;
            s.wip_until = now(s, sched) + (if sector { FLASH_SE_CYCLES } else { FLASH_PE_CYCLES });
            s.write_enable = false;
        }
        _ => {}
    }
    s.fstate = fsIdle;
}

// --- power manager ------------------------------------------------------------

pub fn pm_reg(s: &Spi, index: isize) -> isize {
    if s.pm_lite { core::cmp::min(index & 7, 4) } else { index & 3 }
}

pub fn pm_read(s: &Spi, reg: isize) -> u8 {
    match reg {
        0 => s.pm_ctrl & (if s.pm_lite { 0x7Du8 } else { 0x7Fu8 }), // Lite: no mute bit
        1 => {
            if s.battery_low {
                1u8
            } else {
                0u8
            }
        }
        2 => s.mic_amp & 1,
        3 => s.mic_gain & 3,
        _ => {
            // register 4: bits 4-7 read 4; forced maximum on external power reads 3
            let level = if s.bl_force_max && s.ext_power { 3u8 } else { s.bl_level };
            0x40u8 | level | (if s.bl_force_max { 4u8 } else { 0u8 }) | (if s.ext_power { 8u8 } else { 0u8 })
        }
    }
}

pub fn pm_write(s: &mut Spi, reg: isize, v: u8) {
    match reg {
        0 => {
            s.pm_ctrl = v & 0x7F;
            if (v & 0x40) != 0 {
                s.power_off = true;
            }
        }
        1 => {} // battery status is read-only
        2 => s.mic_amp = v & 1,
        3 => s.mic_gain = v & 3,
        _ => {
            s.bl_level = v & 3;
            s.bl_force_max = (v & 4) != 0;
        }
    }
}

pub fn pm_byte(s: &mut Spi, v: u8) -> u8 {
    let mut result: u8 = 0;
    if s.pm_index < 0 {
        s.pm_index = v as isize;
        return 0;
    }
    let reg = pm_reg(s, s.pm_index & 0x7F);
    if (s.pm_index & 0x80) != 0 {
        result = pm_read(s, reg);
    } else {
        pm_write(s, reg, v);
    }
    s.pm_index = -1;
    result
}

pub fn backlight(s: &Spi, top: bool) -> bool {
    (s.pm_ctrl & (if top { 8u8 } else { 4u8 })) != 0
}

// --- the bus --------------------------------------------------------------------

pub fn deselect(s: &mut Spi, sched: &mut NdsScheduler) {
    if s.selected == 1 {
        flash_deselect(s, sched);
    }
    s.selected = -1;
}

pub fn device_byte(s: &mut Spi, sched: &mut NdsScheduler, input: &mut Input, dev: isize, v: u8) -> u8 {
    match dev {
        0 => pm_byte(s, v),
        1 => flash_byte(s, sched, v),
        2 => tsc_byte_in(s, sched, input, v),
        _ => 0,
    }
}

pub fn transfer_end(s: &mut Spi, sched: &mut NdsScheduler, irq: &mut IrqCtl) {
    if !s.in_flight {
        return;
    }
    s.in_flight = false;
    s.data_out = s.pending;
    if !s.hold_at_start {
        deselect(s, sched);
    }
    if (s.cnt & 0x4000) != 0 {
        irq::raise_irq(irq, irqSpi);
    }
}

pub fn busy(s: &mut Spi, sched: &mut NdsScheduler, irq: &mut IrqCtl) -> bool {
    if sched.now < s.busy_until {
        return true;
    }
    if s.in_flight {
        transfer_end(s, sched, irq);
    }
    false
}

pub fn write_cnt(s: &mut Spi, sched: &mut NdsScheduler, irq: &mut IrqCtl, v: u32, mask: u32) {
    let _ = busy(s, sched, irq); // deliver a finished transfer first
    let m = (mask & 0xFFFF) as u16;
    s.cnt = (s.cnt & !m) | (v as u16 & m & 0xCF03);
    if (s.cnt & 0x8000) == 0 {
        deselect(s, sched);
    }
}

pub fn write_data(s: &mut Spi, sched: &mut NdsScheduler, irq: &mut IrqCtl, input: &mut Input, v: u8) {
    if (s.cnt & 0x8000) == 0 || busy(s, sched, irq) {
        return;
    }
    let dev = ((s.cnt >> 8) & 3) as isize;
    if s.selected != dev {
        // chip select edge: reset the device's command state
        if s.selected == 1 {
            flash_deselect(s, sched);
        }
        s.selected = dev;
        s.fstate = fsIdle;
        s.pm_index = -1;
        s.tsc_byte = 0;
    }
    s.pending = device_byte(s, sched, input, dev, v);
    let wide = (s.cnt & 0x400) != 0;
    if wide {
        // bugged 16-bit mode: two bytes move (the second sends 0, Assumed) and
        // only the second reply reaches SPIDATA
        s.pending = device_byte(s, sched, input, dev, 0);
    }
    s.hold_at_start = (s.cnt & 0x800) != 0;
    s.in_flight = true;
    // PORT: `if s.sched == nil: transfer_end; return` is dead in a machine.
    const HZ: [i64; 4] = [4_000_000i64, 2_000_000, 1_000_000, 512 * 1024];
    let bits = if wide { 16i64 } else { 8i64 };
    let hz = HZ[(s.cnt & 3) as usize];
    s.busy_until = sched.now + (bits * sched::MASTER_HZ as i64 + hz - 1) / hz;
    sched::schedule(sched, s.busy_until, evSpi);
}

pub fn read_reg(s: &mut Spi, sched: &mut NdsScheduler, irq: &mut IrqCtl, _offset: u32) -> u32 {
    let busy = if busy(s, sched, irq) { 0x80u32 } else { 0 };
    s.cnt as u32 | busy | ((s.data_out as u32) << 16)
}
