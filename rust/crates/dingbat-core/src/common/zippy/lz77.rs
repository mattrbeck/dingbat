//! Port of zippy/lz77.nim.

use super::internal::*;

const HASH_BITS: u32 = 17;
const HASH_SIZE: usize = 1 << HASH_BITS;

// PORT: the templates addLiteral / addCopy / hash4 / updateChain are fns
// taking what they captured.
#[inline(always)]
fn add_literal(
    encoding: &mut Vec<u16>,
    ep: &mut isize,
    metadata: &mut BlockMetadata,
    src: &[u8],
    start: isize,
    length: isize,
) {
    for &c in &src[start as usize..(start + length) as usize] {
        metadata.lit_len_freq[c as usize] += 1;
    }

    metadata.num_literals += length;

    let mut remaining = length;
    while remaining > 0 {
        if *ep + 1 > encoding.len() as isize {
            let n = (encoding.len() * 2).max(2);
            encoding.resize(n, 0);
        }

        let added = remaining.min((1 << 15) - 1);
        encoding[*ep as usize] = added as u16;
        *ep += 1;
        remaining -= added;
    }
}

#[inline(always)]
fn add_copy(encoding: &mut Vec<u16>, ep: &mut isize, metadata: &mut BlockMetadata, offset: isize, length: isize) {
    if *ep + 3 > encoding.len() as isize {
        let n = (encoding.len() as isize * 2).max(*ep + 3);
        encoding.resize(n as usize, 0);
    }

    let length_index = BASE_LENGTH_INDICES[(length - BASE_MATCH_LEN) as usize] as u16;
    let dist_index = distance_code_index((offset - 1) as u16);
    metadata.lit_len_freq[(length_index as isize + FIRST_LENGTH_CODE_INDEX) as usize] += 1;
    metadata.distance_freq[dist_index as usize] += 1;

    // The length and dist indices are packed into this value with the highest
    // bit set as a flag to indicate this starts a run.
    let e = *ep as usize;
    encoding[e] = ((length_index << 8) | dist_index) | (1 << 15);
    encoding[e + 1] = offset as u16;
    encoding[e + 2] = length as u16;
    *ep += 3;
}

#[inline(always)]
fn hash4(src: &[u8], start: isize) -> u32 {
    (read32(src, start) * 0x1e35a7bd) >> (32 - HASH_BITS)
}

pub fn encode_lz77(
    encoding: &mut Vec<u16>,
    ep: &mut isize,
    config: CompressionConfig,
    metadata: &mut BlockMetadata,
    src: &[u8],
    block_start: isize,
    block_len: isize,
) {
    metadata.lit_len_freq[256] = 1; // Alway 1 end-of-block symbol

    if MIN_MATCH_LEN >= block_len {
        add_literal(encoding, ep, metadata, src, block_start, block_len);
        return;
    }

    let mut pos = block_start;
    let mut literal_len: isize = 0;
    let mut hash: u32;
    let mut window_pos: u16;
    // PORT: fixed-size boxes, so the hash indexes head without a bounds check.
    let mut head: Box<[u16; HASH_SIZE]> = vec![0u16; HASH_SIZE].try_into().unwrap(); // hash -> pos
    let mut chain: Box<[u16; MAX_WINDOW_SIZE as usize]> = vec![0u16; MAX_WINDOW_SIZE as usize].try_into().unwrap(); // pos a -> pos b

    while pos < block_start + block_len {
        if pos + MIN_MATCH_LEN >= block_start + block_len {
            add_literal(encoding, ep, metadata, src, pos - literal_len, block_start + block_len - pos + literal_len);
            break;
        }

        window_pos = ((pos - block_start) & (MAX_WINDOW_SIZE - 1)) as u16;

        hash = hash4(src, pos);
        chain[window_pos as usize] = head[hash as usize];
        head[hash as usize] = window_pos;

        let mut hash_pos = chain[window_pos as usize];
        let limit = (block_start + block_len).min(pos + MAX_MATCH_LEN);
        let mut tries = config.chain;
        let mut prev_offset: isize = 0;
        let mut longest_match_offset: isize = 0;
        let mut longest_match_len: isize = 0;
        while tries > 0 && hash_pos != 0 {
            tries -= 1;

            let offset: isize = if hash_pos <= window_pos {
                (window_pos - hash_pos) as isize
            } else {
                (window_pos - hash_pos + MAX_WINDOW_SIZE as u16) as isize
            };

            if offset <= 0 || offset < prev_offset {
                break;
            }

            prev_offset = offset;

            let match_len = determine_match_length(src, pos - offset, pos, limit);
            if match_len > longest_match_len {
                if match_len >= config.good {
                    tries >>= 2;
                }
                longest_match_len = match_len;
                longest_match_offset = offset;
            }

            if longest_match_len >= config.nice || hash_pos == chain[hash_pos as usize] {
                break;
            }

            hash_pos = chain[hash_pos as usize];
        }

        if longest_match_len > MIN_MATCH_LEN {
            if literal_len > 0 {
                add_literal(encoding, ep, metadata, src, pos - literal_len, literal_len);
                literal_len = 0;
            }

            add_copy(encoding, ep, metadata, longest_match_offset, longest_match_len);

            for _ in 1..longest_match_len {
                pos += 1;
                window_pos = (pos & (MAX_WINDOW_SIZE - 1)) as u16;
                if pos + MIN_MATCH_LEN < block_start + block_len {
                    hash = hash4(src, pos);
                    chain[window_pos as usize] = head[hash as usize];
                    head[hash as usize] = window_pos;
                }
            }
        } else {
            literal_len += 1;
        }

        pos += 1;
    }
}
