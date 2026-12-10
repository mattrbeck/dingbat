use super::*;

// MBC7 (cart type $22): accelerometer + 93LC56 EEPROM. `ram` holds the EEPROM's
// 128 words as 256 bytes, word N little-endian at ram[2N] (the .sav layout).

pub const MBC7_ACCEL_CENTRE: isize = 0x81D0;
pub const MBC7_ACCEL_PER_G: isize = 0x70;
pub const MBC7_ACCEL_UNLATCHED: u16 = 0x8000u16;

pub const MBC7_EE_DO: u8 = 0x01u8;
pub const MBC7_EE_DI: u8 = 0x02u8;
pub const MBC7_EE_CLK: u8 = 0x40u8;
pub const MBC7_EE_CS: u8 = 0x80u8;

pub const MBC7_EE_WORDS: isize = 128;
pub const MBC7_EE_CMD_DONE: u16 = 1u16 << 10;

pub const EE_OP_EXT: isize = 0;
pub const EE_OP_WRITE: isize = 1;
pub const EE_OP_READ: isize = 2;
pub const EE_OP_ERASE: isize = 3;
pub const EE_EXT_EWDS: isize = 0;
pub const EE_EXT_WRAL: isize = 1;
pub const EE_EXT_ERAL: isize = 2;
pub const EE_EXT_EWEN: isize = 3;

pub const MBC7_EE_BUSY_POLLS: isize = 4;

// ---- EEPROM array ----

impl Mbc {
    #[inline]
    pub fn ee_load(&self, index: isize) -> u16 {
        let i = ((index & (MBC7_EE_WORDS - 1)) * 2) as usize;
        (self.ram[i] as u16) | ((self.ram[i + 1] as u16) << 8)
    }

    #[inline]
    pub fn ee_store(&mut self, index: isize, val: u16) {
        let i = ((index & (MBC7_EE_WORDS - 1)) * 2) as usize;
        self.ram[i] = (val & 0xFF) as u8;
        self.ram[i + 1] = (val >> 8) as u8;
    }

    pub fn ee_fill(&mut self, val: u16) {
        for w in 0..MBC7_EE_WORDS {
            self.ee_store(w, val);
        }
    }

    // ---- EEPROM protocol ----

    #[inline]
    pub fn ee_opcode(&self) -> isize {
        ((self.mbc7_ref().instr_shift >> 8) as isize) & 3
    }
    #[inline]
    pub fn ee_address(&self) -> isize {
        (self.mbc7_ref().instr_shift & 0x7F) as isize
    }
    #[inline]
    pub fn ee_extended(&self) -> isize {
        ((self.mbc7_ref().instr_shift >> 6) as isize) & 3
    }
    #[inline]
    pub fn ee_instruction_complete(&self) -> bool {
        (self.mbc7_ref().instr_shift & MBC7_EE_CMD_DONE) != 0
    }
    #[inline]
    pub fn ee_busy(&self) -> bool {
        self.mbc7_ref().instr_shift == 0 && self.mbc7_ref().bits_to_shift > 0
    }

    pub fn ee_begin_instruction(&mut self) {
        match self.ee_opcode() {
            EE_OP_READ => {
                // 2.7: a dummy zero bit (this edge) precedes the word, MSB first.
                let v = self.ee_load(self.ee_address());
                self.mbc7().data_reg = v;
                self.mbc7().bits_to_shift = 16;
                self.mbc7().pin_do = false;
            }
            EE_OP_WRITE => {
                self.mbc7().data_reg = 0;
                self.mbc7().bits_to_shift = 16;
            }
            EE_OP_ERASE => {
                // Programming starts when CS falls (2.4).
                self.mbc7().bits_to_shift = 0;
            }
            _ => match self.ee_extended() {
                EE_EXT_EWEN => self.mbc7().write_enabled = true,
                EE_EXT_EWDS => self.mbc7().write_enabled = false,
                EE_EXT_WRAL => {
                    self.mbc7().data_reg = 0;
                    self.mbc7().bits_to_shift = 16;
                }
                _ => {
                    // ERAL: like ERASE, pending until CS falls (2.5)
                    self.mbc7().bits_to_shift = 0;
                }
            },
        }
    }

    pub fn ee_clock(&mut self, di: bool) {
        // One rising CLK edge with CS high.
        if self.mbc7_ref().instr_shift == 0 {
            if self.mbc7_ref().bits_to_shift > 0 {
                // Busy: a clocking poll counts down.
                self.mbc7().bits_to_shift -= 1;
            } else if di {
                // 2.1: Start bit = first rising edge with CS and DI both high.
                self.mbc7().instr_shift = 1;
            }
            return;
        }
        if !self.ee_instruction_complete() {
            let c = self.mbc7();
            c.instr_shift = (c.instr_shift << 1) | (di as u16);
            if self.ee_instruction_complete() {
                self.ee_begin_instruction();
            }
            return;
        }
        match self.ee_opcode() {
            EE_OP_READ => {
                let c = self.mbc7();
                c.pin_do = (c.data_reg & 0x8000) != 0;
                c.data_reg = c.data_reg << 1;
                c.bits_to_shift -= 1;
                if c.bits_to_shift == 0 {
                    // 2.7: with CS held high the read continues at the next word.
                    let next = (self.ee_address() + 1) & (MBC7_EE_WORDS - 1);
                    let c = self.mbc7();
                    c.instr_shift = (c.instr_shift & !0x7Fu16) | (next as u16);
                    let v = self.ee_load(next);
                    self.mbc7().data_reg = v;
                    self.mbc7().bits_to_shift = 16;
                }
            }
            EE_OP_WRITE | EE_OP_EXT => {
                // WRITE/WRAL take 16 data bits; the others ignore clocks (3.2).
                let c = self.mbc7();
                if c.bits_to_shift > 0 {
                    c.data_reg = (c.data_reg << 1) | (di as u16);
                    c.bits_to_shift -= 1;
                }
            }
            _ => {}
        }
    }

    pub fn ee_deselect(&mut self) {
        // CS has fallen: the chip resets (3.1); a completed program instruction
        // starts its self-timed cycle here. Without a prior EWEN it is dropped.
        let mut programmed = false;
        if self.ee_instruction_complete() && self.mbc7_ref().write_enabled && self.mbc7_ref().bits_to_shift == 0 {
            match self.ee_opcode() {
                EE_OP_WRITE => {
                    let a = self.ee_address();
                    let d = self.mbc7_ref().data_reg;
                    self.ee_store(a, d);
                    programmed = true;
                }
                EE_OP_ERASE => {
                    let a = self.ee_address();
                    self.ee_store(a, 0xFFFF);
                    programmed = true;
                }
                EE_OP_EXT => match self.ee_extended() {
                    EE_EXT_ERAL => {
                        self.ee_fill(0xFFFF);
                        programmed = true;
                    }
                    EE_EXT_WRAL => {
                        // 2.9: WRAL includes an automatic ERAL cycle.
                        let d = self.mbc7_ref().data_reg;
                        self.ee_fill(d);
                        programmed = true;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        self.mbc7().instr_shift = 0;
        // 3.4: Ready/Busy shows on DO once CS rises again after a program start.
        self.mbc7().bits_to_shift = if programmed { MBC7_EE_BUSY_POLLS } else { 0 };
        if programmed {
            self.ram_dirty = true;
        }
        self.mbc7().pin_do = true;
    }

    pub fn ee_do_level(&self) -> bool {
        // DO is High-Z (reads 1) except during a READ or a Ready/Busy check.
        if !self.mbc7_ref().pin_cs {
            true
        } else if self.ee_busy() {
            false // 3.4: "DO low indicates ... in progress"
        } else if self.ee_instruction_complete() && self.ee_opcode() == EE_OP_READ {
            self.mbc7_ref().pin_do
        } else {
            true
        }
    }

    pub fn ee_port_read(&mut self) -> u8 {
        // Ax8x read: bit 0 is DO; DI/CLK/CS read back the levels last written.
        let mut result = if self.ee_do_level() { MBC7_EE_DO } else { 0u8 };
        if self.mbc7_ref().pin_di {
            result = result | MBC7_EE_DI;
        }
        if self.mbc7_ref().pin_clk {
            result = result | MBC7_EE_CLK;
        }
        if self.mbc7_ref().pin_cs {
            result = result | MBC7_EE_CS;
        }
        // A status poll is what lets the emulated cycle run down.
        if self.mbc7_ref().pin_cs && self.ee_busy() {
            self.mbc7().bits_to_shift -= 1;
        }
        result
    }

    pub fn ee_port_write(&mut self, val: u8) {
        // Ax8x write: only edges matter.
        let cs = (val & MBC7_EE_CS) != 0;
        let clk = (val & MBC7_EE_CLK) != 0;
        let di = (val & MBC7_EE_DI) != 0;
        if self.mbc7_ref().pin_cs && !cs {
            self.ee_deselect();
        } else if cs && clk && !self.mbc7_ref().pin_clk {
            self.ee_clock(di);
        }
        let c = self.mbc7();
        c.pin_cs = cs;
        c.pin_clk = clk;
        c.pin_di = di;
    }
}

// ---- Accelerometer ----

pub fn accel_sample(g: f64) -> u16 {
    // Clamped to 16 bits.
    let mut v = MBC7_ACCEL_CENTRE as f64 + g * MBC7_ACCEL_PER_G as f64;
    if v < 0.0 {
        v = 0.0;
    }
    if v > 65535.0 {
        v = 65535.0;
    }
    ((v + 0.5) as isize) as u16
}

impl Mbc {
    pub fn set_accelerometer(&mut self, x: f64, y: f64) {
        // Frontend tilt, -1.0 .. 1.0 per axis. A no-op on mappers other than MBC7.
        if let MbcKind::Mbc7(c) = &mut self.kind {
            c.accel_x = x;
            c.accel_y = y;
        }
    }

    pub fn mbc7_reg_read(&mut self, reg: isize) -> u8 {
        // Register select = address bits 4-7.
        match reg {
            0x2 => (self.mbc7_ref().x_sample & 0xFF) as u8,
            0x3 => (self.mbc7_ref().x_sample >> 8) as u8,
            0x4 => (self.mbc7_ref().y_sample & 0xFF) as u8,
            0x5 => (self.mbc7_ref().y_sample >> 8) as u8,
            0x6 => 0x00u8,
            0x8 => self.ee_port_read(),
            _ => 0xFFu8,
        }
    }

    pub fn mbc7_reg_write(&mut self, reg: isize, val: u8) {
        match reg {
            0x0 => {
                // $55 erases the latched data.
                if val == 0x55 {
                    let c = self.mbc7();
                    c.x_sample = MBC7_ACCEL_UNLATCHED;
                    c.y_sample = MBC7_ACCEL_UNLATCHED;
                    c.latch_armed = true;
                }
            }
            0x1 => {
                // $AA latches; re-latching without an erase first does nothing.
                let c = self.mbc7();
                if val == 0xAA && c.latch_armed {
                    c.x_sample = accel_sample(c.accel_x);
                    c.y_sample = accel_sample(c.accel_y);
                    c.latch_armed = false;
                }
            }
            0x8 => self.ee_port_write(val),
            _ => {}
        }
    }

    // ---- Mapper interface ----

    #[inline]
    pub fn mbc7_registers_enabled(&self) -> bool {
        self.mbc7_ref().ram_enabled && self.mbc7_ref().ram_enable2
    }

    pub fn mbc7_rom_map(&self) -> (isize, isize) {
        (0, self.mbc_rom_bank_offset(self.mbc7_ref().rom_bank_num as isize))
    }

    pub fn mbc7_read(&mut self, idx: isize) -> u8 {
        match idx {
            0x0000..=0x3FFF => self.rom[idx as usize],
            0x4000..=0x7FFF => {
                self.rom
                    [(self.mbc_rom_bank_offset(self.mbc7_ref().rom_bank_num as isize) + mbc_rom_offset(idx)) as usize]
            }
            0xA000..=0xAFFF => {
                if self.mbc7_registers_enabled() {
                    self.mbc7_reg_read((idx >> 4) & 0xF)
                } else {
                    0xFFu8
                }
            }
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn mbc7_write(&mut self, idx: isize, val: u8) {
        let cart = &mut self.cartridge;
        match idx {
            0x0000..=0x1FFF => {
                // RAM Enable 1; dropping the gate flushes the save.
                let enabling = (val & 0x0F) == 0x0A;
                if cart.mbc7().ram_enabled && !enabling {
                    cart.mbc_save();
                }
                cart.mbc7().ram_enabled = enabling;
            }
            0x2000..=0x3FFF => {
                cart.mbc7().rom_bank_num = val & 0x7F;
            }
            0x4000..=0x5FFF => {
                // RAM Enable 2: $40 enables, anything else disables.
                cart.mbc7().ram_enable2 = val == 0x40;
            }
            0xA000..=0xAFFF => {
                if cart.mbc7_registers_enabled() {
                    cart.mbc7_reg_write((idx >> 4) & 0xF, val);
                }
            }
            _ => {}
        }
    }
}
