//! Port of `src/dingbat/gba/cartridge.nim`.

use super::*;

pub fn new_cartridge(rom_path: &str) -> std::io::Result<Cartridge> {
    Ok(new_cartridge_from_bytes(std::fs::read(rom_path)?))
}

// PORT: no Nim counterpart as a proc: new_cartridge's body after the file
// read, for hosts without a file system (new_gba_from_bytes).
pub fn new_cartridge_from_bytes(data: Vec<u8>) -> Cartridge {
    let mut result = Cartridge::default();
    let sz = data.len() as isize;
    // Next power of two >= the ROM size (floor 0x100)
    let mut alloc: isize = 0x100;
    while alloc < sz {
        alloc = alloc << 1;
    }
    // 1 MiB carts mirror the image 4x in a 4 MiB window
    if sz == 0x100000 {
        alloc = 0x400000;
    }
    result.rom = vec![0u8; alloc as usize];
    result.rom_mask = (alloc - 1) as u32;
    result.rom_size = sz;
    result.rom[..sz as usize].copy_from_slice(&data[..sz as usize]);
    if sz == 0x100000 {
        for i in 1..=3isize {
            result.rom.copy_within(0..sz as usize, (i * sz) as usize);
        }
    }
    // Identity hashed once, as loaded (the cheat engine patches `rom`)
    let idn = sz.min(0x100000);
    result.rom_identity = if idn <= 0 { fnv1a(&result.rom[0..0]) } else { fnv1a(&result.rom[0..idn as usize]) };
    result.rom_identity_whole = if sz <= idn {
        result.rom_identity
    } else {
        fnv1a_more(result.rom_identity, &result.rom[idn as usize..sz as usize])
    };
    result
}

/// Reading past the end of the ROM: `(addr >> 1) & 0xFFFF`, split into bytes.
#[inline]
pub fn rom_open_bus(address: u32) -> u8 {
    ((0xFFFFu32 & (address >> 1)) >> (8 * (address & 1))) as u8
}

impl Cartridge {
    // PORT: Nim returns a `string` of the raw header bytes; here the bytes.
    pub fn title(&self) -> Vec<u8> {
        let mut result = vec![0u8; 12];
        for i in 0..12 {
            result[i] = self.rom[0x0A0 + i];
        }
        result
    }

    // PORT: Nim returns a `string` of the raw header bytes; here the bytes
    // (compare with `game_code(&gba.cartridge) == b"KYGE"`).
    pub fn game_code(&self) -> Vec<u8> {
        let mut result = vec![0u8; 4];
        for i in 0..4 {
            result[i] = self.rom[0x0AC + i];
        }
        result
    }
}
