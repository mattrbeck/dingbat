//! Port of `src/dingbat/gba/storage/eeprom.nim`. `EEPROM.state` is Nim's
//! `set[EepromStateFlag]` as a bit mask (bit = ordinal).

use super::*;

// Programming time after a write (GBATEK "GBA Cart Backup EEPROM")
knob!(EEPROM_SETTLE_CYCLES: isize = 108368);

#[inline(always)]
fn es_bit(f: EepromStateFlag) -> u32 {
    1u32 << f.ord()
}

impl Gba {
    pub fn eeprom_now(&mut self) -> CycleCount {
        // Same expression as bus_now
        self.scheduler.cycles + self.bus.cycles as CycleCount
    }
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

impl EepromBuffer {
    pub fn push_eeprom_buffer(&mut self, value: isize) {
        self.size += 1;
        self.value = (self.value << 1) | (value as u64 & 1);
    }

    pub fn shift_eeprom_buffer(&mut self) -> u64 {
        assert!(self.size > 0, "Invalid buffer size {}", self.size);
        self.size -= 1;
        (self.value >> self.size) & 1
    }

    pub fn clear_eeprom_buffer(&mut self) {
        self.size = 0;
        self.value = 0;
    }
}

impl Gba {
    /// Adopt the detected chip size, keeping bytes already loaded from a .sav.
    pub fn set_eeprom_size(&mut self, sz: Option<EepromSize>) {
        if sz.is_some() {
            let s = sz.unwrap();
            self.storage.eeprom().eeprom_size = sz;
            let old_len = self.storage.memory.len();
            self.storage.memory.resize(file_size(s) as usize, 0);
            for i in old_len..self.storage.memory.len() {
                self.storage.memory[i] = 0xFF;
            }
        }
    }

    /// PORT: returns the whole Storage (kind Eeprom).
    pub fn new_eeprom(&mut self) -> Storage {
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

    pub fn eeprom_storage_read(&mut self, address: u32) -> u8 {
        // Only the 0x0D region answers; 0x0E/0x0F reads 0xFF and does not clock
        if (address >> 24) != 0x0Du32 {
            return 0xFFu8;
        }
        {
            let Storage { memory, kind, .. } = &mut self.storage;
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
                    ep.buffer.clear_eeprom_buffer();
                    ep.read_bits = 0;
                }
                return value;
            }
        }
        // Ready poll: 0 while a previous write is still programming, 1 once settled
        self.bus.volatile_read = true; // settles by the clock, not an event
        self.bus.volatile_pc = self.cpu.r[15];
        self.bus.dyn_vol = true;
        return if self.eeprom_now() < self.storage.eeprom_ref().busy_until { 0u8 } else { 1u8 };
    }

    pub fn eeprom_storage_write(&mut self, address: u32, value: u8) {
        // Writes outside the 0x0D region never reach the serial line
        if (address >> 24) != 0x0Du32 {
            return;
        }
        {
            let ep = self.storage.eeprom();
            if ep.state == es_bit(esRead) || ep.state == es_bit(esReadIgnore) {
                return;
            }
        }
        if !self.bus.dma_active {
            // A store outside a DMA burst ends the frame in progress
            let ep = self.storage.eeprom();
            if ep.state & es_bit(esAddress) != 0 || ep.state & es_bit(esWrite) != 0 {
                ep.state = es_bit(esReady);
                ep.wrote_bits = 0;
            } else {
                ep.state &= !es_bit(esWriteFinalBit);
            }
            ep.buffer.clear_eeprom_buffer();
            return;
        }
        let v = (value & 1) as isize;
        self.storage.eeprom().buffer.push_eeprom_buffer(v);
        if self.storage.eeprom_ref().state == es_bit(esReady) {
            let ep = self.storage.eeprom();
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
                ep.buffer.clear_eeprom_buffer();
            }
        } else if self.storage.eeprom_ref().state & es_bit(esAddress) != 0 {
            if self.storage.eeprom_ref().eeprom_size.is_none() {
                // DMA3's count is this command's length
                let len = self.dma.dmacnt_l[3] as isize;
                self.set_eeprom_size(Some(eeprom_size_from_dma_length(len)));
            }
            let Storage { memory, kind, .. } = &mut self.storage;
            let StorageKind::Eeprom(ep) = kind else { panic!("storage is not EEPROM") };
            if ep.buffer.size == addr_bits(ep.eeprom_size.unwrap()) {
                // No wider than the part's address
                ep.address =
                    (ep.buffer.value as u32) & (if ep.eeprom_size.unwrap() == eeprom4k { 0x3Fu32 } else { 0x3FFu32 });
                if ep.state & es_bit(esWrite) != 0 {
                    // PORT: Nim stores a uint64 0 through a cast over `memory`:
                    // the 8 bytes at address * 8.
                    let o = ep.address as usize * 8;
                    memory[o..o + 8].fill(0);
                }
                ep.state &= !es_bit(esAddress);
                ep.buffer.clear_eeprom_buffer();
            }
        } else if self.storage.eeprom_ref().state & es_bit(esWrite) != 0 {
            let done;
            {
                let Storage { memory, kind, dirty, .. } = &mut self.storage;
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
                let now = self.eeprom_now();
                let ep = self.storage.eeprom();
                ep.busy_until = now + EEPROM_SETTLE_CYCLES as CycleCount;
                ep.buffer.clear_eeprom_buffer();
                ep.wrote_bits = 0;
                ep.state = es_bit(esReady) | es_bit(esWriteFinalBit);
            }
        } else if self.storage.eeprom_ref().state & es_bit(esWriteFinalBit) != 0 {
            let ep = self.storage.eeprom();
            ep.buffer.clear_eeprom_buffer();
            ep.state &= !es_bit(esWriteFinalBit);
        }
    }
}
