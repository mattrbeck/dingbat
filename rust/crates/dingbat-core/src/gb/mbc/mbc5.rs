use super::*;

impl Mbc {
    // PORT: Mbc5Rumble (a subtype of Mbc5) shares these procs. `mbc5_of` /
    // `mbc5_of_ref` reach the Mbc5 fields of either kind, as Nim's `cart: Mbc5`
    // accepts both.
    pub fn mbc5_of(&mut self) -> &mut Mbc5 {
        match &mut self.kind {
            MbcKind::Mbc5(c) => c,
            MbcKind::Mbc5Rumble(c) => &mut c.base,
            _ => panic!("not an Mbc5"),
        }
    }

    pub fn mbc5_of_ref(&self) -> &Mbc5 {
        match &self.kind {
            MbcKind::Mbc5(c) => c,
            MbcKind::Mbc5Rumble(c) => &c.base,
            _ => panic!("not an Mbc5"),
        }
    }

    // Mbc5Rumble inherits this: the motor bit only steals RAM-bank bits.
    pub fn mbc5_rom_map(&self) -> (isize, isize) {
        (0, self.mbc_rom_bank_offset(self.mbc5_of_ref().rom_bank_num as isize))
    }

    pub fn mbc5_read(&mut self, idx: isize) -> u8 {
        match idx {
            0x0000..=0x3FFF => self.rom[idx as usize],
            0x4000..=0x7FFF => {
                self.rom[(self.mbc_rom_bank_offset(self.mbc5_of_ref().rom_bank_num as isize) + mbc_rom_offset(idx))
                    as usize]
            }
            0xA000..=0xBFFF => {
                if self.mbc5_of_ref().ram_enabled && self.ram.len() > 0 {
                    self.ram[(self.mbc_ram_bank_offset(self.mbc5_of_ref().ram_bank_num as isize)
                        + self.mbc_ram_offset(idx)) as usize]
                } else {
                    0xFFu8
                }
            }
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn mbc5_write(&mut self, idx: isize, val: u8) {
        let cart = &mut self.cartridge;
        match idx {
            0x0000..=0x1FFF => {
                // Low nibble decides (Pan Docs, MBC5).
                let enabling = (val & 0x0F) == 0x0A;
                if cart.mbc5_of().ram_enabled && !enabling {
                    cart.mbc_save();
                }
                cart.mbc5_of().ram_enabled = enabling;
            }
            0x2000..=0x2FFF => {
                let c = cart.mbc5_of();
                c.rom_bank_num = (c.rom_bank_num & 0x0100u16) | (val as u16);
            }
            0x3000..=0x3FFF => {
                let c = cart.mbc5_of();
                c.rom_bank_num = (c.rom_bank_num & 0x00FFu16) | (((val as u16) & 1u16) << 8);
            }
            0x4000..=0x5FFF => {
                if let MbcKind::Mbc5Rumble(c) = &mut cart.kind {
                    // Rumble carts repurpose bit 3 for the motor; only 3 bank bits remain.
                    c.rumble = (val & 0b0000_1000) != 0;
                    c.ram_bank_num = val & 0b0000_0111;
                } else {
                    cart.mbc5_of().ram_bank_num = val & 0b0000_1111;
                }
            }
            0x6000..=0x7FFF => {}
            0xA000..=0xBFFF => {
                if cart.mbc5_of().ram_enabled && cart.ram.len() > 0 {
                    cart.ram_dirty = true;
                    let o =
                        cart.mbc_ram_bank_offset(cart.mbc5_of_ref().ram_bank_num as isize) + cart.mbc_ram_offset(idx);
                    cart.ram[o as usize] = val;
                }
            }
            _ => {}
        }
    }
}

impl Mbc {
    pub fn mbc5_rumble_rumble(&self) -> bool {
        match &self.kind {
            MbcKind::Mbc5Rumble(c) => c.rumble,
            _ => panic!("not an Mbc5Rumble"),
        }
    }
}
