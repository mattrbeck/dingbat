//! Port of `src/dingbat/gba/storage/pending.nim`: a backup chip chosen by
//! what the game does with save memory (see the Nim file for the rules).

use super::*;

/// CPU reads of the SRAM region, with no write among them, that make the
/// next write an SRAM game's.
pub const SRAM_LOAD_READS: isize = 256;

/// PORT: returns the whole Storage of the chip.
pub fn chip_of(gba: &mut Gba, t: StorageType) -> Storage {
    match t {
        stEEPROM => new_eeprom(gba),
        stSRAM => new_sram(),
        stFLASH | stFLASH512 | stFLASH1M => new_flash(t),
        stNone => Storage { kind: StorageKind::NoBackup, ..Default::default() },
    }
}

/// `c` is Nim's `set[StorageType]` (bit = ordinal).
pub fn flash_candidate(c: u32) -> StorageType {
    for t in [stFLASH512, stFLASH1M, stFLASH] {
        if c & (1u32 << t.ord()) != 0 {
            return t;
        }
    }
    stNone
}

/// PORT: returns the whole Storage (kind Pending).
pub fn new_pending_storage(gba: &mut Gba) -> Storage {
    let mut result = Storage {
        kind: StorageKind::Pending(PendingStorage::default()),
        ..Default::default()
    };
    // PORT: always non-nil (gba.cartridge)
    result.pending().eeprom_floor = if true && gba.cartridge.rom_size > 0x1000000 {
        0x0DFFFF00u32
    } else {
        0x0D000000u32
    };
    result
}

/// What the cart and the frontend gave the storage object: kept across a
/// change of chip object.
pub fn carry_storage_fields(dst: &mut Storage, src: &Storage) {
    dst.candidates = src.candidates;
    dst.no_save_library = src.no_save_library;
    dst.save_path = src.save_path.clone();
    dst.rtc_cart = src.rtc_cart;
    dst.rtc = src.rtc;
    dst.has_trailer = src.has_trailer;
    dst.trailer = src.trailer;
    dst.save_error = src.save_error.clone();
    dst.save_error_new = src.save_error_new;
}

/// Replace `gba.storage` with a blank chip of type `t` (stNone: an undecided
/// one), keeping the cart's fields.
/// PORT: Nim returns the new storage, which is `gba.storage`; here it
/// returns nothing: use `gba.storage` (`settle_storage(t)[a]` is
/// `settle_storage(gba, t); storage_read(gba, a)`).
pub fn settle_storage(gba: &mut Gba, t: StorageType) {
    let mut result = if t == stNone { new_pending_storage(gba) } else { chip_of(gba, t) };
    // PORT: always non-nil (old = gba.storage)
    if true {
        carry_storage_fields(&mut result, &gba.storage);
    }
    gba.storage = result;
}

pub fn pending_storage_read(gba: &mut Gba, address: u32) -> u8 {
    if (address >> 24) == 0x0Du32 {
        settle_storage(gba, stEEPROM);
        return storage_read(gba, address);
    }
    if gba.storage.no_save_library && !gba.bus.dma_active {
        settle_storage(gba, stSRAM);
        return storage_read(gba, address);
    }
    if !gba.bus.dma_active && gba.storage.pending_ref().sram_reads >= 0 {
        let p = gba.storage.pending();
        p.sram_reads = (p.sram_reads + 1).min(SRAM_LOAD_READS);
    }
    0xFFu8
}

pub fn pending_storage_write(gba: &mut Gba, address: u32, value: u8) {
    if (address >> 24) == 0x0Du32 {
        settle_storage(gba, stEEPROM);
        storage_write(gba, address, value);
        return;
    }
    if gba.bus.dma_active {
        return;
    }
    if gba.storage.no_save_library {
        let flash = (address & 0xFFFFu32) == 0x5555u32 && value == 0xAAu8;
        settle_storage(gba, if flash { stFLASH512 } else { stSRAM });
        storage_write(gba, address, value);
        return;
    }
    if gba.storage.pending_ref().sram_reads >= SRAM_LOAD_READS
        && gba.storage.candidates & (1u32 << stSRAM.ord()) != 0
    {
        settle_storage(gba, stSRAM);
        storage_write(gba, address, value);
    } else {
        gba.storage.pending().sram_reads = -1; // written before it was read back: a probe
    }
}
