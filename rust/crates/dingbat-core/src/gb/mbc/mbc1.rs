use super::*;

// MBC1M multicarts: BANK1 bit 4 is not wired and BANK2 drives address lines
// 18-19 (shift 4, not 5).

impl Mbc {
    pub fn mbc1_lo_bank(&self) -> usize {
        let c = self.mbc1_ref();
        if c.multicart { (c.reg2 as usize) << 4 } else { (c.reg2 as usize) << 5 }
    }

    pub fn mbc1_hi_bank(&self) -> usize {
        let c = self.mbc1_ref();
        if c.multicart {
            ((c.reg2 as usize) << 4) | ((c.reg1 as usize) & 0x0F)
        } else {
            ((c.reg2 as usize) << 5) | (c.reg1 as usize)
        }
    }

    pub fn mbc1_rom_map(&self) -> (usize, usize) {
        (
            (if self.mbc1_ref().mode == 0 { 0 } else { self.mbc_rom_bank_offset(self.mbc1_lo_bank()) }),
            self.mbc_rom_bank_offset(self.mbc1_hi_bank()),
        )
    }

    pub fn mbc1_read(&mut self, idx: u16) -> u8 {
        match idx {
            0x0000..=0x3FFF => {
                if self.mbc1_ref().mode == 0 {
                    self.rom[idx as usize]
                } else {
                    self.rom[self.mbc_rom_bank_offset(self.mbc1_lo_bank()) + idx as usize]
                }
            }
            0x4000..=0x7FFF => self.rom[self.mbc_rom_bank_offset(self.mbc1_hi_bank()) + mbc_rom_offset(idx)],
            0xA000..=0xBFFF => {
                if self.mbc1_ref().ram_enabled && self.ram.len() > 0 {
                    if self.mbc1_ref().mode == 0 {
                        self.ram[self.mbc_ram_offset(idx)]
                    } else {
                        self.ram[self.mbc_ram_bank_offset(self.mbc1_ref().reg2 as usize) + self.mbc_ram_offset(idx)]
                    }
                } else {
                    0xFFu8
                }
            }
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn mbc1_write(&mut self, idx: u16, val: u8) {
        let cart = &mut self.cartridge;
        match idx {
            0x0000..=0x1FFF => {
                let enabling = (val & 0x0F) == 0x0A;
                if cart.mbc1().ram_enabled && !enabling {
                    cart.mbc_save();
                }
                cart.mbc1().ram_enabled = enabling;
            }
            0x2000..=0x3FFF => {
                cart.mbc1().reg1 = val & 0b0001_1111;
                if cart.mbc1().reg1 == 0 {
                    cart.mbc1().reg1 = 1;
                }
            }
            0x4000..=0x5FFF => {
                cart.mbc1().reg2 = val & 0b0000_0011;
            }
            0x6000..=0x7FFF => {
                cart.mbc1().mode = val & 0x1;
            }
            0xA000..=0xBFFF => {
                if cart.mbc1().ram_enabled && cart.ram.len() > 0 {
                    cart.ram_dirty = true;
                    if cart.mbc1().mode == 0 {
                        let o = cart.mbc_ram_offset(idx);
                        cart.ram[o] = val;
                    } else {
                        let o = cart.mbc_ram_bank_offset(cart.mbc1_ref().reg2 as usize) + cart.mbc_ram_offset(idx);
                        cart.ram[o] = val;
                    }
                }
            }
            _ => {}
        }
    }
}
