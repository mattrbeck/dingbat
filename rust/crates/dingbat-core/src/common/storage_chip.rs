//! Which backup chip a ROM carries, and the FLASH chip's command state
//! machine. Shared with the DS slot-2 cart (nds/io/slot2.rs): a GBA cart in a
//! DS reaches the same chips (GBATEK "DS Cartridge GBA Slot"). Sets of
//! `StorageType` and `FlashStateFlag` are bit masks (bit = ordinal).

ord_enum! {
    #[allow(non_camel_case_types)] // the names reach the DS state layout (Slot2 GBA cart)
    pub enum StorageType { stEEPROM, stSRAM, stFLASH, stFLASH512, stFLASH1M, stNone }
}
pub use StorageType::*;

ord_enum! {
    #[allow(non_camel_case_types)] // the names reach the DS state layout (Slot2 GBA cart)
    pub enum FlashStateFlag {
        fsReady, fsCmd1, fsCmd2, fsIdentification, fsPrepareWrite, fsPrepareErase, fsSetBank,
    }
}
pub use FlashStateFlag::*;

/// The type's printed name.
pub fn storage_type_str(t: StorageType) -> &'static str {
    match t {
        stEEPROM => "EEPROM",
        stSRAM => "SRAM",
        stFLASH => "FLASH",
        stFLASH512 => "FLASH512",
        stFLASH1M => "FLASH1M",
        stNone => "none",
    }
}

pub fn match_str(t: StorageType) -> &'static [u8] {
    match t {
        stEEPROM => b"EEPROM_V",
        stSRAM => b"SRAM_V",
        stFLASH => b"FLASH_V",
        stFLASH512 => b"FLASH512_V",
        stFLASH1M => b"FLASH1M_V",
        stNone => b"",
    }
}

pub fn storage_bytes(t: StorageType) -> usize {
    match t {
        stEEPROM => 0, // handled by EEPROM class
        stSRAM => 0x08000,
        stFLASH => 0x10000,
        stFLASH512 => 0x10000,
        stFLASH1M => 0x20000,
        stNone => 0,
    }
}

// Substring search over the ROM bytes. A byte-at-a-time scan of a 16 MB ROM
// a dozen times over cost 1.3 billion instructions at load.
// Blocks of 64 candidate ends are screened for the needle's last two bytes
// with no branch inside the block (the screen vectorises); only a block with
// a hit is compared position by position.
pub fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    let n = needle.len();
    if n == 0 {
        return true;
    }
    if hay.len() < n {
        return false;
    }
    if n == 1 {
        return hay.contains(&needle[0]);
    }
    const W: usize = 64;
    let (a, b) = (needle[n - 2], needle[n - 1]);
    let at = |e: usize| hay[e] == b && hay[e + 1 - n..=e] == *needle;
    let mut start = n - 1; // first candidate end in this block
    while start + W <= hay.len() {
        let blk: &[u8; W + 1] = hay[start - 1..start + W].try_into().unwrap();
        let hit = (0..W).fold(false, |h, i| h | ((blk[i] == a) & (blk[i + 1] == b)));
        if hit && (start..start + W).any(at) {
            return true;
        }
        start += W;
    }
    (start..hay.len()).any(at)
}

/// Which of the save libraries' name strings a ROM holds (bit = index in
/// `LIBRARY_NAMES`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LibraryNames(u8);

const LIBRARY_NAMES: [&[u8]; 7] =
    [b"EEPROM_V", b"SRAM_V", b"SRAM_F_V", b"FLASH_V", b"FLASH512_V", b"FLASH1M_V", b"SIIRTC_V"];

impl LibraryNames {
    /// One pass over the ROM for all seven names, in place of a search of
    /// the whole ROM per name per question (fourteen at a game load). The
    /// names' last six bytes are searched for as a set, with one skip table.
    pub fn scan(content: &[u8]) -> LibraryNames {
        const W: usize = 6;
        let mut skip = [W as u8; 256];
        for name in LIBRARY_NAMES {
            let tail = &name[name.len() - W..];
            for (i, &c) in tail[..W - 1].iter().enumerate() {
                skip[c as usize] = skip[c as usize].min((W - 1 - i) as u8);
            }
        }
        let mut found = 0u8;
        let mut e = W - 1;
        while e < content.len() {
            let c = content[e];
            if c == b'V' && content[e - 1] == b'_' {
                for (i, name) in LIBRARY_NAMES.iter().enumerate() {
                    if content[..=e].ends_with(name) {
                        found |= 1 << i;
                    }
                }
            }
            e += skip[c as usize] as usize;
        }
        LibraryNames(found)
    }

    /// Whether the ROM contains `name`, one of LIBRARY_NAMES.
    pub fn has(self, name: &[u8]) -> bool {
        let i = LIBRARY_NAMES.iter().position(|n| *n == name).expect("a save library name");
        self.0 >> i & 1 != 0
    }
}

pub fn find_storage_type(names: LibraryNames) -> StorageType {
    // Every non-EEPROM library named: no chip. Top Gun: Combat Zones (the only
    // such game in the library) probes SRAM and two flash IDs at boot and
    // disables its menu if any answers (an anti-copier check; TCRF). Pairs of
    // these strings (Rockman EXE 4.5, One Piece) are real chips.
    if names.has(b"SRAM_V") && names.has(b"FLASH512_V") && names.has(b"FLASH1M_V") {
        return stNone;
    }
    // SRAM and one flash library: flash (Rockman EXE 4.5 waits on a flash
    // answer and never saves to SRAM).
    if names.has(b"SRAM_V") && !names.has(b"EEPROM_V") {
        for t in [stFLASH512, stFLASH1M, stFLASH] {
            if names.has(match_str(t)) {
                return t;
            }
        }
    }
    for &t in StorageType::ALL {
        if t != stNone && names.has(match_str(t)) {
            return t;
        }
    }
    // No library string (FRAM's SRAM_F_V among them, the SRAM interface). The
    // GBA core lets the game's accesses choose (storage/pending.rs); the DS
    // slot-2 cart keeps this guess.
    stSRAM
}

/// No backup library linked: a game with its own save routine, or none
/// (Famicom Mini Vol. 04 Excitebike (J) saves to a 64 Kbit EEPROM with no
/// EEPROM_V string).
pub fn names_no_save_library(names: LibraryNames) -> bool {
    for s in [&b"EEPROM_V"[..], b"SRAM_V", b"SRAM_F_V", b"FLASH_V", b"FLASH512_V", b"FLASH1M_V"] {
        if names.has(s) {
            return false;
        }
    }
    true
}

/// A StorageType bit mask (bit = ordinal).
/// The chips a ROM could carry when it links EEPROM beside another backup
/// library; empty when the strings leave no choice. Such a ROM cannot say which
/// board it is on: Breath of Fire (J) and Super Monkey Ball Jr (U) both link
/// EEPROM_V121, FLASH_V124 and SRAM_V112 and save to SRAM and EEPROM
/// respectively, so the battery file or the game's accesses choose
/// (storage/pending.rs; docs/dev/playtest-bugs.md §105). FRAM (SRAM_F_V)
/// answers as SRAM.
pub fn storage_candidates(names: LibraryNames) -> u32 {
    if names_no_save_library(names) {
        return (1u32 << stEEPROM.ord())
            | (1u32 << stSRAM.ord())
            | (1u32 << stFLASH512.ord())
            | (1u32 << stFLASH1M.ord());
    }
    if !names.has(b"EEPROM_V") {
        return 0;
    }
    let mut result: u32 = 1u32 << stEEPROM.ord();
    if names.has(b"SRAM_V") || names.has(b"SRAM_F_V") {
        result |= 1u32 << stSRAM.ord();
    }
    for t in [stFLASH512, stFLASH1M, stFLASH] {
        if names.has(match_str(t)) {
            result |= 1u32 << t.ord();
        }
    }
    if result.count_ones() < 2 {
        result = 0;
    }
    result
}

/// Nintendo's S-3511A RTC library links "SIIRTC_V". In the 7,906-ROM
/// compatibility library it occurs in exactly Pokemon Ruby/Sapphire/Emerald,
/// Boktai 1-3, Rockman EXE 4.5, Sennen Kazoku and both Legendz families (with
/// their hacks and translations).
pub fn rom_has_rtc(names: LibraryNames) -> bool {
    names.has(b"SIIRTC_V")
}

// ---------------------------------------------------------------------------
// FLASH (GBATEK "GBA Cart Backup Flash ROM"): JEDEC-style command sequences at
// 5555h/2AAAh, 64 KB banks.

pub const FLASH_CMD_ENTER_IDENT: u8 = 0x90;
pub const FLASH_CMD_EXIT_IDENT: u8 = 0xF0;
pub const FLASH_CMD_PREPARE_ERASE: u8 = 0x80;
pub const FLASH_CMD_ERASE_ALL: u8 = 0x10;
pub const FLASH_CMD_ERASE_CHUNK: u8 = 0x30;
pub const FLASH_CMD_PREPARE_WRITE: u8 = 0xA0;
pub const FLASH_CMD_SET_BANK: u8 = 0xB0;

pub fn flash_id(t: StorageType) -> u16 {
    match t {
        stFLASH1M => 0x1362u16,                                         // Sanyo
        stFLASH | stFLASH512 | stEEPROM | stSRAM | stNone => 0x1B32u16, // Panasonic
    }
}

#[inline(always)]
fn fs_bit(f: FlashStateFlag) -> u32 {
    1u32 << f.ord()
}

/// `state` is a bit mask of FlashStateFlags (bit = ordinal).
pub fn flash_read(memory: &[u8], state: u32, bank: u8, id: u16, address: u32) -> u8 {
    let a = address & 0xFFFFu32;
    if state & fs_bit(fsIdentification) != 0 && a <= 1 {
        ((id >> (8 * a)) & 0xFF) as u8
    } else {
        memory[(0x10000 * bank as isize + a as isize) as usize]
    }
}

pub fn flash_write(
    memory: &mut [u8],
    state: &mut u32,
    bank: &mut u8,
    flash_type: StorageType,
    address: u32,
    value: u8,
) -> bool {
    let mut result = false;
    let a = address & 0xFFFFu32;
    if *state & fs_bit(fsPrepareWrite) != 0 {
        let i = (0x10000 * *bank as isize + a as isize) as usize;
        memory[i] &= value;
        result = true;
        *state &= !fs_bit(fsPrepareWrite);
    } else if *state & fs_bit(fsSetBank) != 0 {
        *bank = value & 1;
        *state &= !fs_bit(fsSetBank);
    } else if *state & fs_bit(fsReady) != 0 {
        if a == 0x5555 && value == 0xAA {
            *state &= !fs_bit(fsReady);
            *state |= fs_bit(fsCmd1);
        }
    } else if *state & fs_bit(fsCmd1) != 0 {
        if a == 0x2AAA && value == 0x55 {
            *state &= !fs_bit(fsCmd1);
            *state |= fs_bit(fsCmd2);
        }
    } else if *state & fs_bit(fsCmd2) != 0 {
        if a == 0x5555 {
            match value {
                FLASH_CMD_ENTER_IDENT => {
                    *state |= fs_bit(fsIdentification);
                }
                FLASH_CMD_EXIT_IDENT => {
                    *state &= !fs_bit(fsIdentification);
                }
                FLASH_CMD_PREPARE_ERASE => {
                    *state |= fs_bit(fsPrepareErase);
                }
                FLASH_CMD_ERASE_ALL => {
                    if *state & fs_bit(fsPrepareErase) != 0 {
                        for i in 0..memory.len() {
                            memory[i] = 0xFF;
                        }
                        result = true;
                        *state &= !fs_bit(fsPrepareErase);
                    }
                }
                FLASH_CMD_PREPARE_WRITE => {
                    *state |= fs_bit(fsPrepareWrite);
                }
                FLASH_CMD_SET_BANK => {
                    if flash_type == stFLASH1M {
                        *state |= fs_bit(fsSetBank);
                    }
                }
                _ => {
                    echo!("Unsupported flash command {:02X}", value);
                }
            }
        } else if *state & fs_bit(fsPrepareErase) != 0 && (a & 0x0FFFu32) == 0 && value == FLASH_CMD_ERASE_CHUNK {
            for i in 0..0x1000isize {
                memory[(0x10000 * *bank as isize + a as isize + i) as usize] = 0xFF;
            }
            result = true;
            *state &= !fs_bit(fsPrepareErase);
        }
        *state &= !fs_bit(fsCmd2);
        *state |= fs_bit(fsReady);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng() -> impl FnMut() -> u32 {
        let mut x = 0x2545F491u32;
        move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        }
    }

    #[test]
    fn contains_bytes_agrees_with_a_plain_search() {
        // A small alphabet so needles occur, straddle block edges and nearly occur.
        let mut next = rng();
        for _ in 0..400 {
            let hay: Vec<u8> = (0..(next() % 300) as usize).map(|_| b'a' + (next() % 3) as u8).collect();
            let needle: Vec<u8> = (0..(2 + next() % 6) as usize).map(|_| b'a' + (next() % 3) as u8).collect();
            assert_eq!(contains_bytes(&hay, &needle), hay.windows(needle.len()).any(|w| w == &needle[..]));
        }
    }

    #[test]
    fn the_scan_agrees_with_a_search_per_name() {
        // Filler from the names' own letters, with whole names, names cut
        // short and names run together dropped in.
        let letters = b"EPROMSAFLH512ITC_V";
        let mut next = rng();
        for round in 0..600 {
            let mut hay: Vec<u8> = Vec::new();
            for _ in 0..next() % 12 {
                match next() % 4 {
                    0 => {
                        let name = LIBRARY_NAMES[(next() % 7) as usize];
                        let from = if next() % 3 == 0 { (next() % 3) as usize } else { 0 };
                        let to = if next() % 3 == 0 { name.len() - 1 } else { name.len() };
                        hay.extend_from_slice(&name[from..to]);
                    }
                    1 => hay.extend((0..next() % 9).map(|_| letters[(next() % 18) as usize])),
                    2 => hay.extend((0..next() % 40).map(|_| next() as u8)),
                    _ => hay.extend(core::iter::repeat_n(0xFFu8, (next() % 9) as usize)),
                }
            }
            let names = LibraryNames::scan(&hay);
            for name in LIBRARY_NAMES {
                assert_eq!(names.has(name), contains_bytes(&hay, name), "round {round}");
            }
        }
    }
}
