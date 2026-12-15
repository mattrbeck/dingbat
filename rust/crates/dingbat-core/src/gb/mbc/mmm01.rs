use super::*;

// MMM01 (cart types 0x0B-0x0D): powers up with the menu (last 32 KiB) over
// 0x0000-0x7FFF; once mapped it acts as an MBC1 with write-lock masks.
// Pan Docs "MMM01". ROM address bits 22-21 are ROM Bank High, 20-19 ROM Bank
// Mid, 18-14 ROM Bank Low (the MBC1 register); RAM bits 16-15 RAM Bank High,
// 14-13 RAM Bank Low. Multiplex swaps ROM Bank Mid with RAM Bank Low (as
// MBC1's large-ROM wiring); no released cartridge uses it.

impl Mbc {
    pub fn mmm01_rom_offset(&self, bank: usize) -> usize {
        // Byte offset in the ROM *file* of a 16 KiB cartridge bank; rom_rotate is
        // applied here, not by shuffling the buffer.
        let mut o = (bank * 0x4000) % self.rom.len() + self.mmm01_ref().rom_rotate;
        if o >= self.rom.len() {
            o -= self.rom.len();
        }
        o
    }

    pub fn mmm01_menu_bank(&self) -> usize {
        self.rom.len() / 0x4000 - 2
    }

    pub fn mmm01_low_bank(&self) -> usize {
        // Only masked bits of ROM Bank Low reach here: bank 0 of the game.
        let c = self.mmm01_ref();
        let low = (c.rom_bank_low & c.rom_bank_mask) as usize;
        let mid = if c.multiplex {
            // Mode 0: masked RAM Bank Low; mode 1: all of it (as MBC1).
            if c.mbc1_mode { c.ram_bank_low as usize } else { (c.ram_bank_low & c.ram_bank_mask) as usize }
        } else {
            c.rom_bank_mid as usize
        };
        low | (mid << 5) | ((c.rom_bank_high as usize) << 7)
    }

    pub fn mmm01_high_bank(&self) -> usize {
        // Unmasked bits all zero -> | 1 (Pan Docs); the register is unchanged.
        let c = self.mmm01_ref();
        let mut low = c.rom_bank_low as usize;
        if (low & !(c.rom_bank_mask as usize) & 0x1F) == 0 {
            low |= 1;
        }
        let mid = if c.multiplex { c.ram_bank_low as usize } else { c.rom_bank_mid as usize };
        low | (mid << 5) | ((c.rom_bank_high as usize) << 7)
    }

    pub fn mmm01_ram_bank(&self) -> usize {
        let c = self.mmm01_ref();
        if c.multiplex {
            // ROM Bank Mid stands in for the borrowed RAM Bank Low.
            (c.rom_bank_mid as usize) | ((c.ram_bank_high as usize) << 2)
        } else if c.mbc1_mode {
            (c.ram_bank_low as usize) | ((c.ram_bank_high as usize) << 2)
        } else {
            // Mode 0: unmasked bits of RAM Bank Low read as 0.
            ((c.ram_bank_low & c.ram_bank_mask) as usize) | ((c.ram_bank_high as usize) << 2)
        }
    }

    pub fn mmm01_rom_map(&self) -> (usize, usize) {
        // Unmapped: the two halves of the menu.
        (
            self.mmm01_rom_offset(if self.mmm01_ref().mapped { self.mmm01_low_bank() } else { self.mmm01_menu_bank() }),
            self.mmm01_rom_offset(if self.mmm01_ref().mapped {
                self.mmm01_high_bank()
            } else {
                self.mmm01_menu_bank() + 1
            }),
        )
    }

    pub fn mmm01_read(&mut self, idx: u16) -> u8 {
        match idx {
            0x0000..=0x3FFF => {
                let bank = if self.mmm01_ref().mapped { self.mmm01_low_bank() } else { self.mmm01_menu_bank() };
                self.rom[self.mmm01_rom_offset(bank) + idx as usize]
            }
            0x4000..=0x7FFF => {
                // Unmapped: fixed second half of the menu. Pan Docs: bit 0 of ROM
                // Bank Low may reach here ("TO BE VERIFIED").
                let bank = if self.mmm01_ref().mapped { self.mmm01_high_bank() } else { self.mmm01_menu_bank() + 1 };
                self.rom[self.mmm01_rom_offset(bank) + mbc_rom_offset(idx)]
            }
            0xA000..=0xBFFF
                // RAM access while unmapped is unknown (Pan Docs); only the enable gates.
                if self.mmm01_ref().ram_enabled && !self.ram.is_empty() => {
                    self.ram[self.mbc_ram_bank_offset(self.mmm01_ram_bank()) + self.mbc_ram_offset(idx)]
                }
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn mmm01_write(&mut self, idx: u16, val: u8) {
        let cart = &mut self.cartridge;
        match idx {
            0x0000..=0x1FFF => {
                let was_enabled = cart.mmm01().ram_enabled;
                cart.mmm01().ram_enabled = (val & 0x0F) == 0x0A;
                if was_enabled && !cart.mmm01().ram_enabled {
                    cart.mbc_save();
                }
                let c = cart.mmm01();
                if !c.mapped {
                    c.ram_bank_mask = (val >> 4) & 0x03;
                    // The mask is taken before the mapping write: whether that write
                    // honours bits 4-5 is unknown (Pan Docs).
                    if (val & 0x40) != 0 {
                        c.mapped = true;
                    }
                }
            }
            0x2000..=0x3FFF => {
                let c = cart.mmm01();
                if !c.mapped {
                    c.rom_bank_mid = (val >> 5) & 0x03;
                }
                let m = c.rom_bank_mask;
                c.rom_bank_low = (c.rom_bank_low & m) | ((val & 0x1F) & !m);
            }
            0x4000..=0x5FFF => {
                let c = cart.mmm01();
                let m = c.ram_bank_mask;
                c.ram_bank_low = (c.ram_bank_low & m) | ((val & 0x03) & !m);
                if !c.mapped {
                    // Bits 2-3 (Pan Docs' heading says 1-2: typo).
                    c.ram_bank_high = (val >> 2) & 0x03;
                    c.rom_bank_high = (val >> 4) & 0x03;
                    c.mode_locked = (val & 0x40) != 0;
                }
            }
            0x6000..=0x7FFF => {
                // Mode Write Lock lets the menu boot a game that would scribble here.
                let c = cart.mmm01();
                if !c.mode_locked {
                    c.mbc1_mode = (val & 1) != 0;
                }
                if !c.mapped {
                    // Bit 0 of ROM Bank Low is always writable.
                    c.rom_bank_mask = ((val >> 2) & 0x0F) << 1;
                    c.multiplex = (val & 0x40) != 0;
                }
            }
            0xA000..=0xBFFF if cart.mmm01().ram_enabled && !cart.ram.is_empty() => {
                cart.ram_dirty = true;
                let o = cart.mbc_ram_bank_offset(cart.mmm01_ram_bank()) + cart.mbc_ram_offset(idx);
                cart.ram[o] = val;
            }
            _ => {}
        }
    }
}
