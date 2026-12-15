//! Port of `src/dingbat/gba/storage/eeprom.nim`. `EEPROM.state` is Nim's
//! `set[EepromStateFlag]` as a bit mask (bit = ordinal).

use super::*;

// Programming time after a write, GBATEK "GBA Cart Backup EEPROM": "ca. 108368
// clock cycles (ca. 6.5ms)"; the ready poll reads 0 meanwhile. A chip's analog
// time, not a console constant: Super Mario Advance 3 formats a blank cart with
// 196 block writes and carries the total into its frame phase
// (docs/dev/playtest-bugs.md). Overridable at build time to try a value
// measured with payloads/eesettle.s on a cart.
knob!(EEPROM_SETTLE_CYCLES: isize = 108368);

#[inline(always)]
fn es_bit(f: EepromStateFlag) -> u32 {
    1u32 << f.ord()
}

pub fn addr_bits(sz: EepromSize) -> usize {
    match sz {
        EepromSize::Kbit4 => 6,
        EepromSize::Kbit64 => 14,
    }
}

pub fn file_size(sz: EepromSize) -> usize {
    match sz {
        EepromSize::Kbit4 => 0x200,
        EepromSize::Kbit64 => 0x2000,
    }
}

/// The first command DMA's count gives the address width, one serial bit per
/// transfer (GBATEK "EEPROM"): 4 Kbit read-setup 2+6+1 = 9, write 2+6+64+1 =
/// 73; 64 Kbit 17 and 81. Anything else is taken as 64 Kbit.
pub fn eeprom_size_from_dma_length(length: u16) -> EepromSize {
    if length == 9 || length == 73 { EepromSize::Kbit4 } else { EepromSize::Kbit64 }
}

// EepromBuffer procs

impl EepromBuffer {
    pub fn push_eeprom_buffer(&mut self, value: u8) {
        self.size += 1;
        self.value = (self.value << 1) | (value as u64 & 1);
    }

    pub fn clear_eeprom_buffer(&mut self) {
        self.size = 0;
        self.value = 0;
    }
}

impl Gba {
    /// Adopt the detected chip size, keeping bytes already loaded from a .sav.
    pub fn set_eeprom_size(&mut self, sz: Option<EepromSize>) {
        if let Some(s) = sz {
            self.storage.eeprom().eeprom_size = sz;
            let old_len = self.storage.memory.len();
            self.storage.memory.resize(file_size(s), 0);
            for i in old_len..self.storage.memory.len() {
                self.storage.memory[i] = 0xFF;
            }
        }
    }

    /// The size is not taken from an existing .sav: 8 KB files for 4 Kbit chips
    /// are common, and sizing from one breaks Classic NES Series Metroid ("GAME
    /// PAK ERROR"). The buffer starts at 64 Kbit and shrinks at the first
    /// command DMA (eeprom_size_from_dma_length), keeping loaded data.
    pub fn new_eeprom(&self) -> Storage {
        let mut result = Storage {
            kind: StorageKind::Eeprom(EEPROM {
                state: es_bit(EepromStateFlag::Ready),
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
        // Only the 0x0D region answers; 0x0E/0x0F reads 0xFF (assumed) and must
        // not clock the serial line (Classic NES Series carts probe 0x0E000000 at boot)
        if (address >> 24) != 0x0Du32 {
            return 0xFFu8;
        }
        {
            let Storage { memory, kind, .. } = &mut self.storage;
            let StorageKind::Eeprom(ep) = kind else { panic!("storage is not EEPROM") };
            if ep.state & es_bit(EepromStateFlag::ReadIgnore) != 0 {
                ep.ignored_reads += 1;
                if ep.ignored_reads == 4 {
                    ep.state &= !es_bit(EepromStateFlag::ReadIgnore);
                    ep.read_bits = 0;
                }
                return 1u8;
            } else if ep.state == es_bit(EepromStateFlag::Read) {
                let base = ep.address as usize * 8 + ep.read_bits / 8;
                let value = (memory[base] >> (7usize.wrapping_sub(ep.read_bits) & 7)) & 1;
                ep.read_bits += 1;
                if ep.read_bits == 64 {
                    ep.state = es_bit(EepromStateFlag::Ready);
                    ep.buffer.clear_eeprom_buffer();
                    ep.read_bits = 0;
                }
                return value;
            }
        }
        // Ready poll (GBATEK: read "until Bit 0 ... becomes 1 (Ready)"): 0 while
        // a previous write is still programming, 1 once settled
        self.bus.volatile_read = true; // settles by the clock, not an event
        self.bus.volatile_pc = self.cpu.r[15];
        self.bus.dyn_vol = true;
        if self.bus_now() < self.storage.eeprom_ref().busy_until { 0u8 } else { 1u8 }
    }

    pub fn eeprom_storage_write(&mut self, address: u32, value: u8) {
        // Writes outside the 0x0D region never reach the serial line
        if (address >> 24) != 0x0Du32 {
            return;
        }
        {
            let ep = self.storage.eeprom();
            if ep.state == es_bit(EepromStateFlag::Read) || ep.state == es_bit(EepromStateFlag::ReadIgnore) {
                return;
            }
        }
        if !self.bus.dma_active {
            // A store outside a DMA burst is a frame of its own and ends the one
            // in progress: /CS stays low through a sequential burst and falls for
            // each nonsequential access (GBATEK "GBA Cart Backup EEPROM" pin-outs,
            // "AUX GBA Game Pak Bus"). A command before its data is dropped; an
            // addressed read keeps its data and a write's stop bit counts as sent;
            // a cut-short write keeps its bits (Assumed beyond the pin-out).
            // Columns Crown's boot pins it (docs/dev/playtest-bugs.md §95);
            // payloads/eestray.s on a cart would settle the rest.
            let ep = self.storage.eeprom();
            if ep.state & es_bit(EepromStateFlag::Address) != 0 || ep.state & es_bit(EepromStateFlag::Write) != 0 {
                ep.state = es_bit(EepromStateFlag::Ready);
                ep.wrote_bits = 0;
            } else {
                ep.state &= !es_bit(EepromStateFlag::WriteFinalBit);
            }
            ep.buffer.clear_eeprom_buffer();
            return;
        }
        let v = value & 1;
        self.storage.eeprom().buffer.push_eeprom_buffer(v);
        if self.storage.eeprom_ref().state == es_bit(EepromStateFlag::Ready) {
            let ep = self.storage.eeprom();
            if ep.buffer.size == 2 {
                match ep.buffer.value {
                    0b10 => {
                        ep.state = es_bit(EepromStateFlag::Address)
                            | es_bit(EepromStateFlag::Write)
                            | es_bit(EepromStateFlag::WriteFinalBit);
                    }
                    0b11 => {
                        ep.state = es_bit(EepromStateFlag::Address)
                            | es_bit(EepromStateFlag::Read)
                            | es_bit(EepromStateFlag::ReadIgnore)
                            | es_bit(EepromStateFlag::WriteFinalBit);
                        ep.ignored_reads = 0;
                    }
                    _ => {}
                }
                ep.address = 0;
                ep.buffer.clear_eeprom_buffer();
            }
        } else if self.storage.eeprom_ref().state & es_bit(EepromStateFlag::Address) != 0 {
            if self.storage.eeprom_ref().eeprom_size.is_none() {
                // DMA3's count is this command's length
                let len = self.dma.dmacnt_l[3];
                self.set_eeprom_size(Some(eeprom_size_from_dma_length(len)));
            }
            let Storage { memory, kind, .. } = &mut self.storage;
            let StorageKind::Eeprom(ep) = kind else { panic!("storage is not EEPROM") };
            if ep.buffer.size == addr_bits(ep.eeprom_size.unwrap()) {
                // No wider than the part's address
                ep.address = (ep.buffer.value as u32)
                    & (if ep.eeprom_size.unwrap() == EepromSize::Kbit4 { 0x3Fu32 } else { 0x3FFu32 });
                if ep.state & es_bit(EepromStateFlag::Write) != 0 {
                    // Nim stores a uint64 0 through a cast over `memory`:
                    // the 8 bytes at address * 8.
                    let o = ep.address as usize * 8;
                    memory[o..o + 8].fill(0);
                }
                ep.state &= !es_bit(EepromStateFlag::Address);
                ep.buffer.clear_eeprom_buffer();
            }
        } else if self.storage.eeprom_ref().state & es_bit(EepromStateFlag::Write) != 0 {
            let done;
            {
                let Storage { memory, kind, dirty, .. } = &mut self.storage;
                let StorageKind::Eeprom(ep) = kind else { panic!("storage is not EEPROM") };
                let base = ep.address as usize * 8 + ep.wrote_bits / 8;
                let bit_pos = 7 - (ep.wrote_bits & 7);
                let cur = memory[base];
                let mask = 1u8 << bit_pos;
                memory[base] = (cur & !mask) | (v << bit_pos);
                *dirty = true;
                ep.wrote_bits += 1;
                done = ep.wrote_bits == 64;
            }
            if done {
                // Programming runs for EEPROM_SETTLE_CYCLES from the last data bit
                // (Assumed: GBATEK does not say where the window starts; no ROM pins it)
                let now = self.bus_now();
                let ep = self.storage.eeprom();
                ep.busy_until = now + EEPROM_SETTLE_CYCLES as CycleCount;
                ep.buffer.clear_eeprom_buffer();
                ep.wrote_bits = 0;
                ep.state = es_bit(EepromStateFlag::Ready) | es_bit(EepromStateFlag::WriteFinalBit);
            }
        } else if self.storage.eeprom_ref().state & es_bit(EepromStateFlag::WriteFinalBit) != 0 {
            let ep = self.storage.eeprom();
            ep.buffer.clear_eeprom_buffer();
            ep.state &= !es_bit(EepromStateFlag::WriteFinalBit);
        }
    }
}
