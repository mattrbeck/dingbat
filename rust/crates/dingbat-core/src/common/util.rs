//! `bit`/`bits` over the integer types the cores use them with.

pub trait BitInt:
    Copy
    + PartialEq
    + core::ops::Shr<u32, Output = Self>
    + core::ops::Shl<u32, Output = Self>
    + core::ops::BitAnd<Output = Self>
    + core::ops::Sub<Output = Self>
{
    const ZERO: Self;
    const ONE: Self;
    const BITS: u32;
}
macro_rules! bitint {
    ($($t:ty),*) => { $(impl BitInt for $t {
        const ZERO: Self = 0; const ONE: Self = 1; const BITS: u32 = <$t>::BITS;
    })* };
}
bitint!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);

#[inline(always)]
pub fn bit<T: BitInt>(value: T, bit: isize) -> bool {
    ((value >> bit as u32) & T::ONE) != T::ZERO
}

#[inline(always)]
pub fn bits<T: BitInt>(value: T, lo: isize, len: isize) -> T {
    (value >> lo as u32) & ((T::ONE << len as u32) - T::ONE)
}

#[inline(always)]
pub fn bits_range<T: BitInt>(value: T, lo: isize, hi: isize) -> T {
    (value >> lo as u32) & ((T::ONE << (hi - lo + 1) as u32) - T::ONE)
}

// Little-endian words in byte buffers, off the per-access paths.

#[inline(always)]
pub fn get_le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(*b[i..].first_chunk::<4>().unwrap())
}

#[inline(always)]
pub fn put_le16(b: &mut [u8], i: usize, v: u16) {
    b[i..i + 2].copy_from_slice(&v.to_le_bytes());
}

#[inline(always)]
pub fn put_le32(b: &mut [u8], i: usize, v: u32) {
    b[i..i + 4].copy_from_slice(&v.to_le_bytes());
}

pub fn hex_str_u8(n: u8, prefix: bool) -> String {
    format!("{}{:02X}", if prefix { "0x" } else { "" }, n)
}
pub fn hex_str_u32(n: u32, prefix: bool) -> String {
    format!("{}{:08X}", if prefix { "0x" } else { "" }, n)
}
