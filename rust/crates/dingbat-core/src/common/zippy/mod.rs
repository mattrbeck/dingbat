//! zippy's deflate encoder: a port of zippy 0.10.20 (`compress` in
//! zippy.nim, and deflate.nim, lz77.nim, snappy.nim, bitstreams.nim,
//! internal.nim, adler32.nim, common.nim), so the Rust core's packed bytes
//! are the Nim core's. Inflate stays on miniz_oxide.
//!
//! zippy is MIT, Copyright (c) Ryan Oldenburg (THIRD_PARTY_NOTICES.md).

pub mod adler32;
pub mod bitstreams;
pub mod deflate;
pub mod internal;
pub mod lz77;
pub mod snappy;

use adler32::adler32;
use deflate::deflate;

// common.nim
#[derive(Debug, Clone)]
pub struct ZippyError {
    pub msg: String,
}

impl ZippyError {
    pub fn new(msg: &str) -> Self {
        ZippyError { msg: msg.to_string() }
    }
}

impl std::fmt::Display for ZippyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}

#[allow(non_camel_case_types)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompressedDataFormat {
    dfDetect,
    dfZlib,
    dfGzip,
    dfDeflate,
}
pub use CompressedDataFormat::*;

pub const NO_COMPRESSION: isize = 0;
pub const BEST_SPEED: isize = 1;
pub const BEST_COMPRESSION: isize = 9;
pub const DEFAULT_COMPRESSION: isize = -1;
pub const HUFFMAN_ONLY: isize = -2;

// PORT: dfGzip (a random file name in the header, crc32) is not ported;
// nothing in dingbat writes gzip. It raises as dfDetect does.
pub fn compress(src: &[u8], level: isize, data_format: CompressedDataFormat) -> Result<Vec<u8>, ZippyError> {
    let mut result: Vec<u8> = Vec::new();

    match data_format {
        dfZlib => {
            const CM: u8 = 8;
            const CINFO: u8 = 7;
            const CMF: u8 = (CINFO << 4) | CM;
            const FCHECK: u8 = (31u32 - (CMF as u32 * 256) % 31) as u8;

            result.resize(2, 0);
            result[0] = CMF;
            result[1] = FCHECK;

            deflate(&mut result, src, level)?;

            let checksum = adler32(src);

            result.push(((checksum >> 24) & 255) as u8);
            result.push(((checksum >> 16) & 255) as u8);
            result.push(((checksum >> 8) & 255) as u8);
            result.push((checksum & 255) as u8);
        }
        dfDeflate => {
            deflate(&mut result, src, level)?;
        }
        _ => {
            return Err(ZippyError::new(&format!("Invalid data format {:?}", data_format)));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    // splitmix64
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
            z ^ (z >> 31)
        }
        fn below(&mut self, n: u64) -> usize {
            (self.next() % n) as usize
        }
    }

    fn mixed(r: &mut Rng, n: usize) -> Vec<u8> {
        let mut o: Vec<u8> = Vec::with_capacity(n + 600);
        while o.len() < n {
            match r.below(4) {
                0 => {
                    for _ in 0..1 + r.below(64) {
                        o.push(r.next() as u8);
                    }
                }
                1 if !o.is_empty() => {
                    let d = 1 + r.below(o.len().min(40000) as u64);
                    for _ in 0..3 + r.below(300) {
                        o.push(o[o.len() - d]);
                    }
                }
                2 => {
                    let b = r.next() as u8;
                    for _ in 0..1 + r.below(600) {
                        o.push(b);
                    }
                }
                _ => {
                    for _ in 0..1 + r.below(200) {
                        o.push(b"dingbat emulator state "[r.below(23)]);
                    }
                }
            }
        }
        o.truncate(n);
        o
    }

    // (name, input, levels)
    fn inputs() -> Vec<(&'static str, Vec<u8>, &'static [isize])> {
        const ALL: &[isize] = &[-2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
        let mut r = Rng(1);
        let mut v: Vec<(&'static str, Vec<u8>, &'static [isize])> = vec![
            ("empty", vec![], ALL),
            ("one", vec![7], ALL),
            ("three", vec![1, 2, 3], ALL),
            ("abc15", b"abcabcabcabcabc".to_vec(), ALL),
            ("abc16", b"abcabcabcabcabca".to_vec(), ALL),
        ];
        v.push(("random", (0..100_000).map(|_| r.next() as u8).collect(), ALL));
        v.push(("low4", (0..12_000).map(|_| r.below(4) as u8).collect(), ALL));
        // geometric: deep Huffman trees, so the length limiter runs
        v.push(("geometric", (0..300_000).map(|_| (r.next() | 1 << 40).trailing_zeros() as u8).collect(), &[1, -1]));
        v.push(("zeros", vec![0; 70_000], ALL));
        v.push(("mixed", mixed(&mut r, 300_000), ALL));
        v.push(("mixed2k", mixed(&mut r, 2048), ALL));
        // two deflate blocks
        v.push(("mixed4m", mixed(&mut r, 4_194_304 + 4_100), &[1, -1]));
        v
    }

    fn fnv64(s: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for &c in s {
            h = (h ^ c as u64).wrapping_mul(0x100000001b3);
        }
        h
    }

    // zippy 0.10.20's compress(input, level, dfZlib): its length and fnv1a-64.
    // DINGBAT_ZIPPY_DUMP=<dir> writes the inputs there, to hash with a zippy build.
    const EXPECTED: &[(&str, isize, usize, u64)] = &[
        ("empty", -2, 8, 0xCDBAA16F4CACD636),
        ("empty", -1, 11, 0x7B0D1697CC314EEC),
        ("empty", 0, 11, 0x7B0D1697CC314EEC),
        ("empty", 1, 11, 0x7B0D1697CC314EEC),
        ("empty", 2, 11, 0x7B0D1697CC314EEC),
        ("empty", 3, 11, 0x7B0D1697CC314EEC),
        ("empty", 4, 11, 0x7B0D1697CC314EEC),
        ("empty", 5, 11, 0x7B0D1697CC314EEC),
        ("empty", 6, 11, 0x7B0D1697CC314EEC),
        ("empty", 7, 11, 0x7B0D1697CC314EEC),
        ("empty", 8, 11, 0x7B0D1697CC314EEC),
        ("empty", 9, 11, 0x7B0D1697CC314EEC),
        ("one", -2, 9, 0x8293F19C4ADF1AC4),
        ("one", -1, 12, 0x35313FB838C16C00),
        ("one", 0, 12, 0x35313FB838C16C00),
        ("one", 1, 12, 0x35313FB838C16C00),
        ("one", 2, 12, 0x35313FB838C16C00),
        ("one", 3, 12, 0x35313FB838C16C00),
        ("one", 4, 12, 0x35313FB838C16C00),
        ("one", 5, 12, 0x35313FB838C16C00),
        ("one", 6, 12, 0x35313FB838C16C00),
        ("one", 7, 12, 0x35313FB838C16C00),
        ("one", 8, 12, 0x35313FB838C16C00),
        ("one", 9, 12, 0x35313FB838C16C00),
        ("three", -2, 11, 0x68A255B38227F9F1),
        ("three", -1, 14, 0xD3AAB21B2D443E33),
        ("three", 0, 14, 0xD3AAB21B2D443E33),
        ("three", 1, 14, 0xD3AAB21B2D443E33),
        ("three", 2, 14, 0xD3AAB21B2D443E33),
        ("three", 3, 14, 0xD3AAB21B2D443E33),
        ("three", 4, 14, 0xD3AAB21B2D443E33),
        ("three", 5, 14, 0xD3AAB21B2D443E33),
        ("three", 6, 14, 0xD3AAB21B2D443E33),
        ("three", 7, 14, 0xD3AAB21B2D443E33),
        ("three", 8, 14, 0xD3AAB21B2D443E33),
        ("three", 9, 14, 0xD3AAB21B2D443E33),
        ("abc15", -2, 23, 0x3D970F14E4D7F035),
        ("abc15", -1, 13, 0x76AF7BB1410F1A73),
        ("abc15", 0, 26, 0xB9F1E3BD0FF2832F),
        ("abc15", 1, 26, 0xB9F1E3BD0FF2832F),
        ("abc15", 2, 13, 0x76AF7BB1410F1A73),
        ("abc15", 3, 13, 0x76AF7BB1410F1A73),
        ("abc15", 4, 13, 0x76AF7BB1410F1A73),
        ("abc15", 5, 13, 0x76AF7BB1410F1A73),
        ("abc15", 6, 13, 0x76AF7BB1410F1A73),
        ("abc15", 7, 24, 0xD5AE235928EB955B),
        ("abc15", 8, 24, 0xD5AE235928EB955B),
        ("abc15", 9, 24, 0xD5AE235928EB955B),
        ("abc16", -2, 24, 0x1AA08BDF96325DB4),
        ("abc16", -1, 13, 0xB59CA31113924110),
        ("abc16", 0, 27, 0x34D4EAC7A811E835),
        ("abc16", 1, 27, 0x34D4EAC7A811E835),
        ("abc16", 2, 13, 0xB59CA31113924110),
        ("abc16", 3, 13, 0xB59CA31113924110),
        ("abc16", 4, 13, 0xB59CA31113924110),
        ("abc16", 5, 13, 0xB59CA31113924110),
        ("abc16", 6, 13, 0xB59CA31113924110),
        ("abc16", 7, 24, 0xB53674606ED862AA),
        ("abc16", 8, 24, 0xB53674606ED862AA),
        ("abc16", 9, 24, 0xB53674606ED862AA),
        ("random", -2, 100076, 0x85FE1B331053E730),
        ("random", -1, 100016, 0x6C8CD4C434591C93),
        ("random", 0, 100016, 0x6C8CD4C434591C93),
        ("random", 1, 100016, 0x6C8CD4C434591C93),
        ("random", 2, 100016, 0x6C8CD4C434591C93),
        ("random", 3, 100016, 0x6C8CD4C434591C93),
        ("random", 4, 100016, 0x6C8CD4C434591C93),
        ("random", 5, 100016, 0x6C8CD4C434591C93),
        ("random", 6, 100016, 0x6C8CD4C434591C93),
        ("random", 7, 100016, 0x6C8CD4C434591C93),
        ("random", 8, 100016, 0x6C8CD4C434591C93),
        ("random", 9, 100016, 0x6C8CD4C434591C93),
        ("low4", -2, 3388, 0x7DB7D661B55E7E98),
        ("low4", -1, 3824, 0x24B03461D743AC4C),
        ("low4", 0, 12011, 0x1D93F52D744E84AE),
        ("low4", 1, 4237, 0xA8F2E53814171F38),
        ("low4", 2, 3712, 0x4EC5443DD0C56A4A),
        ("low4", 3, 3721, 0x8DEA8E6528427FEF),
        ("low4", 4, 3702, 0x343DE443A16DDC4C),
        ("low4", 5, 3808, 0xF7FAF282D509CBAC),
        ("low4", 6, 3824, 0x24B03461D743AC4C),
        ("low4", 7, 3824, 0x24B03461D743AC4C),
        ("low4", 8, 3824, 0x24B03461D743AC4C),
        ("low4", 9, 3824, 0x24B03461D743AC4C),
        ("geometric", 1, 110412, 0xDCC10A81885453AB),
        ("geometric", -1, 94959, 0x3AEBA45FCA340E60),
        ("zeros", -2, 8769, 0x99DF9618101A0E71),
        ("zeros", -1, 91, 0x37D4CE025A6EBAAC),
        ("zeros", 0, 70016, 0xF8586BC3309D3958),
        ("zeros", 1, 92, 0xCBAF00B6CE917E33),
        ("zeros", 2, 91, 0x37D4CE025A6EBAAC),
        ("zeros", 3, 91, 0x37D4CE025A6EBAAC),
        ("zeros", 4, 91, 0x37D4CE025A6EBAAC),
        ("zeros", 5, 91, 0x37D4CE025A6EBAAC),
        ("zeros", 6, 91, 0x37D4CE025A6EBAAC),
        ("zeros", 7, 91, 0x37D4CE025A6EBAAC),
        ("zeros", 8, 91, 0x37D4CE025A6EBAAC),
        ("zeros", 9, 91, 0x37D4CE025A6EBAAC),
        ("mixed", -2, 272926, 0xB85127D720CED02D),
        ("mixed", -1, 60491, 0x6E0DA3F2CF362266),
        ("mixed", 0, 300031, 0x9FCA4B33F53BB2E9),
        ("mixed", 1, 69154, 0x49AA29948C6BE0CB),
        ("mixed", 2, 60402, 0xEFE4C02667F3B7AA),
        ("mixed", 3, 60551, 0xF8E363FBC220DCC9),
        ("mixed", 4, 60455, 0x28D124E9D9D75619),
        ("mixed", 5, 60579, 0x287132D4657F824D),
        ("mixed", 6, 60491, 0x6E0DA3F2CF362266),
        ("mixed", 7, 60439, 0x719186E07CE29C5F),
        ("mixed", 8, 60098, 0xACD4221F8789A301),
        ("mixed", 9, 60059, 0xD11FEC0C188E061A),
        ("mixed2k", -2, 2100, 0xDFC6F08E899F8D4D),
        ("mixed2k", -1, 586, 0x8E172928FA507089),
        ("mixed2k", 0, 2059, 0xE5FB041971E143F7),
        ("mixed2k", 1, 593, 0x4633BE0F050F4D60),
        ("mixed2k", 2, 586, 0x8E172928FA507089),
        ("mixed2k", 3, 586, 0x8E172928FA507089),
        ("mixed2k", 4, 586, 0x8E172928FA507089),
        ("mixed2k", 5, 586, 0x8E172928FA507089),
        ("mixed2k", 6, 586, 0x8E172928FA507089),
        ("mixed2k", 7, 459, 0x3636B8A3408F57CC),
        ("mixed2k", 8, 459, 0x3636B8A3408F57CC),
        ("mixed2k", 9, 459, 0x3636B8A3408F57CC),
        ("mixed4m", 1, 890729, 0x0B2631604DBD9E28),
        ("mixed4m", -1, 773133, 0xCA2EA1AD3EA882F5),
    ];

    #[test]
    fn same_bytes_as_zippy() {
        let dump = std::env::var("DINGBAT_ZIPPY_DUMP").ok();
        let mut got = Vec::new();
        for (name, input, levels) in inputs() {
            if let Some(dir) = &dump {
                std::fs::write(format!("{dir}/{name}"), &input).unwrap();
            }
            for &level in levels {
                let z = compress(&input, level, dfZlib).unwrap();
                assert_eq!(miniz_oxide::inflate::decompress_to_vec_zlib(&z).unwrap(), input, "{name} {level}");
                got.push((name, level, z.len(), fnv64(&z)));
            }
        }
        if dump.is_none() {
            assert_eq!(got, EXPECTED);
        }
    }

    /// Literal/length weights that are powers of two summing to 1024, so each
    /// code is exactly log2(1024 / weight) bits: every byte value twice as a
    /// literal (256 codes of 9 bits); the end of block and copies of 11, 13
    /// and 15 bytes once (10 bits); copies of 258, 5, 6, ..., 10 bytes 256,
    /// 128, ..., 4 times (2 to 8 bits). A run is one literal then copies at
    /// distance 1; each value's other literal is a lone noise byte. BEST_SPEED
    /// starts a fragment every 32 KiB: each starts inside noise, so it parses
    /// the input as the other levels do.
    fn one_length_256_codes() -> Vec<u8> {
        let mut tails: Vec<usize> = Vec::new();
        for (n, len) in [(128, 5), (64, 6), (32, 7), (16, 8), (8, 9), (4, 10), (1, 11), (1, 13), (1, 15)] {
            tails.extend(std::iter::repeat_n(len, n));
        }
        // Every value once, and 255, which has no run, twice.
        let mut noise = (0..256u32).map(|i| (i * 167 + 3) as u8).chain([255]);
        let mut o: Vec<u8> = noise.by_ref().take(8).collect();
        let mut v = 0;
        let mut run = |o: &mut Vec<u8>, copies: usize| {
            o.extend(std::iter::repeat_n(v as u8, 1 + 258 * copies + tails[v]));
            v += 1;
            v
        };
        for (f, copies) in [124, 124, 8].into_iter().enumerate() {
            let edge = 32768 * (f + 1);
            let mut next = run(&mut o, copies);
            while next < tails.len() && (f == 2 || o.len() + 1 + tails[next] + 20 <= edge) {
                next = run(&mut o, 0);
            }
            if f < 2 {
                o.extend(noise.by_ref().take(edge + 3 - o.len()));
            }
        }
        o.extend(noise);
        o
    }

    #[test]
    fn one_length_256_codes_inflate() {
        let input = one_length_256_codes();
        for level in [-1, 1, 2, 3, 4, 5, 6, 7, 8, 9] {
            let z = compress(&input, level, dfZlib).unwrap();
            assert_eq!(miniz_oxide::inflate::decompress_to_vec_zlib(&z).unwrap(), input, "level {level}");
            let capped = crate::common::inflate_bound::zlib_inflate_capped(&z, input.len() as isize, 0);
            assert_eq!(capped.unwrap(), input, "level {level}");
            // zippy 0.10.20 with its count widened to u16; as released it
            // writes 874 bytes that fail their Adler-32.
            assert_eq!((z.len(), fnv64(&z)), (874, 0x0997E173653C6D4E), "level {level}");
        }
    }

    #[test]
    fn deflate_is_zlib_without_its_wrapper() {
        let mut r = Rng(2);
        let input = mixed(&mut r, 50_000);
        for level in [-2, -1, 0, 1, 6, 9] {
            let z = compress(&input, level, dfZlib).unwrap();
            let d = compress(&input, level, dfDeflate).unwrap();
            assert_eq!(&z[2..z.len() - 4], &d[..]);
            assert_eq!(miniz_oxide::inflate::decompress_to_vec(&d).unwrap(), input);
        }
        assert!(compress(&input, 10, dfZlib).is_err());
        assert!(compress(&input, -3, dfZlib).is_err());
        assert!(compress(&input, 1, dfGzip).is_err());
    }

    #[test]
    fn adler32_is_zlibs() {
        fn plain(src: &[u8]) -> u32 {
            let (mut a, mut b) = (1u32, 0u32);
            for &c in src {
                a = (a + c as u32) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16) | a
        }
        let mut r = Rng(3);
        let ff = vec![0xFFu8; 20_000];
        let noise: Vec<u8> = (0..20_000).map(|_| r.next() as u8).collect();
        for n in [0, 1, 15, 16, 17, 5551, 5552, 5553, 5552 * 2 + 31, 20_000] {
            assert_eq!(adler32::adler32(&ff[..n]), plain(&ff[..n]));
            assert_eq!(adler32::adler32(&noise[..n]), plain(&noise[..n]));
        }
    }
}
