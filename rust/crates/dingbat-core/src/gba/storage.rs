//! Port of `src/dingbat/gba/storage.nim`: the Storage base and the method
//! dispatchers (`[]` -> `storage_read`, `[]=` -> `storage_write`).

use super::*;

/// Nim method `[]` on Storage: dispatch on the chip.
pub fn storage_read(gba: &mut Gba, address: u32) -> u8 {
    match gba.storage.kind {
        StorageKind::Base => base_storage_read(gba, address),
        StorageKind::Sram => sram_storage_read(gba, address),
        StorageKind::NoBackup => no_backup_storage_read(gba, address),
        StorageKind::Pending(_) => pending_storage_read(gba, address),
        StorageKind::Flash(_) => flash_storage_read(gba, address),
        StorageKind::Eeprom(_) => eeprom_storage_read(gba, address),
    }
}

/// Nim method `[]=` on Storage: dispatch on the chip.
pub fn storage_write(gba: &mut Gba, address: u32, value: u8) {
    match gba.storage.kind {
        StorageKind::Base => base_storage_write(gba, address, value),
        StorageKind::Sram => sram_storage_write(gba, address, value),
        StorageKind::NoBackup => no_backup_storage_write(gba, address, value),
        StorageKind::Pending(_) => pending_storage_write(gba, address, value),
        StorageKind::Flash(_) => flash_storage_write(gba, address, value),
        StorageKind::Eeprom(_) => eeprom_storage_write(gba, address, value),
    }
}

pub fn base_storage_read(gba: &mut Gba, address: u32) -> u8 {
    panic!("Storage.[] not implemented for Storage")
}

pub fn base_storage_write(gba: &mut Gba, address: u32, value: u8) {
    panic!("Storage.[]= not implemented for Storage")
}

/// What write_save puts on disk: the chip bytes, then on an RTC cart the
/// clock trailer.
/// PORT: takes the machine: `st.rtc` is `gba.bus.gpio.rtc` (Storage.rtc is a
/// flag).
pub fn battery_file_bytes(gba: &mut Gba) -> Vec<u8> {
    let mut result = vec![0u8; gba.storage.memory.len()];
    if gba.storage.memory.len() > 0 {
        let n = gba.storage.memory.len();
        result[..n].copy_from_slice(&gba.storage.memory[..n]);
    }
    // A 4 Kbit EEPROM loaded from a longer file keeps the file's tail
    if gba.storage.memory.len() == 0x200 {
        for &b in gba.storage.eeprom_file_tail.iter() {
            result.push(b);
        }
    }
    if gba.storage.rtc {
        let t = rtc_trailer_bytes(gba);
        for b in t {
            result.push(b);
        }
    } else if gba.storage.has_trailer {
        for b in gba.storage.trailer {
            result.push(b);
        }
    }
    result
}

/// PORT: takes the machine (battery_file_bytes reads the RTC).
pub fn write_save(gba: &mut Gba) {
    // Empty save_path = no battery file; dirty stays set so a rebind flushes.
    if gba.storage.dirty && gba.storage.save_path.len() > 0 {
        let bytes = battery_file_bytes(gba);
        let path = gba.storage.save_path.clone();
        match write_file_atomic(&path, &bytes, true) {
            Ok(()) => {
                gba.storage.dirty = false;
                gba.storage.save_error = String::new();
            }
            Err(e) => {
                // The game plays on with its RAM still dirty: every frame retries
                if gba.storage.save_error.len() == 0 {
                    gba.storage.save_error_new = true;
                    eprintln!("Failed to write save file: {}", gba.storage.save_path);
                }
                // PORT: Nim's getCurrentExceptionMsg(); the io::Error's text.
                gba.storage.save_error = e.to_string();
            }
        }
    }
}

/// storage.nim `read_half`.
pub fn read_half_storage(gba: &mut Gba, address: u32) -> u16 {
    0x0101u16 * storage_read(gba, address) as u16
}

/// storage.nim `read_word`.
pub fn read_word_storage(gba: &mut Gba, address: u32) -> u32 {
    0x01010101u32 * storage_read(gba, address) as u32
}

pub fn eeprom_at(st: &Storage, address: u32) -> bool {
    // An undecided chip takes the window too (storage/pending.nim)
    if st.is_pending() {
        return address >= st.pending_ref().eeprom_floor && address <= 0x0DFFFFFFu32;
    }
    st.is_eeprom() && (address >= 0x0D000000u32 && address <= 0x0DFFFFFFu32)
}
