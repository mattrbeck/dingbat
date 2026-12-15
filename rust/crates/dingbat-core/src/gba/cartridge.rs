//! Port of `src/dingbat/gba/cartridge.nim`.

use super::*;

/// The cartridge bus's reach: 0x08000000..0x09FFFFFF.
pub const GBA_ROM_MAX: usize = 32 * 1024 * 1024;

pub fn new_cartridge(rom_path: &str) -> std::io::Result<Cartridge> {
    use std::io::Read;
    let f = std::fs::File::open(rom_path)?;
    let len = f.metadata()?.len().min(GBA_ROM_MAX as u64 + 1) as usize;
    // Read into the cartridge's own buffer, already its padded size.
    let mut data = Vec::with_capacity(rom_alloc(len));
    f.take(GBA_ROM_MAX as u64 + 1).read_to_end(&mut data)?;
    new_cartridge_from_bytes(data)
}

/// The ROM buffer for a file of `sz` bytes: the next power of two (floor
/// 0x100); 1 MiB carts mirror the image 4x in a 4 MiB window.
///
/// The power of two lets the fetch fast path mask with rom_mask while reads
/// from the file's end up return the open-bus address pattern (GBATEK: unused
/// gamepak area reads Address/2 AND FFFFh; jsmolka unsafe test 2). The floor
/// only keeps the header in range; a 1.7 KB test ROM floats from 2 KB.
/// 1 MiB carts (Classic NES Series / Famicom Mini) mirror the image (GBATEK
/// "GBA Cart Protections": "ROM mirrors"; Classic NES Metroid shows "GAME PAK
/// ERROR" without); 4x then the address pattern is assumed. Built at load so
/// the read path stays branch-free.
fn rom_alloc(sz: usize) -> usize {
    if sz == 0x100000 { 0x400000 } else { sz.next_power_of_two().max(0x100) }
}

// new_cartridge's body after the file read, for hosts without a file system
// (new_gba_from_bytes). The ROM is padded in place.
pub fn new_cartridge_from_bytes(mut data: Vec<u8>) -> std::io::Result<Cartridge> {
    if data.len() > GBA_ROM_MAX {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("ROM is {} bytes; a GBA cartridge holds at most 32 MiB", data.len()),
        ));
    }
    let mut result = Cartridge::default();
    let sz = data.len() as isize;
    let alloc = rom_alloc(data.len()) as isize;
    data.resize(alloc as usize, 0);
    data.shrink_to(alloc as usize);
    result.rom = data;
    result.rom_mask = (alloc - 1) as u32;
    result.rom_size = sz;
    if sz == 0x100000 {
        for i in 1..4isize {
            result.rom.copy_within(0..sz as usize, (i * sz) as usize);
        }
    }
    // Identity hashed once, as loaded: the cheat engine patches `rom` in place,
    // and a changed hash would stop the game's save states loading. One pass
    // gives the first 1 MB (state header identity) and the whole file (whole-ROM
    // trailer), ~70 ms for a 32 MB cart.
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

    // the raw header bytes (compare with `game_code(&gba.cartridge) == b"KYGE"`);
    // finds cart hardware that cannot be probed at runtime (tilt, gyro).
    pub fn game_code(&self) -> Vec<u8> {
        self.rom[0x0AC..0x0B0].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_padded_rom_is_the_file_then_zeros() {
        let dir = std::env::temp_dir().join(format!("dingbat_cart_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for sz in [0usize, 1, 0xC0, 0x100, 0x101, 0x3_0000, 0x10_0000, 0x10_0001, 0x40_0000] {
            let file: Vec<u8> = (0..sz).map(|i| (i * 7 + i / 251) as u8 | 1).collect();
            let mut want = vec![0u8; if sz == 0x10_0000 { 0x40_0000 } else { sz.next_power_of_two().max(0x100) }];
            want[..sz].copy_from_slice(&file);
            if sz == 0x10_0000 {
                for i in 1..4 {
                    want.copy_within(0..sz, i * sz);
                }
            }
            let path = dir.join(format!("{sz}.gba"));
            std::fs::write(&path, &file).unwrap();
            for c in [
                new_cartridge_from_bytes(file.clone()).ok().unwrap(),
                new_cartridge(path.to_str().unwrap()).ok().unwrap(),
            ] {
                assert!(c.rom == want, "{sz}");
                assert_eq!(c.rom.capacity(), want.len());
                assert_eq!((c.rom_size, c.rom_mask), (sz as isize, want.len() as u32 - 1));
                assert_eq!(c.rom_identity_whole, fnv1a(&file));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rom_past_the_cartridge_bus_is_refused() {
        let rom = vec![0u8; GBA_ROM_MAX];
        assert_eq!(new_cartridge_from_bytes(rom.clone()).ok().unwrap().rom_mask, (GBA_ROM_MAX - 1) as u32);
        let e = new_cartridge_from_bytes(vec![0u8; GBA_ROM_MAX + 1]).err().unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    }
}
