//! Port of src/dingbat/nds/io/cartcrypt.nim.

use crate::nds::*;

pub const KEY1_TABLE_OFFSET: usize = 0x30;
pub const KEY1_TABLE_SIZE: usize = 0x1048;
pub const KEY2_MASK: u64 = (1u64 << 39) - 1;
pub const KEY2_SEED1: u64 = 0x5C879B9B05u64;
pub const KEY2_PRE_SEED0: u64 = 0x58C56DE0E8u64;
pub const KEY2_SEED_BYTES: [u8; 8] = [0xE8u8, 0x4D, 0x5A, 0xB1, 0x17, 0x8F, 0x99, 0xD5];
pub const SECURE_AREA_ID: &[u8; 8] = b"encryObj";
pub const SECURE_DESTROYED: u32 = 0xE7FFDEFFu32;

// ---------------------------------------------------------------------------
// KEY1

/// The KEY1 table in a BIOS7 dump; empty when the dump is short or blanked.
pub fn key1_table_from_bios7(bios7: &[u8]) -> Vec<u8> {
    let at = KEY1_TABLE_OFFSET;
    match bios7.get(at..at + KEY1_TABLE_SIZE) {
        Some(t) if t.iter().any(|&b| b != 0) => t.to_vec(),
        _ => Vec::new(),
    }
}

impl Key1 {
    #[inline]
    pub fn f(&self, z: u32) -> u32 {
        let mut x = self.buf[0x012 + ((z >> 24) & 0xFF) as usize];
        x += self.buf[0x112 + ((z >> 16) & 0xFF) as usize];
        x ^= self.buf[0x212 + ((z >> 8) & 0xFF) as usize];
        self.buf[0x312 + (z & 0xFF) as usize] + x
    }

    pub fn encrypt64(&self, lo: &mut u32, hi: &mut u32) {
        let mut y = *lo;
        let mut x = *hi;
        for i in 0..0x10 {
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
        for i in (0x02..0x12).rev() {
            let z = self.buf[i] ^ x;
            x = y ^ self.f(z);
            y = z;
        }
        *lo = x ^ self.buf[0x01];
        *hi = y ^ self.buf[0x00];
    }
}

impl Key1 {
    pub fn apply_keycode(&mut self, modulo: usize) {
        let (mut a, mut b) = (self.code[1], self.code[2]);
        self.encrypt64(&mut a, &mut b);
        self.code[1] = a;
        self.code[2] = b;
        let (mut a, mut b) = (self.code[0], self.code[1]);
        self.encrypt64(&mut a, &mut b);
        self.code[0] = a;
        self.code[1] = b;
        for i in (0..=0x44).step_by(4) {
            self.buf[i / 4] ^= self.code[(i % modulo) / 4].swap_bytes();
        }
        let mut s0: u32 = 0;
        let mut s1: u32 = 0;
        for i in (0..=0x1040).step_by(8) {
            self.encrypt64(&mut s0, &mut s1);
            self.buf[i / 4] = s1;
            self.buf[i / 4 + 1] = s0;
        }
    }
}

pub fn init_key1(table: &[u8], idcode: u32, level: u32, modulo: usize) -> Key1 {
    assert!(table.len() == KEY1_TABLE_SIZE);
    let mut result = Key1::default();
    for (w, b) in result.buf.iter_mut().zip(table.chunks_exact(4)) {
        *w = rd32le(b, 0);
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
    result.code[1] <<= 1;
    result.code[2] >>= 1;
    if level >= 3 {
        result.apply_keycode(modulo);
    }
    result
}

#[inline]
fn rd32le(s: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(s[i..i + 4].try_into().unwrap())
}

#[inline]
fn wr32le(s: &mut [u8], i: usize, v: u32) {
    s[i..i + 4].copy_from_slice(&v.to_le_bytes());
}

pub fn gamecode(rom: &[u8]) -> u32 {
    if rom.len() < 0x10 { 0u32 } else { rd32le(rom, 0x0C) }
}

impl Key1 {
    pub fn crypt_block(&self, s: &mut [u8], at: usize, encrypt: bool) {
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
    for at in (0..=0x7F8).step_by(8) {
        k3.crypt_block(area, at, false);
    }
}

pub fn encrypt_secure_area(table: &[u8], gamecode: u32, area: &mut [u8]) {
    let k3 = init_key1(table, gamecode, 3, 8);
    for at in (0..=0x7F8).step_by(8) {
        k3.crypt_block(area, at, true);
    }
    let k2 = init_key1(table, gamecode, 2, 8);
    k2.crypt_block(area, 0, true);
}

pub fn has_secure_area(rom: &[u8]) -> bool {
    if rom.len() < 0x8000 {
        return false;
    }
    let off = rd32le(rom, 0x20);
    (0x4000u32..0x8000u32).contains(&off)
}

pub fn id_is(area: &[u8]) -> bool {
    area[..8] == SECURE_AREA_ID[..]
}

pub fn secure_area_form(rom: &[u8], table: &[u8]) -> SecureAreaForm {
    if !has_secure_area(rom) {
        return SecureAreaForm::None;
    }
    if id_is(&rom[0x4000..=0x4007]) {
        return SecureAreaForm::Decrypted;
    }
    if rd32le(rom, 0x4000) == SECURE_DESTROYED && rd32le(rom, 0x4004) == SECURE_DESTROYED {
        return SecureAreaForm::Destroyed;
    }
    if table.len() == KEY1_TABLE_SIZE {
        let mut first = rom[0x4000..=0x4007].to_vec();
        let k2 = init_key1(table, gamecode(rom), 2, 8);
        k2.crypt_block(&mut first, 0, false);
        let k3 = init_key1(table, gamecode(rom), 3, 8);
        k3.crypt_block(&mut first, 0, false);
        if id_is(&first) {
            return SecureAreaForm::Encrypted;
        }
    }
    SecureAreaForm::Unknown
}

pub fn card_secure_area(rom: &[u8], table: &[u8]) -> Vec<u8> {
    if table.len() != KEY1_TABLE_SIZE {
        return Vec::new();
    }
    let mut result = vec![0xFFu8; 0x4000];
    if let Some(tail) = rom.get(0x4000..) {
        let have = tail.len().min(0x4000);
        result[..have].copy_from_slice(&tail[..have]);
    }
    if matches!(secure_area_form(rom, table), SecureAreaForm::Decrypted | SecureAreaForm::Destroyed) {
        result[..8].copy_from_slice(SECURE_AREA_ID);
        encrypt_secure_area(table, gamecode(rom), &mut result);
    }
    result
}

pub fn boot_secure_area(rom: &[u8], table: &[u8], area: &mut [u8]) -> bool {
    match secure_area_form(rom, table) {
        SecureAreaForm::Encrypted => {
            decrypt_secure_area(table, gamecode(rom), area);
            wr32le(area, 0, SECURE_DESTROYED);
            wr32le(area, 4, SECURE_DESTROYED);
            true
        }
        SecureAreaForm::Decrypted => {
            wr32le(area, 0, SECURE_DESTROYED);
            wr32le(area, 4, SECURE_DESTROYED);
            true
        }
        SecureAreaForm::Destroyed => true,
        SecureAreaForm::None | SecureAreaForm::Unknown => false,
    }
}

// ---------------------------------------------------------------------------
// KEY2

/// Bits 0-38 of `v` in reverse order.
pub fn reverse39(v: u64) -> u64 {
    v.reverse_bits() >> 25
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

    pub fn skip(&mut self, n: usize) {
        for _ in 0..n {
            let _ = self.next();
        }
    }
}

pub fn card_seed0(mmmnnn: u32, seed_select: u8) -> u64 {
    (((mmmnnn & 0xFFFFFF) as u64) << 15) + 0x6000u64 + KEY2_SEED_BYTES[(seed_select & 7) as usize] as u64
}
