//! FNV-1a hashes the programs print and compare.

use dingbat_core::common::serialize::fnv1a_more;

/// 64-bit FNV-1a.
pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut result = 0xCBF2_9CE4_8422_2325u64;
    for &c in data {
        result = (result ^ c as u64).wrapping_mul(0x100_0000_01B3);
    }
    result
}

/// 32-bit FNV-1a over a framebuffer's little-endian bytes.
pub fn fb_hash(fb: &[u16]) -> u32 {
    fb.iter().fold(0x811C_9DC5, |h, v| fnv1a_more(h, &v.to_le_bytes()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn known() {
        assert_eq!(super::fnv1a64(b""), 0xCBF29CE484222325);
        assert_eq!(super::fnv1a64(b"a"), 0xAF63DC4C8601EC8C);
        assert_eq!(super::fb_hash(&[0x6261]), dingbat_core::common::serialize::fnv1a(b"ab"));
    }
}
