//! Transport-independent network-link state machine.
//! Never blocks or touches a transport: bytes arrive through `feed_net_core`,
//! frames leave via `take_outgoing`, and the clock advances only in
//! `try_advance`, which returns NetAdvance::Stalled instead of waiting.
//! The sync model (bounded lead, TRANSFER anchored at S, reply_wait at S+D):
//! docs/dev/multiplayer.md "Network sync model". cpu.tick dispatches events
//! after the instruction that crossed them, so try_advance sees reply_wait
//! before another instruction runs; it does not run before the HELLO
//! handshake reaches HelloState::Done.
//!
//! Ownership follows link.rs. A NetCore owns its machine (`nc.gba`).
//! The core is stepped only through `run_net_core`, which moves the NetCore
//! into the running core (`gba.serial.travel`); the RemoteSioDriver methods
//! take it back out and lend it the core (`with_net`), so every driver body
//! below reads `nc.gba`. A NetCore keeps a stand-in of itself
//! (`stand_in`, holding a stand-in machine) to leave in place meanwhile.
//! The two loops that step the core (try_advance, rollback_and_replay) run
//! inside run_net_core and read the NetCore through the core (`net_of`).
use super::*;
use crate::common::linkproto::{
    LINK_BYE_MISMATCH, LINK_CLOCK_BLOCKED, LINK_CLOCK_PAUSED, LINK_CLOCK_SO, LINK_MODE_GPIO, LINK_MODE_JOYBUS,
    LINK_MODE_MULTI, LINK_MODE_NORMAL8, LINK_MODE_NORMAL32, LINK_MODE_UART, LINK_REPLY_LISTENING, LINK_SYSTEM_GBA,
    LINKPROTO_VERSION, LinkDecoder, LinkHello, LinkMsg, LinkProtoError, LinkTransfer, MsgBye, MsgClock, MsgHello,
    MsgReply, MsgTransfer, encode_bye, encode_clock, encode_hello, encode_reply, encode_transfer,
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
/// before falling back to the reply_wait stall. Caps rollback work and
/// checkpoint memory (one state payload per frame).
pub const SPEC_WINDOW_FRAMES: isize = 8;
/// Saturating cap on the per-mode "responder mirrors us" counter.
const ECHO_MAX: isize = 4;
/// Predict our own outgoing word once the responder has echoed us this
/// many rounds (the symmetric Cable Club sync).
const ECHO_CONFIRM: isize = 2;

ord_enum! {
    pub enum NetPhase {
        Idle,
        MasterWait,  // local transfer scheduled; EventType::Serial completes it
        SlaveSample, // EventType::Serial at cycle S: sample SIOMLT_SEND, reply, busy
        SlaveFinish, // EventType::Serial at exchange end: latch data, busy-clear + IRQ
    }
}

ord_enum! {
    pub enum HelloState {
        /// our HELLO is queued; the peer's has not arrived yet
        Wait,
        /// handshake accepted on our side; emulation may run
        Done,
        /// rejected (either direction) — see hello_error
        Failed,
    }
}
ord_enum! {
    pub enum NetAdvance {
        /// handshake incomplete: feed more bytes, don't emulate yet
        Hello,
        /// advanced one slice; call again to continue the frame
        Progress,
        /// a full video frame just completed
        Frame,
        /// emulated clock is parked waiting for the peer
        Stalled,
    }
}
/// A completed master round since `confirmed_cycle`; replayed during a
/// rollback and confirmed/corrected against arriving REPLYs.
#[derive(Clone, Copy, Default)]
pub struct RoundEntry {
    pub cycle: i64, // transfer start S (the round's key)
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
                              // frame's round re-latches (link.rs too)
    pub keyinput: KEYINPUT,   // not in state_payload either: the newest keys
                              // would meet the checkpoint's keypad interrupt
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
    pub round_mode: u8,        // wire transfer mode (LINK_MODE_*)
    pub round_out: u32,        // our sampled outgoing word
    pub round_in: u32,         // the peer's word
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
    pub speculative: bool,                 // OFF: everything below is inert
    pub window_cycles: i64,                // bound on how far ahead of confirmed we may run
    pub has_mastered: bool,                // this side initiates transfers (widens its lead)
    pub round_predicted: bool,             // the in-flight round's completion was a prediction
    pub replaying: bool,                   // inside rollback re-emulation (suppress the outbox)
    pub replay_cursor: isize,              // next round_log index to re-supply during replay
    pub confirmed_cycle: i64,              // rounds up to here are confirmed by the peer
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
    pub rollbacks: isize,      // telemetry
    pub replay_cycles: i64,    // total cycles re-emulated by rollbacks
    pub replay_overrun: isize, // times replay ran past the log (lossy idle-latch fallback)
    /// What stands in for this NetCore while it travels with its core
    /// (see the top).
    pub stand_in: Option<Box<NetCore>>,
}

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
        hello: HelloState::Wait,
        hello_error: String::new(),
        crc_mismatch: false,
        peer_clock: 0,
        peer_mode: 0,
        peer_so: false,
        peer_done: false,
        peer_paused: false,
        paused: false,
        last_clock_sent: 0,
        phase: NetPhase::Idle,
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

// ---------------- ownership plumbing ----------------

impl NetCore {
    /// Run `f` on the core with the NetCore travelling inside it (see the top).
    pub fn run_net_core<R>(&mut self, f: impl FnOnce(&mut Gba) -> R) -> R {
        let mut travel = self.stand_in.take().expect("netcore: core is already running");
        core::mem::swap(self, &mut *travel);
        core::mem::swap(&mut self.gba, &mut travel.gba);
        self.gba.serial.travel = SioTravel::Net(travel);
        let r = f(&mut self.gba);
        let mut travel = match core::mem::take(&mut self.gba.serial.travel) {
            SioTravel::Net(b) => b,
            _ => unreachable!("netcore: travel slot lost"),
        };
        core::mem::swap(&mut self.gba, &mut travel.gba);
        core::mem::swap(self, &mut *travel);
        self.stand_in = Some(travel);
        r
    }
}

impl Gba {
    /// The NetCore travelling with a running core. Its `gba` is the
    /// stand-in: read only the NetCore's own fields through this.
    fn net_of(&mut self) -> &mut NetCore {
        match &mut self.serial.travel {
            SioTravel::Net(b) => b,
            _ => panic!("remote driver called outside its NetCore's step"),
        }
    }

    /// A driver method's view of its NetCore: out of the running core,
    /// the core lent to it, `f(nc)`, then both back.
    fn with_net<R>(&mut self, f: impl FnOnce(&mut NetCore) -> R) -> R {
        let mut nc = match core::mem::take(&mut self.serial.travel) {
            SioTravel::Net(b) => b,
            _ => panic!("remote driver called outside its NetCore's step"),
        };
        core::mem::swap(&mut *nc.gba, self);
        let r = f(&mut nc);
        core::mem::swap(&mut *nc.gba, self);
        self.serial.travel = SioTravel::Net(nc);
        r
    }
}

// ---------------- clocks & wire helpers ----------------

impl NetCore {
    fn now(&self) -> i64 {
        self.offset + self.gba.scheduler.cycles as i64
    }
}

fn wire_mode(m: SioMode) -> u8 {
    // Wire encoding is fixed by the protocol, independent of enum order
    match m {
        SioMode::Normal8 => LINK_MODE_NORMAL8,
        SioMode::Normal32 => LINK_MODE_NORMAL32,
        SioMode::Multi => LINK_MODE_MULTI,
        SioMode::Uart => LINK_MODE_UART,
        SioMode::GeneralPurpose => LINK_MODE_GPIO,
        SioMode::JoyBus => LINK_MODE_JOYBUS,
    }
}

const WIRE_MULTI: u8 = LINK_MODE_MULTI;
const WIRE_NORMAL8: u8 = LINK_MODE_NORMAL8;
const WIRE_NORMAL32: u8 = LINK_MODE_NORMAL32;

impl NetCore {
    fn peer_in_multi(&self) -> bool {
        self.peer_mode == WIRE_MULTI
    }
    fn peer_in_normal(&self) -> bool {
        self.peer_mode == WIRE_NORMAL8 || self.peer_mode == WIRE_NORMAL32
    }

    /// The tight lead while either side is in a link SIO mode, else the idle
    /// lead. A speculating master may run a whole window ahead (rollback
    /// repairs divergence); the responder keeps the tight lead so it samples
    /// each transfer near its anchor cycle.
    fn effective_lead(&self) -> i64 {
        if self.speculative && self.has_mastered {
            return self.window_cycles + FRAME_CYCLES;
        }
        let m = self.gba.sio_mode();
        if m == SioMode::Multi
            || m == SioMode::Normal8
            || m == SioMode::Normal32
            || self.peer_in_multi()
            || self.peer_in_normal()
        {
            self.lead.min(self.lead_active)
        } else {
            self.lead
        }
    }

    fn send_msg(&mut self, data: Vec<u8>) {
        // Replay must not re-send: every frame went out on the original pass.
        if self.replaying {
            return;
        }
        self.outbox.push(data);
    }

    /// Hand the queued wire frames (in order) to the transport.
    pub fn take_outgoing(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.outbox)
    }

    pub fn has_outgoing(&self) -> bool {
        !self.outbox.is_empty()
    }

    fn send_clock(&mut self, blocked: bool) {
        if self.peer_done {
            return; // a finished peer never stalls on our clock
        }
        let mut flags = 0u8;
        if bit(self.gba.serial.siocnt, 3) {
            flags |= LINK_CLOCK_SO;
        }
        if blocked {
            flags |= LINK_CLOCK_BLOCKED;
        }
        if self.paused {
            flags |= LINK_CLOCK_PAUSED;
        }
        let m = self.gba.sio_mode();
        let msg = encode_clock(self.now(), wire_mode(m), flags);
        self.send_msg(msg);
        self.last_clock_sent = self.now();
    }

    /// Tell the peer at once, so its stall on our stopped clock reads as a
    /// pause rather than a lost link.
    pub fn set_paused(&mut self, paused: bool) {
        if paused == self.paused {
            return;
        }
        self.paused = paused;
        self.send_clock(false);
    }

    /// A stall left the core inside a frame (try_advance resumes it).
    pub fn mid_frame(&self) -> bool {
        self.in_frame
    }

    pub fn send_bye(&mut self, reason: u8) {
        self.send_msg(encode_bye(reason));
    }

    // ---------------- speculation: prediction & round log ----------------

    /// Guess the responder's next REPLY for `mode`: our own word once it has
    /// mirrored us for ECHO_CONFIRM rounds (the Cable Club "all players ready"
    /// sync, where "same as last" mispredicts every change), else its last word.
    fn predict(&mut self, mode: u8) -> (u32, bool) {
        let idx = (mode as isize & 7) as usize;
        if self.force_wrong > 0 {
            self.force_wrong -= 1;
            return (0xDEAD0000u32 | (self.pred_hits + self.pred_misses) as u32, true);
        }
        if self.echo_predict && self.peer_echo[idx] >= ECHO_CONFIRM {
            return (self.round_out, self.last_reply[idx].1);
        }
        self.last_reply[idx]
    }

    /// Record the peer's real word and whether it mirrored our output.
    fn note_reply(&mut self, mode: u8, word: u32, listening: bool, our_word: u32) {
        let idx = (mode as isize & 7) as usize;
        self.last_reply[idx] = (word, listening);
        if word == our_word {
            self.peer_echo[idx] = (self.peer_echo[idx] + 1).min(ECHO_MAX);
        } else {
            self.peer_echo[idx] = (self.peer_echo[idx] - 1).max(0);
        }
    }

    /// Append the just-completed master round (live pass only).
    fn log_round(&mut self) {
        self.round_log.push(RoundEntry {
            cycle: self.round_cycle,
            mode: self.round_mode,
            peer_data: self.round_in,
            listening: self.round_listening,
            out_word: self.round_out,
            predicted: self.round_predicted,
            confirmed: !self.round_predicted,
        });
    }

    /// Index of the logged round starting at `cycle` (−1 if none).
    fn replay_round(&self, cycle: i64) -> isize {
        for i in 0..self.round_log.len() {
            if self.round_log[i].cycle == cycle {
                return i as isize;
            }
        }
        -1
    }

    // ---------------- stall latches ----------------

    fn enter_stall(&mut self) {
        if !self.stalled {
            self.stalled = true;
            self.stall_count += 1;
        }
    }

    fn exit_stall(&mut self) {
        self.stalled = false;
    }

    // ---------------- responder (slave) side ----------------

    fn round_idle(&mut self) {
        // Service a TRANSFER the peer opened while we were mid-round.
        self.phase = NetPhase::Idle;
        if !self.pending_transfers.is_empty() {
            let m = self.pending_transfers[0];
            self.pending_transfers.remove(0);
            self.handle_remote_transfer(m);
        }
    }

    /// The exchange point on the responding unit.
    fn slave_finish(&mut self) {
        match self.round_mode {
            WIRE_MULTI => {
                if self.gba.sio_mode() == SioMode::Multi {
                    let serial = &mut self.gba.serial;
                    serial.multi_recv[self.id as usize] = (self.round_out & 0xFFFF) as u16;
                    serial.multi_recv[(1 - self.id) as usize] = (self.round_in & 0xFFFF) as u16;
                    serial.multi_recv[2] = 0xFFFFu16;
                    serial.multi_recv[3] = 0xFFFFu16;
                }
                // Also clears a stale busy bit if the game switched modes mid-round.
                self.gba.finish_sio_transfer();
            }
            WIRE_NORMAL8 | WIRE_NORMAL32 => {
                // The whole full-duplex exchange happens at the master's completion
                // cycle (as in link.rs complete_normal).
                let is32 = self.round_mode == WIRE_NORMAL32;
                let m = self.gba.sio_mode();
                let listening = m == SioMode::Normal8 || m == SioMode::Normal32;
                let mut mine = 0xFFFFFFFFu32;
                if listening {
                    mine = if is32 { self.gba.serial.siodata32 } else { (self.gba.serial.siodata8 & 0xFF) as u32 };
                }
                let msg = encode_reply(
                    self.now(),
                    self.round_cycle,
                    self.round_mode,
                    if listening { LINK_REPLY_LISTENING } else { 0u8 },
                    mine,
                );
                self.send_msg(msg);
                if listening {
                    let started = bit(self.gba.serial.siocnt, 7);
                    if is32 {
                        self.gba.serial.siodata32 = self.round_in;
                    } else {
                        self.gba.serial.siodata8 =
                            (self.gba.serial.siodata8 & 0xFF00u16) | (self.round_in & 0xFF) as u16;
                    }
                    // GBATEK: the master's clock shifts both registers whether or not the
                    // slave started; the slave only gets busy-clear/IRQ if it did.
                    if started {
                        self.gba.finish_sio_transfer();
                    }
                }
            }
            _ => {}
        }
        self.round_idle();
    }

    /// Multi-mode round start on the child: latch SIOMLT_SEND, answer the
    /// parent, show busy for the round's duration.
    fn slave_sample(&mut self) {
        let listening = self.gba.sio_mode() == SioMode::Multi;
        let mut mine = 0xFFFFu32;
        if listening {
            mine = self.gba.serial.siodata8 as u32;
        }
        self.round_out = mine;
        let msg = encode_reply(
            self.now(),
            self.round_cycle,
            self.round_mode,
            if listening { LINK_REPLY_LISTENING } else { 0u8 },
            mine,
        );
        self.send_msg(msg);
        if listening {
            self.gba.serial.siocnt |= 0x0080u16; // children show busy
            self.phase = NetPhase::SlaveFinish;
            let d = self.round_duration;
            self.gba.schedule_sio_completion(d);
        } else {
            self.round_idle();
        }
    }

    fn immediate_reply(&mut self, m: LinkTransfer) {
        // Degenerate overlap (both units mastering at once, or we are parked in
        // our own completion): answer with current data, touch no transfer state.
        let mut mine = 0xFFFFFFFFu32;
        let mut listening = false;
        match m.mode {
            WIRE_MULTI => {
                listening = self.gba.sio_mode() == SioMode::Multi;
                mine = if listening { self.gba.serial.siodata8 as u32 } else { 0xFFFFu32 };
            }
            WIRE_NORMAL8 | WIRE_NORMAL32 => {
                let sm = self.gba.sio_mode();
                listening = sm == SioMode::Normal8 || sm == SioMode::Normal32;
                if listening {
                    mine = if m.mode == WIRE_NORMAL32 {
                        self.gba.serial.siodata32
                    } else {
                        (self.gba.serial.siodata8 & 0xFF) as u32
                    };
                }
            }
            _ => {}
        }
        let msg = encode_reply(self.now(), m.clock, m.mode, if listening { LINK_REPLY_LISTENING } else { 0u8 }, mine);
        self.send_msg(msg);
    }

    fn handle_remote_transfer(&mut self, m: LinkTransfer) {
        if self.phase == NetPhase::MasterWait {
            // Cross-mastered transfers: each side answers the other's directly.
            self.immediate_reply(m);
            return;
        }
        if self.phase != NetPhase::Idle {
            self.pending_transfers.push(m); // round_idle replays it
            return;
        }
        self.round_cycle = m.clock;
        self.round_duration = m.duration as isize;
        self.round_mode = m.mode;
        self.round_in = m.data;
        match m.mode {
            WIRE_MULTI => {
                let delta = self.round_cycle - self.now();
                if delta > 0 {
                    self.phase = NetPhase::SlaveSample; // sample at exactly cycle S
                    self.gba.schedule_sio_completion(delta as isize);
                } else {
                    self.slave_sample(); // already past S: sample now, busy from our clock
                }
            }
            WIRE_NORMAL8 | WIRE_NORMAL32 => {
                let delta = (self.round_cycle + self.round_duration as i64) - self.now();
                self.phase = NetPhase::SlaveFinish;
                if delta > 0 {
                    self.gba.schedule_sio_completion(delta as isize);
                } else {
                    self.slave_finish();
                }
            }
            _ => self.immediate_reply(m),
        }
    }

    // ---------------- initiator (master) side ----------------

    /// Local start-bit rising edge: send TRANSFER and schedule our own
    /// completion through the normal EventType::Serial path.
    fn master_start(&mut self, mode: u8) {
        let dur = if mode == WIRE_MULTI { self.gba.multi_transfer_cycles() } else { self.gba.normal_transfer_cycles() };
        self.has_mastered = true; // initiators get the speculative lead
        self.phase = NetPhase::MasterWait;
        self.round_cycle = self.now();
        self.round_duration = dur;
        self.round_mode = mode;
        self.round_out = match mode {
            WIRE_MULTI => self.gba.serial.siodata8 as u32,
            WIRE_NORMAL32 => self.gba.serial.siodata32,
            _ => (self.gba.serial.siodata8 & 0xFF) as u32,
        };
        self.round_in = 0xFFFFFFFFu32;
        self.round_listening = false;
        self.got_reply = false;
        let msg = encode_transfer(self.round_cycle, dur as u32, mode, self.round_out);
        self.send_msg(msg);
        self.gba.schedule_sio_completion(dur);
    }

    /// Latch the exchange on the initiator. `round_in`/`round_listening` hold
    /// the word being latched (real, predicted or replayed).
    fn master_finish(&mut self) {
        let listening = self.round_listening;
        match self.round_mode {
            WIRE_MULTI => {
                if self.gba.sio_mode() == SioMode::Multi {
                    let serial = &mut self.gba.serial;
                    serial.multi_recv[self.id as usize] = (self.round_out & 0xFFFF) as u16;
                    serial.multi_recv[(1 - self.id) as usize] =
                        if listening { (self.round_in & 0xFFFF) as u16 } else { 0xFFFFu16 };
                    serial.multi_recv[2] = 0xFFFFu16;
                    serial.multi_recv[3] = 0xFFFFu16;
                }
            }
            WIRE_NORMAL8 => {
                self.gba.serial.siodata8 = (self.gba.serial.siodata8 & 0xFF00u16)
                    | (if listening { (self.round_in & 0xFF) as u16 } else { 0x00FFu16 });
            }
            WIRE_NORMAL32 => {
                self.gba.serial.siodata32 = if listening { self.round_in } else { 0xFFFFFFFFu32 };
            }
            _ => {}
        }
        self.gba.finish_sio_transfer();
        if self.speculative && !self.replaying {
            self.log_round();
        }
        self.round_idle();
    }

    /// Re-emulation reached a round's completion: re-supply the logged word.
    /// Consumed by cursor, not cycle: after a restore round cycles can drift a
    /// few cycles, but their order and data cannot.
    fn replay_master_complete(&mut self) {
        if self.replay_cursor >= self.round_log.len() as isize {
            // More rounds re-fired than logged: corrected peer data changed control
            // flow. Latch an idle line so it is at least deterministic.
            self.replay_overrun += 1;
            self.round_in = 0xFFFFFFFFu32;
            self.round_listening = false;
            self.round_predicted = true;
            self.master_finish();
            return;
        }
        let e = self.round_log[self.replay_cursor as usize];
        self.replay_cursor += 1;
        // A corrected peer word must not have changed our own outgoing word (that
        // TRANSFER was already sent).
        assert!(
            self.round_out == e.out_word,
            "speculation divergence: replayed round outgoing word changed ({} vs logged {})",
            self.round_out,
            e.out_word
        );
        self.round_in = e.peer_data;
        self.round_listening = e.listening;
        self.round_predicted = e.predicted;
        self.master_finish();
    }

    /// Our EventType::Serial fired at S+D.
    fn master_complete(&mut self) {
        if self.replaying {
            self.replay_master_complete();
            return;
        }
        if self.got_reply || self.peer_done {
            self.round_predicted = false;
            self.master_finish();
        } else if self.speculative && self.now() - self.confirmed_cycle <= self.window_cycles {
            // Predict and keep emulating; the REPLY in feed() confirms or rolls back.
            let p = self.predict(self.round_mode);
            self.round_in = p.0;
            self.round_listening = p.1;
            self.round_predicted = true;
            self.master_finish();
        } else {
            // Park the clock until the REPLY (or BYE) arrives.
            self.send_clock(true);
            self.reply_wait = true;
            self.enter_stall();
        }
    }

    // ---------------- speculation: checkpoints & rollback ----------------

    fn capture_snapshot(&self) -> NetSnapshot {
        NetSnapshot {
            phase: self.phase,
            round_cycle: self.round_cycle,
            round_duration: self.round_duration,
            round_mode: self.round_mode,
            round_out: self.round_out,
            round_in: self.round_in,
            round_listening: self.round_listening,
            round_predicted: self.round_predicted,
            got_reply: self.got_reply,
            reply_wait: self.reply_wait,
            pending_transfers: self.pending_transfers.clone(),
            multi_recv: self.gba.serial.multi_recv,
            keyinput: self.gba.keypad.keyinput,
        }
    }

    fn restore_snapshot(&mut self, s: &NetSnapshot) {
        self.phase = s.phase;
        self.round_cycle = s.round_cycle;
        self.round_duration = s.round_duration;
        self.round_mode = s.round_mode;
        self.round_out = s.round_out;
        self.round_in = s.round_in;
        self.round_listening = s.round_listening;
        self.round_predicted = s.round_predicted;
        self.got_reply = s.got_reply;
        self.reply_wait = s.reply_wait;
        self.pending_transfers = s.pending_transfers.clone();
        self.gba.serial.multi_recv = s.multi_recv;
        self.gba.keypad.keyinput = s.keyinput;
    }

    /// Frame-boundary snapshot of the core plus our round state.
    fn take_checkpoint(&mut self) {
        let cycle = self.now();
        let payload = self.gba.state_payload();
        let snap = self.capture_snapshot();
        self.checkpoints.push_back(Checkpoint { cycle, payload, snap });
    }
}

impl Checkpoint {
    /// Earliest round start a rollback to this checkpoint can re-fire (a round
    /// in flight at the checkpoint re-completes first). Seeds the replay cursor
    /// and bounds log retention; the two must agree or replay re-fires a round
    /// with no log entry.
    fn replay_start(&self) -> i64 {
        if self.snap.phase == NetPhase::MasterWait { self.snap.round_cycle } else { self.cycle }
    }
}

impl NetCore {
    /// Recompute confirmed_cycle (start of the oldest unconfirmed round, or
    /// now()) and drop checkpoints/log entries the window no longer needs.
    fn advance_confirmed(&mut self) {
        let mut first_unconfirmed = i64::MAX;
        for e in self.round_log.iter() {
            if !e.confirmed && e.cycle < first_unconfirmed {
                first_unconfirmed = e.cycle;
            }
        }
        // A round in flight (not yet logged) can demand a rollback to before its
        // start, which may precede the newest checkpoint; it must bound
        // confirmed_cycle or its checkpoint gets pruned.
        if self.phase == NetPhase::MasterWait && self.round_cycle < first_unconfirmed {
            first_unconfirmed = self.round_cycle;
        }
        self.confirmed_cycle = if first_unconfirmed == i64::MAX { self.now() } else { first_unconfirmed };
        // Keep the newest checkpoint at/before confirmed_cycle as the baseline.
        while self.checkpoints.len() >= 2 && self.checkpoints[1].cycle <= self.confirmed_cycle {
            self.checkpoints.pop_front();
        }
        if !self.checkpoints.is_empty() {
            // Retain the log back to the oldest checkpoint's replay-start, not its
            // cycle: a round straddling it re-fires on a rollback there.
            let baseline = self.checkpoints[0].replay_start();
            let mut kept: Vec<RoundEntry> = Vec::new();
            for e in self.round_log.iter() {
                if e.cycle >= baseline {
                    kept.push(*e);
                }
            }
            self.round_log = kept;
            if !self.input_log.is_empty() {
                let mut ins: Vec<InputEvent> = Vec::new();
                for ev in self.input_log.iter() {
                    if ev.cycle >= baseline {
                        ins.push(*ev);
                    }
                }
                self.input_log = ins;
            }
        }
    }
}

impl NetCore {
    /// Restore the newest checkpoint at/before `from_cycle` and re-emulate to
    /// the current clock, re-supplying each logged round's corrected peer word
    /// and replaying host input. The outbox is suppressed throughout.
    fn rollback_and_replay(&mut self, from_cycle: i64) {
        let nc = self;
        let target = nc.now();
        let ci = nc
            .checkpoints
            .iter()
            .rposition(|c| c.cycle <= from_cycle)
            .unwrap_or_else(|| panic!("rollback: no checkpoint at/before cycle {}", from_cycle));
        let cp = nc.checkpoints[ci].clone();
        nc.replay_cycles += target - cp.cycle;
        nc.checkpoints.truncate(ci + 1);
        // the payload is this process's own state_payload: a refusal is a bug
        nc.gba.apply_state_payload(&cp.payload).expect("rollback: checkpoint payload refused");
        nc.offset = cp.cycle - nc.gba.scheduler.cycles as i64;
        nc.restore_snapshot(&cp.snap);
        // Cursor at the first round that re-fires (see replay_start).
        let start_cycle = cp.replay_start();
        nc.replay_cursor = 0;
        while nc.replay_cursor < nc.round_log.len() as isize
            && nc.round_log[nc.replay_cursor as usize].cycle < start_cycle
        {
            nc.replay_cursor += 1;
        }
        nc.replaying = true;
        let mut iput: usize = 0;
        while iput < nc.input_log.len() && nc.input_log[iput].cycle < nc.now() {
            iput += 1; // inputs already baked into the checkpoint
        }
        // the loop runs inside run_net_core; `nc.now()` and the input log
        // are read through the core (net_of), the frame end lends it back.
        nc.run_net_core(|gba| {
            loop {
                let c = gba.scheduler.cycles as i64;
                if !(gba.net_of().offset + c < target) {
                    break;
                }
                loop {
                    let c = gba.scheduler.cycles as i64;
                    let n = gba.net_of();
                    if !(iput < n.input_log.len() && n.input_log[iput].cycle <= n.offset + c) {
                        break;
                    }
                    let ev = n.input_log[iput];
                    gba.handle_input(ev.input, ev.pressed);
                    iput += 1;
                }
                if gba.cpu.halted() {
                    gba.sched_fast_forward();
                } else {
                    gba.tick();
                }
                if gba.ppu.frame > 0 {
                    gba.with_net(|nc| {
                        nc.offset += nc.gba.end_frame() as i64;
                        nc.take_checkpoint(); // regenerate this frame's corrected checkpoint
                    });
                }
            }
        });
        // the keys pressed since the last instruction
        for i in iput..nc.input_log.len() {
            let ev = nc.input_log[i];
            nc.gba.handle_input(ev.input, ev.pressed);
        }
        nc.replaying = false;
    }
}

// ---------------- handshake ----------------

impl NetCore {
    fn reject_hello(&mut self, why: String) {
        self.send_bye(LINK_BYE_MISMATCH);
        self.hello = HelloState::Failed;
        self.hello_error = format!("link refused: {}", why);
    }

    fn handle_hello(&mut self, m: LinkHello) {
        if m.version != LINKPROTO_VERSION {
            self.reject_hello(format!(
                "protocol version mismatch (you have {}, your friend has {})",
                LINKPROTO_VERSION, m.version
            ));
        } else if m.system != LINK_SYSTEM_GBA {
            self.reject_hello(format!("emulated-system mismatch (your friend's system {})", m.system));
        } else if m.unit as isize == self.id {
            self.reject_hello(format!("both sides claim unit {} (one must host, the other join)", self.id));
        } else if m.rom_crc != self.rom_crc && self.strict_crc {
            self.reject_hello(format!(
                "ROM mismatch (your CRC32 {}, your friend's {}); both sides must run the same ROM",
                self.rom_crc, m.rom_crc
            ));
        } else {
            self.crc_mismatch = m.rom_crc != self.rom_crc;
            self.hello = HelloState::Done;
            self.send_clock(false);
        }
    }

    // ---------------- message dispatch ----------------

    /// No REPLY is coming (BYE or link gone): complete an exchange parked at
    /// S+D as a pulled cable (all-1s data), or SIOCNT busy stays set for good.
    fn finish_unanswered(&mut self) {
        if self.reply_wait {
            self.reply_wait = false;
            self.exit_stall();
            self.round_predicted = false;
            self.master_finish();
        }
    }

    fn handle_msg(&mut self, m: LinkMsg) {
        if self.hello == HelloState::Wait {
            match m {
                MsgHello(hello) => self.handle_hello(hello),
                MsgBye(reason) => {
                    self.hello = HelloState::Failed;
                    self.hello_error = format!("your friend's game refused the link (BYE reason {})", reason);
                    self.peer_done = true;
                }
                _ => self.reject_hello(format!("expected HELLO, got {:?}", m.kind())),
            }
            return;
        }
        match m {
            MsgClock(c) => {
                if c.clock > self.peer_clock {
                    self.peer_clock = c.clock;
                }
                self.peer_mode = c.mode;
                self.peer_so = (c.flags & LINK_CLOCK_SO) != 0;
                self.peer_paused = (c.flags & LINK_CLOCK_PAUSED) != 0;
            }
            MsgTransfer(t) => {
                if t.clock > self.peer_clock {
                    self.peer_clock = t.clock;
                }
                self.handle_remote_transfer(t);
            }
            MsgReply(r) => {
                if r.clock > self.peer_clock {
                    self.peer_clock = r.clock;
                }
                let listening = (r.flags & LINK_REPLY_LISTENING) != 0;
                if self.speculative {
                    let idx = self.replay_round(r.cycle);
                    let our_word = if idx >= 0 { self.round_log[idx as usize].out_word } else { self.round_out };
                    self.note_reply(r.mode, r.data, listening, our_word);
                    if idx >= 0 && !self.round_log[idx as usize].confirmed {
                        let i = idx as usize;
                        if !self.round_log[i].predicted {
                            self.round_log[i].confirmed = true; // was latched from a real reply
                        } else if self.round_log[i].peer_data == r.data && self.round_log[i].listening == listening {
                            self.round_log[i].confirmed = true;
                            self.pred_hits += 1;
                        } else {
                            // Misprediction: correct the log and re-emulate from there.
                            self.pred_misses += 1;
                            self.rollbacks += 1;
                            self.round_log[i].peer_data = r.data;
                            self.round_log[i].listening = listening;
                            self.round_log[i].predicted = false;
                            self.round_log[i].confirmed = true;
                            self.rollback_and_replay(r.cycle);
                        }
                        self.advance_confirmed();
                        return;
                    }
                    // idx < 0: reply for the still-in-flight round (beat S+D); fall through.
                }
                if self.phase == NetPhase::MasterWait && r.cycle == self.round_cycle {
                    self.round_in = r.data;
                    self.round_listening = listening;
                    self.got_reply = true;
                    if self.reply_wait {
                        // Parked at S+D for exactly this reply: complete at the parked cycle.
                        self.reply_wait = false;
                        self.exit_stall();
                        self.round_predicted = false;
                        self.master_finish();
                        if self.speculative {
                            self.advance_confirmed();
                        }
                    }
                }
                // else: stale reply for an abandoned round; drop it
            }
            MsgBye(_) => {
                self.peer_done = true;
                self.peer_clock = i64::MAX >> 2; // never lead-stall on a finished peer
                self.finish_unanswered();
            }
            MsgHello(_) => {} // post-handshake HELLO: ignore
        }
    }

    /// Ingest transport bytes (any chunking) and dispatch every complete
    /// message. `Err` on a corrupt stream.
    pub fn feed_net_core(&mut self, data: &[u8]) -> Result<(), LinkProtoError> {
        self.dec.feed(data);
        while let Some(m) = self.dec.next_msg()? {
            self.handle_msg(m);
        }
        Ok(())
    }
}

// ---------------- driver methods ----------------

impl Gba {
    pub fn remote_sio_driver_siocnt_status(&mut self, mode: SioMode) -> u16 {
        match mode {
            SioMode::Multi => {
                // GBATEK: SI = 0 parent / 1 child, SD = 1 when every unit is ready. The
                // peer's readiness comes from its CLOCK beacons.
                // reads only the NetCore's own fields, so it does not lend the core.
                let nc = self.net_of();
                let mut v = ((nc.id & 3) as u16) << 4;
                if nc.id != 0 {
                    v |= 0x0004u16;
                }
                if nc.peer_in_multi() {
                    v |= 0x0008u16;
                }
                v
            }
            SioMode::Normal8 | SioMode::Normal32 => {
                // SI = the peer's last reported SO while it is in a normal mode; else high.
                let nc = self.net_of();
                if nc.peer_in_normal() { if nc.peer_so { 0x0004u16 } else { 0x0000u16 } } else { 0x0004u16 }
            }
            SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => self.sio_driver_siocnt_status(mode),
        }
    }

    pub fn remote_sio_driver_start(&mut self, mode: SioMode) {
        self.with_net(|nc| match mode {
            SioMode::Normal8 | SioMode::Normal32 => {
                if bit(nc.gba.serial.siocnt, 0) {
                    // internal clock: we are the master
                    if nc.phase == NetPhase::Idle {
                        nc.master_start(if mode == SioMode::Normal32 { WIRE_NORMAL32 } else { WIRE_NORMAL8 });
                    }
                }
            }
            SioMode::Multi => {
                if nc.id == 0 {
                    if nc.phase == NetPhase::Idle {
                        // hardware can't restart a round in flight
                        nc.master_start(WIRE_MULTI);
                    }
                } else {
                    // Children can't initiate; their start bit is a read-only busy flag.
                    nc.gba.serial.siocnt &= !0x0080u16;
                }
            }
            SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => {}
        })
    }

    pub fn remote_sio_driver_complete(&mut self, mode: SioMode) {
        let _ = mode;
        self.with_net(|nc| match nc.phase {
            NetPhase::MasterWait => nc.master_complete(),
            NetPhase::SlaveSample => nc.slave_sample(),
            NetPhase::SlaveFinish => nc.slave_finish(),
            NetPhase::Idle => nc.gba.finish_sio_transfer(), // stray event (mode switched away)
        })
    }

    pub fn remote_sio_driver_detached(&mut self) {
        // Unplugged (teardown swaps in the no-cable driver): an exchange waiting
        // on the peer ends as a pulled cable, as on a BYE.
        self.with_net(|nc| nc.finish_unanswered())
    }

    pub fn remote_sio_driver_mode_changed(&mut self, old_mode: SioMode, new_mode: SioMode) {
        let _ = (old_mode, new_mode);
        // The peer's SD/SI status bits depend on our mode; tell it right away.
        self.with_net(|nc| nc.send_clock(false))
    }
}

// ---------------- the advance loop ----------------

impl NetCore {
    /// Advance the local core by up to one slice, never blocking: NetAdvance::Frame at a
    /// frame boundary, NetAdvance::Progress mid-frame, NetAdvance::Stalled with the clock parked on
    /// the peer (feed() unblocks it), NetAdvance::Hello before the handshake is done.
    /// A stall inside a frame resumes that frame on a later call.
    pub fn try_advance(&mut self) -> NetAdvance {
        match self.hello {
            HelloState::Wait => return NetAdvance::Hello,
            HelloState::Failed => return NetAdvance::Hello,
            HelloState::Done => {}
        }
        if self.reply_wait {
            return NetAdvance::Stalled; // parked at S+D inside an exchange; feed() resolves it
        }
        if !self.in_frame {
            self.gba.frame_start_cycles = self.gba.scheduler.cycles;
            self.in_frame = true;
        }
        // A responder mid-exchange owes the REPLY the initiator is parked on; a
        // lead/window stall here deadlocks both sides (cross-game multi trades).
        // So drain an in-flight exchange to its completion instead of stalling:
        // sampling already happened at the anchor, and the round bounds the drain.
        let inflight = self.phase == NetPhase::SlaveSample || self.phase == NetPhase::SlaveFinish;
        let mut draining = false;
        if !self.peer_done && self.now() > self.peer_clock + self.effective_lead() {
            if !inflight {
                if !self.lead_wait {
                    self.lead_wait = true;
                    self.enter_stall();
                    self.send_clock(true);
                }
                return NetAdvance::Stalled;
            }
            draining = true; // bypass the stall to close the in-flight exchange
        } else if self.lead_wait {
            self.lead_wait = false;
            self.exit_stall();
        }
        // Speculation back-pressure: park when the window fills until REPLYs
        // advance confirmed_cycle.
        if self.speculative && !self.peer_done && self.now() - self.confirmed_cycle > self.window_cycles {
            if !inflight {
                if !self.window_wait {
                    self.window_wait = true;
                    self.enter_stall();
                    self.send_clock(true);
                }
                return NetAdvance::Stalled;
            }
            draining = true;
        } else if self.window_wait {
            self.window_wait = false;
            self.exit_stall();
        }
        if self.now() - self.last_clock_sent >= CLOCK_INTERVAL {
            self.send_clock(false);
        }
        let target = self.gba.scheduler.cycles + NETLINK_SLICE as CycleCount;
        // the loop runs inside run_net_core; the NetCore is read through
        // the core (net_of).
        let early = self.run_net_core(|gba| {
            while gba.scheduler.cycles < target && gba.ppu.frame == 0 {
                if gba.cpu.halted() {
                    gba.sched_fast_forward();
                } else {
                    gba.tick();
                }
                if gba.net_of().reply_wait {
                    return Some(NetAdvance::Stalled); // EventType::Serial parked the clock mid-slice
                }
                if draining && gba.net_of().phase == NetPhase::Idle {
                    // Drained; hand back so the next call re-evaluates the stall.
                    return Some(NetAdvance::Progress);
                }
            }
            None
        });
        if let Some(r) = early {
            return r;
        }
        if self.gba.ppu.frame > 0 {
            self.send_clock(false);
            self.offset += self.gba.end_frame() as i64;
            self.in_frame = false;
            if self.speculative {
                self.take_checkpoint();
                self.advance_confirmed();
            }
            return NetAdvance::Frame;
        }
        NetAdvance::Progress
    }

    // ---------------- construction ----------------

    /// Reset the link-clock origin to the core's current cycle (attaching to a
    /// running core). Only valid before the first CLOCK is sent.
    pub fn rebaseline(&mut self) {
        self.offset = -(self.gba.scheduler.cycles as i64);
    }

    /// One-line state dump for frontends' diagnostics.
    pub fn debug_state(&self) -> String {
        // Each value's name with its prefix.
        let hello = match self.hello {
            HelloState::Wait => "hsWait",
            HelloState::Done => "hsDone",
            HelloState::Failed => "hsFailed",
        };
        let phase = match self.phase {
            NetPhase::Idle => "npIdle",
            NetPhase::MasterWait => "npMasterWait",
            NetPhase::SlaveSample => "npSlaveSample",
            NetPhase::SlaveFinish => "npSlaveFinish",
        };
        let mut result = format!(
            "hello={} phase={} now={} peer_clock={} reply_wait={} lead_wait={} got_reply={} round_cycle={} pending={} stalls={} peer_mode={} peer_done={}",
            hello,
            phase,
            self.now(),
            self.peer_clock,
            self.reply_wait,
            self.lead_wait,
            self.got_reply,
            self.round_cycle,
            self.pending_transfers.len(),
            self.stall_count,
            self.peer_mode,
            self.peer_done
        );
        if self.speculative {
            result.push_str(&format!(
                " spec[hits={} misses={} rollbacks={} ckpts={} log={} window_wait={} confirmed={} replay_cyc={}]",
                self.pred_hits,
                self.pred_misses,
                self.rollbacks,
                self.checkpoints.len(),
                self.round_log.len(),
                self.window_wait,
                self.confirmed_cycle,
                self.replay_cycles
            ));
        }
        result
    }

    // ---- speculation test/telemetry hooks ----

    /// No speculated round is still awaiting its REPLY; tests drain to this.
    pub fn all_confirmed(&self) -> bool {
        for e in self.round_log.iter() {
            if !e.confirmed {
                return false;
            }
        }
        true
    }

    pub fn pred_stats(&self) -> (isize, isize, isize) {
        (self.pred_hits, self.pred_misses, self.rollbacks)
    }

    pub fn replay_cost(&self) -> i64 {
        self.replay_cycles
    }

    /// Nonzero means speculation could not stay bit-identical (corrected data
    /// changed control flow). Should be 0 on a healthy predictor.
    pub fn replay_overruns(&self) -> isize {
        self.replay_overrun
    }

    /// Bench hook: A/B the echo-aware predictor against plain "same as last".
    pub fn set_echo_predict(&mut self, on: bool) {
        self.echo_predict = on;
    }

    /// Test hook: mispredict the next `n` rounds to exercise rollback recovery.
    pub fn force_mispredict(&mut self, n: isize) {
        self.force_wrong = n;
    }

    /// Apply a host keypress and record it so a rollback replays it at the
    /// same cycle. The wasm bridge routes input here; netlink does not.
    pub fn note_input(&mut self, input: Input, pressed: bool) {
        self.gba.handle_input(input, pressed);
        if self.speculative && !self.replaying {
            let cycle = self.now();
            self.input_log.push(InputEvent { cycle, input, pressed });
        }
    }
}

/// Wire a post-init core to the protocol and queue our HELLO. id 0 =
/// host = multi-mode unit 0. `lead` is the idle bounded-lead window (above
/// the transport's byte-exchange cadence; the sides need not agree);
/// `lead_active` the tighter one while a link SIO mode is active.
/// `speculative`: the master predicts REPLYs and rolls back to a frame
/// checkpoint on a misprediction. `attach = false` leaves the core on its
/// own driver until the transport plugs in a RemoteSioDriver.
/// (Defaults: strict_crc = true, lead = lead_active = NETLINK_LEAD,
/// speculative = false, attach = true.)
#[allow(clippy::too_many_arguments)] // the session options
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
    result.send_msg(encode_hello(LINK_SYSTEM_GBA, id as u8, rom_crc));
    result.gba.cpu.wl_cross_events = false; // the slice loop steps one event at most
    if attach {
        result.gba.set_sio_driver(SioDriver { kind: SioDriverKind::Remote });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A core on swihalt.gba (its keypad interrupt is on A), its link up and
    /// nothing on the cable.
    fn speculating() -> NetCore {
        let rom = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/roms/swihalt.gba");
        let mut gba = new_gba("", rom, false, true, false).expect("new_gba");
        gba.post_init().expect("post_init");
        gba.apu.owns_audio = false; // no sound queue to pace by
        let mut nc = new_net_core(gba, 0, 0, true, NETLINK_LEAD, NETLINK_LEAD, true, true);
        nc.hello = HelloState::Done;
        nc.peer_done = true; // nobody to wait for
        nc
    }

    /// 200 frames with keys changing at every frame's start; every `back`
    /// frames (0 = never) the last 5 are rolled back and replayed.
    fn run(back: usize) -> Vec<u8> {
        let mut nc = speculating();
        let mut starts = Vec::new();
        for f in 0..200usize {
            starts.push(nc.now());
            nc.note_input(Input::A, f % 3 == 1);
            nc.note_input(Input::B, f % 2 == 0);
            if back > 0 && f >= 8 && f % back == 0 {
                nc.rollback_and_replay(starts[f - 5]);
            }
            while nc.try_advance() != NetAdvance::Frame {}
            // a round five frames back stays unconfirmed
            nc.round_log = vec![RoundEntry { cycle: starts[f.saturating_sub(6)], ..Default::default() }];
        }
        nc.gba.state_payload()
    }

    #[test]
    fn a_replay_meets_the_checkpoints_keys() {
        let want = run(0);
        assert!(run(7) == want, "a replay raised other keypad interrupts than the straight run");
    }
}
