//! RFC 6455 framing, the server's half: client frames in, server frames out.
//!
//! The decoder is lenient where the server always was: masking is optional,
//! RSV bits are ignored, and a control frame may be as large as a message.
//! It holds at most one frame's header and what has arrived of the payload
//! being received, in a buffer never larger than the frame declared.

/// SDP + ICE are a few KB; a larger message (all its fragments) is abuse.
pub const MAX_MESSAGE: usize = 64 * 1024;

pub const CONTINUATION: u8 = 0x0;
pub const TEXT: u8 = 0x1;
pub const BINARY: u8 = 0x2;
pub const CLOSE: u8 = 0x8;
pub const PING: u8 = 0x9;
pub const PONG: u8 = 0xA;

#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    pub fin: bool,
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// A frame, or the message it belongs to, is over `MAX_MESSAGE`.
#[derive(Debug, PartialEq, Eq)]
pub struct TooBig;

struct Partial {
    fin: bool,
    opcode: u8,
    mask: Option<[u8; 4]>,
    len: usize,
    payload: Vec<u8>,
}

#[derive(Default)]
pub struct Decoder {
    head: [u8; 14],
    head_len: usize,
    partial: Option<Partial>,
    /// Bytes so far of the data message the next continuation adds to.
    message_len: usize,
}

pub fn is_data(opcode: u8) -> bool {
    matches!(opcode, CONTINUATION | TEXT | BINARY)
}

impl Decoder {
    /// Consumes bytes from `input` until a frame is complete (returned) or
    /// `input` is empty (`None`; what was read is kept for the next call).
    pub fn read_frame(&mut self, input: &mut &[u8]) -> Result<Option<Frame>, TooBig> {
        if self.partial.is_none() {
            match self.read_head(input)? {
                Some(p) => self.partial = Some(p),
                None => return Ok(None),
            }
        }
        let p = self.partial.as_mut().expect("set above");
        let take = (p.len - p.payload.len()).min(input.len());
        let at = p.payload.len();
        if at + take > p.payload.capacity() {
            // Grows with what arrives, never past the declared size: a
            // header alone costs nothing.
            let to = (p.payload.capacity() * 2).max(at + take).min(p.len);
            p.payload.reserve_exact(to - at);
        }
        p.payload.extend_from_slice(&input[..take]);
        if let Some(mask) = p.mask {
            for (i, b) in p.payload[at..].iter_mut().enumerate() {
                *b ^= mask[(at + i) & 3];
            }
        }
        *input = &input[take..];
        if p.payload.len() < p.len {
            return Ok(None);
        }
        let p = self.partial.take().expect("set above");
        if is_data(p.opcode) && p.fin {
            self.message_len = 0;
        }
        Ok(Some(Frame { fin: p.fin, opcode: p.opcode, payload: p.payload }))
    }

    fn read_head(&mut self, input: &mut &[u8]) -> Result<Option<Partial>, TooBig> {
        loop {
            // Refused as soon as the length is in, before any mask bytes.
            if let Some((len, _)) = self.declared_len() {
                self.check(len)?;
            }
            if self.head_len == self.head_size() {
                break;
            }
            let Some((&b, rest)) = input.split_first() else { return Ok(None) };
            self.head[self.head_len] = b;
            self.head_len += 1;
            *input = rest;
        }
        let h = self.head;
        let (fin, opcode, masked) = (h[0] & 0x80 != 0, h[0] & 0x0f, h[1] & 0x80 != 0);
        let (len, off) = self.declared_len().expect("whole header");
        let mask = masked.then(|| [h[off], h[off + 1], h[off + 2], h[off + 3]]);
        self.head_len = 0;
        let len = len as usize;
        if is_data(opcode) {
            self.message_len = self.message_len_with(opcode, len);
        }
        Ok(Some(Partial { fin, opcode, mask, len, payload: Vec::new() }))
    }

    /// The payload length and where the length field ends, once both are in.
    fn declared_len(&self) -> Option<(u64, usize)> {
        if self.head_len < 2 {
            return None;
        }
        let h = &self.head;
        let (len, off) = match h[1] & 0x7f {
            126 if self.head_len >= 4 => (u16::from_be_bytes([h[2], h[3]]) as u64, 4),
            127 if self.head_len >= 10 => (u64::from_be_bytes(h[2..10].try_into().expect("8 bytes")), 10),
            126 | 127 => return None,
            n => (n as u64, 2),
        };
        Some((len, off))
    }

    /// The message's size with this frame: a new text or binary frame starts
    /// it afresh, a continuation adds to it.
    fn message_len_with(&self, opcode: u8, len: usize) -> usize {
        if opcode == CONTINUATION { self.message_len + len } else { len }
    }

    fn check(&self, len: u64) -> Result<(), TooBig> {
        let opcode = self.head[0] & 0x0f;
        if len > MAX_MESSAGE as u64 || (is_data(opcode) && self.message_len_with(opcode, len as usize) > MAX_MESSAGE) {
            return Err(TooBig);
        }
        Ok(())
    }

    /// The header's full size, as far as the bytes so far tell.
    fn head_size(&self) -> usize {
        if self.head_len < 2 {
            return 2;
        }
        let ext = match self.head[1] & 0x7f {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        2 + ext + if self.head[1] & 0x80 != 0 { 4 } else { 0 }
    }
}

/// The header of an unmasked, final server frame carrying `len` bytes.
pub fn header(opcode: u8, len: usize) -> ([u8; 10], usize) {
    let mut h = [0u8; 10];
    h[0] = 0x80 | opcode;
    if len < 126 {
        h[1] = len as u8;
        (h, 2)
    } else if len < 65536 {
        h[1] = 126;
        h[2..4].copy_from_slice(&(len as u16).to_be_bytes());
        (h, 4)
    } else {
        h[1] = 127;
        h[2..10].copy_from_slice(&(len as u64).to_be_bytes());
        (h, 10)
    }
}

/// Sec-WebSocket-Accept for a Sec-WebSocket-Key.
pub fn accept_key(key: &[u8]) -> String {
    const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut h = sha1_smol::Sha1::new();
    h.update(key);
    h.update(GUID);
    base64(&h.digest().bytes())
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for ch in data.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if ch.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if ch.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client frame: masked with `mask` unless None, the length in the
    /// smallest form unless `form` says 126 or 127.
    fn client(fin: bool, opcode: u8, payload: &[u8], mask: Option<[u8; 4]>, form: Option<u8>) -> Vec<u8> {
        let n = payload.len();
        let form = form.unwrap_or(if n < 126 { 0 } else if n < 65536 { 126 } else { 127 });
        let mut out = vec![(fin as u8) << 7 | opcode];
        let m = if mask.is_some() { 0x80 } else { 0 };
        match form {
            0 => out.push(m | n as u8),
            126 => {
                out.push(m | 126);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            }
            _ => {
                out.push(m | 127);
                out.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        if let Some(k) = mask {
            out.extend_from_slice(&k);
            out.extend(payload.iter().enumerate().map(|(i, b)| b ^ k[i & 3]));
        } else {
            out.extend_from_slice(payload);
        }
        out
    }

    fn all(d: &mut Decoder, mut input: &[u8]) -> Result<Vec<Frame>, TooBig> {
        let mut out = Vec::new();
        while let Some(f) = d.read_frame(&mut input)? {
            out.push(f);
        }
        assert!(input.is_empty());
        Ok(out)
    }

    const K: Option<[u8; 4]> = Some([0x37, 0xfa, 0x21, 0x3d]);

    #[test]
    fn masked_text() {
        let mut d = Decoder::default();
        let f = all(&mut d, &client(true, TEXT, b"Hello", K, None)).unwrap();
        assert_eq!(f, vec![Frame { fin: true, opcode: TEXT, payload: b"Hello".to_vec() }]);
    }

    #[test]
    fn rfc_example_bytes() {
        // RFC 6455 5.7: a masked "Hello".
        let wire = [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58];
        let f = all(&mut Decoder::default(), &wire).unwrap();
        assert_eq!(f[0].payload, b"Hello");
    }

    #[test]
    fn unmasked_and_every_length_form() {
        for n in [0usize, 1, 125, 126, 127, 65535, 65536] {
            for form in [None, Some(126), Some(127)] {
                if form == Some(126) && n > 65535 {
                    continue;
                }
                let p: Vec<u8> = (0..n).map(|i| i as u8).collect();
                for mask in [None, K] {
                    let f = all(&mut Decoder::default(), &client(true, BINARY, &p, mask, form)).unwrap();
                    assert_eq!(f.len(), 1, "n={n} form={form:?}");
                    assert_eq!(f[0].payload, p);
                }
            }
        }
    }

    #[test]
    fn one_byte_at_a_time() {
        let mut wire = client(true, TEXT, b"{\"t\":\"rendezvous\"}", K, None);
        wire.extend(client(true, PING, b"", None, None));
        wire.extend(client(true, TEXT, &[b'x'; 300], K, Some(127)));
        let mut d = Decoder::default();
        let mut got = Vec::new();
        for b in &wire {
            let mut one = std::slice::from_ref(b);
            if let Some(f) = d.read_frame(&mut one).unwrap() {
                got.push(f);
            }
            assert!(one.is_empty());
        }
        assert_eq!(got.len(), 3);
        assert_eq!(got[1].opcode, PING);
        assert_eq!(got[2].payload, vec![b'x'; 300]);
    }

    #[test]
    fn limits() {
        let big = vec![0u8; MAX_MESSAGE];
        assert!(all(&mut Decoder::default(), &client(true, TEXT, &big, K, None)).is_ok());
        let over = vec![0u8; MAX_MESSAGE + 1];
        assert_eq!(all(&mut Decoder::default(), &client(true, TEXT, &over, K, None)), Err(TooBig));
        // A ping is held to the message limit too.
        assert_eq!(all(&mut Decoder::default(), &client(true, PING, &over, K, None)), Err(TooBig));
        // The 64-bit length is refused before any payload arrives.
        let mut d = Decoder::default();
        let mut head: &[u8] = &[0x81, 0x7f, 0, 0, 0, 0, 0, 1, 0, 1];
        assert_eq!(d.read_frame(&mut head), Err(TooBig));
        // Masked: refused before the mask bytes come.
        let mut head: &[u8] = &[0x81, 0xff, 0x80, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(Decoder::default().read_frame(&mut head), Err(TooBig));
    }

    #[test]
    fn fragments_count_together() {
        let half = vec![b'a'; MAX_MESSAGE / 2];
        let mut d = Decoder::default();
        let mut wire = client(false, TEXT, &half, K, None);
        wire.extend(client(true, CONTINUATION, &half, K, None));
        assert_eq!(all(&mut d, &wire).unwrap().len(), 2);
        // The message ended, so the next one starts from zero.
        let mut wire = client(false, TEXT, &half, K, None);
        wire.extend(client(false, CONTINUATION, &half, K, None));
        assert_eq!(all(&mut d, &wire).unwrap().len(), 2);
        // One more byte of the same message is too many, refused at its header.
        let mut head: &[u8] = &client(true, CONTINUATION, b"z", None, None)[..2];
        assert_eq!(d.read_frame(&mut head), Err(TooBig));
    }

    #[test]
    fn a_new_message_resets_the_count() {
        let mut d = Decoder::default();
        let mut wire = client(false, TEXT, &vec![b'a'; MAX_MESSAGE], K, None);
        // Control frames between fragments do not count.
        wire.extend(client(true, PING, b"p", K, None));
        // A new text frame replaces the unfinished message.
        wire.extend(client(true, TEXT, &vec![b'b'; MAX_MESSAGE], K, None));
        assert_eq!(all(&mut d, &wire).unwrap().len(), 3);
    }

    #[test]
    fn header_forms() {
        assert_eq!(header(TEXT, 5), ([0x81, 5, 0, 0, 0, 0, 0, 0, 0, 0], 2));
        assert_eq!(&header(PONG, 126).0[..4], &[0x8a, 126, 0, 126]);
        assert_eq!(header(TEXT, 65535).1, 4);
        assert_eq!(&header(TEXT, 65536).0[..], &[0x81, 127, 0, 0, 0, 0, 0, 1, 0, 0]);
    }

    #[test]
    fn accept_key_rfc_example() {
        assert_eq!(accept_key(b"dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    /// xorshift: random bytes, the same on every run.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn random_bytes_never_panic_and_stay_bounded() {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..20_000 {
            let n = (r.next() % 300) as usize;
            let bytes: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
            let mut d = Decoder::default();
            let mut input = &bytes[..];
            loop {
                match d.read_frame(&mut input) {
                    Ok(Some(f)) => assert!(f.payload.len() <= MAX_MESSAGE),
                    Ok(None) => {
                        assert!(input.is_empty());
                        break;
                    }
                    Err(TooBig) => break,
                }
                // What a partial frame holds never exceeds its declared size.
                if let Some(p) = &d.partial {
                    assert!(p.payload.capacity() <= p.len && p.payload.len() <= p.len);
                }
            }
        }
    }

    #[test]
    fn random_frames_round_trip_in_random_pieces() {
        let mut r = Rng(12345);
        for _ in 0..300 {
            let mut wire = Vec::new();
            let mut want = Vec::new();
            for _ in 0..(r.next() % 6 + 1) {
                let n = match r.next() % 4 {
                    0 => (r.next() % 126) as usize,
                    1 => 126 + (r.next() % 2000) as usize,
                    _ => (r.next() % 40) as usize,
                };
                let p: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
                let op = [TEXT, BINARY, PING, PONG, CLOSE][(r.next() % 5) as usize];
                let mask = if r.next() % 2 == 0 { None } else { Some((r.next() as u32).to_be_bytes()) };
                let form = [None, Some(126), Some(127)][(r.next() % 3) as usize].filter(|&f| f == 127 || n < 65536);
                wire.extend(client(true, op, &p, mask, form));
                want.push(Frame { fin: true, opcode: op, payload: p });
            }
            let mut d = Decoder::default();
            let mut got = Vec::new();
            let mut rest = &wire[..];
            while !rest.is_empty() {
                let k = ((r.next() % 64) as usize + 1).min(rest.len());
                let mut piece = &rest[..k];
                while let Some(f) = d.read_frame(&mut piece).unwrap() {
                    got.push(f);
                }
                rest = &rest[k..];
            }
            assert_eq!(got, want);
        }
    }
}
