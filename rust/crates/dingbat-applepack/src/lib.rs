//! The rewind ring's codec on macOS and iOS: LZ4 from Apple's Compression
//! framework, as `src/dingbat/common/fastpack.nim` uses there. The core
//! forbids `unsafe`, so a host installs it (`install`) at start-up; without
//! it, and on every other platform, fastpack stays on zlib.

/// Hands the codec to the core. A no-op off Apple platforms.
pub fn install() {
    #[cfg(target_vendor = "apple")]
    dingbat_core::common::fastpack::set_codec(dingbat_core::common::fastpack::Codec {
        pack: apple::pack,
        unpack: apple::unpack,
    });
}

#[cfg(target_vendor = "apple")]
mod apple {
    use std::ffi::{c_int, c_void};

    const COMPRESSION_LZ4: c_int = 0x100;

    #[link(name = "compression")]
    unsafe extern "C" {
        fn compression_encode_buffer(
            dst: *mut u8,
            dst_size: usize,
            src: *const u8,
            src_size: usize,
            scratch: *mut c_void,
            algorithm: c_int,
        ) -> usize;
        fn compression_decode_buffer(
            dst: *mut u8,
            dst_size: usize,
            src: *const u8,
            src_size: usize,
            scratch: *mut c_void,
            algorithm: c_int,
        ) -> usize;
    }

    /// A flag byte, then the bytes: 1 = LZ4, 0 = stored (the codec gave up).
    pub fn pack(s: &[u8]) -> Vec<u8> {
        let n = s.len();
        // LZ4 can grow incompressible data a little: room for that
        let mut out = vec![0u8; 1 + n + n / 16 + 64];
        // SAFETY: both pointers come from live slices with the lengths given;
        // a null scratch buffer has the library allocate its own.
        let w = unsafe {
            compression_encode_buffer(
                out[1..].as_mut_ptr(),
                out.len() - 1,
                s.as_ptr(),
                n,
                std::ptr::null_mut(),
                COMPRESSION_LZ4,
            )
        };
        if w == 0 {
            out.truncate(1 + n);
            out[0] = 0;
            out[1..].copy_from_slice(s);
        } else {
            out[0] = 1;
            out.truncate(1 + w);
        }
        out
    }

    /// `pack`'s output back to its `n` bytes; `None` if it is not that.
    pub fn unpack(p: &[u8], n: usize) -> Option<Vec<u8>> {
        let (&flag, body) = p.split_first()?;
        if flag == 0 {
            return (body.len() == n).then(|| body.to_vec());
        }
        let mut out = vec![0u8; n];
        // SAFETY: as in `pack`; the library writes at most `n` bytes to `out`.
        let r = unsafe {
            compression_decode_buffer(
                out.as_mut_ptr(),
                n,
                body.as_ptr(),
                body.len(),
                std::ptr::null_mut(),
                COMPRESSION_LZ4,
            )
        };
        (r == n).then_some(out)
    }
}
