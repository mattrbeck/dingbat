//! Port of zippy/snappy.nim: Snappy's match finder, zippy's BestSpeed.
//! The method is Google's Snappy (Copyright 2011, Google Inc., BSD-3-Clause;
//! the licence text is in THIRD_PARTY_NOTICES.md).

use super::internal::*;

const MAX_COMPRESS_TABLE_SIZE: usize = 1 << 14;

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
fn uint32_at_offset(v: u64, offset: isize) -> u32 {
    ((v >> (8 * offset)) & 0xffffffff) as u32
}

// PORT: the templates addLiteral / addCopy / emitRemainder / hash are fns or
// inlined; `compress_table` is the caller's.
fn encode_fragment(
    encoding: &mut Vec<u16>,
    metadata: &mut BlockMetadata,
    src: &[u8],
    ep: &mut isize,
    start: isize,
    bytes_to_read: isize,
    compress_table: &mut [u16; MAX_COMPRESS_TABLE_SIZE],
) {
    let ip_end = start + bytes_to_read;
    let mut ip = start;
    let mut next_emit = ip;
    let mut table_size: isize = 256;
    let mut shift: u32 = 24;

    while table_size < compress_table.len() as isize && table_size < bytes_to_read {
        table_size <<= 1;
        shift -= 1;
    }

    compress_table[..table_size as usize].fill(0);

    let hash = |v: u32| -> usize { ((v * 0x1e35a7bd) >> shift) as usize };

    if bytes_to_read >= 15 {
        let ip_limit = start + bytes_to_read - 15;
        ip += 1;

        let mut next_hash = hash(read32(src, ip));
        loop {
            let mut skip_bytes: isize = 32;
            let mut next_ip = ip;
            let mut candidate: isize;
            loop {
                ip = next_ip;
                let h = next_hash;
                let bytes_between_hash_lookups = skip_bytes >> 5;
                skip_bytes += 1;
                next_ip = ip + bytes_between_hash_lookups;
                if next_ip > ip_limit {
                    if next_emit < ip_end {
                        add_literal(encoding, ep, metadata, src, next_emit, ip_end - next_emit);
                    }
                    return;
                }
                next_hash = hash(read32(src, next_ip));
                candidate = start + compress_table[h] as isize;
                compress_table[h] = (ip - start) as u16;

                if read32(src, ip) == read32(src, candidate) {
                    break;
                }
            }

            add_literal(encoding, ep, metadata, src, next_emit, ip - next_emit);

            let mut input_bytes: u64;
            let mut candidate_bytes: u32;
            loop {
                let limit = ip_end.min(ip + MAX_MATCH_LEN);
                let matched = 4 + determine_match_length(src, candidate + 4, ip + 4, limit);
                let offset = ip - candidate;
                ip += matched;
                add_copy(encoding, ep, metadata, offset, matched);

                let insert_tail = ip - 1;
                next_emit = ip;
                if ip >= ip_limit {
                    if next_emit < ip_end {
                        add_literal(encoding, ep, metadata, src, next_emit, ip_end - next_emit);
                    }
                    return;
                }
                input_bytes = read64(src, insert_tail);
                let prev_hash = hash(uint32_at_offset(input_bytes, 0));
                let cur_hash = hash(uint32_at_offset(input_bytes, 1));
                compress_table[prev_hash] = (ip - start - 1) as u16;
                candidate = start + compress_table[cur_hash] as isize;
                candidate_bytes = read32(src, candidate);
                compress_table[cur_hash] = (ip - start) as u16;

                if uint32_at_offset(input_bytes, 1) != candidate_bytes {
                    break;
                }
            }

            next_hash = hash(uint32_at_offset(input_bytes, 2));
            ip += 1;
        }
    }

    if next_emit < ip_end {
        add_literal(encoding, ep, metadata, src, next_emit, ip_end - next_emit);
    }
}

pub fn encode_snappy(
    encoding: &mut Vec<u16>,
    ep: &mut isize,
    metadata: &mut BlockMetadata,
    src: &[u8],
    block_start: isize,
    block_len: isize,
) {
    metadata.lit_len_freq[256] = 1; // Alway 1 end-of-block symbol

    let mut pos = block_start;
    // PORT: on the heap (32 KiB; the Nim's is on the stack).
    let mut compress_table = Box::new([0u16; MAX_COMPRESS_TABLE_SIZE]);
    while pos < block_start + block_len {
        let fragment_size = block_start + block_len - pos;
        let bytes_to_read = fragment_size.min(MAX_WINDOW_SIZE);
        encode_fragment(encoding, metadata, src, ep, pos, bytes_to_read, &mut compress_table);
        pos += bytes_to_read;
    }
}
