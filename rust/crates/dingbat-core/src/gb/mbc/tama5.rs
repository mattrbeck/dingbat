use super::*;

// TAMA5 (cart type 0xFD). Source: gbdev forum thread "TAMA5 (WIP)"
// (https://gbdev.gg8.se/forums/viewtopic.php?id=469). Two addresses mirrored
// over 0xA000-0xBFFF: 0xA001 register number, 0xA000 one nibble of data.
// Writing register 7 commits ((6) << 4) | (7) as an address-or-command.
// "post #N" cites that thread (Pan Docs has no TAMA5 page). One game: Game de
// Hakken!! Tamagotchi Osutchi to Mesutchi. Chips (post #2): TC8521AM RTC, a
// TMP47C243M MCU ("TAMA6", undumped; clock, buzzer, 32 bytes of SRAM), the
// TAMA5 interface. Only A0 is decoded (post #1). Post #1's prose has register
// 6's read/write polarity backwards; its table is right (post #4).

impl Mbc {
    pub fn tama5_rom_bank(&self) -> usize {
        // Register 0 drives RA14-17, register 1 RA18: 32 banks (post #1).
        let c = self.tama5_ref();
        ((c.regs[0] & 0x0F) as usize) | (((c.regs[1] & 0x01) as usize) << 4)
    }

    pub fn tama5_tama6(&mut self, command: usize) {
        // The MCU's command set (post #1).
        match command {
            0x00 => self.tama5().page_reg = self.tama5().page_reg & !0x08u8, // TIMER ENABLE off
            0x01 => {
                let c = self.tama5();
                c.page_reg |= 0x08u8; // TIMER ENABLE on...
                c.rtc_pages[0][0] = 0; // ...and reset seconds
                c.rtc_pages[0][1] = 0;
            }
            0x04 => {
                let v = self.tama5().regs[5] as isize * 10 + self.tama5().regs[4] as isize;
                self.tama5_set_minutes(v);
            }
            0x05 => {
                let v = self.tama5().regs[5] as isize * 10 + self.tama5().regs[4] as isize;
                self.tama5_set_hours(v);
            }
            0x06 => {
                // Reads back command 0x44's value into C/D (assumed; no 0x46/0x47
                // capture published).
                let m = self.tama5_get_minutes();
                self.tama5().regs[0x0C] = (m % 10) as u8;
                self.tama5().regs[0x0D] = (m / 10) as u8;
            }
            0x07 => {
                let h = self.tama5_get_hours();
                self.tama5().regs[0x0C] = (h % 10) as u8;
                self.tama5().regs[0x0D] = (h / 10) as u8;
            }
            0x10 => self.tama5().page_reg = self.tama5().page_reg & !0x04u8, // ALARM ENABLE off
            0x11 => self.tama5().page_reg = self.tama5().page_reg | 0x04u8,  // ALARM ENABLE on
            _ => {} // 0x03 is seen but unknown; the rest are never seen.
        }
    }

    pub fn tama5_rtc_access(&mut self) {
        // One 4-bit TC8521AM register: number in register 4, value in 5; register
        // 7 bit 0 = read, bits 1-2 = page.
        let page = ((self.tama5().regs[7] as usize) >> 1) & 3;
        let num = (self.tama5().regs[4] as usize) & 0x0F;
        if num >= 0x0D {
            // D, E, F are shared across pages and writes are filtered out. E and F
            // read zero; D is the PAGE register.
            let c = self.tama5();
            if (c.regs[7] & 1) != 0 {
                c.regs[0x0C] = if num == 0x0D { c.page_reg & 0x0F } else { 0u8 };
            }
            return;
        }
        // Unwired RTC bits ignore writes and read zero.
        let mask = TAMA5_RTC_MASK[page][num];
        let c = self.tama5();
        if (c.regs[7] & 1) != 0 {
            c.regs[0x0C] = c.rtc_pages[page][num] & mask;
        } else {
            c.rtc_pages[page][num] = c.regs[5] & mask;
            self.ram_dirty = true;
        }
    }

    pub fn tama5_execute(&mut self) {
        // Run the address-or-command that a write to register 7 just completed.
        let cmd = ((self.tama5().regs[6] as usize) << 4) | (self.tama5().regs[7] as usize);
        match cmd >> 5 {
            0 => {
                // 0x00-0x1F: SRAM write, value staged in registers 4 (low) and 5.
                let a = cmd & 0x1F;
                if a < self.ram.len() {
                    let v = (self.tama5().regs[4] & 0x0F) | ((self.tama5().regs[5] & 0x0F) << 4);
                    self.ram[a] = v;
                    self.ram_dirty = true;
                }
            }
            1 => {
                // 0x20-0x3F: SRAM read, answered in registers C (low) and D (high)
                let a = cmd & 0x1F;
                let v = if a < self.ram.len() { self.ram[a] } else { 0xFFu8 };
                self.tama5().regs[0x0C] = v & 0x0F;
                self.tama5().regs[0x0D] = v >> 4;
            }
            2 => {
                // 0x40-0x5F: TAMA6 command
                self.tama5_tama6(cmd & 0x1F);
            }
            3 => {
                // 0x60-0x7F: "Just echoes the address back" (post #1, unconfirmed
                // in post #10); C and D keep the last result.
            }
            _ => {
                // 0x80 and up: the real-time clock
                self.tama5_rtc_access();
            }
        }
    }

    pub fn tama5_read(&mut self, idx: u16) -> u8 {
        match idx {
            0x0000..=0x3FFF => self.rom[idx as usize],
            0x4000..=0x7FFF => self.rom[self.mbc_rom_bank_offset(self.tama5_rom_bank()) + mbc_rom_offset(idx)],
            0xA000..=0xBFFF => {
                // Only A0 is decoded.
                if (idx & 1) != 0 {
                    return 0xFFu8;
                }
                // Upper four bits undriven (0xF1 and 0xA1 both reported): read high.
                let c = self.tama5_ref();
                match c.reg_index {
                    0x0A => 0xF1u8, // the chip is awake
                    _ => 0xF0u8 | (c.regs[c.reg_index as usize] & 0x0F),
                }
            }
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn tama5_write(&mut self, idx: u16, val: u8) {
        // Writes to 0x0000-0x7FFF are undocumented.
        if !(0xA000..=0xBFFF).contains(&idx) {
            return;
        }
        let cart = &mut self.cartridge;
        if (idx & 1) != 0 {
            cart.tama5().reg_index = val & 0x0F;
        } else {
            let c = cart.tama5();
            c.regs[c.reg_index as usize] = val & 0x0F;
            // Registers 0 and 1 act at once; the rest stage until register 7.
            if cart.tama5().reg_index == 0x07 {
                cart.tama5_execute();
            }
        }
    }
}
