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

pub fn header_logo_ok(rom: &[u8], base: isize) -> bool {
    if base < 0 || base + 0x34 > rom.len() as isize {
        return false;
    }
    for i in 0x04..0x34 {
        if rom[(base + i) as usize] != rom[(0x100 + i) as usize] {
            return false;
        }
    }
    true
}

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
    pub fn mbc_read(&mut self, idx: isize) -> u8 {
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
    pub fn mbc_write(&mut self, idx: isize, val: u8) {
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
    // Flat-ROM window cache: see mbc.nim. (-1, -1) keeps the dispatcher.
    pub fn mbc_rom_map(&self) -> (isize, isize) {
        match self.kind {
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
            MbcKind::Mbc6(_) | MbcKind::Tama5(_) => (-1, -1),
        }
    }

    pub fn mbc_sync_rom_map(&mut self) {
        let (lo, hi) = self.mbc_rom_map();
        self.rom_lo_base = lo;
        self.rom_hi_base = hi;
        self.flat_rom = lo >= 0 && hi >= 0;
    }

    // PORT: dropped when defined(mbc_map_check) (mbc_map_fail and the cross-check
    // branches of mbc_read_rom_lo / mbc_read_rom_hi).

    #[inline]
    pub fn mbc_read_rom_lo(&mut self, idx: isize) -> u8 {
        if self.flat_rom { self.rom[(self.rom_lo_base + idx) as usize] } else { self.mbc_read(idx) }
    }

    #[inline]
    pub fn mbc_read_rom_hi(&mut self, idx: isize) -> u8 {
        if self.flat_rom { self.rom[(self.rom_hi_base + (idx - 0x4000)) as usize] } else { self.mbc_read(idx) }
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

// PORT: readFile raises IOError in Nim; here the error is returned.
pub fn load_cartridge(rom_path: &str) -> std::io::Result<Mbc> {
    load_cartridge_bytes(std::fs::read(rom_path)?, rom_path)
}

pub fn load_cartridge_bytes(raw: Vec<u8>, rom_path: &str) -> std::io::Result<Mbc> {
    // ROMs are a power of two >= 32 KiB, padded with $FF (open bus).
    let mut size: usize = 0x8000;
    while size < raw.len() {
        size = size << 1;
    }
    let mut rom = vec![0u8; size];
    for i in 0..raw.len() {
        rom[i] = raw[i];
    }
    for i in raw.len()..size {
        rom[i] = 0xFF;
    }

    // MMM01: the real header sits with the menu in the last 32 KiB.
    let mut cart_type = rom[0x0147];
    let mut hdr_base: isize = 0;
    let mut mmm01_rotate: isize = 0;
    if [0x0Bu8, 0x0C, 0x0D].contains(&cart_type) {
        mmm01_rotate = 0x8000;
    } else if rom.len() > 0x8000
        && [0x0Bu8, 0x0C, 0x0D].contains(&rom[rom.len() - 0x8000 + 0x0147])
        && header_logo_ok(&rom, rom.len() as isize - 0x8000 + 0x0100)
    {
        hdr_base = rom.len() as isize - 0x8000;
        cart_type = rom[(hdr_base + 0x0147) as usize];
    }

    let has_ram = [
        0x02u8, 0x03, 0x08, 0x09, 0x0C, 0x0D, 0x10, 0x12, 0x13, 0x1A, 0x1B, 0x1D, 0x1E, 0x20, 0x22, 0xFC, 0xFD, 0xFE,
        0xFF,
    ]
    .contains(&cart_type);
    let has_battery = [0x03u8, 0x06, 0x09, 0x0D, 0x0F, 0x10, 0x13, 0x1B, 0x1E, 0x20, 0x22, 0xFC, 0xFD, 0xFE, 0xFF]
        .contains(&cart_type);

    let ram_sz: usize = match rom[(hdr_base + 0x0149) as usize] {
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
        0x01 | 0x02 | 0x03 => {
            let actual_ram = if ram_sz == 0 && has_ram { 0x2000 } else { ram_sz };
            let multicart = is_mbc1_multicart(&rom);
            let c = Mbc1 { reg1: 1, multicart, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; actual_ram], &sav_path, has_battery, MbcKind::Mbc1(c));
        }
        0x05 | 0x06 => {
            let c = Mbc2 { rom_bank: 1, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; 0x0200], &sav_path, has_battery, MbcKind::Mbc2(c));
        }
        0x0B | 0x0C | 0x0D => {
            let c = Mmm01 { rom_rotate: mmm01_rotate, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Mmm01(c));
        }
        0x0F | 0x10 | 0x11 | 0x12 | 0x13 => {
            let c = Mbc3 { rom_bank_num: 1, has_rtc: [0x0Fu8, 0x10].contains(&cart_type), ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Mbc3(c));
        }
        0x19 | 0x1A | 0x1B => {
            let c = Mbc5 { rom_bank_num: 1, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Mbc5(c));
        }
        0x1C | 0x1D | 0x1E => {
            let c = Mbc5Rumble { base: Mbc5 { rom_bank_num: 1, ..Default::default() }, ..Default::default() };
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Mbc5Rumble(c));
        }
        0x20 => {
            // MBC6 RAM: eight 4 KiB banks. Flash powers up erased (all ones).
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
            // MBC7: the save is the 256-byte EEPROM; power-on must be 0xFF.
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
            eprintln!("Warning: unimplemented cartridge type 0x{:02X}, treating as ROM", cart_type);
            cart = new_mbc(rom, vec![0u8; ram_sz], &sav_path, has_battery, MbcKind::Rom);
        }
    }

    cart.mbc_load()?;
    // Resync point 2 of 3.
    cart.mbc_sync_rom_map();
    // Identity from the file's bytes without padding.
    cart.rom_identity = fnv1a(&cart.rom[0..raw.len()]);
    cart.rom_file_size = raw.len() as isize;
    Ok(cart)
}
