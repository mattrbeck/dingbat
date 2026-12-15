//! Candidate codecs for the rewind ring's XOR delta, plus a bake-off reporting
//! size and time for each. Port of `src/dingbat/common/rewind_codecs.nim`.
//! Run by dingbat-tests' rewind_codec_test. A ranking measured natively need
//! not hold under JavaScriptCore; kept so "why not lz4?" can be re-run rather
//! than trusted. The sparse codec duplicates rewind.rs's on purpose, so a changed codec can
//! be A/B'd against the shipped one. Nothing here is on a shipping path.

use std::time::Instant;

use super::lz4::{lz4_compress, lz4_decompress};
use super::zippy::{BEST_SPEED, DEFAULT_COMPRESSION, dfZlib};

// Sparse block codec (see rewind.rs for the shipped copy and the format): a
// bitmap of which blocks contain any non-zero byte, then those blocks raw.

#[inline]
fn ld64(s: &[u8], i: usize) -> u64 {
    u64::from_ne_bytes(s[i..i + 8].try_into().unwrap())
}

#[inline]
fn ld32(s: &[u8], i: usize) -> u32 {
    u32::from_ne_bytes(s[i..i + 4].try_into().unwrap())
}

pub fn sparse_encode(src: &[u8], bs: isize) -> Vec<u8> {
    let n = src.len() as isize;
    if n == 0 {
        return Vec::new();
    }
    let nblocks = (n + bs - 1) / bs;
    let bitmap_bytes = (nblocks + 7) / 8;
    let mut bitmap = vec![0u8; bitmap_bytes as usize];
    let mut body: Vec<u8> = Vec::with_capacity((n / 4 + 64) as usize);
    let s = src;
    for b in 0..nblocks {
        let lo = b * bs;
        let hi = core::cmp::min(lo + bs, n);
        let mut any = false;
        let mut i = lo;
        while i + 8 <= hi {
            if ld64(s, i as usize) != 0 {
                any = true;
                break;
            }
            i += 8;
        }
        if !any {
            while i < hi {
                if s[i as usize] != 0 {
                    any = true;
                    break;
                }
                i += 1;
            }
        }
        if any {
            bitmap[(b / 8) as usize] |= 1u8 << (b % 8);
            body.extend_from_slice(&src[lo as usize..hi as usize]);
        }
    }
    let mut result: Vec<u8> = Vec::with_capacity((8 + bitmap_bytes) as usize + body.len());
    let mut hdr = vec![0u8; 8];
    hdr[0..4].copy_from_slice(&(n as u32).to_ne_bytes());
    hdr[4..8].copy_from_slice(&(bs as u32).to_ne_bytes());
    result.extend_from_slice(&hdr);
    result.extend_from_slice(&bitmap);
    result.extend_from_slice(&body);
    result
}

pub fn sparse_decode(src: &[u8]) -> Vec<u8> {
    if src.is_empty() {
        return Vec::new();
    }
    let n = ld32(src, 0) as isize;
    let bs = ld32(src, 4) as isize;
    let nblocks = (n + bs - 1) / bs;
    let bitmap_bytes = (nblocks + 7) / 8;
    let mut result = vec![0u8; n as usize]; // zero-filled: unset blocks are already right
    let mut p = 8 + bitmap_bytes;
    for b in 0..nblocks {
        if (src[(8 + b / 8) as usize] & (1u8 << (b % 8))) != 0 {
            let lo = b * bs;
            let hi = core::cmp::min(lo + bs, n);
            result[lo as usize..hi as usize].copy_from_slice(&src[p as usize..(p + hi - lo) as usize]);
            p += hi - lo;
        }
    }
    result
}

// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Codec {
    pub name: String,
    pub enc: fn(&[u8]) -> Vec<u8>,
    pub dec: fn(&[u8]) -> Result<Vec<u8>, String>,
}

fn compress(s: &[u8], level: isize) -> Vec<u8> {
    super::zippy::compress(s, level, dfZlib).expect("zippy")
}

fn uncompress(s: &[u8]) -> Result<Vec<u8>, String> {
    miniz_oxide::inflate::decompress_to_vec_zlib(s).map_err(|e| format!("zlib: {:?}", e.status))
}

fn lz4_dec(s: &[u8]) -> Result<Vec<u8>, String> {
    lz4_decompress(s, 0).map_err(|e| e.message().to_string())
}

pub fn enc_zlib(s: &[u8]) -> Vec<u8> {
    compress(s, BEST_SPEED)
}
pub fn dec_zlib(s: &[u8]) -> Result<Vec<u8>, String> {
    uncompress(s)
}
pub fn enc_zlib_def(s: &[u8]) -> Vec<u8> {
    compress(s, DEFAULT_COMPRESSION)
}
pub fn enc_lz4(s: &[u8]) -> Vec<u8> {
    lz4_compress(s)
}
pub fn dec_lz4(s: &[u8]) -> Result<Vec<u8>, String> {
    lz4_dec(s)
}
pub fn enc_s32_z(s: &[u8]) -> Vec<u8> {
    compress(&sparse_encode(s, 32), BEST_SPEED)
}
pub fn dec_s32_z(s: &[u8]) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&uncompress(s)?))
}
pub fn enc_s64_z(s: &[u8]) -> Vec<u8> {
    compress(&sparse_encode(s, 64), BEST_SPEED)
}
pub fn dec_s64_z(s: &[u8]) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&uncompress(s)?))
}
pub fn enc_s256_z(s: &[u8]) -> Vec<u8> {
    compress(&sparse_encode(s, 256), BEST_SPEED)
}
pub fn dec_s256_z(s: &[u8]) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&uncompress(s)?))
}
pub fn enc_s64_zd(s: &[u8]) -> Vec<u8> {
    compress(&sparse_encode(s, 64), DEFAULT_COMPRESSION)
}
pub fn enc_s64_l(s: &[u8]) -> Vec<u8> {
    lz4_compress(&sparse_encode(s, 64))
}
pub fn dec_s64_l(s: &[u8]) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&lz4_dec(s)?))
}
pub fn enc_s64(s: &[u8]) -> Vec<u8> {
    sparse_encode(s, 64)
}
pub fn dec_s64(s: &[u8]) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(s))
}

pub fn rewind_codecs() -> Vec<Codec> {
    vec![
        Codec { name: "zlib:BestSpeed(SHIPPED)".to_string(), enc: enc_zlib, dec: dec_zlib },
        Codec { name: "zlib:Default".to_string(), enc: enc_zlib_def, dec: dec_zlib },
        Codec { name: "lz4".to_string(), enc: enc_lz4, dec: dec_lz4 },
        Codec { name: "sparse64".to_string(), enc: enc_s64, dec: dec_s64 },
        Codec { name: "sparse32+zlib".to_string(), enc: enc_s32_z, dec: dec_s32_z },
        Codec { name: "sparse64+zlib".to_string(), enc: enc_s64_z, dec: dec_s64_z },
        Codec { name: "sparse256+zlib".to_string(), enc: enc_s256_z, dec: dec_s256_z },
        Codec { name: "sparse64+zlib:Def".to_string(), enc: enc_s64_zd, dec: dec_s64_z },
        Codec { name: "sparse64+lz4".to_string(), enc: enc_s64_l, dec: dec_s64_l },
    ]
}

/// Nim's `formatFloat(x, ffDecimal, prec)`: precision 0 keeps the point.
fn format_float(x: f64, prec: usize) -> String {
    if prec == 0 { format!("{:.0}.", x) } else { format!("{:.*}", prec, x) }
}

/// Run every candidate over `deltas`, verifying a bit-exact round trip on
/// each, and return a plain-text table. Nim's default: `reps = 1`.
pub fn bakeoff(deltas: &[Vec<u8>], reps: isize) -> Result<String, String> {
    let cs = rewind_codecs();
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("deltas={} rawBytes={}", deltas.len(), if !deltas.is_empty() { deltas[0].len() } else { 0 }));
    lines.push("codec                     bytes  ratio   enc_ms   dec_ms".to_string());
    let mut base_size = 0.0f64;
    for (ci, c) in cs.iter().enumerate() {
        let mut tot_bytes: isize = 0;
        let mut enc_ns: i64 = 0;
        let mut dec_ns: i64 = 0;
        let mut bad = false;
        for r in 0..reps {
            for d in deltas {
                let t0 = Instant::now();
                let packed = (c.enc)(d);
                enc_ns += t0.elapsed().as_nanos() as i64;
                if r == 0 {
                    tot_bytes += packed.len() as isize;
                }
                let t1 = Instant::now();
                let back = (c.dec)(&packed)?;
                dec_ns += t1.elapsed().as_nanos() as i64;
                if back != *d {
                    bad = true;
                }
            }
        }
        let n = deltas.len() as isize * reps;
        let mean_bytes = if !deltas.is_empty() { tot_bytes as f64 / deltas.len() as f64 } else { 0.0 };
        if ci == 0 {
            base_size = mean_bytes;
        }
        lines.push(format!(
            "{:<24}{:>9}{:>7}{:>9}{:>9}{}",
            c.name,
            format_float(mean_bytes, 0),
            format_float(if base_size > 0.0 { mean_bytes * 100.0 / base_size } else { 0.0 }, 1) + "%",
            format_float(enc_ns as f64 / 1e6 / n as f64, 4),
            format_float(dec_ns as f64 / 1e6 / n as f64, 4),
            if bad { "  *** ROUND-TRIP FAILED ***" } else { "" }
        ));
    }
    Ok(lines.join("\n"))
}
