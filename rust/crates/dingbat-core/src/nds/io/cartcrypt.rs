//! Port of src/dingbat/nds/io/cartcrypt.nim.

use crate::nds::*;

pub const KEY1_TABLE_OFFSET: isize = 0x30;
pub const KEY1_TABLE_SIZE: isize = 0x1048;
pub const KEY2_MASK: u64 = (1u64 << 39) - 1;
pub const KEY2_SEED1: u64 = 0x5C879B9B05u64;
pub const KEY2_PRE_SEED0: u64 = 0x58C56DE0E8u64;
pub const KEY2_SEED_BYTES: [u8; 8] = [0xE8u8, 0x4D, 0x5A, 0xB1, 0x17, 0x8F, 0x99, 0xD5];
pub const SECURE_AREA_ID: &[u8; 8] = b"encryObj";
pub const SECURE_DESTROYED: u32 = 0xE7FFDEFFu32;

// ---------------------------------------------------------------------------
// KEY1

pub fn key1_table_from_bios7(bios7: &[u8]) -> Vec<u8> {
    if (bios7.len() as isize) < KEY1_TABLE_OFFSET + KEY1_TABLE_SIZE {
        return Vec::new();
    }
    let mut result = bios7[KEY1_TABLE_OFFSET as usize..=(KEY1_TABLE_OFFSET + KEY1_TABLE_SIZE - 1) as usize].to_vec();
    let mut any = false;
    for &b in result.iter() {
        if b != 0 {
            any = true;
            break;
        }
    }
    if !any {
        result = Vec::new();
    }
    result
}

impl Key1 {
    #[inline]
    pub fn f(&self, z: u32) -> u32 {
        let mut x = self.buf[0x012 + ((z >> 24) & 0xFF) as usize];
        x = self.buf[0x112 + ((z >> 16) & 0xFF) as usize] + x;
        x = self.buf[0x212 + ((z >> 8) & 0xFF) as usize] ^ x;
        self.buf[0x312 + (z & 0xFF) as usize] + x
    }

    pub fn encrypt64(&self, lo: &mut u32, hi: &mut u32) {
        let mut y = *lo;
        let mut x = *hi;
        for i in 0..=0x0F {
            let z = self.buf[i] ^ x;
            x = y ^ self.f(z);
            y = z;
        }
        *lo = x ^ self.buf[0x10];
        *hi = y ^ self.buf[0x11];
    }

    pub fn decrypt64(&self, lo: &mut u32, hi: &mut u32) {
        let mut y = *lo;
        let mut x = *hi;
        for i in (0x02..=0x11).rev() {
            let z = self.buf[i] ^ x;
            x = y ^ self.f(z);
            y = z;
        }
        *lo = x ^ self.buf[0x01];
        *hi = y ^ self.buf[0x00];
    }
}

#[inline]
pub fn bswap32(v: u32) -> u32 {
    (v >> 24) | ((v >> 8) & 0xFF00) | ((v << 8) & 0xFF0000) | (v << 24)
}

impl Key1 {
    pub fn apply_keycode(&mut self, modulo: isize) {
        // PORT: Nim passes k.code[..] as `var` while reading k; encrypt64 reads
        // only k.buf, so the words go through locals.
        let (mut a, mut b) = (self.code[1], self.code[2]);
        self.encrypt64(&mut a, &mut b);
        self.code[1] = a;
        self.code[2] = b;
        let (mut a, mut b) = (self.code[0], self.code[1]);
        self.encrypt64(&mut a, &mut b);
        self.code[0] = a;
        self.code[1] = b;
        let mut i: isize = 0;
        while i <= 0x44 {
            self.buf[(i / 4) as usize] = self.buf[(i / 4) as usize] ^ bswap32(self.code[((i % modulo) / 4) as usize]);
            i += 4;
        }
        let mut s0: u32 = 0;
        let mut s1: u32 = 0;
        let mut i: isize = 0;
        while i <= 0x1040 {
            self.encrypt64(&mut s0, &mut s1);
            self.buf[(i / 4) as usize] = s1;
            self.buf[(i / 4 + 1) as usize] = s0;
            i += 8;
        }
    }
}

pub fn init_key1(table: &[u8], idcode: u32, level: isize, modulo: isize) -> Key1 {
    assert!(table.len() as isize == KEY1_TABLE_SIZE);
    let mut result = Key1::default();
    for i in 0..result.buf.len() {
        result.buf[i] = (table[i * 4] as u32)
            | ((table[i * 4 + 1] as u32) << 8)
            | ((table[i * 4 + 2] as u32) << 16)
            | ((table[i * 4 + 3] as u32) << 24);
    }
    result.code[0] = idcode;
    result.code[1] = idcode >> 1;
    result.code[2] = idcode << 1;
    if level >= 1 {
        result.apply_keycode(modulo);
    }
    if level >= 2 {
        result.apply_keycode(modulo);
    }
    result.code[1] = result.code[1] << 1;
    result.code[2] = result.code[2] >> 1;
    if level >= 3 {
        result.apply_keycode(modulo);
    }
    result
}

#[inline]
pub fn rd32le(s: &[u8], i: isize) -> u32 {
    let i = i as usize;
    (s[i] as u32) | ((s[i + 1] as u32) << 8) | ((s[i + 2] as u32) << 16) | ((s[i + 3] as u32) << 24)
}

#[inline]
pub fn wr32le(s: &mut [u8], i: isize, v: u32) {
    let i = i as usize;
    s[i] = v as u8;
    s[i + 1] = (v >> 8) as u8;
    s[i + 2] = (v >> 16) as u8;
    s[i + 3] = (v >> 24) as u8;
}

pub fn gamecode(rom: &[u8]) -> u32 {
    if rom.len() < 0x10 { 0u32 } else { rd32le(rom, 0x0C) }
}

impl Key1 {
    pub fn crypt_block(&self, s: &mut [u8], at: isize, encrypt: bool) {
        let mut lo = rd32le(s, at);
        let mut hi = rd32le(s, at + 4);
        if encrypt {
            self.encrypt64(&mut lo, &mut hi);
        } else {
            self.decrypt64(&mut lo, &mut hi);
        }
        wr32le(s, at, lo);
        wr32le(s, at + 4, hi);
    }
}

pub fn decrypt_secure_area(table: &[u8], gamecode: u32, area: &mut [u8]) {
    let k2 = init_key1(table, gamecode, 2, 8);
    k2.crypt_block(area, 0, false);
    let k3 = init_key1(table, gamecode, 3, 8);
    let mut i: isize = 0;
    while i <= 0x7F8 {
        k3.crypt_block(area, i, false);
        i += 8;
    }
}

pub fn encrypt_secure_area(table: &[u8], gamecode: u32, area: &mut [u8]) {
    let k3 = init_key1(table, gamecode, 3, 8);
    let mut i: isize = 0;
    while i <= 0x7F8 {
        k3.crypt_block(area, i, true);
        i += 8;
    }
    let k2 = init_key1(table, gamecode, 2, 8);
    k2.crypt_block(area, 0, true);
}

pub fn has_secure_area(rom: &[u8]) -> bool {
    if rom.len() < 0x8000 {
        return false;
    }
    let off = rd32le(rom, 0x20);
    off >= 0x4000u32 && off < 0x8000u32
}

pub fn id_is(area: &[u8]) -> bool {
    for i in 0..=7 {
        if area[i] != SECURE_AREA_ID[i] {
            return false;
        }
    }
    true
}

pub fn secure_area_form(rom: &[u8], table: &[u8]) -> SecureAreaForm {
    if !has_secure_area(rom) {
        return saNone;
    }
    if id_is(&rom[0x4000..=0x4007]) {
        return saDecrypted;
    }
    if rd32le(rom, 0x4000) == SECURE_DESTROYED && rd32le(rom, 0x4004) == SECURE_DESTROYED {
        return saDestroyed;
    }
    if table.len() as isize == KEY1_TABLE_SIZE {
        let mut first = rom[0x4000..=0x4007].to_vec();
        let k2 = init_key1(table, gamecode(rom), 2, 8);
        k2.crypt_block(&mut first, 0, false);
        let k3 = init_key1(table, gamecode(rom), 3, 8);
        k3.crypt_block(&mut first, 0, false);
        if id_is(&first) {
            return saEncrypted;
        }
    }
    saUnknown
}

pub fn card_secure_area(rom: &[u8], table: &[u8]) -> Vec<u8> {
    if table.len() as isize != KEY1_TABLE_SIZE {
        return Vec::new();
    }
    let mut result = vec![0u8; 0x4000];
    for i in 0..0x4000usize {
        result[i] = if 0x4000 + i < rom.len() { rom[0x4000 + i] } else { 0xFFu8 };
    }
    match secure_area_form(rom, table) {
        saDecrypted | saDestroyed => {
            for i in 0..=7 {
                result[i] = SECURE_AREA_ID[i];
            }
            encrypt_secure_area(table, gamecode(rom), &mut result);
        }
        _ => {}
    }
    result
}

pub fn boot_secure_area(rom: &[u8], table: &[u8], area: &mut [u8]) -> bool {
    match secure_area_form(rom, table) {
        saEncrypted => {
            decrypt_secure_area(table, gamecode(rom), area);
            wr32le(area, 0, SECURE_DESTROYED);
            wr32le(area, 4, SECURE_DESTROYED);
            true
        }
        saDecrypted => {
            wr32le(area, 0, SECURE_DESTROYED);
            wr32le(area, 4, SECURE_DESTROYED);
            true
        }
        saDestroyed => true,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// KEY2

pub fn reverse39(v: u64) -> u64 {
    let mut result: u64 = 0;
    for i in 0..=38 {
        if (v & (1u64 << i)) != 0 {
            result = result | (1u64 << (38 - i));
        }
    }
    result
}

impl Key2 {
    pub fn seed(&mut self, seed0: u64, seed1: u64) {
        self.x = reverse39(seed0 & KEY2_MASK);
        self.y = reverse39(seed1 & KEY2_MASK);
    }
}

pub fn init_key2(seed0: u64, seed1: u64) -> Key2 {
    let mut result = Key2::default();
    result.seed(seed0, seed1);
    result
}

impl Key2 {
    #[inline]
    pub fn next(&mut self) -> u8 {
        let x = self.x;
        let y = self.y;
        self.x = ((((x >> 5) ^ (x >> 17) ^ (x >> 18) ^ (x >> 31)) & 0xFF) + (x << 8)) & KEY2_MASK;
        self.y = ((((y >> 5) ^ (y >> 23) ^ (y >> 18) ^ (y >> 31)) & 0xFF) + (y << 8)) & KEY2_MASK;
        ((self.x ^ self.y) & 0xFF) as u8
    }

    pub fn skip(&mut self, n: isize) {
        for _ in 0..n {
            let _ = self.next();
        }
    }
}

pub fn card_seed0(mmmnnn: u32, seed_select: u8) -> u64 {
    (((mmmnnn & 0xFFFFFF) as u64) << 15) + 0x6000u64 + KEY2_SEED_BYTES[(seed_select & 7) as usize] as u64
}
