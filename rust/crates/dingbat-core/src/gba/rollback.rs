//! Input-rollback netplay (GGPO-style) over the local 2-core link
//! (src/dingbat/gba/rollback.nim). Both peers run both cores (link.rs
//! resolves the cable); only button inputs cross the network. A mispredicted
//! remote input restores that frame's checkpoint and re-simulates. Call
//! `tick_session(localBits)` once per display frame and ship its
//! input; call `feed_remote` as peer inputs arrive.
//!
//! PORT: the session owns its Link (`sess.link`), which owns both machines
//! (see the top of link.rs). A failed checkpoint load (Nim raises a
//! StateError out of tick / feed_remote) is an `Err`.
use super::*;
use crate::common::linksync::sync_hash;

const INPUT_COUNT: isize = 10; // Input enum cardinality (UP..R)

nim_enum! {
    pub enum RollbackStatus {
        /// simulated one new frame
        rbAdvanced,
        /// at the prediction-window limit; wait for remote input
        rbStalled,
    }
}
pub use RollbackStatus::*;

pub struct RollbackSession {
    pub link: Link,
    pub local: isize,      // local player index (0 or 1); remote = 1-local
    pub head: isize,       // next frame to simulate; frames [0, head) done
    pub confirmed: isize,  // highest frame with real remote input (contiguous); -1 = none
    pub max_ahead: isize,  // head may lead confirmed by at most this (window)
    pub rollbacks: isize,  // telemetry: rollbacks performed
    pub stalls: isize,     // telemetry: ticks that stalled on the window
    pub replaying: bool,   // re-simulating rolled-back frames (transport mutes audio/render)
    pub local_in: Vec<u16>,     // local player's input per frame
    pub remote_in: Vec<u16>,    // remote player's input per frame (valid iff remote_known)
    pub remote_known: Vec<bool>,
    pub used_remote: Vec<u16>,  // remote input actually applied per frame (misprediction check)
    pub ring: Vec<LinkSnapshot>, // checkpoint ring; slot (f mod cap) holds state BEFORE frame f
    pub ring_frame: Vec<isize>,  // frame each ring slot currently holds (-1 = empty)
    pub cap: isize,              // ring capacity (> max_ahead so the frontier never evicts)
    pub sync_every: isize,       // fingerprint every this many frames (0 = never)
    pub sync_next: isize,        // the next frame whose state-before is fingerprinted
    pub sync_out: Vec<(isize, u64)>, // final fingerprints, oldest first (the transport ships them)
    // PORT: the front end's ReplayMute cursor (online_link.nim): while set,
    // the local core's replays go unheard (its `replay_mute`). Default off.
    pub mute_replays: bool,
}

#[inline]
fn bit(v: u16, i: isize) -> bool {
    ((v >> i) & 1) != 0
}

/// `link` must be a fresh 2-core Link at frame 0. `local` is the core this
/// peer's buttons drive. `max_ahead` bounds prediction depth; pick it above
/// the round-trip in frames. (Nim defaults: max_ahead = 12, sync_every = 120.)
pub fn new_rollback_session(link: Link, local: isize, max_ahead: isize, sync_every: isize) -> RollbackSession {
    assert!(local == 0 || local == 1, "local player must be 0 or 1");
    assert!(link.cores.len() == 2, "rollback session needs exactly two cores");
    let cap = max_ahead + 4;
    let mut result = RollbackSession {
        link,
        local,
        head: 0,
        confirmed: -1,
        max_ahead,
        rollbacks: 0,
        stalls: 0,
        replaying: false,
        local_in: Vec::new(),
        remote_in: Vec::new(),
        remote_known: Vec::new(),
        used_remote: Vec::new(),
        ring: vec![LinkSnapshot::default(); cap as usize],
        ring_frame: vec![0isize; cap as usize],
        cap,
        sync_every,
        sync_next: sync_every,
        sync_out: Vec::new(),
        mute_replays: false,
    };
    for i in 0..cap as usize {
        result.ring_frame[i] = -1;
    }
    result
}

/// Frames past head + max_ahead a peer's input is still taken at (10 s).
const FEED_AHEAD_SLACK: isize = 600;

fn grow(sess: &mut RollbackSession, f: isize) {
    if f >= sess.local_in.len() as isize {
        let n = (f + 1) as usize;
        sess.local_in.resize(n, 0);
        sess.remote_in.resize(n, 0);
        sess.remote_known.resize(n, false);
        sess.used_remote.resize(n, 0);
    }
}

fn apply_inputs(sess: &mut RollbackSession, f: isize) {
    // Unknown remote input is predicted as the last confirmed one.
    let lb = sess.local_in[f as usize];
    let rb = if sess.remote_known[f as usize] {
        sess.remote_in[f as usize]
    } else if sess.confirmed >= 0 {
        sess.remote_in[sess.confirmed as usize]
    } else {
        0u16
    };
    sess.used_remote[f as usize] = rb;
    let (l, r) = (sess.local as usize, (1 - sess.local) as usize);
    for i in 0..INPUT_COUNT {
        let input = Input::from_ord(i).unwrap();
        handle_input(&mut sess.link.cores[l], input, bit(lb, i));
        handle_input(&mut sess.link.cores[r], input, bit(rb, i));
    }
}

fn store_ckpt(sess: &mut RollbackSession, f: isize) {
    let idx = (f % sess.cap) as usize;
    sess.ring[idx] = capture_state(&mut sess.link);
    sess.ring_frame[idx] = f;
}

fn load_ckpt(sess: &mut RollbackSession, f: isize) -> Result<(), StateError> {
    let idx = (f % sess.cap) as usize;
    assert!(
        sess.ring_frame[idx] == f,
        "rollback: checkpoint for frame {} evicted (window too small?)",
        f
    );
    restore_state(&mut sess.link, &sess.ring[idx])
}

/// Both cores' portable state images, hashed (linksync.sync_hash): what the
/// two peers compare. Equal images on web and iOS give equal fingerprints.
pub fn fingerprint(sess: &mut RollbackSession) -> u64 {
    let mut result = 0u64;
    for core in sess.link.cores.iter_mut() {
        result = sync_hash(&state_bytes(core, false), result);
    }
    result
}

fn sim(sess: &mut RollbackSession, f: isize) {
    store_ckpt(sess, f);
    apply_inputs(sess, f);
    step_frame_link(&mut sess.link);
}

/// Fingerprint the state before each sync_every-th frame once it is final:
/// every input before it known (confirmed >= f-1), so no replay can change
/// it. Once each, here, not as frames are simulated. The state is the live
/// one at f == head, else ring slot f, put in for the fingerprint and taken
/// out again.
fn sync_flush(sess: &mut RollbackSession) -> Result<(), StateError> {
    if sess.sync_every <= 0 {
        return Ok(());
    }
    while sess.sync_next <= sess.head && sess.confirmed >= sess.sync_next - 1 {
        let f = sess.sync_next;
        let h: u64;
        if f == sess.head {
            h = fingerprint(sess);
        } else {
            // A load drops the APU's half-filled buffer and, natively, the host's
            // audio queue: the two loads here go unheard.
            let mut audio: Vec<(bool, isize)> = Vec::new();
            for c in sess.link.cores.iter_mut() {
                audio.push((c.apu.owns_audio, c.apu.buffer_pos));
                c.apu.owns_audio = false;
            }
            let live = capture_state(&mut sess.link);
            load_ckpt(sess, f)?;
            h = fingerprint(sess);
            restore_state(&mut sess.link, &live)?;
            for (i, c) in sess.link.cores.iter_mut().enumerate() {
                (c.apu.owns_audio, c.apu.buffer_pos) = audio[i];
            }
        }
        sess.sync_out.push((f, h));
        sess.sync_next = f + sess.sync_every;
    }
    Ok(())
}

/// Extend the confirmed frontier over contiguously-known remote frames; if
/// any was mispredicted, restore the frontier checkpoint and re-simulate to
/// `head` with the corrected inputs.
fn reconcile(sess: &mut RollbackSession) -> Result<(), StateError> {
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
    let base = sess.confirmed; // frontier checkpoint is the state before base+1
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

/// Ingest the remote input for `frame`: reconciles an already-predicted
/// frame, buffers a future one. Duplicates are ignored.
pub fn feed_remote(sess: &mut RollbackSession, frame: isize, bits: u16) -> Result<(), StateError> {
    // A peer runs at most max_ahead past the inputs it has from us, so its
    // frames stay near head; the input log grows to the frame it is given,
    // and one far-off number from the wire must not size it.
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

/// Simulate one frame with the local input and a remote prediction. Stalls
/// (rbStalled) once `max_ahead` frames past the confirmed remote input; the
/// transport re-presents the last frame. On rbAdvanced the caller ships
/// (`head-1`, localBits) to the peer.
/// PORT: Nim `tick(sess, localBits)`; the name is the CPU's.
pub fn tick_session(sess: &mut RollbackSession, local_bits: u16) -> Result<RollbackStatus, StateError> {
    if sess.head - sess.confirmed > sess.max_ahead {
        sess.stalls += 1;
        return Ok(rbStalled);
    }
    grow(sess, sess.head);
    sess.local_in[sess.head as usize] = local_bits;
    sim(sess, sess.head);
    sess.head += 1;
    // Extend the frontier over inputs that arrived early now: left to the
    // next arrival, a quiet peer would leave this side stalled at the window
    // with the inputs it needs already in hand.
    reconcile(sess)?;
    sync_flush(sess)?;
    Ok(rbAdvanced)
}

/// Desync-detection fingerprint; compare only at a confirmed frame.
pub fn checksum(sess: &mut RollbackSession) -> u64 {
    state_checksum(&mut sess.link)
}
