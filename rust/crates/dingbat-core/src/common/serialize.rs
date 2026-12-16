//! The little-endian Writer/Reader pair, the field guards and the .state
//! container.
//!
//! A `StateError` carries the reject kind. Each machine keeps the latest
//! refusal of a load (`StateRefusal`) and copies it into the front ends'
//! record, `last_state_reject_kind` / `last_state_error`.

use std::cell::{Cell, RefCell};

use super::atomicfile::write_file_atomic;
use super::inflate_bound::zlib_inflate_capped;
use super::util::get_le32;
use super::zippy::{BEST_SPEED, compress, dfZlib};

ord_enum! {
    /// Ordinals cross into JS (web/index.js's SRK table): append only. Coarse
    /// enough for a front end to pick a sentence without parsing the message.
    /// Incompatible: a state this build cannot restore although it is for this
    /// game (a DS state from a build whose layout differs, or made with the
    /// other BIOS, a dump vs the HLE BIOS).
    pub enum StateRejectKind {
        None, NotAState, WrongCore, WrongRom, TooNew,
        Truncated, Corrupt, NoFile, Incompatible,
    }
}
ord_enum! {
    pub enum CoreKind { Gba = 0, Gb = 1, Nds = 2 }
}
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

pub const STATE_MAGIC: &[u8; 8] = b"DGBSTATE";

// STATE_VERSION describes the HEADER only; a payload change bumps that core's
// payload revision (header byte 13); the history and migrations are in
// docs/dev/savestate_compat.md. It moves only if this 32-byte header changes
// shape, which also stops older builds recognising the file.
pub const STATE_VERSION: u32 = 8;

pub const GBA_PAYLOAD_VERSION: u32 = 13;
pub const GB_PAYLOAD_VERSION: u32 = 12;
// The DS payload also carries a hash of its field layout, checked on load, so
// a layout change that forgets this bump is still refused rather than misread
// (docs/nds/savestate.md).
pub const NDS_PAYLOAD_VERSION: u32 = 1;

// magic(8) version(4) core(1) payload_version(1) flags(2) rom_checksum(4)
// rom_size(4) payload_len(4) payload_hash(4)
pub const STATE_HEADER_SIZE: isize = 32;
// Optional trailers follow the payload in flag-bit order, outside the hashed
// payload: a reader that does not know a flag ignores its trailer, and one is
// found by skipping those before it, so a shipped trailer is never removed or
// reshaped.
// Thumbnail trailer: thumb_w(2) thumb_h(2) len(4) BGR555 pixels.
pub const STATE_FLAG_THUMBNAIL: u16 = 0x0001;
// Whole-ROM trailer: len(4) = 8, fnv1a over the whole ROM file (4), its length
// (4); a later build may lengthen it. The GBA header's rom_checksum covers the
// first 1 MB only, so a hack that differs only past 1 MB is told apart by this
// trailer alone (docs/dev/savestate_compat.md, "ROM identity").
pub const STATE_FLAG_WHOLE_ROM: u16 = 0x0002;
pub const WHOLE_ROM_TRAILER_LEN: isize = 8;
// Not a trailer: everything after the header is one zlib stream.
pub const STATE_FLAG_DEFLATED: u16 = 0x8000;
// Speed over the last few percent: a GBA state deflates ~10x either way, and
// this runs on the main thread when the game is left.
const STATE_DEFLATE_LEVEL: isize = BEST_SPEED;

// The front ends' record of the last refusal: the machines write it, and the
// front ends also clear it and write their own.
thread_local! {
    static LAST_STATE_REJECT_KIND: Cell<StateRejectKind> = const { Cell::new(StateRejectKind::None) };
    static LAST_STATE_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Set beside `last_state_error` by a machine's refused load.
pub fn last_state_reject_kind() -> StateRejectKind {
    LAST_STATE_REJECT_KIND.with(|k| k.get())
}

pub fn set_last_state_reject_kind(kind: StateRejectKind) {
    LAST_STATE_REJECT_KIND.with(|k| k.set(kind));
}

/// Why the most recent state load was refused; assigned by the front ends.
pub fn last_state_error() -> String {
    LAST_STATE_ERROR.with_borrow(|s| s.clone())
}

pub fn set_last_state_error(msg: &str) {
    LAST_STATE_ERROR.with_borrow_mut(|s| {
        s.clear();
        s.push_str(msg);
    });
}

pub fn state_error(msg: &str) -> StateError {
    state_error_kind(msg, StateRejectKind::Corrupt)
}

pub fn state_error_kind(msg: &str, kind: StateRejectKind) -> StateError {
    StateError { msg: msg.to_string(), kind }
}

/// A refusal of no particular kind (`state_error`'s is Corrupt).
pub fn new_state_error(msg: &str) -> StateError {
    state_error_kind(msg, StateRejectKind::None)
}

/// A machine's latest state load: why it was refused, or kind None and no
/// message when it loaded.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct StateRefusal {
    pub kind: StateRejectKind,
    pub msg: String,
}

impl StateRefusal {
    /// A load starts: kind None (the message stays until the next refusal).
    pub fn start(&mut self) {
        self.kind = StateRejectKind::None;
        set_last_state_reject_kind(StateRejectKind::None);
    }

    /// The load is refused with `e`; the front ends' record says so too.
    pub fn refuse(&mut self, e: &StateError) {
        self.kind = e.kind;
        self.msg.clone_from(&e.msg);
        set_last_state_reject_kind(e.kind);
        set_last_state_error(&e.msg);
    }

    /// A message with no refusal kind (a save that failed).
    pub fn note(&mut self, msg: &str) {
        self.msg = msg.to_string();
        set_last_state_error(msg);
    }
}

// Field range guards. A shared state is a stranger's file: every field later
// used as an index, a length or an operand of unchecked arithmetic is checked
// at load, so a wild value is a refusal the loader restores from rather than a
// fault in the next frame.

pub fn check_range(v: isize, lo: isize, hi: isize, field: &str) -> Result<(), StateError> {
    if v < lo || v > hi {
        return Err(state_error(&format!("save state field '{field}' is out of range ({v} not in {lo}..{hi})")));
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
        return Err(state_error(&format!("save state field '{field}' has undefined bits set (0x{v:08X})")));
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
            return Err(state_error_kind("truncated state data", StateRejectKind::Truncated));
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
            return Err(state_error("state section marker mismatch (corrupt or incompatible state)"));
        }
        Ok(())
    }
}

pub fn fnv1a(data: &[u8]) -> u32 {
    fnv1a_more(0x811C_9DC5, data)
}

/// The 64-bit FNV-1a.
pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut result = 0xcbf2_9ce4_8422_2325u64;
    for &b in data {
        result = (result ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    result
}

/// Continue a hash: `fnv1a_more(fnv1a(a), b) == fnv1a(a & b)`.
pub fn fnv1a_more(h: u32, data: &[u8]) -> u32 {
    let mut result = h;
    for &b in data {
        result = (result ^ b as u32) * 0x0100_0193;
    }
    result
}

// ==================== State file header ====================

/// The revision this build writes for `core`.
pub fn current_payload_version(core: CoreKind) -> u32 {
    match core {
        CoreKind::Gba => GBA_PAYLOAD_VERSION,
        CoreKind::Gb => GB_PAYLOAD_VERSION,
        CoreKind::Nds => NDS_PAYLOAD_VERSION,
    }
}

/// Which payload revision a pre-v7 file holds, from the old global counter
/// (the table: docs/dev/savestate_compat.md, "Revisions and migrations").
/// Inside container 4 the GB serial section's 5th byte changed meaning at the
/// same width (previous_bit -> clock_history); it is 0 in any state not taken
/// mid-transfer, and both readings of 0 agree.
pub fn legacy_payload_version(core: CoreKind, container: u32) -> u32 {
    match core {
        CoreKind::Gba => {
            if container <= 1 {
                1
            } else if container == 2 {
                2
            } else if container <= 4 {
                3
            } else {
                4
            }
        }
        CoreKind::Gb => {
            if container <= 3 {
                1
            } else if container <= 5 {
                2
            } else {
                3
            }
        }
        CoreKind::Nds => 1, // no DS state predates container 8
    }
}

impl Writer {
    fn write_state_header(
        &mut self,
        core: CoreKind,
        rom_checksum: u32,
        rom_size: u32,
        payload: &[u8],
        flags: u16,
        hashed: bool,
    ) {
        self.buf.extend_from_slice(STATE_MAGIC);
        self.write_u32(STATE_VERSION);
        self.write_u8(core as u8);
        self.write_u8(current_payload_version(core) as u8);
        self.write_u16(flags);
        self.write_u32(rom_checksum);
        self.write_u32(rom_size);
        self.write_u32(payload.len() as u32);
        self.write_u32(if hashed { fnv1a(payload) } else { 0 });
        self.buf.extend_from_slice(payload);
    }
}

/// Full state-file image: header, payload, then the trailers: a thumbnail
/// (`(pixels, w, h)`: BGR555, w*h; left out if empty or degenerate) and,
/// when the core knows it, the whole-ROM identity.
pub fn make_state_bytes(
    core: CoreKind,
    rom_checksum: u32,
    rom_size: u32,
    payload: &[u8],
    thumbnail: (&[u8], u16, u16),
    whole_rom: WholeRom,
) -> Vec<u8> {
    make_state_image(core, rom_checksum, rom_size, payload, thumbnail, whole_rom, true)
}

/// make_state_bytes, the payload hash left 0 unless `hashed`: an image for
/// `seal_state` to finish on another thread (a DS payload's hash costs
/// milliseconds on a phone).
pub fn make_state_image(
    core: CoreKind,
    rom_checksum: u32,
    rom_size: u32,
    payload: &[u8],
    (thumbnail, thumb_w, thumb_h): (&[u8], u16, u16),
    whole_rom: WholeRom,
    hashed: bool,
) -> Vec<u8> {
    let has_thumb = thumbnail.len() as isize == thumb_w as isize * thumb_h as isize * 2 && thumb_w > 0 && thumb_h > 0;
    let mut flags = if has_thumb { STATE_FLAG_THUMBNAIL } else { 0u16 };
    if whole_rom.known {
        flags |= STATE_FLAG_WHOLE_ROM;
    }
    let mut w = Writer::default();
    w.write_state_header(core, rom_checksum, rom_size, payload, flags, hashed);
    if has_thumb {
        w.write_u16(thumb_w);
        w.write_u16(thumb_h);
        w.write_seq_u8(thumbnail); // u32 length prefix + raw BGR555 bytes
    }
    if whole_rom.known {
        w.write_u32(WHOLE_ROM_TRAILER_LEN as u32);
        w.write_u32(whole_rom.hash);
        w.write_u32(whole_rom.size);
    }
    w.buf
}

/// As above, without a thumbnail.
pub fn make_state_bytes_plain(
    core: CoreKind,
    rom_checksum: u32,
    rom_size: u32,
    payload: &[u8],
    whole_rom: WholeRom,
) -> Vec<u8> {
    make_state_bytes(core, rom_checksum, rom_size, payload, (&[], 0, 0), whole_rom)
}

fn create_parent_dir(path: &str) -> std::io::Result<()> {
    if let Some(parent) = std::path::Path::new(path).parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

pub fn write_state_file_plain(
    path: &str,
    core: CoreKind,
    rom_checksum: u32,
    rom_size: u32,
    payload: &[u8],
    whole_rom: WholeRom,
) -> std::io::Result<()> {
    create_parent_dir(path)?;
    write_file_atomic(
        path,
        &pack_state(&make_state_bytes_plain(core, rom_checksum, rom_size, payload, whole_rom)),
        true,
    )
}

pub fn write_state_file(
    path: &str,
    core: CoreKind,
    rom_checksum: u32,
    rom_size: u32,
    payload: &[u8],
    thumbnail: (&[u8], u16, u16),
    whole_rom: WholeRom,
) -> std::io::Result<()> {
    create_parent_dir(path)?;
    write_file_atomic(
        path,
        &pack_state(&make_state_bytes(core, rom_checksum, rom_size, payload, thumbnail, whole_rom)),
        true,
    )
}

/// Nearest-neighbour downscale of a BGR555 framebuffer to little-endian
/// BGR555 bytes, the thumbnail trailer's format.
pub fn downscale_bgr555(src: &[u16], src_w: isize, src_h: isize, dst_w: isize, dst_h: isize) -> Vec<u8> {
    // A negative size gives an empty result.
    let mut result = vec![0u8; (dst_w * dst_h * 2).max(0) as usize];
    if src_w <= 0 || src_h <= 0 || dst_w <= 0 || dst_h <= 0 {
        return result;
    }
    for y in 0..dst_h {
        let sy = y * src_h / dst_h;
        for x in 0..dst_w {
            let sx = x * src_w / dst_w;
            let px = src[(sy * src_w + sx) as usize];
            let o = ((y * dst_w + x) * 2) as usize;
            result[o] = (px & 0xFF) as u8;
            result[o + 1] = ((px >> 8) & 0xFF) as u8;
        }
    }
    result
}

/// A BGR555 framebuffer whole, as little-endian bytes.
pub fn bgr555_bytes(src: &[u16]) -> Vec<u8> {
    let mut result = vec![0u8; src.len() * 2];
    for (i, &px) in src.iter().enumerate() {
        result[i * 2] = (px & 0xFF) as u8;
        result[i * 2 + 1] = (px >> 8) as u8;
    }
    result
}

fn state_flags(data: &[u8]) -> u16 {
    data[14] as u16 | ((data[15] as u16) << 8)
}

#[inline]
fn has_magic(data: &[u8]) -> bool {
    &data[0..STATE_MAGIC.len()] == STATE_MAGIC
}

pub fn is_packed_state(data: &[u8]) -> bool {
    data.len() as isize >= STATE_HEADER_SIZE && has_magic(data) && (state_flags(data) & STATE_FLAG_DEFLATED) != 0
}

/// A state image as it is kept and sent: the header, flagged, then the rest
/// of the image deflated. Not an image (or already packed): returned as it is.
pub fn pack_state(image: &[u8]) -> Vec<u8> {
    if image.len() as isize <= STATE_HEADER_SIZE || !has_magic(image) || is_packed_state(image) {
        return image.to_vec();
    }
    pack_image(image, None)
}

/// An image made unhashed (`make_state_image`), hashed and packed: the bytes
/// `pack_state` gives for the same state made hashed. None for anything
/// that is not a plain image. Touches nothing but its input.
pub fn seal_state(image: &[u8]) -> Option<Vec<u8>> {
    let h = STATE_HEADER_SIZE as usize;
    if image.len() <= h || !has_magic(image) || is_packed_state(image) {
        return None;
    }
    let plen = get_le32(image, 24) as usize;
    if plen > image.len() - h {
        return None;
    }
    Some(pack_image(image, Some(fnv1a(&image[h..h + plen]))))
}

fn pack_image(image: &[u8], hash: Option<u32>) -> Vec<u8> {
    let h = STATE_HEADER_SIZE as usize;
    let mut result = image[0..h].to_vec();
    if let Some(hash) = hash {
        result[28..32].copy_from_slice(&hash.to_le_bytes());
    }
    for i in 0..4 {
        result[8 + i] = ((STATE_VERSION >> (8 * i)) & 0xFF) as u8;
    }
    let flags = state_flags(image) | STATE_FLAG_DEFLATED;
    result[14] = (flags & 0xFF) as u8;
    result[15] = (flags >> 8) as u8;
    result.extend_from_slice(&compress(&image[h..], STATE_DEFLATE_LEVEL, dfZlib).expect("zippy"));
    result
}

/// The most a packed state may inflate to: several times a DS image with an
/// Expansion Pak, the largest there is.
pub const STATE_PLAIN_MAX: isize = 128 * 1024 * 1024;
/// The same for a GB or GBA state, whose largest images (MBC6 flash, a GBA
/// with 128 KiB flash) are under 2 MiB.
pub const STATE_PLAIN_MAX_GB_GBA: isize = 16 * 1024 * 1024;

/// The inflate limit for a packed state whose header names `core`; one no
/// core reads gets the largest.
pub fn state_plain_max(core: u8) -> isize {
    match CoreKind::from_ord(core as isize) {
        Some(CoreKind::Gb) | Some(CoreKind::Gba) => STATE_PLAIN_MAX_GB_GBA,
        _ => STATE_PLAIN_MAX,
    }
}

/// The plain image of a packed state; anything else as it is. Err (StateRejectKind::Corrupt)
/// when the deflated body does not inflate.
pub fn unpack_state(data: &[u8]) -> Result<Vec<u8>, StateError> {
    if !is_packed_state(data) {
        return Ok(data.to_vec());
    }
    if data.len() as isize == STATE_HEADER_SIZE {
        return Err(state_error_kind("save state is truncated (nothing after its header)", StateRejectKind::Truncated));
    }
    let h = STATE_HEADER_SIZE as usize;
    // The header's payload_len is the inflated payload's.
    let mut payload_len: isize = 0;
    for i in 0..4 {
        payload_len |= (data[24 + i] as isize) << (8 * i);
    }
    let body = match zlib_inflate_capped(&data[h..], state_plain_max(data[12]), (payload_len & 0x7FFFFFFF) + 64 * 1024)
    {
        Ok(b) => b,
        Err(e) => {
            if e.too_big {
                return Err(state_error(
                    "save state is corrupt (its compressed body unpacks to more than a state can hold)",
                ));
            }
            return Err(state_error("save state is truncated or corrupt (its compressed body does not unpack)"));
        }
    };
    let mut result = Vec::with_capacity(h + body.len());
    result.extend_from_slice(&data[0..h]);
    let flags = state_flags(data) & !STATE_FLAG_DEFLATED;
    result[14] = (flags & 0xFF) as u8;
    result[15] = (flags >> 8) as u8;
    result.extend_from_slice(&body);
    Ok(result)
}

/// unpack_state for the readers that never fail: an unreadable body reads
/// as no image.
fn unpack_quietly(data: &[u8]) -> Vec<u8> {
    if !is_packed_state(data) {
        return data.to_vec();
    }
    unpack_state(data).unwrap_or_default()
}

ord_enum! {
    pub enum WholeRomTrailer {
        Absent,      // not flagged: an older build's state, or a GB one
        Present,     // flagged and read
        Unreadable,  // flagged, but the bytes are not there: the file is short
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct StateWholeRom {
    pub kind: WholeRomTrailer,
    pub rom: WholeRom,
}

/// The whole-ROM identity trailer of a state image. Never fails and leaves
/// last_state_reject_kind alone.
pub fn parse_state_whole_rom(raw: &[u8]) -> StateWholeRom {
    let data = unpack_quietly(raw);
    let mut result = StateWholeRom::default(); // kind Absent
    if (data.len() as isize) < STATE_HEADER_SIZE {
        return result;
    }
    let flags = state_flags(&data);
    if (flags & STATE_FLAG_WHOLE_ROM) == 0 {
        return result;
    }
    result.kind = WholeRomTrailer::Unreadable;
    // i64: every length here is a stranger's u32
    let size = data.len() as i64;
    let mut pos = STATE_HEADER_SIZE as i64 + get_le32(&data, 24) as i64; // payload_len
    if (flags & STATE_FLAG_THUMBNAIL) != 0 {
        if pos + 8 > size {
            return result;
        }
        pos += 8 + get_le32(&data, pos as usize + 4) as i64; // w, h, len
    }
    if pos + 4 > size {
        return result;
    }
    let n = get_le32(&data, pos as usize) as i64;
    if n < WHOLE_ROM_TRAILER_LEN as i64 || pos + 4 + n > size {
        return result;
    }
    result.rom =
        WholeRom { known: true, hash: get_le32(&data, pos as usize + 4), size: get_le32(&data, pos as usize + 8) };
    result.kind = WholeRomTrailer::Present;
    result
}

/// False only when this state carries a whole-ROM identity and it is not
/// this cart's.
fn names_whole_rom(data: &[u8], whole_rom: WholeRom) -> bool {
    if !whole_rom.known {
        return true;
    }
    let t = parse_state_whole_rom(data);
    t.kind != WholeRomTrailer::Present || (t.rom.hash == whole_rom.hash && t.rom.size == whole_rom.size)
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct StatePayload {
    pub payload: Vec<u8>,
    pub rev: u32,
}

/// Validates the header of a full state image and returns the payload and its
/// payload revision; Err on any mismatch. `legacy_checksums` are ROM
/// identities older builds wrote for this same cart. `whole_rom`, when known,
/// must match the state's whole-ROM trailer if it has one; one without is
/// judged by the header alone. A packed state is unpacked first. (Defaults:
/// origin "state data", no legacy checksums, `WholeRom::default()`.)
pub fn parse_state_payload(
    raw: &[u8],
    core: CoreKind,
    rom_checksum: u32,
    rom_size: u32,
    origin: &str,
    legacy_checksums: &[u32],
    whole_rom: WholeRom,
) -> Result<StatePayload, StateError> {
    let data = unpack_state(raw)?;
    if (data.len() as isize) < STATE_HEADER_SIZE || !has_magic(&data) {
        return Err(state_error_kind(&format!("not a dingbat save state: {origin}"), StateRejectKind::NotAState));
    }
    let mut r = Reader { buf: data, pos: STATE_MAGIC.len() as isize };
    let version = r.read_u32()?;
    if version > STATE_VERSION {
        // Only refuse the future: a newer build may have reshaped the header.
        return Err(state_error_kind(
            &format!(
                "save state was written by a newer version of dingbat (container {version}, this build reads up to {STATE_VERSION})"
            ),
            StateRejectKind::TooNew,
        ));
    }
    let file_core = r.read_u8()?;
    let file_rev = r.read_u8()?;
    let _ = r.read_u16()?; // flags (read by parse_state_thumbnail)
    if file_core != core as u8 {
        return Err(state_error_kind(
            "save state was created by a different core (GBA/GB/DS mismatch)",
            StateRejectKind::WrongCore,
        ));
    }
    // Byte 13 was the always-zero `slot` field before v7; 0 means "derive".
    let rev = if file_rev == 0 { legacy_payload_version(core, version) } else { file_rev as u32 };
    if rev > current_payload_version(core) {
        return Err(state_error_kind(
            &format!(
                "save state payload revision {rev} is newer than this build reads ({})",
                current_payload_version(core)
            ),
            StateRejectKind::TooNew,
        ));
    }
    let file_checksum = r.read_u32()?;
    let file_rom_size = r.read_u32()?;
    if file_rom_size != rom_size || (file_checksum != rom_checksum && !legacy_checksums.contains(&file_checksum)) {
        return Err(state_error_kind("save state belongs to a different ROM", StateRejectKind::WrongRom));
    }
    let payload_len = r.read_u32()? as isize;
    let payload_hash = r.read_u32()?;
    let data = std::mem::take(&mut r.buf);
    // `<`, not `!=`: an optional trailer (e.g. thumbnail) may follow the payload.
    if data.len() as isize - STATE_HEADER_SIZE < payload_len {
        return Err(state_error_kind("save state is truncated or corrupt", StateRejectKind::Truncated));
    }
    if whole_rom.known {
        let t = parse_state_whole_rom(&data);
        match t.kind {
            WholeRomTrailer::Absent => {}
            WholeRomTrailer::Unreadable => {
                return Err(state_error_kind(
                    "save state is truncated (its ROM identity is cut off)",
                    StateRejectKind::Truncated,
                ));
            }
            WholeRomTrailer::Present => {
                if t.rom.hash != whole_rom.hash || t.rom.size != whole_rom.size {
                    return Err(state_error_kind(
                        "save state belongs to a different ROM (its whole-ROM identity differs)",
                        StateRejectKind::WrongRom,
                    ));
                }
            }
        }
    }
    let h = STATE_HEADER_SIZE as usize;
    let result = StatePayload { payload: data[h..h + payload_len as usize].to_vec(), rev };
    if fnv1a(&result.payload) != payload_hash {
        return Err(state_error("save state payload hash mismatch (corrupt file)"));
    }
    Ok(result)
}

/// Whether a state image's header says it was made in this core for this
/// cart, the identity test parse_state_payload applies, and nothing else.
// A packed state whose body does not unpack, checked with a known
// `whole_rom`, is Truncated.
pub fn state_names_rom(
    raw: &[u8],
    core: CoreKind,
    rom_checksum: u32,
    rom_size: u32,
    legacy_checksums: &[u32],
    whole_rom: WholeRom,
) -> Result<bool, StateError> {
    if (raw.len() as isize) < STATE_HEADER_SIZE || !has_magic(raw) {
        return Ok(false);
    }
    // The header decides alone when a packed body does not unpack.
    let data = if is_packed_state(raw) && whole_rom.known { unpack_quietly(raw) } else { raw.to_vec() };
    let mut r = Reader { buf: data, pos: 12 }; // core byte
    if r.read_u8()? != core as u8 {
        return Ok(false);
    }
    r.pos = 16; // rom_checksum, rom_size
    let file_checksum = r.read_u32()?;
    let file_rom_size = r.read_u32()?;
    Ok(file_rom_size == rom_size
        && (file_checksum == rom_checksum || legacy_checksums.contains(&file_checksum))
        && names_whole_rom(&r.buf, whole_rom))
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct StateThumbnail {
    pub w: isize,
    pub h: isize,
    pub pixels: Vec<u8>,
}

/// The optional thumbnail trailer (BGR555), (0, 0, []) if absent. Never
/// fails, so a malformed trailer cannot break state loading.
pub fn parse_state_thumbnail(raw: &[u8]) -> StateThumbnail {
    let result = StateThumbnail::default();
    let data = unpack_quietly(raw);
    if (data.len() as isize) < STATE_HEADER_SIZE || !has_magic(&data) {
        return result;
    }
    if (state_flags(&data) & STATE_FLAG_THUMBNAIL) == 0 {
        return result;
    }
    let read = || -> Result<StateThumbnail, StateError> {
        let mut r = Reader { buf: data, pos: 24 }; // payload_len field
        let payload_len = r.read_u32()? as isize;
        r.pos = STATE_HEADER_SIZE + payload_len;
        let tw = r.read_u16()? as isize;
        let th = r.read_u16()? as isize;
        let pixels = r.read_seq_u8()?;
        if tw > 0 && th > 0 && pixels.len() as isize == tw * th * 2 {
            return Ok(StateThumbnail { w: tw, h: th, pixels });
        }
        Ok(StateThumbnail::default())
    };
    read().unwrap_or_default()
}

pub fn read_state_payload(
    path: &str,
    core: CoreKind,
    rom_checksum: u32,
    rom_size: u32,
    legacy_checksums: &[u32],
    whole_rom: WholeRom,
) -> Result<StatePayload, StateError> {
    if !std::path::Path::new(path).is_file() {
        // Its own kind, not StateRejectKind::Corrupt: "nothing saved here" and "damaged" are
        // opposite things to tell someone.
        return Err(state_error_kind(&format!("no save state found at {path}"), StateRejectKind::NoFile));
    }
    // A file that cannot be read is a StateError of kind None and leaves the
    // reject kind alone.
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(_) => return Err(StateError { msg: format!("cannot open: {path}"), kind: StateRejectKind::None }),
    };
    parse_state_payload(&bytes, core, rom_checksum, rom_size, path, legacy_checksums, whole_rom)
}

// ---- A GB or GBA machine's state images and files ----

/// What a state header names a cart by.
pub struct StateIdentity {
    pub rom_checksum: u32,
    pub rom_size: u32,
    pub whole_rom: WholeRom,
}

/// A GB or GBA machine's state plumbing over its own payload writer and
/// loader. The DS loads differently (nds/savestate.rs).
pub trait StateCore: Clone {
    const STATE_KIND: CoreKind;
    const THUMB_W: u16;
    const THUMB_H: u16;
    /// The revision `raw_state_payload` writes.
    const PAYLOAD_VERSION: u32;
    /// `in_process` pads the scheduler section to a fixed length (rewind
    /// ring, rollback snapshots); false for anything that can reach a file.
    fn raw_state_payload(&mut self, in_process: bool) -> Vec<u8>;
    /// `in_process` as for raw_state_payload.
    fn raw_apply_state(&mut self, payload: &[u8], rev: u32, in_process: bool) -> Result<(), StateError>;
    fn state_thumbnail(&mut self) -> Vec<u8>;
    fn state_identity(&self) -> StateIdentity;
    /// Identities older builds wrote for this cart, accepted on read only.
    fn legacy_rom_checksums(&self) -> Vec<u32> {
        Vec::new()
    }
    fn state_refusal(&mut self) -> &mut StateRefusal;
    /// The ROM bytes, left out of the copy a checked load backs up to.
    fn state_rom(&mut self) -> &mut Vec<u8>;

    /// Raw in-process payload (padded, no header); frame boundaries only.
    fn state_payload(&mut self) -> Vec<u8> {
        self.raw_state_payload(true)
    }

    /// Apply a state_payload. Err on corrupt input, no rollback: trusted
    /// callers only.
    fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        self.raw_apply_state(payload, Self::PAYLOAD_VERSION, true)
    }

    /// As above for an older revision (format tests exercise migrations).
    fn apply_state_payload_rev(&mut self, payload: &[u8], rev: u32) -> Result<(), StateError> {
        self.raw_apply_state(payload, rev, true)
    }

    /// The full state image (header, payload, trailers), its payload hash
    /// left 0 unless `hashed` (seal_state).
    fn state_image(&mut self, thumbnail: bool, hashed: bool) -> Vec<u8> {
        let payload = self.raw_state_payload(false);
        let id = self.state_identity();
        let thumb = if thumbnail { self.state_thumbnail() } else { Vec::new() };
        let (w, h) = if thumbnail { (Self::THUMB_W, Self::THUMB_H) } else { (0, 0) };
        make_state_image(Self::STATE_KIND, id.rom_checksum, id.rom_size, &payload, (&thumb, w, h), id.whole_rom, hashed)
    }

    /// Apply a validated payload, restoring the live machine if it fails midway.
    fn apply_checked(&mut self, payload: &[u8], rev: u32) -> bool {
        // A copy, not the machine's own state: putting that back would pass
        // the checks a load applies, which a long-running machine may not.
        let rom = std::mem::take(self.state_rom());
        let backup = Box::new(self.clone());
        *self.state_rom() = rom;
        match self.raw_apply_state(payload, rev, false) {
            Ok(()) => {
                self.state_refusal().start();
                true
            }
            Err(e) => {
                let rom = std::mem::take(self.state_rom());
                *self = *backup;
                *self.state_rom() = rom;
                self.refuse_state(&e);
                false
            }
        }
    }

    /// Header validation for a full state image against this cart, legacy
    /// identities included. (Default: origin = "state data".)
    fn parse_state_image(&self, data: &[u8], origin: &str) -> Result<StatePayload, StateError> {
        let id = self.state_identity();
        let legacy = self.legacy_rom_checksums();
        parse_state_payload(data, Self::STATE_KIND, id.rom_checksum, id.rom_size, origin, &legacy, id.whole_rom)
    }

    /// Whether a state image's header names this cart.
    // Result because state_names_rom can fail (see there).
    fn state_is_for(&self, data: &[u8]) -> Result<bool, StateError> {
        let id = self.state_identity();
        let legacy = self.legacy_rom_checksums();
        state_names_rom(data, Self::STATE_KIND, id.rom_checksum, id.rom_size, &legacy, id.whole_rom)
    }

    fn refuse_state(&mut self, e: &StateError) {
        self.state_refusal().refuse(e);
        echo!("Load state failed: {}", e.msg);
    }

    /// Validate and apply a full state image. Mirrors load_state's rollback.
    fn load_state_bytes(&mut self, data: &[u8]) -> bool {
        self.state_refusal().start();
        match self.parse_state_image(data, "state data") {
            Ok(image) => self.apply_checked(&image.payload, image.rev),
            Err(e) => {
                self.refuse_state(&e);
                false
            }
        }
    }

    /// Write the full state to path; frame boundaries only. False on failure.
    fn save_state(&mut self, path: &str, thumbnail: bool) -> bool {
        let id = self.state_identity();
        let payload = self.raw_state_payload(false);
        let res = if thumbnail {
            let thumb = self.state_thumbnail();
            let t = (&thumb[..], Self::THUMB_W, Self::THUMB_H);
            write_state_file(path, Self::STATE_KIND, id.rom_checksum, id.rom_size, &payload, t, id.whole_rom)
        } else {
            write_state_file_plain(path, Self::STATE_KIND, id.rom_checksum, id.rom_size, &payload, id.whole_rom)
        };
        match res {
            Ok(()) => true,
            Err(e) => {
                self.state_refusal().note(&e.to_string());
                echo!("Save state failed: {}", e);
                false
            }
        }
    }

    /// Restore state from path; frame boundaries only.
    fn load_state(&mut self, path: &str) -> bool {
        self.state_refusal().start();
        let id = self.state_identity();
        let legacy = self.legacy_rom_checksums();
        match read_state_payload(path, Self::STATE_KIND, id.rom_checksum, id.rom_size, &legacy, id.whole_rom) {
            Ok(image) => self.apply_checked(&image.payload, image.rev),
            Err(e) => {
                self.refuse_state(&e);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload() -> Vec<u8> {
        (0..5000u32).map(|i| (i % 7 + i / 300) as u8).collect()
    }

    const WR: WholeRom = WholeRom { known: true, hash: 0xA1B2C3D4, size: 0x0080_0000 };

    #[test]
    fn image_round_trip() {
        let p = payload();
        let thumb: Vec<u8> = (0..4 * 3 * 2).map(|i| i as u8).collect();
        let img = make_state_bytes(CoreKind::Gba, 0x1234_5678, 0x100, &p, (&thumb, 4, 3), WR);
        assert_eq!(&img[0..8], STATE_MAGIC);
        assert_eq!(state_flags(&img), STATE_FLAG_THUMBNAIL | STATE_FLAG_WHOLE_ROM);
        assert_eq!(img[13] as u32, GBA_PAYLOAD_VERSION);
        let packed = pack_state(&img);
        assert!(is_packed_state(&packed) && packed.len() < img.len());
        assert_eq!(pack_state(&packed), packed, "packing twice is packing once");
        assert_eq!(unpack_state(&packed).unwrap(), img);
        assert_eq!(unpack_state(&img).unwrap(), img, "a plain image passes through");
        for data in [&img, &packed] {
            let got = parse_state_payload(data, CoreKind::Gba, 0x1234_5678, 0x100, "t", &[], WR).unwrap();
            assert_eq!(got, StatePayload { payload: p.clone(), rev: GBA_PAYLOAD_VERSION });
            let t = parse_state_thumbnail(data);
            assert_eq!((t.w, t.h, &t.pixels), (4, 3, &thumb));
            assert_eq!(parse_state_whole_rom(data), StateWholeRom { kind: WholeRomTrailer::Present, rom: WR });
            assert_eq!(state_names_rom(data, CoreKind::Gba, 0x1234_5678, 0x100, &[], WR), Ok(true));
            assert_eq!(state_names_rom(data, CoreKind::Gb, 0x1234_5678, 0x100, &[], WR), Ok(false));
        }
        // legacy checksum accepted, other ROM refused
        assert!(parse_state_payload(&packed, CoreKind::Gba, 9, 0x100, "t", &[0x1234_5678], WR).is_ok());
        let e = parse_state_payload(&packed, CoreKind::Gba, 9, 0x100, "t", &[], WR).unwrap_err();
        assert_eq!(e.kind, StateRejectKind::WrongRom);
        let other = WholeRom { hash: 1, ..WR };
        let e = parse_state_payload(&packed, CoreKind::Gba, 0x1234_5678, 0x100, "t", &[], other).unwrap_err();
        assert_eq!(e.kind, StateRejectKind::WrongRom);
        // no thumbnail, no whole-ROM trailer
        let plain = make_state_bytes_plain(CoreKind::Gb, 7, 8, &p, WholeRom::default());
        assert_eq!(state_flags(&plain), 0);
        assert_eq!(parse_state_thumbnail(&plain), StateThumbnail::default());
        assert_eq!(parse_state_whole_rom(&plain).kind, WholeRomTrailer::Absent);
        assert_eq!(parse_state_payload(&plain, CoreKind::Gb, 7, 8, "t", &[], WR).unwrap().payload, p);
    }

    #[test]
    fn refusals() {
        let p = payload();
        let img = make_state_bytes_plain(CoreKind::Gb, 7, 8, &p, WholeRom::default());
        let packed = pack_state(&img);
        let wrong_core = parse_state_payload(&packed, CoreKind::Gba, 7, 8, "t", &[], WholeRom::default()).unwrap_err();
        assert_eq!(wrong_core.kind, StateRejectKind::WrongCore);
        // a plain image cut inside its payload
        let e =
            parse_state_payload(&img[..img.len() - 10], CoreKind::Gb, 7, 8, "t", &[], WholeRom::default()).unwrap_err();
        assert_eq!((e.kind, e.msg.as_str()), (StateRejectKind::Truncated, "save state is truncated or corrupt"));
        // a packed image cut short: the zlib body does not inflate
        let e = parse_state_payload(&packed[..packed.len() - 10], CoreKind::Gb, 7, 8, "t", &[], WholeRom::default())
            .unwrap_err();
        assert_eq!(
            (e.kind, e.msg.as_str()),
            (StateRejectKind::Corrupt, "save state is truncated or corrupt (its compressed body does not unpack)")
        );
        let e = unpack_state(&packed[..32]).unwrap_err();
        assert_eq!(e.kind, StateRejectKind::Truncated);
        let e = parse_state_payload(b"hello", CoreKind::Gb, 7, 8, "x.state", &[], WholeRom::default()).unwrap_err();
        assert_eq!((e.kind, e.msg.as_str()), (StateRejectKind::NotAState, "not a dingbat save state: x.state"));
        let mut newer = img.clone();
        newer[8] = 9;
        assert_eq!(
            parse_state_payload(&newer, CoreKind::Gb, 7, 8, "t", &[], WholeRom::default()).unwrap_err().kind,
            StateRejectKind::TooNew
        );
        let mut damaged = img.clone();
        damaged[40] ^= 1;
        assert_eq!(
            parse_state_payload(&damaged, CoreKind::Gb, 7, 8, "t", &[], WholeRom::default()).unwrap_err().kind,
            StateRejectKind::Corrupt
        );
        // a reader touches nothing but its input
        set_last_state_reject_kind(StateRejectKind::None);
        let wr_img = pack_state(&make_state_bytes_plain(CoreKind::Gba, 7, 8, &p, WR));
        assert_eq!(parse_state_whole_rom(&wr_img[..wr_img.len() - 4]).kind, WholeRomTrailer::Absent);
        assert!(parse_state_payload(b"hello", CoreKind::Gb, 7, 8, "x", &[], WR).is_err());
        assert_eq!(last_state_reject_kind(), StateRejectKind::None);
        // whole-ROM trailer cut off a plain image
        let wr_plain = make_state_bytes_plain(CoreKind::Gba, 7, 8, &p, WR);
        assert_eq!(parse_state_whole_rom(&wr_plain[..wr_plain.len() - 1]).kind, WholeRomTrailer::Unreadable);
        let e = parse_state_payload(&wr_plain[..wr_plain.len() - 1], CoreKind::Gba, 7, 8, "t", &[], WR).unwrap_err();
        assert_eq!(e.kind, StateRejectKind::Truncated);
        let e =
            read_state_payload("/nonexistent/dir/x.state", CoreKind::Gb, 7, 8, &[], WholeRom::default()).unwrap_err();
        assert_eq!(e.kind, StateRejectKind::NoFile);
    }

    #[test]
    fn inflate_limit_follows_the_core() {
        let bomb = |core: CoreKind, n: usize| {
            let mut img = make_state_bytes_plain(core, 7, 8, &payload(), WholeRom::default());
            img.truncate(STATE_HEADER_SIZE as usize);
            img[14] |= (STATE_FLAG_DEFLATED & 0xFF) as u8;
            img[15] |= (STATE_FLAG_DEFLATED >> 8) as u8;
            img.extend_from_slice(&compress(&vec![0u8; n], 9, dfZlib).unwrap());
            img
        };
        let big = STATE_PLAIN_MAX_GB_GBA as usize;
        for core in [CoreKind::Gb, CoreKind::Gba] {
            assert_eq!(unpack_state(&bomb(core, big - 64)).unwrap().len(), big - 32);
            assert!(unpack_state(&bomb(core, big + 1)).is_err());
        }
        assert!(unpack_state(&bomb(CoreKind::Nds, big + 1)).is_ok());
        assert_eq!(state_plain_max(CoreKind::Nds as u8), STATE_PLAIN_MAX);
        assert_eq!(state_plain_max(0xEE), STATE_PLAIN_MAX);
    }

    #[test]
    fn helpers() {
        assert_eq!(legacy_payload_version(CoreKind::Gba, 3), 3);
        assert_eq!(legacy_payload_version(CoreKind::Gb, 6), 3);
        assert_eq!(bgr555_bytes(&[0x7FFF, 0x0123]), vec![0xFF, 0x7F, 0x23, 0x01]);
        let src: Vec<u16> = (0..16).collect();
        assert_eq!(downscale_bgr555(&src, 4, 4, 2, 2), vec![0, 0, 2, 0, 8, 0, 10, 0]);
    }

    /// The packed fixtures under tests/states were written through zippy:
    /// packing them again gives the same body.
    #[test]
    fn reads_old_fixtures() {
        let dir = std::env::var("DINGBAT_STATE_FIXTURES")
            .unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/states").to_string());
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        let mut packed = 0;
        for e in entries {
            let path = e.unwrap().path();
            let data = std::fs::read(&path).unwrap();
            let img = unpack_state(&data).unwrap();
            let len = get_le32(&img, 24) as usize;
            assert_eq!(fnv1a(&img[32..32 + len]), get_le32(&img, 28), "{path:?}");
            if is_packed_state(&data) {
                packed += 1;
                let again = pack_state(&img);
                assert_eq!(again[32..], data[32..], "{path:?}");
                assert_eq!(unpack_state(&again).unwrap(), img);
            }
            let _ = parse_state_thumbnail(&data);
            let _ = parse_state_whole_rom(&data);
        }
        assert!(packed > 0);
    }
}
