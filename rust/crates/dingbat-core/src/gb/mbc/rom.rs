use super::*;

impl Mbc {
    // Both windows are the identity: mbc_read indexes rom[idx] for either.
    pub fn rom_rom_map(&self) -> (isize, isize) {
        (0, 0x4000)
    }

    pub fn rom_read(&mut self, idx: isize) -> u8 {
        match idx {
            0x0000..=0x3FFF => self.rom[idx as usize],
            0x4000..=0x7FFF => self.rom[idx as usize],
            0xA000..=0xBFFF => {
                let off = idx - 0xA000;
                if off < self.ram.len() as isize { self.ram[off as usize] } else { 0xFFu8 }
            }
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn rom_write(&mut self, idx: isize, val: u8) {
        let cart = &mut self.cartridge;
        match idx {
            0xA000..=0xBFFF => {
                let off = idx - 0xA000;
                if off < cart.ram.len() as isize {
                    cart.ram_dirty = true;
                    cart.ram[off as usize] = val;
                }
            }
            _ => {}
        }
    }
}
