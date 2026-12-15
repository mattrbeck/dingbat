//! Port of `src/dingbat/common/inflate_bound.nim`: inflating a zlib stream to
//! no more than a given size.
//!
//! The decoder is miniz_oxide's, driven by the loop the Nim runs over zlib's
//! inflate. `inflate_run` keeps the return codes of the Nim's
//! `dingbat_inflate_run` (1 ended, 0 buffer full, -1 damaged).

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InflateError {
    pub msg: String,
    /// well formed as far as it was read, but past the limit
    pub too_big: bool,
}

impl core::fmt::Display for InflateError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for InflateError {}

fn fail(msg: &str, too_big: bool) -> InflateError {
    InflateError { msg: msg.to_string(), too_big }
}

/// The open stream: the decoder, its whole input and how far it has read.
struct InflateStream<'a> {
    r: Box<DecompressorOxide>,
    src: &'a [u8],
    pos: usize,
    flags: u32,
}

fn inflate_open(src: &[u8], raw: bool) -> InflateStream<'_> {
    let mut flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    if !raw {
        flags |= inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER;
    }
    InflateStream { r: Box::default(), src, pos: 0, flags }
}

impl InflateStream<'_> {
    /// Inflate into `dst[op..]`; `made` is how many were written. 1: the stream
    /// ended (`left` is the input after it). 0: `dst` is full and the stream has
    /// more. -1: the stream is damaged or cut short.
    // miniz_oxide back-references read the output written so far, so the
    // output is the whole buffer from 0 and `op` is where this run starts.
    fn inflate_run(&mut self, dst: &mut [u8], op: usize, made: &mut usize, left: &mut usize) -> i32 {
        let (status, in_consumed, out_written) = decompress(&mut self.r, &self.src[self.pos..], dst, op, self.flags);
        self.pos += in_consumed;
        *made = out_written;
        *left = self.src.len() - self.pos;
        if status == TINFLStatus::Done {
            return 1;
        }
        // zlib's Z_OK/Z_BUF_ERROR (no progress) are miniz's HasMoreOutput,
        // NeedsMoreInput and FailedCannotMakeProgress; its Z_DATA_ERROR is Failed
        // or Adler32Mismatch.
        let no_progress = matches!(
            status,
            TINFLStatus::HasMoreOutput | TINFLStatus::NeedsMoreInput | TINFLStatus::FailedCannotMakeProgress
        );
        if no_progress && op + out_written == dst.len() {
            return 0;
        }
        -1
    }
}

/// `dst` zero-extended to `n` bytes with no spare capacity, except the one
/// byte past `limit` that the last run may need: growing never allocates more
/// than the limit.
fn grow_to(dst: &mut Vec<u8>, n: isize, limit: isize) {
    let cap = if n >= limit { n + 1 } else { n } as usize;
    dst.reserve_exact(cap - dst.len());
    dst.resize(n as usize, 0);
}

fn inflate_capped(src: &[u8], limit: isize, hint: isize, raw: bool) -> Result<Vec<u8>, InflateError> {
    let len = src.len() as isize;
    // zlib counts in 32 bits; nothing here is asked for that much.
    if len < 1 {
        return Err(fail("the stream is too short", false));
    }
    if len > i32::MAX as isize || limit < 0 || limit > i32::MAX as isize {
        return Err(fail("too large to inflate", false));
    }
    let mut s = inflate_open(src, raw);
    // `hint` is the size expected, from whoever wrote the stream: where the
    // buffer starts, held to what a stream this long could plausibly need.
    let mut dst = Vec::new();
    grow_to(&mut dst, 0isize.max(limit.min((len * 16 + 4096).min(if hint > 0 { hint } else { len * 4 }))), limit);
    let mut op = 0usize;
    let mut made = 0usize;
    let mut left = 0usize;
    loop {
        if op == dst.len() {
            if (dst.len() as isize) < limit {
                let n = limit.min((dst.len() as isize * 2).max(4096));
                grow_to(&mut dst, n, limit);
            } else {
                // At the limit: the stream may end here, or have one byte more.
                // The spare byte sits at the end of `dst` (see inflate_run).
                dst.resize(op + 1, 0);
                match s.inflate_run(&mut dst, op, &mut made, &mut left) {
                    1 => {
                        if made == 0 {
                            dst.truncate(op);
                            break;
                        }
                        return Err(fail(&format!("the stream inflates past {limit} bytes"), true));
                    }
                    0 => return Err(fail(&format!("the stream inflates past {limit} bytes"), true)),
                    _ => return Err(fail("the stream is damaged", false)),
                }
            }
        }
        match s.inflate_run(&mut dst, op, &mut made, &mut left) {
            1 => {
                op += made;
                break;
            }
            0 => op += made,
            _ => return Err(fail("the stream is damaged", false)),
        }
    }
    // A zlib stream is the whole of what it was given as; a zip entry's
    // deflate stream is read as far as its end.
    if !raw && left != 0 {
        return Err(fail("bytes after the end of the stream", false));
    }
    dst.truncate(op);
    Ok(dst)
}

/// The zlib stream `src`, inflated and checked against its Adler-32. Err for
/// a stream that is not well formed, and (`too_big` set) when the output
/// would pass `limit`.
pub fn zlib_inflate_capped(src: &[u8], limit: isize, hint: isize) -> Result<Vec<u8>, InflateError> {
    inflate_capped(src, limit, hint, false)
}

/// The same for a bare deflate stream (a zip entry's), which carries no
/// header and no checksum of its own.
pub fn deflate_inflate_capped(src: &[u8], limit: isize, hint: isize) -> Result<Vec<u8>, InflateError> {
    inflate_capped(src, limit, hint, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};

    fn capped(z: &[u8], limit: isize, hint: isize) -> Result<Vec<u8>, InflateError> {
        zlib_inflate_capped(z, limit, hint)
    }

    fn too_big(z: &[u8], limit: isize) -> bool {
        match capped(z, limit, 0) {
            Err(e) => e.too_big,
            Ok(_) => false,
        }
    }

    fn agree(plain: &[u8], level: u8) {
        let z = compress_to_vec_zlib(plain, level);
        let n = plain.len() as isize;
        assert_eq!(capped(&z, 1 << 30, 0).unwrap(), plain);
        assert_eq!(capped(&z, 1 << 30, n).unwrap(), plain);
        assert_eq!(capped(&z, 1 << 30, 1).unwrap(), plain);
        assert_eq!(capped(&z, 1 << 30, 1 << 29).unwrap(), plain);
        assert_eq!(capped(&z, n, 0).unwrap(), plain, "the limit is the size itself");
        if n > 0 {
            assert!(too_big(&z, n - 1));
        }
        let raw = compress_to_vec(plain, level);
        if !raw.is_empty() {
            assert_eq!(deflate_inflate_capped(&raw, 1 << 30, 0).unwrap(), plain);
        }
    }

    #[test]
    fn streams_inflate_within_limits() {
        let mut x = 0x51A7Eu32;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        for level in [0u8, 1, 6, 9] {
            agree(b"", level);
            agree(b"a", level);
            for size in [1usize, 100, 65535, 65536, 300_000] {
                let noise: Vec<u8> = (0..size).map(|_| rnd() as u8).collect();
                agree(&noise, level);
                let runs: Vec<u8> = (0..size).map(|i| ((i / 4000) & 0xFF) as u8).collect();
                agree(&runs, level);
                let near: Vec<u8> =
                    (0..size).map(|i| if rnd() % 41 == 0 { rnd() as u8 } else { (i % 3) as u8 }).collect();
                agree(&near, level);
            }
        }
    }

    #[test]
    fn bomb_and_damage() {
        let bomb = compress_to_vec_zlib(&vec![0u8; 64 * 1024 * 1024], 9);
        assert!(bomb.len() < 100_000);
        assert!(too_big(&bomb, 1 << 20));
        assert!(too_big(&bomb, 64 * 1024 * 1024 - 1));
        assert_eq!(capped(&bomb, 64 * 1024 * 1024, 0).unwrap().len(), 64 * 1024 * 1024);

        // Growing stops at the limit and its spare byte, from any start.
        let limit = 3 << 20;
        let z3 = compress_to_vec_zlib(&vec![7u8; limit as usize], 9);
        for hint in [0, 1, 4096, limit - 1, limit, 1 << 30] {
            assert!(capped(&z3, limit, hint).unwrap().capacity() <= limit as usize + 1);
        }

        let plain: Vec<u8> = (0..20_000).map(|i| (i & 31) as u8).collect();
        let z = compress_to_vec_zlib(&plain, 6);
        // cut short, a flipped Adler-32 byte, a byte past the end, empty
        let e = capped(&z[..z.len() - 1], 1 << 24, 0).unwrap_err();
        assert_eq!((e.msg.as_str(), e.too_big), ("the stream is damaged", false));
        let mut m = z.clone();
        *m.last_mut().unwrap() ^= 1;
        assert_eq!(capped(&m, 1 << 24, 0).unwrap_err().msg, "the stream is damaged");
        let mut m = z.clone();
        m.push(0);
        assert_eq!(capped(&m, 1 << 24, 0).unwrap_err().msg, "bytes after the end of the stream");
        assert_eq!(capped(&[], 1 << 24, 0).unwrap_err().msg, "the stream is too short");
        assert_eq!(capped(&z, -1, 0).unwrap_err().msg, "too large to inflate");
        assert_eq!(capped(&z, 1 << 31, 0).unwrap_err().msg, "too large to inflate");
    }
}
