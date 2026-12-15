//! Rewind history: a bounded ring of packed XOR deltas between consecutive
//! state snapshots, plus the newest snapshot kept whole. Port of
//! `src/dingbat/common/rewind.nim`. Rewind only steps backward from the
//! newest state, so each delta decodes against its successor: prev =
//! unpack(delta) XOR cur; consecutive snapshots differ in a few percent.
//!
//! For the scrubber: absolute snapshot IDs (positional indexes shift under
//! eviction; IDs are never reused, so a stale ID resolves to "gone"),
//! thumbnails captured at push time (rendering the strip from history would
//! walk every delta), and keyframes every `key_every` pushes bounding a seek.
//! Thumbnails and keyframes are evicted with their deltas. The cap bounds the
//! states and keyframes; the thumbnails have a quarter of it again
//! (REWIND_PICTURE_SHARE), so a ring is a budget of cap * 5/4 at most (16 MB
//! caps on iOS Safari, where memory pressure gets the wasm JIT demoted).
//!
//! Two closures cannot both hold the machine, so `maybe_push` takes it (any
//! `H`) as a context and hands it to `payload` and `thumb` in turn; the ring
//! stays generic over the machine:
//! `rw.maybe_push(&mut *gba, &mut |g: &mut Gba| state_payload(g), None)`.
//! `push` takes the payload already built, so its `thumb` is a plain closure.
//! A Nim raise (a corrupt pack; in-process bytes, so unreachable) is
//! `Err(message)`.
//!
//! Off the emulation thread (`set_background`, or DINGBAT_REWIND_THREAD=1 for
//! every ring `new_rewind` makes): the emulation thread serialises, takes the
//! thumbnail when one is due, and hands both over; a worker thread does the
//! rest of `push` (the delta, the packing, eviction) on the ring, in order.
//! Every other method first waits until the worker has caught up and then
//! runs on the ring as inline, so what the ring holds and gives back never
//! depends on timing. Dropping the ring cancels what is still queued. The web
//! targets have no threads: there the ring stays inline.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

use super::fastpack::*;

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

/// While a worker owns the ring (`bg`), these fields hold only what `push`
/// needs to decide on the emulation thread (the IDs, the thumbnail cadence,
/// `frame_count`); the ring itself is the worker's. Read it through the
/// methods, which wait for the worker.
#[derive(Default, Debug)]
pub struct Rewind {
    pub deltas: VecDeque<Delta>,      // oldest first
    pub thumbs: VecDeque<ThumbEntry>, // oldest first, sparse (one per thumb_every)
    pub keys: VecDeque<KeyFrame>,     // oldest first, sparse (one per key_every)
    pub latest: Vec<u8>,              // newest snapshot payload, uncompressed
    pub latest_id: isize,             // ID of `latest` (-1 when empty)
    pub next_id: isize,               // never reset, never reused
    pub total: isize,                 // compressed bytes retained across deltas
    pub thumb_total: isize,
    pub key_total: isize,
    pub cap: isize,      // eviction threshold for charged()
    pub interval: isize, // emulated frames between snapshots
    pub frame_count: isize,
    pub thumb_every: isize, // pushes between thumbnails (0 = never)
    pub key_every: isize,   // pushes between keyframes (0 = never)
    pub thumb_due: isize,   // pushes remaining until the next thumbnail
    pub key_due: isize,     // pushes remaining until the next keyframe
    bg: Option<Background>,
}

impl Clone for Rewind {
    /// The ring as it stands (waiting for a worker first), recording inline.
    fn clone(&self) -> Self {
        if let Some(bg) = &self.bg {
            let mut r = bg.settled(|ring| ring.clone());
            r.frame_count = self.frame_count;
            return r;
        }
        let mut r = Rewind {
            deltas: self.deltas.clone(),
            thumbs: self.thumbs.clone(),
            keys: self.keys.clone(),
            latest: self.latest.clone(),
            ..Default::default()
        };
        r.copy_scalars(self);
        r
    }
}

// ---- the worker

/// Snapshots queued for the worker before the emulation thread waits for it.
const BACKGROUND_QUEUE: usize = 2;

/// A snapshot handed to the worker: the payload, whether `push` was given a
/// thumbnail proc, and the picture when one was due.
struct Job {
    payload: Vec<u8>,
    thumb_given: bool,
    thumb: Option<RewindThumb>,
}

#[derive(Default)]
struct Shared {
    ring: Rewind, // inline; the worker takes it out while it works on a job
    jobs: VecDeque<Job>,
    busy: bool,
    stop: bool,
    oldest: isize, // the ring's oldest_id whenever it is back in here
    dead: bool,    // the worker panicked (an unwinding build only)
}

type SharedCell = Arc<(Mutex<Shared>, Condvar)>;

fn lock_shared(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Background {
    shared: SharedCell,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Background {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Background")
    }
}

/// Marks the worker dead if a job panics, so a waiter fails instead of
/// waiting for ever.
struct DeadOnUnwind<'a>(&'a SharedCell);

impl Drop for DeadOnUnwind<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let (m, cv) = &**self.0;
            let mut g = lock_shared(m);
            g.dead = true;
            g.busy = false;
            cv.notify_all();
        }
    }
}

fn worker(shared: SharedCell) {
    let (m, cv) = &*shared;
    let mut g = lock_shared(m);
    loop {
        while g.jobs.is_empty() && !g.stop {
            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        if g.stop {
            return;
        }
        let mut job = g.jobs.pop_front().unwrap();
        let mut ring = std::mem::take(&mut g.ring);
        g.busy = true;
        drop(g);
        cv.notify_all(); // room in the queue
        {
            let _dead = DeadOnUnwind(&shared);
            if job.thumb_given {
                let mut give = || job.thumb.take().unwrap_or_default();
                ring.push(job.payload, Some(&mut give));
            } else {
                ring.push(job.payload, None);
            }
        }
        g = lock_shared(m);
        g.oldest = ring.oldest_id();
        g.ring = ring;
        g.busy = false;
        cv.notify_all(); // caught up, maybe
    }
}

impl Background {
    fn start(ring: Rewind) -> Result<Background, Rewind> {
        let oldest = ring.oldest_id();
        let shared: SharedCell = Arc::new((Mutex::new(Shared { ring, oldest, ..Default::default() }), Condvar::new()));
        let s = shared.clone();
        match std::thread::Builder::new().name("rewind".to_string()).spawn(move || worker(s)) {
            Ok(t) => Ok(Background { shared, thread: Some(t) }),
            Err(_) => Err(std::mem::take(&mut lock_shared(&shared.0).ring)),
        }
    }

    fn send(&self, job: Job) {
        let (m, cv) = &*self.shared;
        let mut g = lock_shared(m);
        while g.jobs.len() >= BACKGROUND_QUEUE && !g.dead {
            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        assert!(!g.dead, "rewind: the worker thread died");
        g.jobs.push_back(job);
        cv.notify_all();
    }

    /// Runs `f` on the ring once the worker has done every job queued.
    fn settled<R>(&self, f: impl FnOnce(&mut Rewind) -> R) -> R {
        let (m, cv) = &*self.shared;
        let mut g = lock_shared(m);
        while (g.busy || !g.jobs.is_empty()) && !g.dead {
            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        assert!(!g.dead, "rewind: the worker thread died");
        let result = f(&mut g.ring);
        g.oldest = g.ring.oldest_id();
        result
    }
}

impl Drop for Background {
    /// Cancels the queued jobs; waits for the one in hand.
    fn drop(&mut self) {
        {
            let (m, cv) = &*self.shared;
            let mut g = lock_shared(m);
            g.stop = true;
            g.jobs.clear();
            cv.notify_all();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// DINGBAT_REWIND_THREAD=1: every ring `new_rewind` makes works off the
/// emulation thread.
fn background_by_default() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("DINGBAT_REWIND_THREAD").as_deref() == Ok("1"))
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
/// The thumbnails' own allowance, cap div this, on top of the cap: whole
/// frames come to 5-27% of a cap's worth of history, which is not theirs to
/// shorten. Past the allowance they count against the cap.
pub const REWIND_PICTURE_SHARE: isize = 4;

/// One thumbnail per second of history (pushes are `interval` frames apart
/// at ~60 fps); the strip is sampled down to ~48 for display anyway.
pub fn thumbs_per_second(interval: isize) -> isize {
    core::cmp::max(1, 60 / core::cmp::max(1, interval))
}

/// Nim's defaults: `cap = REWIND_CAP_BYTES, interval = REWIND_INTERVAL,
/// key_every = REWIND_KEY_EVERY`.
pub fn new_rewind(cap: isize, interval: isize, key_every: isize) -> Rewind {
    let mut result = Rewind {
        cap,
        interval,
        latest_id: -1,
        thumb_every: thumbs_per_second(interval),
        key_every,
        ..Default::default()
    };
    if background_by_default() {
        result.set_background(true);
    }
    result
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
// The XOR delta is ~99% zero bytes; skipping unchanged 64-byte blocks with a
// word-at-a-time scan before fast_pack is smaller and faster than packing the
// raw delta, most of all under wasm (bake-off: rewind_codecs.rs).

pub const SPARSE_BLOCK: isize = 64;

/// Nim's default: `bs = SPARSE_BLOCK`.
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
/// Nim's default: `bs = SPARSE_BLOCK`.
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
/// pass (sparse_xor_encode): copying prev to XOR it in place first cost a
/// third of a push's time outside compression.
pub fn encode_delta(prev: &[u8], cur: &[u8]) -> Vec<u8> {
    fast_pack(&sparse_xor_encode(prev, cur, SPARSE_BLOCK))
}

pub fn decode_delta(cur: &[u8], packed: &[u8]) -> Result<Vec<u8>, String> {
    let mut result = sparse_decode(&fast_unpack(packed)?)?;
    let k = core::cmp::min(result.len(), cur.len());
    xor_bytes(&mut result, cur, k);
    Ok(result)
}

impl Rewind {
    pub fn len(&self) -> isize {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.len());
        }
        self.deltas.len() as isize + (if !self.latest.is_empty() { 1 } else { 0 })
    }

    pub fn mem_used(&self) -> isize {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.mem_used());
        }
        self.total + self.latest.len() as isize + self.thumb_total + self.key_total
    }

    /// What the cap is held against: thumbnails only past their allowance.
    pub fn charged(&self) -> isize {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.charged());
        }
        self.total
            + self.latest.len() as isize
            + self.key_total
            + core::cmp::max(0, self.thumb_total - self.cap / REWIND_PICTURE_SHARE)
    }

    /// What mem_used is made of (debug overlays, tests).
    pub fn mem_breakdown(&self) -> MemBreakdown {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.mem_breakdown());
        }
        MemBreakdown {
            deltas: self.total,
            latest: self.latest.len() as isize,
            thumbs: self.thumb_total,
            keyframes: self.key_total,
        }
    }

    pub fn clear(&mut self) {
        if self.bg.is_some() {
            return self.settled_mut(|r| r.clear());
        }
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
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.oldest_id());
        }
        if !self.deltas.is_empty() { self.deltas[0].id } else { self.latest_id }
    }

    /// `oldest_id` as of the last job the worker finished, without waiting
    /// for the ones queued: never newer than `oldest_id`, since only pushes
    /// run unsettled and they only evict.
    pub fn oldest_id_nowait(&self) -> isize {
        match &self.bg {
            Some(bg) => lock_shared(&bg.shared.0).oldest,
            None => self.oldest_id(),
        }
    }

    /// Without waiting for a worker: this side keeps `latest_id` as the ring does.
    pub fn newest_id(&self) -> isize {
        self.latest_id
    }

    /// Thumbnails and keyframes only mean anything while their snapshot is
    /// reconstructable; eviction raises the oldest ID and pop() lowers the newest.
    pub fn drop_stale_sides(&mut self) {
        if self.bg.is_some() {
            return self.settled_mut(|r| r.drop_stale_sides());
        }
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
        if self.bg.is_some() {
            return self.settled_mut(|r| r.evict_oldest());
        }
        self.total -= self.deltas.pop_front().unwrap().packed.len() as isize;
        self.drop_stale_sides();
    }

    /// Record a new snapshot (frame-boundary payloads only). `thumb` is called
    /// only on the pushes that store one. Nim's default: `thumb = nil`.
    pub fn push(&mut self, payload: Vec<u8>, thumb: Option<&mut dyn FnMut() -> RewindThumb>) {
        if self.bg.is_some() {
            return self.push_background(payload, thumb);
        }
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
                    let packed = fast_pack(&t.pixels);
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
    /// callbacks are handed (see the top of this file).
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
        if self.bg.is_some() {
            return self.settled_mut(|r| r.pop());
        }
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
    /// byte. A decode error ends it after yielding the Err.
    /// Off the emulation thread it walks a copy of the ring.
    pub fn snapshots_newest_first(&self) -> SnapshotsNewestFirst<'_> {
        let rw = if self.bg.is_some() { Cow::Owned(self.clone()) } else { Cow::Borrowed(self) };
        SnapshotsNewestFirst { rw, cur: Vec::new(), next: -2 }
    }

    /// Deque position of the delta that reconstructs `id`, or -1. IDs ascend
    /// across the deque but a pop/push seam leaves gaps, so binary search.
    pub fn find_delta_pos(&self, id: isize) -> isize {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.find_delta_pos(id));
        }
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
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.index_of_id(id));
        }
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
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.id_at_index(index));
        }
        if self.latest.is_empty() || index < 0 || index > self.deltas.len() as isize {
            return -1;
        }
        if index == 0 { self.latest_id } else { self.deltas[(self.deltas.len() as isize - index) as usize].id }
    }

    /// Snapshot at deque position `target_pos` (== deltas.len means `latest`)
    /// from the cheapest anchor: `latest`, or the nearest newer keyframe.
    pub fn reconstruct(&self, target_pos: isize) -> Result<Vec<u8>, String> {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.reconstruct(target_pos));
        }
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
        // None: `latest` itself, borrowed until the first decode (no copy).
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
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.snapshot_at(index));
        }
        if self.latest.is_empty() || index < 0 || index > self.deltas.len() as isize {
            return Ok(Vec::new());
        }
        self.reconstruct(self.deltas.len() as isize - index)
    }

    /// Same, by absolute ID; empty when the ID is no longer retained.
    pub fn snapshot_by_id(&self, id: isize) -> Result<Vec<u8>, String> {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.snapshot_by_id(id));
        }
        let index = self.index_of_id(id);
        if index < 0 { Ok(Vec::new()) } else { self.snapshot_at(index) }
    }

    /// Commit to a moment: return `id`'s payload and discard every newer
    /// snapshot, so hold-to-rewind continues backward from it and the next push
    /// deltas against it. Empty (no mutation) when the ID is gone. Unlike
    /// popping there, the payload comes keyframe-anchored and the discarded
    /// deltas are dropped unread.
    pub fn rewind_to_id(&mut self, id: isize) -> Result<Vec<u8>, String> {
        if self.bg.is_some() {
            return self.settled_mut(|r| r.rewind_to_id(id));
        }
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

    // --- Off the emulation thread

    /// Moves the ring to a worker thread (true) or back (false, after the
    /// worker has caught up). No-op on the web targets, or if no thread
    /// can be started.
    pub fn set_background(&mut self, on: bool) {
        if on == self.bg.is_some() || cfg!(target_arch = "wasm32") {
            return;
        }
        if on {
            let ring = std::mem::take(self);
            self.copy_scalars(&ring);
            match Background::start(ring) {
                Ok(bg) => self.bg = Some(bg),
                Err(ring) => *self = ring,
            }
        } else {
            let bg = self.bg.take().unwrap();
            let frame_count = self.frame_count;
            *self = bg.settled(std::mem::take);
            self.frame_count = frame_count;
        }
    }

    /// The ring works off the emulation thread.
    pub fn background(&self) -> bool {
        self.bg.is_some()
    }

    /// The worker panicked (an unwinding build only): the ring went with it,
    /// and every call that waits for the worker panics.
    pub fn worker_died(&self) -> bool {
        self.bg.as_ref().is_some_and(|bg| lock_shared(&bg.shared.0).dead)
    }

    /// Every field but the ring's contents (and `bg`).
    fn copy_scalars(&mut self, from: &Rewind) {
        self.latest_id = from.latest_id;
        self.next_id = from.next_id;
        self.total = from.total;
        self.thumb_total = from.thumb_total;
        self.key_total = from.key_total;
        self.cap = from.cap;
        self.interval = from.interval;
        self.frame_count = from.frame_count;
        self.thumb_every = from.thumb_every;
        self.key_every = from.key_every;
        self.thumb_due = from.thumb_due;
        self.key_due = from.key_due;
    }

    /// `f` on the worker's ring once it has caught up; this side then takes
    /// the ring's counters (a pop or clear resets the cadence). The ring's
    /// `frame_count` is this side's, which maybe_push keeps.
    fn settled_mut<R>(&mut self, f: impl FnOnce(&mut Rewind) -> R) -> R {
        let bg = self.bg.take().unwrap();
        let frame_count = self.frame_count;
        let result = bg.settled(|r| {
            r.frame_count = frame_count;
            let result = f(r);
            self.copy_scalars(r);
            result
        });
        self.bg = Some(bg);
        result
    }

    /// `push` with a worker: this side takes the IDs and the thumbnail
    /// decision exactly as `push` does (the worker's ring makes the same
    /// ones), calls `thumb` when a picture is due, and hands the rest over.
    fn push_background(&mut self, payload: Vec<u8>, thumb: Option<&mut dyn FnMut() -> RewindThumb>) {
        let id = self.next_id;
        self.next_id += 1;
        self.latest_id = id;
        let thumb_given = thumb.is_some();
        let mut picture = None;
        if self.thumb_every > 0 && thumb_given {
            if self.thumb_due <= 0 {
                self.thumb_due = self.thumb_every - 1;
                picture = Some((thumb.unwrap())());
            } else {
                self.thumb_due -= 1;
            }
        }
        self.bg.as_ref().unwrap().send(Job { payload, thumb_given, thumb: picture });
    }

    // --- Thumbnail strip (captured at push time): constant cost per picture.

    pub fn thumb_count(&self) -> isize {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.thumb_count());
        }
        self.thumbs.len() as isize
    }

    /// Thumbnail `i` counting back from the newest (0 = newest). Empty when out
    /// of range. Newest-first to match the scrubber's own ordering.
    pub fn thumb_at(&self, i: isize) -> RewindThumb {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.thumb_at(i));
        }
        if i < 0 || i >= self.thumbs.len() as isize {
            return RewindThumb::default();
        }
        let e = &self.thumbs[self.thumbs.len() - 1 - i as usize];
        match fast_unpack(&e.packed) {
            Ok(pixels) => RewindThumb { w: e.w, h: e.h, pixels },
            // In-process bytes; unreachable. An empty thumbnail drops one strip sample.
            Err(_) => RewindThumb::default(),
        }
    }

    /// Absolute snapshot ID behind thumbnail `i` (newest-first), or -1.
    pub fn thumb_id(&self, i: isize) -> isize {
        if let Some(bg) = &self.bg {
            return bg.settled(|r| r.thumb_id(i));
        }
        if i < 0 || i >= self.thumbs.len() as isize { -1 } else { self.thumbs[self.thumbs.len() - 1 - i as usize].id }
    }
}

/// `Rewind::snapshots_newest_first`: yields `latest`, then each delta's
/// reconstruction from the newest delta back.
pub struct SnapshotsNewestFirst<'a> {
    pub rw: Cow<'a, Rewind>,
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
