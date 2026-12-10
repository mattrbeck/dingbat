//! Port of `src/dingbat/gba/storage/none.nim`: no backup chip. Writes go
//! nowhere and nothing is ever saved; reads are assumed 0xFF.

use super::*;

impl Gba {
    pub fn no_backup_storage_read(&mut self, address: u32) -> u8 {
        0xFFu8
    }

    pub fn no_backup_storage_write(&mut self, address: u32, value: u8) {}
}
