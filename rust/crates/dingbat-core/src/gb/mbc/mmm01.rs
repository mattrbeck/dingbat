use super::*;

// MMM01 (cart types 0x0B-0x0D): powers up with the menu (last 32 KiB) over
// 0x0000-0x7FFF; once mapped it acts as an MBC1 with write-lock masks.

pub fn mmm01_rom_offset(cart: &Mbc, bank: isize) -> isize {
    // Byte offset in the ROM *file* of a 16 KiB cartridge bank; rom_rotate is
    // applied here, not by shuffling the buffer.
    let mut o = (bank * 0x4000) % cart.rom.len() as isize + cart.mmm01_ref().rom_rotate;
    if o >= cart.rom.len() as isize {
        o -= cart.rom.len() as isize;
    }
    o
}

pub fn mmm01_menu_bank(cart: &Mbc) -> isize {
    cart.rom.len() as isize / 0x4000 - 2
}

pub fn mmm01_low_bank(cart: &Mbc) -> isize {
    // Only masked bits of ROM Bank Low reach here: bank 0 of the game.
    let c = cart.mmm01_ref();
    let low = (c.rom_bank_low & c.rom_bank_mask) as isize;
    let mid = if c.multiplex {
        // Mode 0: masked RAM Bank Low; mode 1: all of it (as MBC1).
        if c.mbc1_mode { c.ram_bank_low as isize } else { (c.ram_bank_low & c.ram_bank_mask) as isize }
    } else {
        c.rom_bank_mid as isize
    };
    low | (mid << 5) | ((c.rom_bank_high as isize) << 7)
}

pub fn mmm01_high_bank(cart: &Mbc) -> isize {
    // Unmasked bits all zero -> | 1; the register is unchanged.
    let c = cart.mmm01_ref();
    let mut low = c.rom_bank_low as isize;
    if (low & !(c.rom_bank_mask as isize) & 0x1F) == 0 {
        low = low | 1;
    }
    let mid = if c.multiplex { c.ram_bank_low as isize } else { c.rom_bank_mid as isize };
    low | (mid << 5) | ((c.rom_bank_high as isize) << 7)
}

pub fn mmm01_ram_bank(cart: &Mbc) -> isize {
    let c = cart.mmm01_ref();
    if c.multiplex {
        // ROM Bank Mid stands in for the borrowed RAM Bank Low.
        (c.rom_bank_mid as isize) | ((c.ram_bank_high as isize) << 2)
    } else if c.mbc1_mode {
        (c.ram_bank_low as isize) | ((c.ram_bank_high as isize) << 2)
    } else {
        // Mode 0: unmasked bits of RAM Bank Low read as 0.
        ((c.ram_bank_low & c.ram_bank_mask) as isize) | ((c.ram_bank_high as isize) << 2)
    }
}

pub fn mmm01_rom_map(cart: &Mbc) -> (isize, isize) {
    // Unmapped: the two halves of the menu.
    (
        mmm01_rom_offset(cart, if cart.mmm01_ref().mapped { mmm01_low_bank(cart) } else { mmm01_menu_bank(cart) }),
        mmm01_rom_offset(cart, if cart.mmm01_ref().mapped { mmm01_high_bank(cart) } else { mmm01_menu_bank(cart) + 1 }),
    )
}

pub fn mmm01_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => {
            let bank = if cart.mmm01_ref().mapped { mmm01_low_bank(cart) } else { mmm01_menu_bank(cart) };
            cart.rom[(mmm01_rom_offset(cart, bank) + idx) as usize]
        }
        0x4000..=0x7FFF => {
            // Unmapped: fixed second half of the menu.
            let bank = if cart.mmm01_ref().mapped { mmm01_high_bank(cart) } else { mmm01_menu_bank(cart) + 1 };
            cart.rom[(mmm01_rom_offset(cart, bank) + mbc_rom_offset(idx)) as usize]
        }
        0xA000..=0xBFFF => {
            // RAM access while unmapped is unknown; only the enable gates.
            if cart.mmm01_ref().ram_enabled && cart.ram.len() > 0 {
                cart.ram[(mbc_ram_bank_offset(cart, mmm01_ram_bank(cart)) + mbc_ram_offset(cart, idx)) as usize]
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8,
    }
}

pub fn mmm01_write(gb: &mut Gb, idx: isize, val: u8) {
    let cart = &mut gb.cartridge;
    match idx {
        0x0000..=0x1FFF => {
            let was_enabled = cart.mmm01().ram_enabled;
            cart.mmm01().ram_enabled = (val & 0x0F) == 0x0A;
            if was_enabled && !cart.mmm01().ram_enabled {
                mbc_save(cart);
            }
            let c = cart.mmm01();
            if !c.mapped {
                c.ram_bank_mask = (val >> 4) & 0x03;
                // The mask is taken before the mapping write.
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
        0xA000..=0xBFFF => {
            if cart.mmm01().ram_enabled && cart.ram.len() > 0 {
                cart.ram_dirty = true;
                let o = mbc_ram_bank_offset(cart, mmm01_ram_bank(cart)) + mbc_ram_offset(cart, idx);
                cart.ram[o as usize] = val;
            }
        }
        _ => {}
    }
}
