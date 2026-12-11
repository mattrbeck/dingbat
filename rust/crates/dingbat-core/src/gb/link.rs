//! Port of `src/dingbat/gb/link.nim`: the in-process lockstep link between
//! two GB/GBC cores, stepped in LINK_SLICE slices. The master shifts off its
//! own clock (serial.rs); on the 8th shift the peer is advanced to that time
//! and the bytes swap. run_to() is the boundary a network transport would
//! replace. Global time is in scheduler (CPU) cycles.
//!
//! OWNERSHIP OF TWO LINKED MACHINES (Nim: the link and each core's
//! driver hold refs to both cores). The rule, also for gba/link.rs:
//! 1. The link owns its machines, one slot each (`cores: Vec<Box<Gb>>`). At
//!    rest every machine is in its slot: `link.cores[i]` is the machine.
//! 2. To run core i the link LENDS it (`lend`): the slot gets a stand-in from
//!    `spares`, and the link itself (`mem::take`, a few pointer moves) rides
//!    in core i's driver (`LockstepGbSerialDriver.link`) until the run
//!    returns, then both go back. So a driver method, which is handed core i
//!    as `gb`, has the whole link.
//! 3. A driver method PARKS its machine for its whole body (`park`: swap `gb`
//!    with the stand-in in slot i, and back at the end). The body then reaches
//!    every core as `link.cores[j]`, exactly as the Nim does, and may lend
//!    another core (run_to) whose own driver reaches this one.
//! 4. `active[i]` (as in Nim) keeps a lent or parked core from being run
//!    again. A linked core is run only through its link: its driver panics if
//!    it is called without the link on board.

use super::*;

const LINK_SLICE: isize = 512;
// Interleave granularity in cycles: one normal-clock bit period. Faster CGB
// transfers still complete exactly (run_to).

#[derive(Clone, Default)]
pub struct GbLink {
    pub cores: Vec<Box<Gb>>,
    // global(i) = offsets[i] + scheduler.cycles, updated per-frame rebase.
    offsets: Vec<i64>,
    // Re-entrancy guard: core i is being advanced up-stack.
    active: Vec<bool>,
    frame_done: Vec<bool>,
    // Completed transfers; not advancing = idle (as gba/link.rs).
    pub transfers: usize,
    // stand-ins for lent machines (rule 2); no Nim counterpart.
    #[allow(clippy::vec_box)] // lending a machine moves a pointer, not the machine
    spares: Vec<Box<Gb>>,
}

/// Nim `LockstepGbSerialDriver = ref object of GbSerialDriver`.
#[derive(Clone, Default)]
pub struct LockstepGbSerialDriver {
    // Nim's `link` ref; here the link itself, on board only while this
    // core runs (rule 2).
    pub link: Option<GbLink>,
    pub id: usize,
}

// ---------------- lending (rules 2 and 3) ----------------

impl Gb {
    fn lockstep_driver(&mut self) -> &mut LockstepGbSerialDriver {
        match &mut self.serial.driver.as_deref_mut().expect("serial driver is nil").kind {
            GbSerialDriverKind::Lockstep(d) => d,
            _ => panic!("GB link: core's serial driver is not the link's"),
        }
    }
}

impl GbLink {
    /// Run `run` on core i with the link on board its driver (rule 2).
    fn lend<R>(&mut self, i: usize, run: impl FnOnce(&mut Gb) -> R) -> R {
        let spare = self.spares.pop().unwrap_or_default();
        let mut core = core::mem::replace(&mut self.cores[i], spare);
        core.lockstep_driver().link = Some(core::mem::take(self));
        let r = run(&mut core);
        *self = core.lockstep_driver().link.take().expect("GB link: lent core lost its link");
        let spare = core::mem::replace(&mut self.cores[i], core);
        self.spares.push(spare);
        r
    }

    /// Swap `gb` (core i, lent) with the stand-in in its slot; a second call
    /// swaps back (rule 3).
    fn park(&mut self, i: usize, gb: &mut Gb) {
        core::mem::swap(gb, &mut *self.cores[i]);
    }

    // ---------------- clock plumbing ----------------

    fn now(&self, i: usize) -> i64 {
        self.offsets[i] + self.cores[i].scheduler.cycles as i64
    }

    /// Advance core i until its global clock reaches `target` (the network
    /// transport boundary).
    fn run_to(&mut self, i: usize, target: i64) {
        if self.active[i] {
            return; // already being advanced up-stack
        }
        self.active[i] = true;
        // offsets[i] read once: nothing moves it while core i runs.
        let offset = self.offsets[i];
        let mut steps = FRAME_STEP_LIMIT;
        self.lend(i, |gb| {
            while offset + (gb.scheduler.cycles as i64) < target && steps > 0 {
                gb.tick();
                steps -= 1;
            }
        });
        self.active[i] = false;
    }

    /// Advance every core by one video frame, interleaved in bounded slices:
    /// always advance the core with the smallest global clock.
    pub fn step_frame_link(&mut self) {
        for i in 0..self.cores.len() {
            self.frame_done[i] = false;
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
            self.lend(best, |gb| {
                while gb.scheduler.cycles < local_target && !gb.ppu.frame && steps > 0 {
                    gb.tick();
                    steps -= 1;
                }
            });
            self.active[best] = false;
            if self.cores[best].ppu.frame || steps == 0 {
                self.frame_done[best] = true;
            }
        }
        for i in 0..self.cores.len() {
            self.cores[i].ppu.frame = false;
            // gb_rebase, not scheduler.rebase: the APU deadlines live outside the
            // event array (gb/apu.rs).
            let r = self.cores[i].gb_rebase();
            self.offsets[i] += r as i64;
        }
    }
}

// Debug hook per completed transfer (feature gbLinkTrace, Nim -d:gbLinkTrace).
#[cfg(feature = "gbLinkTrace")]
pub type GbTransferHook = Box<dyn FnMut(isize, u8, u8, u8, bool)>;
#[cfg(feature = "gbLinkTrace")]
thread_local! {
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static onGbTransfer: core::cell::RefCell<Option<GbTransferHook>> = const { core::cell::RefCell::new(None) };
    // transfers where the peer was also internal-clock
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static bothInternalCount: core::cell::Cell<isize> = const { core::cell::Cell::new(0) };
}

// ---------------- transfer resolution ----------------

impl GbLink {
    fn peer_of(&self, m: usize) -> Option<usize> {
        // A link cable connects exactly two units.
        (0..self.cores.len()).find(|&i| i != m)
    }

    fn complete_transfer(&mut self, m: usize) {
        // Core m's master transfer shifted its 8th bit: advance the peer and swap.
        // The slave completes (SC.7 clear + IRQ) only if listening.
        let mu = m;
        let Some(p) = self.peer_of(m) else {
            self.cores[mu].serial_finish_transfer();
            return;
        };
        let t = self.now(m);
        self.run_to(p, t);
        self.transfers += 1;
        let pu = p;
        // Captured before the exchange rewrites SB; for the gbLinkTrace hook.
        #[cfg(feature = "gbLinkTrace")]
        let master_out = self.cores[mu].serial.out_latch;
        #[cfg(feature = "gbLinkTrace")]
        let mut slave_out = 0xFFu8;
        #[cfg(feature = "gbLinkTrace")]
        let mut slave_got_irq = false;
        // Swap only with a LISTENING slave (SC.0 = 0, SC.7 = 1). An unarmed peer
        // does not drive SO: the master reads 0xFF.
        let slave_listening = (self.cores[pu].serial.sc & 0x81) == 0x80;
        if slave_listening {
            #[cfg(feature = "gbLinkTrace")]
            {
                slave_out = self.cores[pu].serial.sb;
            }
            self.cores[mu].serial.sb = self.cores[pu].serial.sb;
            self.cores[pu].serial.sb = self.cores[mu].serial.out_latch;
            self.cores[mu].serial_finish_transfer();
            self.cores[pu].serial_finish_transfer();
            #[cfg(feature = "gbLinkTrace")]
            {
                slave_got_irq = true;
            }
        } else {
            self.cores[mu].serial.sb = 0xFFu8;
            self.cores[mu].serial_finish_transfer();
            #[cfg(feature = "gbLinkTrace")]
            {
                if (self.cores[pu].serial.sc & 0x01) != 0 {
                    bothInternalCount.with(|c| c.set(c.get() + 1));
                }
            }
        }
        #[cfg(feature = "gbLinkTrace")]
        {
            let slave_sc = self.cores[pu].serial.sc;
            let hook = onGbTransfer.with(|h| h.borrow_mut().take());
            if let Some(mut f) = hook {
                f(m as isize, master_out, slave_out, slave_sc, slave_got_irq);
                onGbTransfer.with(|h| *h.borrow_mut() = Some(f));
            }
        }
    }
}

// ---------------- driver ----------------

impl LockstepGbSerialDriver {
    /// complete_transfer finished the transfer on BOTH cores, so this side cannot
    /// be rewound alone (base method in serial.rs).
    pub fn lockstep_gb_serial_driver_serial_peer_committed(&self) -> bool {
        true
    }

    pub fn lockstep_gb_serial_driver_serial_complete(&mut self, gb: &mut Gb) {
        let id = self.id;
        let link = self.link.as_mut().expect("GB link: a linked core ran outside its link");
        link.park(id, gb);
        link.complete_transfer(id);
        link.park(id, gb); // unpark
    }
}

// ---------------- construction ----------------

/// Wire already-initialized (post_init) cores into a lockstep link.
pub fn new_gb_link(cores: Vec<Box<Gb>>) -> GbLink {
    assert!(cores.len() == 2, "a GB link cable connects exactly two cores");
    let n = cores.len();
    let mut result = GbLink {
        cores,
        offsets: vec![0i64; n],
        active: vec![false; n],
        frame_done: vec![false; n],
        transfers: 0,
        spares: Vec::new(),
    };
    for i in 0..n {
        result.cores[i].set_serial_driver(GbSerialDriver {
            kind: GbSerialDriverKind::Lockstep(LockstepGbSerialDriver { link: None, id: i }),
        });
    }
    // Identical state AND input make both cores master on the same cycle and
    // deadlock (hardware escapes by oscillator drift). Distinct saves and input
    // suffice; deliberately no artificial clock skew.
    result
}

// ---------------- rollback support ----------------
//
// Frame boundaries only. Serial state is in each state_payload (GB_SEC_SER),
// so a snapshot is the two payloads plus the clock offsets.

#[derive(Clone, Default)]
pub struct GbLinkSnapshot {
    payloads: Vec<Vec<u8>>, // each core's state_payload
    offsets: Vec<i64>,      // per-core global-clock rebase
    transfers: usize,       // cable activity counter (kept so idle detection
                            // doesn't jump backwards across a rollback)
}

impl GbLink {
    /// Frame-boundary only; `active`/`frame_done` are transient in step_frame.
    #[allow(clippy::field_reassign_with_default)] // fields filled per core below
    pub fn capture_state(&mut self) -> GbLinkSnapshot {
        let mut result = GbLinkSnapshot::default();
        result.payloads = vec![Vec::new(); self.cores.len()];
        for (i, c) in self.cores.iter_mut().enumerate() {
            result.payloads[i] = c.state_payload();
        }
        result.offsets = self.offsets.clone();
        result.transfers = self.transfers;
        result
    }

    /// Restore a snapshot from capture_state. Trusted in-process use only.
    pub fn restore_state(&mut self, s: &GbLinkSnapshot) -> Result<(), StateError> {
        assert!(s.payloads.len() == self.cores.len(), "snapshot core count mismatch");
        for (i, c) in self.cores.iter_mut().enumerate() {
            c.apply_state_payload(&s.payloads[i])?;
        }
        self.offsets = s.offsets.clone();
        self.transfers = s.transfers;
        Ok(())
    }

    /// FNV-1a over both cores' state, exchanged to detect a desync. `offsets` are
    /// a local rebase bias that differs between peers, so they are excluded.
    pub fn state_checksum(&mut self) -> u64 {
        let mut result = 0xCBF29CE484222325u64;
        for c in self.cores.iter_mut() {
            for ch in c.state_payload() {
                result = (result ^ (ch as u64)) * 0x100000001B3u64;
            }
        }
        result
    }
}
