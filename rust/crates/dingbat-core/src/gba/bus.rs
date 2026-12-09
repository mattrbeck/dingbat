use super::*;

// PORT: bus.nim 548-567 ("low-level pointer reads"), ported ahead of the rest
// of the file because every translator needs them: they replace every
// `cast[ptr uint16/uint32](addr buf[i])[]` in the core (little-endian, as the
// Nim casts are on every target dingbat builds for). The `_raw` forms took a
// `ptr UncheckedArray[byte]` (bus.fetch_ptr); here they take the slice that
// pointer pointed into (see `fetch_buf`). The bus translator ports the rest
// of bus.nim (1-547 and 568-1031) around them, leaving them in place.

#[inline(always)]
pub fn read_u16_ptr(buf: &[u8], offset: u32) -> u16 {
    let o = offset as usize;
    u16::from_le_bytes([buf[o], buf[o + 1]])
}

#[inline(always)]
pub fn read_u32_ptr(buf: &[u8], offset: u32) -> u32 {
    let o = offset as usize;
    u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]])
}

#[inline(always)]
pub fn read_u16_ptr_raw(p: &[u8], offset: u32) -> u16 {
    read_u16_ptr(p, offset)
}

#[inline(always)]
pub fn read_u32_ptr_raw(p: &[u8], offset: u32) -> u32 {
    read_u32_ptr(p, offset)
}

#[inline(always)]
pub fn write_u16_ptr(buf: &mut [u8], offset: u32, val: u16) {
    let o = offset as usize;
    buf[o..o + 2].copy_from_slice(&val.to_le_bytes());
}

#[inline(always)]
pub fn write_u32_ptr(buf: &mut [u8], offset: u32, val: u32) {
    let o = offset as usize;
    buf[o..o + 4].copy_from_slice(&val.to_le_bytes());
}
