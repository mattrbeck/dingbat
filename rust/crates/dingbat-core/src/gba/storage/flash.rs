//! Port of `src/dingbat/gba/storage/flash.nim`.

use super::*;

/// PORT: returns the whole Storage (kind Flash).
pub fn new_flash(flash_type: StorageType) -> Storage {
    let mem_size = storage_bytes(flash_type);
    let mut result = Storage {
        kind: StorageKind::Flash(Flash { flash_type: flash_type, state: 1u32 << fsReady.ord(), bank: 0, id: 0 }),
        ..Default::default()
    };
    result.memory = vec![0u8; mem_size as usize];
    for i in 0..result.memory.len() {
        result.memory[i] = 0xFF;
    }
    result.flash().id = flash_id(flash_type);
    result
}

impl Gba {
    pub fn flash_storage_read(&mut self, address: u32) -> u8 {
        let st = &self.storage;
        let fl = st.flash_ref();
        flash_read(&st.memory, fl.state, fl.bank, fl.id, address)
    }

    pub fn flash_storage_write(&mut self, address: u32, value: u8) {
        // the command state machine is shared with the DS slot-2 cart (storage_chip.rs)
        let Storage { memory, kind, .. } = &mut self.storage;
        let StorageKind::Flash(fl) = kind else { panic!("storage is not Flash") };
        if flash_write(memory, &mut fl.state, &mut fl.bank, fl.flash_type, address, value) {
            self.storage.dirty = true;
        }
    }
}
