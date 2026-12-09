use super::*;

// HuC1: no RAM enable; 0x0000-0x1FFF selects RAM or the IR transceiver at
// 0xA000. Bank registers are unmasked.

pub fn huc1_rom_map(cart: &Mbc) -> (isize, isize) {
    (0, mbc_rom_bank_offset(cart, cart.huc1_ref().bank_low as isize))
}

pub fn huc1_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => cart.rom[idx as usize],
        0x4000..=0x7FFF => {
            // No bank-0 remap
            cart.rom[(mbc_rom_bank_offset(cart, cart.huc1_ref().bank_low as isize) + mbc_rom_offset(idx)) as usize]
        }
        0xA000..=0xBFFF => {
            if cart.huc1_ref().ir_mode {
                // 0xC1 with light, 0xC0 without; there is no IR peer.
                0xC0u8
            } else if cart.ram.len() > 0 {
                cart.ram[(mbc_ram_bank_offset(cart, cart.huc1_ref().bank_high as isize) + mbc_ram_offset(cart, idx))
                    as usize]
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8,
    }
}

pub fn huc1_write(gb: &mut Gb, idx: isize, val: u8) {
    let cart = &mut gb.cartridge;
    match idx {
        0x0000..=0x1FFF => cart.huc1().ir_mode = val == 0x0E,
        0x2000..=0x3FFF => cart.huc1().bank_low = val,
        0x4000..=0x5FFF => cart.huc1().bank_high = val,
        0x6000..=0x7FFF => {} // documented as doing nothing
        0xA000..=0xBFFF => {
            if cart.huc1().ir_mode {
                cart.huc1().cart_ir = (val & 1) != 0; // 0x01 emitter on, 0x00 off
            } else if cart.ram.len() > 0 {
                cart.ram_dirty = true;
                let o = mbc_ram_bank_offset(cart, cart.huc1_ref().bank_high as isize) + mbc_ram_offset(cart, idx);
                cart.ram[o as usize] = val;
            }
        }
        _ => {}
    }
}
