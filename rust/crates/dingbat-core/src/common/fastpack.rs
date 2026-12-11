//! In-memory packing for data that never leaves the process (the rewind
//! ring's deltas, keyframes and thumbnails). Port of
//! `src/dingbat/common/fastpack.nim`.
//!
//! The packed form is private to the process and its build: 4 bytes of
//! raw length (little-endian), then the codec's bytes. Nothing written to
//! disk or sent anywhere uses it (states use serialize.pack_state).

// Every platform takes the Nim's zlib branch (its Apple one needs FFI, which
// the core forbids), at level 1 for zippy's BestSpeed. Same container
// format; the compressed bytes differ from either Nim build.
const FASTPACK_DEFLATE_LEVEL: u8 = 1;

pub fn fast_pack(s: &[u8]) -> Vec<u8> {
    let mut result = (s.len() as u32).to_le_bytes().to_vec();
    result.extend_from_slice(&miniz_oxide::deflate::compress_to_vec_zlib(s, FASTPACK_DEFLATE_LEVEL));
    result
}

pub fn fast_unpack(p: &[u8]) -> Result<Vec<u8>, String> {
    if p.len() < 4 {
        return Err("fastpack: truncated".to_string());
    }
    let n = u32::from_le_bytes(p[..4].try_into().unwrap()) as usize;
    // a truncated or corrupt stream
    let result = match miniz_oxide::inflate::decompress_to_vec_zlib(&p[4..]) {
        Ok(v) => v,
        Err(e) => return Err(format!("fastpack: zlib: {:?}", e.status)),
    };
    if result.len() != n {
        return Err("fastpack: corrupt".to_string());
    }
    Ok(result)
}
