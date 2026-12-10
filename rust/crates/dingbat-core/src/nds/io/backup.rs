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

pub fn fit(b: &mut Backup, k: BackupKind) {
    let have = b.data.len() as isize;
    let size = chip_size(k, have);
    b.kind = k;
    if have == size {
        return;
    }
    if have > size && !is_padding(&b.data, size) {
        b.dropped = have - size;
        eprintln!(
            "nds: the save file has {} bytes past the {}-byte chip the game uses that are not padding; they are not kept",
            b.dropped, size
        );
    }
    b.data.resize(size as usize, 0);
    for i in have..size {
        b.data[i as usize] = 0xFF;
    }
    if b.loaded && b.dropped == 0 {
        b.dirty = true;
    }
}

pub fn set_data(b: &mut Backup, save: Vec<u8>) {
    let n = image_len(&save);
    b.data = save[0..n as usize].to_vec();
    b.dirty = n != save.len() as isize;
    b.loaded = n > 0;
    b.written = false;
    b.flash_cmds = false;
    b.dropped = 0;
    b.detected = false;
    b.phase = bpIdle;
    if b.force != bkAuto {
        let force = b.force;
        fit(b, force);
        return;
    }
    if n == 512 {
        b.kind = bkEeprom512;
    } else if n == 8 * KB || n == 64 * KB {
        b.kind = bkEeprom;
    } else if n == 32 * KB {
        b.kind = bkFram;
    } else if n == 128 * KB {
        b.kind = bkEeprom128k;
    } else {
        b.kind = bkAuto;
        b.detected = true;
    }
}

pub fn force_kind(b: &mut Backup, k: BackupKind) {
    b.force = k;
    b.detected = false;
    fit(b, k);
}

pub fn flash_id(b: &Backup) -> [u8; 3] {
    let n = b.data.len() as isize;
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

pub fn page_size(b: &Backup) -> isize {
    match b.kind {
        bkEeprom512 => 16,
        bkEeprom => {
            if b.data.len() as isize <= 8 * KB {
                32
            } else {
                128
            }
        }
        bkEeprom128k | bkFlash => 256,
        _ => 0,
    }
}

pub fn protected(b: &Backup, i: isize) -> bool {
    if b.kind == bkFlash {
        return false;
    }
    let len = b.data.len() as isize;
    match (b.status >> 2) & 3 {
        0 => false,
        1 => i >= len - len / 4,
        2 => i >= len / 2,
        _ => true,
    }
}

#[inline]
pub fn mask_addr(b: &Backup, a: u32) -> isize {
    if b.data.len() == 0 { 0 } else { (a % (b.data.len() as u32)) as isize }
}

pub fn reach(b: &mut Backup) {
    if b.detected && b.kind == bkFlash && b.address as isize >= b.data.len() as isize {
        for s in FLASH_SIZES {
            if s > b.address as isize {
                let had = b.data.len() as isize;
                b.data.resize(s as usize, 0);
                for i in had..s {
                    b.data[i as usize] = 0xFF;
                }
                return;
            }
        }
    }
}

pub fn start_access(b: &mut Backup) {
    b.address = 0;
    b.addr_left = addr_bytes(b.kind);
    b.dummy = if b.kind == bkFlash && b.cmd == 0x0B { 1 } else { 0 };
    b.phase = bpAddr;
}

pub fn address_done(b: &mut Backup) {
    if b.kind == bkEeprom512 && (b.cmd & 8) != 0 {
        b.address = b.address | 0x100;
    }
}

pub fn to_eeprom128k(b: &mut Backup, i: isize, v: u8) -> bool {
    if !b.detected || b.flash_cmds || (v & !b.data[i as usize]) == 0 {
        return false;
    }
    for k in 128 * KB..b.data.len() as isize {
        if b.data[k as usize] != 0xFF {
            return false;
        }
    }
    b.kind = bkEeprom128k;
    b.data.resize((128 * KB) as usize, 0);
    b.detected = false;
    true
}

pub fn data_byte(b: &mut Backup, v: u8) -> u8 {
    let result: u8;
    reach(b);
    let mut i = mask_addr(b, b.address);
    match b.cmd {
        0x03 | 0x0B => {
            if b.dummy > 0 {
                b.dummy -= 1;
                return 0xFF;
            }
            result = if b.data.len() > 0 { b.data[i as usize] } else { 0xFF };
        }
        0x02 | 0x0A => {
            if (b.status & 2) != 0 && b.data.len() > 0 {
                if b.kind == bkFlash && b.cmd == 0x02 && to_eeprom128k(b, i, v) {
                    i = mask_addr(b, b.address);
                }
                if b.kind == bkFlash && b.cmd == 0x0A {
                    b.flash_cmds = true;
                }
                if !protected(b, i) {
                    b.data[i as usize] = if b.kind == bkFlash && b.cmd == 0x02 { b.data[i as usize] & v } else { v };
                    b.dirty = true;
                    b.written = true;
                }
            }
            result = 0xFF;
        }
        _ => {
            result = 0xFF;
        }
    }
    let page = if b.cmd == 0x02u8 || b.cmd == 0x0A { page_size(b) } else { 0 };
    if page > 0 {
        let p = (page - 1) as u32;
        b.address = (b.address & !p) | ((b.address + 1) & p);
    } else {
        b.address += 1;
    }
    result
}

pub fn decide(b: &mut Backup) {
    let n = core::cmp::min(b.detect.len() as isize, 3);
    let k = if n <= 1 {
        bkEeprom512
    } else if n == 2 {
        bkEeprom
    } else {
        bkFlash
    };
    if b.kind == bkAuto || addr_bytes(b.kind) != n {
        fit(b, k);
    }
    start_access(b);
    for j in 0..b.detect.len() {
        let v = b.detect[j];
        b.address = (b.address << 8) | v as u32;
        b.addr_left -= 1;
    }
    address_done(b);
    b.detect.clear();
    b.phase = bpData;
}

pub fn flash_erase(b: &mut Backup, size: u32) {
    b.flash_cmds = true;
    if (b.status & 2) == 0 || b.data.len() == 0 {
        return;
    }
    reach(b);
    let base = mask_addr(b, b.address & !(size - 1));
    for i in 0..core::cmp::min(size as isize, b.data.len() as isize - base) {
        b.data[(base + i) as usize] = 0xFF;
    }
    b.dirty = true;
    b.written = true;
}

pub fn transfer(b: &mut Backup, v: u8, pc: u32) -> u8 {
    if !b.ir {
        return chip_transfer(b, v, pc);
    }
    match b.ir_phase {
        irPass => chip_transfer(b, v, pc),
        irCommand => {
            b.ir_phase = match v {
                0x00 => irPass,
                0x01 => irRecv,
                0x08 => irVersion,
                _ => irIgnore,
            };
            0xFF
        }
        irVersion => {
            b.ir_phase = irIgnore;
            0xAA
        }
        irRecv | irIgnore => 0x00,
    }
}

pub fn detecting(b: &Backup) -> bool {
    b.kind == bkAuto || (b.detected && !b.written && !b.flash_cmds)
}

pub fn chip_transfer(b: &mut Backup, v: u8, pc: u32) -> u8 {
    let mut result: u8 = 0xFF;
    if b.kind == bkNone {
        return result;
    }
    match b.phase {
        bpIdle => {
            b.cmd = v;
            match v {
                0x06 => {
                    b.status = b.status | 2;
                    b.phase = bpDone;
                }
                0x04 => {
                    b.status = b.status & !2u8;
                    b.phase = bpDone;
                }
                0x05 => b.phase = bpStatus,
                0x01 => {
                    b.phase = if b.kind == bkFlash { bpDone } else { bpWrsr };
                }
                0x9F => {
                    if b.kind == bkAuto {
                        fit(b, bkFlash);
                    }
                    if b.kind == bkFlash {
                        b.flash_cmds = true;
                    }
                    b.id_idx = 0;
                    b.phase = bpId;
                }
                0x03 | 0x0B | 0x02 | 0x0A => {
                    if detecting(b) {
                        b.detect.clear();
                        b.phase = bpDetect;
                    } else if b.kind != bkFlash && b.kind != bkEeprom512 && (v == 0x0Bu8 || v == 0x0A) {
                        b.phase = bpDone;
                    } else {
                        start_access(b);
                    }
                }
                0xDB | 0xD8 => {
                    if b.kind == bkAuto {
                        fit(b, bkFlash);
                    }
                    if b.kind == bkFlash {
                        start_access(b);
                    } else {
                        b.phase = bpDone;
                    }
                }
                _ => b.phase = bpDone,
            }
        }
        bpDetect => {
            if b.detect.len() == 0 {
                b.detect_pc = pc;
                b.detect.push(v);
                return result;
            }
            if pc == b.detect_pc && b.detect.len() < 3 {
                b.detect.push(v);
                return result;
            }
            decide(b);
            result = data_byte(b, v);
        }
        bpAddr => {
            b.address = (b.address << 8) | v as u32;
            b.addr_left -= 1;
            if b.addr_left == 0 {
                address_done(b);
                if b.cmd == 0xDB {
                    flash_erase(b, 0x100);
                    b.phase = bpDone;
                } else if b.cmd == 0xD8 {
                    flash_erase(b, 0x10000);
                    b.phase = bpDone;
                } else {
                    b.phase = bpData;
                }
            }
        }
        bpData => result = data_byte(b, v),
        bpStatus => {
            result = b.status;
            if b.kind == bkEeprom512 {
                result = result | 0xF0;
            }
        }
        bpWrsr => {
            if (b.status & 2) != 0 {
                let m = if b.kind == bkEeprom512 { 0x0Cu8 } else { 0x8Cu8 };
                b.status = (b.status & 1) | (v & m);
            }
            b.phase = bpDone;
        }
        bpId => {
            if b.kind == bkFlash {
                let id = flash_id(b);
                result = if b.id_idx < 3 { id[b.id_idx as usize] } else { 0xFF };
                b.id_idx += 1;
            }
        }
        bpDone => {}
    }
    result
}

pub fn deselect(b: &mut Backup) {
    b.ir_phase = irCommand;
    if b.phase == bpDetect && b.detect.len() > 0 {
        decide(b);
    }
    if (b.phase == bpAddr || b.phase == bpData || b.phase == bpDone)
        && (b.cmd == 0x02u8 || b.cmd == 0x0A || b.cmd == 0xDB || b.cmd == 0xD8)
    {
        b.status = b.status & !2u8;
    }
    b.phase = bpIdle;
}
