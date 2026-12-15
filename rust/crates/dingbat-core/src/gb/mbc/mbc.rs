use super::*;

// MBC5+RUMBLE (cart types 0x1C-0x1E): bit 3 of the RAM-bank register drives
// the motor, leaving only bits 0-2 for bank selection.
#[derive(Clone, Default)]
pub struct Mbc5Rumble {
    pub base: Mbc5,
    pub rumble: bool, // transient motor state; deliberately not serialized
}

impl core::ops::Deref for Mbc5Rumble {
    type Target = Mbc5;
    fn deref(&self) -> &Mbc5 {
        &self.base
    }
}

impl core::ops::DerefMut for Mbc5Rumble {
    fn deref_mut(&mut self) -> &mut Mbc5 {
        &mut self.base
    }
}

/// Does the header with its $0100 entry at `base` carry the boot logo, compared
/// against the cart's own? Weaker than a checksum on purpose: an older mooneye
/// multicart_rom_8Mb has only the logo in its extra quarters.
pub fn header_logo_ok(rom: &[u8], base: usize) -> bool {
    if base + 0x34 > rom.len() {
        return false;
    }
    for i in 0x04..0x34 {
        if rom[base + i] != rom[0x100 + i] {
            return false;
        }
    }
    true
}

/// MBC1M (Pan Docs): 8 Mbit, no header flag, so count logos at the 256 KiB
/// quarters (>= 3 of 4).
pub fn is_mbc1_multicart(rom: &[u8]) -> bool {
    if rom.len() != 0x100000 {
        return false;
    }
    let mut headers = 0;
    for page in 0..4 {
        if header_logo_ok(rom, page * 0x40000 + 0x100) {
            headers += 1;
        }
    }
    headers >= 3
}

impl Mbc {
    pub fn mbc_read(&mut self, idx: u16) -> u8 {
        match self.kind {
            MbcKind::Rom => self.rom_read(idx),
            MbcKind::Mbc1(_) => self.mbc1_read(idx),
            MbcKind::Mbc2(_) => self.mbc2_read(idx),
            MbcKind::Mbc3(_) => self.mbc3_read(idx),
            MbcKind::Mbc5(_) => self.mbc5_read(idx),
            MbcKind::Mbc5Rumble(_) => self.mbc5_read(idx),
            MbcKind::Mbc7(_) => self.mbc7_read(idx),
            MbcKind::Huc1(_) => self.huc1_read(idx),
            MbcKind::Huc3(_) => self.huc3_read(idx),
            MbcKind::Mmm01(_) => self.mmm01_read(idx),
            MbcKind::Mbc6(_) => self.mbc6_read(idx),
            MbcKind::PocketCamera(_) => self.camera_read(idx),
            MbcKind::Tama5(_) => self.tama5_read(idx),
        }
    }
}

impl Gb {
    pub fn mbc_write(&mut self, idx: u16, val: u8) {
        match self.cartridge.kind {
            MbcKind::Rom => self.rom_write(idx, val),
            MbcKind::Mbc1(_) => self.mbc1_write(idx, val),
            MbcKind::Mbc2(_) => self.mbc2_write(idx, val),
            MbcKind::Mbc3(_) => self.mbc3_write(idx, val),
            MbcKind::Mbc5(_) => self.mbc5_write(idx, val),
            MbcKind::Mbc5Rumble(_) => self.mbc5_write(idx, val),
            MbcKind::Mbc7(_) => self.mbc7_write(idx, val),
            MbcKind::Huc1(_) => self.huc1_write(idx, val),
            MbcKind::Huc3(_) => self.huc3_write(idx, val),
            MbcKind::Mmm01(_) => self.mmm01_write(idx, val),
            MbcKind::Mbc6(_) => self.mbc6_write(idx, val),
            MbcKind::PocketCamera(_) => self.camera_write(idx, val),
            MbcKind::Tama5(_) => self.tama5_write(idx, val),
        }
    }
}

impl Mbc {
    // Flat-ROM window cache: byte offsets of the 0x0000 and 0x4000 windows, or
    // None to keep the dispatcher. Resynced only where the map can change: a
    // cart write below 0x8000 (memory.rs), construction, and a state load
    // (savestate.rs), which bypasses the register writes. TAMA5 opts out
    // because its banks move on 0xA000-0xBFFF writes.
    pub fn mbc_rom_map(&self) -> Option<(usize, usize)> {
        Some(match self.kind {
            MbcKind::Rom => self.rom_rom_map(),
            MbcKind::Mbc1(_) => self.mbc1_rom_map(),
            MbcKind::Mbc2(_) => self.mbc2_rom_map(),
            MbcKind::Mbc3(_) => self.mbc3_rom_map(),
            MbcKind::Mbc5(_) => self.mbc5_rom_map(),
            MbcKind::Mbc5Rumble(_) => self.mbc5_rom_map(),
            MbcKind::Mbc7(_) => self.mbc7_rom_map(),
            MbcKind::Huc1(_) => self.huc1_rom_map(),
            MbcKind::Huc3(_) => self.huc3_rom_map(),
            MbcKind::Mmm01(_) => self.mmm01_rom_map(),
            MbcKind::PocketCamera(_) => self.camera_rom_map(),
            // Base method: MBC6 and TAMA5 opt out.
            MbcKind::Mbc6(_) | MbcKind::Tama5(_) => return None,
        })
    }

    pub fn mbc_sync_rom_map(&mut self) {
        let map = self.mbc_rom_map();
        (self.rom_lo_base, self.rom_hi_base) = map.unwrap_or_default();
        self.flat_rom = map.is_some();
    }

    #[inline]
    pub fn mbc_read_rom_lo(&mut self, idx: u16) -> u8 {
        if self.flat_rom { self.rom[self.rom_lo_base + idx as usize] } else { self.mbc_read(idx) }
    }

    #[inline]
    pub fn mbc_read_rom_hi(&mut self, idx: u16) -> u8 {
        if self.flat_rom { self.rom[self.rom_hi_base + mbc_rom_offset(idx)] } else { self.mbc_read(idx) }
    }

    // Frontends poll this each frame to drive controller/haptic rumble.
    pub fn mbc_rumble(&self) -> bool {
        match self.kind {
            MbcKind::Mbc5Rumble(_) => self.mbc5_rumble_rumble(),
            _ => false,
        }
    }
}

/// Nim's `changeFileExt` (std/os): replaces the extension after the last dot of
/// the last path component; a leading dot is not an extension.
pub fn change_file_ext(filename: &str, ext: &str) -> String {
    let b = filename.as_bytes();
    let is_sep = |c: u8| c == b'/' || (cfg!(windows) && c == b'\\');
    let mut ext_pos: isize = -1;
    let mut i = b.len() as isize - 1;
    while i >= 0 {
        let c = b[i as usize];
        if c == b'.' {
            if i > 0 && !is_sep(b[(i - 1) as usize]) {
                ext_pos = i;
            }
            break;
        } else if is_sep(c) {
            break;
        }
        i -= 1;
    }
    let norm_ext = if ext.is_empty() || ext.as_bytes()[0] == b'.' { ext.to_string() } else { format!(".{}", ext) };
    if ext_pos < 0 {
        format!("{}{}", filename, norm_ext)
    } else {
        format!("{}{}", &filename[..ext_pos as usize], norm_ext)
    }
}

fn new_mbc(rom: Vec<u8>, ram: Vec<u8>, sav_path: &str, has_battery: bool, kind: MbcKind) -> Mbc {
    Mbc {
        rom_identity: 0,
        rom_file_size: 0,
        rom,
        ram,
        sav_path: sav_path.to_string(),
        has_battery,
        ram_dirty: false,
        save_error: String::new(),
        save_error_new: false,
        flat_rom: false,
        rom_lo_base: 0,
        rom_hi_base: 0,
        kind,
    }
}

pub fn load_cartridge(rom_path: &str) -> std::io::Result<Mbc> {
    use std::io::Read;
    let f = std::fs::File::open(rom_path)?;
    let len = f.metadata()?.len().min(GB_ROM_MAX as u64 + 1) as usize;
    // Read into the cartridge's own buffer, already its padded size.
    let mut raw = Vec::with_capacity(rom_alloc(len));
    f.take(GB_ROM_MAX as u64 + 1).read_to_end(&mut raw)?;
    load_cartridge_bytes(raw, rom_path)
}

/// ROMs are a power of two >= 32 KiB (Pan Docs $0148), padded with $FF (open
/// bus): a jump past the end meets RST $38.
fn rom_alloc(len: usize) -> usize {
    len.next_power_of_two().max(0x8000)
}

/// The largest ROM a mapper here can address: MBC5's 512 banks of 16 KiB.
pub const GB_ROM_MAX: usize = 8 * 1024 * 1024;

pub fn load_cartridge_bytes(raw: Vec<u8>, rom_path: &str) -> std::io::Result<Mbc> {
    if raw.len() > GB_ROM_MAX {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("ROM is {} bytes; no Game Boy cartridge holds more than 8 MiB", raw.len()),
        ));
    }
    let file_size = raw.len();
    let size = rom_alloc(file_size);
    let mut rom = raw;
    rom.resize(size, 0xFF);
    rom.shrink_to(size);

    // MMM01: the real header sits with the menu in the last 32 KiB (Pan Docs).
    // Dumps disagree on which end holds the menu, so both orders are recognised.
    let mut cart_type = rom[0x0147];
    let mut hdr_base: usize = 0;
    let mut mmm01_rotate: usize = 0;
    if [0x0Bu8, 0x0C, 0x0D].contains(&cart_type) {
        mmm01_rotate = 0x8000;
    } else if rom.len() > 0x8000
        && [0x0Bu8, 0x0C, 0x0D].contains(&rom[rom.len() - 0x8000 + 0x0147])
        && header_logo_ok(&rom, rom.len() - 0x8000 + 0x0100)
    {
        hdr_base = rom.len() - 0x8000;
        cart_type = rom[hdr_base + 0x0147];
    }

    let has_ram = [
        0x02u8, 0x03, 0x08, 0x09, 0x0C, 0x0D, 0x10, 0x12, 0x13, 0x1A, 0x1B, 0x1D, 0x1E, 0x20, 0x22, 0xFC, 0xFD, 0xFE,
        0xFF,
    ]
    .contains(&cart_type);
    let has_battery = [0x03u8, 0x06, 0x09, 0x0D, 0x0F, 0x10, 0x13, 0x1B, 0x1E, 0x20, 0x22, 0xFC, 0xFD, 0xFE, 0xFF]
        .contains(&cart_type);

    let ram_sz: usize = match rom[hdr_base + 0x0149] {
        0x01 => 0x0800,
        0x02 => 0x2000,
        0x03 => 0x2000 * 4,
        0x04 => 0x2000 * 16,
        0x05 => 0x2000 * 8,
        _ => 0,
    };

    let sav_path = if rom_path.is_empty() { String::new() } else { change_file_ext(rom_path, ".sav") };

    let mut cart: Mbc;
    match cart_type {
        0x00 | 0x08 | 0x09 => {
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Rom);
        }
        0x01..=0x03 => {
            let actual_ram = if ram_sz == 0 && has_ram { 0x2000 } else { ram_sz };
            let multicart = is_mbc1_multicart(&rom);
            let c = Mbc1 { reg1: 1, multicart, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; actual_ram], &sav_path, has_battery, MbcKind::Mbc1(c));
        }
        0x05 | 0x06 => {
            let c = Mbc2 { rom_bank: 1, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; 0x0200], &sav_path, has_battery, MbcKind::Mbc2(c));
        }
        0x0B..=0x0D => {
            let c = Mmm01 { rom_rotate: mmm01_rotate, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Mmm01(c));
        }
        0x0F..=0x13 => {
            let c = Mbc3 { rom_bank_num: 1, has_rtc: [0x0Fu8, 0x10].contains(&cart_type), ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Mbc3(c));
        }
        0x19..=0x1B => {
            let c = Mbc5 { rom_bank_num: 1, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Mbc5(c));
        }
        0x1C..=0x1E => {
            let c = Mbc5Rumble { base: Mbc5 { rom_bank_num: 1, ..Default::default() }, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Mbc5Rumble(c));
        }
        0x20 => {
            // MBC6 RAM: eight 4 KiB banks (Pan Docs), which the header cannot
            // express. Flash powers up erased (all ones).
            let mut c = Mbc6 { flash: vec![0u8; 0x100000], flash_hidden: vec![0u8; 0x100], ..Default::default() };
            for i in 0..c.flash.len() {
                c.flash[i] = 0xFF;
            }
            for i in 0..c.flash_hidden.len() {
                c.flash_hidden[i] = 0xFF;
            }
            cart = new_mbc(rom, vec![0u8; 0x8000], &sav_path, has_battery, MbcKind::Mbc6(c));
        }
        0x22 => {
            // MBC7: the save is the 256-byte EEPROM; power-on must be 0xFF
            // (erased reads all ones and the games test for it).
            let c = Mbc7 {
                x_sample: 0x8000,
                y_sample: 0x8000,
                latch_armed: true,
                data_reg: 0xFFFF,
                pin_do: true,
                ..Default::default()
            };
            cart = new_mbc(rom, vec![0u8; 0x100], &sav_path, has_battery, MbcKind::Mbc7(c));
            for i in 0..cart.ram.len() {
                cart.ram[i] = 0xFF;
            }
        }
        0xFC => {
            let c = PocketCamera { rom_bank_num: 1, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::PocketCamera(c));
        }
        0xFD => {
            // TAMA5 RAM is 32 bytes; the clock needs a start even with no .sav.
            let c = Tama5::default();
            cart = new_mbc(rom, vec![0u8; 0x20], &sav_path, has_battery, MbcKind::Tama5(c));
            cart.tama5_seed_clock();
        }
        0xFE => {
            // HuC3 clock: with no .sav it starts at zero, stamped with host time.
            let c = Huc3 { rom_bank_num: 1, last_second: gb_rtc_now(), ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Huc3(c));
        }
        0xFF => {
            // bank_low powers up at 1; a later write of 0 maps bank 0 twice.
            let c = Huc1 { bank_low: 1, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Huc1(c));
        }
        _ => {
            echo!("Warning: unimplemented cartridge type 0x{:02X}, treating as ROM", cart_type);
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Rom);
        }
    }

    cart.mbc_load()?;
    // Resync point 2 of 3.
    cart.mbc_sync_rom_map();
    // Identity from the file's bytes without padding.
    cart.rom_identity = fnv1a(&cart.rom[0..file_size]);
    cart.rom_file_size = file_size;
    Ok(cart)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_padded_rom_is_the_file_then_ff() {
        let dir = std::env::temp_dir().join(format!("dingbat_mbc_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for sz in [0x150usize, 0x8000, 0x8001, 0x2_0000, 0x2_4000] {
            let file: Vec<u8> = (0..sz).map(|i| if i == 0x147 { 0 } else { (i * 7 + i / 251) as u8 }).collect();
            let mut want = vec![0xFFu8; sz.next_power_of_two().max(0x8000)];
            want[..sz].copy_from_slice(&file);
            let path = dir.join(format!("{sz}.gb"));
            std::fs::write(&path, &file).unwrap();
            let p = path.to_str().unwrap();
            for c in [load_cartridge_bytes(file.clone(), "").ok().unwrap(), load_cartridge(p).ok().unwrap()] {
                assert!(c.rom == want, "{sz}");
                assert_eq!(c.rom.capacity(), want.len());
                assert_eq!((c.rom_file_size, c.rom_identity), (sz, fnv1a(&file)));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rom_past_what_a_mapper_addresses_is_refused() {
        let mut rom = vec![0u8; GB_ROM_MAX];
        rom[0x147] = 0x19; // MBC5
        assert_eq!(load_cartridge_bytes(rom.clone(), "").ok().unwrap().rom.len(), GB_ROM_MAX);
        rom.push(0);
        let e = load_cartridge_bytes(rom, "").err().unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    }
}
