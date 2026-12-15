//! Input-rollback netplay (GGPO-style) over the local 2-core link
//! (src/dingbat/gba/rollback.nim). Both peers run both cores (link.rs
//! resolves the cable); only button inputs cross the network. A mispredicted
//! remote input restores that frame's checkpoint and re-simulates. Call
//! `tick_session(localBits)` once per display frame and ship its
//! input; call `feed_remote` as peer inputs arrive.
//!
//! The session owns its Link (`sess.link`), which owns both machines
//! (see the top of link.rs). A failed checkpoint load (Nim raises a
//! StateError out of tick / feed_remote) is an `Err`.
use super::*;
use crate::common::linksync::sync_hash;

const INPUT_COUNT: isize = 10; // Input enum cardinality (UP..R)

nim_enum! {
    pub enum RollbackStatus {
        /// simulated one new frame
        Advanced,
        /// at the prediction-window limit; wait for remote input
        Stalled,
    }
}
pub struct RollbackSession {
    pub link: Link,
    pub local: isize,        // local player index (0 or 1); remote = 1-local
    pub head: isize,         // next frame to simulate; frames [0, head) done
    pub confirmed: isize,    // highest frame with real remote input (contiguous); -1 = none
    pub max_ahead: isize,    // head may lead confirmed by at most this (window)
    pub rollbacks: isize,    // telemetry: rollbacks performed
    pub stalls: isize,       // telemetry: ticks that stalled on the window
    pub replaying: bool,     // re-simulating rolled-back frames (transport mutes audio/render)
    pub local_in: Vec<u16>,  // local player's input per frame
    pub remote_in: Vec<u16>, // remote player's input per frame (valid iff remote_known)
    pub remote_known: Vec<bool>,
    pub used_remote: Vec<u16>, // remote input actually applied per frame (misprediction check)
    pub ring: Vec<LinkSnapshot>, // checkpoint ring; slot (f mod cap) holds state BEFORE frame f
    pub ring_frame: Vec<isize>, // frame each ring slot currently holds (-1 = empty)
    pub cap: isize,            // ring capacity (> max_ahead so the frontier never evicts)
    pub sync_every: isize,     // fingerprint every this many frames (0 = never)
    pub sync_next: isize,      // the next frame whose state-before is fingerprinted
    pub sync_out: Vec<(isize, u64)>, // final fingerprints, oldest first (the transport ships them)
    // the front end's ReplayMute cursor (online_link.nim): while set,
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

impl RollbackSession {
    fn grow(&mut self, f: isize) {
        if f >= self.local_in.len() as isize {
            let n = (f + 1) as usize;
            self.local_in.resize(n, 0);
            self.remote_in.resize(n, 0);
            self.remote_known.resize(n, false);
            self.used_remote.resize(n, 0);
        }
    }

    fn apply_inputs(&mut self, f: isize) {
        // Unknown remote input is predicted as the last confirmed one.
        let lb = self.local_in[f as usize];
        let rb = if self.remote_known[f as usize] {
            self.remote_in[f as usize]
        } else if self.confirmed >= 0 {
            self.remote_in[self.confirmed as usize]
        } else {
            0u16
        };
        self.used_remote[f as usize] = rb;
        let (l, r) = (self.local as usize, (1 - self.local) as usize);
        for i in 0..INPUT_COUNT {
            let input = Input::from_ord(i).unwrap();
            self.link.cores[l].handle_input(input, bit(lb, i));
            self.link.cores[r].handle_input(input, bit(rb, i));
        }
    }

    fn store_ckpt(&mut self, f: isize) {
        let idx = (f % self.cap) as usize;
        self.ring[idx] = self.link.capture_state();
        self.ring_frame[idx] = f;
    }

    fn load_ckpt(&mut self, f: isize) -> Result<(), StateError> {
        let idx = (f % self.cap) as usize;
        assert!(self.ring_frame[idx] == f, "rollback: checkpoint for frame {} evicted (window too small?)", f);
        self.link.restore_state(&self.ring[idx])
    }

    /// Both cores' portable state images, hashed (linksync.sync_hash): what the
    /// two peers compare. Equal images on web and iOS give equal fingerprints.
    pub fn fingerprint(&mut self) -> u64 {
        let mut result = 0u64;
        for core in self.link.cores.iter_mut() {
            result = sync_hash(&core.state_bytes(false), result);
        }
        result
    }

    fn sim(&mut self, f: isize) {
        self.store_ckpt(f);
        self.apply_inputs(f);
        self.link.step_frame_link();
    }

    /// Fingerprint the state before each sync_every-th frame once it is final:
    /// every input before it known (confirmed >= f-1), so no replay can change
    /// it. Once each, here, not as frames are simulated: a replay through f
    /// would pay for another (measured: 9 ms ticks on Emerald in wasm). The
    /// state is the live one at f == head, else ring slot f, put in for the
    /// fingerprint and taken out again. The window keeps f in the ring: f-1 <=
    /// confirmed and head - confirmed <= max_ahead + 1 < cap.
    fn sync_flush(&mut self) -> Result<(), StateError> {
        if self.sync_every <= 0 {
            return Ok(());
        }
        while self.sync_next <= self.head && self.confirmed >= self.sync_next - 1 {
            let f = self.sync_next;
            let h: u64;
            if f == self.head {
                h = self.fingerprint();
            } else {
                // A load drops the APU's half-filled buffer and, natively, the host's
                // audio queue: the two loads here go unheard.
                let mut audio: Vec<(bool, usize)> = Vec::new();
                for c in self.link.cores.iter_mut() {
                    audio.push((c.apu.owns_audio, c.apu.buffer_pos));
                    c.apu.owns_audio = false;
                }
                let live = self.link.capture_state();
                self.load_ckpt(f)?;
                h = self.fingerprint();
                self.link.restore_state(&live)?;
                for (i, c) in self.link.cores.iter_mut().enumerate() {
                    (c.apu.owns_audio, c.apu.buffer_pos) = audio[i];
                }
            }
            self.sync_out.push((f, h));
            self.sync_next = f + self.sync_every;
        }
        Ok(())
    }

    /// Extend the confirmed frontier over contiguously-known remote frames; if
    /// any was mispredicted, restore the frontier checkpoint and re-simulate to
    /// `head` with the corrected inputs.
    fn reconcile(&mut self) -> Result<(), StateError> {
        let mut g = self.confirmed;
        while g + 1 < self.head && g + 1 < self.remote_known.len() as isize && self.remote_known[(g + 1) as usize] {
            g += 1;
        }
        if g <= self.confirmed {
            return Ok(());
        }
        let mut mispredicted = false;
        for k in self.confirmed + 1..=g {
            if self.used_remote[k as usize] != self.remote_in[k as usize] {
                mispredicted = true;
                break;
            }
        }
        let base = self.confirmed; // frontier checkpoint is the state before base+1
        self.confirmed = g;
        if mispredicted {
            self.rollbacks += 1;
            self.load_ckpt(base + 1)?;
            self.replaying = true;
            // online_link.nim's dispatch wrapper reads `replaying`.
            if self.mute_replays {
                self.link.cores[self.local as usize].replay_mute = true;
            }
            for k in base + 1..self.head {
                self.sim(k);
            }
            self.replaying = false;
            if self.mute_replays {
                self.link.cores[self.local as usize].replay_mute = false;
            }
        }
        Ok(())
    }

    /// Ingest the remote input for `frame`: reconciles an already-predicted
    /// frame, buffers a future one. Duplicates are ignored.
    pub fn feed_remote(&mut self, frame: isize, bits: u16) -> Result<(), StateError> {
        // A peer runs at most max_ahead past the inputs it has from us, so its
        // frames stay near head; the input log grows to the frame it is given,
        // and one far-off number from the wire must not size it.
        if frame < 0 || frame > self.head + self.max_ahead + FEED_AHEAD_SLACK {
            return Ok(());
        }
        self.grow(frame);
        if self.remote_known[frame as usize] {
            return Ok(());
        }
        self.remote_in[frame as usize] = bits;
        self.remote_known[frame as usize] = true;
        self.reconcile()?;
        self.sync_flush()
    }

    /// Simulate one frame with the local input and a remote prediction. Stalls
    /// (RollbackStatus::Stalled) once `max_ahead` frames past the confirmed remote input; the
    /// transport re-presents the last frame. On RollbackStatus::Advanced the caller ships
    /// (`head-1`, localBits) to the peer.
    pub fn tick_session(&mut self, local_bits: u16) -> Result<RollbackStatus, StateError> {
        if self.head - self.confirmed > self.max_ahead {
            self.stalls += 1;
            return Ok(RollbackStatus::Stalled);
        }
        self.grow(self.head);
        self.local_in[self.head as usize] = local_bits;
        self.sim(self.head);
        self.head += 1;
        // Extend the frontier over inputs that arrived early now: left to the
        // next arrival, a quiet peer would leave this side stalled at the window
        // with the inputs it needs already in hand.
        self.reconcile()?;
        self.sync_flush()?;
        Ok(RollbackStatus::Advanced)
    }

    /// Desync-detection fingerprint; compare only at a confirmed frame.
    pub fn checksum(&mut self) -> u64 {
        self.link.state_checksum()
    }
}
