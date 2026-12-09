use super::*;

pub fn mbc2_rom_map(cart: &Mbc) -> (isize, isize) {
    (0, mbc_rom_bank_offset(cart, cart.mbc2_ref().rom_bank as isize))
}

pub fn mbc2_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => cart.rom[idx as usize],
        0x4000..=0x7FFF => {
            cart.rom[(mbc_rom_bank_offset(cart, cart.mbc2_ref().rom_bank as isize) + mbc_rom_offset(idx)) as usize]
        }
        0xA000..=0xBFFF => {
            if cart.mbc2_ref().ram_enabled {
                (cart.ram[(mbc_ram_offset(cart, idx) % 0x0200) as usize]) | 0xF0u8
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8,
    }
}

pub fn mbc2_write(gb: &mut Gb, idx: isize, val: u8) {
    let cart = &mut gb.cartridge;
    match idx {
        0x0000..=0x3FFF => {
            if (idx & 0x0100) == 0 {
                // RAMG
                let enabling = (val & 0x0F) == 0b1010;
                if cart.mbc2().ram_enabled && !enabling {
                    mbc_save(cart);
                }
                cart.mbc2().ram_enabled = enabling;
            } else {
                // ROMB
                cart.mbc2().rom_bank = val & 0x0F;
                if cart.mbc2().rom_bank == 0 {
                    cart.mbc2().rom_bank = 1;
                }
            }
        }
        0xA000..=0xBFFF => {
            if cart.mbc2().ram_enabled {
                cart.ram_dirty = true;
                let o = mbc_ram_offset(cart, idx) % 0x0200;
                cart.ram[o as usize] = val & 0x0F;
            }
        }
        _ => {}
    }
}
