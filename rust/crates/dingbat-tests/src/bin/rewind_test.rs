//! Rewind-ring property tests. Port of tests/rewind_test.nim.
//!
//! The dangerous failure is bookkeeping that hands back a byte-perfect state
//! from the WRONG MOMENT, so the bar is byte equality against a reference
//! walk of the delta chain (`snapshots_newest_first`, which knows nothing
//! about IDs or keyframes) at every depth, before and after eviction, with
//! and without keyframes, and across a pop/push seam. No ROM: payloads are
//! synthetic buffers that change ~1% of their bytes per step.
//!
//! The ring's accessors return `Result` for Nim's raise (a corrupt pack); the
//! Nim test lets one escape, so here it unwraps.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::common::fastpack::*;
use dingbat_core::common::rewind::*;

thread_local! {
    static FAILURES: Cell<isize> = const { Cell::new(0) };
}

fn check(label: &str, cond: bool) {
    if cond {
        println!("  ok  {}", label);
    } else {
        println!("  FAIL {}", label);
        FAILURES.with(|f| f.set(f.get() + 1));
    }
}

// --- Synthetic core -------------------------------------------------------

const PAYLOAD_BYTES: isize = 48 * 1024;

#[derive(Clone)]
struct FakeCore {
    mem: Vec<u8>,
    rng: u32,
    step: isize,
}

fn next(c: &mut FakeCore) -> u32 {
    // xorshift32: deterministic across platforms, no std/random dependency
    c.rng = c.rng ^ (c.rng << 13);
    c.rng = c.rng ^ (c.rng >> 17);
    c.rng = c.rng ^ (c.rng << 5);
    c.rng
}

fn new_core(seed: u32) -> FakeCore {
    let mut result = FakeCore { mem: vec![0u8; PAYLOAD_BYTES as usize], rng: seed, step: 0 };
    for i in 0..PAYLOAD_BYTES as usize {
        result.mem[i] = (next(&mut result) & 0xFF) as u8;
    }
    result
}

/// One "snapshot interval" of emulation: touch ~1% of the buffer.
fn advance(c: &mut FakeCore) {
    c.step += 1;
    for _ in 0..(PAYLOAD_BYTES / 100) {
        let at = (next(c) % (PAYLOAD_BYTES as u32)) as usize;
        c.mem[at] = (next(c) & 0xFF) as u8;
    }
}

fn payload(c: &FakeCore) -> Vec<u8> {
    // Stamp the step number into the head so a payload from the wrong moment is
    // identifiable even when the rest of the buffer looks plausible.
    let mut result = c.mem.clone();
    // Payload lengths wobble in the real thing (the scheduler serializes a
    // variable event count), and the delta encoder has a raw-tail path for it.
    if c.step % 17 == 0 {
        result.resize((PAYLOAD_BYTES - (c.step % 5)) as usize, 0);
    }
    for i in 0..4 {
        result[i] = ((c.step >> (i * 8)) & 0xFF) as u8;
    }
    result
}

const THUMB_W: isize = 12;
const THUMB_H: isize = 8;

/// Pixels encode the step, so a thumbnail can be traced back to the frame it
/// was captured on (that is what "evicted in lockstep" has to mean).
fn thumb_of(c: &FakeCore) -> RewindThumb {
    let mut result =
        RewindThumb { w: THUMB_W, h: THUMB_H, pixels: vec![0u8; (THUMB_W * THUMB_H * 2) as usize] };
    for i in 0..4 {
        result.pixels[i] = ((c.step >> (i * 8)) & 0xFF) as u8;
    }
    result
}

fn thumb_step(t: &RewindThumb) -> isize {
    let mut result: isize = 0;
    for i in (0..=3).rev() {
        result = (result << 8) | (t.pixels[i] as isize);
    }
    result
}

fn payload_step(p: &[u8]) -> isize {
    let mut result: isize = 0;
    for i in (0..=3).rev() {
        result = (result << 8) | (p[i] as isize);
    }
    result
}

/// toSeq(rw.snapshots_newest_first())
fn chain(rw: &Rewind) -> Vec<Vec<u8>> {
    rw.snapshots_newest_first().collect::<Result<Vec<_>, _>>().unwrap()
}

// --- The property --------------------------------------------------------

/// snapshot_at(k) must equal the k-th entry of the reference chain walk, and
/// the ID round-trip must land on the same bytes. `every` samples k when the
/// ring is too deep to check exhaustively in reasonable time.
/// Nim's default: `every = 1`.
fn verify_all(rw: &Rewind, label: &str, every: isize) {
    let refs = chain(rw);
    let mut bad_at: isize = -1;
    let mut bad_id: isize = -1;
    let mut bad_idx: isize = -1;
    let mut k: isize = 0;
    while k < refs.len() as isize {
        if rw.snapshot_at(k).unwrap() != refs[k as usize] && bad_at < 0 {
            bad_at = k;
        }
        let id = rw.id_at_index(k);
        if rw.index_of_id(id) != k && bad_idx < 0 {
            bad_idx = k;
        }
        if rw.snapshot_by_id(id).unwrap() != refs[k as usize] && bad_id < 0 {
            bad_id = k;
        }
        k += if k < 4 { 1 } else { every };
    }
    // The newest and oldest ends are where off-by-one bookkeeping shows up.
    if refs.len() > 1 {
        if rw.snapshot_at(refs.len() as isize - 1).unwrap() != refs[refs.len() - 1] && bad_at < 0 {
            bad_at = refs.len() as isize - 1;
        }
    }
    check(&format!("{}: snapshot_at matches the chain (depth {})", label, refs.len()), bad_at < 0);
    check(&format!("{}: index_of_id round-trips", label), bad_idx < 0);
    check(&format!("{}: snapshot_by_id matches the chain", label), bad_id < 0);
}

/// A ring with `n` pushes, keyframed densely enough that a commit must get
/// the keyframe-anchored path right rather than walking from `latest`.
fn built(n: isize, seed: u32) -> Rewind {
    let mut result = new_rewind(64 * 1024 * 1024, 10, 9);
    let mut c = new_core(seed);
    for _ in 0..n {
        advance(&mut c);
        result.push(payload(&c), Some(&mut || thumb_of(&c)));
    }
    result
}

fn main() {
    // --- 1. IDs, ordering, basic shape ---------------------------------------

    println!("== IDs and ordering ==");
    {
        let mut rw = new_rewind(8 * 1024 * 1024, 10, REWIND_KEY_EVERY);
        let mut c = new_core(0x1234_5678u32);
        check("empty ring has no IDs", rw.newest_id() == -1 && rw.oldest_id() == -1);
        check("empty ring: snapshot_at(0) is empty", rw.snapshot_at(0).unwrap().len() == 0);
        check("empty ring: snapshot_by_id(0) is empty", rw.snapshot_by_id(0).unwrap().len() == 0);
        let mut ids: Vec<isize> = Vec::new();
        for i in 0..40 {
            advance(&mut c);
            rw.push(payload(&c), Some(&mut || thumb_of(&c)));
            ids.push(rw.newest_id());
        }
        check("IDs increase by one per push", ids == (0..40).collect::<Vec<isize>>());
        check("newest_id is the last push", rw.newest_id() == 39);
        check("oldest_id is the first push", rw.oldest_id() == 0);
        check("len counts latest + deltas", rw.len() == 40);
        check("index 0 is the newest ID", rw.id_at_index(0) == 39);
        check("index 39 is the oldest ID", rw.id_at_index(39) == 0);
        check("out-of-range index has no ID", rw.id_at_index(40) == -1);
        check("unknown ID has no index", rw.index_of_id(1000) == -1);
        verify_all(&rw, "40 pushes", 1);
    }

    // --- 2. Every depth, exhaustively, small ---------------------------------

    println!("== every depth (exhaustive, no eviction) ==");
    {
        let mut rw = new_rewind(8 * 1024 * 1024, 10, REWIND_KEY_EVERY);
        let mut c = new_core(0x55AA_0001u32);
        let mut bad: isize = -1;
        for depth in 1..=45isize {
            advance(&mut c);
            rw.push(payload(&c), Some(&mut || thumb_of(&c)));
            let refs = chain(&rw);
            if refs.len() as isize != depth && bad < 0 {
                bad = depth;
            }
            for k in 0..refs.len() {
                if rw.snapshot_at(k as isize).unwrap() != refs[k] && bad < 0 {
                    bad = depth;
                }
                if rw.snapshot_by_id(rw.id_at_index(k as isize)).unwrap() != refs[k] && bad < 0 {
                    bad = depth;
                }
            }
        }
        check("all k at all depths 1..45 match the chain", bad < 0);

        // Negative control: the comparison above must be capable of failing.
        let refs = chain(&rw);
        check("negative control: neighbouring snapshots differ", refs[0] != refs[1]);
        check("negative control: a wrong index is detected", rw.snapshot_at(1).unwrap() != refs[0]);
    }

    // --- 3. Keyframes must be invisible --------------------------------------

    println!("== keyframes change cost, never content ==");
    {
        // Same payloads into two rings: one with keyframes, one without. Every
        // reconstruction must agree byte for byte at every depth.
        let mut with_kf = new_rewind(32 * 1024 * 1024, 10, 7);
        let mut no_kf = new_rewind(32 * 1024 * 1024, 10, 0);
        let mut c = new_core(0x0BAD_C0DEu32);
        let mut bad: isize = -1;
        for i in 0..120isize {
            advance(&mut c);
            let p = payload(&c);
            with_kf.push(p.clone(), None);
            no_kf.push(p, None);
            if i % 13 == 0 {
                for k in 0..with_kf.len() {
                    if with_kf.snapshot_at(k).unwrap() != no_kf.snapshot_at(k).unwrap() && bad < 0 {
                        bad = i;
                    }
                }
            }
        }
        check("keyframe seek == plain chain walk at every depth", bad < 0);
        check("keyframes cost memory", with_kf.mem_breakdown().keyframes > 0);
        check("no keyframes when disabled", no_kf.mem_breakdown().keyframes == 0);
        verify_all(&with_kf, "120 pushes, keyframes on", 1);
    }

    // --- 4. Eviction: IDs stay put, thumbnails go with their snapshot --------

    println!("== eviction ==");
    {
        // A cap small enough that the ring turns over several times.
        let mut rw = new_rewind(1024 * 1024, 10, 11);
        let mut c = new_core(0xFEED_BEEFu32);
        let mut seen: Vec<(isize, Vec<u8>)> = Vec::new();
        let mut evicted: isize = 0;
        let mut bad_stable: isize = -1;
        let mut bad_order: isize = -1;
        let mut bad_thumb: isize = -1;
        let mut bad_cap: isize = -1;
        const CAP: isize = 1024 * 1024;
        for i in 0..400isize {
            advance(&mut c);
            let p = payload(&c);
            rw.push(p.clone(), Some(&mut || thumb_of(&c)));
            seen.push((rw.newest_id(), p));
            if rw.mem_used() > CAP + CAP / REWIND_PICTURE_SHARE && bad_cap < 0 {
                bad_cap = i;
            }
            if i % 25 == 0 && i > 0 {
                // Every ID ever handed out either still reconstructs its ORIGINAL bytes
                // or is gone. Never someone else's bytes.
                for (id, want) in &seen {
                    let got = rw.snapshot_by_id(*id).unwrap();
                    if got.len() == 0 {
                        evicted += 1;
                    } else if got != *want && bad_stable < 0 {
                        bad_stable = *id;
                    }
                }
                // Thumbnails: none orphaned (every thumb's snapshot must still
                // reconstruct), none outliving its snapshot, ordering newest-first.
                let mut prev_id = isize::MAX;
                for t in 0..rw.thumb_count() {
                    let tid = rw.thumb_id(t);
                    if rw.index_of_id(tid) < 0 && bad_thumb < 0 {
                        bad_thumb = tid;
                    }
                    let snap = rw.snapshot_by_id(tid).unwrap();
                    let thumb = rw.thumb_at(t); // inflates: the pixels must come back whole
                    if snap.len() == 0 || thumb.pixels.len() as isize != THUMB_W * THUMB_H * 2 {
                        if bad_thumb < 0 {
                            bad_thumb = tid;
                        }
                    // The picture must be of the moment its ID names: both carry the
                    // step number they were captured on.
                    } else if thumb_step(&thumb) != payload_step(&snap) {
                        if bad_thumb < 0 {
                            bad_thumb = tid;
                        }
                    }
                    if tid >= prev_id && bad_order < 0 {
                        bad_order = tid;
                    }
                    prev_id = tid;
                }
            }
        }
        check("the ring actually evicted", rw.oldest_id() > 0);
        check("IDs never resolve to another moment's bytes", bad_stable < 0);
        check("evicted IDs were seen (the test exercised eviction)", evicted > 0);
        check("no orphaned or outliving thumbnails", bad_thumb < 0);
        check("thumbnail IDs are newest-first", bad_order < 0);
        check("mem_used never exceeds the cap and the thumbnails' allowance", bad_cap < 0);
        verify_all(&rw, "after eviction", 7);

        // The oldest thumbnail must not predate the oldest snapshot, and the
        // newest must not postdate the newest one.
        check(
            "thumbnails inside the retained ID range",
            rw.thumb_count() > 0
                && rw.thumb_id(0) <= rw.newest_id()
                && rw.thumb_id(rw.thumb_count() - 1) >= rw.oldest_id(),
        );
    }

    // --- 5. mem_used tells the truth -----------------------------------------

    println!("== memory accounting ==");
    {
        const MEM_CAP: isize = 1024 * 1024;
        let mut rw = new_rewind(MEM_CAP, 10, 20);
        let mut c = new_core(0xC0FF_EE01u32);
        for _ in 0..800 {
            advance(&mut c);
            rw.push(payload(&c), Some(&mut || thumb_of(&c)));
        }
        let b = rw.mem_breakdown();
        check(
            "mem_used == deltas + latest + thumbs + keyframes",
            rw.mem_used() == b.deltas + b.latest + b.thumbs + b.keyframes,
        );
        check("thumbnails are accounted", b.thumbs > 0);
        check("thumbnails are stored compressed", b.thumbs < rw.thumb_count() * THUMB_W * THUMB_H * 2);
        check("keyframes are accounted", b.keyframes > 0);
        check("the cap holds the states and keyframes", b.deltas + b.latest + b.keyframes <= MEM_CAP);
        check(
            "the thumbnails' allowance bounds the whole ring",
            rw.mem_used() <= MEM_CAP + MEM_CAP / REWIND_PICTURE_SHARE,
        );
        // Without the side tables in the accounting the ring would hold strictly
        // more history at the same cap — that difference is the bug this guards.
        let mut loose = new_rewind(MEM_CAP, 10, 0);
        let mut c2 = new_core(0xC0FF_EE01u32);
        for _ in 0..800 {
            advance(&mut c2);
            loose.push(payload(&c2), None);
        }
        check("keyframes shorten the ring (they are inside the budget)", loose.len() > rw.len());
        println!(
            "    depth with thumbs+keyframes {}, without {} (thumbs {}, keyframes {} bytes)",
            rw.len(),
            loose.len(),
            b.thumbs,
            b.keyframes
        );

        // Thumbnails inside their allowance cost no history; past it they do, and
        // the ring still never passes cap + allowance.
        fn noise_thumb(seed: isize, bytes: isize) -> RewindThumb {
            let mut result = RewindThumb { w: bytes / 2, h: 1, pixels: vec![0u8; bytes as usize] };
            let mut x: u32 = (seed as u32) * 2654435761u32 + 1;
            for i in 0..bytes as usize {
                x = x * 1664525u32 + 1013904223u32;
                result.pixels[i] = (x >> 24) as u8;
            }
            result
        }
        fn depth(thumb_bytes: isize) -> (isize, isize) {
            let mut r = new_rewind(MEM_CAP, 60, 0);
            let mut core = new_core(0xC0FF_EE01u32);
            let mut worst: isize = 0;
            for i in 0..800isize {
                advance(&mut core);
                if thumb_bytes > 0 {
                    r.push(payload(&core), Some(&mut || noise_thumb(i, thumb_bytes)));
                } else {
                    r.push(payload(&core), None);
                }
                worst = core::cmp::max(worst, r.mem_used());
            }
            (r.len(), worst)
        }
        let bare_depth = depth(0);
        let small = depth(64);
        let big = depth(64 * 1024);
        check("the ring turned over", bare_depth.0 < 800);
        check("thumbnails inside the allowance cost no history", small.0 == bare_depth.0);
        check("thumbnails past it shorten the ring", big.0 < bare_depth.0);
        check("and stay inside cap + allowance", big.1 <= MEM_CAP + MEM_CAP / REWIND_PICTURE_SHARE);
    }

    // --- 6. Thumbnail cadence ------------------------------------------------

    println!("== thumbnail cadence ==");
    {
        // One per second of history: at interval 10 (~6 pushes/s) that is every 6th
        // push, not every push.
        let mut rw = new_rewind(64 * 1024 * 1024, 10, REWIND_KEY_EVERY);
        let mut c = new_core(0x7777_0001u32);
        for _ in 0..60 {
            advance(&mut c);
            rw.push(payload(&c), Some(&mut || thumb_of(&c)));
        }
        check(&format!("60 pushes -> 10 thumbnails (got {})", rw.thumb_count()), rw.thumb_count() == 10);
        let mut spacing_ok = true;
        for t in 1..rw.thumb_count() {
            if rw.thumb_id(t - 1) - rw.thumb_id(t) != 6 {
                spacing_ok = false;
            }
        }
        check("thumbnails are 6 snapshots apart", spacing_ok);
        check("the first push is a thumbnail", rw.thumb_id(rw.thumb_count() - 1) == 0);
        // No thumbnail proc (the native GUI has no scrubber) must cost nothing.
        let mut bare = new_rewind(64 * 1024 * 1024, 10, REWIND_KEY_EVERY);
        let mut c3 = new_core(0x7777_0001u32);
        for _ in 0..60 {
            advance(&mut c3);
            bare.push(payload(&c3), None);
        }
        check("no thumbnail proc -> no thumbnails", bare.thumb_count() == 0);
        check("no thumbnail proc -> no thumbnail bytes", bare.mem_breakdown().thumbs == 0);
    }

    // --- 7. pop() seam: IDs stop being contiguous -----------------------------

    println!("== pop/push seam ==");
    {
        // Hold-to-rewind pops destructively, then the game pushes again. Fresh IDs
        // are NOT the popped ones (a stale scrubber selection must not resolve to a
        // different moment), so the retained ID sequence has a gap.
        let mut rw = new_rewind(64 * 1024 * 1024, 10, 9);
        let mut c = new_core(0x1357_9BDFu32);
        for _ in 0..80 {
            advance(&mut c);
            rw.push(payload(&c), Some(&mut || thumb_of(&c)));
        }
        let before_id = rw.newest_id();
        let mut popped_ids: Vec<isize> = Vec::new();
        for _ in 0..30 {
            popped_ids.push(rw.newest_id());
            let _ = rw.pop().unwrap();
        }
        check("pop rewinds the newest ID", rw.newest_id() == before_id - 30);
        let mut thumbs_ok = true;
        for t in 0..rw.thumb_count() {
            if rw.thumb_id(t) > rw.newest_id() {
                thumbs_ok = false;
            }
        }
        check("pop drops thumbnails newer than the new head", thumbs_ok);
        verify_all(&rw, "after 30 pops", 1);

        for _ in 0..40 {
            advance(&mut c);
            rw.push(payload(&c), Some(&mut || thumb_of(&c)));
        }
        check("new IDs are not recycled", rw.newest_id() > before_id);
        check(
            "a popped ID does not resolve",
            popped_ids.iter().all(|&it| rw.snapshot_by_id(it).unwrap().len() == 0),
        );
        verify_all(&rw, "across the seam", 1);
        let mut seam_thumbs = true;
        for t in 0..rw.thumb_count() {
            if rw.index_of_id(rw.thumb_id(t)) < 0 {
                seam_thumbs = false;
            }
        }
        check("no orphaned thumbnails across the seam", seam_thumbs);
    }

    // --- 8. rewind_to_id: committing to a moment discards the future ----------

    println!("== rewind_to_id (scrubber commit) ==");
    {
        // The scrubber's commit must leave the ring exactly as though the player
        // had held rewind to the chosen moment (same payload, history and head ID)
        // without one inflation per step. Popping is the reference.
        let mut bad_payload: isize = -1;
        let mut bad_head: isize = -1;
        let mut bad_depth: isize = -1;
        let mut bad_chain: isize = -1;
        for depth in 0..60isize {
            let mut fast = built(60, 0x0BAD_F00Du32);
            let mut slow = built(60, 0x0BAD_F00Du32);
            let target = fast.id_at_index(depth);
            let got = fast.rewind_to_id(target).unwrap();
            // Reference: pop until the head is the target. pop() returns the snapshot
            // it is leaving, so the payload we want is the one the ring holds after.
            for _ in 0..depth {
                let _ = slow.pop().unwrap();
            }
            if got != slow.snapshot_at(0).unwrap() && bad_payload < 0 {
                bad_payload = depth;
            }
            if fast.newest_id() != slow.newest_id() && bad_head < 0 {
                bad_head = depth;
            }
            if fast.len() != slow.len() && bad_depth < 0 {
                bad_depth = depth;
            }
            if chain(&fast) != chain(&slow) && bad_chain < 0 {
                bad_chain = depth;
            }
        }
        check("commit payload matches popping there", bad_payload < 0);
        check("commit leaves the same head ID as popping", bad_head < 0);
        check("commit leaves the same depth as popping", bad_depth < 0);
        check("commit leaves the same chain as popping", bad_chain < 0);
    }

    {
        let mut rw = built(60, 0x2468_ACE0u32);
        let before_len = rw.len();
        let before_id = rw.newest_id();
        check("commit to an unknown ID is empty", rw.rewind_to_id(9999).unwrap().len() == 0);
        check(
            "commit to an unknown ID mutates nothing",
            rw.len() == before_len && rw.newest_id() == before_id,
        );
        check("commit to the head is a no-op", rw.rewind_to_id(before_id).unwrap().len() > 0);
        check(
            "commit to the head leaves the ring alone",
            rw.len() == before_len && rw.newest_id() == before_id,
        );
    }

    {
        // After a commit the ring must still behave like a ring: discarded
        // snapshots' thumbnails and keyframes go with them, ID/index maps stay
        // consistent, and pushing works across the new seam.
        let mut rw = built(80, 0x7788_99AAu32);
        let target = rw.id_at_index(25);
        let dropped: Vec<isize> = (0..25).map(|it| rw.id_at_index(it)).collect();
        let _ = rw.rewind_to_id(target).unwrap();
        check(
            "commit drops the future's IDs",
            dropped.iter().all(|&it| rw.snapshot_by_id(it).unwrap().len() == 0),
        );
        let mut future_thumbs = true;
        for t in 0..rw.thumb_count() {
            if rw.thumb_id(t) > rw.newest_id() {
                future_thumbs = false;
            }
        }
        check("commit drops thumbnails from the discarded future", future_thumbs);
        let mut orphans = true;
        for t in 0..rw.thumb_count() {
            if rw.index_of_id(rw.thumb_id(t)) < 0 {
                orphans = false;
            }
        }
        check("commit leaves no orphaned thumbnails", orphans);
        verify_all(&rw, "after commit", 1);
        // mem_used must have come down with the dropped deltas, not just the head.
        let after = rw.mem_breakdown();
        check(
            "commit releases the discarded deltas' bytes",
            after.deltas + after.latest + after.thumbs + after.keyframes == rw.mem_used(),
        );

        let mut c = new_core(0x7788_99AAu32);
        for _ in 0..30 {
            advance(&mut c);
            rw.push(payload(&c), Some(&mut || thumb_of(&c)));
        }
        check("IDs are not recycled after a commit", rw.newest_id() > target);
        check(
            "committed-away IDs stay gone",
            dropped.iter().all(|&it| rw.snapshot_by_id(it).unwrap().len() == 0),
        );
        verify_all(&rw, "after commit + resume", 1);
    }

    println!("fastpack (the ring's codec: Apple LZ4 on macOS / iOS, zlib elsewhere)");
    {
        let mut seed = 0x1234_5678u32;
        let mut rnd = || -> u8 {
            seed = seed * 1664525u32 + 1013904223u32;
            (seed >> 24) as u8
        };
        let mut noise = vec![0u8; 70_000];
        for i in 0..noise.len() {
            noise[i] = rnd();
        }
        let mut sparse = vec![0u8; 600_000]; // (an XOR delta: zeros, a few changed runs)
        for k in 0..40 {
            let at = (rnd() as usize) * 2300;
            for i in 0..64 {
                sparse[at + i] = rnd();
            }
        }
        let cases: [(&str, &[u8]); 4] =
            [("empty", b""), ("one byte", b"x"), ("noise", &noise), ("a sparse delta", &sparse)];
        for (name, s) in cases {
            let p = fast_pack(s);
            check(
                &format!("round trip: {} ({} -> {} bytes)", name, s.len(), p.len()),
                fast_unpack(&p).unwrap() == s,
            );
        }
        check("a sparse delta packs small", fast_pack(&sparse).len() < sparse.len() / 20);
        check(
            "bytes round trip",
            fast_unpack_bytes(&fast_pack_bytes(&[1u8, 2, 3, 0, 0, 0, 255])).unwrap() == vec![1u8, 2, 3, 0, 0, 0, 255],
        );
        let mut bad = fast_pack(&sparse);
        bad.truncate(bad.len() / 2);
        let mut raised = false;
        if fast_unpack(&bad).is_err() {
            raised = true;
        }
        check("a truncated pack raises (not a wrong result)", raised);
        raised = false;
        if fast_unpack(b"ab").is_err() {
            raised = true;
        }
        check("too short to hold a length raises", raised);
    }

    println!();
    let failures = FAILURES.with(|f| f.get());
    if failures == 0 {
        println!("ALL REWIND TESTS PASSED");
    } else {
        println!("{} FAILURES", failures);
        std::process::exit(1);
    }
}
