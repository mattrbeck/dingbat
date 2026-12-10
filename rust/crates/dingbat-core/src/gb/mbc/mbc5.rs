use super::*;

// PORT: Mbc5Rumble (a subtype of Mbc5) shares these procs. `mbc5_of` /
// `mbc5_of_ref` reach the Mbc5 fields of either kind, as Nim's `cart: Mbc5`
// accepts both.
pub fn mbc5_of(cart: &mut Mbc) -> &mut Mbc5 {
    match &mut cart.kind {
        MbcKind::Mbc5(c) => c,
        MbcKind::Mbc5Rumble(c) => &mut c.base,
        _ => panic!("not an Mbc5"),
    }
}

pub fn mbc5_of_ref(cart: &Mbc) -> &Mbc5 {
    match &cart.kind {
        MbcKind::Mbc5(c) => c,
        MbcKind::Mbc5Rumble(c) => &c.base,
        _ => panic!("not an Mbc5"),
    }
}

// Mbc5Rumble inherits this: the motor bit only steals RAM-bank bits.
pub fn mbc5_rom_map(cart: &Mbc) -> (isize, isize) {
    (0, mbc_rom_bank_offset(cart, mbc5_of_ref(cart).rom_bank_num as isize))
}

pub fn mbc5_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => cart.rom[idx as usize],
        0x4000..=0x7FFF => {
            cart.rom
                [(mbc_rom_bank_offset(cart, mbc5_of_ref(cart).rom_bank_num as isize) + mbc_rom_offset(idx)) as usize]
        }
        0xA000..=0xBFFF => {
            if mbc5_of_ref(cart).ram_enabled && cart.ram.len() > 0 {
                cart.ram[(mbc_ram_bank_offset(cart, mbc5_of_ref(cart).ram_bank_num as isize)
                    + mbc_ram_offset(cart, idx)) as usize]
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8,
    }
}

pub fn mbc5_write(gb: &mut Gb, idx: isize, val: u8) {
    let cart = &mut gb.cartridge;
    match idx {
        0x0000..=0x1FFF => {
            // Low nibble decides (Pan Docs, MBC5).
            let enabling = (val & 0x0F) == 0x0A;
            if mbc5_of(cart).ram_enabled && !enabling {
                mbc_save(cart);
            }
            mbc5_of(cart).ram_enabled = enabling;
        }
        0x2000..=0x2FFF => {
            let c = mbc5_of(cart);
            c.rom_bank_num = (c.rom_bank_num & 0x0100u16) | (val as u16);
        }
        0x3000..=0x3FFF => {
            let c = mbc5_of(cart);
            c.rom_bank_num = (c.rom_bank_num & 0x00FFu16) | (((val as u16) & 1u16) << 8);
        }
        0x4000..=0x5FFF => {
            if let MbcKind::Mbc5Rumble(c) = &mut cart.kind {
                // Rumble carts repurpose bit 3 for the motor; only 3 bank bits remain.
                c.rumble = (val & 0b0000_1000) != 0;
                c.ram_bank_num = val & 0b0000_0111;
            } else {
                mbc5_of(cart).ram_bank_num = val & 0b0000_1111;
            }
        }
        0x6000..=0x7FFF => {}
        0xA000..=0xBFFF => {
            if mbc5_of(cart).ram_enabled && cart.ram.len() > 0 {
                cart.ram_dirty = true;
                let o = mbc_ram_bank_offset(cart, mbc5_of_ref(cart).ram_bank_num as isize) + mbc_ram_offset(cart, idx);
                cart.ram[o as usize] = val;
            }
        }
        _ => {}
    }
}

pub fn mbc5_rumble_rumble(cart: &Mbc) -> bool {
    match &cart.kind {
        MbcKind::Mbc5Rumble(c) => c.rumble,
        _ => panic!("not an Mbc5Rumble"),
    }
}
