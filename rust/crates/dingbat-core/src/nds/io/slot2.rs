//! The GBA slot's device side and what plugs into it (a GBA cartridge, the
//! Rumble Pak, the Expansion Pak); ownership and access times are bus-side.
//! Each value's evidence: docs/nds/slot2.md. `GbaCart.flash_state` is a
//! `FlashStateFlag` bit mask.

use crate::common::storage_chip::*;
use crate::nds::*;

// Halfwords at 0x080000B0-BF: from the reference runs only (GBATEK is silent).
pub const EXP_HEADER: [u16; 8] = [0xFFFFu16, 0x0000, 0x2400, 0x2424, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF];
pub const EXP_RAM_BASE: u32 = 0x0100_0000u32;
pub const EXP_RAM_SIZE: usize = 8 * 1024 * 1024;
pub const EXP_LOCK: u32 = 0x0024_0000u32;
pub const EEPROM_READ_BITS: isize = 68;

impl Slot2 {
    pub fn kind(&self) -> Slot2Kind {
        match self.dev {
            SlotEmpty => Slot2Kind::Empty,
            SlotGbaCart(_) => Slot2Kind::GbaCart,
            SlotRumblePak(_) => Slot2Kind::RumblePak,
            SlotExpansionPak(_) => Slot2Kind::ExpansionPak,
        }
    }

    pub fn gba_cart(&mut self) -> Option<&mut GbaCart> {
        if let SlotGbaCart(c) = &mut self.dev { Some(c) } else { None }
    }

    pub fn slot2_gba_cart_ref(&self) -> Option<&GbaCart> {
        if let SlotGbaCart(c) = &self.dev { Some(c) } else { None }
    }

    pub fn slot2_save_dirty(&self) -> bool {
        self.slot2_gba_cart_ref().is_some_and(|c| c.dirty)
    }

    pub fn slot2_set_save_dirty(&mut self, on: bool) {
        if let Some(c) = self.gba_cart() {
            c.dirty = on;
        }
    }

    pub fn eject(&mut self) {
        self.dev = SlotEmpty;
    }

    pub fn insert_gba(&mut self, rom: Vec<u8>, save: Vec<u8>) {
        let names = LibraryNames::scan(&rom);
        let save_type = find_storage_type(names);
        let has_rtc = rom_has_rtc(names);
        let mut c = GbaCart { rom, save_type, has_rtc, flash_state: 1u32 << fsReady.ord(), ..Default::default() };
        let size = match c.save_type {
            // The chip answers either address width; a 512-byte save file says
            // which one the game used.
            stEEPROM if save.len() == 0x200 => 0x200,
            stEEPROM => 0x2000,
            stSRAM | stFLASH | stFLASH512 | stFLASH1M | stNone => storage_bytes(c.save_type),
        };
        c.save = vec![0xFFu8; size];
        let n = core::cmp::min(c.save.len(), save.len());
        c.save[..n].copy_from_slice(&save[..n]);
        self.dev = SlotGbaCart(c);
    }

    pub fn insert_rumble_pak(&mut self) {
        self.dev = SlotRumblePak(RumblePak::default());
    }

    pub fn insert_expansion_pak(&mut self) {
        self.dev = SlotExpansionPak(ExpansionPak { exp_ram: vec![0xFF; EXP_RAM_SIZE], exp_unlocked: true });
    }
}

// ---------------------------------------------------------------------------
// Open bus

/// An undriven ROM halfword (GBATEK "GBA Slot"): address/2, "Addr/2 OR FE08h
/// (or similar garbage)" at the 10-cycle first access (FE08h taken as the
/// value), High-Z FFFFh at 18.
#[inline]
pub fn open_bus16(a: u32, rom_n: i64) -> u32 {
    match rom_n {
        10 => ((a >> 1) & 0xFFFF) | 0xFE08,
        18 => 0xFFFF,
        _ => (a >> 1) & 0xFFFF,
    }
}

// ---------------------------------------------------------------------------
// GBA cartridge EEPROM

impl GbaCart {
    #[inline]
    pub fn eeprom_at(&self, off: u32) -> bool {
        self.save_type == stEEPROM
            && (if self.rom.len() > 0x100_0000 { off >= 0x01FF_FF00u32 } else { off >= 0x0100_0000u32 })
    }

    /// The `count` serial bits from `first` as a big-endian number.
    fn ee_in_bits(&self, first: usize, count: usize) -> u64 {
        self.ee_in[first..first + count].iter().fold(0, |r, &b| (r << 1) | b as u64)
    }

    /// Runs the command the serial bits so far spell (on the first read).
    pub fn eeprom_command(&mut self) {
        let n = self.ee_bits;
        self.ee_bits = 0;
        if matches!(n, 9 | 17 | 73 | 81) && !self.ee_sized {
            self.save.resize(if n == 9 || n == 73 { 0x200 } else { 0x2000 }, 0xFF);
            self.ee_sized = true;
        }
        match n {
            9 | 17 => {
                let abits = n as usize - 3;
                if self.ee_in_bits(0, 2) != 3 {
                    return;
                }
                let base = (self.ee_in_bits(2, abits) as usize * 8) % self.save.len();
                self.ee_out = u64::from_be_bytes(self.save[base..base + 8].try_into().unwrap());
                self.ee_out_left = EEPROM_READ_BITS;
            }
            73 | 81 => {
                let abits = n as usize - 67;
                if self.ee_in_bits(0, 2) != 2 {
                    return;
                }
                let base = (self.ee_in_bits(2, abits) as usize * 8) % self.save.len();
                let d = self.ee_in_bits(2 + abits, 64);
                self.save[base..base + 8].copy_from_slice(&d.to_be_bytes());
                self.dirty = true;
            }
            _ => {}
        }
    }

    pub fn eeprom_read(&mut self) -> u32 {
        if self.ee_bits > 0 {
            self.eeprom_command();
        }
        if self.ee_out_left == 0 {
            return 1;
        }
        self.ee_out_left -= 1;
        if self.ee_out_left >= 64 {
            return 0;
        }
        ((self.ee_out >> self.ee_out_left) & 1) as u32
    }

    pub fn eeprom_write(&mut self, v: u32) {
        if self.ee_out_left > 0 {
            self.ee_out_left = 0;
        }
        if self.ee_bits < self.ee_in.len() as isize {
            self.ee_in[self.ee_bits as usize] = (v & 1) as u8;
        }
        self.ee_bits += 1;
    }

    // ---------------------------------------------------------------------------
    // ROM region (16-bit)

    pub fn cart_read16(&mut self, a: u32, off: u32, rom_n: i64) -> u32 {
        if self.eeprom_at(off) {
            return self.eeprom_read();
        }
        // GPIO readable (GBATEK "GBA Cart I/O Port (GPIO)"): outputs read back
        // what was written; no input device is modelled.
        if (0xC4..=0xC8).contains(&off) && (self.gpio_ctl & 1) != 0 {
            return match off {
                0xC4 => (self.gpio_data & self.gpio_dir & 0xF) as u32,
                0xC6 => (self.gpio_dir & 0xF) as u32,
                _ => (self.gpio_ctl & 1) as u32,
            };
        }
        let off = off as usize;
        if off + 1 < self.rom.len() {
            u16::from_le_bytes([self.rom[off], self.rom[off + 1]]) as u32
        } else {
            // Past the ROM: as an empty slot (Assumed).
            open_bus16(a, rom_n)
        }
    }
}

impl Slot2 {
    pub fn rom_read16(&mut self, a: u32, rom_n: i64) -> u32 {
        let off = a & 0x01FF_FFFEu32;
        match &mut self.dev {
            SlotEmpty => open_bus16(a, rom_n),
            SlotGbaCart(c) => c.cart_read16(a, off, rom_n),
            SlotRumblePak(_) => open_bus16(a, rom_n) & 0xFFFD,
            SlotExpansionPak(e) => {
                if off >= EXP_RAM_BASE && off < EXP_RAM_BASE + EXP_RAM_SIZE as u32 {
                    if !e.exp_unlocked {
                        0xFFFFu32
                    } else {
                        let i = (off - EXP_RAM_BASE) as usize;
                        (e.exp_ram[i] as u32) | ((e.exp_ram[i + 1] as u32) << 8)
                    }
                } else if (0xB0..0xC0).contains(&off) {
                    EXP_HEADER[((off - 0xB0) >> 1) as usize] as u32
                } else {
                    0xFFFF
                }
            }
        }
    }

    pub fn rom_write(&mut self, a: u32, v: u32, width: u32) {
        let off = a & 0x01FF_FFFFu32;
        // A byte store drives its byte on both halves of the 16-bit bus
        // (Assumed, as the GBA's 8-bit SRAM bus does).
        let h = if width == 8 { (v & 0xFF) * 0x0101 } else { v & 0xFFFF };
        match &mut self.dev {
            SlotEmpty => {}
            SlotGbaCart(c) => {
                if c.eeprom_at(off) {
                    c.eeprom_write(h);
                } else if (0xC4..=0xC9).contains(&off) {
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
                    let j = (off - EXP_RAM_BASE) as usize & !1;
                    e.exp_ram[j..j + 2].copy_from_slice(&(h as u16).to_le_bytes());
                }
            }
        }
    }

    // ---------------------------------------------------------------------------
    // SRAM region (8-bit, /CS2)

    pub fn ram_read8(&self, a: u32) -> u32 {
        let off = a & 0xFFFFu32;
        match &self.dev {
            SlotGbaCart(c) => match c.save_type {
                stSRAM => c.save[(off & 0x7FFF) as usize] as u32,
                stFLASH | stFLASH512 | stFLASH1M => {
                    flash_read(&c.save, c.flash_state, c.flash_bank, flash_id(c.save_type), off) as u32
                }
                stEEPROM | stNone => 0xFF,
            },
            SlotEmpty | SlotRumblePak(_) | SlotExpansionPak(_) => 0xFF,
        }
    }

    pub fn ram_write8(&mut self, a: u32, v: u8) {
        let off = a & 0xFFFFu32;
        if let SlotGbaCart(c) = &mut self.dev {
            match c.save_type {
                stSRAM => {
                    c.save[(off & 0x7FFF) as usize] = v;
                    c.dirty = true;
                }
                stFLASH | stFLASH512 | stFLASH1M
                    if flash_write(&mut c.save, &mut c.flash_state, &mut c.flash_bank, c.save_type, off, v) =>
                {
                    c.dirty = true;
                }
                stEEPROM | stFLASH | stFLASH512 | stFLASH1M | stNone => {}
            }
        }
    }

    // ---------------------------------------------------------------------------
    // Rumble

    pub fn end_frame(&mut self) {
        if let SlotRumblePak(r) = &mut self.dev {
            r.rumble_last = r.rumble_edges;
            r.rumble_edges = 0;
        }
    }

    /// Motor strength, 0 (still) to 255.
    pub fn rumble(&self) -> u8 {
        match &self.dev {
            SlotRumblePak(r) => (r.rumble_last * 64).min(255) as u8,
            SlotGbaCart(c) if (c.gpio_dir & 8) != 0 && (c.gpio_data & 8) != 0 => 255,
            SlotEmpty | SlotGbaCart(_) | SlotExpansionPak(_) => 0,
        }
    }

    /// What the firmware leaves at 0x027FFC30 (GBATEK boot info): header bytes
    /// BEh-BFh, B5h-B7h, a flags byte, B0h-B1h, ACh-AFh. An empty slot leaves
    /// FFh and the flags byte 00h (the real firmware, --boot firmware).
    pub fn gba_header_info(&self) -> [u8; 12] {
        let mut result = [0xFFu8; 12];
        result[5] = 0;
        if let SlotGbaCart(c) = &self.dev {
            if c.rom.len() < 0xC0 {
                return result;
            }
            result[0] = c.rom[0xBE];
            result[1] = c.rom[0xBF];
            result[2] = c.rom[0xB5];
            result[3] = c.rom[0xB6];
            result[4] = c.rom[0xB7];
            result[6] = c.rom[0xB0];
            result[7] = c.rom[0xB1];
            result[8..12].copy_from_slice(&c.rom[0xAC..0xB0]);
        }
        result
    }
}
