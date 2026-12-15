//! Port of `src/dingbat/gba/storage/none.nim`: no backup chip. Writes go
//! nowhere and nothing is ever saved; reads are assumed 0xFF. The one chipless
//! cart known (Top Gun: Combat Zones, find_storage_type) behaves the same with
//! 0xFF, 0x00 or open bus, so no game pins it; measuring needs a chipless
//! retail cart.

use super::*;

impl Gba {
    pub fn no_backup_storage_read(&self, _address: u32) -> u8 {
        0xFFu8
    }

    pub fn no_backup_storage_write(&self, _address: u32, _value: u8) {}
}
