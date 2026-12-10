//! Port of src/dingbat/nds/io/cart.nim.
//!
//! PORT: the `irq9`, `irq7`, `sched` cursors are parameters (PORT_NOTES.md,
//! "Cursors"); `export backup, cartcrypt` -> call `backup::` / `cartcrypt::`.

use crate::nds::*;

pub fn chip_id_for(size: isize, ir: bool) -> u32 {
    let mb = core::cmp::max(1, size >> 20);
    let mut p: isize = 1;
    while p < mb {
        p = p << 1;
    }
    let size = if p <= 128 { p - 1 } else { 0x100 - p / 256 };
    let mut result = 0xC2u32 | ((size as u32) << 8);
    if p >= 128 {
        result = result | 0x8000_0000u32;
    }
    if ir {
        result = result | 0x0001_0000u32;
    }
    result
}

impl Cart {
    pub fn sync_key2(&mut self, seed0: u64) {
        self.card_k2 = cartcrypt::init_key2(seed0, cartcrypt::KEY2_SEED1);
        self.con_k2 = self.card_k2.clone();
        self.card_k2_on = true;
        for cpu in 0..=1 {
            self.seed_lo[cpu] = [(seed0 & 0xFFFF_FFFFu64) as u32, (cartcrypt::KEY2_SEED1 & 0xFFFF_FFFFu64) as u32];
            self.seed_hi[cpu] = [(seed0 >> 32) as u32, (cartcrypt::KEY2_SEED1 >> 32) as u32];
        }
    }

    pub fn set_key1_table(&mut self, table: Vec<u8>) {
        self.key1_table = table;
        if self.key1_table.len() as isize == cartcrypt::KEY1_TABLE_SIZE && self.rom.len() >= 0x10 {
            self.key1 = cartcrypt::init_key1(&self.key1_table, cartcrypt::gamecode(&self.rom), 2, 8);
        }
        self.secure = cartcrypt::card_secure_area(&self.rom, &self.key1_table);
    }
}

pub fn new_cart(rom: Vec<u8>) -> Cart {
    let size = rom.len() as isize;
    let ir = size > 0x0C && rom[0x0C] == b'I';
    let sel = if size > 0x13 { rom[0x13] } else { 0u8 };
    // PORT: cursors irq9, irq7, sched not stored.
    let mut result =
        Cart { rom, chip_id: chip_id_for(size, ir), backup: backup::new_backup(), mode: cmMain, ..Default::default() };
    if size == 0 {
        result.chip_id = 0xFFFF_FFFFu32;
    }
    result.backup.ir = ir;
    if size > 0x0E && result.rom[0x0C] == b'A' && result.rom[0x0D] == b'R' && result.rom[0x0E] == b'F' {
        result.backup.force_kind(bkEeprom);
    }
    result.set_key1_table(Vec::new());
    result.sync_key2(cartcrypt::card_seed0(0, sel));
    result
}

impl Cart {
    pub fn power_on(&mut self) {
        self.in_reset = true;
        self.mode = cmRaw;
        self.romctrl = 0;
    }

    #[inline]
    pub fn byte_cycles(&self) -> i64 {
        if (self.romctrl & (1u32 << 27)) != 0 { 16 } else { 10 }
    }

    pub fn schedule_word(&mut self, sched: &mut NdsScheduler, first: bool) {
        let mut bytes = 4i64;
        if first {
            bytes += 8 + (self.romctrl & 0x1FFF) as i64;
        } else if (self.pos & 0x1FF) == 0 && (self.romctrl & (1u32 << 28)) != 0 {
            bytes += ((self.romctrl >> 16) & 0x3F) as i64;
        }
        let at = sched.now + bytes * self.byte_cycles();
        sched::schedule(sched, at, evCartDone);
    }

    pub fn rom_byte(&self, a: isize) -> u8 {
        if self.rom.len() == 0 {
            return 0xFF;
        }
        self.rom[(a % self.rom.len() as isize) as usize]
    }

    pub fn finish_irq(&mut self, irq9: &mut IrqCtl, irq7: &mut IrqCtl) {
        if (self.auxspicnt & 0x4000) != 0 {
            (if self.owner_arm7 { irq7 } else { irq9 }).raise_irq(irqCartDone);
        }
    }

    pub fn fill_chip_id(&mut self, len: isize) {
        for i in 0..len {
            self.buf[i as usize] = ((self.chip_id >> (8 * (i & 3))) & 0xFF) as u8;
        }
    }

    pub fn reply_raw(&mut self, cmd: [u8; 8], len: isize) {
        match cmd[0] {
            0x00 => {
                for i in 0..len {
                    self.buf[i as usize] = self.rom_byte(i & 0xFFF);
                }
            }
            0x90 => self.fill_chip_id(len),
            0x3C => {
                for i in 0..len {
                    self.buf[i as usize] = 0xFF;
                }
                if self.key1_table.len() > 0 {
                    self.mode = cmKey1;
                }
            }
            _ => {
                for i in 0..len {
                    self.buf[i as usize] = 0xFF;
                }
            }
        }
    }

    pub fn reply_key1(&mut self, wire: [u8; 8], len: isize) -> [u8; 8] {
        let mut lo = ((wire[4] as u32) << 24) | ((wire[5] as u32) << 16) | ((wire[6] as u32) << 8) | wire[7] as u32;
        let mut hi = ((wire[0] as u32) << 24) | ((wire[1] as u32) << 16) | ((wire[2] as u32) << 8) | wire[3] as u32;
        self.key1.decrypt64(&mut lo, &mut hi);
        let mut cmd = [0u8; 8];
        for i in 0..=3u32 {
            cmd[i as usize] = (hi >> (24 - 8 * i)) as u8;
            cmd[4 + i as usize] = (lo >> (24 - 8 * i)) as u8;
        }
        self.key1_repeat = cmd == self.last_cmd;
        if !self.key1_repeat {
            self.sec_pos = 0;
        }
        self.last_cmd = cmd;
        let result = cmd;
        for i in 0..len {
            self.buf[i as usize] = 0;
        }
        match cmd[0] >> 4 {
            0x1 => self.fill_chip_id(len),
            0x2 => {
                let blk = (((cmd[0] as isize) & 0xF) << 12) | ((cmd[1] as isize) << 4) | ((cmd[2] as isize) >> 4);
                let base = blk * 0x1000;
                for i in 0..len {
                    let a = base + ((self.sec_pos + i) & 0xFFF);
                    self.buf[i as usize] = if a >= 0x4000 && a < 0x8000 && self.secure.len() == 0x4000 {
                        self.secure[(a - 0x4000) as usize]
                    } else {
                        self.rom_byte(a)
                    };
                }
                self.sec_pos += len;
            }
            _ => {}
        }
        result
    }

    pub fn after_key1(&mut self) {
        if (self.chip_id & 0x8000_0000u32) != 0 && !self.key1_repeat {
            return;
        }
        match self.last_cmd[0] >> 4 {
            0x4 => {
                let mmmnnn = (((self.last_cmd[2] as u32) & 0xF) << 20)
                    | ((self.last_cmd[3] as u32) << 12)
                    | ((self.last_cmd[4] as u32) << 4)
                    | ((self.last_cmd[5] as u32) >> 4);
                let sel = if self.rom.len() > 0x13 { self.rom[0x13] } else { 0u8 };
                self.card_k2.seed(cartcrypt::card_seed0(mmmnnn, sel), cartcrypt::KEY2_SEED1);
            }
            0x6 => self.card_k2_on = false,
            0xA => self.mode = cmMain,
            _ => {}
        }
    }

    pub fn reply_main(&mut self, cmd: [u8; 8], len: isize) {
        match cmd[0] {
            0xB7 => {
                let mut a =
                    ((cmd[1] as isize) << 24) | ((cmd[2] as isize) << 16) | ((cmd[3] as isize) << 8) | cmd[4] as isize;
                if a < 0x8000 {
                    a = 0x8000 + (a & 0x1FF);
                }
                for i in 0..len {
                    self.buf[i as usize] = self.rom_byte((a & !0xFFF) + ((a + i) & 0xFFF));
                }
            }
            0xB8 => self.fill_chip_id(len),
            _ => {
                for i in 0..len {
                    self.buf[i as usize] = 0;
                }
            }
        }
    }

    pub fn crypt_stream(&mut self, s: &mut [u8], card_on: bool, con_on: bool) {
        // PORT: Key2 has no PartialEq in types.rs: compare the fields.
        if card_on && con_on && self.card_k2.x == self.con_k2.x && self.card_k2.y == self.con_k2.y {
            self.card_k2.skip(s.len() as isize);
            self.con_k2 = self.card_k2.clone();
            return;
        }
        for i in 0..s.len() {
            if card_on {
                s[i] = s[i] ^ self.card_k2.next();
            }
            if con_on {
                s[i] = s[i] ^ self.con_k2.next();
            }
        }
    }

    pub fn start_transfer(&mut self, irq9: &mut IrqCtl, irq7: &mut IrqCtl, sched: &mut NdsScheduler) {
        let bs = (self.romctrl >> 24) & 7;
        let len: isize = if bs == 0 {
            0
        } else if bs == 7 {
            4
        } else {
            0x100 << bs
        };
        self.buf.resize(len as usize, 0);
        self.pos = 0;
        if self.rom.len() == 0 || self.in_reset {
            for i in 0..len {
                self.buf[i as usize] = 0xFF;
            }
        } else {
            let con_cmd = (self.romctrl & (1u32 << 22)) != 0;
            let con_data = (self.romctrl & (1u32 << 13)) != 0;
            let gaps = (self.romctrl & (1u32 << 28)) != 0;
            let mode = self.mode;
            let card_on = self.card_k2_on && mode != cmRaw;
            let mut cmd = self.command;
            self.crypt_stream(&mut cmd, card_on && mode == cmMain, con_cmd);
            match mode {
                cmRaw => self.reply_raw(cmd, len),
                cmKey1 => cmd = self.reply_key1(cmd, len),
                cmMain => self.reply_main(cmd, len),
            }
            let _ = cmd;
            let mut gap = vec![0u8; if gaps { (self.romctrl & 0x1FFF) as usize } else { 0 }];
            self.crypt_stream(&mut gap, card_on, con_data);
            let gap2 = ((self.romctrl >> 16) & 0x3F) as isize;
            let mut i: isize = 0;
            while i < len {
                let n = core::cmp::min(0x200, len - i);
                // PORT: Nim passes c.buf's slice as the stream while crypt_stream
                // takes c; the buffer is moved out around the call.
                let mut buf = core::mem::take(&mut self.buf);
                self.crypt_stream(&mut buf[i as usize..(i + n) as usize], card_on, con_data);
                self.buf = buf;
                i += n;
                if gaps && i < len && gap2 > 0 {
                    gap.resize(gap2 as usize, 0);
                    self.crypt_stream(&mut gap, card_on, con_data);
                }
            }
            // PORT: dropped when defined(ndsdebug) (cartlog)
            if mode == cmKey1 {
                self.after_key1();
            }
        }
        if len == 0 {
            self.romctrl = self.romctrl & !0x8080_0000u32;
            self.finish_irq(irq9, irq7);
        } else {
            self.schedule_word(sched, true);
        }
    }

    pub fn word_ready(&mut self) {
        if (self.romctrl & 0x8000_0000u32) != 0 && self.pos < self.buf.len() as isize {
            self.romctrl = self.romctrl | 0x0080_0000u32;
        }
    }

    pub fn read_data(&mut self, irq9: &mut IrqCtl, irq7: &mut IrqCtl, sched: &mut NdsScheduler) -> u32 {
        if (self.romctrl & 0x0080_0000u32) == 0 {
            return self.last_word;
        }
        let mut result: u32 = 0;
        for i in 0..=3 {
            result = result | ((self.buf[(self.pos + i) as usize] as u32) << (8 * i));
        }
        self.last_word = result;
        self.pos += 4;
        self.romctrl = self.romctrl & !0x0080_0000u32;
        if self.pos >= self.buf.len() as isize {
            self.romctrl = self.romctrl & !0x8000_0000u32;
            self.finish_irq(irq9, irq7);
        } else {
            self.schedule_word(sched, false);
        }
        result
    }

    pub fn data_ready(&self) -> bool {
        (self.romctrl & 0x0080_0000u32) != 0
    }

    pub fn read_reg(&mut self, sched: &mut NdsScheduler, offset: u32) -> u32 {
        match offset {
            0x1A0 => {
                let busy = if sched.now < self.spi_busy_until { 0x80u32 } else { 0 };
                (self.auxspicnt as u32) | busy | ((self.spi_out as u32) << 16)
            }
            0x1A4 => self.romctrl,
            _ => 0,
        }
    }
}

pub fn spi_byte_cycles(cnt: u16) -> i64 {
    const HZ: [i64; 4] = [4_000_000i64, 2_000_000, 1_000_000, 512 * 1024];
    (8 * sched::MASTER_HZ as i64 + HZ[(cnt & 3) as usize] - 1) / HZ[(cnt & 3) as usize]
}

impl Cart {
    #[inline]
    pub fn spi_selected(&self) -> bool {
        (self.auxspicnt & 0xA000u16) == 0xA000
    }

    pub fn write_reg(
        &mut self,
        irq9: &mut IrqCtl,
        irq7: &mut IrqCtl,
        sched: &mut NdsScheduler,
        offset: u32,
        v: u32,
        mask: u32,
        pc: u32,
        from7: bool,
    ) {
        match offset {
            0x1A0 => {
                if (mask & 0xFFFF) != 0 {
                    let was = self.spi_selected();
                    self.auxspicnt = (self.auxspicnt & !(mask as u16)) | ((v as u16) & (mask as u16));
                    if was && !self.spi_selected() {
                        self.backup.deselect();
                    }
                }
                if (mask & 0x00FF_0000u32) != 0 && self.spi_selected() {
                    self.spi_out = self.backup.transfer((v >> 16) as u8, pc);
                    self.spi_busy_until = sched.now + spi_byte_cycles(self.auxspicnt);
                    // PORT: dropped when defined(ndsdebug) (spilog)
                    if (self.auxspicnt & 0x40) == 0 {
                        self.backup.deselect();
                    }
                }
            }
            0x1A4 => {
                let was_busy = (self.romctrl & 0x8000_0000u32) != 0;
                let ready = self.romctrl & 0x0080_0000u32;
                let reset_released = (self.romctrl & 0x2000_0000u32) != 0;
                self.romctrl = (((self.romctrl & !mask) | (v & mask)) & !0x0080_8000u32) | ready;
                if reset_released {
                    self.romctrl = self.romctrl | 0x2000_0000u32;
                }
                if (v & mask & 0x8000u32) != 0 {
                    let cpu = if from7 { 1 } else { 0 };
                    let s0 = (self.seed_lo[cpu][0] as u64) | (((self.seed_hi[cpu][0] & 0x7F) as u64) << 32);
                    let s1 = (self.seed_lo[cpu][1] as u64) | (((self.seed_hi[cpu][1] & 0x7F) as u64) << 32);
                    self.con_k2.seed(s0, s1);
                }
                if self.in_reset && (self.romctrl & 0x2000_0000u32) != 0 {
                    self.in_reset = false;
                    self.mode = cmRaw;
                    self.card_k2 = cartcrypt::init_key2(cartcrypt::KEY2_PRE_SEED0, cartcrypt::KEY2_SEED1);
                    self.card_k2_on = true;
                }
                if (self.romctrl & 0x8000_0000u32) != 0 && !was_busy {
                    self.start_transfer(irq9, irq7, sched);
                } else if was_busy && (self.romctrl & 0x8000_0000u32) == 0 {
                    sched::cancel(sched, evCartDone);
                    self.romctrl = self.romctrl & !0x0080_0000u32;
                }
            }
            0x1A8 | 0x1AC => {
                let base = (offset - 0x1A8) as usize;
                for i in 0..=3usize {
                    if ((mask >> (8 * i)) & 0xFF) != 0 {
                        self.command[base + i] = ((v >> (8 * i)) & 0xFF) as u8;
                    }
                }
            }
            0x1B0 | 0x1B4 => {
                let cpu = if from7 { 1 } else { 0 };
                let k = ((offset - 0x1B0) / 4) as usize;
                self.seed_lo[cpu][k] = (self.seed_lo[cpu][k] & !mask) | (v & mask);
            }
            0x1B8 => {
                let cpu = if from7 { 1 } else { 0 };
                if (mask & 0x7F) != 0 {
                    self.seed_hi[cpu][0] = v & 0x7F;
                }
                if (mask & 0x7F_0000) != 0 {
                    self.seed_hi[cpu][1] = (v >> 16) & 0x7F;
                }
            }
            _ => {}
        }
    }
}
