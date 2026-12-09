use super::*;

// MBC1M multicarts: BANK1 bit 4 is not wired and BANK2 drives address lines
// 18-19 (shift 4, not 5).

pub fn mbc1_lo_bank(cart: &Mbc) -> isize {
    let c = cart.mbc1_ref();
    if c.multicart { (c.reg2 as isize) << 4 } else { (c.reg2 as isize) << 5 }
}

pub fn mbc1_hi_bank(cart: &Mbc) -> isize {
    let c = cart.mbc1_ref();
    if c.multicart {
        ((c.reg2 as isize) << 4) | ((c.reg1 as isize) & 0x0F)
    } else {
        ((c.reg2 as isize) << 5) | (c.reg1 as isize)
    }
}

pub fn mbc1_rom_map(cart: &Mbc) -> (isize, isize) {
    (
        (if cart.mbc1_ref().mode == 0 { 0 } else { mbc_rom_bank_offset(cart, mbc1_lo_bank(cart)) }),
        mbc_rom_bank_offset(cart, mbc1_hi_bank(cart)),
    )
}

pub fn mbc1_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => {
            if cart.mbc1_ref().mode == 0 {
                cart.rom[idx as usize]
            } else {
                cart.rom[(mbc_rom_bank_offset(cart, mbc1_lo_bank(cart)) + idx) as usize]
            }
        }
        0x4000..=0x7FFF => cart.rom[(mbc_rom_bank_offset(cart, mbc1_hi_bank(cart)) + mbc_rom_offset(idx)) as usize],
        0xA000..=0xBFFF => {
            if cart.mbc1_ref().ram_enabled && cart.ram.len() > 0 {
                if cart.mbc1_ref().mode == 0 {
                    cart.ram[mbc_ram_offset(cart, idx) as usize]
                } else {
                    cart.ram[(mbc_ram_bank_offset(cart, cart.mbc1_ref().reg2 as isize) + mbc_ram_offset(cart, idx))
                        as usize]
                }
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8,
    }
}

pub fn mbc1_write(gb: &mut Gb, idx: isize, val: u8) {
    let cart = &mut gb.cartridge;
    match idx {
        0x0000..=0x1FFF => {
            let enabling = (val & 0x0F) == 0x0A;
            if cart.mbc1().ram_enabled && !enabling {
                mbc_save(cart);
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
                    let o = mbc_ram_offset(cart, idx);
                    cart.ram[o as usize] = val;
                } else {
                    let o = mbc_ram_bank_offset(cart, cart.mbc1_ref().reg2 as isize) + mbc_ram_offset(cart, idx);
                    cart.ram[o as usize] = val;
                }
            }
        }
        _ => {}
    }
}
