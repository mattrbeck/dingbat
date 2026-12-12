//! Port of zippy/internal.nim: the tables and helpers the deflate encoder
//! uses (the archive and path helpers are not ported).

use super::ZippyError;

pub const MAX_CODE_LENGTH: usize = 15;
pub const MAX_LIT_LEN_CODES: usize = 286;
pub const MAX_DISTANCE_CODES: usize = 30;
pub const MAX_FIXED_LIT_LEN_CODES: usize = 288;
pub const MAX_WINDOW_SIZE: isize = 32768;
pub const MAX_UNCOMPRESSED_BLOCK_SIZE: isize = 65535;
pub const MAX_BLOCK_SIZE: isize = 4194304;
pub const FIRST_LENGTH_CODE_INDEX: isize = 257;
pub const BASE_MATCH_LEN: isize = 3;
pub const MIN_MATCH_LEN: isize = 4;
pub const MAX_MATCH_LEN: isize = 258;

// The uint16 high bit of a run-length encoding marks an offset and length.
pub const MAX_LITERAL_LENGTH: isize = (u16::MAX >> 1) as isize;

pub const BASE_LENGTHS: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, // 257 - 264
    11, 13, 15, 17, // 265 - 268
    19, 23, 27, 31, // 269 - 273
    35, 43, 51, 59, // 274 - 276
    67, 83, 99, 115, // 278 - 280
    131, 163, 195, 227, // 281 - 284
    258, // 285
];

pub const BASE_LENGTHS_EXTRA_BITS: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, // 257 - 264
    1, 1, 1, 1, // 265 - 268
    2, 2, 2, 2, // 269 - 273
    3, 3, 3, 3, // 274 - 276
    4, 4, 4, 4, // 278 - 280
    5, 5, 5, 5, // 281 - 284
    0, // 285
];

pub const BASE_LENGTH_INDICES: [u8; 256] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15, 15,
    16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 18, 18, 19, 19, 19, 19, 19,
    19, 19, 19, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21,
    21, 21, 21, 21, 21, 21, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
    24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26,
    26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27,
    27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 28,
];

pub const BASE_DISTANCES: [u16; 30] = [
    1, 2, 3, 4, // 0-3
    5, 7, // 4-5
    9, 13, // 6-7
    17, 25, // 8-9
    33, 49, // 10-11
    65, 97, // 12-13
    129, 193, // 14-15
    257, 385, // 16-17
    513, 769, // 18-19
    1025, 1537, // 20-21
    2049, 3073, // 22-23
    4097, 6145, // 24-25
    8193, 12289, // 26-27
    16385, 24577, // 28-29
];

pub const BASE_DISTANCE_EXTRA_BITS: [u8; 30] = [
    0, 0, 0, 0, // 0-3
    1, 1, // 4-5
    2, 2, // 6-7
    3, 3, // 8-9
    4, 4, // 10-11
    5, 5, // 12-13
    6, 6, // 14-15
    7, 7, // 16-17
    8, 8, // 18-19
    9, 9, // 20-21
    10, 10, // 22-23
    11, 11, // 24-25
    12, 12, // 26-27
    13, 13, // 28-29
];

pub const CLCL_ORDER: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

#[derive(Clone, Copy, Default)]
pub struct CompressionConfig {
    pub good: isize,
    pub lazy: isize,
    pub nice: isize,
    pub chain: isize,
}

#[derive(Clone)]
pub struct BlockMetadata {
    pub lit_len_freq: [u32; MAX_LIT_LEN_CODES],
    pub distance_freq: [u32; MAX_DISTANCE_CODES],
    pub num_literals: isize,
}

impl Default for BlockMetadata {
    fn default() -> Self {
        BlockMetadata { lit_len_freq: [0; MAX_LIT_LEN_CODES], distance_freq: [0; MAX_DISTANCE_CODES], num_literals: 0 }
    }
}

// PORT: a const fn over arrays (Nim builds these consts from seqs at compile time).
const fn make_codes<const N: usize>(lengths: &[u8; N]) -> [u16; N] {
    let mut result = [0u16; N];

    let mut length_counts = [0u8; 16];
    let mut i = 0;
    while i < N {
        length_counts[lengths[i] as usize] += 1;
        i += 1;
    }

    length_counts[0] = 0;

    let mut next_code = [0u16; 16];
    let mut i = 1;
    while i <= MAX_CODE_LENGTH {
        next_code[i] = (next_code[i - 1] + length_counts[i - 1] as u16) << 1;
        i += 1;
    }

    let mut i = 0;
    while i < N {
        if lengths[i] != 0 {
            result[i] = next_code[lengths[i] as usize].reverse_bits() >> (16u8 - lengths[i]);
            next_code[lengths[i] as usize] += 1;
        }
        i += 1;
    }
    result
}

pub const FIXED_LIT_LEN_CODE_LENGTHS: [u8; MAX_FIXED_LIT_LEN_CODES] = {
    let mut lengths = [0u8; MAX_FIXED_LIT_LEN_CODES];
    let mut i = 0;
    while i < lengths.len() {
        if i <= 143 {
            lengths[i] = 8;
        } else if i <= 255 {
            lengths[i] = 9;
        } else if i <= 279 {
            lengths[i] = 7;
        } else {
            lengths[i] = 8;
        }
        i += 1;
    }
    lengths
};

pub const FIXED_LIT_LEN_CODES: [u16; MAX_FIXED_LIT_LEN_CODES] = make_codes(&FIXED_LIT_LEN_CODE_LENGTHS);

pub const FIXED_DISTANCE_CODE_LENGTHS: [u8; MAX_DISTANCE_CODES] = [5; MAX_DISTANCE_CODES];

pub const FIXED_DISTANCE_CODES: [u16; MAX_DISTANCE_CODES] = make_codes(&FIXED_DISTANCE_CODE_LENGTHS);

const fn cc(good: isize, lazy: isize, nice: isize, chain: isize) -> CompressionConfig {
    CompressionConfig { good, lazy, nice, chain }
}

pub const CONFIGURATION_TABLE: [CompressionConfig; 10] = [
    // See https://github.com/madler/zlib/blob/master/deflate.c#L134
    cc(0, 0, 0, 0), // No compression
    cc(4, 4, 8, 4),
    cc(4, 5, 16, 8),
    cc(4, 6, 32, 32),
    cc(4, 4, 16, 16),
    cc(8, 16, 32, 32),
    cc(8, 16, 128, 128), // Default
    cc(8, 32, 256, 256),
    cc(32, 128, 258, 1024),
    cc(32, 258, 258, 4096), // Max compression
];

pub fn fail_uncompress() -> ZippyError {
    ZippyError::new("Invalid buffer, unable to uncompress")
}

pub fn fail_compress() -> ZippyError {
    ZippyError::new("Unexpected error while compressing")
}

// PORT: copyMem reads in the host's byte order; every target is little-endian.
#[inline(always)]
pub fn read32(src: &[u8], ip: isize) -> u32 {
    let ip = ip as usize;
    u32::from_le_bytes(src[ip..ip + 4].try_into().unwrap())
}

#[inline(always)]
pub fn read64(src: &[u8], ip: isize) -> u64 {
    let ip = ip as usize;
    u64::from_le_bytes(src[ip..ip + 8].try_into().unwrap())
}

#[inline(always)]
pub fn write64(dst: &mut [u8], op: isize, v: u64) {
    let op = op as usize;
    dst[op..op + 8].copy_from_slice(&v.to_le_bytes());
}

pub fn distance_code_index(value: u16) -> u16 {
    const DISTANCE_CODES: [u8; 256] = [
        0, 1, 2, 3, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 9, 10, 10, 10, 10,
        10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11,
        12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12,
        12, 12, 12, 12, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13,
        13, 13, 13, 13, 13, 13, 13, 13, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,
        14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,
        14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
        15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
        15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    ];

    if (value as usize) < DISTANCE_CODES.len() {
        DISTANCE_CODES[value as usize] as u16
    } else if ((value >> 7) as usize) < DISTANCE_CODES.len() {
        DISTANCE_CODES[(value >> 7) as usize] as u16 + 14
    } else {
        DISTANCE_CODES[(value >> 14) as usize] as u16 + 28
    }
}

// PORT: the two cursors are slices (a = src[s2 ..< limit], b the same
// length from s1), so the loops carry no bounds checks.
#[inline]
pub fn determine_match_length(src: &[u8], s1: isize, s2: isize, limit: isize) -> isize {
    let mut result: isize = 0;
    let a = &src[s2 as usize..limit as usize];
    let b = &src[s1 as usize..s1 as usize + a.len()];
    let mut a8 = a.chunks_exact(8);
    let mut b8 = b.chunks_exact(8);
    for (x, y) in (&mut a8).zip(&mut b8) {
        let x = u64::from_le_bytes(x.try_into().unwrap()) ^ u64::from_le_bytes(y.try_into().unwrap());
        if x != 0 {
            let matching_bits = x.trailing_zeros() as isize;
            result += matching_bits >> 3;
            return result;
        }
        result += 8;
    }
    for (x, y) in a8.remainder().iter().zip(b8.remainder()) {
        if x != y {
            return result;
        }
        result += 1;
    }
    result
}
