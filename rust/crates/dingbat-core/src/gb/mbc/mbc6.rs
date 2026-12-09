use super::*;

// MBC6 (cart type 0x20): two 8 KiB ROM/flash windows (0x4000, 0x6000), two
// 4 KiB RAM windows (0xA000, 0xB000), 8 Mbit Macronix flash (JEDEC commands).

pub const MBC6_FLASH_LEN: isize = 0x100000; // 8 Mbit
pub const MBC6_HIDDEN_LEN: isize = 0x100;
pub const MBC6_SECTOR_LEN: isize = 0x20000; // eight 128 KiB sectors

// What a flash window currently reads back.
pub const MBC6_READ_ARRAY: u8 = 0u8;
pub const MBC6_READ_ID: u8 = 1u8;
pub const MBC6_READ_STATUS: u8 = 2u8;
pub const MBC6_READ_HIDDEN: u8 = 3u8;

pub fn mbc6_rom_read(cart: &Mbc, bank: isize, off: isize) -> u8 {
    cart.rom[(((bank * 0x2000) + off) % cart.rom.len() as isize) as usize]
}

pub fn mbc6_sector0(offset: isize) -> bool {
    offset < MBC6_SECTOR_LEN
}

pub fn mbc6_may_write_sector0(cart: &Mbc) -> bool {
    // Flash Write Enable guards sector 0 and the hidden region; Protect
    // Sector 0 guards only sector 0.
    cart.mbc6_ref().flash_write_enabled && !cart.mbc6_ref().flash_sector0_protected
}

pub fn mbc6_flash_read(cart: &Mbc, offset: isize) -> u8 {
    let c = cart.mbc6_ref();
    // Flash Enable off: bus undriven.
    if !c.flash_enabled {
        return 0xFFu8;
    }
    match c.flash_read_mode {
        MBC6_READ_ID => {
            // JEDEC ID: C2 = Macronix, 81 = MX29F008TC.
            if (offset & 1) == 0 { 0xC2u8 } else { 0x81u8 }
        }
        MBC6_READ_STATUS => c.flash_status,
        MBC6_READ_HIDDEN => c.flash_hidden[(offset & (MBC6_HIDDEN_LEN - 1)) as usize],
        _ => c.flash[(offset & (MBC6_FLASH_LEN - 1)) as usize],
    }
}

pub fn mbc6_erase(cart: &mut Mbc, first: isize, last: isize) {
    for i in first..last {
        cart.mbc6().flash[i as usize] = 0xFF;
    }
    cart.ram_dirty = true;
}

pub fn mbc6_finish(cart: &mut Mbc, extra_status: u8) {
    // Status until $F0; bit 7 = done (immediately here).
    let c = cart.mbc6();
    c.flash_read_mode = MBC6_READ_STATUS;
    c.flash_status = 0x80u8 | extra_status;
    c.flash_cmd_step = 0;
    c.flash_setup = 0;
}

pub fn mbc6_flash_command(cart: &mut Mbc, offset: isize, val: u8) {
    // Unlock addresses are flash offsets 0x5555 and 0x2AAA.
    if val == 0xF0 {
        // Exits any command, from any address, at any point.
        let c = cart.mbc6();
        c.flash_read_mode = MBC6_READ_ARRAY;
        c.flash_cmd_step = 0;
        c.flash_setup = 0;
        return;
    }

    if cart.mbc6_ref().flash_read_mode == MBC6_READ_ARRAY && cart.mbc6_ref().flash_setup == 0xA0u8 {
        // Program mode: bits only clear, so a program is an AND.
        if cart.mbc6_ref().flash_program_hidden {
            if cart.mbc6_ref().flash_write_enabled {
                let c = cart.mbc6();
                c.flash_hidden[(offset & (MBC6_HIDDEN_LEN - 1)) as usize] =
                    c.flash_hidden[(offset & (MBC6_HIDDEN_LEN - 1)) as usize] & val;
                cart.ram_dirty = true;
            }
        } else if !mbc6_sector0(offset) || mbc6_may_write_sector0(cart) {
            let c = cart.mbc6();
            c.flash[(offset & (MBC6_FLASH_LEN - 1)) as usize] = c.flash[(offset & (MBC6_FLASH_LEN - 1)) as usize] & val;
            cart.ram_dirty = true;
        }
        if offset == cart.mbc6_ref().flash_program_addr {
            // A repeat write to the previous address commits.
            mbc6_finish(cart, 0);
            cart.mbc6().flash_program_hidden = false;
        } else {
            cart.mbc6().flash_program_addr = offset;
        }
        return;
    }

    match cart.mbc6_ref().flash_cmd_step {
        0 => {
            if offset == 0x5555 && val == 0xAA {
                cart.mbc6().flash_cmd_step = 1;
            }
        }
        1 => {
            cart.mbc6().flash_cmd_step = if offset == 0x2AAA && val == 0x55 { 2 } else { 0 };
        }
        2 => {
            let c = cart.mbc6();
            c.flash_cmd_step = 0;
            if offset != 0x5555 {
                return;
            }
            match val {
                0x90 => c.flash_read_mode = MBC6_READ_ID,
                0xA0 => {
                    c.flash_setup = 0xA0;
                    c.flash_program_addr = -1;
                    c.flash_program_hidden = false;
                }
                0x80 | 0x60 | 0x77 => {
                    c.flash_setup = val; // three-more-writes commands
                    c.flash_cmd_step = 3;
                }
                _ => {}
            }
        }
        3 => {
            cart.mbc6().flash_cmd_step = if offset == 0x5555 && val == 0xAA { 4 } else { 0 };
        }
        4 => {
            cart.mbc6().flash_cmd_step = if offset == 0x2AAA && val == 0x55 { 5 } else { 0 };
        }
        _ => {
            let setup = cart.mbc6_ref().flash_setup;
            cart.mbc6().flash_cmd_step = 0;
            cart.mbc6().flash_setup = 0;
            match setup {
                0x80 => {
                    if val == 0x30 {
                        // The last byte's address picks the sector.
                        let sector = (offset & (MBC6_FLASH_LEN - 1)) / MBC6_SECTOR_LEN;
                        if sector != 0 || mbc6_may_write_sector0(cart) {
                            mbc6_erase(cart, sector * MBC6_SECTOR_LEN, (sector + 1) * MBC6_SECTOR_LEN);
                        }
                        mbc6_finish(cart, 0);
                    } else if val == 0x10 && offset == 0x5555 {
                        // Chip erase spares the hidden region, and sector 0 if protected.
                        let first = if mbc6_may_write_sector0(cart) { 0 } else { MBC6_SECTOR_LEN };
                        mbc6_erase(cart, first, MBC6_FLASH_LEN);
                        mbc6_finish(cart, 0);
                    }
                }
                0x60 => {
                    if offset != 0x5555 && val != 0x04 {
                        return;
                    }
                    match val {
                        0x04 => {
                            if cart.mbc6_ref().flash_write_enabled {
                                for i in 0..MBC6_HIDDEN_LEN {
                                    cart.mbc6().flash_hidden[i as usize] = 0xFF;
                                }
                                cart.ram_dirty = true;
                            }
                            mbc6_finish(cart, 0);
                        }
                        0xE0 => {
                            // program mode, aimed at the hidden region
                            let c = cart.mbc6();
                            c.flash_setup = 0xA0;
                            c.flash_program_addr = -1;
                            c.flash_program_hidden = true;
                        }
                        0x40 => {
                            if cart.mbc6_ref().flash_write_enabled {
                                cart.mbc6().flash_sector0_protected = false;
                            }
                            cart.ram_dirty = true; // the protection bit is non-volatile
                            mbc6_finish(cart, 0);
                        }
                        0x20 => {
                            if cart.mbc6_ref().flash_write_enabled {
                                cart.mbc6().flash_sector0_protected = true;
                            }
                            cart.ram_dirty = true;
                            // Status bit 1 reports sector 0 protection.
                            let extra = if cart.mbc6_ref().flash_sector0_protected { 0x02u8 } else { 0u8 };
                            mbc6_finish(cart, extra);
                        }
                        _ => {}
                    }
                }
                0x77 => {
                    if val == 0x77 && offset == 0x5555 {
                        cart.mbc6().flash_read_mode = MBC6_READ_HIDDEN;
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn mbc6_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => cart.rom[idx as usize],
        0x4000..=0x5FFF => {
            let off = idx - 0x4000;
            let c = cart.mbc6_ref();
            if c.flash_select_a {
                mbc6_flash_read(cart, c.rom_bank_a as isize * 0x2000 + off)
            } else {
                mbc6_rom_read(cart, c.rom_bank_a as isize, off)
            }
        }
        0x6000..=0x7FFF => {
            let off = idx - 0x6000;
            let c = cart.mbc6_ref();
            if c.flash_select_b {
                mbc6_flash_read(cart, c.rom_bank_b as isize * 0x2000 + off)
            } else {
                mbc6_rom_read(cart, c.rom_bank_b as isize, off)
            }
        }
        0xA000..=0xAFFF => {
            if cart.mbc6_ref().ram_enabled {
                cart.ram[(cart.mbc6_ref().ram_bank_a as isize * 0x1000 + (idx - 0xA000)) as usize]
            } else {
                0xFFu8
            }
        }
        0xB000..=0xBFFF => {
            if cart.mbc6_ref().ram_enabled {
                cart.ram[(cart.mbc6_ref().ram_bank_b as isize * 0x1000 + (idx - 0xB000)) as usize]
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8,
    }
}

pub fn mbc6_write(gb: &mut Gb, idx: isize, val: u8) {
    let cart = &mut gb.cartridge;
    match idx {
        // Finer decode than the usual 0x2000-byte quarters.
        0x0000..=0x03FF => {
            let was_enabled = cart.mbc6().ram_enabled;
            cart.mbc6().ram_enabled = val == 0x0A;
            if was_enabled && !cart.mbc6().ram_enabled {
                mbc_save(cart);
            }
        }
        0x0400..=0x07FF => cart.mbc6().ram_bank_a = val & 0x07,
        0x0800..=0x0BFF => cart.mbc6().ram_bank_b = val & 0x07,
        0x0C00..=0x0FFF => cart.mbc6().flash_enabled = (val & 1) != 0,
        0x1000..=0x1FFF => {
            // Pan Docs gives only "1000"; the whole block is assumed.
            cart.mbc6().flash_write_enabled = (val & 1) != 0;
        }
        0x2000..=0x27FF => cart.mbc6().rom_bank_a = val & 0x7F,
        0x2800..=0x2FFF => cart.mbc6().flash_select_a = val == 0x08, // 00 ROM, 08 flash
        0x3000..=0x37FF => cart.mbc6().rom_bank_b = val & 0x7F,
        0x3800..=0x3FFF => cart.mbc6().flash_select_b = val == 0x08,
        0x4000..=0x5FFF => {
            if cart.mbc6().flash_select_a && cart.mbc6().flash_enabled {
                let o = cart.mbc6().rom_bank_a as isize * 0x2000 + (idx - 0x4000);
                mbc6_flash_command(cart, o, val);
            }
        }
        0x6000..=0x7FFF => {
            if cart.mbc6().flash_select_b && cart.mbc6().flash_enabled {
                let o = cart.mbc6().rom_bank_b as isize * 0x2000 + (idx - 0x6000);
                mbc6_flash_command(cart, o, val);
            }
        }
        0xA000..=0xAFFF => {
            if cart.mbc6().ram_enabled {
                cart.ram_dirty = true;
                let o = cart.mbc6().ram_bank_a as isize * 0x1000 + (idx - 0xA000);
                cart.ram[o as usize] = val;
            }
        }
        0xB000..=0xBFFF => {
            if cart.mbc6().ram_enabled {
                cart.ram_dirty = true;
                let o = cart.mbc6().ram_bank_b as isize * 0x1000 + (idx - 0xB000);
                cart.ram[o as usize] = val;
            }
        }
        _ => {}
    }
}
