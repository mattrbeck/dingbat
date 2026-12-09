//! Port of `src/dingbat/gb/link.nim`: the in-process lockstep link between
//! two GB/GBC cores, stepped in LINK_SLICE slices. The master shifts off its
//! own clock (serial.rs); on the 8th shift the peer is advanced to that time
//! and the bytes swap. run_to() is the boundary a network transport would
//! replace. Global time is in scheduler (CPU) cycles.
//!
//! PORT: OWNERSHIP OF TWO LINKED MACHINES (Nim: the link and each core's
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
    pub transfers: isize,
    // PORT: stand-ins for lent machines (rule 2); no Nim counterpart.
    spares: Vec<Box<Gb>>,
}

/// Nim `LockstepGbSerialDriver = ref object of GbSerialDriver`.
#[derive(Clone, Default)]
pub struct LockstepGbSerialDriver {
    // PORT: Nim's `link` ref; here the link itself, on board only while this
    // core runs (rule 2).
    pub link: Option<GbLink>,
    pub id: isize,
}

// ---------------- lending (PORT: rules 2 and 3) ----------------

fn lockstep_driver(gb: &mut Gb) -> &mut LockstepGbSerialDriver {
    match &mut gb.serial.driver.as_deref_mut().expect("serial driver is nil").kind {
        GbSerialDriverKind::Lockstep(d) => d,
        _ => panic!("GB link: core's serial driver is not the link's"),
    }
}

/// Run `run` on core i with the link on board its driver (rule 2).
fn lend<R>(link: &mut GbLink, i: isize, run: impl FnOnce(&mut Gb) -> R) -> R {
    let spare = match link.spares.pop() {
        Some(s) => s,
        None => Box::default(),
    };
    let mut core = core::mem::replace(&mut link.cores[i as usize], spare);
    lockstep_driver(&mut core).link = Some(core::mem::take(link));
    let r = run(&mut core);
    *link = lockstep_driver(&mut core).link.take().expect("GB link: lent core lost its link");
    let spare = core::mem::replace(&mut link.cores[i as usize], core);
    link.spares.push(spare);
    r
}

/// Swap `gb` (core i, lent) with the stand-in in its slot; a second call
/// swaps back (rule 3).
fn park(link: &mut GbLink, i: isize, gb: &mut Gb) {
    core::mem::swap(gb, &mut *link.cores[i as usize]);
}

// ---------------- clock plumbing ----------------

fn now(link: &GbLink, i: isize) -> i64 {
    link.offsets[i as usize] + link.cores[i as usize].scheduler.cycles as i64
}

/// Advance core i until its global clock reaches `target` (the network
/// transport boundary).
fn run_to(link: &mut GbLink, i: isize, target: i64) {
    if link.active[i as usize] {
        return; // already being advanced up-stack
    }
    link.active[i as usize] = true;
    // PORT: offsets[i] read once: nothing moves it while core i runs.
    let offset = link.offsets[i as usize];
    let mut steps = FRAME_STEP_LIMIT;
    lend(link, i, |gb| {
        while offset + (gb.scheduler.cycles as i64) < target && steps > 0 {
            tick(gb);
            steps -= 1;
        }
    });
    link.active[i as usize] = false;
}

/// Advance every core by one video frame, interleaved in bounded slices:
/// always advance the core with the smallest global clock.
// PORT: Nim `step_frame(link)`; renamed, gb.rs has `step_frame(gb)`.
pub fn step_frame_link(link: &mut GbLink) {
    for i in 0..link.cores.len() {
        link.frame_done[i] = false;
    }
    let mut steps = FRAME_STEP_LIMIT * link.cores.len() as isize; // see FRAME_STEP_LIMIT
    loop {
        let mut best: isize = -1;
        let mut best_t = i64::MAX;
        for i in 0..link.cores.len() {
            if link.frame_done[i] {
                continue;
            }
            let t = now(link, i as isize);
            if t < best_t {
                best = i as isize;
                best_t = t;
            }
        }
        if best < 0 {
            break;
        }
        let local_target = link.cores[best as usize].scheduler.cycles + LINK_SLICE as CycleCount;
        link.active[best as usize] = true;
        lend(link, best, |gb| {
            while gb.scheduler.cycles < local_target && !gb.ppu.frame && steps > 0 {
                tick(gb);
                steps -= 1;
            }
        });
        link.active[best as usize] = false;
        if link.cores[best as usize].ppu.frame || steps == 0 {
            link.frame_done[best as usize] = true;
        }
    }
    for i in 0..link.cores.len() {
        link.cores[i].ppu.frame = false;
        // gb_rebase, not scheduler.rebase: the APU deadlines live outside the
        // event array (gb/apu.rs).
        let r = gb_rebase(&mut link.cores[i]);
        link.offsets[i] += r as i64;
    }
}

// Debug hook per completed transfer (feature gbLinkTrace, Nim -d:gbLinkTrace).
#[cfg(feature = "gbLinkTrace")]
pub type GbTransferHook = Box<dyn FnMut(isize, u8, u8, u8, bool)>;
#[cfg(feature = "gbLinkTrace")]
thread_local! {
    pub static onGbTransfer: core::cell::RefCell<Option<GbTransferHook>> = const { core::cell::RefCell::new(None) };
    // transfers where the peer was also internal-clock
    pub static bothInternalCount: core::cell::Cell<isize> = const { core::cell::Cell::new(0) };
}

// ---------------- transfer resolution ----------------

fn peer_of(link: &GbLink, m: isize) -> isize {
    // A link cable connects exactly two units.
    for i in 0..link.cores.len() as isize {
        if i != m {
            return i;
        }
    }
    -1
}

fn complete_transfer(link: &mut GbLink, m: isize) {
    // Core m's master transfer shifted its 8th bit: advance the peer and swap.
    // The slave completes (SC.7 clear + IRQ) only if listening.
    let mu = m as usize;
    let p = peer_of(link, m);
    if p < 0 {
        serial_finish_transfer(&mut link.cores[mu]);
        return;
    }
    let t = now(link, m);
    run_to(link, p, t);
    link.transfers += 1;
    let pu = p as usize;
    // Captured before the exchange rewrites SB; for the gbLinkTrace hook.
    let master_out = link.cores[mu].serial.out_latch;
    let mut slave_out = 0xFFu8;
    let mut slave_got_irq = false;
    // Swap only with a LISTENING slave (SC.0 = 0, SC.7 = 1). An unarmed peer
    // does not drive SO: the master reads 0xFF.
    let slave_listening = (link.cores[pu].serial.sc & 0x81) == 0x80;
    if slave_listening {
        slave_out = link.cores[pu].serial.sb;
        link.cores[mu].serial.sb = link.cores[pu].serial.sb;
        link.cores[pu].serial.sb = link.cores[mu].serial.out_latch;
        serial_finish_transfer(&mut link.cores[mu]);
        serial_finish_transfer(&mut link.cores[pu]);
        slave_got_irq = true;
    } else {
        link.cores[mu].serial.sb = 0xFFu8;
        serial_finish_transfer(&mut link.cores[mu]);
        #[cfg(feature = "gbLinkTrace")]
        {
            if (link.cores[pu].serial.sc & 0x01) != 0 {
                bothInternalCount.with(|c| c.set(c.get() + 1));
            }
        }
    }
    #[cfg(feature = "gbLinkTrace")]
    {
        let slave_sc = link.cores[pu].serial.sc;
        let hook = onGbTransfer.with(|h| h.borrow_mut().take());
        if let Some(mut f) = hook {
            f(m, master_out, slave_out, slave_sc, slave_got_irq);
            onGbTransfer.with(|h| *h.borrow_mut() = Some(f));
        }
    }
}

// ---------------- driver ----------------

/// complete_transfer finished the transfer on BOTH cores, so this side cannot
/// be rewound alone (base method in serial.rs).
pub fn lockstep_gb_serial_driver_serial_peer_committed(drv: &LockstepGbSerialDriver) -> bool {
    true
}

pub fn lockstep_gb_serial_driver_serial_complete(drv: &mut LockstepGbSerialDriver, gb: &mut Gb) {
    let id = drv.id;
    let link = drv.link.as_mut().expect("GB link: a linked core ran outside its link");
    park(link, id, gb);
    complete_transfer(link, id);
    park(link, id, gb); // unpark
}

// ---------------- construction ----------------

/// Wire already-initialized (post_init) cores into a lockstep link.
pub fn new_gb_link(cores: Vec<Box<Gb>>) -> GbLink {
    assert!(cores.len() == 2, "a GB link cable connects exactly two cores");
    let n = cores.len();
    let mut result = GbLink {
        cores: cores,
        offsets: vec![0i64; n],
        active: vec![false; n],
        frame_done: vec![false; n],
        transfers: 0,
        spares: Vec::new(),
    };
    for i in 0..n {
        set_serial_driver(
            &mut result.cores[i],
            GbSerialDriver {
                kind: GbSerialDriverKind::Lockstep(LockstepGbSerialDriver { link: None, id: i as isize }),
            },
        );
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
    transfers: isize,       // cable activity counter (kept so idle detection
                            // doesn't jump backwards across a rollback)
}

/// Frame-boundary only; `active`/`frame_done` are transient in step_frame.
pub fn capture_state(link: &mut GbLink) -> GbLinkSnapshot {
    let mut result = GbLinkSnapshot::default();
    result.payloads = vec![Vec::new(); link.cores.len()];
    for (i, c) in link.cores.iter_mut().enumerate() {
        result.payloads[i] = state_payload(c);
    }
    result.offsets = link.offsets.clone();
    result.transfers = link.transfers;
    result
}

/// Restore a snapshot from capture_state. Trusted in-process use only.
pub fn restore_state(link: &mut GbLink, s: &GbLinkSnapshot) -> Result<(), StateError> {
    assert!(s.payloads.len() == link.cores.len(), "snapshot core count mismatch");
    for (i, c) in link.cores.iter_mut().enumerate() {
        apply_state_payload(c, &s.payloads[i])?;
    }
    link.offsets = s.offsets.clone();
    link.transfers = s.transfers;
    Ok(())
}

/// FNV-1a over both cores' state, exchanged to detect a desync. `offsets` are
/// a local rebase bias that differs between peers, so they are excluded.
pub fn state_checksum(link: &mut GbLink) -> u64 {
    let mut result = 0xCBF29CE484222325u64;
    for c in link.cores.iter_mut() {
        for ch in state_payload(c) {
            result = (result ^ (ch as u64)) * 0x100000001B3u64;
        }
    }
    result
}
