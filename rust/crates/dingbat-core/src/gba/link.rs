//! In-process lockstep link (src/dingbat/gba/link.nim).
//!
//! PORT: who owns two linked machines (netcore.rs and rollback.rs follow the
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
    /// PORT: the stand-in that holds core i's slot while it runs (see the top).
    pub stand_in: Vec<Option<Box<Gba>>>,
}

// PORT: dropped when defined(linkTrace) (onMultiRound, onCoalesce, onBigStep)

// ---------------- ownership plumbing (no Nim counterpart) ----------------

/// PORT: run `f` on core i with the link travelling inside it (see the top).
pub fn run_linked_core<R>(link: &mut Link, i: isize, f: impl FnOnce(&mut Gba) -> R) -> R {
    let i = i as usize;
    let stand_in = link.stand_in[i]
        .take()
        .expect("link: core is already running up the stack");
    let mut g = core::mem::replace(&mut link.cores[i], stand_in);
    g.serial.travel = SioTravel::Lockstep(core::mem::take(link));
    let r = f(&mut g);
    match core::mem::take(&mut g.serial.travel) {
        SioTravel::Lockstep(l) => *link = l,
        _ => unreachable!("link: travel slot lost"),
    }
    link.stand_in[i] = Some(core::mem::replace(&mut link.cores[i], g));
    r
}

/// PORT: a driver method's view of its link: the link out of the running
/// core, the core's contents in its slot, `f(link, id)`, then both back.
fn with_link<R>(gba: &mut Gba, f: impl FnOnce(&mut Link, isize) -> R) -> R {
    let id = match sio_driver_kind(gba) {
        SioDriverKind::Lockstep { id } => id,
        _ => unreachable!("not a lockstep driver"),
    };
    let mut link = match core::mem::take(&mut gba.serial.travel) {
        SioTravel::Lockstep(l) => l,
        _ => panic!("lockstep driver called outside its link's step"),
    };
    core::mem::swap(&mut *link.cores[id as usize], gba);
    let r = f(&mut link, id);
    core::mem::swap(&mut *link.cores[id as usize], gba);
    gba.serial.travel = SioTravel::Lockstep(link);
    r
}

// ---------------- clock plumbing ----------------

fn now(link: &Link, i: isize) -> i64 {
    link.offsets[i as usize] + link.cores[i as usize].scheduler.cycles as i64
}

#[inline]
fn advance_once(gba: &mut Gba) {
    // One bounded step: cpu.tick while halted runs until wake or frame end.
    if halted(&gba.cpu) {
        sched_fast_forward(gba);
    } else {
        tick(gba);
    }
}

/// Advance core i until its global clock reaches `target`.
fn run_to(link: &mut Link, i: isize, target: i64) {
    if link.active[i as usize] {
        return; // already being advanced up-stack
    }
    link.active[i as usize] = true;
    let mut steps = FRAME_STEP_LIMIT;
    // PORT: offsets[i] read once: nothing a step runs changes it.
    let offset = link.offsets[i as usize];
    run_linked_core(link, i, |gba| {
        while offset + (gba.scheduler.cycles as i64) < target && steps > 0 {
            advance_once(gba);
            steps -= 1;
        }
    });
    link.active[i as usize] = false;
}

/// Advance every core one video frame, always stepping the core with the
/// smallest global clock. Frame boundaries land at the same global cycle
/// on every core, so none enters the next frame early.
pub fn step_frame_link(link: &mut Link) {
    for i in 0..link.cores.len() {
        link.frame_done[i] = false;
        link.cores[i].frame_start_cycles = link.cores[i].scheduler.cycles;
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
        run_linked_core(link, best, |gba| {
            while gba.scheduler.cycles < local_target && gba.ppu.frame == 0 && steps > 0 {
                advance_once(gba);
                steps -= 1;
            }
        });
        link.active[best as usize] = false;
        if link.cores[best as usize].ppu.frame > 0 || steps == 0 {
            link.frame_done[best as usize] = true;
        }
    }
    for i in 0..link.cores.len() {
        link.offsets[i] += end_frame(&mut link.cores[i]) as i64;
    }
}

// ---------------- multi-player (16-bit) mode ----------------

fn start_multi(link: &mut Link, parent: isize) {
    // Parent start bit: children advance to the start cycle and show busy.
    // Words latch at completion (complete_multi).
    if link.multi_active {
        return; // hardware can't restart a round in flight
    }
    link.multi_active = true;
    link.transfers += 1;
    let start_t = now(link, parent);
    for i in 0..link.cores.len() as isize {
        if i != parent {
            run_to(link, i, start_t);
            let serial = &mut link.cores[i as usize];
            if sio_mode(serial) == smMulti {
                serial.serial.siocnt = serial.serial.siocnt | 0x0080u16; // children show busy
            }
        }
    }
    let pserial = &mut link.cores[parent as usize];
    let c = multi_transfer_cycles(pserial);
    schedule_sio_completion(pserial, c);
}

fn complete_multi(link: &mut Link, parent: isize) {
    if !link.multi_active {
        // Mode was switched mid-flight; just clear busy on the initiator.
        finish_sio_transfer(&mut link.cores[parent as usize]);
        return;
    }
    let done_t = now(link, parent);
    for i in 0..link.cores.len() as isize {
        if i != parent {
            run_to(link, i, done_t);
        }
    }
    // Latch SIOMLT_SEND at completion, not at start: a unit whose prior
    // serial IRQ retires late would be sampled with a stale word.
    for slot in 0..4 {
        link.multi_data[slot] = 0xFFFFu16; // absent units read all-1s
    }
    for i in 0..link.cores.len() {
        if i < 4 && sio_mode(&mut link.cores[i]) == smMulti {
            link.multi_data[i] = link.cores[i].serial.siodata8;
        }
    }
    for idx in 0..link.cores.len() {
        let core = &mut link.cores[idx];
        if sio_mode(core) == smMulti {
            for slot in 0..4 {
                core.serial.multi_recv[slot] = link.multi_data[slot];
            }
            // PORT: dropped when defined(linkTrace)
            finish_sio_transfer(core);
        }
    }
    // A peer that overshot this completion has not serviced its serial IRQ;
    // if the next transfer completed first the IF bits would merge and the
    // handler would count one word for two (cross-game trade "communication
    // error"). Drain each IRQ-driven peer, bounded to one round and the frame.
    for i in 0..link.cores.len() as isize {
        if i != parent
            && sio_mode(&mut link.cores[i as usize]) == smMulti
            && link.cores[i as usize].interrupts.reg_ie.serial()
        {
            let deadline = link.cores[i as usize].scheduler.cycles + 2336 as CycleCount;
            run_linked_core(link, i, |g| {
                while g.interrupts.reg_if.serial() && g.scheduler.cycles < deadline && g.ppu.frame == 0 {
                    advance_once(g);
                }
            });
        }
    }
    // PORT: dropped when defined(linkTrace)
    link.multi_active = false;
}

// ---------------- normal (8/32-bit) mode ----------------

fn normal_peer(link: &Link, m: isize) -> isize {
    // A normal-mode cable connects exactly two units.
    for i in 0..link.cores.len() as isize {
        if i != m {
            return i;
        }
    }
    -1
}

fn complete_normal(link: &mut Link, m: isize) {
    // Full-duplex exchange. GBATEK: the master's clock shifts both registers
    // whether or not the slave set its start bit; the slave gets busy-clear
    // and IRQ only if it had started.
    let p = normal_peer(link, m);
    if p < 0 {
        finish_sio_transfer(&mut link.cores[m as usize]);
        return;
    }
    let t = now(link, m);
    run_to(link, p, t);
    let (m, p) = (m as usize, p as usize);
    let is32 = sio_mode(&mut link.cores[m]) == smNormal32;
    let pmode = sio_mode(&mut link.cores[p]);
    if pmode == smNormal8 || pmode == smNormal32 {
        if is32 {
            let t = link.cores[m].serial.siodata32;
            link.cores[m].serial.siodata32 = link.cores[p].serial.siodata32;
            link.cores[p].serial.siodata32 = t;
        } else {
            let mb = link.cores[m].serial.siodata8 & 0x00FFu16;
            let pb = link.cores[p].serial.siodata8 & 0x00FFu16;
            link.cores[m].serial.siodata8 = (link.cores[m].serial.siodata8 & 0xFF00u16) | pb;
            link.cores[p].serial.siodata8 = (link.cores[p].serial.siodata8 & 0xFF00u16) | mb;
        }
        let slave_started = bit(link.cores[p].serial.siocnt, 7);
        finish_sio_transfer(&mut link.cores[m]);
        if slave_started {
            finish_sio_transfer(&mut link.cores[p]);
        }
    } else {
        // Peer not listening on the serial lines: its SO floats high.
        if is32 {
            link.cores[m].serial.siodata32 = 0xFFFFFFFFu32;
        } else {
            link.cores[m].serial.siodata8 = link.cores[m].serial.siodata8 | 0x00FFu16;
        }
        finish_sio_transfer(&mut link.cores[m]);
    }
}

// ---------------- driver methods ----------------

pub fn lockstep_sio_driver_siocnt_status(gba: &mut Gba, mode: SioMode) -> u16 {
    match mode {
        smMulti => with_link(gba, |link, id| {
            // GBATEK "SIO Multi-Player Mode": bit 2 SI = 0 parent / 1 child, bit 3
            // SD = 1 when all units are ready, bits 4-5 = unit ID, bit 6 error = 0.
            let mut v = ((id & 3) as u16) << 4;
            if id != 0 {
                v = v | 0x0004u16;
            }
            let mut all_ready = true;
            for core in link.cores.iter_mut() {
                if sio_mode(core) != smMulti {
                    all_ready = false;
                    break;
                }
            }
            if all_ready {
                v = v | 0x0008u16;
            }
            v
        }),
        smNormal8 | smNormal32 => with_link(gba, |link, id| {
            // SI = the peer's SO (SIOCNT bit 3) while it is in a normal mode; else high.
            let p = normal_peer(link, id);
            if p >= 0 {
                let ps = &mut link.cores[p as usize];
                let pm = sio_mode(ps);
                if pm == smNormal8 || pm == smNormal32 {
                    if bit(ps.serial.siocnt, 3) { 0x0004u16 } else { 0x0000u16 }
                } else {
                    0x0004u16
                }
            } else {
                0x0004u16
            }
        }),
        _ => sio_driver_siocnt_status(gba, mode),
    }
}

pub fn lockstep_sio_driver_start(gba: &mut Gba, mode: SioMode) {
    match mode {
        smNormal8 | smNormal32 => {
            if bit(gba.serial.siocnt, 0) {
                // internal clock: this unit is the master
                with_link(gba, |link, id| {
                    link.transfers += 1;
                    let serial = &mut link.cores[id as usize];
                    let c = normal_transfer_cycles(serial);
                    schedule_sio_completion(serial, c);
                });
            }
        }
        smMulti => with_link(gba, |link, id| {
            if id == 0 {
                start_multi(link, id);
            } else {
                // Children can't initiate; their start bit is a read-only busy flag.
                let serial = &mut link.cores[id as usize].serial;
                serial.siocnt = serial.siocnt & !0x0080u16;
            }
        }),
        _ => {}
    }
}

pub fn lockstep_sio_driver_complete(gba: &mut Gba, mode: SioMode) {
    match mode {
        smNormal8 | smNormal32 => with_link(gba, |link, id| complete_normal(link, id)),
        smMulti => with_link(gba, |link, id| complete_multi(link, id)),
        _ => finish_sio_transfer(gba),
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
        set_sio_driver(core, SioDriver { kind: SioDriverKind::Lockstep { id: i as isize } });
        core.cpu.wl_cross_events = false; // advance_once's step stays one event
    }
    result
}

// ---------------- rollback support (see rollback.rs) ----------------
// Snapshots are valid at frame boundaries only (where state_payload is
// defined and where step_frame lands every core).

#[derive(Clone, Default)]
pub struct LinkSnapshot {
    pub payloads: Vec<Vec<u8>>,         // each core's state_payload
    pub offsets: Vec<i64>,              // per-core global-clock rebase
    pub multi_active: bool,             // in-flight multi round straddling the boundary
    pub multi_data: [u16; 4],
    pub multi_recv: Vec<[u16; 4]>,      // each core's SIOMULTI0-3 receive latches
}

/// Frame-boundary only. `active`/`frame_done` are transient, so omitted.
pub fn capture_state(link: &mut Link) -> LinkSnapshot {
    let mut result = LinkSnapshot::default();
    result.payloads = vec![Vec::new(); link.cores.len()];
    result.multi_recv = vec![[0u16; 4]; link.cores.len()];
    for (i, c) in link.cores.iter_mut().enumerate() {
        result.payloads[i] = state_payload(c);
        // SIOMULTI0-3 are not in state_payload, but a re-sim can read them
        // before the frame's round re-latches; without them the replay diverges.
        result.multi_recv[i] = c.serial.multi_recv;
    }
    result.offsets = link.offsets.clone();
    result.multi_active = link.multi_active;
    result.multi_data = link.multi_data;
    result
}

/// Restore a snapshot from capture_state. Trusted in-process use only.
pub fn restore_state(link: &mut Link, s: &LinkSnapshot) -> Result<(), StateError> {
    assert!(s.payloads.len() == link.cores.len(), "snapshot core count mismatch");
    for (i, c) in link.cores.iter_mut().enumerate() {
        apply_state_payload(c, &s.payloads[i])?;
        if i < s.multi_recv.len() {
            c.serial.multi_recv = s.multi_recv[i];
        }
    }
    link.offsets = s.offsets.clone();
    link.multi_active = s.multi_active;
    link.multi_data = s.multi_data;
    Ok(())
}

/// FNV-1a over every core's serialized state, exchanged by peers to detect
/// a desync. Covers only the cores: `offsets` is a local clock-rebase bias
/// that legitimately differs between peers.
pub fn state_checksum(link: &mut Link) -> u64 {
    let mut result = 0xCBF29CE484222325u64;
    for c in link.cores.iter_mut() {
        for ch in state_payload(c) {
            result = (result ^ ch as u64) * 0x100000001B3u64;
        }
    }
    result
}
