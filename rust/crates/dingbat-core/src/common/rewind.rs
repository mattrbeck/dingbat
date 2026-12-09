//! Rewind history: a bounded ring of packed XOR deltas between consecutive
//! state snapshots, plus the newest snapshot kept whole. Port of
//! `src/dingbat/common/rewind.nim` (see it for the design notes: absolute
//! IDs, thumbnails, keyframes, the cap and REWIND_PICTURE_SHARE).
//!
//! PORT: Nim's two closures (`payload`, `thumb`) both capture the machine,
//! which two Rust closures cannot do at once. `maybe_push` takes the machine
//! (any `H`) as a context and calls each callback with it in turn, so the
//! ring stays generic over the machine:
//! `rw.maybe_push(&mut *gba, &mut |g: &mut Gba| state_payload(g), None)`.
//! `push` takes the payload already built, so its `thumb` is a plain closure.
//! A Nim raise (a corrupt pack; in-process bytes, so unreachable) is
//! `Err(message)`.

use std::collections::VecDeque;

use super::fastpack::*;

// PORT: dropped when defined(rewindprof) (the per-snapshot cost counters and
// the `rp` template; without the define `rp` is its body).

/// One frame captured at push time, at the console's own size (a strip's
/// preview shows it enlarged): little-endian BGR555, 2 bytes per pixel.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct RewindThumb {
    pub w: isize,
    pub h: isize,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Default, Debug)]
pub struct Delta {
    pub id: isize,       // absolute ID of the snapshot this body reconstructs
    pub packed: Vec<u8>, // fast_pack'd XOR delta against the next-newer snapshot
}

#[derive(Clone, Default, Debug)]
pub struct KeyFrame {
    pub id: isize,
    pub packed: Vec<u8>, // whole snapshot payload, fast_pack'd
}

#[derive(Clone, Default, Debug)]
pub struct ThumbEntry {
    pub id: isize,
    pub w: isize,
    pub h: isize,
    pub packed: Vec<u8>, // fastpack'd pixels — see the note in push()
}

#[derive(Clone, Default, Debug)]
pub struct Rewind {
    pub deltas: VecDeque<Delta>,     // oldest first
    pub thumbs: VecDeque<ThumbEntry>, // oldest first, sparse (one per thumb_every)
    pub keys: VecDeque<KeyFrame>,    // oldest first, sparse (one per key_every)
    pub latest: Vec<u8>,             // newest snapshot payload, uncompressed
    pub latest_id: isize,            // ID of `latest` (-1 when empty)
    pub next_id: isize,              // never reset, never reused
    pub total: isize,                // compressed bytes retained across deltas
    pub thumb_total: isize,
    pub key_total: isize,
    pub cap: isize,                  // eviction threshold for charged()
    pub interval: isize,             // emulated frames between snapshots
    pub frame_count: isize,
    pub thumb_every: isize, // pushes between thumbnails (0 = never)
    pub key_every: isize,   // pushes between keyframes (0 = never)
    pub thumb_due: isize,   // pushes remaining until the next thumbnail
    pub key_due: isize,     // pushes remaining until the next keyframe
}

/// What mem_used is made of (debug overlays, tests).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct MemBreakdown {
    pub deltas: isize,
    pub latest: isize,
    pub thumbs: isize,
    pub keyframes: isize,
}

pub const REWIND_CAP_BYTES: isize = 64 * 1024 * 1024;
pub const REWIND_INTERVAL: isize = 10; // ~6 snapshots/second
/// Snapshots between keyframes: ~10 s of history at the default interval,
/// so a seek costs at most ~60 inflations.
pub const REWIND_KEY_EVERY: isize = 60;
/// The thumbnails' own allowance, cap div this, on top of the cap. Past the
/// allowance they count against the cap.
pub const REWIND_PICTURE_SHARE: isize = 4;

/// One thumbnail per second of history (pushes are `interval` frames apart
/// at ~60 fps); the strip is sampled down to ~48 for display anyway.
pub fn thumbs_per_second(interval: isize) -> isize {
    core::cmp::max(1, 60 / core::cmp::max(1, interval))
}

/// Nim's defaults: `cap = REWIND_CAP_BYTES, interval = REWIND_INTERVAL,
/// key_every = REWIND_KEY_EVERY`.
pub fn new_rewind(cap: isize, interval: isize, key_every: isize) -> Rewind {
    Rewind {
        cap,
        interval,
        latest_id: -1,
        thumb_every: thumbs_per_second(interval),
        key_every,
        ..Default::default()
    }
}

/// dst[0..<k] ^= src[0..<k], in word-sized chunks
pub fn xor_bytes(dst: &mut [u8], src: &[u8], k: usize) {
    let words = k / 8;
    if words > 0 {
        for i in 0..words {
            let d = u64::from_ne_bytes(dst[i * 8..i * 8 + 8].try_into().unwrap());
            let s = u64::from_ne_bytes(src[i * 8..i * 8 + 8].try_into().unwrap());
            dst[i * 8..i * 8 + 8].copy_from_slice(&(d ^ s).to_ne_bytes());
        }
    }
    for i in (words * 8)..k {
        dst[i] = dst[i] ^ src[i];
    }
}

/// dst[d0 ..< d0+k] ^= src[s0 ..< s0+k]
pub fn xor_bytes_at(dst: &mut [u8], d0: usize, src: &[u8], s0: usize, k: usize) {
    let mut i = 0usize;
    while i + 8 <= k {
        let dp = u64::from_ne_bytes(dst[d0 + i..d0 + i + 8].try_into().unwrap());
        let sp = u64::from_ne_bytes(src[s0 + i..s0 + i + 8].try_into().unwrap());
        dst[d0 + i..d0 + i + 8].copy_from_slice(&(dp ^ sp).to_ne_bytes());
        i += 8;
    }
    while i < k {
        dst[d0 + i] = dst[d0 + i] ^ src[s0 + i];
        i += 1;
    }
}

#[inline]
fn ld64(s: &[u8], i: usize) -> u64 {
    u64::from_ne_bytes(s[i..i + 8].try_into().unwrap())
}

#[inline]
fn ld32(s: &[u8], i: usize) -> u32 {
    u32::from_ne_bytes(s[i..i + 4].try_into().unwrap())
}

// Sparse-block pre-pass on the delta (the ring's codec): u32 original
// length, u32 block size, ceil(nblocks/8) bitmap bytes, then the set blocks
// back to back (the last may be short). In-process only: no format version.

pub const SparseBlock: isize = 64;

/// Nim's default: `bs = SparseBlock`.
pub fn sparse_encode(src: &[u8], bs: isize) -> Vec<u8> {
    let n = src.len() as isize;
    if n == 0 {
        return Vec::new();
    }
    let nblocks = (n + bs - 1) / bs;
    let bitmap_bytes = (nblocks + 7) / 8;
    let mut bitmap = vec![0u8; bitmap_bytes as usize];
    let mut body: Vec<u8> = Vec::with_capacity((n / 8 + 64) as usize);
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
            bitmap[(b / 8) as usize] = bitmap[(b / 8) as usize] | (1u8 << (b % 8));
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

pub fn sparse_decode(src: &[u8]) -> Result<Vec<u8>, String> {
    if src.is_empty() {
        return Ok(Vec::new());
    }
    if src.len() < 8 {
        return Err("rewind: truncated sparse delta".to_string());
    }
    let n = ld32(src, 0) as isize;
    let bs = ld32(src, 4) as isize;
    if bs <= 0 || n < 0 {
        return Err("rewind: bad sparse header".to_string());
    }
    let nblocks = (n + bs - 1) / bs;
    let bitmap_bytes = (nblocks + 7) / 8;
    let mut result = vec![0u8; n as usize]; // zero-filled: unset blocks are already right
    let mut p = 8 + bitmap_bytes;
    for b in 0..nblocks {
        if (src[(8 + b / 8) as usize] & (1u8 << (b % 8))) != 0 {
            let lo = b * bs;
            let hi = core::cmp::min(lo + bs, n);
            if p + (hi - lo) > src.len() as isize {
                return Err("rewind: sparse body past end".to_string());
            }
            result[lo as usize..hi as usize].copy_from_slice(&src[p as usize..(p + hi - lo) as usize]);
            p += hi - lo;
        }
    }
    Ok(result)
}

/// sparse_encode(prev XOR cur) without building the XOR: one pass over the
/// two payloads, the same bytes out. The XOR covers the overlapping
/// prefix; where prev extends past cur its bytes go raw.
/// Nim's default: `bs = SparseBlock`.
pub fn sparse_xor_encode(prev: &[u8], cur: &[u8], bs: isize) -> Vec<u8> {
    let n = prev.len() as isize;
    if n == 0 {
        return Vec::new();
    }
    let k = core::cmp::min(prev.len(), cur.len()) as isize;
    let nblocks = (n + bs - 1) / bs;
    let bitmap_bytes = (nblocks + 7) / 8;
    let mut result = vec![0u8; (8 + bitmap_bytes) as usize]; // zeroed: the bitmap starts empty
    result[0..4].copy_from_slice(&(n as u32).to_ne_bytes());
    result[4..8].copy_from_slice(&(bs as u32).to_ne_bytes());
    let p = prev;
    let c = cur;
    for b in 0..nblocks {
        let lo = b * bs;
        let hi = core::cmp::min(lo + bs, n);
        let xhi = core::cmp::min(hi, k);
        let mut any = false;
        let mut i = lo;
        while i + 8 <= xhi {
            if (ld64(p, i as usize) ^ ld64(c, i as usize)) != 0 {
                any = true;
                break;
            }
            i += 8;
        }
        if !any {
            while i < xhi {
                if (p[i as usize] ^ c[i as usize]) != 0 {
                    any = true;
                    break;
                }
                i += 1;
            }
        }
        if !any {
            i = core::cmp::max(i, xhi);
            while i < hi {
                if p[i as usize] != 0 {
                    any = true;
                    break;
                }
                i += 1;
            }
        }
        if any {
            let bi = (8 + b / 8) as usize;
            result[bi] = result[bi] | (1u8 << (b % 8));
            let at = result.len();
            result.extend_from_slice(&p[lo as usize..hi as usize]);
            if lo < k {
                xor_bytes_at(&mut result, at, cur, lo as usize, (xhi - lo) as usize);
            }
        }
    }
    result
}

/// Delta body reconstructs `prev` given `cur`: XOR over the overlapping
/// prefix, raw tail where prev extends past cur. Built and scanned in one
/// pass (sparse_xor_encode).
pub fn encode_delta(prev: &[u8], cur: &[u8]) -> Vec<u8> {
    fast_pack(&sparse_xor_encode(prev, cur, SparseBlock))
}

pub fn decode_delta(cur: &[u8], packed: &[u8]) -> Result<Vec<u8>, String> {
    let mut result = sparse_decode(&fast_unpack(packed)?)?;
    let k = core::cmp::min(result.len(), cur.len());
    xor_bytes(&mut result, cur, k);
    Ok(result)
}

impl Rewind {
    pub fn len(&self) -> isize {
        self.deltas.len() as isize + (if !self.latest.is_empty() { 1 } else { 0 })
    }

    pub fn mem_used(&self) -> isize {
        self.total + self.latest.len() as isize + self.thumb_total + self.key_total
    }

    /// What the cap is held against: thumbnails only past their allowance.
    pub fn charged(&self) -> isize {
        self.total
            + self.latest.len() as isize
            + self.key_total
            + core::cmp::max(0, self.thumb_total - self.cap / REWIND_PICTURE_SHARE)
    }

    /// What mem_used is made of (debug overlays, tests).
    pub fn mem_breakdown(&self) -> MemBreakdown {
        MemBreakdown {
            deltas: self.total,
            latest: self.latest.len() as isize,
            thumbs: self.thumb_total,
            keyframes: self.key_total,
        }
    }

    pub fn clear(&mut self) {
        self.deltas.clear();
        self.thumbs.clear();
        self.keys.clear();
        self.latest = Vec::new();
        self.latest_id = -1;
        self.total = 0;
        self.thumb_total = 0;
        self.key_total = 0;
        self.frame_count = 0;
        self.thumb_due = 0;
        self.key_due = 0;
        // next_id survives: an ID handed out before the clear must not come back
        // attached to a different moment.
    }

    /// ID of the oldest still-reconstructable snapshot (-1 when empty).
    pub fn oldest_id(&self) -> isize {
        if !self.deltas.is_empty() { self.deltas[0].id } else { self.latest_id }
    }

    pub fn newest_id(&self) -> isize {
        self.latest_id
    }

    /// Thumbnails and keyframes only mean anything while their snapshot is
    /// reconstructable; eviction raises the oldest ID and pop() lowers the newest.
    pub fn drop_stale_sides(&mut self) {
        let lo = self.oldest_id();
        let hi = self.latest_id;
        while !self.thumbs.is_empty() && self.thumbs.front().unwrap().id < lo {
            self.thumb_total -= self.thumbs.pop_front().unwrap().packed.len() as isize;
        }
        while !self.thumbs.is_empty() && self.thumbs.back().unwrap().id > hi {
            self.thumb_total -= self.thumbs.pop_back().unwrap().packed.len() as isize;
        }
        while !self.keys.is_empty() && self.keys.front().unwrap().id < lo {
            self.key_total -= self.keys.pop_front().unwrap().packed.len() as isize;
        }
        while !self.keys.is_empty() && self.keys.back().unwrap().id > hi {
            self.key_total -= self.keys.pop_back().unwrap().packed.len() as isize;
        }
    }

    pub fn evict_oldest(&mut self) {
        self.total -= self.deltas.pop_front().unwrap().packed.len() as isize;
        self.drop_stale_sides();
    }

    /// Record a new snapshot (frame-boundary payloads only). `thumb` is called
    /// only on the pushes that store one. Nim's default: `thumb = nil`.
    pub fn push(&mut self, payload: Vec<u8>, thumb: Option<&mut dyn FnMut() -> RewindThumb>) {
        let id = self.next_id;
        self.next_id += 1;
        if !self.latest.is_empty() {
            let packed = encode_delta(&self.latest, &payload);
            let plen = packed.len() as isize;
            self.deltas.push_back(Delta { id: self.latest_id, packed });
            self.total += plen;
        }
        self.latest = payload;
        self.latest_id = id;
        if self.thumb_every > 0 && thumb.is_some() {
            if self.thumb_due <= 0 {
                self.thumb_due = self.thumb_every - 1;
                let t: RewindThumb = (thumb.unwrap())();
                if !t.pixels.is_empty() {
                    // Raw BGR555 is 46-77 KB a picture (a DS's two screens 197 KB), far
                    // more than the delta stream; game frames are flat-coloured, so they
                    // pack to 2-13 KB on GB/GBA, about a tenth of the ring.
                    let packed = fast_pack_bytes(&t.pixels);
                    let plen = packed.len() as isize;
                    self.thumbs.push_back(ThumbEntry { id, w: t.w, h: t.h, packed });
                    self.thumb_total += plen;
                }
            } else {
                self.thumb_due -= 1;
            }
        }
        if self.key_every > 0 {
            if self.key_due <= 0 {
                self.key_due = self.key_every - 1;
                let packed = fast_pack(&self.latest);
                let plen = packed.len() as isize;
                self.keys.push_back(KeyFrame { id, packed });
                self.key_total += plen;
            } else {
                self.key_due -= 1;
            }
        }
        while self.charged() > self.cap && !self.deltas.is_empty() {
            self.evict_oldest();
        }
    }

    /// The next maybe_push takes a snapshot (a core whose screens can come out
    /// without some layer draws that frame whole: a snapshot carries its
    /// screens, which a rewind hold or a scrub shows).
    pub fn push_next(&self) -> bool {
        self.frame_count + 1 >= self.interval
    }

    /// Call once per emulated frame; serializes every `interval` frames.
    /// Returns true when a snapshot was taken. `h` is the machine both
    /// callbacks are handed (PORT: see the top of this file).
    /// Nim's default: `thumb = nil`.
    pub fn maybe_push<H: ?Sized>(
        &mut self,
        h: &mut H,
        payload: &mut dyn FnMut(&mut H) -> Vec<u8>,
        thumb: Option<&mut dyn FnMut(&mut H) -> RewindThumb>,
    ) -> bool {
        self.frame_count += 1;
        if self.frame_count >= self.interval {
            self.frame_count = 0;
            let p: Vec<u8> = payload(h);
            match thumb {
                Some(t) => {
                    let mut th = || t(h);
                    self.push(p, Some(&mut th));
                }
                None => self.push(p, None),
            }
            return true;
        }
        false
    }

    /// The next snapshot to apply when stepping backward (empty when
    /// exhausted). Each call rewinds history by one snapshot (`interval`
    /// frames).
    pub fn pop(&mut self) -> Result<Vec<u8>, String> {
        if self.latest.is_empty() {
            return Ok(Vec::new());
        }
        let result: Vec<u8>;
        if !self.deltas.is_empty() {
            let d = self.deltas.pop_back().unwrap();
            self.total -= d.packed.len() as isize;
            let prev = decode_delta(&self.latest, &d.packed)?;
            result = core::mem::replace(&mut self.latest, prev);
            self.latest_id = d.id;
        } else {
            result = core::mem::take(&mut self.latest);
            self.latest_id = -1;
        }
        self.drop_stale_sides();
        // Rewinding discards the newest keyframe/thumbnail with their snapshots;
        // re-anchor on the next push so the gap cannot grow past key_every.
        self.key_due = 0;
        self.thumb_due = 0;
        Ok(result)
    }

    // --- Non-destructive access (scrubber, bug report): reconstruct snapshots
    // without disturbing the ring or the live core.

    pub fn snapshot_interval(&self) -> isize {
        self.interval
    }

    /// Every retained snapshot, newest to oldest, without mutating the ring.
    /// Walks the raw chain; snapshot_at's keyframe shortcut must agree byte for
    /// byte. PORT: Nim's iterator; a decode error ends it after yielding the Err.
    pub fn snapshots_newest_first(&self) -> SnapshotsNewestFirst<'_> {
        SnapshotsNewestFirst { rw: self, cur: Vec::new(), next: -2 }
    }

    /// Deque position of the delta that reconstructs `id`, or -1. IDs ascend
    /// across the deque but a pop/push seam leaves gaps, so binary search.
    pub fn find_delta_pos(&self, id: isize) -> isize {
        let mut lo: isize = 0;
        let mut hi: isize = self.deltas.len() as isize - 1;
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let v = self.deltas[mid as usize].id;
            if v == id {
                return mid;
            } else if v < id {
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        -1
    }

    /// Steps back from the newest snapshot to `id`, or -1 when that ID has been
    /// evicted, rewound past, or never existed.
    pub fn index_of_id(&self, id: isize) -> isize {
        if self.latest.is_empty() {
            return -1;
        }
        if id == self.latest_id {
            return 0;
        }
        let pos = self.find_delta_pos(id);
        if pos < 0 { -1 } else { self.deltas.len() as isize - pos }
    }

    /// Absolute ID of the snapshot `index` steps back from the newest, or -1.
    pub fn id_at_index(&self, index: isize) -> isize {
        if self.latest.is_empty() || index < 0 || index > self.deltas.len() as isize {
            return -1;
        }
        if index == 0 {
            self.latest_id
        } else {
            self.deltas[(self.deltas.len() as isize - index) as usize].id
        }
    }

    /// Snapshot at deque position `target_pos` (== deltas.len means `latest`)
    /// from the cheapest anchor: `latest`, or the nearest newer keyframe.
    pub fn reconstruct(&self, target_pos: isize) -> Result<Vec<u8>, String> {
        if target_pos == self.deltas.len() as isize {
            return Ok(self.latest.clone());
        }
        let mut start_pos = self.deltas.len() as isize;
        let mut cur_key: Option<Vec<u8>> = None;
        if !self.keys.is_empty() {
            // Nearest keyframe at or newer than the target (keys ascend by ID)
            let target_id = self.deltas[target_pos as usize].id;
            let mut lo: isize = 0;
            let mut hi: isize = self.keys.len() as isize - 1;
            let mut pick: isize = -1;
            while lo <= hi {
                let mid = (lo + hi) / 2;
                if self.keys[mid as usize].id >= target_id {
                    pick = mid;
                    hi = mid - 1;
                } else {
                    lo = mid + 1;
                }
            }
            if pick >= 0 {
                let kid = self.keys[pick as usize].id;
                let kpos = if kid == self.latest_id { self.deltas.len() as isize } else { self.find_delta_pos(kid) };
                // +1 for unpacking the keyframe itself; skip it when `latest` is closer.
                if kpos >= target_pos && kpos + 1 < start_pos {
                    start_pos = kpos;
                    cur_key = Some(fast_unpack(&self.keys[pick as usize].packed)?);
                }
            }
        }
        // PORT: `cur = rw.latest` is borrowed until the first decode (no copy).
        let mut cur: Option<Vec<u8>> = cur_key;
        let mut pos = start_pos - 1;
        while pos >= target_pos {
            let next = {
                let base: &[u8] = match &cur {
                    Some(v) => v,
                    None => &self.latest,
                };
                decode_delta(base, &self.deltas[pos as usize].packed)?
            };
            cur = Some(next);
            pos -= 1;
        }
        Ok(match cur {
            Some(v) => v,
            None => self.latest.clone(),
        })
    }

    /// Snapshot `index` steps back from the newest (0 = newest), reconstructed
    /// non-destructively. Empty when out of range.
    pub fn snapshot_at(&self, index: isize) -> Result<Vec<u8>, String> {
        if self.latest.is_empty() || index < 0 || index > self.deltas.len() as isize {
            return Ok(Vec::new());
        }
        self.reconstruct(self.deltas.len() as isize - index)
    }

    /// Same, by absolute ID; empty when the ID is no longer retained.
    pub fn snapshot_by_id(&self, id: isize) -> Result<Vec<u8>, String> {
        let index = self.index_of_id(id);
        if index < 0 { Ok(Vec::new()) } else { self.snapshot_at(index) }
    }

    /// Commit to a moment: return `id`'s payload and discard every newer
    /// snapshot, so hold-to-rewind continues backward from it and the next push
    /// deltas against it. Empty (no mutation) when the ID is gone. Unlike
    /// popping there, the payload comes keyframe-anchored and the discarded
    /// deltas are dropped unread.
    pub fn rewind_to_id(&mut self, id: isize) -> Result<Vec<u8>, String> {
        let payload = self.snapshot_by_id(id)?;
        if payload.is_empty() {
            return Ok(Vec::new());
        }
        // Deltas are keyed by the snapshot they reconstruct: `id`'s own is redundant
        // once its payload is `latest`, and the newer ones are the future.
        while !self.deltas.is_empty() && self.deltas.back().unwrap().id >= id {
            self.total -= self.deltas.pop_back().unwrap().packed.len() as isize;
        }
        self.latest = payload.clone();
        self.latest_id = id;
        self.drop_stale_sides();
        // Same re-anchoring as pop().
        self.key_due = 0;
        self.thumb_due = 0;
        Ok(payload)
    }

    // --- Thumbnail strip (captured at push time): constant cost per picture.

    pub fn thumb_count(&self) -> isize {
        self.thumbs.len() as isize
    }

    /// Thumbnail `i` counting back from the newest (0 = newest). Empty when out
    /// of range. Newest-first to match the scrubber's own ordering.
    pub fn thumb_at(&self, i: isize) -> RewindThumb {
        if i < 0 || i >= self.thumbs.len() as isize {
            return RewindThumb::default();
        }
        let e = &self.thumbs[self.thumbs.len() - 1 - i as usize];
        match fast_unpack_bytes(&e.packed) {
            Ok(pixels) => RewindThumb { w: e.w, h: e.h, pixels },
            // In-process bytes; unreachable. An empty thumbnail drops one strip sample.
            Err(_) => RewindThumb::default(),
        }
    }

    /// Absolute snapshot ID behind thumbnail `i` (newest-first), or -1.
    pub fn thumb_id(&self, i: isize) -> isize {
        if i < 0 || i >= self.thumbs.len() as isize {
            -1
        } else {
            self.thumbs[self.thumbs.len() - 1 - i as usize].id
        }
    }
}

/// `Rewind::snapshots_newest_first`: yields `latest`, then each delta's
/// reconstruction from the newest delta back.
pub struct SnapshotsNewestFirst<'a> {
    pub rw: &'a Rewind,
    pub cur: Vec<u8>,
    pub next: isize, // -2: not started; then the delta index to decode next; -1: done
}

impl<'a> Iterator for SnapshotsNewestFirst<'a> {
    type Item = Result<Vec<u8>, String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == -2 {
            if self.rw.latest.is_empty() {
                self.next = -1;
                return None;
            }
            self.cur = self.rw.latest.clone();
            self.next = self.rw.deltas.len() as isize - 1;
            return Some(Ok(self.cur.clone()));
        }
        if self.next < 0 {
            return None;
        }
        match decode_delta(&self.cur, &self.rw.deltas[self.next as usize].packed) {
            Ok(v) => {
                self.cur = v;
                self.next -= 1;
                Some(Ok(self.cur.clone()))
            }
            Err(e) => {
                self.next = -1;
                Some(Err(e))
            }
        }
    }
}
