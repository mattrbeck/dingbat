use super::*;

pub fn rtc_write(gb: &mut Gb, reg: isize, val: u8) {
    gb.cartridge.ram_dirty = true;
    match reg {
        0 => {
            gb.cartridge.mbc3().rtc_live[0] = val & 0x3F;
            // Writing the seconds register resets the sub-second divider
            if rtc_halted(&gb.cartridge) {
                gb.cartridge.mbc3().rtc_halt_remaining = RTC_SECOND_CYCLES as isize;
            } else {
                rtc_schedule_full(gb);
            }
        }
        1 => gb.cartridge.mbc3().rtc_live[1] = val & 0x3F,
        2 => gb.cartridge.mbc3().rtc_live[2] = val & 0x1F,
        3 => gb.cartridge.mbc3().rtc_live[3] = val,
        4 => {
            // Halting freezes the sub-second remainder; resuming continues from it
            let was_halted = rtc_halted(&gb.cartridge);
            let now_halted = (val & 0x40) != 0;
            if !was_halted && now_halted {
                let r = rtc_remaining(gb);
                gb.cartridge.mbc3().rtc_halt_remaining = r;
                gb.scheduler.clear(etRtcSecond);
            } else if was_halted && !now_halted {
                gb.scheduler.clear(etRtcSecond);
                let r = gb.cartridge.mbc3().rtc_halt_remaining;
                gb.scheduler.schedule(r, etRtcSecond);
            }
            gb.cartridge.mbc3().rtc_live[4] = val & 0xC1;
        }
        _ => {}
    }
}

#[inline]
pub fn mbc3_ram_bank_top(cart: &Mbc) -> u8 {
    // MBC30 has one more RAM address line, banks 0-7.
    if cart.ram.len() >= 0x2000 * 8 { 0x07u8 } else { 0x03u8 }
}

#[inline]
pub fn mbc3_rom_mask(cart: &Mbc) -> u8 {
    // MBC30 drives 8 ROM-bank bits, MBC3 7; keyed off the image size.
    if cart.rom.len() > 0x4000 * 128 { 0xFFu8 } else { 0x7Fu8 }
}

pub fn mbc3_rom_map(cart: &Mbc) -> (isize, isize) {
    (0, mbc_rom_bank_offset(cart, cart.mbc3_ref().rom_bank_num as isize))
}

pub fn mbc3_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => cart.rom[idx as usize],
        0x4000..=0x7FFF => {
            cart.rom[(mbc_rom_bank_offset(cart, cart.mbc3_ref().rom_bank_num as isize) + mbc_rom_offset(idx)) as usize]
        }
        0xA000..=0xBFFF => {
            let ram_bank_num = cart.mbc3_ref().ram_bank_num;
            if ram_bank_num <= mbc3_ram_bank_top(cart) {
                if cart.mbc3_ref().ram_enabled && cart.ram.len() > 0 {
                    cart.ram[(mbc_ram_bank_offset(cart, ram_bank_num as isize) + mbc_ram_offset(cart, idx)) as usize]
                } else {
                    0xFFu8
                }
            } else if ram_bank_num >= 0x08 && ram_bank_num <= 0x0C {
                if cart.mbc3_ref().has_rtc && cart.mbc3_ref().ram_enabled {
                    const masks: [u8; 5] = [0x3Fu8, 0x3F, 0x1F, 0xFF, 0xC1];
                    let reg = ram_bank_num as isize - 8;
                    cart.mbc3_ref().rtc_latched[reg as usize] & masks[reg as usize]
                } else {
                    0xFFu8
                }
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8,
    }
}

pub fn mbc3_write(gb: &mut Gb, idx: isize, val: u8) {
    match idx {
        0x0000..=0x1FFF => {
            let enabling = (val & 0x0F) == 0x0A;
            if gb.cartridge.mbc3().ram_enabled && !enabling {
                mbc_save(&mut gb.cartridge);
            }
            gb.cartridge.mbc3().ram_enabled = enabling;
        }
        0x2000..=0x3FFF => {
            let m = mbc3_rom_mask(&gb.cartridge);
            gb.cartridge.mbc3().rom_bank_num = val & m;
            if gb.cartridge.mbc3().rom_bank_num == 0 {
                gb.cartridge.mbc3().rom_bank_num = 1;
            }
        }
        0x4000..=0x5FFF => {
            // RAMB is four bits wide: values >= $10 alias.
            gb.cartridge.mbc3().ram_bank_num = val & 0x0F;
        }
        0x6000..=0x7FFF => {
            // Latch: ANY write latches.
            if gb.cartridge.mbc3().has_rtc {
                let c = gb.cartridge.mbc3();
                c.rtc_latched = c.rtc_live;
                // Dead field, kept for the save-state payload's shape.
                c.rtc_latch_prev = val & 1;
            }
        }
        0xA000..=0xBFFF => {
            let ram_bank_num = gb.cartridge.mbc3().ram_bank_num;
            if ram_bank_num <= mbc3_ram_bank_top(&gb.cartridge) {
                let cart = &mut gb.cartridge;
                if cart.mbc3().ram_enabled && cart.ram.len() > 0 {
                    cart.ram_dirty = true;
                    let o =
                        mbc_ram_bank_offset(cart, cart.mbc3_ref().ram_bank_num as isize) + mbc_ram_offset(cart, idx);
                    cart.ram[o as usize] = val;
                }
            } else if ram_bank_num >= 0x08 && ram_bank_num <= 0x0C {
                if gb.cartridge.mbc3().has_rtc && gb.cartridge.mbc3().ram_enabled {
                    let reg = gb.cartridge.mbc3().ram_bank_num as isize - 8;
                    rtc_write(gb, reg, val);
                }
            }
        }
        _ => {}
    }
}
