//! In-memory packing for data that never leaves the process (the rewind
//! ring's deltas, keyframes and thumbnails). Port of
//! `src/dingbat/common/fastpack.nim`.
//!
//! The packed form is private to the process and its build: 4 bytes of
//! raw length (little-endian), then the codec's bytes. Nothing written to
//! disk or sent anywhere uses it (states use serialize.pack_state).

// PORT: the Apple branch (libcompression LZ4/LZFSE, `useApple`) needs FFI,
// which the core forbids (no unsafe): every platform takes the Nim's zlib
// branch, with miniz_oxide level 1 for zippy's BestSpeed. Same container
// format; the compressed bytes and sizes differ from either Nim build.
const FASTPACK_DEFLATE_LEVEL: u8 = 1;

pub fn fast_pack(s: &[u8]) -> Vec<u8> {
    let n = s.len();
    let mut result = vec![0u8; 4];
    for i in 0..4 {
        result[i] = ((n >> (8 * i)) & 0xFF) as u8;
    }
    result.extend_from_slice(&miniz_oxide::deflate::compress_to_vec_zlib(s, FASTPACK_DEFLATE_LEVEL));
    result
}

pub fn fast_unpack(p: &[u8]) -> Result<Vec<u8>, String> {
    if p.len() < 4 {
        return Err("fastpack: truncated".to_string());
    }
    let mut n: isize = 0;
    for i in 0..4 {
        n = n | ((p[i] as isize) << (8 * i));
    }
    // PORT: zippy's own error (a truncated or corrupt stream) -> this message.
    let result = match miniz_oxide::inflate::decompress_to_vec_zlib(&p[4..]) {
        Ok(v) => v,
        Err(e) => return Err(format!("fastpack: zlib: {:?}", e.status)),
    };
    if result.len() as isize != n {
        return Err("fastpack: corrupt".to_string());
    }
    Ok(result)
}

pub fn fast_pack_bytes(b: &[u8]) -> Vec<u8> {
    fast_pack(b)
}

pub fn fast_unpack_bytes(p: &[u8]) -> Result<Vec<u8>, String> {
    fast_unpack(p)
}
