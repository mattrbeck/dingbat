//! In-process lockstep link (src/dingbat/gba/link.nim).
//!
//! N cores step in interleaved slices so none runs more than ~LINK_SLICE
//! cycles (plus one bounded step) past the laggard; the initiator's
//! EventType::Serial completion runs every peer to that cycle (run_to) before
//! data latches, so the transfer ends on all cores at the same emulated time.
//! Cross-core clocks are i64 global time = rebase offset + scheduler.cycles.
//! More: docs/dev/multiplayer.md "In-process lockstep".
//!
//! Who owns two linked machines (netcore.rs and rollback.rs follow the
//! same rule). A `Link` owns its cores (`cores: Vec<Box<Gba>>`); callers reach
//! a machine as `link.cores[i]`. In Nim the driver holds a ref to the Link and
//! its methods, running inside one core's step, reach every core through it:
//! the one being stepped (complete_multi), and one further up the stack
//! (complete_normal when both units master). Here:
//!  - a core is only stepped through `run_linked_core`, which takes it out of its
//!    slot (a stand-in `Gba` keeps the place) and moves the Link itself into
//!    the running core (`gba.serial.travel`) for the duration;
//!  - a driver method takes the Link back out of its core and swaps the core's
//!    contents into its slot (`with_link`), runs the Nim body on
//!    `link.cores[..]` as written, then undoes both.
//!
//! So at rest, and inside every Nim body, `link.cores[i]` is machine i. A
//! driver method of a core that is not running under its link (a SIOCNT read
//! from outside a step) panics; Nim would reach the link through the ref.
//! Stepping a core that is already running up the stack panics where Nim
//! would re-enter it (the `active` guard keeps both from happening).
use super::*;

/// Interleave granularity in cycles. Must stay well below the shortest
/// multi-mode round (16 bits at 115.2 kbps = 2336 cycles) so a child is
/// never a full round behind the parent when one starts.
const LINK_SLICE: isize = 512;

#[derive(Default)]
pub struct Link {
    pub cores: Vec<Box<Gba>>,
    pub offsets: Vec<i64>, // global(i) = offsets[i] + scheduler.cycles
    // Core i is being advanced up the call stack; re-entering cpu.tick
    // mid-instruction would corrupt it.
    pub active: Vec<bool>,
    pub frame_done: Vec<bool>,
    pub multi_active: bool,
    pub multi_data: [u16; 4], // latched round words (0xFFFF = absent)
    // SIO transfers initiated. Games transfer continuously while linked, so
    // a count that stops means the link is idle (multi mode stays latched).
    pub transfers: isize,
    /// The stand-in that holds core i's slot while it runs (see the top).
    pub stand_in: Vec<Option<Box<Gba>>>,
}

// ---------------- ownership plumbing (no Nim counterpart) ----------------

impl Link {
    /// Run `f` on core i with the link travelling inside it (see the top).
    pub fn run_linked_core<R>(&mut self, i: usize, f: impl FnOnce(&mut Gba) -> R) -> R {
        let stand_in = self.stand_in[i].take().expect("link: core is already running up the stack");
        let mut g = core::mem::replace(&mut self.cores[i], stand_in);
        g.serial.travel = SioTravel::Lockstep(core::mem::take(self));
        let r = f(&mut g);
        match core::mem::take(&mut g.serial.travel) {
            SioTravel::Lockstep(l) => *self = l,
            _ => unreachable!("link: travel slot lost"),
        }
        self.stand_in[i] = Some(core::mem::replace(&mut self.cores[i], g));
        r
    }
}

impl Gba {
    /// A driver method's view of its link: the link out of the running
    /// core, the core's contents in its slot, `f(link, id)`, then both back.
    fn with_link<R>(&mut self, f: impl FnOnce(&mut Link, usize) -> R) -> R {
        let id = match self.sio_driver_kind() {
            SioDriverKind::Lockstep { id } => id,
            _ => unreachable!("not a lockstep driver"),
        };
        let mut link = match core::mem::take(&mut self.serial.travel) {
            SioTravel::Lockstep(l) => l,
            _ => panic!("lockstep driver called outside its link's step"),
        };
        core::mem::swap(&mut *link.cores[id], self);
        let r = f(&mut link, id);
        core::mem::swap(&mut *link.cores[id], self);
        self.serial.travel = SioTravel::Lockstep(link);
        r
    }
}

// ---------------- clock plumbing ----------------

impl Link {
    fn now(&self, i: usize) -> i64 {
        self.offsets[i] + self.cores[i].scheduler.cycles as i64
    }
}

impl Gba {
    #[inline]
    fn advance_once(&mut self) {
        // One bounded step: cpu.tick while halted runs until wake or frame end.
        if self.cpu.halted() {
            self.sched_fast_forward();
        } else {
            self.tick();
        }
    }
}

impl Link {
    /// Advance core i until its global clock reaches `target`.
    fn run_to(&mut self, i: usize, target: i64) {
        if self.active[i] {
            return; // already being advanced up-stack
        }
        self.active[i] = true;
        let mut steps = FRAME_STEP_LIMIT;
        // offsets[i] read once: nothing a step runs changes it.
        let offset = self.offsets[i];
        self.run_linked_core(i, |gba| {
            while offset + (gba.scheduler.cycles as i64) < target && steps > 0 {
                gba.advance_once();
                steps -= 1;
            }
        });
        self.active[i] = false;
    }

    /// Advance every core one video frame, always stepping the core with the
    /// smallest global clock. Frame boundaries land at the same global cycle
    /// on every core, so none enters the next frame early.
    pub fn step_frame_link(&mut self) {
        for i in 0..self.cores.len() {
            self.frame_done[i] = false;
            self.cores[i].frame_start_cycles = self.cores[i].scheduler.cycles;
        }
        let mut steps = FRAME_STEP_LIMIT * self.cores.len() as isize; // see FRAME_STEP_LIMIT
        loop {
            let mut best: Option<usize> = None;
            let mut best_t = i64::MAX;
            for i in 0..self.cores.len() {
                if self.frame_done[i] {
                    continue;
                }
                let t = self.now(i);
                if t < best_t {
                    best = Some(i);
                    best_t = t;
                }
            }
            let Some(best) = best else {
                break;
            };
            let local_target = self.cores[best].scheduler.cycles + LINK_SLICE as CycleCount;
            self.active[best] = true;
            self.run_linked_core(best, |gba| {
                while gba.scheduler.cycles < local_target && gba.ppu.frame == 0 && steps > 0 {
                    gba.advance_once();
                    steps -= 1;
                }
            });
            self.active[best] = false;
            if self.cores[best].ppu.frame > 0 || steps == 0 {
                self.frame_done[best] = true;
            }
        }
        for i in 0..self.cores.len() {
            self.offsets[i] += self.cores[i].end_frame() as i64;
        }
    }

    // ---------------- multi-player (16-bit) mode ----------------

    fn start_multi(&mut self, parent: usize) {
        // Parent start bit: children advance to the start cycle and show busy.
        // Words latch at completion (complete_multi).
        if self.multi_active {
            return; // hardware can't restart a round in flight
        }
        self.multi_active = true;
        self.transfers += 1;
        let start_t = self.now(parent);
        for i in 0..self.cores.len() {
            if i != parent {
                self.run_to(i, start_t);
                let serial = &mut self.cores[i];
                if serial.sio_mode() == SioMode::Multi {
                    serial.serial.siocnt |= 0x0080u16; // children show busy
                }
            }
        }
        let pserial = &mut self.cores[parent];
        let c = pserial.multi_transfer_cycles();
        pserial.schedule_sio_completion(c);
    }

    fn complete_multi(&mut self, parent: usize) {
        if !self.multi_active {
            // Mode was switched mid-flight; just clear busy on the initiator.
            self.cores[parent].finish_sio_transfer();
            return;
        }
        let done_t = self.now(parent);
        for i in 0..self.cores.len() {
            if i != parent {
                self.run_to(i, done_t);
            }
        }
        // Latch SIOMLT_SEND at completion, not at start: a unit whose prior
        // serial IRQ retires late would be sampled with a stale word.
        for slot in 0..4 {
            self.multi_data[slot] = 0xFFFFu16; // absent units read all-1s
        }
        for i in 0..self.cores.len() {
            if i < 4 && self.cores[i].sio_mode() == SioMode::Multi {
                self.multi_data[i] = self.cores[i].serial.siodata8;
            }
        }
        for idx in 0..self.cores.len() {
            let core = &mut self.cores[idx];
            if core.sio_mode() == SioMode::Multi {
                for slot in 0..4 {
                    core.serial.multi_recv[slot] = self.multi_data[slot];
                }
                core.finish_sio_transfer();
            }
        }
        // A peer that overshot this completion has not serviced its serial IRQ;
        // if the next transfer completed first the IF bits would merge and the
        // handler would count one word for two (cross-game trade "communication
        // error"). Drain each IRQ-driven peer, bounded to one round and the frame.
        for i in 0..self.cores.len() {
            if i != parent && self.cores[i].sio_mode() == SioMode::Multi && self.cores[i].interrupts.reg_ie.serial() {
                let deadline = self.cores[i].scheduler.cycles + 2336 as CycleCount;
                self.run_linked_core(i, |g| {
                    while g.interrupts.reg_if.serial() && g.scheduler.cycles < deadline && g.ppu.frame == 0 {
                        g.advance_once();
                    }
                });
            }
        }
        self.multi_active = false;
    }

    // ---------------- normal (8/32-bit) mode ----------------

    fn normal_peer(&self, m: usize) -> Option<usize> {
        // A normal-mode cable connects exactly two units.
        (0..self.cores.len()).find(|&i| i != m)
    }

    fn complete_normal(&mut self, m: usize) {
        // Full-duplex exchange. GBATEK: the master's clock shifts both registers
        // whether or not the slave set its start bit; the slave gets busy-clear
        // and IRQ only if it had started.
        let Some(p) = self.normal_peer(m) else {
            self.cores[m].finish_sio_transfer();
            return;
        };
        let t = self.now(m);
        self.run_to(p, t);
        let is32 = self.cores[m].sio_mode() == SioMode::Normal32;
        let pmode = self.cores[p].sio_mode();
        if pmode == SioMode::Normal8 || pmode == SioMode::Normal32 {
            if is32 {
                let t = self.cores[m].serial.siodata32;
                self.cores[m].serial.siodata32 = self.cores[p].serial.siodata32;
                self.cores[p].serial.siodata32 = t;
            } else {
                let mb = self.cores[m].serial.siodata8 & 0x00FFu16;
                let pb = self.cores[p].serial.siodata8 & 0x00FFu16;
                self.cores[m].serial.siodata8 = (self.cores[m].serial.siodata8 & 0xFF00u16) | pb;
                self.cores[p].serial.siodata8 = (self.cores[p].serial.siodata8 & 0xFF00u16) | mb;
            }
            let slave_started = bit(self.cores[p].serial.siocnt, 7);
            self.cores[m].finish_sio_transfer();
            if slave_started {
                self.cores[p].finish_sio_transfer();
            }
        } else {
            // Peer not listening on the serial lines: its SO floats high.
            if is32 {
                self.cores[m].serial.siodata32 = 0xFFFFFFFFu32;
            } else {
                self.cores[m].serial.siodata8 |= 0x00FFu16;
            }
            self.cores[m].finish_sio_transfer();
        }
    }
}

// ---------------- driver methods ----------------

impl Gba {
    pub fn lockstep_sio_driver_siocnt_status(&mut self, mode: SioMode) -> u16 {
        match mode {
            SioMode::Multi => self.with_link(|link, id| {
                // GBATEK "SIO Multi-Player Mode": bit 2 SI = 0 parent / 1 child, bit 3
                // SD = 1 when all units are ready, bits 4-5 = unit ID, bit 6 error = 0.
                let mut v = ((id & 3) as u16) << 4;
                if id != 0 {
                    v |= 0x0004u16;
                }
                let mut all_ready = true;
                for core in link.cores.iter_mut() {
                    if core.sio_mode() != SioMode::Multi {
                        all_ready = false;
                        break;
                    }
                }
                if all_ready {
                    v |= 0x0008u16;
                }
                v
            }),
            SioMode::Normal8 | SioMode::Normal32 => self.with_link(|link, id| {
                // SI = the peer's SO (SIOCNT bit 3) while it is in a normal mode; else high.
                if let Some(p) = link.normal_peer(id) {
                    let ps = &mut link.cores[p];
                    let pm = ps.sio_mode();
                    if pm == SioMode::Normal8 || pm == SioMode::Normal32 {
                        if bit(ps.serial.siocnt, 3) { 0x0004u16 } else { 0x0000u16 }
                    } else {
                        0x0004u16
                    }
                } else {
                    0x0004u16
                }
            }),
            SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => self.sio_driver_siocnt_status(mode),
        }
    }

    pub fn lockstep_sio_driver_start(&mut self, mode: SioMode) {
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => {
                if bit(self.serial.siocnt, 0) {
                    // internal clock: this unit is the master
                    self.with_link(|link, id| {
                        link.transfers += 1;
                        let serial = &mut link.cores[id];
                        let c = serial.normal_transfer_cycles();
                        serial.schedule_sio_completion(c);
                    });
                }
            }
            SioMode::Multi => self.with_link(|link, id| {
                if id == 0 {
                    link.start_multi(id);
                } else {
                    // Children can't initiate; their start bit is a read-only busy flag.
                    let serial = &mut link.cores[id].serial;
                    serial.siocnt &= !0x0080u16;
                }
            }),
            SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => {}
        }
    }

    pub fn lockstep_sio_driver_complete(&mut self, mode: SioMode) {
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => self.with_link(|link, id| link.complete_normal(id)),
            SioMode::Multi => self.with_link(|link, id| link.complete_multi(id)),
            SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => self.finish_sio_transfer(),
        }
    }
}

// ---------------- construction ----------------

/// Wire post_init cores into a lockstep link. Core 0 is the multi-mode parent.
pub fn new_link(cores: Vec<Box<Gba>>) -> Link {
    assert!(cores.len() >= 2, "a link needs at least two cores");
    let n = cores.len();
    let mut result = Link {
        cores,
        offsets: vec![0i64; n],
        active: vec![false; n],
        frame_done: vec![false; n],
        stand_in: (0..n).map(|_| Some(Box::<Gba>::default())).collect(),
        ..Default::default()
    };
    for i in 0..n {
        let core = &mut result.cores[i];
        core.set_sio_driver(SioDriver { kind: SioDriverKind::Lockstep { id: i } });
        core.cpu.wl_cross_events = false; // advance_once's step stays one event
    }
    result
}

// ---------------- rollback support (see rollback.rs) ----------------
// Snapshots are valid at frame boundaries only (where state_payload is
// defined and where step_frame lands every core).

#[derive(Clone, Default)]
pub struct LinkSnapshot {
    pub payloads: Vec<Vec<u8>>, // each core's state_payload
    pub offsets: Vec<i64>,      // per-core global-clock rebase
    pub multi_active: bool,     // in-flight multi round straddling the boundary
    pub multi_data: [u16; 4],
    pub multi_recv: Vec<[u16; 4]>, // each core's SIOMULTI0-3 receive latches
}

impl Link {
    /// Frame-boundary only. `active`/`frame_done` are transient, so omitted.
    #[allow(clippy::field_reassign_with_default)] // fields filled per core below
    pub fn capture_state(&mut self) -> LinkSnapshot {
        let mut result = LinkSnapshot::default();
        result.payloads = vec![Vec::new(); self.cores.len()];
        result.multi_recv = vec![[0u16; 4]; self.cores.len()];
        for (i, c) in self.cores.iter_mut().enumerate() {
            result.payloads[i] = c.state_payload();
            // SIOMULTI0-3 are not in state_payload, but a re-sim can read them
            // before the frame's round re-latches; without them the replay diverges.
            result.multi_recv[i] = c.serial.multi_recv;
        }
        result.offsets = self.offsets.clone();
        result.multi_active = self.multi_active;
        result.multi_data = self.multi_data;
        result
    }

    /// Restore a snapshot from capture_state. Trusted in-process use only.
    pub fn restore_state(&mut self, s: &LinkSnapshot) -> Result<(), StateError> {
        assert!(s.payloads.len() == self.cores.len(), "snapshot core count mismatch");
        for (i, c) in self.cores.iter_mut().enumerate() {
            c.apply_state_payload(&s.payloads[i])?;
            if i < s.multi_recv.len() {
                c.serial.multi_recv = s.multi_recv[i];
            }
        }
        self.offsets = s.offsets.clone();
        self.multi_active = s.multi_active;
        self.multi_data = s.multi_data;
        Ok(())
    }

    /// FNV-1a over every core's serialized state, exchanged by peers to detect
    /// a desync. Covers only the cores: `offsets` is a local clock-rebase bias
    /// that legitimately differs between peers.
    pub fn state_checksum(&mut self) -> u64 {
        let mut result = 0xCBF29CE484222325u64;
        for c in self.cores.iter_mut() {
            for ch in c.state_payload() {
                result = (result ^ ch as u64) * 0x100000001B3u64;
            }
        }
        result
    }
}
