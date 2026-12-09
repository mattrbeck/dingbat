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

pub fn sram_storage_read(gba: &mut Gba, address: u32) -> u8 {
    gba.storage.memory[(address & 0x7FFFu32) as usize]
}

pub fn sram_storage_write(gba: &mut Gba, address: u32, value: u8) {
    gba.storage.memory[(address & 0x7FFFu32) as usize] = value;
    gba.storage.dirty = true;
}
