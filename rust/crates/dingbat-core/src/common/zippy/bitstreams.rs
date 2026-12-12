//! Port of zippy/bitstreams.nim: the writer half (the reader is inflate's).

use super::ZippyError;
use super::internal::{read32, write64};

#[derive(Clone, Copy, Default)]
pub struct BitStreamWriter {
    pub pos: isize,
    pub bit_pos: isize,
}

impl BitStreamWriter {
    #[inline(always)]
    fn inc_pos(&mut self, bits: isize) {
        self.pos += (bits + self.bit_pos) >> 3;
        self.bit_pos = (bits + self.bit_pos) & 7;
    }

    #[inline(always)]
    pub fn add_bits(&mut self, dst: &mut Vec<u8>, value: u32, bit_len: isize) {
        debug_assert!((0..=32).contains(&bit_len));

        if self.pos + 8 > dst.len() as isize {
            // Make sure we have room to write64
            let n = (dst.len() as isize * 2).max(self.pos + 8);
            dst.resize(n as usize, 0);
        }

        let value = (value as u64) & ((1u64 << bit_len) - 1);
        let v = read32(dst, self.pos) as u64 | (value << self.bit_pos);
        write64(dst, self.pos, v);
        self.inc_pos(bit_len);
    }

    pub fn add_bytes(&mut self, dst: &mut Vec<u8>, src: &[u8], src_pos: isize, len: isize) -> Result<(), ZippyError> {
        if self.bit_pos != 0 {
            return Err(ZippyError::new("Must be at a byte boundary"));
        }

        if self.pos + len > dst.len() as isize {
            dst.resize((self.pos + len) as usize, 0);
        }

        let (p, s, n) = (self.pos as usize, src_pos as usize, len as usize);
        dst[p..p + n].copy_from_slice(&src[s..s + n]);
        self.inc_pos(len * 8);
        Ok(())
    }

    pub fn skip_remaining_bits_in_current_byte(&mut self) {
        if self.bit_pos > 0 {
            self.inc_pos(8 - self.bit_pos);
        }
    }
}
