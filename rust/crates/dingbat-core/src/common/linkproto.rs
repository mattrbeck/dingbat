//! Port of `src/dingbat/common/linkproto.nim`: the network link's wire
//! protocol. Length-prefixed little-endian frames (`u32le payload_length`,
//! then the payload; the first payload byte is the message type). Field
//! layout is documented in docs/dev/multiplayer.md.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkProtoError {
    pub msg: String,
}

impl std::fmt::Display for LinkProtoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for LinkProtoError {}

fn link_proto_error(msg: String) -> LinkProtoError {
    LinkProtoError { msg }
}

nim_enum! {
    /// A payload's first byte.
    pub enum LinkMsgType {
        lmHello = 1,
        lmClock = 2,
        lmTransfer = 3,
        lmReply = 4,
        lmBye = 5,
    }
}
pub use LinkMsgType::*;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct LinkHello {
    pub version: u8,
    pub system: u8,   // 0 = GBA, 1 = GB
    pub unit: u8,     // 0 = listener (multi-mode unit 0), 1 = connector
    pub rom_crc: u32, // CRC-32 of the ROM file
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct LinkClock {
    pub clock: i64, // sender's emulated clock (cycles)
    pub mode: u8,   // sender's SIO mode
    pub flags: u8,  // bit0 SO level, bit1 blocked, bit2 paused
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct LinkTransfer {
    pub clock: i64,    // sender's emulated clock: the exchange's start
    pub duration: u32, // transfer length in cycles
    pub mode: u8,      // transfer mode
    pub data: u32,     // initiator's word
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct LinkReply {
    pub clock: i64, // sender's emulated clock when it responded
    pub cycle: i64, // echo of the TRANSFER's start clock
    pub mode: u8,   // transfer mode
    pub flags: u8,  // bit0 listening
    pub data: u32,  // responder's word
}

/// Decoded message: one branch per wire type, holding that type's fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkMsg {
    MsgHello(LinkHello),
    MsgClock(LinkClock),
    MsgTransfer(LinkTransfer),
    MsgReply(LinkReply),
    MsgBye(u8),
}
pub use LinkMsg::*;

impl Default for LinkMsg {
    fn default() -> Self {
        MsgHello(LinkHello::default())
    }
}

pub const LINKPROTO_VERSION: u8 = 1u8;
pub const LINK_SYSTEM_GBA: u8 = 0u8;
pub const LINK_SYSTEM_GB: u8 = 1u8;

// SIO mode encoding for CLOCK's mode and TRANSFER/REPLY's transfer kind
// (independent of any core's enum ordering)
pub const LINK_MODE_NORMAL8: u8 = 0u8;
pub const LINK_MODE_NORMAL32: u8 = 1u8;
pub const LINK_MODE_MULTI: u8 = 2u8;
pub const LINK_MODE_UART: u8 = 3u8;
pub const LINK_MODE_GPIO: u8 = 4u8;
pub const LINK_MODE_JOYBUS: u8 = 5u8;

// CLOCK `flags`
pub const LINK_CLOCK_SO: u8 = 0x01u8; // sender's SO output level (SIOCNT bit 3)
pub const LINK_CLOCK_BLOCKED: u8 = 0x02u8; // sender's emulated clock is stalled on us
pub const LINK_CLOCK_PAUSED: u8 = 0x04u8; // sender's user paused: a stall on it is not a lost peer

// REPLY `flags`
pub const LINK_REPLY_LISTENING: u8 = 0x01u8; // responder was in a compatible SIO mode

// BYE reason
pub const LINK_BYE_FINISHED: u8 = 0u8; // orderly end (e.g. test ROM completed)
pub const LINK_BYE_SHUTDOWN: u8 = 1u8; // session torn down
pub const LINK_BYE_MISMATCH: u8 = 2u8; // HELLO rejected (version/system/ROM mismatch)

// Largest legal payload; anything bigger is a corrupt or foreign stream.
const LINK_MAX_PAYLOAD: isize = 64;

// ---------------- little-endian primitives ----------------

fn put_u8(s: &mut Vec<u8>, v: u8) {
    s.push(v);
}

fn put_u32(s: &mut Vec<u8>, v: u32) {
    for i in 0..4 {
        s.push((v >> (8 * i)) as u8);
    }
}

fn put_u64(s: &mut Vec<u8>, v: u64) {
    for i in 0..8 {
        s.push((v >> (8 * i)) as u8);
    }
}

fn get_u8(s: &[u8], pos: isize) -> u8 {
    s[pos as usize]
}

fn get_u32(s: &[u8], pos: isize) -> u32 {
    let mut result = 0u32;
    for i in 0..4 {
        result = result | ((s[(pos + i) as usize] as u32) << (8 * i));
    }
    result
}

fn get_u64(s: &[u8], pos: isize) -> u64 {
    let mut result = 0u64;
    for i in 0..8 {
        result = result | ((s[(pos + i) as usize] as u64) << (8 * i));
    }
    result
}

fn frame(payload: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(payload.len() + 4);
    put_u32(&mut result, payload.len() as u32);
    result.extend_from_slice(payload);
    result
}

// ---------------- encoders ----------------

/// HELLO: first message in each direction. Both sides validate version,
/// system, unit (must differ), and ROM checksum before emulating.
pub fn encode_hello(system: u8, unit: u8, rom_crc: u32) -> Vec<u8> {
    let mut p = Vec::new();
    put_u8(&mut p, lmHello as u8);
    put_u8(&mut p, LINKPROTO_VERSION);
    put_u8(&mut p, system);
    put_u8(&mut p, unit);
    put_u8(&mut p, 0); // reserved
    put_u32(&mut p, rom_crc);
    frame(&p)
}

/// CLOCK: periodic beacon of the sender's emulated clock plus the SIO state
/// the peer needs for status bits. Sent at least once per frame and
/// immediately when blocked.
pub fn encode_clock(clock: i64, mode: u8, flags: u8) -> Vec<u8> {
    let mut p = Vec::new();
    put_u8(&mut p, lmClock as u8);
    put_u64(&mut p, clock as u64);
    put_u8(&mut p, mode);
    put_u8(&mut p, flags);
    frame(&p)
}

/// TRANSFER: the initiating (clock-driving) unit opens an exchange at
/// emulated cycle `clock`, completing `duration` cycles later. `data` is its
/// outgoing word (SIOMLT_SEND / SIODATA8 / SIODATA32).
pub fn encode_transfer(clock: i64, duration: u32, mode: u8, data: u32) -> Vec<u8> {
    let mut p = Vec::new();
    put_u8(&mut p, lmTransfer as u8);
    put_u64(&mut p, clock as u64);
    put_u32(&mut p, duration);
    put_u8(&mut p, mode);
    put_u8(&mut p, 0); // reserved
    put_u32(&mut p, data);
    frame(&p)
}

/// REPLY: the responding unit's word for the TRANSFER whose start clock was
/// `cycle`. `clock` is the responder's own clock when it responded.
pub fn encode_reply(clock: i64, cycle: i64, mode: u8, flags: u8, data: u32) -> Vec<u8> {
    let mut p = Vec::new();
    put_u8(&mut p, lmReply as u8);
    put_u64(&mut p, clock as u64);
    put_u64(&mut p, cycle as u64);
    put_u8(&mut p, mode);
    put_u8(&mut p, flags);
    put_u32(&mut p, data);
    frame(&p)
}

/// BYE: orderly notification.
pub fn encode_bye(reason: u8) -> Vec<u8> {
    let mut p = Vec::new();
    put_u8(&mut p, lmBye as u8);
    put_u8(&mut p, reason);
    frame(&p)
}

impl LinkMsg {
    pub fn kind(&self) -> LinkMsgType {
        match self {
            MsgHello(_) => lmHello,
            MsgClock(_) => lmClock,
            MsgTransfer(_) => lmTransfer,
            MsgReply(_) => lmReply,
            MsgBye(_) => lmBye,
        }
    }
}

// ---------------- decoder ----------------

/// Byte-stream accumulator: feed arbitrary chunks (TCP has no message
/// boundaries), pull complete messages out.
#[derive(Clone, Default)]
pub struct LinkDecoder {
    buf: Vec<u8>,
    pos: isize, // consumed prefix; compacted lazily
}

impl LinkDecoder {
    // PORT: Nim's two `feed` overloads (openArray[char], string) are one: both
    // are bytes here.
    pub fn feed(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    fn payload_len(&self, kind: LinkMsgType) -> isize {
        match kind {
            lmHello => 9,
            lmClock => 11,
            lmTransfer => 19,
            lmReply => 23,
            lmBye => 2,
        }
    }

    /// Decode the next complete message, if a full frame has arrived.
    /// `Err` on a malformed stream (Nim raises LinkProtoError).
    pub fn next(&mut self, msg: &mut LinkMsg) -> Result<bool, LinkProtoError> {
        let avail = self.buf.len() as isize - self.pos;
        if avail < 4 {
            return Ok(false);
        }
        let plen = get_u32(&self.buf, self.pos) as isize;
        if plen < 1 || plen > LINK_MAX_PAYLOAD {
            return Err(link_proto_error(format!("bad frame length {}", plen)));
        }
        if avail < 4 + plen {
            return Ok(false);
        }
        let p = self.pos + 4;
        let type_byte = get_u8(&self.buf, p);
        if type_byte < (lmHello as u8) || type_byte > (lmBye as u8) {
            return Err(link_proto_error(format!("unknown message type {}", type_byte)));
        }
        let kind = LinkMsgType::from_ord(type_byte as isize).unwrap();
        if plen != self.payload_len(kind) {
            return Err(link_proto_error(format!("bad payload length {} for message type {}", plen, type_byte)));
        }
        *msg = match kind {
            lmHello => MsgHello(LinkHello {
                version: get_u8(&self.buf, p + 1),
                system: get_u8(&self.buf, p + 2),
                unit: get_u8(&self.buf, p + 3),
                rom_crc: get_u32(&self.buf, p + 5),
            }),
            lmClock => MsgClock(LinkClock {
                clock: get_u64(&self.buf, p + 1) as i64,
                mode: get_u8(&self.buf, p + 9),
                flags: get_u8(&self.buf, p + 10),
            }),
            lmTransfer => MsgTransfer(LinkTransfer {
                clock: get_u64(&self.buf, p + 1) as i64,
                duration: get_u32(&self.buf, p + 9),
                mode: get_u8(&self.buf, p + 13),
                data: get_u32(&self.buf, p + 15),
            }),
            lmReply => MsgReply(LinkReply {
                clock: get_u64(&self.buf, p + 1) as i64,
                cycle: get_u64(&self.buf, p + 9) as i64,
                mode: get_u8(&self.buf, p + 17),
                flags: get_u8(&self.buf, p + 18),
                data: get_u32(&self.buf, p + 19),
            }),
            lmBye => MsgBye(get_u8(&self.buf, p + 1)),
        };
        self.pos += 4 + plen;
        // Compact once the consumed prefix dominates; keeps feed() amortized O(1).
        if self.pos > 4096 && self.pos * 2 > self.buf.len() as isize {
            self.buf = self.buf[self.pos as usize..].to_vec();
            self.pos = 0;
        }
        Ok(true)
    }
}

// ---------------- ROM checksum ----------------
//
// A WIRE VALUE compared in HELLO, so its definition is frozen: CRC-32 over the
// ROM file. Distinct from the save-state ROM identity. If this one ever
// moves, bump LINKPROTO_VERSION and accept both values for a transition.

const CRC32_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 { 0xEDB88320u32 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// Standard CRC-32 (IEEE 802.3, the zlib/PNG polynomial).
pub fn crc32(data: &[u8]) -> u32 {
    let mut result = 0xFFFFFFFFu32;
    for &c in data {
        result = CRC32_TABLE[((result ^ (c as u32)) & 0xFF) as usize] ^ (result >> 8);
    }
    result = !result;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_crc() {
        assert_eq!(crc32(b"123456789"), 0xCBF43926);
        let mut d = LinkDecoder::default();
        let mut bytes = encode_hello(LINK_SYSTEM_GB, 1, 0xDEADBEEF);
        bytes.extend(encode_clock(-5, 2, 3));
        bytes.extend(encode_transfer(7, 8, 9, 10));
        bytes.extend(encode_reply(11, 12, 13, 14, 15));
        bytes.extend(encode_bye(LINK_BYE_MISMATCH));
        let mut m = LinkMsg::default();
        d.feed(&bytes[..3]);
        assert_eq!(d.next(&mut m), Ok(false));
        d.feed(&bytes[3..]);
        let mut got = Vec::new();
        while d.next(&mut m).unwrap() {
            got.push(m);
        }
        assert_eq!(
            got,
            vec![
                MsgHello(LinkHello { version: 1, system: 1, unit: 1, rom_crc: 0xDEADBEEF }),
                MsgClock(LinkClock { clock: -5, mode: 2, flags: 3 }),
                MsgTransfer(LinkTransfer { clock: 7, duration: 8, mode: 9, data: 10 }),
                MsgReply(LinkReply { clock: 11, cycle: 12, mode: 13, flags: 14, data: 15 }),
                MsgBye(2),
            ]
        );
        assert_eq!(format!("{:?}", got[1].kind()), "lmClock");
        let mut bad = LinkDecoder::default();
        bad.feed(&[2, 0, 0, 0, 9, 0]);
        assert_eq!(bad.next(&mut m).unwrap_err().msg, "unknown message type 9");
    }
}
