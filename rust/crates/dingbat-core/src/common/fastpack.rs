//! In-memory packing for data that never leaves the process (the rewind
//! ring's deltas, keyframes and thumbnails). Port of
//! `src/dingbat/common/fastpack.nim`.
//!
//! The packed form is private to the process and its build: 4 bytes of
//! raw length (little-endian), then the codec's bytes. Nothing written to
//! disk or sent anywhere uses it (states use serialize.pack_state).

// Zlib at level 1 (zippy's BestSpeed) unless the host installs a codec:
// the Nim build's Apple branch is a C call, which the core forbids, so on
// macOS and iOS it comes in through `set_codec` (crates/dingbat-applepack).
const FASTPACK_DEFLATE_LEVEL: u8 = 1;

/// A host's codec. `pack` must not start its output with 0x78 (a zlib
/// stream's first byte): that byte tells the two apart, so data packed
/// before the codec was installed still unpacks.
pub struct Codec {
    pub pack: fn(&[u8]) -> Vec<u8>,
    pub unpack: fn(&[u8], usize) -> Option<Vec<u8>>,
}

static CODEC: std::sync::OnceLock<Codec> = std::sync::OnceLock::new();

/// Installs the host's codec, once, for the whole process.
pub fn set_codec(c: Codec) {
    let _ = CODEC.set(c);
}

const ZLIB_FIRST: u8 = 0x78;

pub fn fast_pack(s: &[u8]) -> Vec<u8> {
    let mut result = (s.len() as u32).to_le_bytes().to_vec();
    match CODEC.get() {
        Some(c) if !s.is_empty() => result.extend_from_slice(&(c.pack)(s)),
        _ => result.extend_from_slice(&miniz_oxide::deflate::compress_to_vec_zlib(s, FASTPACK_DEFLATE_LEVEL)),
    }
    result
}

pub fn fast_unpack(p: &[u8]) -> Result<Vec<u8>, String> {
    if p.len() < 4 {
        return Err("fastpack: truncated".to_string());
    }
    let n = u32::from_le_bytes(p[..4].try_into().unwrap()) as usize;
    if let (Some(c), Some(&first)) = (CODEC.get(), p.get(4))
        && first != ZLIB_FIRST
    {
        return (c.unpack)(&p[4..], n).ok_or_else(|| "fastpack: corrupt".to_string());
    }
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
