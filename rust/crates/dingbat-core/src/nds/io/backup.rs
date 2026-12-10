//! Port of src/dingbat/nds/io/backup.nim.

use crate::nds::*;

pub const KB: isize = 1024;
pub const FLASH_SIZES: [isize; 4] = [256 * KB, 512 * KB, 1024 * KB, 8192 * KB];
pub const FOOTER_MARK: &[u8] = b"|<--Snip above here to create a raw sav by excluding this ";

pub fn new_backup() -> Backup {
    Backup { kind: bkAuto, detected: true, ..Default::default() }
}

pub fn addr_bytes(k: BackupKind) -> isize {
    match k {
        bkEeprom512 => 1,
        bkEeprom | bkFram => 2,
        _ => 3,
    }
}

pub fn chip_size(k: BackupKind, have: isize) -> isize {
    match k {
        bkEeprom512 => 512,
        bkEeprom => {
            if have >= 1 && have <= 8 * KB {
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
        _ => 0,
    }
}

pub fn image_len(save: &[u8]) -> isize {
    let len = save.len() as isize;
    let result = len;
    let m = FOOTER_MARK.len() as isize;
    for i in core::cmp::max(0, len - 1024)..=(len - m) {
        let mut hit = true;
        for k in 0..m {
            if save[(i + k) as usize] != FOOTER_MARK[k as usize] {
                hit = false;
                break;
            }
        }
        if hit {
            return i;
        }
    }
    result
}

pub fn is_padding(d: &[u8], size: isize) -> bool {
    let mut ff = true;
    let mut zero = true;
    let mut mirror = true;
    for i in size..d.len() as isize {
        let iu = i as usize;
        if d[iu] != 0xFF {
            ff = false;
        }
        if d[iu] != 0x00 {
            zero = false;
        }
        if size == 0 || d[iu] != d[(i % size) as usize] {
            mirror = false;
        }
    }
    ff || zero || mirror
}

impl Backup {
    pub fn fit(&mut self, k: BackupKind) {
        let have = self.data.len() as isize;
        let size = chip_size(k, have);
        self.kind = k;
        if have == size {
            return;
        }
        if have > size && !is_padding(&self.data, size) {
            self.dropped = have - size;
            eprintln!(
                "nds: the save file has {} bytes past the {}-byte chip the game uses that are not padding; they are not kept",
                self.dropped, size
            );
        }
        self.data.resize(size as usize, 0);
        for i in have..size {
            self.data[i as usize] = 0xFF;
        }
        if self.loaded && self.dropped == 0 {
            self.dirty = true;
        }
    }

    pub fn set_data(&mut self, save: Vec<u8>) {
        let n = image_len(&save);
        self.data = save[0..n as usize].to_vec();
        self.dirty = n != save.len() as isize;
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

    pub fn flash_id(&self) -> [u8; 3] {
        let n = self.data.len() as isize;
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

    pub fn page_size(&self) -> isize {
        match self.kind {
            bkEeprom512 => 16,
            bkEeprom => {
                if self.data.len() as isize <= 8 * KB {
                    32
                } else {
                    128
                }
            }
            bkEeprom128k | bkFlash => 256,
            _ => 0,
        }
    }

    pub fn protected(&self, i: isize) -> bool {
        if self.kind == bkFlash {
            return false;
        }
        let len = self.data.len() as isize;
        match (self.status >> 2) & 3 {
            0 => false,
            1 => i >= len - len / 4,
            2 => i >= len / 2,
            _ => true,
        }
    }

    #[inline]
    pub fn mask_addr(&self, a: u32) -> isize {
        if self.data.len() == 0 { 0 } else { (a % (self.data.len() as u32)) as isize }
    }

    pub fn reach(&mut self) {
        if self.detected && self.kind == bkFlash && self.address as isize >= self.data.len() as isize {
            for s in FLASH_SIZES {
                if s > self.address as isize {
                    let had = self.data.len() as isize;
                    self.data.resize(s as usize, 0);
                    for i in had..s {
                        self.data[i as usize] = 0xFF;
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
            self.address = self.address | 0x100;
        }
    }

    pub fn to_eeprom128k(&mut self, i: isize, v: u8) -> bool {
        if !self.detected || self.flash_cmds || (v & !self.data[i as usize]) == 0 {
            return false;
        }
        for k in 128 * KB..self.data.len() as isize {
            if self.data[k as usize] != 0xFF {
                return false;
            }
        }
        self.kind = bkEeprom128k;
        self.data.resize((128 * KB) as usize, 0);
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
                result = if self.data.len() > 0 { self.data[i as usize] } else { 0xFF };
            }
            0x02 | 0x0A => {
                if (self.status & 2) != 0 && self.data.len() > 0 {
                    if self.kind == bkFlash && self.cmd == 0x02 && self.to_eeprom128k(i, v) {
                        i = self.mask_addr(self.address);
                    }
                    if self.kind == bkFlash && self.cmd == 0x0A {
                        self.flash_cmds = true;
                    }
                    if !self.protected(i) {
                        self.data[i as usize] =
                            if self.kind == bkFlash && self.cmd == 0x02 { self.data[i as usize] & v } else { v };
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
        if (self.status & 2) == 0 || self.data.len() == 0 {
            return;
        }
        self.reach();
        let base = self.mask_addr(self.address & !(size - 1));
        for i in 0..core::cmp::min(size as isize, self.data.len() as isize - base) {
            self.data[(base + i) as usize] = 0xFF;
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
                        self.status = self.status | 2;
                        self.phase = bpDone;
                    }
                    0x04 => {
                        self.status = self.status & !2u8;
                        self.phase = bpDone;
                    }
                    0x05 => self.phase = bpStatus,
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
            bpDetect => {
                if self.detect.len() == 0 {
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
                    result = result | 0xF0;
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
        if self.phase == bpDetect && self.detect.len() > 0 {
            self.decide();
        }
        if (self.phase == bpAddr || self.phase == bpData || self.phase == bpDone)
            && (self.cmd == 0x02u8 || self.cmd == 0x0A || self.cmd == 0xDB || self.cmd == 0xD8)
        {
            self.status = self.status & !2u8;
        }
        self.phase = bpIdle;
    }
}
