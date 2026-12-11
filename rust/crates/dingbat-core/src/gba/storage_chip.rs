//! Port of `src/dingbat/gba/storage_chip.nim`: which backup chip a ROM
//! carries, and the FLASH chip's command state machine. Shared with the DS
//! slot-2 cart in Nim. `StorageType` and `FlashStateFlag` are in types.rs;
//! sets of them are bit masks (bit = ordinal).

use super::*;

/// Nim `$` on a StorageType.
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

// Nim's `content.contains(s)` (std/strutils) on the ROM as a string;
// the ROM is bytes here. Nim's find is libc memmem; a byte-at-a-time scan
// of a 16 MB ROM a dozen times over cost 1.3 billion instructions at load.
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
    // The block screen below is only fast where it vectorises; the web build
    // has no vector unit to give it.
    if cfg!(target_arch = "wasm32") && n < 256 {
        return contains_bytes_skip(hay, needle);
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

/// The same search with a skip table on the byte under the needle's end
/// (needles of 2 to 255 bytes).
pub fn contains_bytes_skip(hay: &[u8], needle: &[u8]) -> bool {
    let n = needle.len();
    let mut skip = [n as u8; 256];
    for (i, &c) in needle[..n - 1].iter().enumerate() {
        skip[c as usize] = (n - 1 - i) as u8;
    }
    let last = needle[n - 1];
    let mut e = n - 1;
    while e < hay.len() {
        let c = hay[e];
        if c == last && hay[e + 1 - n..=e] == *needle {
            return true;
        }
        e += skip[c as usize] as usize;
    }
    false
}

pub fn find_storage_type(content: &[u8]) -> StorageType {
    if contains_bytes(content, b"SRAM_V")
        && contains_bytes(content, b"FLASH512_V")
        && contains_bytes(content, b"FLASH1M_V")
    {
        return stNone;
    }
    if contains_bytes(content, b"SRAM_V") && !contains_bytes(content, b"EEPROM_V") {
        for t in [stFLASH512, stFLASH1M, stFLASH] {
            if contains_bytes(content, match_str(t)) {
                return t;
            }
        }
    }
    for &t in StorageType::ALL {
        if t != stNone && contains_bytes(content, match_str(t)) {
            return t;
        }
    }
    stSRAM
}

pub fn names_no_save_library(content: &[u8]) -> bool {
    for s in [&b"EEPROM_V"[..], b"SRAM_V", b"SRAM_F_V", b"FLASH_V", b"FLASH512_V", b"FLASH1M_V"] {
        if contains_bytes(content, s) {
            return false;
        }
    }
    true
}

/// Nim `set[StorageType]`: bit = ordinal.
pub fn storage_candidates(content: &[u8]) -> u32 {
    if names_no_save_library(content) {
        return (1u32 << stEEPROM.ord())
            | (1u32 << stSRAM.ord())
            | (1u32 << stFLASH512.ord())
            | (1u32 << stFLASH1M.ord());
    }
    if !contains_bytes(content, b"EEPROM_V") {
        return 0;
    }
    let mut result: u32 = 1u32 << stEEPROM.ord();
    if contains_bytes(content, b"SRAM_V") || contains_bytes(content, b"SRAM_F_V") {
        result |= 1u32 << stSRAM.ord();
    }
    for t in [stFLASH512, stFLASH1M, stFLASH] {
        if contains_bytes(content, match_str(t)) {
            result |= 1u32 << t.ord();
        }
    }
    if result.count_ones() < 2 {
        result = 0;
    }
    result
}

pub fn rom_has_rtc(content: &[u8]) -> bool {
    contains_bytes(content, b"SIIRTC_V")
}

// ---------------------------------------------------------------------------
// FLASH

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

/// `state` is Nim's `set[FlashStateFlag]` (bit = ordinal).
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
                    eprintln!("Unsupported flash command {:02X}", value);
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

    #[test]
    fn both_searches_agree_with_a_plain_one() {
        // A small alphabet so needles occur, straddle block edges and nearly occur.
        let mut x = 0x2545F491u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        for _ in 0..400 {
            let hay: Vec<u8> = (0..(next() % 300) as usize).map(|_| b'a' + (next() % 3) as u8).collect();
            let needle: Vec<u8> = (0..(2 + next() % 6) as usize).map(|_| b'a' + (next() % 3) as u8).collect();
            let plain = hay.windows(needle.len()).any(|w| w == &needle[..]);
            assert_eq!(contains_bytes(&hay, &needle), plain);
            if hay.len() >= needle.len() {
                assert_eq!(contains_bytes_skip(&hay, &needle), plain);
            }
        }
    }
}
