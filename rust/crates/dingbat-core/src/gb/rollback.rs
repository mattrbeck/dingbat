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
    pub local: isize,     // local player index (0 or 1); remote = 1-local
    pub head: isize,      // next frame to simulate; frames [0, head) done
    pub confirmed: isize, // highest frame with real remote input (contiguous); -1 = none
    pub max_ahead: isize, // head may lead confirmed by at most this (window)
    pub rollbacks: isize, // telemetry: rollbacks performed
    pub stalls: isize,    // telemetry: ticks that stalled on the window
    pub replaying: bool,  // true while re-simulating rolled-back frames
    local_in: Vec<u16>,   // local player's input per frame
    remote_in: Vec<u16>,  // remote player's input per frame (valid iff remote_known)
    remote_known: Vec<bool>,
    used_remote: Vec<u16>,         // remote input actually applied per frame (misprediction check)
    ring: Vec<GbLinkSnapshot>,     // checkpoint ring; slot (f mod cap) holds state BEFORE frame f
    ring_frame: Vec<isize>,        // frame each ring slot currently holds (-1 = empty)
    ring_keys: Vec<[HeldKeys; 2]>, // each core's HeldKeys entering that frame
    cap: isize,                    // ring capacity (> max_ahead so the frontier never evicts)
    pub sync_every: isize,         // fingerprint every this many frames (0 = never)
    sync_next: isize,              // the next frame whose state-before is fingerprinted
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

impl GbRollbackSession {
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
        // Real remote input if known, else predict "same as the last confirmed".
        let fu = f as usize;
        let lb = self.local_in[fu];
        let rb = if self.remote_known[fu] {
            self.remote_in[fu]
        } else if self.confirmed >= 0 {
            self.remote_in[self.confirmed as usize]
        } else {
            0u16
        };
        self.used_remote[fu] = rb;
        let lc = self.local as usize;
        let rc = (1 - self.local) as usize;
        for i in 0..INPUT_COUNT {
            let inp = Input::from_ord(i).unwrap();
            self.link.cores[lc].handle_input(inp, bit(lb, i));
            self.link.cores[rc].handle_input(inp, bit(rb, i));
        }
    }

    fn store_ckpt(&mut self, f: isize) {
        let idx = (f % self.cap) as usize;
        self.ring[idx] = self.link.capture_state();
        self.ring_frame[idx] = f;
        for p in 0..=1 {
            let j = &self.link.cores[p].joypad;
            self.ring_keys[idx][p] = HeldKeys {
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

    fn load_ckpt(&mut self, f: isize) -> Result<(), StateError> {
        let idx = (f % self.cap) as usize;
        assert!(self.ring_frame[idx] == f, "rollback: checkpoint for frame {} evicted (window too small?)", f);
        self.link.restore_state(&self.ring[idx])?;
        for p in 0..=1 {
            let k = self.ring_keys[idx][p];
            let j = &mut self.link.cores[p].joypad;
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
    pub fn fingerprint(&mut self) -> u64 {
        let mut result = 0u64;
        for core in self.link.cores.iter_mut() {
            result = sync_hash(&core.state_bytes(false), result);
        }
        result
    }

    fn sim(&mut self, f: isize) {
        // Snapshot the state entering frame f, apply its inputs, advance one frame.
        self.store_ckpt(f);
        self.apply_inputs(f);
        self.link.step_frame_link();
    }

    /// Fingerprint the state before each sync_every-th frame once it is final:
    /// every input before it known (confirmed >= f-1), so no replay can change
    /// it. Once each, here, not as frames are simulated. The state is the live
    /// one at f == head, else ring slot f, put in for the fingerprint and taken
    /// out again.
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
                // The live HeldKeys go back too: load_ckpt puts frame f's in, and
                // the next frame's joypad interrupt edge reads them. And the APU's
                // output: the two loads here go unheard.
                let mut audio: Vec<(bool, isize)> = Vec::new();
                for c in self.link.cores.iter_mut() {
                    audio.push((c.apu.owns_audio, c.apu.buffer_pos));
                    c.apu.owns_audio = false;
                }
                let live = self.link.capture_state();
                let mut keys = [HeldKeys::default(); 2];
                for p in 0..=1 {
                    let j = &self.link.cores[p].joypad;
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
                self.load_ckpt(f)?;
                h = self.fingerprint();
                self.link.restore_state(&live)?;
                for p in 0..=1 {
                    let k = keys[p];
                    let j = &mut self.link.cores[p].joypad;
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
                for (i, c) in self.link.cores.iter_mut().enumerate() {
                    (c.apu.owns_audio, c.apu.buffer_pos) = audio[i];
                }
            }
            self.sync_out.push((f, h));
            self.sync_next = f + self.sync_every;
        }
        Ok(())
    }

    /// Extend the confirmed frontier over contiguously-known remote frames,
    /// rolling back + re-simulating only on a genuine misprediction.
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
        let base = self.confirmed;
        self.confirmed = g;
        if mispredicted {
            self.rollbacks += 1;
            self.load_ckpt(base + 1)?;
            self.replaying = true;
            // PORT: online_link.nim's dispatch wrapper reads `replaying`.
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

    /// Ingest a remote player's input for `frame`. May reconcile/rollback a
    /// predicted frame or buffer a future one. Duplicates ignored.
    pub fn feed_remote(&mut self, frame: isize, bits: u16) -> Result<(), StateError> {
        // A peer runs at most max_ahead past the inputs it has from us, so its
        // frames stay near head; one far-off number from the wire must not size
        // the input log.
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

    /// Simulate one presentation frame with the local input and prediction.
    /// STALL if we are already `max_ahead` past the confirmed remote input. On
    /// grbAdvanced the caller ships (`head-1`, local_bits) to the peer.
    // PORT: Nim `tick(sess)`; renamed, cpu.rs has `tick(gb)`.
    pub fn tick_session(&mut self, local_bits: u16) -> Result<GbRbStatus, StateError> {
        if self.head - self.confirmed > self.max_ahead {
            self.stalls += 1;
            return Ok(grbStalled);
        }
        let head = self.head;
        self.grow(head);
        self.local_in[head as usize] = local_bits;
        self.sim(head);
        self.head += 1;
        // Extend the frontier over remote inputs that arrived early (nothing
        // re-runs); waiting for the next arrival would stall this side at the
        // window if the peer goes quiet.
        self.reconcile()?;
        self.sync_flush()?;
        Ok(grbAdvanced)
    }

    /// State fingerprint for periodic desync detection between peers. Compare
    /// only at a CONFIRMED frame; a mismatch means a determinism gap.
    pub fn checksum(&mut self) -> u64 {
        self.link.state_checksum()
    }
}

// Rendering is the transport's job; a peer shows its own player (sess.local).
