use super::*;

impl Gb {
    pub fn rtc_write(&mut self, reg: usize, val: u8) {
        self.cartridge.ram_dirty = true;
        match reg {
            0 => {
                self.cartridge.mbc3().rtc_live[0] = val & 0x3F;
                // Writing the seconds register resets the sub-second divider
                if self.cartridge.rtc_halted() {
                    self.cartridge.mbc3().rtc_halt_remaining = RTC_SECOND_CYCLES;
                } else {
                    self.rtc_schedule_full();
                }
            }
            1 => self.cartridge.mbc3().rtc_live[1] = val & 0x3F,
            2 => self.cartridge.mbc3().rtc_live[2] = val & 0x1F,
            3 => self.cartridge.mbc3().rtc_live[3] = val,
            4 => {
                // Halting freezes the sub-second remainder; resuming continues from it
                let was_halted = self.cartridge.rtc_halted();
                let now_halted = (val & 0x40) != 0;
                if !was_halted && now_halted {
                    let r = self.rtc_remaining();
                    self.cartridge.mbc3().rtc_halt_remaining = r;
                    self.scheduler.clear(EventType::RtcSecond);
                } else if was_halted && !now_halted {
                    self.scheduler.clear(EventType::RtcSecond);
                    let r = self.cartridge.mbc3().rtc_halt_remaining;
                    self.scheduler.schedule(r, EventType::RtcSecond);
                }
                self.cartridge.mbc3().rtc_live[4] = val & 0xC1;
            }
            _ => {}
        }
    }
}

impl Mbc {
    #[inline]
    pub fn mbc3_ram_bank_top(&self) -> u8 {
        // MBC30 has one more RAM address line, banks 0-7 (Pan Docs, cartridge
        // header; JP Pokemon Crystal). Plain MBC3 keeps 0-3, else open bus
        // (CasualPokePlayer rtc-invalid-banks).
        if self.ram.len() >= 0x2000 * 8 { 0x07u8 } else { 0x03u8 }
    }

    #[inline]
    pub fn mbc3_rom_mask(&self) -> u8 {
        // MBC30 drives 8 ROM-bank bits, MBC3 7; keyed off the image size.
        if self.rom.len() > 0x4000 * 128 { 0xFFu8 } else { 0x7Fu8 }
    }

    pub fn mbc3_rom_map(&self) -> (usize, usize) {
        (0, self.mbc_rom_bank_offset(self.mbc3_ref().rom_bank_num as usize))
    }

    pub fn mbc3_read(&mut self, idx: u16) -> u8 {
        match idx {
            0x0000..=0x3FFF => self.rom[idx as usize],
            0x4000..=0x7FFF => {
                self.rom[self.mbc_rom_bank_offset(self.mbc3_ref().rom_bank_num as usize) + mbc_rom_offset(idx)]
            }
            0xA000..=0xBFFF => {
                let ram_bank_num = self.mbc3_ref().ram_bank_num;
                if ram_bank_num <= self.mbc3_ram_bank_top() {
                    if self.mbc3_ref().ram_enabled && !self.ram.is_empty() {
                        self.ram[self.mbc_ram_bank_offset(ram_bank_num as usize) + self.mbc_ram_offset(idx)]
                    } else {
                        0xFFu8
                    }
                } else if (0x08..=0x0C).contains(&ram_bank_num) {
                    if self.mbc3_ref().has_rtc && self.mbc3_ref().ram_enabled {
                        const MASKS: [u8; 5] = [0x3Fu8, 0x3F, 0x1F, 0xFF, 0xC1];
                        let reg = (ram_bank_num - 8) as usize;
                        self.mbc3_ref().rtc_latched[reg] & MASKS[reg]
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
}

impl Gb {
    pub fn mbc3_write(&mut self, idx: u16, val: u8) {
        match idx {
            0x0000..=0x1FFF => {
                let enabling = (val & 0x0F) == 0x0A;
                if self.cartridge.mbc3().ram_enabled && !enabling {
                    self.cartridge.mbc_save();
                }
                self.cartridge.mbc3().ram_enabled = enabling;
            }
            0x2000..=0x3FFF => {
                let m = self.cartridge.mbc3_rom_mask();
                self.cartridge.mbc3().rom_bank_num = val & m;
                if self.cartridge.mbc3().rom_bank_num == 0 {
                    self.cartridge.mbc3().rom_bank_num = 1;
                }
            }
            0x4000..=0x5FFF => {
                // RAMB is four bits wide: values >= $10 alias, and banks 04-07 /
                // 0D-0F read open bus (CasualPokePlayer rtc-invalid-banks capture).
                self.cartridge.mbc3().ram_bank_num = val & 0x0F;
            }
            0x6000..=0x7FFF => {
                // Latch: ANY write latches, not just Pan Docs' "$00 then $01": a
                // bit-0 edge rule fails CasualPokePlayer latch-rtc-test (hardware capture).
                if self.cartridge.mbc3().has_rtc {
                    let c = self.cartridge.mbc3();
                    c.rtc_latched = c.rtc_live;
                    // Dead field, kept for the save-state payload's shape.
                    c.rtc_latch_prev = val & 1;
                }
            }
            0xA000..=0xBFFF => {
                let ram_bank_num = self.cartridge.mbc3().ram_bank_num;
                if ram_bank_num <= self.cartridge.mbc3_ram_bank_top() {
                    let cart = &mut self.cartridge;
                    if cart.mbc3().ram_enabled && !cart.ram.is_empty() {
                        cart.ram_dirty = true;
                        let o =
                            cart.mbc_ram_bank_offset(cart.mbc3_ref().ram_bank_num as usize) + cart.mbc_ram_offset(idx);
                        cart.ram[o] = val;
                    }
                } else if (0x08..=0x0C).contains(&ram_bank_num)
                    && self.cartridge.mbc3().has_rtc
                    && self.cartridge.mbc3().ram_enabled
                {
                    let reg = (self.cartridge.mbc3().ram_bank_num - 8) as usize;
                    self.rtc_write(reg, val);
                }
            }
            _ => {}
        }
    }
}
