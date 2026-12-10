use super::*;

// HuC3: MBC5-shaped banking; the low nibble written to 0x0000-0x1FFF picks
// what 0xA000-0xBFFF decodes to (RAM, MCU mailbox, semaphore, IR). Register
// map and clock: gb.rs.

pub fn huc3_exec_extended(cart: &mut Mbc, arg: u8) {
    // Command 0x6's argument selects one of the MCU's higher-level operations.
    match arg {
        0x0 => {
            // copy the running clock into the snapshot registers
            for i in 0..HUC3_CLOCK_LEN as isize {
                let c = cart.huc3();
                c.regs[(HUC3_SNAPSHOT as isize + i) as usize] = c.regs[(HUC3_CLOCK as isize + i) as usize];
            }
        }
        0x1 => {
            // copy the snapshot back onto the running clock, shifting the event
            // deadline by the amount the clock moved
            let before = huc3_now_minutes(cart);
            for i in 0..HUC3_CLOCK_LEN as isize {
                let c = cart.huc3();
                c.regs[(HUC3_CLOCK as isize + i) as usize] = c.regs[(HUC3_SNAPSHOT as isize + i) as usize];
            }
            let delta = huc3_now_minutes(cart) - before;
            if delta != 0 {
                let shifted = nyb3(cart, HUC3_EVENT as isize + 3) * MINUTES_PER_DAY as isize
                    + nyb3(cart, HUC3_EVENT as isize)
                    + delta;
                if shifted >= 0 {
                    set_nyb3(cart, HUC3_EVENT as isize, shifted % MINUTES_PER_DAY as isize);
                    set_nyb3(
                        cart,
                        HUC3_EVENT as isize + 3,
                        (shifted / MINUTES_PER_DAY as isize) % HUC3_DAY_WRAP as isize,
                    );
                }
            }
            cart.ram_dirty = true;
        }
        0x2 => {
            // Robot Poncots spins on 0x62 until the response nibble is 1.
            cart.huc3().response = 1;
        }
        _ => {} // 0xE is the tone generator; the rest are unobserved
    }
}

pub fn huc3_execute(cart: &mut Mbc) {
    // Command in bits 6-4, argument in bits 3-0.
    let arg = cart.huc3().mailbox & 0x0F;
    match (cart.huc3().mailbox >> 4) & 0x07 {
        1 => {
            // read the addressed nibble, then step the address on
            let c = cart.huc3();
            c.response = c.regs[c.access_addr as usize];
            c.access_addr = c.access_addr + 1; // 8 bits wide: 0xFF wraps to 0
        }
        3 => {
            // write the addressed nibble, then step the address on
            let c = cart.huc3();
            c.regs[c.access_addr as usize] = arg;
            c.access_addr = c.access_addr + 1;
            cart.ram_dirty = true;
        }
        4 => {
            let c = cart.huc3();
            c.access_addr = (c.access_addr & 0xF0) | arg;
        }
        5 => {
            let c = cart.huc3();
            c.access_addr = (c.access_addr & 0x0F) | (arg << 4);
        }
        6 => huc3_exec_extended(cart, arg),
        _ => {} // 0 and 7 never seen; 2 is unexplained
    }
}

pub fn huc3_window_read(cart: &Mbc, idx: isize) -> u8 {
    // A12-A0 do not reach the chip: the window aliases one register.
    let c = cart.huc3_ref();
    match c.mode {
        0x0C => 0x80u8 | (c.mailbox & 0x70) | (c.response & 0x0F),
        0x0D => 0x80u8 | (c.mailbox & 0x7C) | 1u8,
        0x0E => 0xC0u8, // IR, as HuC1
        0x00 | 0x0A => {
            if cart.ram.len() > 0 {
                cart.ram[(mbc_ram_bank_offset(cart, c.ram_bank_num as isize) + mbc_ram_offset(cart, idx)) as usize]
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8, // 0xB is write-only, every other mode reads open bus
    }
}

pub fn huc3_window_write(cart: &mut Mbc, val: u8) -> bool {
    // True when the write went to the MCU interface rather than to cart RAM.
    match cart.huc3().mode {
        0x0B => {
            cart.huc3().mailbox = val & 0x7F; // D7 is not connected
            true
        }
        0x0C => true, // response mailbox: read-only
        0x0D => {
            // Clearing the semaphore requests execution.
            if (val & 1) == 0 {
                huc3_execute(cart);
            }
            true
        }
        0x0E => {
            cart.huc3().cart_ir = (val & 1) != 0;
            true
        }
        _ => false, // 0xA falls through to RAM; 0 and the rest drop the write
    }
}

pub fn huc3_rom_map(cart: &Mbc) -> (isize, isize) {
    (0, mbc_rom_bank_offset(cart, cart.huc3_ref().rom_bank_num as isize))
}

pub fn huc3_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => cart.rom[idx as usize],
        0x4000..=0x7FFF => {
            // Bank 0 is mappable here, as on MBC5
            cart.rom[(mbc_rom_bank_offset(cart, cart.huc3_ref().rom_bank_num as isize) + mbc_rom_offset(idx)) as usize]
        }
        0xA000..=0xBFFF => huc3_window_read(cart, idx),
        _ => 0xFFu8,
    }
}

pub fn huc3_write(gb: &mut Gb, idx: isize, val: u8) {
    let cart = &mut gb.cartridge;
    match idx {
        0x0000..=0x1FFF => {
            let m = val & 0x0F;
            // Steering the window off RAM is this mapper's RAM disable: flush.
            if cart.huc3().mode == 0x0A && m != 0x0A {
                mbc_save(cart);
            }
            cart.huc3().mode = m;
        }
        0x2000..=0x3FFF => cart.huc3().rom_bank_num = val & 0x7F,
        0x4000..=0x5FFF => cart.huc3().ram_bank_num = val, // width undocumented
        0x6000..=0x7FFF => {}                              // games write 0x01 at boot
        0xA000..=0xBFFF => {
            if huc3_window_write(cart, val) {
                return;
            }
            if cart.huc3().mode == 0x0A && cart.ram.len() > 0 {
                cart.ram_dirty = true;
                let o = mbc_ram_bank_offset(cart, cart.huc3_ref().ram_bank_num as isize) + mbc_ram_offset(cart, idx);
                cart.ram[o as usize] = val;
            }
        }
        _ => {}
    }
}
