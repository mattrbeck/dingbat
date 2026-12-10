//! Port of `src/dingbat/gba/storage/sram.nim`.

use super::*;

/// PORT: returns the whole Storage (kind Sram).
pub fn new_sram() -> Storage {
    let mut result = Storage { kind: StorageKind::Sram, ..Default::default() };
    result.memory = vec![0u8; storage_bytes(stSRAM) as usize];
    for b in result.memory.iter_mut() {
        *b = 0xFF;
    }
    result
}

impl Gba {
    pub fn sram_storage_read(&mut self, address: u32) -> u8 {
        self.storage.memory[(address & 0x7FFFu32) as usize]
    }

    pub fn sram_storage_write(&mut self, address: u32, value: u8) {
        self.storage.memory[(address & 0x7FFFu32) as usize] = value;
        self.storage.dirty = true;
    }
}
