//! LZ4 block format, compressor and decompressor. Port of
//! `src/dingbat/common/lz4.nim`.
//!
//! The LZ4 spec's block format (lz4.org): no frame header, no checksum. A
//! sequence is token = (literal_len << 4) | match_len_code, each 15 meaning
//! "add the following bytes until one is < 255"; the literals; a 2-byte LE
//! match offset; match-length extension bytes (stored length = real - 4). The
//! final sequence is literals only; the last 5 bytes of a block are always
//! literals, and the last match starts at least 12 bytes before the end.
//! Written for the rewind ring's XOR deltas: mostly zeros with the changed
//! bytes clustered, which LZ4 emits as long matches.

use std::cell::RefCell;

const MIN_MATCH_LEN: usize = 4;
const END_LITERALS: usize = 5;
const LAST_MATCH_GUARD: usize = 12;
const HASH_LOG: u32 = 14; // 16 K entries, 64 KB of table, L2-resident
const HASH_SIZE: usize = 1 << HASH_LOG;
const MAX_DISTANCE: usize = 65535;

/// Worst case: incompressible input costs 1 token per 255 literals.
pub fn lz4_compress_bound(n: usize) -> usize {
    n + (n / 255) + 16
}

#[inline]
fn read_u32(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

#[inline]
fn read_u64(p: &[u8], i: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&p[i..i + 8]);
    u64::from_le_bytes(b)
}

/// One murmur3 finaliser step over the 4-byte window, top HASH_LOG bits. Any
/// mix works: the table only proposes candidates, verified byte for byte.
#[inline]
fn hash_pos(v: u32) -> usize {
    let mut h = v ^ (v >> 16);
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    (h >> (32 - HASH_LOG)) as usize
}

thread_local! {
    // Reused across calls and deliberately not cleared: a stale position is
    // rejected by the position and distance tests, and a 64 KB memset per
    // call was a third of the encode time on the rewind ring's small inputs.
    // The output depends on what earlier calls left here.
    static LZ4_TABLE: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

fn emit_len(d: &mut [u8], op: &mut usize, v: usize) {
    let mut rest = v;
    while rest >= 255 {
        d[*op] = 255;
        *op += 1;
        rest -= 255;
    }
    d[*op] = rest as u8;
    *op += 1;
}

/// Always succeeds; worst case is slightly larger than the input.
pub fn lz4_compress(s: &[u8]) -> Vec<u8> {
    let n = s.len();
    if n == 0 {
        return Vec::new();
    }
    let mut d = vec![0u8; lz4_compress_bound(n)];
    let mut ip = 0usize;
    let mut anchor = 0usize;
    let mut op = 0usize;

    LZ4_TABLE.with_borrow_mut(|table| {
        if table.len() != HASH_SIZE {
            *table = vec![0i32; HASH_SIZE];
        }
        if n >= LAST_MATCH_GUARD + MIN_MATCH_LEN {
            let match_limit = n - END_LITERALS;
            let search_limit = n - LAST_MATCH_GUARD;
            while ip < search_limit {
                let h = hash_pos(read_u32(s, ip));
                let cand = table[h] as isize - 1;
                table[h] = (ip + 1) as i32;
                if cand < 0
                    || cand as usize >= ip
                    || ip - cand as usize > MAX_DISTANCE
                    || read_u32(s, cand as usize) != read_u32(s, ip)
                {
                    ip += 1;
                    continue;
                }
                // match found: back up over any identical bytes before the anchor
                let mut m_start = ip;
                let mut m_cand = cand as usize;
                while m_start > anchor && m_cand > 0 && s[m_start - 1] == s[m_cand - 1] {
                    m_start -= 1;
                    m_cand -= 1;
                }
                let lit_len = m_start - anchor;
                // measure the match forward
                let mut m_len = MIN_MATCH_LEN;
                while m_start + m_len + 8 <= match_limit && read_u64(s, m_cand + m_len) == read_u64(s, m_start + m_len)
                {
                    m_len += 8;
                }
                while m_start + m_len < match_limit && s[m_cand + m_len] == s[m_start + m_len] {
                    m_len += 1;
                }
                // token
                let token_pos = op;
                op += 1;
                let mut tok: u8;
                if lit_len >= 15 {
                    tok = 0xF0;
                    d[token_pos] = tok;
                    emit_len(&mut d, &mut op, lit_len - 15);
                } else {
                    tok = (lit_len << 4) as u8;
                }
                if lit_len > 0 {
                    d[op..op + lit_len].copy_from_slice(&s[anchor..anchor + lit_len]);
                    op += lit_len;
                }
                // offset
                let off = m_start - m_cand;
                d[op] = (off & 0xFF) as u8;
                d[op + 1] = ((off >> 8) & 0xFF) as u8;
                op += 2;
                // match length
                let m_code = m_len - MIN_MATCH_LEN;
                if m_code >= 15 {
                    tok |= 0x0F;
                    d[token_pos] = tok;
                    emit_len(&mut d, &mut op, m_code - 15);
                } else {
                    tok |= m_code as u8;
                    d[token_pos] = tok;
                }
                ip = m_start + m_len;
                anchor = ip;
            }
        }
    });

    // trailing literals
    let lit_len = n - anchor;
    if lit_len >= 15 {
        d[op] = 0xF0;
        op += 1;
        emit_len(&mut d, &mut op, lit_len - 15);
    } else {
        d[op] = (lit_len << 4) as u8;
        op += 1;
    }
    if lit_len > 0 {
        d[op..op + lit_len].copy_from_slice(&s[anchor..anchor + lit_len]);
        op += lit_len;
    }
    d.truncate(op);
    d
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lz4Error {
    LiteralPastEnd,
    TruncatedOffset,
    OffsetOutsideOutput,
}

impl Lz4Error {
    /// The message the Nim `ValueError` carried.
    pub fn message(self) -> &'static str {
        match self {
            Lz4Error::LiteralPastEnd => "lz4: literal run past end of block",
            Lz4Error::TruncatedOffset => "lz4: truncated match offset",
            Lz4Error::OffsetOutsideOutput => "lz4: match offset outside output",
        }
    }
}

/// `hint` sizes the output buffer up front when the caller knows the original
/// length; an allocation hint only, never trusted for bounds.
pub fn lz4_decompress(s: &[u8], hint: usize) -> Result<Vec<u8>, Lz4Error> {
    let n = s.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    let mut out = vec![0u8; if hint > 0 { hint } else { n * 4 }];
    let mut op = 0usize;
    let mut ip = 0usize;

    fn ensure(out: &mut Vec<u8>, op: usize, extra: usize) {
        if op + extra > out.len() {
            let mut grow = out.len() * 2;
            while grow < op + extra {
                grow *= 2;
            }
            out.resize(grow, 0);
        }
    }

    while ip < n {
        let token = s[ip];
        ip += 1;
        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            while ip < n {
                let b = s[ip];
                ip += 1;
                lit_len += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        if lit_len > 0 {
            if ip + lit_len > n {
                return Err(Lz4Error::LiteralPastEnd);
            }
            ensure(&mut out, op, lit_len);
            out[op..op + lit_len].copy_from_slice(&s[ip..ip + lit_len]);
            op += lit_len;
            ip += lit_len;
        }
        if ip >= n {
            break; // final literals-only sequence
        }
        if ip + 2 > n {
            return Err(Lz4Error::TruncatedOffset);
        }
        let off = s[ip] as usize | ((s[ip + 1] as usize) << 8);
        ip += 2;
        if off == 0 || off > op {
            return Err(Lz4Error::OffsetOutsideOutput);
        }
        let mut m_len = (token & 0x0F) as usize;
        if m_len == 15 {
            while ip < n {
                let b = s[ip];
                ip += 1;
                m_len += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        m_len += MIN_MATCH_LEN;
        ensure(&mut out, op, m_len);
        // Overlapping copies are how LZ4 encodes a run. With distance >= 8
        // the 8-byte windows cannot overlap; below that the byte loop is the
        // semantics.
        let mut m = op - off;
        if off >= 8 {
            let mut left = m_len;
            while left >= 8 {
                out.copy_within(m..m + 8, op);
                op += 8;
                m += 8;
                left -= 8;
            }
            while left > 0 {
                out[op] = out[m];
                op += 1;
                m += 1;
                left -= 1;
            }
        } else {
            for _ in 0..m_len {
                out[op] = out[m];
                op += 1;
                m += 1;
            }
        }
    }
    out.truncate(op);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut data = vec![0u8; 100_000];
        let mut x = 0x1234_5678u32;
        for (i, b) in data.iter_mut().enumerate() {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            if i % 97 < 9 {
                *b = x as u8;
            }
        }
        let c = lz4_compress(&data);
        assert!(c.len() < data.len() / 4);
        assert_eq!(lz4_decompress(&c, 0).unwrap(), data);
        assert_eq!(lz4_decompress(&c, data.len()).unwrap(), data);
    }

    #[test]
    fn hostile() {
        assert_eq!(lz4_decompress(&[0x10], 0), Err(Lz4Error::LiteralPastEnd));
        assert_eq!(lz4_decompress(&[0x00, 0x01], 0), Err(Lz4Error::TruncatedOffset));
        assert_eq!(lz4_decompress(&[0x00, 0x01, 0x00], 0), Err(Lz4Error::OffsetOutsideOutput));
    }
}
