//! Port of `src/dingbat/gba/cartridge.nim`.

use super::*;

/// The cartridge bus's reach: 0x08000000..0x09FFFFFF.
pub const GBA_ROM_MAX: usize = 32 * 1024 * 1024;

pub fn new_cartridge(rom_path: &str) -> std::io::Result<Cartridge> {
    new_cartridge_from_bytes(std::fs::read(rom_path)?)
}

// new_cartridge's body after the file read, for hosts without a file system
// (new_gba_from_bytes).
pub fn new_cartridge_from_bytes(data: Vec<u8>) -> std::io::Result<Cartridge> {
    if data.len() > GBA_ROM_MAX {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("ROM is {} bytes; a GBA cartridge holds at most 32 MiB", data.len()),
        ));
    }
    let mut result = Cartridge::default();
    let sz = data.len() as isize;
    // Next power of two >= the ROM size (floor 0x100)
    let mut alloc: isize = 0x100;
    while alloc < sz {
        alloc <<= 1;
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
        for i in 1..4isize {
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
    Ok(result)
}

/// Reading past the end of the ROM: `(addr >> 1) & 0xFFFF`, split into bytes.
#[inline]
pub fn rom_open_bus(address: u32) -> u8 {
    ((0xFFFFu32 & (address >> 1)) >> (8 * (address & 1))) as u8
}

impl Cartridge {
    pub fn title(&self) -> Vec<u8> {
        self.rom[0x0A0..0x0AC].to_vec()
    }

    // the raw header bytes (compare with `game_code(&gba.cartridge) == b"KYGE"`)
    pub fn game_code(&self) -> Vec<u8> {
        self.rom[0x0AC..0x0B0].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rom_past_the_cartridge_bus_is_refused() {
        let rom = vec![0u8; GBA_ROM_MAX];
        assert_eq!(new_cartridge_from_bytes(rom.clone()).ok().unwrap().rom_mask, (GBA_ROM_MAX - 1) as u32);
        let e = new_cartridge_from_bytes(vec![0u8; GBA_ROM_MAX + 1]).err().unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    }
}
