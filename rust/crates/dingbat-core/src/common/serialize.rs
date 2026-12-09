//! Port of `src/dingbat/common/serialize.nim`: the little-endian Writer/Reader
//! pair and the field guards. (The .state container half is ported with the
//! save-state front end.)
//!
//! PORT: Nim raises `StateError` and records the reject kind in a global; here
//! the error value carries both.

nim_enum! {
    /// Ordinals cross into JS (web/index.js's SRK table): append only.
    pub enum StateRejectKind {
        srkNone, srkNotAState, srkWrongCore, srkWrongRom, srkTooNew,
        srkTruncated, srkCorrupt, srkNoFile, srkIncompatible,
    }
}
pub use StateRejectKind::*;

nim_enum! {
    pub enum CoreKind { ckGBA = 0, ckGB = 1, ckNDS = 2 }
}
pub use CoreKind::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateError {
    pub msg: String,
    pub kind: StateRejectKind,
}

impl core::fmt::Display for StateError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for StateError {}

pub fn state_error(msg: &str) -> StateError {
    state_error_kind(msg, srkCorrupt)
}

pub fn state_error_kind(msg: &str, kind: StateRejectKind) -> StateError {
    StateError { msg: msg.to_string(), kind }
}

pub fn check_range(v: isize, lo: isize, hi: isize, field: &str) -> Result<(), StateError> {
    if v < lo || v > hi {
        return Err(state_error(&format!(
            "save state field '{field}' is out of range ({v} not in {lo}..{hi})"
        )));
    }
    Ok(())
}

pub fn check_one_of(v: isize, allowed: &[isize], field: &str) -> Result<(), StateError> {
    for &a in allowed {
        if v == a {
            return Ok(());
        }
    }
    Err(state_error(&format!("save state field '{field}' has an impossible value ({v})")))
}

pub fn check_no_undefined_bits(v: u32, width: isize, field: &str) -> Result<(), StateError> {
    if width < 32 && (v >> width) != 0 {
        return Err(state_error(&format!(
            "save state field '{field}' has undefined bits set (0x{v:08X})"
        )));
    }
    Ok(())
}

#[derive(Clone, Default, Debug)]
pub struct Writer {
    pub buf: Vec<u8>,
}

#[derive(Clone, Default, Debug)]
pub struct Reader {
    pub buf: Vec<u8>,
    pub pos: isize,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct WholeRom {
    pub known: bool,
    pub hash: u32,
    pub size: u32,
}

impl Writer {
    #[inline]
    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    #[inline]
    pub fn write_bool(&mut self, v: bool) {
        self.write_u8(if v { 1 } else { 0 });
    }
    #[inline]
    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    #[inline]
    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    #[inline]
    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    #[inline]
    pub fn write_i8(&mut self, v: i8) {
        self.write_u8(v as u8);
    }
    #[inline]
    pub fn write_i16(&mut self, v: i16) {
        self.write_u16(v as u16);
    }
    #[inline]
    pub fn write_i32(&mut self, v: i32) {
        self.write_u32(v as u32);
    }
    #[inline]
    pub fn write_int(&mut self, v: isize) {
        self.write_u64(v as i64 as u64);
    }
    /// Raw bytes, no length prefix (fixed-size buffers)
    pub fn write_bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }
    /// Length-prefixed bytes (variable-size buffers)
    pub fn write_seq_u8(&mut self, data: &[u8]) {
        self.write_u32(data.len() as u32);
        self.write_bytes(data);
    }
    /// Length-prefixed little-endian halfwords.
    pub fn write_seq_u16(&mut self, data: &[u16]) {
        self.write_u32(data.len() as u32);
        self.buf.reserve(2 * data.len());
        for &v in data {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }
    }
    #[inline]
    pub fn write_tag(&mut self, tag: u8) {
        self.write_u8(tag);
    }
}

impl Reader {
    pub fn new(buf: Vec<u8>) -> Reader {
        Reader { buf, pos: 0 }
    }
    #[inline]
    fn remaining(&self) -> isize {
        self.buf.len() as isize - self.pos
    }
    #[inline]
    fn need(&self, n: isize) -> Result<(), StateError> {
        if self.remaining() < n {
            return Err(state_error_kind("truncated state data", srkTruncated));
        }
        Ok(())
    }
    #[inline]
    fn take<const N: usize>(&mut self) -> Result<[u8; N], StateError> {
        self.need(N as isize)?;
        let p = self.pos as usize;
        let mut b = [0u8; N];
        b.copy_from_slice(&self.buf[p..p + N]);
        self.pos += N as isize;
        Ok(b)
    }
    pub fn read_u8(&mut self) -> Result<u8, StateError> {
        Ok(self.take::<1>()?[0])
    }
    pub fn read_bool(&mut self) -> Result<bool, StateError> {
        Ok(self.read_u8()? != 0)
    }
    pub fn read_u16(&mut self) -> Result<u16, StateError> {
        Ok(u16::from_le_bytes(self.take()?))
    }
    pub fn read_u32(&mut self) -> Result<u32, StateError> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    pub fn read_u64(&mut self) -> Result<u64, StateError> {
        Ok(u64::from_le_bytes(self.take()?))
    }
    pub fn read_i8(&mut self) -> Result<i8, StateError> {
        Ok(self.read_u8()? as i8)
    }
    pub fn read_i16(&mut self) -> Result<i16, StateError> {
        Ok(self.read_u16()? as i16)
    }
    pub fn read_i32(&mut self) -> Result<i32, StateError> {
        Ok(self.read_u32()? as i32)
    }
    pub fn read_int(&mut self) -> Result<isize, StateError> {
        Ok(self.read_u64()? as i64 as isize)
    }
    /// Fills dest exactly (fixed-size buffers)
    pub fn read_bytes(&mut self, dest: &mut [u8]) -> Result<(), StateError> {
        if !dest.is_empty() {
            self.need(dest.len() as isize)?;
            let p = self.pos as usize;
            dest.copy_from_slice(&self.buf[p..p + dest.len()]);
            self.pos += dest.len() as isize;
        }
        Ok(())
    }
    pub fn read_seq_u8(&mut self) -> Result<Vec<u8>, StateError> {
        let n = self.read_u32()? as isize;
        self.need(n)?;
        let mut result = vec![0u8; n as usize];
        self.read_bytes(&mut result)?;
        Ok(result)
    }
    /// The length of a write_seq_u8, its bytes known to follow.
    pub fn read_seq_u8_len(&mut self) -> Result<isize, StateError> {
        let result = self.read_u32()? as isize;
        self.need(result)?;
        Ok(result)
    }
    pub fn read_seq_u16_into(&mut self, dest: &mut [u16]) -> Result<(), StateError> {
        let n = self.read_u32()? as isize;
        if n != dest.len() as isize {
            return Err(state_error("state buffer size mismatch"));
        }
        self.need(2 * n)?;
        let p = self.pos as usize;
        for (i, d) in dest.iter_mut().enumerate() {
            *d = u16::from_le_bytes([self.buf[p + 2 * i], self.buf[p + 2 * i + 1]]);
        }
        self.pos += 2 * n;
        Ok(())
    }
    /// Next section marker without consuming it, 0 at end of payload.
    pub fn peek_tag(&self) -> u8 {
        if self.remaining() < 1 { 0 } else { self.buf[self.pos as usize] }
    }
    pub fn expect_tag(&mut self, tag: u8) -> Result<(), StateError> {
        let got = self.read_u8()?;
        if got != tag {
            return Err(state_error(
                "state section marker mismatch (corrupt or incompatible state)",
            ));
        }
        Ok(())
    }
}

pub fn fnv1a(data: &[u8]) -> u32 {
    fnv1a_more(0x811C_9DC5, data)
}

/// Continue a hash: `fnv1a_more(fnv1a(a), b) == fnv1a(a & b)`.
pub fn fnv1a_more(h: u32, data: &[u8]) -> u32 {
    let mut result = h;
    for &b in data {
        result = (result ^ b as u32) * 0x0100_0193;
    }
    result
}
