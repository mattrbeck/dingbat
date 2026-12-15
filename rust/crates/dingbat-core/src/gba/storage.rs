//! Port of `src/dingbat/gba/storage.nim`: the Storage base and the method
//! dispatchers (`[]` -> `storage_read`, `[]=` -> `storage_write`).

use super::*;

impl Gba {
    /// Nim method `[]` on Storage: dispatch on the chip.
    pub fn storage_read(&mut self, address: u32) -> u8 {
        match self.storage.kind {
            StorageKind::Sram => self.sram_storage_read(address),
            StorageKind::NoBackup => self.no_backup_storage_read(address),
            StorageKind::Pending(_) => self.pending_storage_read(address),
            StorageKind::Flash(_) => self.flash_storage_read(address),
            StorageKind::Eeprom(_) => self.eeprom_storage_read(address),
        }
    }

    /// Nim method `[]=` on Storage: dispatch on the chip.
    pub fn storage_write(&mut self, address: u32, value: u8) {
        match self.storage.kind {
            StorageKind::Sram => self.sram_storage_write(address, value),
            StorageKind::NoBackup => self.no_backup_storage_write(address, value),
            StorageKind::Pending(_) => self.pending_storage_write(address, value),
            StorageKind::Flash(_) => self.flash_storage_write(address, value),
            StorageKind::Eeprom(_) => self.eeprom_storage_write(address, value),
        }
    }

    /// What write_save puts on disk: the chip bytes, then on an RTC cart the
    /// clock trailer. A trailer on a cart not detected as RTC is kept verbatim:
    /// detection is a ROM-string heuristic that can miss a hack or stripped ROM.
    /// Takes the machine: `st.rtc` is `gba.bus.gpio.rtc` (Storage.rtc is a
    /// flag).
    pub fn battery_file_bytes(&self) -> Vec<u8> {
        let mut result = vec![0u8; self.storage.memory.len()];
        if !self.storage.memory.is_empty() {
            let n = self.storage.memory.len();
            result[..n].copy_from_slice(&self.storage.memory[..n]);
        }
        // A 4 Kbit EEPROM loaded from a longer file keeps the file's tail
        if self.storage.memory.len() == 0x200 {
            for &b in self.storage.eeprom_file_tail.iter() {
                result.push(b);
            }
        }
        if self.storage.rtc {
            let t = self.rtc_trailer_bytes();
            for b in t {
                result.push(b);
            }
        } else if self.storage.has_trailer {
            for b in self.storage.trailer {
                result.push(b);
            }
        }
        result
    }

    /// Takes the machine (battery_file_bytes reads the RTC).
    pub fn write_save(&mut self) {
        // Empty save_path = no battery file; dirty stays set so a rebind flushes.
        // Temp file, sync, rename: a crash mid-write leaves the previous save,
        // never a short one. Synced though it can run every frame: only frames
        // that changed the RAM write, and 128 KB costs ~0.3 ms.
        if self.storage.dirty && !self.storage.save_path.is_empty() {
            let bytes = self.battery_file_bytes();
            let path = self.storage.save_path.clone();
            match write_save_file(&path, &bytes, true) {
                Ok(()) => {
                    self.storage.dirty = false;
                    self.storage.save_error = String::new();
                }
                Err(e) => {
                    // The game plays on with its RAM still dirty: every frame retries
                    if self.storage.save_error.is_empty() {
                        self.storage.save_error_new = true;
                        echo!("Failed to write save file: {}", self.storage.save_path);
                    }
                    self.storage.save_error = e.to_string();
                }
            }
        }
    }

    /// storage.nim `read_half`.
    pub fn read_half_storage(&mut self, address: u32) -> u16 {
        0x0101u16 * self.storage_read(address) as u16
    }

    /// storage.nim `read_word`.
    pub fn read_word_storage(&mut self, address: u32) -> u32 {
        0x01010101u32 * self.storage_read(address) as u32
    }
}

impl Storage {
    pub fn eeprom_at(&self, address: u32) -> bool {
        // An undecided chip takes the window too (storage/pending.nim)
        if self.is_pending() {
            return address >= self.pending_ref().eeprom_floor && address <= 0x0DFFFFFFu32;
        }
        self.is_eeprom() && (0x0D000000u32..=0x0DFFFFFFu32).contains(&address)
    }
}
