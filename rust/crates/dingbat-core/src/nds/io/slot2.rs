//! Port of src/dingbat/nds/io/slot2.nim.
//!
//! PORT: `Slot2Device` is a Rust enum (types.rs); `case s.dev of
//! SlotGbaCart(c)` -> `match &mut s.dev { SlotGbaCart(c) => .. }`.
//! `set[FlashStateFlag]` is a `u32` mask.

use crate::gba::storage_chip::*;
use crate::nds::*;

pub const EXP_HEADER: [u16; 8] = [0xFFFFu16, 0x0000, 0x2400, 0x2424, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF];
pub const EXP_RAM_BASE: u32 = 0x0100_0000u32;
pub const EXP_RAM_SIZE: isize = 8 * 1024 * 1024;
pub const EXP_LOCK: u32 = 0x0024_0000u32;
pub const EEPROM_READ_BITS: isize = 68;

pub fn new_slot2() -> Slot2 {
    Slot2 { dev: SlotEmpty }
}

pub fn kind(s: &Slot2) -> Slot2Kind {
    match s.dev {
        SlotEmpty => s2Empty,
        SlotGbaCart(_) => s2GbaCart,
        SlotRumblePak(_) => s2RumblePak,
        SlotExpansionPak(_) => s2ExpansionPak,
    }
}

/// PORT: Nim returns `ptr GbaCart` (nil without one).
pub fn gba_cart(s: &mut Slot2) -> Option<&mut GbaCart> {
    match &mut s.dev {
        SlotGbaCart(c) => Some(c),
        _ => None,
    }
}

/// PORT: the read-only form of `gba_cart`.
pub fn gba_cart_ref(s: &Slot2) -> Option<&GbaCart> {
    match &s.dev {
        SlotGbaCart(c) => Some(c),
        _ => None,
    }
}

pub fn save_dirty(s: &Slot2) -> bool {
    let c = gba_cart_ref(s);
    c.is_some() && c.unwrap().dirty
}

/// Nim `save_dirty=`.
pub fn set_save_dirty(s: &mut Slot2, on: bool) {
    let c = gba_cart(s);
    if let Some(c) = c {
        c.dirty = on;
    }
}

pub fn eject(s: &mut Slot2) {
    s.dev = SlotEmpty;
}

pub fn insert_gba(s: &mut Slot2, rom: Vec<u8>, save: Vec<u8>) {
    // PORT: Nim copies the ROM into a string for the scans; they take bytes.
    let content = &rom;
    let save_type = find_storage_type(content);
    let has_rtc = rom_has_rtc(content);
    let mut c = GbaCart { rom, save_type, has_rtc, flash_state: 1u32 << fsReady.ord(), ..Default::default() };
    let size: isize = match c.save_type {
        stEEPROM => {
            if save.len() == 0x200 {
                0x200
            } else {
                0x2000
            }
        }
        _ => storage_bytes(c.save_type),
    };
    c.save = vec![0u8; size as usize];
    for b in c.save.iter_mut() {
        *b = 0xFF;
    }
    for i in 0..core::cmp::min(size as usize, save.len()) {
        c.save[i] = save[i];
    }
    s.dev = SlotGbaCart(c);
}

pub fn insert_rumble_pak(s: &mut Slot2) {
    s.dev = SlotRumblePak(RumblePak::default());
}

pub fn insert_expansion_pak(s: &mut Slot2) {
    let mut ram = vec![0u8; EXP_RAM_SIZE as usize];
    for b in ram.iter_mut() {
        *b = 0xFF;
    }
    s.dev = SlotExpansionPak(ExpansionPak { exp_ram: ram, exp_unlocked: true });
}

// ---------------------------------------------------------------------------
// Open bus

#[inline]
pub fn open_bus16(a: u32, rom_n: isize) -> u32 {
    match rom_n {
        10 => ((a >> 1) & 0xFFFF) | 0xFE08,
        18 => 0xFFFF,
        _ => (a >> 1) & 0xFFFF,
    }
}

// ---------------------------------------------------------------------------
// GBA cartridge EEPROM

#[inline]
pub fn eeprom_at(c: &GbaCart, off: u32) -> bool {
    c.save_type == stEEPROM && (if c.rom.len() > 0x100_0000 { off >= 0x01FF_FF00u32 } else { off >= 0x0100_0000u32 })
}

pub fn eeprom_command(c: &mut GbaCart) {
    let n = c.ee_bits;
    c.ee_bits = 0;
    fn bits(c: &GbaCart, first: isize, count: isize) -> u64 {
        let mut result: u64 = 0;
        for i in first..first + count {
            result = (result << 1) | c.ee_in[i as usize] as u64;
        }
        result
    }
    if (n == 9 || n == 17 || n == 73 || n == 81) && !c.ee_sized {
        let size: usize = if n == 9 || n == 73 { 0x200 } else { 0x2000 };
        let old = c.save.len();
        c.save.resize(size, 0);
        for i in old..size {
            c.save[i] = 0xFF;
        }
        c.ee_sized = true;
    }
    match n {
        9 | 17 => {
            let abits = n - 3;
            if bits(c, 0, 2) != 3 {
                return;
            }
            let base = ((bits(c, 2, abits) as isize) * 8) % c.save.len() as isize;
            let mut d = 0u64;
            for i in 0..=7 {
                d = (d << 8) | c.save[(base + i) as usize] as u64;
            }
            c.ee_out = d;
            c.ee_out_left = EEPROM_READ_BITS;
        }
        73 | 81 => {
            let abits = n - 67;
            if bits(c, 0, 2) != 2 {
                return;
            }
            let base = ((bits(c, 2, abits) as isize) * 8) % c.save.len() as isize;
            let d = bits(c, 2 + abits, 64);
            for i in 0..=7isize {
                c.save[(base + i) as usize] = (d >> (56 - 8 * i)) as u8;
            }
            c.dirty = true;
        }
        _ => {}
    }
}

pub fn eeprom_read(c: &mut GbaCart) -> u32 {
    if c.ee_bits > 0 {
        eeprom_command(c);
    }
    if c.ee_out_left == 0 {
        return 1;
    }
    c.ee_out_left -= 1;
    if c.ee_out_left >= 64 {
        return 0;
    }
    ((c.ee_out >> c.ee_out_left) & 1) as u32
}

pub fn eeprom_write(c: &mut GbaCart, v: u32) {
    if c.ee_out_left > 0 {
        c.ee_out_left = 0;
    }
    if c.ee_bits < c.ee_in.len() as isize {
        c.ee_in[c.ee_bits as usize] = (v & 1) as u8;
    }
    c.ee_bits += 1;
}

// ---------------------------------------------------------------------------
// ROM region (16-bit)

pub fn cart_read16(c: &mut GbaCart, a: u32, off: u32, rom_n: isize) -> u32 {
    if eeprom_at(c, off) {
        return eeprom_read(c);
    }
    if off >= 0xC4 && off <= 0xC8 && (c.gpio_ctl & 1) != 0 {
        return match off {
            0xC4 => (c.gpio_data & c.gpio_dir & 0xF) as u32,
            0xC6 => (c.gpio_dir & 0xF) as u32,
            _ => (c.gpio_ctl & 1) as u32,
        };
    }
    if (off as isize) + 1 < c.rom.len() as isize {
        (c.rom[off as usize] as u32) | ((c.rom[(off + 1) as usize] as u32) << 8)
    } else {
        open_bus16(a, rom_n)
    }
}

pub fn rom_read16(s: &mut Slot2, a: u32, rom_n: isize) -> u32 {
    let off = a & 0x01FF_FFFEu32;
    match &mut s.dev {
        SlotEmpty => open_bus16(a, rom_n),
        SlotGbaCart(c) => cart_read16(c, a, off, rom_n),
        SlotRumblePak(_) => open_bus16(a, rom_n) & 0xFFFD,
        SlotExpansionPak(e) => {
            if off >= EXP_RAM_BASE && off < EXP_RAM_BASE + EXP_RAM_SIZE as u32 {
                if !e.exp_unlocked {
                    0xFFFFu32
                } else {
                    let i = (off - EXP_RAM_BASE) as usize;
                    (e.exp_ram[i] as u32) | ((e.exp_ram[i + 1] as u32) << 8)
                }
            } else if off >= 0xB0 && off < 0xC0 {
                EXP_HEADER[((off - 0xB0) >> 1) as usize] as u32
            } else {
                0xFFFF
            }
        }
    }
}

pub fn rom_write(s: &mut Slot2, a: u32, v: u32, width: isize) {
    let off = a & 0x01FF_FFFFu32;
    let h = if width == 8 { (v & 0xFF) * 0x0101 } else { v & 0xFFFF };
    match &mut s.dev {
        SlotEmpty => {}
        SlotGbaCart(c) => {
            if eeprom_at(c, off) {
                eeprom_write(c, h);
            } else if off >= 0xC4 && off <= 0xC9 {
                match off & !1u32 {
                    0xC4 => c.gpio_data = (h & 0xF) as u8,
                    0xC6 => c.gpio_dir = (h & 0xF) as u8,
                    _ => c.gpio_ctl = (h & 1) as u8,
                }
            }
        }
        SlotRumblePak(r) => {
            let latch = (h & 2) != 0;
            if latch != r.rumble_latch {
                r.rumble_latch = latch;
                r.rumble_edges += 1;
            }
        }
        SlotExpansionPak(e) => {
            if width == 8 {
                return;
            }
            if (off & !1u32) == EXP_LOCK {
                e.exp_unlocked = h == 1;
            } else if e.exp_unlocked && off >= EXP_RAM_BASE && off < EXP_RAM_BASE + EXP_RAM_SIZE as u32 {
                let j = ((off - EXP_RAM_BASE) as isize & !1) as usize;
                e.exp_ram[j] = h as u8;
                e.exp_ram[j + 1] = (h >> 8) as u8;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// SRAM region (8-bit, /CS2)

pub fn ram_read8(s: &Slot2, a: u32) -> u32 {
    let off = a & 0xFFFFu32;
    match &s.dev {
        SlotGbaCart(c) => match c.save_type {
            stSRAM => c.save[(off & 0x7FFF) as usize] as u32,
            stFLASH | stFLASH512 | stFLASH1M => {
                flash_read(&c.save, c.flash_state, c.flash_bank, flash_id(c.save_type), off) as u32
            }
            _ => 0xFF,
        },
        _ => 0xFF,
    }
}

pub fn ram_write8(s: &mut Slot2, a: u32, v: u8) {
    let off = a & 0xFFFFu32;
    match &mut s.dev {
        SlotGbaCart(c) => match c.save_type {
            stSRAM => {
                c.save[(off & 0x7FFF) as usize] = v;
                c.dirty = true;
            }
            stFLASH | stFLASH512 | stFLASH1M => {
                if flash_write(&mut c.save, &mut c.flash_state, &mut c.flash_bank, c.save_type, off, v) {
                    c.dirty = true;
                }
            }
            _ => {}
        },
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Rumble

pub fn end_frame(s: &mut Slot2) {
    match &mut s.dev {
        SlotRumblePak(r) => {
            r.rumble_last = r.rumble_edges;
            r.rumble_edges = 0;
        }
        _ => {}
    }
}

pub fn rumble(s: &Slot2) -> isize {
    match &s.dev {
        SlotRumblePak(r) => core::cmp::min(255, r.rumble_last * 64),
        SlotGbaCart(c) => {
            if (c.gpio_dir & 8) != 0 && (c.gpio_data & 8) != 0 {
                255
            } else {
                0
            }
        }
        _ => 0,
    }
}

pub fn gba_header_info(s: &Slot2) -> [u8; 12] {
    let mut result = [0u8; 12];
    for b in result.iter_mut() {
        *b = 0xFF;
    }
    result[5] = 0;
    match &s.dev {
        SlotGbaCart(c) => {
            if c.rom.len() < 0xC0 {
                return result;
            }
            result[0] = c.rom[0xBE];
            result[1] = c.rom[0xBF];
            result[2] = c.rom[0xB5];
            result[3] = c.rom[0xB6];
            result[4] = c.rom[0xB7];
            result[5] = 0;
            result[6] = c.rom[0xB0];
            result[7] = c.rom[0xB1];
            for i in 0..=3 {
                result[8 + i] = c.rom[0xAC + i];
            }
        }
        _ => {}
    }
    result
}
