//! The card's save chip on the slot-1 SPI bus: EEPROM, FRAM or FLASH (GBATEK
//! "DS Cartridge Backup"). Neither type nor size is in the cart header; how
//! the chip is detected, how a save file is fitted and the Assumed parts are in
//! docs/nds/saves.md. An infrared cart (gamecode 'I') puts an IR controller in
//! front of the chip; no IR peer is modelled.

use crate::nds::*;

pub const KB: usize = 1024;
// GBATEK's chip list.
pub const FLASH_SIZES: [usize; 4] = [256 * KB, 512 * KB, 1024 * KB, 8192 * KB];
pub const FOOTER_MARK: &[u8] = b"|<--Snip above here to create a raw sav by excluding this ";

impl Backup {
    pub fn new() -> Self {
        Backup { kind: bkAuto, detected: true, ..Default::default() }
    }
}

pub fn addr_bytes(k: BackupKind) -> isize {
    match k {
        bkEeprom512 => 1,
        bkEeprom | bkFram => 2,
        bkAuto | bkNone | bkEeprom128k | bkFlash => 3,
    }
}

pub fn chip_size(k: BackupKind, have: usize) -> usize {
    match k {
        bkEeprom512 => 512,
        bkEeprom => {
            if (1..=8 * KB).contains(&have) {
                8 * KB
            } else {
                64 * KB
            }
        }
        bkFram => 32 * KB,
        bkEeprom128k => 128 * KB,
        bkFlash => {
            if have == 0 {
                return 512 * KB;
            }
            for s in FLASH_SIZES {
                if s >= have {
                    return s;
                }
            }
            FLASH_SIZES[FLASH_SIZES.len() - 1]
        }
        bkAuto | bkNone => 0,
    }
}

pub fn image_len(save: &[u8]) -> usize {
    let len = save.len();
    let result = len;
    let m = FOOTER_MARK.len();
    if len >= m {
        for i in len.saturating_sub(1024)..=(len - m) {
            if save[i..i + m] == *FOOTER_MARK {
                return i;
            }
        }
    }
    result
}

pub fn is_padding(d: &[u8], size: usize) -> bool {
    let mut ff = true;
    let mut zero = true;
    let mut mirror = true;
    for iu in size..d.len() {
        if d[iu] != 0xFF {
            ff = false;
        }
        if d[iu] != 0x00 {
            zero = false;
        }
        if size == 0 || d[iu] != d[iu % size] {
            mirror = false;
        }
    }
    ff || zero || mirror
}

impl Backup {
    pub fn fit(&mut self, k: BackupKind) {
        let have = self.data.len();
        let size = chip_size(k, have);
        self.kind = k;
        if have == size {
            return;
        }
        if have > size && !is_padding(&self.data, size) {
            self.dropped = have - size;
            echo!(
                "nds: the save file has {} bytes past the {}-byte chip the game uses that are not padding; they are not kept",
                self.dropped, size
            );
        }
        self.data.resize(size, 0);
        for i in have..size {
            self.data[i] = 0xFF;
        }
        if self.loaded && self.dropped == 0 {
            self.dirty = true;
        }
    }

    pub fn set_data(&mut self, save: Vec<u8>) {
        let n = image_len(&save);
        self.data = save[0..n].to_vec();
        self.dirty = n != save.len();
        self.loaded = n > 0;
        self.written = false;
        self.flash_cmds = false;
        self.dropped = 0;
        self.detected = false;
        self.phase = bpIdle;
        if self.force != bkAuto {
            let force = self.force;
            self.fit(force);
            return;
        }
        if n == 512 {
            self.kind = bkEeprom512;
        } else if n == 8 * KB || n == 64 * KB {
            self.kind = bkEeprom;
        } else if n == 32 * KB {
            self.kind = bkFram;
        } else if n == 128 * KB {
            self.kind = bkEeprom128k;
        } else {
            self.kind = bkAuto;
            self.detected = true;
        }
    }

    pub fn force_kind(&mut self, k: BackupKind) {
        self.force = k;
        self.detected = false;
        self.fit(k);
    }

    /// By size, from GBATEK's chip list: ST M45PE20 / 45PE40 / 45PE80,
    /// Macronix MX25L6445E (8 MB, Art Academy).
    pub fn flash_id(&self) -> [u8; 3] {
        let n = self.data.len();
        if n == 8192 * KB {
            [0xC2u8, 0x20, 0x17]
        } else if n == 1024 * KB {
            [0x20u8, 0x40, 0x14]
        } else if n == 512 * KB {
            [0x20u8, 0x40, 0x13]
        } else {
            [0x20u8, 0x40, 0x12]
        }
    }

    /// Writes wrap within a page (GBATEK's chip list: M95040 16, M95640 32,
    /// M95512 128 bytes; FLASH 256). 128K EEPROM is not listed: Assumed 256.
    pub fn page_size(&self) -> usize {
        match self.kind {
            bkEeprom512 => 16,
            bkEeprom => {
                if self.data.len() <= 8 * KB {
                    32
                } else {
                    128
                }
            }
            bkEeprom128k | bkFlash => 256,
            bkAuto | bkNone | bkFram => 0,
        }
    }

    /// Status bits 2-3: 1 = upper quarter, 2 = upper half, 3 = all read-only
    /// (GBATEK "Status Register").
    pub fn protected(&self, i: usize) -> bool {
        if self.kind == bkFlash {
            return false;
        }
        let len = self.data.len();
        match (self.status >> 2) & 3 {
            0 => false,
            1 => i >= len - len / 4,
            2 => i >= len / 2,
            _ => true,
        }
    }

    #[inline]
    pub fn mask_addr(&self, a: u32) -> usize {
        if self.data.is_empty() { 0 } else { (a % (self.data.len() as u32)) as usize }
    }

    pub fn reach(&mut self) {
        if self.detected && self.kind == bkFlash && self.address as usize >= self.data.len() {
            for s in FLASH_SIZES {
                if s > self.address as usize {
                    let had = self.data.len();
                    self.data.resize(s, 0);
                    for i in had..s {
                        self.data[i] = 0xFF;
                    }
                    return;
                }
            }
        }
    }

    pub fn start_access(&mut self) {
        self.address = 0;
        self.addr_left = addr_bytes(self.kind);
        self.dummy = if self.kind == bkFlash && self.cmd == 0x0B { 1 } else { 0 };
        self.phase = bpAddr;
    }

    pub fn address_done(&mut self) {
        if self.kind == bkEeprom512 && (self.cmd & 8) != 0 {
            self.address |= 0x100;
        }
    }

    /// A 24-bit chip is FLASH or a 128K EEPROM (GBATEK: "FLASH has same 24bit
    /// bus-width as 128Kbyte EEPROM, but isn't compatible on writing"): a 02h
    /// write that sets a bit can only be the EEPROM's.
    pub fn to_eeprom128k(&mut self, i: usize, v: u8) -> bool {
        if !self.detected || self.flash_cmds || (v & !self.data[i]) == 0 {
            return false;
        }
        for k in 128 * KB..self.data.len() {
            if self.data[k] != 0xFF {
                return false;
            }
        }
        self.kind = bkEeprom128k;
        self.data.resize(128 * KB, 0);
        self.detected = false;
        true
    }

    pub fn data_byte(&mut self, v: u8) -> u8 {
        let result: u8;
        self.reach();
        let mut i = self.mask_addr(self.address);
        match self.cmd {
            0x03 | 0x0B => {
                if self.dummy > 0 {
                    self.dummy -= 1;
                    return 0xFF;
                }
                result = if !self.data.is_empty() { self.data[i] } else { 0xFF };
            }
            0x02 | 0x0A => {
                if (self.status & 2) != 0 && !self.data.is_empty() {
                    if self.kind == bkFlash && self.cmd == 0x02 && self.to_eeprom128k(i, v) {
                        i = self.mask_addr(self.address);
                    }
                    if self.kind == bkFlash && self.cmd == 0x0A {
                        self.flash_cmds = true;
                    }
                    if !self.protected(i) {
                        self.data[i] = if self.kind == bkFlash && self.cmd == 0x02 { self.data[i] & v } else { v };
                        self.dirty = true;
                        self.written = true;
                    }
                }
                result = 0xFF;
            }
            _ => {
                result = 0xFF;
            }
        }
        let page = if self.cmd == 0x02u8 || self.cmd == 0x0A { self.page_size() } else { 0 };
        if page > 0 {
            let p = (page - 1) as u32;
            self.address = (self.address & !p) | ((self.address + 1) & p);
        } else {
            self.address += 1;
        }
        result
    }

    pub fn decide(&mut self) {
        let n = core::cmp::min(self.detect.len() as isize, 3);
        let k = if n <= 1 {
            bkEeprom512
        } else if n == 2 {
            bkEeprom
        } else {
            bkFlash
        };
        if self.kind == bkAuto || addr_bytes(self.kind) != n {
            self.fit(k);
        }
        self.start_access();
        for j in 0..self.detect.len() {
            let v = self.detect[j];
            self.address = (self.address << 8) | v as u32;
            self.addr_left -= 1;
        }
        self.address_done();
        self.detect.clear();
        self.phase = bpData;
    }

    pub fn flash_erase(&mut self, size: u32) {
        self.flash_cmds = true;
        if (self.status & 2) == 0 || self.data.is_empty() {
            return;
        }
        self.reach();
        let base = self.mask_addr(self.address & !(size - 1));
        for i in 0..core::cmp::min(size as usize, self.data.len() - base) {
            self.data[base + i] = 0xFF;
        }
        self.dirty = true;
        self.written = true;
    }

    pub fn transfer(&mut self, v: u8, pc: u32) -> u8 {
        if !self.ir {
            return self.chip_transfer(v, pc);
        }
        match self.ir_phase {
            irPass => self.chip_transfer(v, pc),
            // GBATEK "DS Cart Infrared Cartridge SPI Commands": 00h passes the
            // rest to the chip, 01h IR receive, 08h version (NEW firmware: AAh).
            irCommand => {
                self.ir_phase = match v {
                    0x00 => irPass,
                    0x01 => irRecv,
                    0x08 => irVersion,
                    _ => irIgnore,
                };
                0xFF
            }
            irVersion => {
                self.ir_phase = irIgnore;
                0xAA
            }
            irRecv | irIgnore => 0x00,
        }
    }

    pub fn detecting(&self) -> bool {
        self.kind == bkAuto || (self.detected && !self.written && !self.flash_cmds)
    }

    pub fn chip_transfer(&mut self, v: u8, pc: u32) -> u8 {
        let mut result: u8 = 0xFF;
        if self.kind == bkNone {
            return result;
        }
        match self.phase {
            bpIdle => {
                self.cmd = v;
                match v {
                    0x06 => {
                        self.status |= 2;
                        self.phase = bpDone;
                    }
                    0x04 => {
                        self.status &= !2u8;
                        self.phase = bpDone;
                    }
                    0x05 => self.phase = bpStatus,
                    // WRSR: not a FLASH command (GBATEK's firmware-flash list).
                    0x01 => {
                        self.phase = if self.kind == bkFlash { bpDone } else { bpWrsr };
                    }
                    0x9F => {
                        if self.kind == bkAuto {
                            self.fit(bkFlash);
                        }
                        if self.kind == bkFlash {
                            self.flash_cmds = true;
                        }
                        self.id_idx = 0;
                        self.phase = bpId;
                    }
                    0x03 | 0x0B | 0x02 | 0x0A => {
                        if self.detecting() {
                            self.detect.clear();
                            self.phase = bpDetect;
                        // 0Bh/0Ah: FLASH FAST READ / PAGE WRITE, the 0.5K EEPROM's
                        // RDHI/WRHI; no command on the other chips.
                        } else if self.kind != bkFlash && self.kind != bkEeprom512 && (v == 0x0Bu8 || v == 0x0A) {
                            self.phase = bpDone;
                        } else {
                            self.start_access();
                        }
                    }
                    0xDB | 0xD8 => {
                        if self.kind == bkAuto {
                            self.fit(bkFlash);
                        }
                        if self.kind == bkFlash {
                            self.start_access();
                        } else {
                            self.phase = bpDone;
                        }
                    }
                    _ => self.phase = bpDone,
                }
            }
            // The SDK sends command and address bytes from one routine and the
            // data from another: the bytes written from the first byte's PC
            // give the address width (GBATEK "Detection (in emulators)").
            bpDetect => {
                if self.detect.is_empty() {
                    self.detect_pc = pc;
                    self.detect.push(v);
                    return result;
                }
                if pc == self.detect_pc && self.detect.len() < 3 {
                    self.detect.push(v);
                    return result;
                }
                self.decide();
                result = self.data_byte(v);
            }
            bpAddr => {
                self.address = (self.address << 8) | v as u32;
                self.addr_left -= 1;
                if self.addr_left == 0 {
                    self.address_done();
                    if self.cmd == 0xDB {
                        self.flash_erase(0x100);
                        self.phase = bpDone;
                    } else if self.cmd == 0xD8 {
                        self.flash_erase(0x10000);
                        self.phase = bpDone;
                    } else {
                        self.phase = bpData;
                    }
                }
            }
            bpData => result = self.data_byte(v),
            bpStatus => {
                result = self.status;
                if self.kind == bkEeprom512 {
                    result |= 0xF0;
                }
            }
            bpWrsr => {
                if (self.status & 2) != 0 {
                    let m = if self.kind == bkEeprom512 { 0x0Cu8 } else { 0x8Cu8 };
                    self.status = (self.status & 1) | (v & m);
                }
                self.phase = bpDone;
            }
            bpId => {
                if self.kind == bkFlash {
                    let id = self.flash_id();
                    result = if self.id_idx < 3 { id[self.id_idx as usize] } else { 0xFF };
                    self.id_idx += 1;
                }
            }
            bpDone => {}
        }
        result
    }

    pub fn deselect(&mut self) {
        self.ir_phase = irCommand;
        if self.phase == bpDetect && !self.detect.is_empty() {
            self.decide();
        }
        if (self.phase == bpAddr || self.phase == bpData || self.phase == bpDone)
            && (self.cmd == 0x02u8 || self.cmd == 0x0A || self.cmd == 0xDB || self.cmd == 0xD8)
        {
            self.status &= !2u8;
        }
        self.phase = bpIdle;
    }
}
