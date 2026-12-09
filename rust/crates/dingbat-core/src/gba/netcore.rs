//! Transport-independent network-link state machine (src/dingbat/gba/netcore.nim).
//! Never blocks or touches a transport: bytes arrive through `feed_net_core`,
//! frames leave via `take_outgoing`, and the clock advances only in
//! `try_advance`, which returns naStalled instead of waiting.
//!
//! PORT: ownership follows link.rs. A NetCore owns its machine (`nc.gba`).
//! The core is stepped only through `run_net_core`, which moves the NetCore
//! into the running core (`gba.serial.travel`); the RemoteSioDriver methods
//! take it back out and lend it the core (`with_net`), so every Nim body
//! below reads `nc.gba` as written. A NetCore keeps a stand-in of itself
//! (`stand_in`, holding a stand-in machine) to leave in place meanwhile.
//! The two loops that step the core (try_advance, rollback_and_replay) run
//! inside run_net_core and read the NetCore through the core (`net_of`).
use super::*;
use crate::common::linkproto::{
    encode_bye, encode_clock, encode_hello, encode_reply, encode_transfer, kind, next,
    LinkHello, LinkMsg, LinkDecoder, LinkProtoError, LinkTransfer, MsgBye, MsgClock, MsgHello,
    MsgReply, MsgTransfer, LINKPROTO_VERSION, LINK_BYE_MISMATCH,
    LINK_CLOCK_BLOCKED, LINK_CLOCK_PAUSED, LINK_CLOCK_SO, LINK_MODE_GPIO, LINK_MODE_JOYBUS,
    LINK_MODE_MULTI, LINK_MODE_NORMAL32, LINK_MODE_NORMAL8, LINK_MODE_UART,
    LINK_REPLY_LISTENING, LINK_SYSTEM_GBA,
};
use std::collections::VecDeque;

/// Max cycles past the newest peer clock report (~1 ms) for transports
/// that exchange bytes every slice (the TCP pump). Bounds responder skew.
pub const NETLINK_LEAD: i64 = 16384;
/// Lead for transports that exchange bytes once per display frame
/// (browser DataChannel between RAF ticks). 3 × 280896-cycle frames.
pub const NETLINK_LEAD_RAF: i64 = 842688;
/// Cycles run per try_advance progress step between lead checks.
const NETLINK_SLICE: isize = 4096;
/// Send a CLOCK beacon whenever our clock advanced this far.
const CLOCK_INTERVAL: i64 = 4096;
const FRAME_CYCLES: i64 = 280896;
/// Frames the master may run ahead of the newest peer-confirmed round
/// before falling back to the reply_wait stall.
pub const SPEC_WINDOW_FRAMES: isize = 8;
/// Saturating cap on the per-mode "responder mirrors us" counter.
const ECHO_MAX: isize = 4;
/// Predict our own outgoing word once the responder has echoed us this
/// many rounds (the symmetric Cable Club sync).
const ECHO_CONFIRM: isize = 2;

nim_enum! {
    pub enum NetPhase {
        npIdle,
        npMasterWait,  // local transfer scheduled; etSerial completes it
        npSlaveSample, // etSerial at cycle S: sample SIOMLT_SEND, reply, busy
        npSlaveFinish, // etSerial at exchange end: latch data, busy-clear + IRQ
    }
}
pub use NetPhase::*;

nim_enum! {
    pub enum HelloState {
        /// our HELLO is queued; the peer's has not arrived yet
        hsWait,
        /// handshake accepted on our side; emulation may run
        hsDone,
        /// rejected (either direction) — see hello_error
        hsFailed,
    }
}
pub use HelloState::*;

nim_enum! {
    pub enum NetAdvance {
        /// handshake incomplete: feed more bytes, don't emulate yet
        naHello,
        /// advanced one slice; call again to continue the frame
        naProgress,
        /// a full video frame just completed
        naFrame,
        /// emulated clock is parked waiting for the peer
        naStalled,
    }
}
pub use NetAdvance::*;

/// A completed master round since `confirmed_cycle`; replayed during a
/// rollback and confirmed/corrected against arriving REPLYs.
#[derive(Clone, Copy, Default)]
pub struct RoundEntry {
    pub cycle: i64,      // transfer start S (the round's key)
    pub mode: u8,
    pub peer_data: u32,  // the peer word we latched (predicted or real)
    pub listening: bool, // peer-was-listening flag we latched
    pub out_word: u32,   // our outgoing word (for the no-divergence check)
    pub predicted: bool, // latched from predict() (needs a REPLY to confirm)
    pub confirmed: bool, // the real REPLY has validated this round
}

/// Round state at a checkpoint, restored alongside the core's
/// state_payload on rollback.
#[derive(Clone, Default)]
pub struct NetSnapshot {
    pub phase: NetPhase,
    pub round_cycle: i64,
    pub round_duration: isize,
    pub round_mode: u8,
    pub round_out: u32,
    pub round_in: u32,
    pub round_listening: bool,
    pub round_predicted: bool,
    pub got_reply: bool,
    pub reply_wait: bool,
    pub pending_transfers: Vec<LinkTransfer>,
    pub multi_recv: [u16; 4], // SIOMULTI0-3 latches: not in state_payload,
                              // but a replay can read them before the
                              // frame's round re-latches (link.nim too)
}

#[derive(Clone, Default)]
pub struct Checkpoint {
    pub cycle: i64,       // now() at this frame boundary
    pub payload: Vec<u8>, // gba.state_payload() (frame-boundary only)
    pub snap: NetSnapshot,
}

#[derive(Clone, Copy, Default)]
pub struct InputEvent {
    pub cycle: i64,
    pub input: Input,
    pub pressed: bool,
}

pub struct NetCore {
    pub gba: Box<Gba>,
    pub id: isize, // 0 = host/listener (multi-mode unit 0), 1 = joiner
    pub rom_crc: u32,
    pub lead: i64,        // bounded-lead window while the link is idle
    pub lead_active: i64, // tighter bound while a link SIO mode is active
    pub strict_crc: bool, // reject a ROM CRC mismatch; relaxed mode sets crc_mismatch
    pub offset: i64,      // global clock = offset + scheduler.cycles
    pub dec: LinkDecoder,
    pub outbox: Vec<Vec<u8>>, // encoded frames awaiting the transport
    pub hello: HelloState,
    pub hello_error: String,
    pub crc_mismatch: bool, // relaxed-mode CRC difference; frontends warn
    pub peer_clock: i64,
    pub peer_mode: u8,     // peer's wire SIO mode from its last CLOCK; 0xFF unknown
    pub peer_so: bool,     // peer's SO output level (normal-mode SI status)
    pub peer_done: bool,   // peer sent BYE
    pub peer_paused: bool, // peer's last CLOCK said its user paused
    pub paused: bool,      // our user paused (sent in CLOCK's paused bit)
    pub last_clock_sent: i64,
    // The in-flight exchange (master or slave role per round)
    pub phase: NetPhase,
    pub round_cycle: i64, // transfer start S (master: ours; slave: from wire)
    pub round_duration: isize,
    pub round_mode: u8,   // wire transfer mode (LINK_MODE_*)
    pub round_out: u32,   // our sampled outgoing word
    pub round_in: u32,    // the peer's word
    pub round_listening: bool, // peer was in a compatible mode (REPLY flag)
    pub got_reply: bool,
    pub reply_wait: bool, // completion fired at S+D with no REPLY: clock parked
    pub lead_wait: bool,  // bounded lead exceeded
    // TRANSFERs that arrived mid-round; replayed when phase returns idle.
    pub pending_transfers: Vec<LinkTransfer>,
    pub in_frame: bool, // a frame is underway (try_advance is resumable)
    pub stalled: bool,  // "Waiting for your friend" telemetry
    pub stall_count: isize,
    // ---- speculative execution (GGPO-style rollback) ----
    pub speculative: bool,    // OFF: everything below is inert
    pub window_cycles: i64,   // bound on how far ahead of confirmed we may run
    pub has_mastered: bool,   // this side initiates transfers (widens its lead)
    pub round_predicted: bool, // the in-flight round's completion was a prediction
    pub replaying: bool,      // inside rollback re-emulation (suppress the outbox)
    pub replay_cursor: isize, // next round_log index to re-supply during replay
    pub confirmed_cycle: i64, // rounds up to here are confirmed by the peer
    pub checkpoints: VecDeque<Checkpoint>, // one frame-boundary snapshot per frame
    pub round_log: Vec<RoundEntry>,        // rounds latched since confirmed_cycle
    pub input_log: Vec<InputEvent>,        // host keypresses since confirmed_cycle
    // Indexed by `int(mode) and 7`, sized to the mask so a corrupt wire mode
    // cannot index out of bounds.
    pub last_reply: [(u32, bool); 8], // predictor state
    pub echo_predict: bool,           // echo-aware predictor (default on; bench hook flips it)
    pub peer_echo: [isize; 8],        // per-mode saturating "responder mirrors us" count
    pub window_wait: bool,            // parked because the speculation window is full
    pub force_wrong: isize,           // test hook: mispredict the next N rounds
    pub pred_hits: isize,
    pub pred_misses: isize,
    pub rollbacks: isize, // telemetry
    pub replay_cycles: i64,    // total cycles re-emulated by rollbacks
    pub replay_overrun: isize, // times replay ran past the log (lossy idle-latch fallback)
    /// PORT: what stands in for this NetCore while it travels with its core
    /// (see the top).
    pub stand_in: Option<Box<NetCore>>,
}

/// PORT: Nim's zero NetCore around `gba` (the object constructor's defaults).
fn blank_net_core(gba: Box<Gba>) -> NetCore {
    NetCore {
        gba,
        id: 0,
        rom_crc: 0,
        lead: 0,
        lead_active: 0,
        strict_crc: false,
        offset: 0,
        dec: LinkDecoder::default(),
        outbox: Vec::new(),
        hello: hsWait,
        hello_error: String::new(),
        crc_mismatch: false,
        peer_clock: 0,
        peer_mode: 0,
        peer_so: false,
        peer_done: false,
        peer_paused: false,
        paused: false,
        last_clock_sent: 0,
        phase: npIdle,
        round_cycle: 0,
        round_duration: 0,
        round_mode: 0,
        round_out: 0,
        round_in: 0,
        round_listening: false,
        got_reply: false,
        reply_wait: false,
        lead_wait: false,
        pending_transfers: Vec::new(),
        in_frame: false,
        stalled: false,
        stall_count: 0,
        speculative: false,
        window_cycles: 0,
        has_mastered: false,
        round_predicted: false,
        replaying: false,
        replay_cursor: 0,
        confirmed_cycle: 0,
        checkpoints: VecDeque::new(),
        round_log: Vec::new(),
        input_log: Vec::new(),
        last_reply: [(0u32, false); 8],
        echo_predict: false,
        peer_echo: [0isize; 8],
        window_wait: false,
        force_wrong: 0,
        pred_hits: 0,
        pred_misses: 0,
        rollbacks: 0,
        replay_cycles: 0,
        replay_overrun: 0,
        stand_in: None,
    }
}

// ---------------- ownership plumbing (no Nim counterpart) ----------------

/// PORT: run `f` on the core with the NetCore travelling inside it (see the top).
pub fn run_net_core<R>(nc: &mut NetCore, f: impl FnOnce(&mut Gba) -> R) -> R {
    let mut travel = nc.stand_in.take().expect("netcore: core is already running");
    core::mem::swap(nc, &mut *travel);
    core::mem::swap(&mut nc.gba, &mut travel.gba);
    nc.gba.serial.travel = SioTravel::Net(travel);
    let r = f(&mut nc.gba);
    let mut travel = match core::mem::take(&mut nc.gba.serial.travel) {
        SioTravel::Net(b) => b,
        _ => unreachable!("netcore: travel slot lost"),
    };
    core::mem::swap(&mut nc.gba, &mut travel.gba);
    core::mem::swap(nc, &mut *travel);
    nc.stand_in = Some(travel);
    r
}

/// PORT: the NetCore travelling with a running core. Its `gba` is the
/// stand-in: read only the NetCore's own fields through this.
fn net_of(gba: &mut Gba) -> &mut NetCore {
    match &mut gba.serial.travel {
        SioTravel::Net(b) => b,
        _ => panic!("remote driver called outside its NetCore's step"),
    }
}

/// PORT: a driver method's view of its NetCore: out of the running core,
/// the core lent to it, `f(nc)`, then both back.
fn with_net<R>(gba: &mut Gba, f: impl FnOnce(&mut NetCore) -> R) -> R {
    let mut nc = match core::mem::take(&mut gba.serial.travel) {
        SioTravel::Net(b) => b,
        _ => panic!("remote driver called outside its NetCore's step"),
    };
    core::mem::swap(&mut *nc.gba, gba);
    let r = f(&mut nc);
    core::mem::swap(&mut *nc.gba, gba);
    gba.serial.travel = SioTravel::Net(nc);
    r
}

// ---------------- clocks & wire helpers ----------------

fn now(nc: &NetCore) -> i64 {
    nc.offset + nc.gba.scheduler.cycles as i64
}

fn wire_mode(m: SioMode) -> u8 {
    // Wire encoding is fixed by the protocol, independent of enum order
    match m {
        smNormal8 => LINK_MODE_NORMAL8,
        smNormal32 => LINK_MODE_NORMAL32,
        smMulti => LINK_MODE_MULTI,
        smUart => LINK_MODE_UART,
        smGeneralPurpose => LINK_MODE_GPIO,
        smJoyBus => LINK_MODE_JOYBUS,
    }
}

const WIRE_MULTI: u8 = LINK_MODE_MULTI;
const WIRE_NORMAL8: u8 = LINK_MODE_NORMAL8;
const WIRE_NORMAL32: u8 = LINK_MODE_NORMAL32;

fn peer_in_multi(nc: &NetCore) -> bool {
    nc.peer_mode == WIRE_MULTI
}
fn peer_in_normal(nc: &NetCore) -> bool {
    nc.peer_mode == WIRE_NORMAL8 || nc.peer_mode == WIRE_NORMAL32
}

/// The tight lead while either side is in a link SIO mode, else the idle
/// lead. A speculating master may run a whole window ahead (rollback
/// repairs divergence); the responder keeps the tight lead so it samples
/// each transfer near its anchor cycle.
fn effective_lead(nc: &mut NetCore) -> i64 {
    if nc.speculative && nc.has_mastered {
        return nc.window_cycles + FRAME_CYCLES;
    }
    let m = sio_mode(&mut nc.gba);
    if m == smMulti || m == smNormal8 || m == smNormal32 || peer_in_multi(nc) || peer_in_normal(nc) {
        nc.lead.min(nc.lead_active)
    } else {
        nc.lead
    }
}

fn send_msg(nc: &mut NetCore, data: Vec<u8>) {
    // Replay must not re-send: every frame went out on the original pass.
    if nc.replaying {
        return;
    }
    nc.outbox.push(data);
}

/// Hand the queued wire frames (in order) to the transport.
pub fn take_outgoing(nc: &mut NetCore) -> Vec<Vec<u8>> {
    core::mem::take(&mut nc.outbox)
}

pub fn has_outgoing(nc: &NetCore) -> bool {
    nc.outbox.len() > 0
}

fn send_clock(nc: &mut NetCore, blocked: bool) {
    if nc.peer_done {
        return; // a finished peer never stalls on our clock
    }
    let mut flags = 0u8;
    if bit(nc.gba.serial.siocnt, 3) {
        flags = flags | LINK_CLOCK_SO;
    }
    if blocked {
        flags = flags | LINK_CLOCK_BLOCKED;
    }
    if nc.paused {
        flags = flags | LINK_CLOCK_PAUSED;
    }
    let m = sio_mode(&mut nc.gba);
    let msg = encode_clock(now(nc), wire_mode(m), flags);
    send_msg(nc, msg);
    nc.last_clock_sent = now(nc);
}

/// Tell the peer at once, so its stall on our stopped clock reads as a
/// pause rather than a lost link.
pub fn set_paused(nc: &mut NetCore, paused: bool) {
    if paused == nc.paused {
        return;
    }
    nc.paused = paused;
    send_clock(nc, false);
}

/// A stall left the core inside a frame (try_advance resumes it).
pub fn mid_frame(nc: &NetCore) -> bool {
    nc.in_frame
}

pub fn send_bye(nc: &mut NetCore, reason: u8) {
    send_msg(nc, encode_bye(reason));
}

// ---------------- speculation: prediction & round log ----------------

/// Guess the responder's next REPLY for `mode`: our own word once it has
/// mirrored us for ECHO_CONFIRM rounds (the Cable Club "all players ready"
/// sync, where "same as last" mispredicts every change), else its last word.
fn predict(nc: &mut NetCore, mode: u8) -> (u32, bool) {
    let idx = (mode as isize & 7) as usize;
    if nc.force_wrong > 0 {
        nc.force_wrong -= 1;
        return (0xDEAD0000u32 | (nc.pred_hits + nc.pred_misses) as u32, true);
    }
    if nc.echo_predict && nc.peer_echo[idx] >= ECHO_CONFIRM {
        return (nc.round_out, nc.last_reply[idx].1);
    }
    nc.last_reply[idx]
}

/// Record the peer's real word and whether it mirrored our output.
fn note_reply(nc: &mut NetCore, mode: u8, word: u32, listening: bool, our_word: u32) {
    let idx = (mode as isize & 7) as usize;
    nc.last_reply[idx] = (word, listening);
    if word == our_word {
        nc.peer_echo[idx] = (nc.peer_echo[idx] + 1).min(ECHO_MAX);
    } else {
        nc.peer_echo[idx] = (nc.peer_echo[idx] - 1).max(0);
    }
}

/// Append the just-completed master round (live pass only).
fn log_round(nc: &mut NetCore) {
    nc.round_log.push(RoundEntry {
        cycle: nc.round_cycle,
        mode: nc.round_mode,
        peer_data: nc.round_in,
        listening: nc.round_listening,
        out_word: nc.round_out,
        predicted: nc.round_predicted,
        confirmed: !nc.round_predicted,
    });
}

/// Index of the logged round starting at `cycle` (−1 if none).
fn replay_round(nc: &NetCore, cycle: i64) -> isize {
    for i in 0..nc.round_log.len() {
        if nc.round_log[i].cycle == cycle {
            return i as isize;
        }
    }
    -1
}

// ---------------- stall latches ----------------

fn enter_stall(nc: &mut NetCore) {
    if !nc.stalled {
        nc.stalled = true;
        nc.stall_count += 1;
    }
}

fn exit_stall(nc: &mut NetCore) {
    nc.stalled = false;
}

// ---------------- responder (slave) side ----------------

fn round_idle(nc: &mut NetCore) {
    // Service a TRANSFER the peer opened while we were mid-round.
    nc.phase = npIdle;
    if nc.pending_transfers.len() > 0 {
        let m = nc.pending_transfers[0];
        nc.pending_transfers.remove(0);
        handle_remote_transfer(nc, m);
    }
}

/// The exchange point on the responding unit.
fn slave_finish(nc: &mut NetCore) {
    match nc.round_mode {
        WIRE_MULTI => {
            if sio_mode(&mut nc.gba) == smMulti {
                let serial = &mut nc.gba.serial;
                serial.multi_recv[nc.id as usize] = (nc.round_out & 0xFFFF) as u16;
                serial.multi_recv[(1 - nc.id) as usize] = (nc.round_in & 0xFFFF) as u16;
                serial.multi_recv[2] = 0xFFFFu16;
                serial.multi_recv[3] = 0xFFFFu16;
            }
            // Also clears a stale busy bit if the game switched modes mid-round.
            finish_sio_transfer(&mut nc.gba);
        }
        WIRE_NORMAL8 | WIRE_NORMAL32 => {
            // The whole full-duplex exchange happens at the master's completion
            // cycle (as in link.rs complete_normal).
            let is32 = nc.round_mode == WIRE_NORMAL32;
            let m = sio_mode(&mut nc.gba);
            let listening = m == smNormal8 || m == smNormal32;
            let mut mine = 0xFFFFFFFFu32;
            if listening {
                mine = if is32 { nc.gba.serial.siodata32 } else { (nc.gba.serial.siodata8 & 0xFF) as u32 };
            }
            let msg = encode_reply(
                now(nc),
                nc.round_cycle,
                nc.round_mode,
                if listening { LINK_REPLY_LISTENING } else { 0u8 },
                mine,
            );
            send_msg(nc, msg);
            if listening {
                let started = bit(nc.gba.serial.siocnt, 7);
                if is32 {
                    nc.gba.serial.siodata32 = nc.round_in;
                } else {
                    nc.gba.serial.siodata8 =
                        (nc.gba.serial.siodata8 & 0xFF00u16) | (nc.round_in & 0xFF) as u16;
                }
                // GBATEK: the master's clock shifts both registers whether or not the
                // slave started; the slave only gets busy-clear/IRQ if it did.
                if started {
                    finish_sio_transfer(&mut nc.gba);
                }
            }
        }
        _ => {}
    }
    round_idle(nc);
}

/// Multi-mode round start on the child: latch SIOMLT_SEND, answer the
/// parent, show busy for the round's duration.
fn slave_sample(nc: &mut NetCore) {
    let listening = sio_mode(&mut nc.gba) == smMulti;
    let mut mine = 0xFFFFu32;
    if listening {
        mine = nc.gba.serial.siodata8 as u32;
    }
    nc.round_out = mine;
    let msg = encode_reply(
        now(nc),
        nc.round_cycle,
        nc.round_mode,
        if listening { LINK_REPLY_LISTENING } else { 0u8 },
        mine,
    );
    send_msg(nc, msg);
    if listening {
        nc.gba.serial.siocnt = nc.gba.serial.siocnt | 0x0080u16; // children show busy
        nc.phase = npSlaveFinish;
        let d = nc.round_duration;
        schedule_sio_completion(&mut nc.gba, d);
    } else {
        round_idle(nc);
    }
}

fn immediate_reply(nc: &mut NetCore, m: LinkTransfer) {
    // Degenerate overlap (both units mastering at once, or we are parked in
    // our own completion): answer with current data, touch no transfer state.
    let mut mine = 0xFFFFFFFFu32;
    let mut listening = false;
    match m.mode {
        WIRE_MULTI => {
            listening = sio_mode(&mut nc.gba) == smMulti;
            mine = if listening { nc.gba.serial.siodata8 as u32 } else { 0xFFFFu32 };
        }
        WIRE_NORMAL8 | WIRE_NORMAL32 => {
            let sm = sio_mode(&mut nc.gba);
            listening = sm == smNormal8 || sm == smNormal32;
            if listening {
                mine = if m.mode == WIRE_NORMAL32 {
                    nc.gba.serial.siodata32
                } else {
                    (nc.gba.serial.siodata8 & 0xFF) as u32
                };
            }
        }
        _ => {}
    }
    let msg = encode_reply(
        now(nc),
        m.clock,
        m.mode,
        if listening { LINK_REPLY_LISTENING } else { 0u8 },
        mine,
    );
    send_msg(nc, msg);
}

fn handle_remote_transfer(nc: &mut NetCore, m: LinkTransfer) {
    if nc.phase == npMasterWait {
        // Cross-mastered transfers: each side answers the other's directly.
        immediate_reply(nc, m);
        return;
    }
    if nc.phase != npIdle {
        nc.pending_transfers.push(m); // round_idle replays it
        return;
    }
    nc.round_cycle = m.clock;
    nc.round_duration = m.duration as isize;
    nc.round_mode = m.mode;
    nc.round_in = m.data;
    match m.mode {
        WIRE_MULTI => {
            let delta = nc.round_cycle - now(nc);
            if delta > 0 {
                nc.phase = npSlaveSample; // sample at exactly cycle S
                schedule_sio_completion(&mut nc.gba, delta as isize);
            } else {
                slave_sample(nc); // already past S: sample now, busy from our clock
            }
        }
        WIRE_NORMAL8 | WIRE_NORMAL32 => {
            let delta = (nc.round_cycle + nc.round_duration as i64) - now(nc);
            nc.phase = npSlaveFinish;
            if delta > 0 {
                schedule_sio_completion(&mut nc.gba, delta as isize);
            } else {
                slave_finish(nc);
            }
        }
        _ => immediate_reply(nc, m),
    }
}

// ---------------- initiator (master) side ----------------

/// Local start-bit rising edge: send TRANSFER and schedule our own
/// completion through the normal etSerial path.
fn master_start(nc: &mut NetCore, mode: u8) {
    let dur = if mode == WIRE_MULTI {
        multi_transfer_cycles(&mut nc.gba)
    } else {
        normal_transfer_cycles(&mut nc.gba)
    };
    nc.has_mastered = true; // initiators get the speculative lead
    nc.phase = npMasterWait;
    nc.round_cycle = now(nc);
    nc.round_duration = dur;
    nc.round_mode = mode;
    nc.round_out = match mode {
        WIRE_MULTI => nc.gba.serial.siodata8 as u32,
        WIRE_NORMAL32 => nc.gba.serial.siodata32,
        _ => (nc.gba.serial.siodata8 & 0xFF) as u32,
    };
    nc.round_in = 0xFFFFFFFFu32;
    nc.round_listening = false;
    nc.got_reply = false;
    let msg = encode_transfer(nc.round_cycle, dur as u32, mode, nc.round_out);
    send_msg(nc, msg);
    schedule_sio_completion(&mut nc.gba, dur);
}

/// Latch the exchange on the initiator. `round_in`/`round_listening` hold
/// the word being latched (real, predicted or replayed).
fn master_finish(nc: &mut NetCore) {
    let listening = nc.round_listening;
    match nc.round_mode {
        WIRE_MULTI => {
            if sio_mode(&mut nc.gba) == smMulti {
                let serial = &mut nc.gba.serial;
                serial.multi_recv[nc.id as usize] = (nc.round_out & 0xFFFF) as u16;
                serial.multi_recv[(1 - nc.id) as usize] =
                    if listening { (nc.round_in & 0xFFFF) as u16 } else { 0xFFFFu16 };
                serial.multi_recv[2] = 0xFFFFu16;
                serial.multi_recv[3] = 0xFFFFu16;
            }
        }
        WIRE_NORMAL8 => {
            nc.gba.serial.siodata8 = (nc.gba.serial.siodata8 & 0xFF00u16)
                | (if listening { (nc.round_in & 0xFF) as u16 } else { 0x00FFu16 });
        }
        WIRE_NORMAL32 => {
            nc.gba.serial.siodata32 = if listening { nc.round_in } else { 0xFFFFFFFFu32 };
        }
        _ => {}
    }
    finish_sio_transfer(&mut nc.gba);
    if nc.speculative && !nc.replaying {
        log_round(nc);
    }
    round_idle(nc);
}

/// Re-emulation reached a round's completion: re-supply the logged word.
/// Consumed by cursor, not cycle: after a restore round cycles can drift a
/// few cycles, but their order and data cannot.
fn replay_master_complete(nc: &mut NetCore) {
    if nc.replay_cursor >= nc.round_log.len() as isize {
        // More rounds re-fired than logged: corrected peer data changed control
        // flow. Latch an idle line so it is at least deterministic.
        nc.replay_overrun += 1;
        nc.round_in = 0xFFFFFFFFu32;
        nc.round_listening = false;
        nc.round_predicted = true;
        master_finish(nc);
        return;
    }
    let e = nc.round_log[nc.replay_cursor as usize];
    nc.replay_cursor += 1;
    // A corrected peer word must not have changed our own outgoing word (that
    // TRANSFER was already sent).
    assert!(
        nc.round_out == e.out_word,
        "speculation divergence: replayed round outgoing word changed ({} vs logged {})",
        nc.round_out,
        e.out_word
    );
    nc.round_in = e.peer_data;
    nc.round_listening = e.listening;
    nc.round_predicted = e.predicted;
    master_finish(nc);
}

/// Our etSerial fired at S+D.
fn master_complete(nc: &mut NetCore) {
    if nc.replaying {
        replay_master_complete(nc);
        return;
    }
    if nc.got_reply || nc.peer_done {
        nc.round_predicted = false;
        master_finish(nc);
    } else if nc.speculative && now(nc) - nc.confirmed_cycle <= nc.window_cycles {
        // Predict and keep emulating; the REPLY in feed() confirms or rolls back.
        let p = predict(nc, nc.round_mode);
        nc.round_in = p.0;
        nc.round_listening = p.1;
        nc.round_predicted = true;
        master_finish(nc);
    } else {
        // Park the clock until the REPLY (or BYE) arrives.
        send_clock(nc, true);
        nc.reply_wait = true;
        enter_stall(nc);
    }
}

// ---------------- speculation: checkpoints & rollback ----------------

fn capture_snapshot(nc: &NetCore) -> NetSnapshot {
    NetSnapshot {
        phase: nc.phase,
        round_cycle: nc.round_cycle,
        round_duration: nc.round_duration,
        round_mode: nc.round_mode,
        round_out: nc.round_out,
        round_in: nc.round_in,
        round_listening: nc.round_listening,
        round_predicted: nc.round_predicted,
        got_reply: nc.got_reply,
        reply_wait: nc.reply_wait,
        pending_transfers: nc.pending_transfers.clone(),
        multi_recv: nc.gba.serial.multi_recv,
    }
}

fn restore_snapshot(nc: &mut NetCore, s: &NetSnapshot) {
    nc.phase = s.phase;
    nc.round_cycle = s.round_cycle;
    nc.round_duration = s.round_duration;
    nc.round_mode = s.round_mode;
    nc.round_out = s.round_out;
    nc.round_in = s.round_in;
    nc.round_listening = s.round_listening;
    nc.round_predicted = s.round_predicted;
    nc.got_reply = s.got_reply;
    nc.reply_wait = s.reply_wait;
    nc.pending_transfers = s.pending_transfers.clone();
    nc.gba.serial.multi_recv = s.multi_recv;
}

/// Frame-boundary snapshot of the core plus our round state.
fn take_checkpoint(nc: &mut NetCore) {
    let cycle = now(nc);
    let payload = state_payload(&mut nc.gba);
    let snap = capture_snapshot(nc);
    nc.checkpoints.push_back(Checkpoint { cycle, payload, snap });
}

/// Earliest round start a rollback to this checkpoint can re-fire (a round
/// in flight at the checkpoint re-completes first). Seeds the replay cursor
/// and bounds log retention; the two must agree or replay re-fires a round
/// with no log entry.
fn replay_start(cp: &Checkpoint) -> i64 {
    if cp.snap.phase == npMasterWait { cp.snap.round_cycle } else { cp.cycle }
}

/// Recompute confirmed_cycle (start of the oldest unconfirmed round, or
/// now()) and drop checkpoints/log entries the window no longer needs.
fn advance_confirmed(nc: &mut NetCore) {
    let mut first_unconfirmed = i64::MAX;
    for e in nc.round_log.iter() {
        if !e.confirmed && e.cycle < first_unconfirmed {
            first_unconfirmed = e.cycle;
        }
    }
    // A round in flight (not yet logged) can demand a rollback to before its
    // start, which may precede the newest checkpoint; it must bound
    // confirmed_cycle or its checkpoint gets pruned.
    if nc.phase == npMasterWait && nc.round_cycle < first_unconfirmed {
        first_unconfirmed = nc.round_cycle;
    }
    nc.confirmed_cycle = if first_unconfirmed == i64::MAX { now(nc) } else { first_unconfirmed };
    // Keep the newest checkpoint at/before confirmed_cycle as the baseline.
    while nc.checkpoints.len() >= 2 && nc.checkpoints[1].cycle <= nc.confirmed_cycle {
        nc.checkpoints.pop_front();
    }
    if nc.checkpoints.len() > 0 {
        // Retain the log back to the oldest checkpoint's replay-start, not its
        // cycle: a round straddling it re-fires on a rollback there.
        let baseline = replay_start(&nc.checkpoints[0]);
        let mut kept: Vec<RoundEntry> = Vec::new();
        for e in nc.round_log.iter() {
            if e.cycle >= baseline {
                kept.push(*e);
            }
        }
        nc.round_log = kept;
        if nc.input_log.len() > 0 {
            let mut ins: Vec<InputEvent> = Vec::new();
            for ev in nc.input_log.iter() {
                if ev.cycle >= baseline {
                    ins.push(*ev);
                }
            }
            nc.input_log = ins;
        }
    }
}

/// Restore the newest checkpoint at/before `from_cycle` and re-emulate to
/// the current clock, re-supplying each logged round's corrected peer word
/// and replaying host input. The outbox is suppressed throughout.
fn rollback_and_replay(nc: &mut NetCore, from_cycle: i64) {
    let target = now(nc);
    let mut ci: isize = -1;
    for i in (0..nc.checkpoints.len() as isize).rev() {
        if nc.checkpoints[i as usize].cycle <= from_cycle {
            ci = i;
            break;
        }
    }
    assert!(ci >= 0, "rollback: no checkpoint at/before cycle {}", from_cycle);
    let cp = nc.checkpoints[ci as usize].clone();
    nc.replay_cycles += target - cp.cycle;
    while nc.checkpoints.len() as isize > ci + 1 {
        let _ = nc.checkpoints.pop_back();
    }
    // PORT: Nim lets a StateError escape feed() (its callers catch only
    // LinkProtoError); the payload is this process's own state_payload.
    apply_state_payload(&mut nc.gba, &cp.payload).expect("rollback: checkpoint payload refused");
    nc.offset = cp.cycle - nc.gba.scheduler.cycles as i64;
    restore_snapshot(nc, &cp.snap);
    // Cursor at the first round that re-fires (see replay_start).
    let start_cycle = replay_start(&cp);
    nc.replay_cursor = 0;
    while nc.replay_cursor < nc.round_log.len() as isize
        && nc.round_log[nc.replay_cursor as usize].cycle < start_cycle
    {
        nc.replay_cursor += 1;
    }
    nc.replaying = true;
    let mut iput: usize = 0;
    while iput < nc.input_log.len() && nc.input_log[iput].cycle < now(nc) {
        iput += 1; // inputs already baked into the checkpoint
    }
    // PORT: the loop runs inside run_net_core; `nc.now()` and the input log
    // are read through the core (net_of), the frame end lends it back.
    run_net_core(nc, |gba| {
        loop {
            let c = gba.scheduler.cycles as i64;
            if !(net_of(gba).offset + c < target) {
                break;
            }
            loop {
                let c = gba.scheduler.cycles as i64;
                let n = net_of(gba);
                if !(iput < n.input_log.len() && n.input_log[iput].cycle <= n.offset + c) {
                    break;
                }
                let ev = n.input_log[iput];
                handle_input(gba, ev.input, ev.pressed);
                iput += 1;
            }
            if halted(&gba.cpu) {
                sched_fast_forward(gba);
            } else {
                tick(gba);
            }
            if gba.ppu.frame > 0 {
                with_net(gba, |nc| {
                    nc.offset += end_frame(&mut nc.gba) as i64;
                    take_checkpoint(nc); // regenerate this frame's corrected checkpoint
                });
            }
        }
    });
    nc.replaying = false;
}

// ---------------- handshake ----------------

fn reject_hello(nc: &mut NetCore, why: String) {
    send_bye(nc, LINK_BYE_MISMATCH);
    nc.hello = hsFailed;
    nc.hello_error = format!("link refused: {}", why);
}

fn handle_hello(nc: &mut NetCore, m: LinkHello) {
    if m.version != LINKPROTO_VERSION {
        reject_hello(
            nc,
            format!(
                "protocol version mismatch (you have {}, your friend has {})",
                LINKPROTO_VERSION, m.version
            ),
        );
    } else if m.system != LINK_SYSTEM_GBA {
        reject_hello(nc, format!("emulated-system mismatch (your friend's system {})", m.system));
    } else if m.unit as isize == nc.id {
        reject_hello(
            nc,
            format!("both sides claim unit {} (one must host, the other join)", nc.id),
        );
    } else if m.rom_crc != nc.rom_crc && nc.strict_crc {
        reject_hello(
            nc,
            format!(
                "ROM mismatch (your CRC32 {}, your friend's {}); both sides must run the same ROM",
                nc.rom_crc, m.rom_crc
            ),
        );
    } else {
        nc.crc_mismatch = m.rom_crc != nc.rom_crc;
        nc.hello = hsDone;
        send_clock(nc, false);
    }
}

// ---------------- message dispatch ----------------

/// No REPLY is coming (BYE or link gone): complete an exchange parked at
/// S+D as a pulled cable (all-1s data), or SIOCNT busy stays set for good.
fn finish_unanswered(nc: &mut NetCore) {
    if nc.reply_wait {
        nc.reply_wait = false;
        exit_stall(nc);
        nc.round_predicted = false;
        master_finish(nc);
    }
}

fn handle_msg(nc: &mut NetCore, m: LinkMsg) {
    if nc.hello == hsWait {
        match m {
            MsgHello(hello) => handle_hello(nc, hello),
            MsgBye(reason) => {
                nc.hello = hsFailed;
                nc.hello_error = format!("your friend's game refused the link (BYE reason {})", reason);
                nc.peer_done = true;
            }
            _ => reject_hello(nc, format!("expected HELLO, got {:?}", kind(&m))),
        }
        return;
    }
    match m {
        MsgClock(c) => {
            if c.clock > nc.peer_clock {
                nc.peer_clock = c.clock;
            }
            nc.peer_mode = c.mode;
            nc.peer_so = (c.flags & LINK_CLOCK_SO) != 0;
            nc.peer_paused = (c.flags & LINK_CLOCK_PAUSED) != 0;
        }
        MsgTransfer(t) => {
            if t.clock > nc.peer_clock {
                nc.peer_clock = t.clock;
            }
            handle_remote_transfer(nc, t);
        }
        MsgReply(r) => {
            if r.clock > nc.peer_clock {
                nc.peer_clock = r.clock;
            }
            let listening = (r.flags & LINK_REPLY_LISTENING) != 0;
            if nc.speculative {
                let idx = replay_round(nc, r.cycle);
                let our_word = if idx >= 0 { nc.round_log[idx as usize].out_word } else { nc.round_out };
                note_reply(nc, r.mode, r.data, listening, our_word);
                if idx >= 0 && !nc.round_log[idx as usize].confirmed {
                    let i = idx as usize;
                    if !nc.round_log[i].predicted {
                        nc.round_log[i].confirmed = true; // was latched from a real reply
                    } else if nc.round_log[i].peer_data == r.data && nc.round_log[i].listening == listening {
                        nc.round_log[i].confirmed = true;
                        nc.pred_hits += 1;
                    } else {
                        // Misprediction: correct the log and re-emulate from there.
                        nc.pred_misses += 1;
                        nc.rollbacks += 1;
                        nc.round_log[i].peer_data = r.data;
                        nc.round_log[i].listening = listening;
                        nc.round_log[i].predicted = false;
                        nc.round_log[i].confirmed = true;
                        rollback_and_replay(nc, r.cycle);
                    }
                    advance_confirmed(nc);
                    return;
                }
                // idx < 0: reply for the still-in-flight round (beat S+D); fall through.
            }
            if nc.phase == npMasterWait && r.cycle == nc.round_cycle {
                nc.round_in = r.data;
                nc.round_listening = listening;
                nc.got_reply = true;
                if nc.reply_wait {
                    // Parked at S+D for exactly this reply: complete at the parked cycle.
                    nc.reply_wait = false;
                    exit_stall(nc);
                    nc.round_predicted = false;
                    master_finish(nc);
                    if nc.speculative {
                        advance_confirmed(nc);
                    }
                }
            }
            // else: stale reply for an abandoned round; drop it
        }
        MsgBye(_) => {
            nc.peer_done = true;
            nc.peer_clock = i64::MAX >> 2; // never lead-stall on a finished peer
            finish_unanswered(nc);
        }
        MsgHello(_) => {} // post-handshake HELLO: ignore
    }
}

/// Ingest transport bytes (any chunking) and dispatch every complete
/// message. `Err` on a corrupt stream (Nim raises LinkProtoError).
/// PORT: Nim `feed(nc, data)`; the name is linkproto's decoder `feed`.
pub fn feed_net_core(nc: &mut NetCore, data: &[u8]) -> Result<(), LinkProtoError> {
    crate::common::linkproto::feed(&mut nc.dec, data);
    let mut m = LinkMsg::default();
    while next(&mut nc.dec, &mut m)? {
        handle_msg(nc, m);
    }
    Ok(())
}

// ---------------- driver methods ----------------

pub fn remote_sio_driver_siocnt_status(gba: &mut Gba, mode: SioMode) -> u16 {
    match mode {
        smMulti => {
            // GBATEK: SI = 0 parent / 1 child, SD = 1 when every unit is ready. The
            // peer's readiness comes from its CLOCK beacons.
            // PORT: reads only the NetCore's own fields, so it does not lend the core.
            let nc = net_of(gba);
            let mut v = ((nc.id & 3) as u16) << 4;
            if nc.id != 0 {
                v = v | 0x0004u16;
            }
            if peer_in_multi(nc) {
                v = v | 0x0008u16;
            }
            v
        }
        smNormal8 | smNormal32 => {
            // SI = the peer's last reported SO while it is in a normal mode; else high.
            let nc = net_of(gba);
            if peer_in_normal(nc) {
                if nc.peer_so { 0x0004u16 } else { 0x0000u16 }
            } else {
                0x0004u16
            }
        }
        _ => sio_driver_siocnt_status(gba, mode),
    }
}

pub fn remote_sio_driver_start(gba: &mut Gba, mode: SioMode) {
    with_net(gba, |nc| match mode {
        smNormal8 | smNormal32 => {
            if bit(nc.gba.serial.siocnt, 0) {
                // internal clock: we are the master
                if nc.phase == npIdle {
                    master_start(nc, if mode == smNormal32 { WIRE_NORMAL32 } else { WIRE_NORMAL8 });
                }
            }
        }
        smMulti => {
            if nc.id == 0 {
                if nc.phase == npIdle {
                    // hardware can't restart a round in flight
                    master_start(nc, WIRE_MULTI);
                }
            } else {
                // Children can't initiate; their start bit is a read-only busy flag.
                nc.gba.serial.siocnt = nc.gba.serial.siocnt & !0x0080u16;
            }
        }
        _ => {}
    })
}

pub fn remote_sio_driver_complete(gba: &mut Gba, mode: SioMode) {
    let _ = mode;
    with_net(gba, |nc| match nc.phase {
        npMasterWait => master_complete(nc),
        npSlaveSample => slave_sample(nc),
        npSlaveFinish => slave_finish(nc),
        npIdle => finish_sio_transfer(&mut nc.gba), // stray event (mode switched away)
    })
}

pub fn remote_sio_driver_detached(gba: &mut Gba) {
    // Unplugged (teardown swaps in the no-cable driver): an exchange waiting
    // on the peer ends as a pulled cable, as on a BYE.
    with_net(gba, |nc| finish_unanswered(nc))
}

pub fn remote_sio_driver_mode_changed(gba: &mut Gba, old_mode: SioMode, new_mode: SioMode) {
    let _ = (old_mode, new_mode);
    // The peer's SD/SI status bits depend on our mode; tell it right away.
    with_net(gba, |nc| send_clock(nc, false))
}

// ---------------- the advance loop ----------------

/// Advance the local core by up to one slice, never blocking: naFrame at a
/// frame boundary, naProgress mid-frame, naStalled with the clock parked on
/// the peer (feed() unblocks it), naHello before the handshake is done.
/// A stall inside a frame resumes that frame on a later call.
pub fn try_advance(nc: &mut NetCore) -> NetAdvance {
    match nc.hello {
        hsWait => return naHello,
        hsFailed => return naHello,
        hsDone => {}
    }
    if nc.reply_wait {
        return naStalled; // parked at S+D inside an exchange; feed() resolves it
    }
    if !nc.in_frame {
        nc.gba.frame_start_cycles = nc.gba.scheduler.cycles;
        nc.in_frame = true;
    }
    // A responder mid-exchange owes the REPLY the initiator is parked on; a
    // lead/window stall here deadlocks both sides (cross-game multi trades).
    // So drain an in-flight exchange to its completion instead of stalling:
    // sampling already happened at the anchor, and the round bounds the drain.
    let inflight = nc.phase == npSlaveSample || nc.phase == npSlaveFinish;
    let mut draining = false;
    if !nc.peer_done && now(nc) > nc.peer_clock + effective_lead(nc) {
        if !inflight {
            if !nc.lead_wait {
                nc.lead_wait = true;
                enter_stall(nc);
                send_clock(nc, true);
            }
            return naStalled;
        }
        draining = true; // bypass the stall to close the in-flight exchange
    } else if nc.lead_wait {
        nc.lead_wait = false;
        exit_stall(nc);
    }
    // Speculation back-pressure: park when the window fills until REPLYs
    // advance confirmed_cycle.
    if nc.speculative && !nc.peer_done && now(nc) - nc.confirmed_cycle > nc.window_cycles {
        if !inflight {
            if !nc.window_wait {
                nc.window_wait = true;
                enter_stall(nc);
                send_clock(nc, true);
            }
            return naStalled;
        }
        draining = true;
    } else if nc.window_wait {
        nc.window_wait = false;
        exit_stall(nc);
    }
    if now(nc) - nc.last_clock_sent >= CLOCK_INTERVAL {
        send_clock(nc, false);
    }
    let target = nc.gba.scheduler.cycles + NETLINK_SLICE as CycleCount;
    // PORT: the loop runs inside run_net_core; the NetCore is read through
    // the core (net_of).
    let early = run_net_core(nc, |gba| {
        while gba.scheduler.cycles < target && gba.ppu.frame == 0 {
            if halted(&gba.cpu) {
                sched_fast_forward(gba);
            } else {
                tick(gba);
            }
            if net_of(gba).reply_wait {
                return Some(naStalled); // etSerial parked the clock mid-slice
            }
            if draining && net_of(gba).phase == npIdle {
                // Drained; hand back so the next call re-evaluates the stall.
                return Some(naProgress);
            }
        }
        None
    });
    if let Some(r) = early {
        return r;
    }
    if nc.gba.ppu.frame > 0 {
        send_clock(nc, false);
        nc.offset += end_frame(&mut nc.gba) as i64;
        nc.in_frame = false;
        if nc.speculative {
            take_checkpoint(nc);
            advance_confirmed(nc);
        }
        return naFrame;
    }
    naProgress
}

// ---------------- construction ----------------

/// Reset the link-clock origin to the core's current cycle (attaching to a
/// running core). Only valid before the first CLOCK is sent.
pub fn rebaseline(nc: &mut NetCore) {
    nc.offset = -(nc.gba.scheduler.cycles as i64);
}

/// One-line state dump for frontends' diagnostics.
pub fn debug_state(nc: &NetCore) -> String {
    let mut result = format!(
        "hello={:?} phase={:?} now={} peer_clock={} reply_wait={} lead_wait={} got_reply={} round_cycle={} pending={} stalls={} peer_mode={} peer_done={}",
        nc.hello,
        nc.phase,
        now(nc),
        nc.peer_clock,
        nc.reply_wait,
        nc.lead_wait,
        nc.got_reply,
        nc.round_cycle,
        nc.pending_transfers.len(),
        nc.stall_count,
        nc.peer_mode,
        nc.peer_done
    );
    if nc.speculative {
        result.push_str(&format!(
            " spec[hits={} misses={} rollbacks={} ckpts={} log={} window_wait={} confirmed={} replay_cyc={}]",
            nc.pred_hits,
            nc.pred_misses,
            nc.rollbacks,
            nc.checkpoints.len(),
            nc.round_log.len(),
            nc.window_wait,
            nc.confirmed_cycle,
            nc.replay_cycles
        ));
    }
    result
}

// ---- speculation test/telemetry hooks ----

/// No speculated round is still awaiting its REPLY; tests drain to this.
pub fn all_confirmed(nc: &NetCore) -> bool {
    for e in nc.round_log.iter() {
        if !e.confirmed {
            return false;
        }
    }
    true
}

pub fn pred_stats(nc: &NetCore) -> (isize, isize, isize) {
    (nc.pred_hits, nc.pred_misses, nc.rollbacks)
}

pub fn replay_cost(nc: &NetCore) -> i64 {
    nc.replay_cycles
}

/// Nonzero means speculation could not stay bit-identical (corrected data
/// changed control flow). Should be 0 on a healthy predictor.
pub fn replay_overruns(nc: &NetCore) -> isize {
    nc.replay_overrun
}

/// Bench hook: A/B the echo-aware predictor against plain "same as last".
pub fn set_echo_predict(nc: &mut NetCore, on: bool) {
    nc.echo_predict = on;
}

/// Test hook: mispredict the next `n` rounds to exercise rollback recovery.
pub fn force_mispredict(nc: &mut NetCore, n: isize) {
    nc.force_wrong = n;
}

/// Apply a host keypress and record it so a rollback replays it at the
/// same cycle. The wasm bridge routes input here; netlink does not.
pub fn note_input(nc: &mut NetCore, input: Input, pressed: bool) {
    handle_input(&mut nc.gba, input, pressed);
    if nc.speculative && !nc.replaying {
        let cycle = now(nc);
        nc.input_log.push(InputEvent { cycle, input, pressed });
    }
}

/// Wire a post-init core to the protocol and queue our HELLO. id 0 =
/// host = multi-mode unit 0. `lead` is the idle bounded-lead window (above
/// the transport's byte-exchange cadence; the sides need not agree);
/// `lead_active` the tighter one while a link SIO mode is active.
/// `speculative`: the master predicts REPLYs and rolls back to a frame
/// checkpoint on a misprediction. `attach = false` leaves the core on its
/// own driver until the transport plugs in a RemoteSioDriver.
/// (Nim defaults: strict_crc = true, lead = lead_active = NETLINK_LEAD,
/// speculative = false, attach = true.)
pub fn new_net_core(
    gba: Box<Gba>,
    id: isize,
    rom_crc: u32,
    strict_crc: bool,
    lead: i64,
    lead_active: i64,
    speculative: bool,
    attach: bool,
) -> NetCore {
    assert!(id == 0 || id == 1, "the network link is 2-player: unit id must be 0 or 1");
    let mut result = blank_net_core(gba);
    result.id = id;
    result.rom_crc = rom_crc;
    result.strict_crc = strict_crc;
    result.lead = lead;
    result.lead_active = lead_active;
    result.peer_mode = 0xFF;
    result.speculative = speculative;
    result.echo_predict = true;
    result.window_cycles = SPEC_WINDOW_FRAMES as i64 * FRAME_CYCLES;
    result.checkpoints = VecDeque::new();
    result.stand_in = Some(Box::new(blank_net_core(Box::<Gba>::default())));
    send_msg(&mut result, encode_hello(LINK_SYSTEM_GBA, id as u8, rom_crc));
    result.gba.cpu.wl_cross_events = false; // the slice loop steps one event at most
    if attach {
        set_sio_driver(&mut result.gba, SioDriver { kind: SioDriverKind::Remote });
    }
    result
}
