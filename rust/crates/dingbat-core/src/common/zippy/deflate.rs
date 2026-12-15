//! Port of zippy/deflate.nim.

use super::ZippyError;
use super::bitstreams::BitStreamWriter;
use super::internal::*;
use super::lz77::encode_lz77;
use super::snappy::encode_snappy;

// PORT: `Node = ref object` lives in an arena; `left`/`right` and the heap
// and `nodes` seqs hold indices into it. NIL stands for a nil ref.
const NIL: usize = usize::MAX;

#[derive(Clone, Copy)]
struct Node {
    symbol: isize,
    freq: isize,
    left: usize,
    right: usize,
}

// PORT: Nim's std/heapqueue (push, pop, siftup, siftdownToBottom) over
// arena indices, ordered by `<` on freq, so equal freqs come out as Nim's do.
struct HeapQueue {
    data: Vec<usize>,
}

impl HeapQueue {
    #[inline]
    fn heap_cmp(arena: &[Node], x: usize, y: usize) -> bool {
        arena[x].freq < arena[y].freq
    }

    fn siftup(&mut self, arena: &[Node], startpos: usize, p: usize) {
        let mut pos = p;
        let newitem = self.data[pos];
        // Follow the path to the root, moving parents down until finding a place
        // newitem fits.
        while pos > startpos {
            let parentpos = (pos - 1) >> 1;
            let parent = self.data[parentpos];
            if Self::heap_cmp(arena, newitem, parent) {
                self.data[pos] = parent;
                pos = parentpos;
            } else {
                break;
            }
        }
        self.data[pos] = newitem;
    }

    fn siftdown_to_bottom(&mut self, arena: &[Node], p: usize) {
        let endpos = self.data.len();
        let mut pos = p;
        let startpos = pos;
        let newitem = self.data[pos];
        let mut childpos = 2 * pos + 1;
        while childpos < endpos {
            let rightpos = childpos + 1;
            if rightpos < endpos && !Self::heap_cmp(arena, self.data[childpos], self.data[rightpos]) {
                childpos = rightpos;
            }
            self.data[pos] = self.data[childpos];
            pos = childpos;
            childpos = 2 * pos + 1;
        }
        self.data[pos] = newitem;
        self.siftup(arena, startpos, pos);
    }

    fn push(&mut self, arena: &[Node], item: usize) {
        self.data.push(item);
        let n = self.data.len() - 1;
        self.siftup(arena, 0, n);
    }

    fn pop(&mut self, arena: &[Node]) -> usize {
        let lastelt = self.data.pop().unwrap();
        if !self.data.is_empty() {
            let result = self.data[0];
            self.data[0] = lastelt;
            self.siftdown_to_bottom(arena, 0);
            result
        } else {
            lastelt
        }
    }
}

fn visit(arena: &mut [Node], node: usize, level: isize, needs_length_limiting: &mut bool, code_length_limit: isize) {
    if arena[node].symbol == -1 {
        let (left, right) = (arena[node].left, arena[node].right);
        visit(arena, left, level + 1, needs_length_limiting, code_length_limit);
        visit(arena, right, level + 1, needs_length_limiting, code_length_limit);
    } else {
        arena[node].freq = level; // Re-use freq for level
        if level > code_length_limit {
            *needs_length_limiting = true;
        }
    }
}

fn build_tree(arena: &mut Vec<Node>, nodes: &[usize], code_length_limit: isize) -> bool {
    let mut result = false;
    let mut heap = HeapQueue { data: Vec::with_capacity(nodes.len()) };
    for &node in nodes {
        heap.push(arena, node);
    }

    while heap.data.len() >= 2 {
        let left = heap.pop(arena);
        let right = heap.pop(arena);
        let freq = arena[left].freq + arena[right].freq;
        arena.push(Node { symbol: -1, freq, left, right });
        let node = arena.len() - 1;
        heap.push(arena, node);
    }

    let root = heap.data[0];
    visit(arena, root, 0, &mut result, code_length_limit);
    result
}

fn quick_sort(arena: &[Node], a: &mut [usize], inl: isize, inr: isize) {
    let mut r = inr;
    let mut l = inl;
    let n = r - l + 1;
    if n < 2 {
        return;
    }
    let p = arena[a[(l + 3 * n / 4) as usize]].freq;
    while l <= r {
        if arena[a[l as usize]].freq < p {
            l += 1;
        } else if arena[a[r as usize]].freq > p {
            r -= 1;
        } else {
            a.swap(l as usize, r as usize);
            l += 1;
            r -= 1;
        }
    }
    quick_sort(arena, a, inl, r);
    quick_sort(arena, a, l, inr);
}

fn huffman_codes(frequencies: &[u32], min_codes: isize, code_length_limit: isize) -> (Vec<u16>, Vec<u8>) {
    // https://en.wikipedia.org/wiki/Huffman_coding#Length-limited_Huffman_coding
    // https://en.wikipedia.org/wiki/Canonical_Huffman_code
    // https://create.stephan-brumme.com/length-limited-prefix-codes/

    let mut highest_symbol: isize = 0;
    let mut num_symbols_used: isize = 0;
    for (symbol, &freq) in frequencies.iter().enumerate() {
        if freq > 0 {
            highest_symbol = symbol as isize;
            num_symbols_used += 1;
        }
    }

    let num_codes = highest_symbol.max(min_codes) + 1;
    let mut codes = vec![0u16; num_codes as usize];
    let mut code_lens = vec![0u8; num_codes as usize];

    if num_symbols_used == 0 {
        code_lens[0] = 1;
        code_lens[1] = 1;
    } else if num_symbols_used == 1 {
        for (i, &freq) in frequencies.iter().enumerate() {
            if freq != 0 {
                code_lens[i] = 1;
                if i == 0 {
                    code_lens[1] = 1;
                } else {
                    code_lens[0] = 1;
                }
                break;
            }
        }
    } else {
        let mut arena: Vec<Node> = Vec::with_capacity(2 * num_symbols_used as usize);
        let mut nodes: Vec<usize> = Vec::with_capacity(num_symbols_used as usize);
        for (symbol, &freq) in frequencies.iter().enumerate() {
            if freq > 0 {
                arena.push(Node { symbol: symbol as isize, freq: freq as isize, left: NIL, right: NIL });
                nodes.push(arena.len() - 1);
            }
        }

        let needs_length_limiting = build_tree(&mut arena, &nodes, code_length_limit);
        if needs_length_limiting {
            let mut longest_code: isize = 0;
            for &node in &nodes {
                longest_code = longest_code.max(arena[node].freq);
            }

            let mut histogram = vec![0isize; (longest_code + 1) as usize];
            for &node in &nodes {
                histogram[arena[node].freq as usize] += 1;
            }

            let mut i = longest_code;
            while i > code_length_limit {
                if histogram[i as usize] == 0 {
                    i -= 1;
                    continue;
                }

                let mut j = i - 2;
                while j > 0 && histogram[j as usize] == 0 {
                    j -= 1;
                }

                histogram[i as usize] -= 2;
                histogram[(i - 1) as usize] += 1;

                histogram[(j + 1) as usize] += 2;
                histogram[j as usize] -= 1;
            }

            let high = nodes.len() as isize - 1;
            quick_sort(&arena, &mut nodes, 0, high);

            let mut code_len: usize = 1;
            for &node in &nodes {
                while histogram[code_len] == 0 {
                    code_len += 1;
                    continue;
                }
                arena[node].freq = code_len as isize;
                histogram[code_len] -= 1;
            }
        }

        for &node in &nodes {
            code_lens[arena[node].symbol as usize] = arena[node].freq as u8;
        }
    }

    // PORT: u16 where zippy has u8, which 256 codes of one length wrap (the
    // literal/length alphabet has 286); the longer codes then overlap them and
    // nothing inflates the stream. Below 256 the codes are zippy's.
    let mut histogram = [0u16; MAX_CODE_LENGTH + 1];
    for &l in &code_lens {
        histogram[l as usize] += 1;
    }
    histogram[0] = 0;

    let mut next_code = [0u16; MAX_CODE_LENGTH + 1];
    for i in 1..=MAX_CODE_LENGTH {
        next_code[i] = (next_code[i - 1] + histogram[i - 1]) << 1;
    }

    // Convert to canonical codes (+ reversed)
    for i in 0..codes.len() {
        if code_lens[i] != 0 {
            codes[i] = next_code[code_lens[i] as usize].reverse_bits() >> (16u8 - code_lens[i]);
            next_code[code_lens[i] as usize] += 1;
        }
    }

    (codes, code_lens)
}

fn encode_all_literals(
    encoding: &mut Vec<u16>,
    ep: &mut isize,
    metadata: &mut BlockMetadata,
    src: &[u8],
    start: isize,
    len: isize,
) {
    for i in 0..len {
        metadata.lit_len_freq[src[(start + i) as usize] as usize] += 1;
    }

    let a = len / MAX_LITERAL_LENGTH;
    let b = len % MAX_LITERAL_LENGTH;
    let c = a + if b > 0 { 1 } else { 0 };
    if *ep + c > encoding.len() as isize {
        encoding.resize((*ep + c) as usize, 0);
    }
    for _ in 0..a {
        encoding[*ep as usize] = MAX_LITERAL_LENGTH as u16;
        *ep += 1;
    }
    if b > 0 {
        encoding[*ep as usize] = b as u16;
        *ep += 1;
    }

    metadata.lit_len_freq[256] = 1; // Alway 1 end-of-block symbol
    metadata.num_literals = len;
}

fn add_no_compression_block(
    b: &mut BitStreamWriter,
    dst: &mut Vec<u8>,
    src: &[u8],
    block_start: isize,
    block_len: isize,
    final_block: bool,
) -> Result<(), ZippyError> {
    let uncompressed_block_count = ((block_len + MAX_UNCOMPRESSED_BLOCK_SIZE - 1) / MAX_UNCOMPRESSED_BLOCK_SIZE).max(1);
    for block_num in 0..uncompressed_block_count {
        let uncompressed_final_block = block_num == (uncompressed_block_count - 1);
        let uncompressed_block_start = block_start + block_num * MAX_UNCOMPRESSED_BLOCK_SIZE;
        let uncompressed_block_len =
            (block_start + block_len - uncompressed_block_start).min(MAX_UNCOMPRESSED_BLOCK_SIZE);

        b.add_bits(dst, if final_block && uncompressed_final_block { 1 } else { 0 }, 1);
        b.add_bits(dst, 0, 2);
        b.skip_remaining_bits_in_current_byte();
        b.add_bits(dst, uncompressed_block_len as u16 as u32, 16);
        b.add_bits(dst, (MAX_UNCOMPRESSED_BLOCK_SIZE - uncompressed_block_len) as u16 as u32, 16);
        if uncompressed_block_len > 0 {
            b.add_bytes(dst, src, uncompressed_block_start, uncompressed_block_len)?;
        }
    }
    Ok(())
}

pub fn deflate(dst: &mut Vec<u8>, src: &[u8], level: isize) -> Result<(), ZippyError> {
    let len = src.len() as isize;
    if !(-2..=9).contains(&level) {
        return Err(ZippyError::new(&format!("Invalid compression level {level}")));
    }

    let mut b = BitStreamWriter { pos: dst.len() as isize, bit_pos: 0 };

    if level == 0 {
        let block_count = ((len + MAX_UNCOMPRESSED_BLOCK_SIZE - 1) / MAX_UNCOMPRESSED_BLOCK_SIZE).max(1);
        for block_num in 0..block_count {
            let final_block = block_num == (block_count - 1);
            let block_start = block_num * MAX_UNCOMPRESSED_BLOCK_SIZE;
            let block_len = (len - block_start).min(MAX_UNCOMPRESSED_BLOCK_SIZE);
            add_no_compression_block(&mut b, dst, src, block_start, block_len, final_block)?;
        }
        dst.resize(b.pos as usize, 0);
        return Ok(());
    }

    let block_count = ((len + MAX_BLOCK_SIZE - 1) / MAX_BLOCK_SIZE).max(1);

    let mut encoding: Vec<u16> = Vec::new();
    let mut encoding_len: isize;
    for block_num in 0..block_count {
        let block_start = block_num * MAX_BLOCK_SIZE;
        let block_len = (len - block_start).min(MAX_BLOCK_SIZE);
        let final_block = block_num == (block_count - 1);

        encoding_len = 0;

        let mut metadata = BlockMetadata::default();

        match level {
            -2 => encode_all_literals(&mut encoding, &mut encoding_len, &mut metadata, src, block_start, block_len),
            1 => encode_snappy(&mut encoding, &mut encoding_len, &mut metadata, src, block_start, block_len),
            _ => {
                // -1 or [2, 9]
                encode_lz77(
                    &mut encoding,
                    &mut encoding_len,
                    CONFIGURATION_TABLE[if level == -1 { 6 } else { level as usize }],
                    &mut metadata,
                    src,
                    block_start,
                    block_len,
                )
            }
        }

        // If encoding returned almost all literals then write uncompressed.
        if level != -2 && metadata.num_literals >= (block_len as f32 * 0.98f32) as isize {
            add_no_compression_block(&mut b, dst, src, block_start, block_len, final_block)?;
            continue;
        }

        let use_fixed_codes = level <= 6 && block_len <= 2048;
        let lit_len_owned;
        let distance_owned;
        let (lit_len_codes, lit_len_code_lengths, distance_codes, distance_code_lengths): (
            &[u16],
            &[u8],
            &[u16],
            &[u8],
        ) = if use_fixed_codes {
            (&FIXED_LIT_LEN_CODES, &FIXED_LIT_LEN_CODE_LENGTHS, &FIXED_DISTANCE_CODES, &FIXED_DISTANCE_CODE_LENGTHS)
        } else {
            lit_len_owned = huffman_codes(&metadata.lit_len_freq, 257, MAX_CODE_LENGTH as isize);
            distance_owned = huffman_codes(&metadata.distance_freq, 2, MAX_CODE_LENGTH as isize);
            (&lit_len_owned.0, &lit_len_owned.1, &distance_owned.0, &distance_owned.1)
        };

        if use_fixed_codes {
            b.add_bits(dst, if final_block { 1 } else { 0 }, 1);
            b.add_bits(dst, 1, 2); // Fixed Huffman codes
        } else {
            let mut code_lengths = [0u8; MAX_LIT_LEN_CODES + MAX_DISTANCE_CODES];
            let num_codes = lit_len_codes.len() + distance_codes.len();
            {
                let mut cli = 0;
                for &l in lit_len_code_lengths.iter().take(lit_len_codes.len()) {
                    code_lengths[cli] = l;
                    cli += 1;
                }
                for &l in distance_code_lengths.iter().take(distance_codes.len()) {
                    code_lengths[cli] = l;
                    cli += 1;
                }
            }

            let mut code_lengths_rle: Vec<u8> = Vec::new();
            {
                let mut i: usize = 0;
                while i < num_codes {
                    let mut repeat_count: usize = 0;
                    while i + repeat_count + 1 < num_codes && code_lengths[i + repeat_count + 1] == code_lengths[i] {
                        repeat_count += 1;
                    }

                    if code_lengths[i] == 0 && repeat_count >= 2 {
                        repeat_count += 1; // Initial zero
                        if repeat_count <= 10 {
                            code_lengths_rle.push(17);
                            code_lengths_rle.push(repeat_count as u8 - 3);
                        } else {
                            repeat_count = repeat_count.min(138); // Max of 138 zeros for code 18
                            code_lengths_rle.push(18);
                            code_lengths_rle.push(repeat_count as u8 - 11);
                        }
                        i += repeat_count - 1;
                    } else if repeat_count >= 3 {
                        // Repeat code for non-zero, must be >= 3 times
                        let a = repeat_count / 6;
                        let b = repeat_count % 6;
                        code_lengths_rle.push(code_lengths[i]);
                        for _ in 0..a {
                            code_lengths_rle.push(16);
                            code_lengths_rle.push(3);
                        }
                        if b >= 3 {
                            code_lengths_rle.push(16);
                            code_lengths_rle.push(b as u8 - 3);
                        } else {
                            repeat_count -= b;
                        }
                        i += repeat_count;
                    } else {
                        code_lengths_rle.push(code_lengths[i]);
                    }
                    i += 1;
                }
            }

            let mut cl_freq = [0u32; 19];
            {
                let mut i = 0;
                while i < code_lengths_rle.len() {
                    cl_freq[code_lengths_rle[i] as usize] += 1;
                    // Skip the number of times codes are repeated
                    if code_lengths_rle[i] >= 16 {
                        i += 1;
                    }
                    i += 1;
                }
            }

            let (cl_codes, cl_code_lengths) = huffman_codes(&cl_freq, cl_freq.len() as isize, 7);

            let mut clcl_ordered = [0u16; 19];
            for i in 0..clcl_ordered.len() {
                clcl_ordered[i] = cl_code_lengths[CLCL_ORDER[i] as usize] as u16;
            }

            let mut hclen = clcl_ordered.len();
            // PORT: zippy tests the array's length, not hclen, here.
            while clcl_ordered[hclen - 1] == 0 && clcl_ordered.len() > 4 {
                hclen -= 1;
            }
            hclen -= 4;

            let hlit = lit_len_codes.len() as isize - FIRST_LENGTH_CODE_INDEX;
            let hdist = distance_codes.len() as isize - 1;

            b.add_bits(dst, if final_block { 1 } else { 0 }, 1);
            b.add_bits(dst, 2, 2); // Dynamic Huffman codes

            b.add_bits(dst, hlit as u32, 5);
            b.add_bits(dst, hdist as u32, 5);
            b.add_bits(dst, hclen as u32, 4);

            for &l in clcl_ordered.iter().take(hclen + 4) {
                b.add_bits(dst, l as u32, 3);
            }

            {
                let mut i = 0;
                while i < code_lengths_rle.len() {
                    let symbol = code_lengths_rle[i] as usize;
                    b.add_bits(dst, cl_codes[symbol] as u32, cl_code_lengths[symbol] as isize);
                    i += 1;
                    if symbol == 16 {
                        b.add_bits(dst, code_lengths_rle[i] as u32, 2);
                        i += 1;
                    } else if symbol == 17 {
                        b.add_bits(dst, code_lengths_rle[i] as u32, 3);
                        i += 1;
                    } else if symbol == 18 {
                        b.add_bits(dst, code_lengths_rle[i] as u32, 7);
                        i += 1;
                    }
                }
            }
        }

        {
            // PORT: the literals' codes as arrays, so a byte indexes them unchecked.
            let literal_codes: &[u16; 256] = lit_len_codes[..256].try_into().unwrap();
            let literal_code_lengths: &[u8; 256] = lit_len_code_lengths[..256].try_into().unwrap();
            let mut src_pos = block_start;
            let mut enc_pos: isize = 0;
            while enc_pos < encoding_len {
                if (encoding[enc_pos as usize] & (1 << 15)) != 0 {
                    let e = enc_pos as usize;
                    let value = encoding[e];
                    let offset = encoding[e + 1];
                    let length = encoding[e + 2];
                    let length_index = ((value >> 8) & (u8::MAX >> 1) as u16) as usize;
                    let distance_index = (value & u8::MAX as u16) as usize;
                    let length_extra_bits = BASE_LENGTHS_EXTRA_BITS[length_index] as isize;
                    let length_extra = length - BASE_LENGTHS[length_index];
                    let distance_extra_bits = BASE_DISTANCE_EXTRA_BITS[distance_index] as isize;
                    let distance_extra = offset - BASE_DISTANCES[distance_index];

                    enc_pos += 3;
                    src_pos += length as isize;

                    let mut buf = lit_len_codes[length_index + 257] as u64;
                    let mut bit_len = lit_len_code_lengths[length_index + 257] as isize;
                    buf |= (length_extra as u64) << bit_len;
                    bit_len += length_extra_bits;

                    buf |= (distance_codes[distance_index] as u64) << bit_len;
                    bit_len += distance_code_lengths[distance_index] as isize;
                    buf |= (distance_extra as u64) << bit_len;
                    bit_len += distance_extra_bits;

                    let first_add_len = bit_len.min(32);
                    b.add_bits(dst, buf as u32, first_add_len);
                    buf >>= first_add_len;
                    bit_len -= first_add_len;

                    if bit_len > 0 {
                        b.add_bits(dst, buf as u32, bit_len);
                    }
                } else {
                    let literals_length = encoding[enc_pos as usize] as isize;
                    enc_pos += 1;

                    let mut buf: u32 = 0;
                    let mut bit_len: isize = 0;
                    let run = &src[src_pos as usize..(src_pos + literals_length) as usize];
                    for &c in run {
                        let code_length = literal_code_lengths[c as usize] as isize;
                        if bit_len + code_length > 32 {
                            // Flush
                            b.add_bits(dst, buf, bit_len);
                            buf = 0;
                            bit_len = 0;
                        }
                        buf |= (literal_codes[c as usize] as u32) << bit_len;
                        bit_len += code_length;
                    }
                    src_pos += literals_length;

                    if bit_len > 0 {
                        b.add_bits(dst, buf, bit_len);
                    }
                }
            }

            if enc_pos != encoding_len {
                return Err(fail_uncompress());
            }

            debug_assert!(src_pos == block_start + block_len);
        }

        if lit_len_code_lengths[256] == 0 {
            return Err(fail_compress());
        }

        b.add_bits(dst, lit_len_codes[256] as u32, lit_len_code_lengths[256] as isize); // End of block
    }

    b.skip_remaining_bits_in_current_byte();
    dst.resize(b.pos as usize, 0);
    Ok(())
}
