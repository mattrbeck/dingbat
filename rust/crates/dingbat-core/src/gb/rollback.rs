//! Port of `src/dingbat/gb/rollback.nim`: input-rollback netplay (GGPO-style)
//! over the local 2-core GB link, like gba/rollback.rs. Both peers run both
//! cores; only inputs cross the network. The transport calls
//! `tick_session(local_bits)` per frame and ships the result, and
//! `feed_remote(frame, bits)` as peer inputs arrive. Needs identical build,
//! ROM and save on both sides.
//!
//! PORT: the session owns its link (and so both machines, gb/link.rs rule).
//! Procs that restore a checkpoint return `Result` where Nim's
//! apply_state_payload raises.

use super::*;
use crate::common::linksync::*;

const INPUT_COUNT: isize = 10; // Input enum cardinality (UP..R)

/// What a state image leaves out of a joypad (live host input, and the
/// interrupt edge detector a load re-seeds from it). A checkpoint keeps them:
/// restored from the image alone, the detector would be seeded from the keys
/// of the newest frame simulated, and the re-simulated frame's press would
/// raise the joypad interrupt (IF bit 4) or not depending on when the
/// rollback came, so two peers' cores drift apart.
#[derive(Clone, Copy, Default)]
struct HeldKeys {
    down: bool,
    up: bool,
    left: bool,
    right: bool,
    start: bool,
    jselect: bool,
    b: bool,
    a: bool,
    prev_lines: u8,
}

nim_enum! {
    pub enum GbRbStatus {
        grbAdvanced, // simulated one new frame
        grbStalled,  // at the prediction-window limit; wait for remote input
    }
}
pub use GbRbStatus::*;

#[derive(Clone, Default)]
pub struct GbRollbackSession {
    pub link: GbLink,
    pub local: isize,      // local player index (0 or 1); remote = 1-local
    pub head: isize,       // next frame to simulate; frames [0, head) done
    pub confirmed: isize,  // highest frame with real remote input (contiguous); -1 = none
    pub max_ahead: isize,  // head may lead confirmed by at most this (window)
    pub rollbacks: isize,  // telemetry: rollbacks performed
    pub stalls: isize,     // telemetry: ticks that stalled on the window
    pub replaying: bool,   // true while re-simulating rolled-back frames
    local_in: Vec<u16>,    // local player's input per frame
    remote_in: Vec<u16>,   // remote player's input per frame (valid iff remote_known)
    remote_known: Vec<bool>,
    used_remote: Vec<u16>, // remote input actually applied per frame (misprediction check)
    ring: Vec<GbLinkSnapshot>, // checkpoint ring; slot (f mod cap) holds state BEFORE frame f
    ring_frame: Vec<isize>,    // frame each ring slot currently holds (-1 = empty)
    ring_keys: Vec<[HeldKeys; 2]>, // each core's HeldKeys entering that frame
    cap: isize,                // ring capacity (> max_ahead so the frontier never evicts)
    pub sync_every: isize,     // fingerprint every this many frames (0 = never)
    sync_next: isize,          // the next frame whose state-before is fingerprinted
    pub sync_out: Vec<(isize, u64)>, // final fingerprints, oldest first (the transport ships them)
    // PORT: the front end's ReplayMute cursor (online_link.nim): while set,
    // the local core's replays go unheard (its `replay_mute`). Default off.
    pub mute_replays: bool,
}

#[inline]
fn bit(v: u16, i: isize) -> bool {
    ((v >> i) & 1) != 0
}

/// `link` must be a fresh 2-core GbLink at frame 0 (both cores post_init from
/// the two players' ROM+save). `local` is which core this peer's buttons
/// drive. `max_ahead` bounds prediction depth (Nim default 12; `sync_every`
/// 120).
pub fn new_gb_rollback_session(link: GbLink, local: isize, max_ahead: isize, sync_every: isize) -> GbRollbackSession {
    assert!(local == 0 || local == 1, "local player must be 0 or 1");
    assert!(link.cores.len() == 2, "rollback session needs exactly two cores");
    let cap = max_ahead + 4;
    let mut result = GbRollbackSession {
        link: link,
        local: local,
        head: 0,
        confirmed: -1,
        max_ahead: max_ahead,
        ring: vec![GbLinkSnapshot::default(); cap as usize],
        ring_frame: vec![0isize; cap as usize],
        ring_keys: vec![[HeldKeys::default(); 2]; cap as usize],
        cap: cap,
        sync_every: sync_every,
        sync_next: sync_every,
        ..Default::default()
    };
    for i in 0..cap as usize {
        result.ring_frame[i] = -1;
    }
    result
}

const FEED_AHEAD_SLACK: isize = 600;
// Frames past head + max_ahead a peer's input is still taken at (10 s).

fn grow(sess: &mut GbRollbackSession, f: isize) {
    if f >= sess.local_in.len() as isize {
        let n = (f + 1) as usize;
        sess.local_in.resize(n, 0);
        sess.remote_in.resize(n, 0);
        sess.remote_known.resize(n, false);
        sess.used_remote.resize(n, 0);
    }
}

fn apply_inputs(sess: &mut GbRollbackSession, f: isize) {
    // Real remote input if known, else predict "same as the last confirmed".
    let fu = f as usize;
    let lb = sess.local_in[fu];
    let rb = if sess.remote_known[fu] {
        sess.remote_in[fu]
    } else if sess.confirmed >= 0 {
        sess.remote_in[sess.confirmed as usize]
    } else {
        0u16
    };
    sess.used_remote[fu] = rb;
    let lc = sess.local as usize;
    let rc = (1 - sess.local) as usize;
    for i in 0..INPUT_COUNT {
        let inp = Input::from_ord(i).unwrap();
        handle_input(&mut sess.link.cores[lc], inp, bit(lb, i));
        handle_input(&mut sess.link.cores[rc], inp, bit(rb, i));
    }
}

fn store_ckpt(sess: &mut GbRollbackSession, f: isize) {
    let idx = (f % sess.cap) as usize;
    sess.ring[idx] = capture_state(&mut sess.link);
    sess.ring_frame[idx] = f;
    for p in 0..=1 {
        let j = &sess.link.cores[p].joypad;
        sess.ring_keys[idx][p] = HeldKeys {
            down: j.down,
            up: j.up,
            left: j.left,
            right: j.right,
            start: j.start,
            jselect: j.jselect,
            b: j.b,
            a: j.a,
            prev_lines: j.prev_lines,
        };
    }
}

fn load_ckpt(sess: &mut GbRollbackSession, f: isize) -> Result<(), StateError> {
    let idx = (f % sess.cap) as usize;
    assert!(
        sess.ring_frame[idx] == f,
        "rollback: checkpoint for frame {} evicted (window too small?)",
        f
    );
    restore_state(&mut sess.link, &sess.ring[idx])?;
    for p in 0..=1 {
        let k = sess.ring_keys[idx][p];
        let j = &mut sess.link.cores[p].joypad;
        j.down = k.down;
        j.up = k.up;
        j.left = k.left;
        j.right = k.right;
        j.start = k.start;
        j.jselect = k.jselect;
        j.b = k.b;
        j.a = k.a;
        j.prev_lines = k.prev_lines;
    }
    Ok(())
}

/// Both cores' portable state images, hashed (linksync.sync_hash): what the
/// two peers compare, as gba/rollback.rs.
pub fn fingerprint(sess: &mut GbRollbackSession) -> u64 {
    let mut result = 0u64;
    for core in sess.link.cores.iter_mut() {
        result = sync_hash(&state_bytes(core, false), result);
    }
    result
}

fn sim(sess: &mut GbRollbackSession, f: isize) {
    // Snapshot the state entering frame f, apply its inputs, advance one frame.
    store_ckpt(sess, f);
    apply_inputs(sess, f);
    step_frame_link(&mut sess.link);
}

/// Fingerprint the state before each sync_every-th frame once it is final:
/// every input before it known (confirmed >= f-1), so no replay can change
/// it. Once each, here, not as frames are simulated. The state is the live
/// one at f == head, else ring slot f, put in for the fingerprint and taken
/// out again.
fn sync_flush(sess: &mut GbRollbackSession) -> Result<(), StateError> {
    if sess.sync_every <= 0 {
        return Ok(());
    }
    while sess.sync_next <= sess.head && sess.confirmed >= sess.sync_next - 1 {
        let f = sess.sync_next;
        let h: u64;
        if f == sess.head {
            h = fingerprint(sess);
        } else {
            // The live HeldKeys go back too: load_ckpt puts frame f's in, and
            // the next frame's joypad interrupt edge reads them. And the APU's
            // output: the two loads here go unheard.
            let mut audio: Vec<(bool, isize)> = Vec::new();
            for c in sess.link.cores.iter_mut() {
                audio.push((c.apu.owns_audio, c.apu.buffer_pos));
                c.apu.owns_audio = false;
            }
            let live = capture_state(&mut sess.link);
            let mut keys = [HeldKeys::default(); 2];
            for p in 0..=1 {
                let j = &sess.link.cores[p].joypad;
                keys[p] = HeldKeys {
                    down: j.down,
                    up: j.up,
                    left: j.left,
                    right: j.right,
                    start: j.start,
                    jselect: j.jselect,
                    b: j.b,
                    a: j.a,
                    prev_lines: j.prev_lines,
                };
            }
            load_ckpt(sess, f)?;
            h = fingerprint(sess);
            restore_state(&mut sess.link, &live)?;
            for p in 0..=1 {
                let k = keys[p];
                let j = &mut sess.link.cores[p].joypad;
                j.down = k.down;
                j.up = k.up;
                j.left = k.left;
                j.right = k.right;
                j.start = k.start;
                j.jselect = k.jselect;
                j.b = k.b;
                j.a = k.a;
                j.prev_lines = k.prev_lines;
            }
            for (i, c) in sess.link.cores.iter_mut().enumerate() {
                (c.apu.owns_audio, c.apu.buffer_pos) = audio[i];
            }
        }
        sess.sync_out.push((f, h));
        sess.sync_next = f + sess.sync_every;
    }
    Ok(())
}

/// Extend the confirmed frontier over contiguously-known remote frames,
/// rolling back + re-simulating only on a genuine misprediction.
fn reconcile(sess: &mut GbRollbackSession) -> Result<(), StateError> {
    let mut g = sess.confirmed;
    while g + 1 < sess.head && g + 1 < sess.remote_known.len() as isize && sess.remote_known[(g + 1) as usize] {
        g += 1;
    }
    if g <= sess.confirmed {
        return Ok(());
    }
    let mut mispredicted = false;
    for k in sess.confirmed + 1..=g {
        if sess.used_remote[k as usize] != sess.remote_in[k as usize] {
            mispredicted = true;
            break;
        }
    }
    let base = sess.confirmed;
    sess.confirmed = g;
    if mispredicted {
        sess.rollbacks += 1;
        load_ckpt(sess, base + 1)?;
        sess.replaying = true;
        // PORT: online_link.nim's dispatch wrapper reads `replaying`.
        if sess.mute_replays {
            sess.link.cores[sess.local as usize].replay_mute = true;
        }
        for k in base + 1..sess.head {
            sim(sess, k);
        }
        sess.replaying = false;
        if sess.mute_replays {
            sess.link.cores[sess.local as usize].replay_mute = false;
        }
    }
    Ok(())
}

/// Ingest a remote player's input for `frame`. May reconcile/rollback a
/// predicted frame or buffer a future one. Duplicates ignored.
pub fn feed_remote(sess: &mut GbRollbackSession, frame: isize, bits: u16) -> Result<(), StateError> {
    // A peer runs at most max_ahead past the inputs it has from us, so its
    // frames stay near head; one far-off number from the wire must not size
    // the input log.
    if frame < 0 || frame > sess.head + sess.max_ahead + FEED_AHEAD_SLACK {
        return Ok(());
    }
    grow(sess, frame);
    if sess.remote_known[frame as usize] {
        return Ok(());
    }
    sess.remote_in[frame as usize] = bits;
    sess.remote_known[frame as usize] = true;
    reconcile(sess)?;
    sync_flush(sess)
}

/// Simulate one presentation frame with the local input and prediction.
/// STALL if we are already `max_ahead` past the confirmed remote input. On
/// grbAdvanced the caller ships (`head-1`, local_bits) to the peer.
// PORT: Nim `tick(sess)`; renamed, cpu.rs has `tick(gb)`.
pub fn tick_session(sess: &mut GbRollbackSession, local_bits: u16) -> Result<GbRbStatus, StateError> {
    if sess.head - sess.confirmed > sess.max_ahead {
        sess.stalls += 1;
        return Ok(grbStalled);
    }
    let head = sess.head;
    grow(sess, head);
    sess.local_in[head as usize] = local_bits;
    sim(sess, head);
    sess.head += 1;
    // Extend the frontier over remote inputs that arrived early (nothing
    // re-runs); waiting for the next arrival would stall this side at the
    // window if the peer goes quiet.
    reconcile(sess)?;
    sync_flush(sess)?;
    Ok(grbAdvanced)
}

/// State fingerprint for periodic desync detection between peers. Compare
/// only at a CONFIRMED frame; a mismatch means a determinism gap.
pub fn checksum(sess: &mut GbRollbackSession) -> u64 {
    state_checksum(&mut sess.link)
}

// Rendering is the transport's job; a peer shows its own player (sess.local).
