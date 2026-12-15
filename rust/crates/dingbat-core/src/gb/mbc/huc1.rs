use super::*;

// HuC1: no RAM enable; 0x0000-0x1FFF selects RAM or the IR transceiver at
// 0xA000 (0x0E the IR transceiver, anything else RAM); gating RAM like MBC1
// leaves save RAM reading 0xFF. Pan Docs "HuC1" and jrra's teardown
// (https://jrra.zone/blog/huc1.html). Bank registers are unmasked: Pan Docs
// gives only minimum widths.

impl Mbc {
    pub fn huc1_rom_map(&self) -> (usize, usize) {
        (0, self.mbc_rom_bank_offset(self.huc1_ref().bank_low as usize))
    }

    pub fn huc1_read(&mut self, idx: u16) -> u8 {
        match idx {
            0x0000..=0x3FFF => self.rom[idx as usize],
            0x4000..=0x7FFF => {
                // No bank-0 remap
                self.rom[self.mbc_rom_bank_offset(self.huc1_ref().bank_low as usize) + mbc_rom_offset(idx)]
            }
            0xA000..=0xBFFF => {
                if self.huc1_ref().ir_mode {
                    // 0xC1 with light, 0xC0 without; there is no IR peer.
                    0xC0u8
                } else if !self.ram.is_empty() {
                    self.ram[self.mbc_ram_bank_offset(self.huc1_ref().bank_high as usize) + self.mbc_ram_offset(idx)]
                } else {
                    0xFFu8
                }
            }
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn huc1_write(&mut self, idx: u16, val: u8) {
        let cart = &mut self.cartridge;
        match idx {
            0x0000..=0x1FFF => cart.huc1().ir_mode = val == 0x0E,
            0x2000..=0x3FFF => cart.huc1().bank_low = val,
            0x4000..=0x5FFF => cart.huc1().bank_high = val,
            0x6000..=0x7FFF => {} // documented as doing nothing
            0xA000..=0xBFFF => {
                if cart.huc1().ir_mode {
                    cart.huc1().cart_ir = (val & 1) != 0; // 0x01 emitter on, 0x00 off
                } else if !cart.ram.is_empty() {
                    cart.ram_dirty = true;
                    let o = cart.mbc_ram_bank_offset(cart.huc1_ref().bank_high as usize) + cart.mbc_ram_offset(idx);
                    cart.ram[o] = val;
                }
            }
            _ => {}
        }
    }
}
