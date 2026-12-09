//! Port of `src/dingbat/common/util.nim`.
//!
//! PORT: Nim's `bit`/`bits` templates are untyped; here they are small generic
//! functions over the integer types the cores use them with.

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

pub fn count_set_bits<T: BitInt>(n: T) -> isize {
    let mut result = 0;
    let mut x = n;
    while x != T::ZERO {
        result += 1;
        x = x & (x - T::ONE);
    }
    result
}

pub fn first_set_bit<T: BitInt>(n: T) -> isize {
    for i in 0..T::BITS as isize {
        if bit(n, i) {
            return i;
        }
    }
    T::BITS as isize
}

pub fn last_set_bit<T: BitInt>(n: T) -> isize {
    for i in (0..T::BITS as isize).rev() {
        if bit(n, i) {
            return i;
        }
    }
    T::BITS as isize
}

pub fn hex_str_u8(n: u8, prefix: bool) -> String {
    format!("{}{:02X}", if prefix { "0x" } else { "" }, n)
}
pub fn hex_str_u16(n: u16, prefix: bool) -> String {
    format!("{}{:04X}", if prefix { "0x" } else { "" }, n)
}
pub fn hex_str_u32(n: u32, prefix: bool) -> String {
    format!("{}{:08X}", if prefix { "0x" } else { "" }, n)
}
pub fn hex_str_u64(n: u64, prefix: bool) -> String {
    format!("{}{:016X}", if prefix { "0x" } else { "" }, n)
}
