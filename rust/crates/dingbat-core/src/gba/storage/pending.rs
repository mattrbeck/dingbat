//! Port of `src/dingbat/gba/storage/pending.nim`: a backup chip chosen by
//! what the game does with save memory (see the Nim file for the rules).

use super::*;

/// CPU reads of the SRAM region, with no write among them, that make the
/// next write an SRAM game's.
pub const SRAM_LOAD_READS: isize = 256;

impl Gba {
    /// PORT: returns the whole Storage of the chip.
    pub fn chip_of(&mut self, t: StorageType) -> Storage {
        match t {
            stEEPROM => self.new_eeprom(),
            stSRAM => new_sram(),
            stFLASH | stFLASH512 | stFLASH1M => new_flash(t),
            stNone => Storage { kind: StorageKind::NoBackup, ..Default::default() },
        }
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

impl Gba {
    /// PORT: returns the whole Storage (kind Pending).
    pub fn new_pending_storage(&mut self) -> Storage {
        let mut result = Storage { kind: StorageKind::Pending(PendingStorage::default()), ..Default::default() };
        // PORT: always non-nil (gba.cartridge)
        result.pending().eeprom_floor =
            if true && self.cartridge.rom_size > 0x1000000 { 0x0DFFFF00u32 } else { 0x0D000000u32 };
        result
    }
}

impl Storage {
    /// What the cart and the frontend gave the storage object: kept across a
    /// change of chip object.
    pub fn carry_storage_fields(&mut self, src: &Storage) {
        self.candidates = src.candidates;
        self.no_save_library = src.no_save_library;
        self.save_path = src.save_path.clone();
        self.rtc_cart = src.rtc_cart;
        self.rtc = src.rtc;
        self.has_trailer = src.has_trailer;
        self.trailer = src.trailer;
        self.save_error = src.save_error.clone();
        self.save_error_new = src.save_error_new;
    }
}

impl Gba {
    /// Replace `gba.storage` with a blank chip of type `t` (stNone: an undecided
    /// one), keeping the cart's fields.
    /// PORT: Nim returns the new storage, which is `gba.storage`; here it
    /// returns nothing: use `gba.storage` (`settle_storage(t)[a]` is
    /// `settle_storage(gba, t); storage_read(gba, a)`).
    pub fn settle_storage(&mut self, t: StorageType) {
        let mut result = if t == stNone { self.new_pending_storage() } else { self.chip_of(t) };
        // PORT: always non-nil (old = gba.storage)
        if true {
            result.carry_storage_fields(&self.storage);
        }
        self.storage = result;
    }

    pub fn pending_storage_read(&mut self, address: u32) -> u8 {
        if (address >> 24) == 0x0Du32 {
            self.settle_storage(stEEPROM);
            return self.storage_read(address);
        }
        if self.storage.no_save_library && !self.bus.dma_active {
            self.settle_storage(stSRAM);
            return self.storage_read(address);
        }
        if !self.bus.dma_active && self.storage.pending_ref().sram_reads >= 0 {
            let p = self.storage.pending();
            p.sram_reads = (p.sram_reads + 1).min(SRAM_LOAD_READS);
        }
        0xFFu8
    }

    pub fn pending_storage_write(&mut self, address: u32, value: u8) {
        if (address >> 24) == 0x0Du32 {
            self.settle_storage(stEEPROM);
            self.storage_write(address, value);
            return;
        }
        if self.bus.dma_active {
            return;
        }
        if self.storage.no_save_library {
            let flash = (address & 0xFFFFu32) == 0x5555u32 && value == 0xAAu8;
            self.settle_storage(if flash { stFLASH512 } else { stSRAM });
            self.storage_write(address, value);
            return;
        }
        if self.storage.pending_ref().sram_reads >= SRAM_LOAD_READS
            && self.storage.candidates & (1u32 << stSRAM.ord()) != 0
        {
            self.settle_storage(stSRAM);
            self.storage_write(address, value);
        } else {
            self.storage.pending().sram_reads = -1; // written before it was read back: a probe
        }
    }
}
