//! Port of `src/dingbat/gba/storage/eeprom.nim`. `EEPROM.state` is Nim's
//! `set[EepromStateFlag]` as a bit mask (bit = ordinal).

use super::*;

// Programming time after a write (GBATEK "GBA Cart Backup EEPROM")
knob!(EEPROM_SETTLE_CYCLES: isize = 108368);

#[inline(always)]
fn es_bit(f: EepromStateFlag) -> u32 {
    1u32 << f.ord()
}

pub fn eeprom_now(gba: &mut Gba) -> CycleCount {
    // Same expression as bus_now
    gba.scheduler.cycles + gba.bus.cycles as CycleCount
}

pub fn addr_bits(sz: EepromSize) -> isize {
    match sz {
        eeprom4k => 6,
        eeprom64k => 14,
    }
}

pub fn file_size(sz: EepromSize) -> isize {
    match sz {
        eeprom4k => 0x200,
        eeprom64k => 0x2000,
    }
}

pub fn eeprom_size_from_dma_length(length: isize) -> EepromSize {
    if length == 9 || length == 73 { eeprom4k } else { eeprom64k }
}

// EepromBuffer procs

pub fn push_eeprom_buffer(buf: &mut EepromBuffer, value: isize) {
    buf.size += 1;
    buf.value = (buf.value << 1) | (value as u64 & 1);
}

pub fn shift_eeprom_buffer(buf: &mut EepromBuffer) -> u64 {
    assert!(buf.size > 0, "Invalid buffer size {}", buf.size);
    buf.size -= 1;
    (buf.value >> buf.size) & 1
}

pub fn clear_eeprom_buffer(buf: &mut EepromBuffer) {
    buf.size = 0;
    buf.value = 0;
}

/// Adopt the detected chip size, keeping bytes already loaded from a .sav.
pub fn set_eeprom_size(gba: &mut Gba, sz: Option<EepromSize>) {
    if sz.is_some() {
        let s = sz.unwrap();
        gba.storage.eeprom().eeprom_size = sz;
        let old_len = gba.storage.memory.len();
        gba.storage.memory.resize(file_size(s) as usize, 0);
        for i in old_len..gba.storage.memory.len() {
            gba.storage.memory[i] = 0xFF;
        }
    }
}

/// PORT: returns the whole Storage (kind Eeprom).
pub fn new_eeprom(gba: &mut Gba) -> Storage {
    let mut result = Storage {
        kind: StorageKind::Eeprom(EEPROM {
            state: es_bit(esReady),
            address: 0,
            ignored_reads: 0,
            read_bits: 0,
            wrote_bits: 0,
            ..Default::default()
        }),
        ..Default::default()
    };
    result.memory = vec![0u8; 0x2000];
    for i in 0..result.memory.len() {
        result.memory[i] = 0xFF;
    }
    result
}

pub fn eeprom_storage_read(gba: &mut Gba, address: u32) -> u8 {
    // Only the 0x0D region answers; 0x0E/0x0F reads 0xFF and does not clock
    if (address >> 24) != 0x0Du32 {
        return 0xFFu8;
    }
    {
        let Storage { memory, kind, .. } = &mut gba.storage;
        let StorageKind::Eeprom(ep) = kind else { panic!("storage is not EEPROM") };
        if ep.state & es_bit(esReadIgnore) != 0 {
            ep.ignored_reads += 1;
            if ep.ignored_reads == 4 {
                ep.state &= !es_bit(esReadIgnore);
                ep.read_bits = 0;
            }
            return 1u8;
        } else if ep.state == es_bit(esRead) {
            let base = ep.address as isize * 8 + ep.read_bits / 8;
            let value = (memory[base as usize] >> ((7 - ep.read_bits) & 7)) & 1;
            ep.read_bits += 1;
            if ep.read_bits == 64 {
                ep.state = es_bit(esReady);
                clear_eeprom_buffer(&mut ep.buffer);
                ep.read_bits = 0;
            }
            return value;
        }
    }
    // Ready poll: 0 while a previous write is still programming, 1 once settled
    gba.bus.volatile_read = true; // settles by the clock, not an event
    gba.bus.volatile_pc = gba.cpu.r[15];
    gba.bus.dyn_vol = true;
    return if eeprom_now(gba) < gba.storage.eeprom_ref().busy_until { 0u8 } else { 1u8 };
}

pub fn eeprom_storage_write(gba: &mut Gba, address: u32, value: u8) {
    // Writes outside the 0x0D region never reach the serial line
    if (address >> 24) != 0x0Du32 {
        return;
    }
    {
        let ep = gba.storage.eeprom();
        if ep.state == es_bit(esRead) || ep.state == es_bit(esReadIgnore) {
            return;
        }
    }
    if !gba.bus.dma_active {
        // A store outside a DMA burst ends the frame in progress
        let ep = gba.storage.eeprom();
        if ep.state & es_bit(esAddress) != 0 || ep.state & es_bit(esWrite) != 0 {
            ep.state = es_bit(esReady);
            ep.wrote_bits = 0;
        } else {
            ep.state &= !es_bit(esWriteFinalBit);
        }
        clear_eeprom_buffer(&mut ep.buffer);
        return;
    }
    let v = (value & 1) as isize;
    push_eeprom_buffer(&mut gba.storage.eeprom().buffer, v);
    if gba.storage.eeprom_ref().state == es_bit(esReady) {
        let ep = gba.storage.eeprom();
        if ep.buffer.size == 2 {
            match ep.buffer.value {
                0b10 => {
                    ep.state = es_bit(esAddress) | es_bit(esWrite) | es_bit(esWriteFinalBit);
                }
                0b11 => {
                    ep.state = es_bit(esAddress) | es_bit(esRead) | es_bit(esReadIgnore) | es_bit(esWriteFinalBit);
                    ep.ignored_reads = 0;
                }
                _ => {}
            }
            ep.address = 0;
            clear_eeprom_buffer(&mut ep.buffer);
        }
    } else if gba.storage.eeprom_ref().state & es_bit(esAddress) != 0 {
        if gba.storage.eeprom_ref().eeprom_size.is_none() {
            // DMA3's count is this command's length
            let len = gba.dma.dmacnt_l[3] as isize;
            set_eeprom_size(gba, Some(eeprom_size_from_dma_length(len)));
        }
        let Storage { memory, kind, .. } = &mut gba.storage;
        let StorageKind::Eeprom(ep) = kind else { panic!("storage is not EEPROM") };
        if ep.buffer.size == addr_bits(ep.eeprom_size.unwrap()) {
            // No wider than the part's address
            ep.address = (ep.buffer.value as u32)
                & (if ep.eeprom_size.unwrap() == eeprom4k { 0x3Fu32 } else { 0x3FFu32 });
            if ep.state & es_bit(esWrite) != 0 {
                // PORT: Nim stores a uint64 0 through a cast over `memory`:
                // the 8 bytes at address * 8.
                let o = ep.address as usize * 8;
                memory[o..o + 8].fill(0);
            }
            ep.state &= !es_bit(esAddress);
            clear_eeprom_buffer(&mut ep.buffer);
        }
    } else if gba.storage.eeprom_ref().state & es_bit(esWrite) != 0 {
        let done;
        {
            let Storage { memory, kind, dirty, .. } = &mut gba.storage;
            let StorageKind::Eeprom(ep) = kind else { panic!("storage is not EEPROM") };
            let base = ep.address as isize * 8 + ep.wrote_bits / 8;
            let bit_pos = 7 - (ep.wrote_bits & 7);
            let cur = memory[base as usize];
            let mask = 1u8 << bit_pos;
            memory[base as usize] = (cur & !mask) | ((v as u8) << bit_pos);
            *dirty = true;
            ep.wrote_bits += 1;
            done = ep.wrote_bits == 64;
        }
        if done {
            // Programming runs for EEPROM_SETTLE_CYCLES from the last data bit
            let now = eeprom_now(gba);
            let ep = gba.storage.eeprom();
            ep.busy_until = now + EEPROM_SETTLE_CYCLES as CycleCount;
            clear_eeprom_buffer(&mut ep.buffer);
            ep.wrote_bits = 0;
            ep.state = es_bit(esReady) | es_bit(esWriteFinalBit);
        }
    } else if gba.storage.eeprom_ref().state & es_bit(esWriteFinalBit) != 0 {
        let ep = gba.storage.eeprom();
        clear_eeprom_buffer(&mut ep.buffer);
        ep.state &= !es_bit(esWriteFinalBit);
    }
}
