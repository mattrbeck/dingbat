//! Online link play, as the web (web/netplay.js) and iOS (NetLink.swift) do
//! it, so a desktop links with a browser or an iPhone: both players type the
//! same code, the signaling server pairs them, and a WebRTC data channel
//! carries the game. Input rollback: each side runs both players' cores and
//! only per-frame buttons cross (gba/rollback.rs, gb/rollback.rs). No SDL,
//! ImGui or GL, so desktop_online_link_test links two of these over a local
//! signaling server. The wire protocol is web/netplay.js's (the comment above
//! its RB_* kinds).
//!
//! - The app's side is the trait `OnlineHost` (the app, the online test's
//!   sides and online_peer implement it); every function that calls a hook,
//!   or leads to one, takes `h: &mut dyn OnlineHost` and reaches the link as
//!   `h.ol()`. The rest take the link.
//! - Peer, socket and timer callbacks are enum values naming the callback
//!   and holding what it captured (`Rc`s of the session, the RB, the
//!   socket); the peer or socket a callback belongs to is handed to it, not
//!   captured.
//! - `Peer`, `Sig`, `Session`, `RB`, `Resync` and `Timer` are shared refs
//!   (`Rc<RefCell<_>>`), compared by identity.
//! - The network's objects are in one table for every link in the process,
//!   but an event goes to the link that owns its object: one
//!   serviced while another link's event is drained is held for that link's
//!   own `service` (pump_network). With one link (the app, online_peer)
//!   nothing is ever held.

use crate::rtc::*;
use dingbat_core::common::linkproto::crc32;
use dingbat_core::common::linksync::{BUILD_TIME, BiosIdentity, CORE_ID, bios_force_hle};
use dingbat_core::common::rom_exts::GB_ROM_EXTS;
use dingbat_core::common::serialize::{fnv1a, pack_state};
use dingbat_core::gb;
use dingbat_core::gb::{Gb, GbRollbackSession};
use dingbat_core::gba;
use dingbat_core::gba::{Gba, RollbackSession};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub use crate::rtc::net_init;

pub const SIGNAL_URL: &str = "wss://signal.dingbat.gg/signal";
const ICE_SERVERS: [&str; 1] = ["stun:stun.l.google.com:19302"];
// web NET_* / NetLink.swift timings, ms
const DIAL_TIMEOUT: isize = 4000;
const RENDEZVOUS_TIMEOUT: isize = 2000;
const REDIAL_DELAYS: [isize; 3] = [1000, 2000, 4000];
const RTC_DEADLINE: isize = 20000;
const PING_INTERVAL: isize = 20000;
pub const RESUME_GIVE_UP: isize = 180_000;
const RESUME_PAIR_DEADLINE: isize = 20000;
const RESUME_ANSWER_DEADLINE: isize = 10000;
const REWAIT_INTERVAL: isize = 25000;
const DISCONNECTED_GRACE: isize = 10000;
pub const AWAY_CARD_DELAY: isize = 1000;
const AWAY_TOAST_AFTER: i64 = 5000;
const LIVE_MAX_AGE: f64 = 600.0; // s: the server keeps a goodbye this long
const SENT_LOG_MAX: isize = 128; // the friend's gap is at most ~2x the prediction window
const HELLO_LEN: usize = 21; // with the whole-ROM identity
const HELLO_BUILD_LEN: usize = 34; // ... and the core id, build time, capabilities
const HELLO_BIOS_LEN: usize = 39; // ... and the GBA BIOS (linksync.bios_identity)
const RESYNC_MARGIN: isize = 60; // frames ahead a re-sync proposes to stop
const RESYNC_WARN: usize = 3; // re-syncs within RESYNC_WARN_MS before saying why
const RESYNC_WARN_MS: i64 = 10 * 60 * 1000;
const SYNC_KEEP: usize = 8; // fingerprints held per side waiting for the friend's
const CHUNK: usize = 16384;
const HIGH_WATER: isize = 4 * 1024 * 1024;
const ROM_MAX: isize = 48 * 1024 * 1024;
const STATE_MAX: isize = 8 * 1024 * 1024; // a GBA or GB state is under 0.5 MB
const LOOKUP_BUDGET_MS: i64 = 1500;
const PREDICTION_WINDOW: isize = 12;
const SETUP_SILENCE_MS: i64 = 30000; // a friend mid-setup says something well within this
const SETUP_CHECK_MS: isize = 5000;
/// the web's and iOS's code box hold this many
pub const CODE_MAX: isize = 12;
// Frames between sync fingerprints (the rollback sessions' sync_every).
const SYNC_EVERY: isize = 120;

const K_HELLO: u8 = 0;
const K_INPUT: u8 = 1;
const K_STATE_BEGIN: u8 = 2;
const K_STATE_CHUNK: u8 = 3;
const K_ROM_BEGIN: u8 = 4;
const K_ROM_CHUNK: u8 = 5;
const K_READY: u8 = 6;
const K_SPEED: u8 = 7;
const K_PAUSE: u8 = 8;
const K_HAVE_ROM: u8 = 9;
const K_NEED_ROM: u8 = 10;
const K_AWAY: u8 = 11;
const K_RESUME_INFO: u8 = 12;
const K_RESUME: u8 = 13;
const K_BYE: u8 = 14;
const K_PING: u8 = 15;
const K_SYNC: u8 = 16;
const K_RESYNC: u8 = 17;
const K_RESYNC_BEGIN: u8 = 18;
const K_RESYNC_CHUNK: u8 = 19;
const K_RESYNC_READY: u8 = 20;

type TimerRef = Rc<RefCell<Timer>>;
type PeerRef = Rc<RefCell<Peer>>;
type SigRef = Rc<RefCell<Sig>>;
type SessionRef = Rc<RefCell<Session>>;
type RbRef = Rc<RefCell<RB>>;
type ResyncRef = Rc<RefCell<Resync>>;

struct Timer {
    due: i64,
    fn_: Option<TimerFn>,
    dead: bool,
}

/// The timer callbacks, each with what it captured.
#[derive(Clone)]
enum TimerFn {
    /// arm(): `if ol.session == s: fn()`
    Arm {
        s: SessionRef,
        f: ArmFn,
    },
    WatchSetup {
        s: SessionRef,
    },
    Ping {
        s: SessionRef,
    },
    AwayCard,
    RsDial {
        rb: RbRef,
        s: SessionRef,
    },
    GiveUp {
        rb: RbRef,
        s: SessionRef,
    },
    DiscGrace {
        s: SessionRef,
        peer: PeerRef,
    },
    ResumeAnswer {
        rb: RbRef,
        s: SessionRef,
        peer: PeerRef,
    },
    PairDeadline {
        rb: RbRef,
        s: SessionRef,
        peer: PeerRef,
    },
    Rewait {
        rb: RbRef,
        s: SessionRef,
        ws: SigRef,
    },
}

/// The `fn` arm() is given.
#[derive(Clone)]
enum ArmFn {
    Redial,
    Fail(&'static str),
    RtcGaveUp(String),
}

pub struct Peer {
    pc: isize,
    dc: isize,
    offerer: bool,
    closed: bool,
    owner: u64, // the link whose events these are
    on_desc: Option<PeerSend>,
    on_cand: Option<PeerSend>,
    on_state: Option<PeerState>,
    on_open: Option<PeerOpen>,
    on_closed: Option<PeerClosed>,
    on_message: Option<PeerMessage>,
    on_low: Option<PeerLow>,
}

/// on_desc / on_cand: to the session's socket (start_rtc) or to the
/// redial's (rs_start_rtc).
#[derive(Clone)]
enum PeerSend {
    SessionWs { s: SessionRef },
    Sig { ws: SigRef },
}
#[derive(Clone)]
enum PeerState {
    Wire { s: SessionRef },
    Adopted { s: SessionRef },
    Resume { rb: RbRef, s: SessionRef },
}
#[derive(Clone)]
enum PeerOpen {
    Wire { s: SessionRef },
    Resume { rb: RbRef, s: SessionRef },
}
#[derive(Clone)]
enum PeerClosed {
    Wire { s: SessionRef },
    Adopted { s: SessionRef },
}
#[derive(Clone)]
enum PeerMessage {
    Wire { s: SessionRef },
    Resume { rb: RbRef, s: SessionRef },
}
/// wire()'s and rs_adopt()'s (the same body)
#[derive(Clone)]
enum PeerLow {
    Wire { s: SessionRef },
}

pub struct Sig {
    id: isize,
    done: bool,
    owner: u64, // as Peer.owner
    on_open: Option<SigCb>,
    on_close: Option<SigCb>,
    on_message: Option<SigCb>,
}

/// dial()'s callbacks or rs_dial()'s.
#[derive(Clone)]
enum SigCb {
    Dial { s: SessionRef },
    Resume { rb: RbRef, s: SessionRef },
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct RomIdentity {
    pub len: u32,
    pub crc: u32,
    pub fnv: u32,
}

/// Pause and 2x are one value both sides share and either can change, so
/// two presses can cross. Each is numbered one past the highest this side
/// has seen; both keep the highest, the host's on a tie (web rbPress;
/// formal/WebState/LinkResume.lean `presses_agree`).
#[derive(Clone, Copy, Default)]
struct Press {
    on: bool,
    n: u32,
    host: bool,
}

#[derive(Default)]
struct Resync {
    gen_: u8,
    mine_t: isize,
    target: isize, // target: the later proposal, -1 until the friend's
    mine: Vec<u8>,
    in_buf: Vec<u8>,
    in_len: isize,
    has_in: bool,
    sent: bool,
    applied: bool,
    friend_ready: bool,
    t0: i64,
}

/// A u32 -> u64 map in insertion order; an update keeps the key's place.
#[derive(Default)]
struct OrderedTable {
    v: Vec<(u32, u64)>,
}

impl OrderedTable {
    fn contains(&self, k: u32) -> bool {
        self.v.iter().any(|e| e.0 == k)
    }
    fn get(&self, k: u32) -> u64 {
        // A missing key panics
        self.v.iter().find(|e| e.0 == k).expect("key not found").1
    }
    fn set(&mut self, k: u32, val: u64) {
        match self.v.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 = val,
            None => self.v.push((k, val)),
        }
    }
    fn del(&mut self, k: u32) {
        if let Some(i) = self.v.iter().position(|e| e.0 == k) {
            self.v.remove(i);
        }
    }
    fn len(&self) -> usize {
        self.v.len()
    }
    fn clear(&mut self) {
        self.v.clear();
    }
}

#[derive(Default)]
struct RB {
    local_player: isize,
    epoch: u32,
    ext: String,
    game_path: String,
    rom_bytes: Vec<u8>,
    rom_hash: u32,
    rom_id: RomIdentity,
    remote_rom_id: RomIdentity,
    has_remote_rom_id: bool,
    local_state: Vec<u8>,
    state_sent: bool, // ours goes once the friend's game is ours too, or after the yes
    state_buf: Vec<u8>,
    remote_state: Vec<u8>,
    has_remote_state: bool,
    state_len: isize,
    remote_hello: bool,
    need_rom: bool,
    // The friend's game is not ours: asked once; until the player agrees
    // nothing of theirs boots and nothing of ours (game or state) is sent.
    // `rom_wanted`: the friend asked for ours meanwhile.
    mismatch_asked: bool,
    mismatch_ok: bool,
    rom_wanted: bool,
    local_ready: bool,
    remote_ready: bool,
    inited: bool,
    remote_rom_hash: u32,
    remote_rom_len: isize,
    rom_buf: Vec<u8>,
    remote_rom: Vec<u8>,
    has_remote_rom: bool,
    rom_sent: isize,
    rom_send_started: bool,
    // Resume
    resume_sid: u32,
    resume_code: String,
    resume_ok: bool,
    bye_in: bool,
    note_left: bool,
    last_rx: i32,
    last_msg_at: i64,
    // SENT_LOG_MAX long each (rb_connect)
    sent_frames: Vec<i32>,
    sent_bits: Vec<u16>,
    sent_count: isize,
    reconnecting: bool,
    reconnect_at: i64,
    rs_ws: Option<SigRef>,
    rs_peer: Option<PeerRef>,
    rs_open: bool,
    rs_sdp_in: bool,
    rs_early: Vec<Vec<u8>>,
    rs_flags: u8,
    pause_reg: Press,
    speed_reg: Press,
    rs_attempt: isize,
    rs_timer: Option<TimerRef>,
    rs_rewait: Option<TimerRef>,
    disc_timer: Option<TimerRef>,
    give_up: Option<TimerRef>,
    // Sync checks
    peer_sync: bool, // the friend's hello says it checks
    peer_core: u64,
    peer_built: u32,
    own_bios: BiosIdentity,
    peer_bios: BiosIdentity,
    has_peer_bios: bool,
    peer_title: String, // the friend's cartridge title, from its HELLO (clean_title)
    sync_mine: OrderedTable,
    sync_theirs: OrderedTable,
    sync_checks: isize,
    sync_mismatches: isize,
    resyncs: isize,
    resync: Option<ResyncRef>,
    resync_gen: u8,
    resync_ms: Vec<isize>,
    resync_at: Vec<i64>,
    resync_warned: bool,
}

#[derive(Default)]
struct Session {
    code: String,
    ws: Option<SigRef>,
    peer: Option<PeerRef>,
    is_host: isize, // -1 unknown, 0 guest, 1 host
    rtc_connected: bool,
    sdp_in: bool,
    rewaited: bool,
    started: bool,
    strikes: isize,
    redials: isize,
    timer: Option<TimerRef>,
    ping: Option<TimerRef>,
    setup: Option<TimerRef>,
    rb: Option<RbRef>,
}

/// What the app provides.
/// `capture` freezes the solo game and returns its ROM file and a full
/// state (empty on failure); `make_gba`/`make_gb` build a core for a ROM
/// file as the app builds its solo one.
pub trait OnlineHost {
    fn ol(&mut self) -> &mut OnlineLink;
    fn now_ms(&mut self) -> i64;
    /// Whether the host logs
    fn has_log(&self) -> bool {
        false
    }
    fn log(&mut self, _s: &str) {}
    fn capture(&mut self) -> (String, Vec<u8>);
    /// `Err(msg)`: the build failed with a message; `Ok(None)`: no core.
    fn make_gba(&mut self, rom: &str) -> Result<Option<Box<Gba>>, String>;
    /// The cartridge clock stopped at `rtc_epoch` (Gb::freeze_rtc).
    fn make_gb(&mut self, rom: &str, rtc_epoch: i64) -> Result<Option<Box<Gb>>, String>;
    /// the cores run: present the local one
    fn started(&mut self);
    /// the session is over: take back the solo core
    fn ended(&mut self);
    /// Whether the host has a `resynced` hook
    fn has_resynced(&self) -> bool {
        false
    }
    /// a re-sync built new cores: present the local one
    fn resynced(&mut self) {}
    /// Whether the host has a `bios` hook
    fn has_bios(&self) -> bool {
        false
    }
    /// linksync.bios_identity of the app's GBA BIOS
    fn bios(&mut self) -> BiosIdentity {
        BiosIdentity::default()
    }
    fn remote_pause(&mut self, on: bool);
    fn remote_speed(&mut self, on: bool);
    fn paused(&mut self) -> bool;
    fn double(&mut self) -> bool;
    fn away(&mut self) -> bool;
}

pub struct OnlineLink {
    pub signal_url: String,
    pub cache_dir: String, // where the friend's ROM goes
    pub live_path: String, // the relaunch goodbye's record
    pub status: String,
    pub status_error: bool,
    pub connecting: bool,
    pub linked: bool,
    pub toasts: Vec<String>,
    pub peer_away_at: i64, // -1: here
    pub peer_away_shown: bool,
    /// The different-game question on screen: the friend's cartridge title.
    pub mismatch_question: Option<String>,
    pub reconnecting_since: i64, // -1: not reconnecting
    pub reconnect_away: bool,
    page_id: String,
    session: Option<SessionRef>,
    timers: Vec<TimerRef>,
    away_card: Option<TimerRef>,
    // The rollback session, once built
    pub rb_gba: Option<RollbackSession>,
    pub rb_gb: Option<GbRollbackSession>,
    pub rb_local: isize,
    rb_paths: [String; 2],
    // Replay muting is the sessions' `mute_replays` (see mute_replays below).
    pub resume_give_up: isize,
    pub session_bios_hle: bool, // make_gba: build on HLE without an image (the friend's BIOS differs)
    link_id: u64,               // which events are this link's (pump_network)
}

// The network's objects by id, for every link in the process: the event
// queue (rtc_shim.c) is one for all.
thread_local! {
    static peers_pc: RefCell<HashMap<isize, PeerRef>> = RefCell::new(HashMap::new());
    static peers_dc: RefCell<HashMap<isize, PeerRef>> = RefCell::new(HashMap::new());
    static sigs: RefCell<HashMap<isize, SigRef>> = RefCell::new(HashMap::new());
    // events drained by one link's service that are another's
    static held_events: RefCell<Vec<(u64, NetEvent)>> = const { RefCell::new(Vec::new()) };
    static next_link_id: Cell<u64> = const { Cell::new(1) };
    // rand's state, a xorshift (seeded by randomize)
    static rng_state: Cell<u64> = const { Cell::new(0x9E3779B97F4A7C15) };
}

fn randomize() {
    let t =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    rng_state.set(t | 1);
}

/// 0..=max.
fn rand(max: isize) -> isize {
    let mut x = rng_state.get();
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    rng_state.set(x);
    (x % (max as u64 + 1)) as isize
}

fn epoch_time() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn now(h: &mut dyn OnlineHost) -> i64 {
    h.now_ms()
}

fn log(h: &mut dyn OnlineHost, s: &str) {
    if h.has_log() {
        h.log(&format!("netlink: {}", s));
    }
}

fn random_hex(n: isize) -> String {
    let mut b = vec![0u8; n as usize];
    if getrandom::fill(&mut b).is_err() {
        for i in 0..n as usize {
            b[i] = rand(255) as u8;
        }
    }
    let mut result = String::new();
    for x in b {
        result.push_str(&format!("{:02x}", x));
    }
    result
}

pub fn new_online_link(cache_dir: &str, live_path: &str, signal_url: &str) -> OnlineLink {
    randomize();
    let link_id = next_link_id.get();
    next_link_id.set(link_id + 1);
    OnlineLink {
        signal_url: signal_url.to_string(),
        cache_dir: cache_dir.to_string(),
        live_path: live_path.to_string(),
        status: String::new(),
        status_error: false,
        connecting: false,
        linked: false,
        toasts: Vec::new(),
        peer_away_at: -1,
        peer_away_shown: false,
        mismatch_question: None,
        reconnecting_since: -1,
        reconnect_away: false,
        page_id: random_hex(16),
        session: None,
        timers: Vec::new(),
        away_card: None,
        rb_gba: None,
        rb_gb: None,
        rb_local: 0,
        rb_paths: [String::new(), String::new()],
        resume_give_up: RESUME_GIVE_UP,
        session_bios_hle: false,
        link_id,
    }
}

// ───────────────────────── identity helpers (PORT) ─────────────────────────

fn opt_is<T>(a: &Option<Rc<T>>, b: &Rc<T>) -> bool {
    match a {
        Some(a) => Rc::ptr_eq(a, b),
        None => false,
    }
}

fn opt_eq<T>(a: &Option<Rc<T>>, b: &Option<Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// `ol.session == s`
fn is_session(ol: &OnlineLink, s: &SessionRef) -> bool {
    opt_is(&ol.session, s)
}

/// `s.rb`, read through the ref each time
fn rb_of(s: &SessionRef) -> Option<RbRef> {
    s.borrow().rb.clone()
}

// JSON field access: a string with a default, or the value.
fn get_str(m: Option<&Value>, key: &str, default: &str) -> String {
    match m.and_then(|v| v.get(key)).and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => default.to_string(),
    }
}

fn get_node<'a>(m: &'a Value, key: &str) -> Option<&'a Value> {
    m.get(key)
}

// ───────────────────────── timers ─────────────────────────

fn schedule(h: &mut dyn OnlineHost, ms: isize, f: TimerFn) -> TimerRef {
    let result = Rc::new(RefCell::new(Timer { due: now(h) + ms as i64, fn_: Some(f), dead: false }));
    h.ol().timers.push(result.clone());
    result
}

fn cancel(t: &Option<TimerRef>) {
    if let Some(t) = t {
        let mut t = t.borrow_mut();
        t.dead = true;
        t.fn_ = None; // its closure may hold what holds the timer
    }
}

fn run_timers(h: &mut dyn OnlineHost) {
    let t = now(h);
    let mut due: Vec<TimerRef> = Vec::new();
    let mut keep: Vec<TimerRef> = Vec::new();
    for x in h.ol().timers.iter() {
        if x.borrow().dead {
            continue;
        }
        if x.borrow().due <= t {
            due.push(x.clone());
        } else {
            keep.push(x.clone());
        }
    }
    h.ol().timers = keep;
    for x in due {
        if !x.borrow().dead {
            x.borrow_mut().dead = true;
            let f = x.borrow_mut().fn_.take();
            if let Some(f) = f {
                run_timer(h, f);
            }
        }
    }
}

/// The bodies of the timer callbacks.
fn run_timer(h: &mut dyn OnlineHost, f: TimerFn) {
    match f {
        TimerFn::Arm { s, f } => {
            if is_session(h.ol(), &s) {
                match f {
                    ArmFn::Redial => {
                        let (no_peer, started) = {
                            let sb = s.borrow();
                            (sb.peer.is_none(), sb.started)
                        };
                        if is_session(h.ol(), &s) && no_peer && !started {
                            dial(h, &s);
                        }
                    }
                    ArmFn::Fail(m) => fail(h, m),
                    ArmFn::RtcGaveUp(why) => rtc_gave_up(h, &s, &why),
                }
            }
        }
        TimerFn::WatchSetup { s } => {
            let rb = rb_of(&s);
            if !is_session(h.ol(), &s) || s.borrow().started || rb.is_none() {
                return;
            }
            let last = rb.unwrap().borrow().last_msg_at;
            if now(h) - last > SETUP_SILENCE_MS {
                fail(h, "Your friend stopped answering - try again");
            } else {
                watch_setup(h, &s);
            }
        }
        TimerFn::Ping { s } => {
            if !is_session(h.ol(), &s) {
                return;
            }
            let rb = rb_of(&s);
            if rb.is_some() && !rb.unwrap().borrow().reconnecting {
                send(&s, &msg(K_PING, b""));
            }
            schedule_ping(h, &s);
        }
        TimerFn::AwayCard => h.ol().peer_away_shown = true,
        TimerFn::RsDial { rb, s } => rs_dial(h, &rb, &s),
        TimerFn::GiveUp { rb, s } => {
            if is_session(h.ol(), &s) && rb.borrow().reconnecting {
                log(h, "no reconnect in time - giving up");
                peer_gone(h, "Couldn't reconnect");
            }
        }
        TimerFn::DiscGrace { s, peer } => {
            if is_session(h.ol(), &s) && opt_is(&s.borrow().peer, &peer) {
                dropped(
                    h,
                    &format!("disconnected for {} s", DISCONNECTED_GRACE / 1000),
                    "Lost the connection to your friend",
                );
            }
        }
        TimerFn::ResumeAnswer { rb, s, peer } => {
            if opt_is(&s.borrow().peer, &peer) && rb.borrow().reconnecting {
                rs_again(h, &rb, &s, "no RESUME from the friend", false);
            }
        }
        TimerFn::PairDeadline { rb, s, peer } => {
            let (is_rs, open) = {
                let r = rb.borrow();
                (opt_is(&r.rs_peer, &peer), r.rs_open)
            };
            if is_rs && !open {
                rs_again(h, &rb, &s, "no channel after pairing", false);
            }
        }
        TimerFn::Rewait { rb, s, ws } => {
            let (same_ws, no_peer) = {
                let r = rb.borrow();
                (opt_is(&r.rs_ws, &ws), r.rs_peer.is_none())
            };
            if same_ws && no_peer {
                rs_again(h, &rb, &s, "still waiting - rendezvous again", true);
            }
        }
    }
}

// ───────────────────── network objects ─────────────────────

fn new_peer(ol: &mut OnlineLink, offerer: bool) -> Option<PeerRef> {
    let pc = pc_create(&ICE_SERVERS);
    if pc < 0 {
        return None;
    }
    let result = Rc::new(RefCell::new(Peer {
        pc,
        dc: -1,
        offerer,
        closed: false,
        owner: ol.link_id,
        on_desc: None,
        on_cand: None,
        on_state: None,
        on_open: None,
        on_closed: None,
        on_message: None,
        on_low: None,
    }));
    peers_pc.with_borrow_mut(|t| t.insert(pc, result.clone()));
    if offerer {
        let dc = dc_create(pc, "link");
        if dc < 0 {
            peers_pc.with_borrow_mut(|t| t.remove(&pc));
            pc_free(pc);
            return None;
        }
        result.borrow_mut().dc = dc;
        peers_dc.with_borrow_mut(|t| t.insert(dc, result.clone()));
    }
    Some(result)
}

fn unwire_peer(p: &PeerRef) {
    let mut p = p.borrow_mut();
    p.on_desc = None;
    p.on_cand = None;
    p.on_state = None;
    p.on_open = None;
    p.on_closed = None;
    p.on_message = None;
    p.on_low = None;
}

fn unwire_sig(s: &SigRef) {
    let mut s = s.borrow_mut();
    s.on_open = None;
    s.on_close = None;
    s.on_message = None;
}

fn close_peer(p: &Option<PeerRef>) {
    let p = match p {
        Some(p) => p,
        None => return,
    };
    if p.borrow().closed {
        return;
    }
    p.borrow_mut().closed = true;
    unwire_peer(p);
    let (pc, dc) = {
        let pb = p.borrow();
        (pb.pc, pb.dc)
    };
    let _ = peers_pc.with_borrow_mut(|t| t.remove(&pc));
    if dc >= 0 {
        let _ = peers_dc.with_borrow_mut(|t| t.remove(&dc));
    }
    dc_free(dc);
    pc_free(pc);
}

fn send_peer(p: &Option<PeerRef>, data: &[u8]) -> bool {
    #[cfg(feature = "test_harness")]
    FUZZ_SENT.with(|v| {
        if let Some(v) = v.borrow_mut().as_mut() {
            v.push(data.to_vec());
        }
    });
    match p {
        Some(p) => {
            let (closed, dc) = {
                let pb = p.borrow();
                (pb.closed, pb.dc)
            };
            #[cfg(feature = "test_harness")]
            if !closed && FUZZ_SENT.with(|v| v.borrow().is_some()) {
                return true; // kept above: as if the channel took it
            }
            !closed && dc_send(dc, data)
        }
        None => false,
    }
}

fn new_sig(ol: &mut OnlineLink, url: &str) -> SigRef {
    let id = ws_open(if url.len() > 0 { url } else { &ol.signal_url });
    let result = Rc::new(RefCell::new(Sig {
        id,
        done: false,
        owner: ol.link_id,
        on_open: None,
        on_close: None,
        on_message: None,
    }));
    if id >= 0 {
        sigs.with_borrow_mut(|t| t.insert(id, result.clone()));
    } else {
        result.borrow_mut().done = true;
    }
    result
}

fn send_sig(s: &Option<SigRef>, obj: &Value) {
    if let Some(s) = s {
        let (done, id) = {
            let sb = s.borrow();
            (sb.done, sb.id)
        };
        if !done {
            ws_send(id, &obj.to_string());
        }
    }
}

fn close_sig(s: &Option<SigRef>) {
    let s = match s {
        Some(s) => s,
        None => return,
    };
    unwire_sig(s);
    if s.borrow().done {
        return;
    }
    s.borrow_mut().done = true;
    let id = s.borrow().id;
    let _ = sigs.with_borrow_mut(|t| t.remove(&id));
    ws_close(id);
}

fn state_name(a: isize) -> &'static str {
    match a {
        1 => "connecting",
        RTC_CONNECTED => "connected",
        RTC_DISCONNECTED => "disconnected",
        RTC_FAILED => "failed",
        RTC_CLOSED => "closed",
        _ => "new",
    }
}

fn dispatch(h: &mut dyn OnlineHost, e: NetEvent) {
    match e {
        EvWsOpen { id } => {
            let s = sigs.with_borrow(|t| t.get(&id).cloned());
            if let Some(s) = s {
                let cb = s.borrow().on_open.clone();
                if let Some(cb) = cb {
                    sig_on_open(h, cb, &s);
                }
            }
        }
        EvWsClosed { id, had_opened } => {
            let s = sigs.with_borrow(|t| t.get(&id).cloned());
            if let Some(s) = s {
                s.borrow_mut().done = true;
                let _ = sigs.with_borrow_mut(|t| t.remove(&id));
                let f = s.borrow().on_close.clone();
                unwire_sig(&s);
                if let Some(f) = f {
                    sig_on_close(h, f, &s, had_opened);
                }
            }
        }
        EvWsMessage { id, text } => {
            let s = sigs.with_borrow(|t| t.get(&id).cloned());
            if let Some(s) = s {
                let cb = s.borrow().on_message.clone();
                if let Some(cb) = cb {
                    let j: Value = match serde_json::from_str(&text) {
                        Ok(j) => j,
                        Err(_) => return,
                    };
                    if j.is_object() {
                        sig_on_message(h, cb, &s, &j);
                    }
                }
            }
        }
        EvLocalDesc { id, sdp, desc_type } => {
            let p = peers_pc.with_borrow(|t| t.get(&id).cloned());
            if let Some(p) = p {
                let cb = p.borrow().on_desc.clone();
                if let Some(cb) = cb {
                    peer_on_desc(cb, &sdp, &desc_type);
                }
            }
        }
        EvLocalCand { id, candidate, mid } => {
            let p = peers_pc.with_borrow(|t| t.get(&id).cloned());
            if let Some(p) = p {
                let cb = p.borrow().on_cand.clone();
                if let Some(cb) = cb {
                    peer_on_cand(cb, &candidate, &mid);
                }
            }
        }
        EvPcState { id, state } => {
            let p = peers_pc.with_borrow(|t| t.get(&id).cloned());
            if let Some(p) = p {
                let cb = p.borrow().on_state.clone();
                if let Some(cb) = cb {
                    peer_on_state(h, cb, &p, state_name(state));
                }
            }
        }
        EvDataChannel { id, channel } => {
            let p = peers_pc.with_borrow(|t| t.get(&id).cloned());
            if let Some(p) = p {
                let take = {
                    let pb = p.borrow();
                    !pb.offerer && pb.dc < 0
                };
                if take {
                    p.borrow_mut().dc = channel;
                    peers_dc.with_borrow_mut(|t| t.insert(channel, p.clone()));
                }
            }
        }
        EvDcOpen { id } => {
            let p = peers_dc.with_borrow(|t| t.get(&id).cloned());
            if let Some(p) = p {
                let cb = p.borrow().on_open.clone();
                if let Some(cb) = cb {
                    peer_on_open(h, cb, &p);
                }
            }
        }
        EvDcClosed { id } => {
            let p = peers_dc.with_borrow(|t| t.get(&id).cloned());
            if let Some(p) = p {
                let cb = p.borrow().on_closed.clone();
                if let Some(cb) = cb {
                    peer_on_closed(h, cb, &p);
                }
            }
        }
        EvDcMessage { id, data } => {
            let p = peers_dc.with_borrow(|t| t.get(&id).cloned());
            if let Some(p) = p {
                let cb = p.borrow().on_message.clone();
                if let Some(cb) = cb {
                    peer_on_message(h, cb, &p, data);
                }
            }
        }
        EvDcLow { id } => {
            let p = peers_dc.with_borrow(|t| t.get(&id).cloned());
            if let Some(p) = p {
                let cb = p.borrow().on_low.clone();
                if let Some(cb) = cb {
                    peer_on_low(h, cb);
                }
            }
        }
        EvHttpDone { status, .. } => {
            println!("netlink: goodbye note posted (HTTP {})", status);
        }
        EvPcGathering { .. } | EvNone { .. } => {}
    }
}

/// The link an event is for (its object's owner), or None for one no link
/// owns (dispatched where it is drained).
fn event_owner(e: &NetEvent) -> Option<u64> {
    match e {
        EvWsOpen { id } | EvWsClosed { id, .. } | EvWsMessage { id, .. } => {
            sigs.with_borrow(|t| t.get(id).map(|s| s.borrow().owner))
        }
        EvLocalDesc { id, .. }
        | EvLocalCand { id, .. }
        | EvPcState { id, .. }
        | EvPcGathering { id, .. }
        | EvDataChannel { id, .. } => peers_pc.with_borrow(|t| t.get(id).map(|p| p.borrow().owner)),
        EvDcOpen { id } | EvDcClosed { id } | EvDcMessage { id, .. } | EvDcLow { id } => {
            match peers_dc.with_borrow(|t| t.get(id).map(|p| p.borrow().owner)) {
                Some(o) => Some(o),
                // A friend's channel whose EvDataChannel is held for its link.
                None => held_events.with_borrow(|q| {
                    q.iter().find_map(|(o, x)| match x {
                        EvDataChannel { channel, .. } if channel == id => Some(*o),
                        _ => None,
                    })
                }),
            }
        }
        EvHttpDone { .. } | EvNone { .. } => None,
    }
}

/// poll_event for one link: an event held for it first, else the next
/// from the network that is not another link's (those are held).
fn next_event(me: u64, e: &mut NetEvent) -> bool {
    let held = held_events.with_borrow_mut(|q| match q.iter().position(|(o, _)| *o == me) {
        Some(i) => Some(q.remove(i).1),
        None => None,
    });
    if let Some(x) = held {
        *e = x;
        return true;
    }
    while poll_event(e) {
        match event_owner(e) {
            Some(o) if o != me => held_events.with_borrow_mut(|q| q.push((o, e.clone()))),
            _ => return true,
        }
    }
    false
}

// ─────────────── the callbacks' bodies ───────────────

fn peer_on_desc(cb: PeerSend, sdp: &str, typ: &str) {
    let obj = json!({"t": "sdp", "d": {"type": typ, "sdp": sdp}});
    match cb {
        PeerSend::SessionWs { s } => {
            let ws = s.borrow().ws.clone();
            send_sig(&ws, &obj);
        }
        PeerSend::Sig { ws } => send_sig(&Some(ws), &obj),
    }
}

fn peer_on_cand(cb: PeerSend, cand: &str, mid: &str) {
    let obj = json!({"t": "ice", "c": {"candidate": cand, "sdpMid": mid, "sdpMLineIndex": 0}});
    match cb {
        PeerSend::SessionWs { s } => {
            let ws = s.borrow().ws.clone();
            send_sig(&ws, &obj);
        }
        PeerSend::Sig { ws } => send_sig(&Some(ws), &obj),
    }
}

fn peer_on_state(h: &mut dyn OnlineHost, cb: PeerState, peer: &PeerRef, st: &str) {
    match cb {
        PeerState::Wire { s } => {
            // wire()
            if !is_session(h.ol(), &s) || !opt_is(&s.borrow().peer, peer) {
                return;
            }
            if s.borrow().started && can_resume(h.ol()) {
                watch_disconnected(h, peer, st, &s);
            }
            if st == "failed" {
                if s.borrow().started {
                    dropped(h, "connection failed", "Lost the connection to your friend");
                } else if s.borrow().rtc_connected {
                    fail(h, "Lost the connection to your friend");
                } else {
                    rtc_gave_up(h, &s, "ICE failed");
                }
            } else if st == "disconnected" && s.borrow().started && can_resume(h.ol()) {
                log(h, "connection disconnected - waiting");
            } else if st == "disconnected" && s.borrow().started && h.ol().peer_away_at >= 0 {
                // A friend who said they're away may be suspended (iPhone Safari);
                // "disconnected" recovers if they wake before "failed".
                log(h, "connection disconnected while the friend is away - waiting");
            } else if st == "connected" && s.borrow().started && h.ol().peer_away_at >= 0 {
                log(h, "connection back while the friend is away");
            } else if (st == "disconnected" || st == "closed") && s.borrow().started {
                dropped(h, &format!("connection {}", st), "Lost the connection to your friend");
            } else if st == "closed" && s.borrow().rtc_connected {
                fail(h, "Connection lost during setup");
            }
        }
        PeerState::Adopted { s } => {
            // rs_adopt()
            if !is_session(h.ol(), &s) || !opt_is(&s.borrow().peer, peer) {
                return;
            }
            watch_disconnected(h, peer, st, &s);
            if st == "failed" || st == "closed" {
                dropped(h, &format!("connection {}", st), "Lost the connection to your friend");
            } else if st == "disconnected" {
                log(h, "connection disconnected - waiting");
            }
        }
        PeerState::Resume { rb, s } => {
            // rs_start_rtc()
            let (is_rs, open) = {
                let r = rb.borrow();
                (opt_is(&r.rs_peer, peer), r.rs_open)
            };
            if is_rs && !open && st == "failed" {
                rs_again(h, &rb, &s, "ICE failed", false);
            }
        }
    }
}

fn peer_on_open(h: &mut dyn OnlineHost, cb: PeerOpen, peer: &PeerRef) {
    match cb {
        PeerOpen::Wire { s } => {
            if !is_session(h.ol(), &s) || !opt_is(&s.borrow().peer, peer) || s.borrow().rtc_connected {
                return;
            }
            s.borrow_mut().rtc_connected = true;
            cancel(&s.borrow().timer);
            // Linked: closing the socket releases our room on the server.
            let ws = s.borrow().ws.clone();
            close_sig(&ws);
            s.borrow_mut().ws = None;
            set_status(h.ol(), "Connected - linking...", false);
            rb_connect(h, &s);
        }
        PeerOpen::Resume { rb, s } => rs_adopt(h, &rb, &s, peer),
    }
}

fn peer_on_closed(h: &mut dyn OnlineHost, cb: PeerClosed, peer: &PeerRef) {
    match cb {
        PeerClosed::Wire { s } => {
            if !is_session(h.ol(), &s) || !opt_is(&s.borrow().peer, peer) {
                return;
            }
            if s.borrow().started {
                dropped(h, "channel closed", "Your friend disconnected");
            } else if s.borrow().rb.is_some() {
                fail(h, "Connection lost during setup");
            }
        }
        PeerClosed::Adopted { s } => {
            if is_session(h.ol(), &s) && opt_is(&s.borrow().peer, peer) && s.borrow().started {
                dropped(h, "channel closed", "Your friend disconnected");
            }
        }
    }
}

fn peer_on_message(h: &mut dyn OnlineHost, cb: PeerMessage, peer: &PeerRef, data: Vec<u8>) {
    match cb {
        PeerMessage::Wire { s } => {
            if is_session(h.ol(), &s) {
                rb_message(h, &data, &s);
            }
        }
        PeerMessage::Resume { rb, s } => {
            // Wired from the start: a message can land before our open.
            if !is_session(h.ol(), &s) {
                return;
            }
            if opt_is(&s.borrow().peer, peer) {
                rb_message(h, &data, &s);
            } else if opt_is(&rb.borrow().rs_peer, peer) {
                rb.borrow_mut().rs_early.push(data);
            }
        }
    }
}

fn peer_on_low(h: &mut dyn OnlineHost, cb: PeerLow) {
    match cb {
        PeerLow::Wire { s } => {
            if is_session(h.ol(), &s) {
                pump_rom(h, &s);
            }
        }
    }
}

fn sig_on_open(h: &mut dyn OnlineHost, cb: SigCb, ws: &SigRef) {
    match cb {
        SigCb::Dial { s } => {
            if !is_session(h.ol(), &s) || !opt_is(&s.borrow().ws, ws) {
                return;
            }
            let code = s.borrow().code.clone();
            let r = rendezvous(h.ol(), &code);
            send_sig(&Some(ws.clone()), &r);
            arm(h, &s, RENDEZVOUS_TIMEOUT, ArmFn::Fail("Couldn't connect - the linking server didn't respond"));
        }
        SigCb::Resume { rb, s } => {
            if is_session(h.ol(), &s) && opt_is(&rb.borrow().rs_ws, ws) {
                let code = rb.borrow().resume_code.clone();
                let r = rendezvous(h.ol(), &code);
                send_sig(&Some(ws.clone()), &r);
            }
        }
    }
}

fn sig_on_close(h: &mut dyn OnlineHost, cb: SigCb, ws: &SigRef, opened: bool) {
    match cb {
        SigCb::Dial { s } => {
            if !is_session(h.ol(), &s) || !opt_is(&s.borrow().ws, ws) {
                return;
            }
            s.borrow_mut().ws = None;
            let (redials, rewaited) = {
                let sb = s.borrow();
                (sb.redials, sb.rewaited)
            };
            if !opened && redials == 0 && !rewaited {
                fail(h, "Couldn't reach the linking server - check your connection");
                return;
            }
            // A drop while waiting: the room died with it, so redial (a linked
            // session no longer needs the server; a pairing in flight is the
            // deadline's to resolve).
            {
                let sb = s.borrow();
                if sb.rtc_connected || sb.started || sb.peer.is_some() {
                    return;
                }
            }
            redial(h, &s);
        }
        SigCb::Resume { rb, s } => {
            if !opt_is(&rb.borrow().rs_ws, ws) {
                return;
            }
            let (open, sdp_in) = {
                let r = rb.borrow();
                (r.rs_open, r.rs_sdp_in)
            };
            if open || sdp_in {
                rb.borrow_mut().rs_ws = None;
                return;
            }
            rs_again(h, &rb, &s, "server socket closed", false);
        }
    }
}

fn sig_on_message(h: &mut dyn OnlineHost, cb: SigCb, ws: &SigRef, m: &Value) {
    match cb {
        SigCb::Dial { s } => {
            if is_session(h.ol(), &s) && opt_is(&s.borrow().ws, ws) {
                on_signal(h, m, &s);
            }
        }
        SigCb::Resume { rb, s } => {
            // rs_dial()
            if !is_session(h.ol(), &s) || !opt_is(&rb.borrow().rs_ws, ws) {
                return;
            }
            match get_str(Some(m), "t", "").as_str() {
                "waiting" => {
                    log(h, "redial: waiting for the friend");
                    rb.borrow_mut().rs_attempt = 0;
                    cancel(&rb.borrow().rs_rewait);
                    let t =
                        schedule(h, REWAIT_INTERVAL, TimerFn::Rewait { rb: rb.clone(), s: s.clone(), ws: ws.clone() });
                    rb.borrow_mut().rs_rewait = Some(t);
                }
                "paired" => {
                    log(h, &format!("redial: paired {}", get_str(Some(m), "role", "?")));
                    cancel(&rb.borrow().rs_rewait);
                    rs_start_rtc(h, &rb, &s, ws, get_str(Some(m), "role", "") == "host");
                }
                "sdp" => {
                    let d = get_node(m, "d");
                    let rs_peer = rb.borrow().rs_peer.clone();
                    let (rs_peer, d) = match (rs_peer, d) {
                        (Some(p), Some(d)) => (p, d),
                        _ => return,
                    };
                    rb.borrow_mut().rs_sdp_in = true;
                    let pc = rs_peer.borrow().pc;
                    if !set_remote_description(pc, &get_str(Some(d), "sdp", ""), &get_str(Some(d), "type", "")) {
                        rs_again(h, &rb, &s, "bad description", false);
                    }
                }
                "ice" => {
                    let c = get_node(m, "c");
                    let rs_peer = rb.borrow().rs_peer.clone();
                    let (rs_peer, c) = match (rs_peer, c) {
                        (Some(p), Some(c)) => (p, c),
                        _ => return,
                    };
                    let pc = rs_peer.borrow().pc;
                    add_remote_candidate(pc, &get_str(Some(c), "candidate", ""), &get_str(Some(c), "sdpMid", ""));
                }
                "peer-closed" => {
                    let (open, sdp_in) = {
                        let r = rb.borrow();
                        (r.rs_open, r.rs_sdp_in)
                    };
                    if !open && !sdp_in {
                        rs_again(h, &rb, &s, "friend left the server", false);
                    }
                }
                "bye" => {
                    // The friend ended the session while the link was down, and left a
                    // goodbye on the code.
                    rb.borrow_mut().bye_in = true;
                    let gave_up = get_str(Some(m), "why", "") == "gave-up";
                    log(h, &format!("redial: the friend {}", if gave_up { "gave up" } else { "left" }));
                    peer_gone(h, if gave_up { "Couldn't reconnect" } else { "Your friend disconnected" });
                }
                "error" => {
                    rs_again(h, &rb, &s, &format!("server: {}", get_str(Some(m), "msg", "error")), false);
                }
                _ => {}
            }
        }
    }
}

// ───────────────────────── helpers ─────────────────────────

fn be32(v: u32) -> Vec<u8> {
    let mut result = vec![0u8; 4];
    result[0] = (v >> 24) as u8;
    result[1] = ((v >> 16) & 0xff) as u8;
    result[2] = ((v >> 8) & 0xff) as u8;
    result[3] = (v & 0xff) as u8;
    result
}

fn read32(d: &[u8], at: usize) -> u32 {
    ((d[at] as u32) << 24) | ((d[at + 1] as u32) << 16) | ((d[at + 2] as u32) << 8) | (d[at + 3] as u32)
}

fn msg(kind: u8, rest: &[u8]) -> Vec<u8> {
    let mut r = Vec::with_capacity(1 + rest.len());
    r.push(kind);
    r.extend_from_slice(rest);
    r
}

/// The first 1 MB's FNV-1a: an older build's whole identity.
fn fnv_head(d: &[u8]) -> u32 {
    fnv1a(&d[..d.len().min(1 << 20)])
}

pub fn rom_identity(d: &[u8]) -> RomIdentity {
    RomIdentity { len: d.len() as u32, crc: crc32(d), fnv: fnv1a(d) }
}

fn set_status(ol: &mut OnlineLink, text: &str, error: bool) {
    ol.status = text.to_string();
    ol.status_error = error;
    if error {
        ol.connecting = false;
    }
}

fn toast(ol: &mut OnlineLink, s: &str) {
    ol.toasts.push(s.to_string());
}

pub fn fmt_away(ms: i64) -> String {
    let s = ms / 1000;
    format!("{}:{:0>2}", s / 60, (s % 60).to_string())
}

/// The last extension with its dot, "" for none.
fn split_ext(p: &str) -> String {
    match std::path::Path::new(p).extension() {
        Some(e) => format!(".{}", e.to_string_lossy()),
        None => String::new(),
    }
}

/// The parent directory.
fn parent_dir(p: &str) -> String {
    match std::path::Path::new(p).parent() {
        Some(d) => d.to_string_lossy().into_owned(),
        None => String::new(),
    }
}

fn join_path(a: &str, b: &str) -> String {
    std::path::Path::new(a).join(b).to_string_lossy().into_owned()
}

/// A missing file is not an error.
fn remove_file(p: &str) -> std::io::Result<()> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// One timer per session at a time (dial, rendezvous, redial, pairing).
fn arm(h: &mut dyn OnlineHost, s: &SessionRef, ms: isize, f: ArmFn) {
    cancel(&s.borrow().timer);
    let t = schedule(h, ms, TimerFn::Arm { s: s.clone(), f });
    s.borrow_mut().timer = Some(t);
}

fn rendezvous(ol: &OnlineLink, code: &str) -> Value {
    json!({"t": "rendezvous", "code": code, "id": ol.page_id})
}

// ───────────────────────── signaling ─────────────────────────

fn redial(h: &mut dyn OnlineHost, s: &SessionRef) {
    let attempt = s.borrow().redials;
    s.borrow_mut().redials += 1;
    if attempt >= REDIAL_DELAYS.len() as isize {
        fail(h, "Couldn't reach the linking server - check your connection");
        return;
    }
    set_status(h.ol(), "Reconnecting to the linking server...", false);
    arm(h, s, REDIAL_DELAYS[attempt as usize], ArmFn::Redial);
}

/// This pairing ended before linking but the friend may still come: drop
/// it and rendezvous again on the same code (web sigRewait).
fn rewait(h: &mut dyn OnlineHost, s: &SessionRef, why: &str) {
    if !is_session(h.ol(), s) || s.borrow().rtc_connected || s.borrow().started {
        return;
    }
    log(h, &format!("{} - back to waiting", why));
    let peer = s.borrow().peer.clone();
    close_peer(&peer);
    {
        let mut sb = s.borrow_mut();
        sb.peer = None;
        sb.is_host = -1;
        sb.sdp_in = false;
        sb.rewaited = true;
    }
    let ws = s.borrow().ws.clone();
    close_sig(&ws);
    s.borrow_mut().ws = None;
    if s.borrow().redials >= REDIAL_DELAYS.len() as isize {
        fail(h, "Couldn't reach the linking server - check your connection");
        return;
    }
    s.borrow_mut().redials += 1;
    set_status(h.ol(), "Waiting for your friend...", false);
    dial(h, s);
}

/// Two crossed pairings that never opened are the NAT verdict; otherwise
/// wait for the friend again.
fn rtc_gave_up(h: &mut dyn OnlineHost, s: &SessionRef, why: &str) {
    if !is_session(h.ol(), s) || s.borrow().rtc_connected || s.borrow().started {
        return;
    }
    if s.borrow().sdp_in {
        s.borrow_mut().strikes += 1;
        if s.borrow().strikes >= 2 {
            fail(h, "Couldn't connect directly to your friend (a strict NAT on one side may be blocking it)");
            return;
        }
    }
    rewait(h, s, why);
}

fn on_signal(h: &mut dyn OnlineHost, m: &Value, s: &SessionRef) {
    cancel(&s.borrow().timer); // any reply is proof of life
    s.borrow_mut().redials = 0;
    match get_str(Some(m), "t", "").as_str() {
        "waiting" => {
            set_status(h.ol(), "Waiting for your friend...", false);
        }
        "paired" => {
            s.borrow_mut().is_host = if get_str(Some(m), "role", "") == "host" { 1 } else { 0 };
            set_status(h.ol(), "Friend found - connecting...", false);
            start_rtc(h, s);
        }
        "sdp" => {
            let d = get_node(m, "d");
            let peer = s.borrow().peer.clone();
            let (peer, d) = match (peer, d) {
                (Some(p), Some(d)) => (p, d),
                _ => return,
            };
            s.borrow_mut().sdp_in = true;
            let pc = peer.borrow().pc;
            if !set_remote_description(pc, &get_str(Some(d), "sdp", ""), &get_str(Some(d), "type", "")) {
                fail(h, "Connection setup failed");
            }
        }
        "ice" => {
            let c = get_node(m, "c");
            let peer = s.borrow().peer.clone();
            let (peer, c) = match (peer, c) {
                (Some(p), Some(c)) => (p, c),
                _ => return,
            };
            let pc = peer.borrow().pc;
            add_remote_candidate(pc, &get_str(Some(c), "candidate", ""), &get_str(Some(c), "sdpMid", ""));
        }
        "peer-closed" => {
            if s.borrow().rtc_connected {
                return;
            }
            // With the descriptions crossed the friend has most likely linked and
            // left the server a moment before our channel opens.
            if s.borrow().sdp_in {
                return;
            }
            rewait(h, s, "friend left before pairing");
        }
        "error" => {
            fail(h, &get_str(Some(m), "msg", "Connection error"));
        }
        _ => {}
    }
}

fn dial(h: &mut dyn OnlineHost, s: &SessionRef) {
    let ws = new_sig(h.ol(), "");
    s.borrow_mut().ws = Some(ws.clone());
    {
        let mut w = ws.borrow_mut();
        w.on_open = Some(SigCb::Dial { s: s.clone() });
        w.on_close = Some(SigCb::Dial { s: s.clone() });
        w.on_message = Some(SigCb::Dial { s: s.clone() });
    }
    if ws.borrow().done {
        fail(h, "Couldn't start the connection");
        return;
    }
    arm(h, s, DIAL_TIMEOUT, ArmFn::Fail("Couldn't reach the linking server - check your connection"));
}

/// The Link Cable window's Connect.
pub fn connect(h: &mut dyn OnlineHost, raw_code: &str) {
    if h.ol().session.is_some() {
        shutdown(h, "left");
    }
    let mut code = String::new();
    for c in raw_code.bytes().map(|b| b.to_ascii_uppercase()) {
        if (c.is_ascii_uppercase() || c.is_ascii_digit()) && (code.len() as isize) < CODE_MAX {
            code.push(c as char);
        }
    }
    if code.len() < 3 {
        set_status(h.ol(), "Pick a code of at least 3 letters/numbers", true);
        return;
    }
    let s = Rc::new(RefCell::new(Session { code, is_host: -1, ..Default::default() }));
    h.ol().session = Some(s.clone());
    h.ol().connecting = true;
    set_status(h.ol(), "Connecting...", false);
    dial(h, &s);
}

// ───────────────────────── WebRTC ─────────────────────────

fn start_rtc(h: &mut dyn OnlineHost, s: &SessionRef) {
    let is_host = s.borrow().is_host;
    let peer = if is_host >= 0 { new_peer(h.ol(), is_host == 1) } else { None };
    let peer = match peer {
        Some(p) => p,
        None => {
            fail(h, "Couldn't start the connection");
            return;
        }
    };
    s.borrow_mut().peer = Some(peer.clone());
    s.borrow_mut().sdp_in = false;
    arm(h, s, RTC_DEADLINE, ArmFn::RtcGaveUp(format!("no link {} s after pairing", RTC_DEADLINE / 1000)));
    peer.borrow_mut().on_desc = Some(PeerSend::SessionWs { s: s.clone() });
    peer.borrow_mut().on_cand = Some(PeerSend::SessionWs { s: s.clone() });
    wire(&peer, s);
}

fn wire(peer: &PeerRef, s: &SessionRef) {
    let mut p = peer.borrow_mut();
    p.on_state = Some(PeerState::Wire { s: s.clone() });
    p.on_open = Some(PeerOpen::Wire { s: s.clone() });
    p.on_closed = Some(PeerClosed::Wire { s: s.clone() });
    p.on_message = Some(PeerMessage::Wire { s: s.clone() });
    p.on_low = Some(PeerLow::Wire { s: s.clone() });
}

// ───────────────────────── rollback setup ─────────────────────────

fn send(s: &SessionRef, data: &[u8]) {
    let p = s.borrow().peer.clone();
    let _ = send_peer(&p, data);
}

/// Linked but not started: a friend silent this long has gone (its own
/// setup failed, or it quit) and nothing else would say so.
fn watch_setup(h: &mut dyn OnlineHost, s: &SessionRef) {
    let t = schedule(h, SETUP_CHECK_MS, TimerFn::WatchSetup { s: s.clone() });
    s.borrow_mut().setup = Some(t);
}

fn rb_connect(h: &mut dyn OnlineHost, s: &SessionRef) {
    let (rom_path, state) = h.capture();
    let mut rom: Vec<u8> = Vec::new();
    if rom_path.len() > 0 {
        if let Ok(b) = std::fs::read(&rom_path) {
            rom = b;
        }
    }
    if rom.len() == 0 || state.len() == 0 {
        fail(h, "Couldn't start the session: no game to link");
        return;
    }
    let is_host = s.borrow().is_host;
    let mut rb = RB {
        local_player: if is_host == 1 { 0 } else { 1 },
        last_rx: -1,
        pause_reg: Press { host: true, ..Default::default() },
        speed_reg: Press { host: true, ..Default::default() },
        sent_frames: vec![0i32; SENT_LOG_MAX as usize],
        sent_bits: vec![0u16; SENT_LOG_MAX as usize],
        ..Default::default()
    };
    rb.epoch = if is_host == 1 { epoch_time() as i64 as u32 } else { 0u32 };
    rb.ext = split_ext(&rom_path).to_ascii_lowercase();
    rb.game_path = rom_path;
    rb.rom_hash = fnv_head(&rom);
    rb.rom_id = rom_identity(&rom);
    rb.rom_bytes = rom;
    rb.local_state = state.clone();
    rb.own_bios = if h.has_bios() { h.bios() } else { BiosIdentity { mode: 0u8, hash: 0u32 } };
    rb.last_msg_at = now(h);
    let (epoch, rom_hash, rom_id, own_bios) = (rb.epoch, rb.rom_hash, rb.rom_id, rb.own_bios);
    s.borrow_mut().rb = Some(Rc::new(RefCell::new(rb)));
    watch_setup(h, s);
    set_status(h.ol(), "Syncing...", false);
    let mut hello = Vec::new();
    hello.extend(be32(epoch));
    hello.extend(be32(rom_hash));
    hello.extend(be32(rom_id.len));
    hello.extend(be32(rom_id.crc));
    hello.extend(be32(rom_id.fnv));
    hello.extend(be32((CORE_ID >> 32) as u32));
    hello.extend(be32((CORE_ID & 0xFFFFFFFFu64) as u32));
    hello.extend(be32(BUILD_TIME));
    hello.push(1u8);
    hello.push(own_bios.mode);
    hello.extend(be32(own_bios.hash));
    send(s, &msg(K_HELLO, &hello));
}

/// A cartridge title as the friend's HELLO gives it: printable ASCII but `"`,
/// `_` as a space, spaces collapsed, at most 16 characters (web rbCleanTitle).
fn clean_title(raw: &[u8]) -> String {
    let mut t = String::new();
    for &c in raw {
        if c == 0 {
            break;
        }
        if (0x20..=0x7e).contains(&c) && c != 0x22 {
            let ch = if c == 0x5f { ' ' } else { c as char };
            if !(ch == ' ' && t.ends_with(' ')) {
                t.push(ch);
            }
        }
    }
    t.trim().chars().take(16).collect()
}

/// The player's own state (their save's names and progress) goes only to a
/// friend on the same game, or after this player's yes to a different one.
fn send_our_state(rb: &RbRef, s: &SessionRef) {
    let state = {
        let mut r = rb.borrow_mut();
        if r.state_sent {
            return;
        }
        r.state_sent = true;
        r.local_state.clone()
    };
    send(s, &msg(K_STATE_BEGIN, &be32(state.len() as u32)));
    let mut off = 0usize;
    while off < state.len() {
        let e = (off + CHUNK).min(state.len());
        send(s, &msg(K_STATE_CHUNK, &state[off..e]));
        off = e;
    }
}

/// The player's answer to the different-game question.
pub fn answer_mismatch(h: &mut dyn OnlineHost, yes: bool) {
    h.ol().mismatch_question = None;
    let s = match h.ol().session.clone() {
        Some(s) => s,
        None => return,
    };
    let rb = match rb_of(&s) {
        Some(r) => r,
        None => return,
    };
    if !rb.borrow().mismatch_asked || rb.borrow().mismatch_ok {
        return;
    }
    if !yes {
        disconnect(h);
        return;
    }
    rb.borrow_mut().mismatch_ok = true;
    send_our_state(&rb, &s);
    show_transfer(h.ol(), &rb);
    // A friend that names its whole ROM is told whether we have it and asks
    // for ours if it needs it; an older build is just sent ours.
    let (has_id, want, wanted) = {
        let r = rb.borrow();
        (r.has_remote_rom_id, r.remote_rom_id, r.rom_wanted)
    };
    if has_id {
        answer_rom(h, want, &rb, &s);
    } else {
        send_our_rom(h, &s);
    }
    if wanted {
        send_our_rom(h, &s);
    }
    try_init(h, &s);
}

fn show_transfer(ol: &mut OnlineLink, rb: &RbRef) {
    let text = {
        let r = rb.borrow();
        if !r.need_rom {
            return;
        }
        // The friend's ROM is estimated at ours until its rom-begin lands.
        let total = r.rom_bytes.len() as isize
            + (if r.remote_rom_len > 0 { r.remote_rom_len } else { r.rom_bytes.len() as isize });
        if total <= 0 {
            return;
        }
        let pct = 100isize.min((r.rom_sent + r.rom_buf.len() as isize + r.remote_rom.len() as isize) * 100 / total);
        format!("Transferring games... {}%", pct)
    };
    set_status(ol, &text, false);
}

/// ROM streaming with backpressure (web rbSendRom): chunks while the send
/// buffer is under the high water, the rest on the low-water callback.
fn pump_rom(h: &mut dyn OnlineHost, s: &SessionRef) {
    let rb = match rb_of(s) {
        Some(r) => r,
        None => return,
    };
    let peer = s.borrow().peer.clone();
    {
        let r = rb.borrow();
        if !r.rom_send_started || peer.is_none() || r.rom_sent >= r.rom_bytes.len() as isize {
            return;
        }
    }
    loop {
        let chunk = {
            let r = rb.borrow();
            let dc = s.borrow().peer.as_ref().unwrap().borrow().dc;
            if !(r.rom_sent < r.rom_bytes.len() as isize && dc_buffered(dc) <= HIGH_WATER) {
                break;
            }
            let e = (r.rom_sent as usize + CHUNK).min(r.rom_bytes.len());
            (msg(K_ROM_CHUNK, &r.rom_bytes[r.rom_sent as usize..e]), e)
        };
        let p = s.borrow().peer.clone();
        if !send_peer(&p, &chunk.0) {
            return;
        }
        rb.borrow_mut().rom_sent = chunk.1 as isize;
    }
    show_transfer(h.ol(), &rb);
}

fn send_our_rom(h: &mut dyn OnlineHost, s: &SessionRef) {
    let rb = match rb_of(s) {
        Some(r) => r,
        None => return,
    };
    if rb.borrow().rom_send_started {
        return;
    }
    rb.borrow_mut().rom_send_started = true;
    let dc = s.borrow().peer.as_ref().expect("s.peer is nil").borrow().dc;
    dc_set_low_threshold(dc, HIGH_WATER);
    let n = rb.borrow().rom_bytes.len() as u32;
    send(s, &msg(K_ROM_BEGIN, &be32(n)));
    pump_rom(h, s);
}

/// A ROM in the folder of this player's own that is exactly `want`, or "".
fn find_local_rom(h: &mut dyn OnlineHost, want: RomIdentity, near: &str) -> Vec<u8> {
    let t0 = now(h);
    // Any error ends the search.
    let rd = match std::fs::read_dir(parent_dir(near)) {
        Ok(rd) => rd,
        Err(_) => return Vec::new(),
    };
    for entry in rd {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => return Vec::new(),
        };
        let path = entry.path();
        let ft = match entry.file_type() {
            Ok(t) => t,
            Err(_) => return Vec::new(),
        };
        // pcFile / pcLinkToFile
        let is_file =
            if ft.is_symlink() { !std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false) } else { ft.is_file() };
        if !is_file {
            continue;
        }
        if now(h) - t0 > LOOKUP_BUDGET_MS {
            break;
        }
        let size = match std::fs::metadata(&path) {
            Ok(m) => m.len() as i64,
            Err(_) => return Vec::new(),
        };
        if size != want.len as i64 {
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => return Vec::new(),
        };
        if rom_identity(&bytes) == want {
            return bytes;
        }
    }
    Vec::new()
}

fn answer_rom(h: &mut dyn OnlineHost, want: RomIdentity, rb: &RbRef, s: &SessionRef) {
    let game_path = rb.borrow().game_path.clone();
    let bytes = find_local_rom(h, want, &game_path);
    if bytes.len() > 0 {
        {
            let mut r = rb.borrow_mut();
            r.remote_rom_len = bytes.len() as isize;
            r.remote_rom = bytes;
            r.has_remote_rom = true;
        }
        log(h, "the friend's game is here - not transferred");
        send(s, &msg(K_HAVE_ROM, b""));
    } else {
        send(s, &msg(K_NEED_ROM, b""));
    }
    show_transfer(h.ol(), rb);
}

// ───────────────────────── the cores ─────────────────────────

pub fn rb_active(ol: &OnlineLink) -> bool {
    ol.rb_gba.is_some() || ol.rb_gb.is_some()
}

pub fn local_gba(ol: &mut OnlineLink) -> Option<&mut Gba> {
    let local = ol.rb_local as usize;
    match ol.rb_gba.as_mut() {
        Some(r) => Some(&mut *r.link.cores[local]),
        None => None,
    }
}

pub fn local_gb(ol: &mut OnlineLink) -> Option<&mut Gb> {
    let local = ol.rb_local as usize;
    match ol.rb_gb.as_mut() {
        Some(r) => Some(&mut *r.link.cores[local]),
        None => None,
    }
}

// A rolled-back frame was already heard: its re-simulation queues nothing
// (the mix itself still runs, so the core stays bit-identical).
// The mute is the core's `replay_mute` test in SchedHost::sched_dispatch,
// switched by the session's `mute_replays` (set in build_cores, cleared by
// unmute), which raises `replay_mute` on the local core for its replays.

/// Before the session goes: the wrapper (left on the core) passes through.
fn unmute(ol: &mut OnlineLink) {
    if let Some(r) = ol.rb_gba.as_mut() {
        r.mute_replays = false;
    }
    if let Some(r) = ol.rb_gb.as_mut() {
        r.mute_replays = false;
    }
}

/// Both players' cores, the friend's silent. The solo core is the app's
/// until `started`.
fn build_cores(h: &mut dyn OnlineHost, rom0: &str, rom1: &str, local: isize, epoch: i64) -> bool {
    h.ol().rb_local = local;
    let r: Result<(), String> = 'try_: {
        if GB_ROM_EXTS.contains(&split_ext(rom0).to_ascii_lowercase().as_str()) {
            let mut cores: Vec<Box<Gb>> = Vec::new();
            for p in [rom0, rom1] {
                let c = match h.make_gb(p, epoch) {
                    Ok(c) => c,
                    Err(e) => break 'try_ Err(e),
                };
                let c = match c {
                    Some(c) => c,
                    None => break 'try_ Err("no core".to_string()),
                };
                cores.push(c);
            }
            let rc = &mut cores[(1 - local) as usize];
            rc.apu.silent = true;
            rc.apu.owns_audio = false;
            // mute_replays(cores[local]): see above
            h.ol().rb_gb =
                Some(gb::new_rollback_session(gb::new_gb_link(cores), local, PREDICTION_WINDOW, SYNC_EVERY));
            h.ol().rb_gb.as_mut().unwrap().mute_replays = true; // ol.mute.gb = ol.rb_gb
        } else {
            let mut cores: Vec<Box<Gba>> = Vec::new();
            for p in [rom0, rom1] {
                let c = match h.make_gba(p) {
                    Ok(c) => c,
                    Err(e) => break 'try_ Err(e),
                };
                let mut c = match c {
                    Some(c) => c,
                    None => break 'try_ Err("no core".to_string()),
                };
                c.enable_deterministic_rtc(epoch);
                cores.push(c);
            }
            let rc = &mut cores[(1 - local) as usize];
            rc.set_audio_silent(true);
            rc.apu.owns_audio = false;
            // mute_replays(cores[local]): see above
            h.ol().rb_gba = Some(gba::new_rollback_session(gba::new_link(cores), local, PREDICTION_WINDOW, SYNC_EVERY));
            h.ol().rb_gba.as_mut().unwrap().mute_replays = true; // ol.mute.gba = ol.rb_gba
        }
        Ok(())
    };
    if let Err(e) = r {
        log(h, &format!("couldn't build the cores: {}", e));
        let ol = h.ol();
        unmute(ol);
        ol.rb_gba = None;
        ol.rb_gb = None;
        return false;
    }
    true
}

fn load_core_state(ol: &mut OnlineLink, player: isize, image: &[u8], epoch: i64) -> bool {
    let mut result = false;
    if let Some(r) = ol.rb_gb.as_mut() {
        result = r.link.cores[player as usize].load_state_bytes(image);
    } else if let Some(r) = ol.rb_gba.as_mut() {
        result = r.link.cores[player as usize].load_session_state(image, epoch);
    }
    result
}

/// Both battery saves written, the session's cores gone.
fn drop_cores(ol: &mut OnlineLink) {
    unmute(ol);
    if let Some(r) = ol.rb_gba.as_mut() {
        for c in r.link.cores.iter_mut() {
            c.write_save();
        }
    }
    if let Some(r) = ol.rb_gb.as_mut() {
        for c in r.link.cores.iter_mut() {
            c.cartridge.mbc_save();
        }
    }
    ol.rb_gba = None;
    ol.rb_gb = None;
}

/// Leave the session but keep playing: this player's core, with its
/// progress, becomes the solo core with the cable unplugged; the friend's
/// goes. Called by the app from `ended`.
/// Returns the core itself (moved out of the session).
pub fn take_solo(ol: &mut OnlineLink) -> (Option<Box<Gba>>, Option<Box<Gb>>) {
    unmute(ol);
    let mut result: (Option<Box<Gba>>, Option<Box<Gb>>) = (None, None);
    let local = ol.rb_local as usize;
    if let Some(mut r) = ol.rb_gba.take() {
        {
            r.link.cores[local].leave_session();
        }
        result.0 = Some(r.link.cores.remove(local));
    } else if let Some(mut r) = ol.rb_gb.take() {
        {
            let c = &mut r.link.cores[local];
            c.leave_session();
            c.set_serial_driver(gb::GbSerialDriver::default());
        }
        result.1 = Some(r.link.cores.remove(local));
    }
    ol.rb_gba = None;
    ol.rb_gb = None;
    result
}

/// The friend's hello, state and (cross-game) ROM in hand: build both
/// cores, load each player's snapshot, say ready.
fn try_init(h: &mut dyn OnlineHost, s: &SessionRef) {
    let rb = match rb_of(s) {
        Some(r) => r,
        None => return,
    };
    {
        let r = rb.borrow();
        if r.inited || !r.remote_hello || !r.has_remote_state {
            return;
        }
        if r.need_rom && (!r.has_remote_rom || !r.mismatch_ok) {
            return;
        }
    }
    rb.borrow_mut().inited = true;
    // This player's core runs on the game's own file (its battery save is the
    // game's); the friend's on a copy in the cache.
    let (local_player, ext, need_rom, game_path, epoch) = {
        let r = rb.borrow();
        (r.local_player, r.ext.clone(), r.need_rom, r.game_path.clone(), r.epoch)
    };
    let cache_dir = h.ol().cache_dir.clone();
    let remote = join_path(&cache_dir, &format!("rbrom{}{}", 1 - local_player, ext));
    let w: std::io::Result<()> = (|| {
        std::fs::create_dir_all(&cache_dir)?;
        remove_file(&remote)?;
        remove_file(&std::path::Path::new(&remote).with_extension("sav").to_string_lossy())?;
        let r = rb.borrow();
        std::fs::write(&remote, if need_rom { &r.remote_rom } else { &r.rom_bytes })?;
        Ok(())
    })();
    if let Err(e) = w {
        fail(h, &format!("Couldn't start the session: {}", e));
        return;
    }
    let rom0 = if local_player == 0 { game_path.clone() } else { remote.clone() };
    let rom1 = if local_player == 0 { remote.clone() } else { game_path.clone() };
    h.ol().rb_paths = [rom0.clone(), rom1.clone()];
    // An older friend names no BIOS: each runs its own, as before.
    let hle = {
        let r = rb.borrow();
        r.has_peer_bios && bios_force_hle(r.own_bios, r.peer_bios)
    };
    h.ol().session_bios_hle = hle;
    if !build_cores(h, &rom0, &rom1, local_player, epoch as i64) {
        fail(h, "Couldn't start the link session");
        return;
    }
    let (host, guest) = {
        let r = rb.borrow();
        let host = if local_player == 0 { r.local_state.clone() } else { r.remote_state.clone() };
        let guest = if local_player == 0 { r.remote_state.clone() } else { r.local_state.clone() };
        (host, guest)
    };
    if !load_core_state(h.ol(), 0, &host, epoch as i64) || !load_core_state(h.ol(), 1, &guest, epoch as i64) {
        drop_cores(h.ol());
        fail(h, "Couldn't sync game state - are you both on the latest dingbat?");
        return;
    }
    rb.borrow_mut().local_ready = true;
    send(s, &msg(K_READY, b""));
    set_status(
        h.ol(),
        if need_rom { "Ready - waiting for your friend..." } else { "Waiting for your friend..." },
        false,
    );
    start_if_ready(h, s);
}

// ───────────────────────── resume info ─────────────────────────

const RETRY_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

fn resume_info_msg(sid: u32, code: &str) -> Vec<u8> {
    let mut rest = be32(sid);
    rest.extend_from_slice(code.as_bytes());
    msg(K_RESUME_INFO, &rest)
}

/// A killed app runs nothing, so its friend would redial for the full
/// 3 minutes: the retry code is kept here while a session that can resume
/// is up, and a relaunch leaves the goodbye (web rbByeOnRelaunch).
fn mark_live(ol: &mut OnlineLink, rb: &RbRef) {
    let code = rb.borrow().resume_code.clone();
    if code.len() == 0 || ol.live_path.len() == 0 {
        return;
    }
    let _ = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(parent_dir(&ol.live_path))?;
        std::fs::write(&ol.live_path, json!({"code": code, "id": ol.page_id, "at": epoch_time()}).to_string())
    })();
}

fn clear_live(ol: &mut OnlineLink) {
    if ol.live_path.len() > 0 {
        let _ = remove_file(&ol.live_path);
    }
}

fn offer_resume(h: &mut dyn OnlineHost, rb: &RbRef, s: &SessionRef) {
    // From the OS's random source: the code is all that guards a resume.
    let mut b = vec![0u8; 18];
    if getrandom::fill(&mut b).is_err() {
        for i in 0..b.len() {
            b[i] = rand(255) as u8;
        }
    }
    let mut sid = ((b[0] as u32) << 24) | ((b[1] as u32) << 16) | ((b[2] as u32) << 8) | (b[3] as u32);
    if sid == 0 {
        sid = 1;
    }
    let code = {
        let mut r = rb.borrow_mut();
        r.resume_sid = sid;
        r.resume_code = "RS".to_string();
        for i in 0..14 {
            let c = RETRY_ALPHABET[(b[4 + i] as usize) % 32] as char;
            r.resume_code.push(c);
        }
        r.resume_code.clone()
    };
    send(s, &resume_info_msg(sid, &code));
    mark_live(h.ol(), rb);
}

fn resume_info_in(h: &mut dyn OnlineHost, data: &[u8], rb: &RbRef, s: &SessionRef) {
    if data.len() < 8 {
        return;
    }
    let sid = read32(data, 1);
    let code = &data[5..];
    if code.len() < 8 || code.len() > 32 {
        return;
    }
    for &c in code {
        if !(c.is_ascii_uppercase() || c.is_ascii_digit()) {
            return;
        }
    }
    let code = String::from_utf8_lossy(code).into_owned();
    let (mine_empty, same) = {
        let r = rb.borrow();
        (r.resume_code.len() == 0, r.resume_sid == sid && r.resume_code == code)
    };
    if mine_empty {
        // guest: take it and echo it
        {
            let mut r = rb.borrow_mut();
            r.resume_sid = sid;
            r.resume_code = code.clone();
            r.resume_ok = true;
        }
        send(s, &resume_info_msg(sid, &code));
        mark_live(h.ol(), rb);
    } else if same {
        rb.borrow_mut().resume_ok = true; // host: the guest has it
    }
}

fn schedule_ping(h: &mut dyn OnlineHost, s: &SessionRef) {
    let t = schedule(h, PING_INTERVAL, TimerFn::Ping { s: s.clone() });
    s.borrow_mut().ping = Some(t);
}

fn start_if_ready(h: &mut dyn OnlineHost, s: &SessionRef) {
    let rb = match rb_of(s) {
        Some(r) => r,
        None => return,
    };
    {
        let r = rb.borrow();
        if !r.inited || !r.local_ready || !r.remote_ready || s.borrow().started {
            return;
        }
    }
    s.borrow_mut().started = true;
    cancel(&s.borrow().setup);
    h.ol().linked = true;
    h.ol().connecting = false;
    set_status(h.ol(), "", false);
    h.started();
    let is_host = s.borrow().is_host;
    toast(h.ol(), if is_host == 1 { "Player 2 connected - full speed" } else { "Connected - full speed" });
    if s.borrow().is_host == 1 {
        offer_resume(h, &rb, s);
    }
    schedule_ping(h, s);
    // The ROMs and states now live in the cores.
    let mut r = rb.borrow_mut();
    r.rom_bytes = Vec::new();
    r.remote_rom = Vec::new();
    r.rom_buf = Vec::new();
    r.local_state = Vec::new();
    r.remote_state = Vec::new();
    r.state_buf = Vec::new();
}

// ───────────────────────── presses ─────────────────────────

fn beats(a: Press, b: Press) -> bool {
    a.n > b.n || (a.n == b.n && a.host && !b.host)
}

/// The RB's register for `kind`.
fn press_reg(rb: &mut RB, kind: u8) -> &mut Press {
    if kind == K_SPEED { &mut rb.speed_reg } else { &mut rb.pause_reg }
}

fn press(kind: u8, rb: &RbRef, on: bool, s: &SessionRef) {
    let is_host = s.borrow().is_host;
    let n = {
        let mut r = rb.borrow_mut();
        let reg = press_reg(&mut r, kind);
        *reg = Press { on, n: reg.n + 1, host: is_host == 1 };
        reg.n
    };
    let mut rest = vec![if on { 1u8 } else { 0u8 }];
    rest.extend(be32(n));
    send(s, &msg(kind, &rest));
}

/// The friend's press: taken only if it beats the one we hold.
fn press_in(data: &[u8], reg: &mut Press, s: &SessionRef) -> bool {
    if data.len() < 2 {
        return false;
    }
    let on = data[1] == 1;
    if data.len() < 6 {
        // a build before the numbering: the last to arrive wins
        reg.on = on;
        return true;
    }
    let cand = Press { on, n: read32(data, 2), host: s.borrow().is_host != 1 };
    if !beats(cand, *reg) {
        return false;
    }
    *reg = cand;
    true
}

/// 2x and pause drive both sides (a one-sided one just stalls the friend
/// at the prediction window).
pub fn send_speed(ol: &mut OnlineLink, on: bool) {
    let s = match ol.session.clone() {
        Some(s) => s,
        None => return,
    };
    let rb = rb_of(&s);
    if !s.borrow().started || rb.is_none() || rb.as_ref().unwrap().borrow().reconnecting {
        return;
    }
    press(K_SPEED, rb.as_ref().unwrap(), on, &s);
}

pub fn send_pause(ol: &mut OnlineLink, on: bool) {
    let s = match ol.session.clone() {
        Some(s) => s,
        None => return,
    };
    let rb = rb_of(&s);
    if !s.borrow().started || rb.is_none() || rb.as_ref().unwrap().borrow().reconnecting {
        return;
    }
    press(K_PAUSE, rb.as_ref().unwrap(), on, &s);
}

// ───────────────────────── messages ─────────────────────────

fn rb_message(h: &mut dyn OnlineHost, data: &[u8], s: &SessionRef) {
    let rb = match rb_of(s) {
        Some(r) => r,
        None => return,
    };
    if data.len() == 0 {
        return;
    }
    let t = now(h);
    rb.borrow_mut().last_msg_at = t;
    let kind = data[0];
    match kind {
        K_INPUT => {
            if !rb.borrow().inited || data.len() < 7 {
                return;
            }
            let frame = read32(data, 1) as i32;
            let bits = ((data[5] as u16) << 8) | (data[6] as u16);
            if frame > rb.borrow().last_rx {
                rb.borrow_mut().last_rx = frame;
            }
            if frame >= 0 {
                let ol = h.ol();
                // A failed checkpoint load panics.
                if let Some(r) = ol.rb_gb.as_mut() {
                    r.feed_remote(frame as isize, bits).expect("rollback: checkpoint load failed");
                } else if let Some(r) = ol.rb_gba.as_mut() {
                    r.feed_remote(frame as isize, bits).expect("rollback: checkpoint load failed");
                }
                sync_poll(h, s);
                resync_step(h, s);
            }
            return;
        }
        K_SYNC..=K_RESYNC_READY => {
            if rb.borrow().inited {
                sync_message(h, kind, data, &rb, s);
            }
            return;
        }
        K_RESUME_INFO => {
            resume_info_in(h, data, &rb, s);
            return;
        }
        K_RESUME => {
            resume_in(h, data, &rb, s);
            return;
        }
        K_PING => {
            return;
        }
        K_BYE => {
            // Why the friend ended: its own Disconnect, or a failure there
            // (formal/WebState/LinkResume.lean bye_reason_heard).
            rb.borrow_mut().bye_in = true;
            let gave_up = data.len() >= 2 && data[1] == 1;
            if s.borrow().started {
                peer_gone(h, if gave_up { "Couldn't reconnect" } else { "Your friend disconnected" });
            }
            return;
        }
        K_READY => {
            rb.borrow_mut().remote_ready = true;
            start_if_ready(h, s);
            return;
        }
        K_SPEED => {
            let took = press_in(data, &mut rb.borrow_mut().speed_reg, s);
            if took {
                let on = rb.borrow().speed_reg.on;
                h.remote_speed(on);
            }
            return;
        }
        K_PAUSE => {
            let took = press_in(data, &mut rb.borrow_mut().pause_reg, s);
            if took {
                let on = rb.borrow().pause_reg.on;
                h.remote_pause(on);
            }
            return;
        }
        K_HAVE_ROM => {
            {
                let mut r = rb.borrow_mut();
                r.rom_send_started = true;
                r.rom_sent = r.rom_bytes.len() as isize;
            }
            show_transfer(h.ol(), &rb);
            return;
        }
        K_NEED_ROM => {
            // Only to a friend this player agreed to connect to with another game.
            if rb.borrow().mismatch_ok {
                send_our_rom(h, s);
            } else {
                rb.borrow_mut().rom_wanted = true;
            }
            return;
        }
        K_AWAY => {
            if data.len() >= 2 {
                peer_away(h, data[1] == 1);
            }
            return;
        }
        K_HELLO => {
            if data.len() < 9 || rb.borrow().remote_hello {
                return; // one per session: a repeat would rename the friend's game
            }
            let is_host = s.borrow().is_host;
            let answers = data.len() >= HELLO_LEN;
            let differs = {
                let mut r = rb.borrow_mut();
                r.remote_rom_hash = read32(data, 5);
                if is_host != 1 {
                    r.epoch = read32(data, 1); // the host's clock
                }
                r.remote_hello = true;
                // A friend that names its whole ROM also answers for ours; both sides
                // then compare whole ROMs, an older build the first 1 MB.
                if answers {
                    r.remote_rom_id =
                        RomIdentity { len: read32(data, 9), crc: read32(data, 13), fnv: read32(data, 17) };
                    r.has_remote_rom_id = true;
                }
                if data.len() >= HELLO_BUILD_LEN {
                    r.peer_core = ((read32(data, 21) as u64) << 32) | (read32(data, 25) as u64);
                    r.peer_built = read32(data, 29);
                    r.peer_sync = (data[33] & 1) == 1;
                }
                if data.len() >= HELLO_BIOS_LEN {
                    r.peer_bios = BiosIdentity { mode: data[34], hash: read32(data, 35) };
                    r.has_peer_bios = true;
                }
                if data.len() > HELLO_BIOS_LEN {
                    let n = (data[HELLO_BIOS_LEN] as usize).min(data.len() - HELLO_BIOS_LEN - 1);
                    r.peer_title = clean_title(&data[HELLO_BIOS_LEN + 1..HELLO_BIOS_LEN + 1 + n]);
                }
                if answers { r.remote_rom_id != r.rom_id } else { r.remote_rom_hash != r.rom_hash }
            };
            if differs {
                // Nothing crosses either way until the player says yes.
                let title = {
                    let mut r = rb.borrow_mut();
                    r.need_rom = true;
                    r.mismatch_asked = true;
                    r.peer_title.clone()
                };
                h.ol().mismatch_question = Some(title);
                set_status(h.ol(), "", false);
            } else {
                send_our_state(&rb, s);
            }
        }
        K_STATE_BEGIN => {
            if data.len() < 5 {
                return;
            }
            let state_len = read32(data, 1) as isize;
            rb.borrow_mut().state_len = state_len;
            if state_len <= 0 || state_len > STATE_MAX {
                fail(h, "Your friend's game state looks invalid - try again");
                return;
            }
            rb.borrow_mut().state_buf = Vec::with_capacity(state_len as usize);
        }
        K_STATE_CHUNK => {
            let mut r = rb.borrow_mut();
            if r.state_len <= 0
                || r.state_len > STATE_MAX
                || r.state_buf.len() as isize + data.len() as isize - 1 > r.state_len
            {
                return;
            }
            r.state_buf.extend_from_slice(&data[1..]);
            if r.state_buf.len() as isize >= r.state_len {
                r.remote_state = r.state_buf.clone();
                r.has_remote_state = true;
            }
        }
        K_ROM_BEGIN => {
            if data.len() < 5 {
                return;
            }
            {
                // Only a friend whose game differs sends one, and only once.
                let r = rb.borrow();
                if !r.need_rom || r.inited || r.remote_rom_len > 0 || r.has_remote_rom {
                    return;
                }
            }
            let n = read32(data, 1) as isize;
            if n <= 0 || n > ROM_MAX {
                fail(h, "Your friend's game looks invalid - try again");
                return;
            }
            {
                let mut r = rb.borrow_mut();
                r.remote_rom_len = n;
                r.rom_buf = Vec::with_capacity(n as usize);
            }
            show_transfer(h.ol(), &rb);
        }
        K_ROM_CHUNK => {
            {
                let r = rb.borrow();
                if r.remote_rom_len <= 0
                    || r.has_remote_rom
                    || r.rom_buf.len() as isize + data.len() as isize - 1 > r.remote_rom_len
                {
                    return;
                }
            }
            rb.borrow_mut().rom_buf.extend_from_slice(&data[1..]);
            show_transfer(h.ol(), &rb);
            let complete = {
                let r = rb.borrow();
                r.rom_buf.len() as isize >= r.remote_rom_len
            };
            if complete {
                let corrupt = {
                    let r = rb.borrow();
                    fnv_head(&r.rom_buf) != r.remote_rom_hash
                        || (r.has_remote_rom_id && rom_identity(&r.rom_buf) != r.remote_rom_id)
                };
                if corrupt {
                    fail(h, "Game transfer was corrupted - try again");
                    return;
                }
                let mut r = rb.borrow_mut();
                r.remote_rom = std::mem::take(&mut r.rom_buf);
                r.has_remote_rom = true;
            }
        }
        _ => {
            return;
        }
    }
    try_init(h, s);
}

// ───────────────────────── the running session ─────────────────────────

fn log_sent(rb: &RbRef, frame: i32, bits: u16) {
    let mut r = rb.borrow_mut();
    let i = (r.sent_count % SENT_LOG_MAX) as usize;
    r.sent_frames[i] = frame;
    r.sent_bits[i] = bits;
    r.sent_count += 1;
}

fn send_input_wire(frame: i32, bits: u16, s: &SessionRef) {
    let mut rest = be32(frame as u32);
    rest.push((bits >> 8) as u8);
    rest.push((bits & 0xff) as u8);
    send(s, &msg(K_INPUT, &rest));
}

pub fn started(ol: &OnlineLink) -> bool {
    match &ol.session {
        Some(s) => s.borrow().started,
        None => false,
    }
}

/// One frame with this player's buttons and the friend's predicted ones.
/// Returns the frame simulated, or -1 when stalled at the prediction
/// window waiting for the friend.
pub fn tick(h: &mut dyn OnlineHost, local_bits: u16) -> isize {
    let s = match h.ol().session.clone() {
        Some(s) => s,
        None => return -1,
    };
    if !s.borrow().started {
        return -1;
    }
    if at_barrier(h.ol()) {
        return -1;
    }
    let frame: isize;
    let ol = h.ol();
    // A failed checkpoint load panics.
    if let Some(r) = ol.rb_gb.as_mut() {
        if r.tick_session(local_bits).expect("rollback: checkpoint load failed") == gb::RollbackStatus::Stalled {
            return -1;
        }
        frame = r.head - 1;
    } else if let Some(r) = ol.rb_gba.as_mut() {
        if r.tick_session(local_bits).expect("rollback: checkpoint load failed") == gba::RollbackStatus::Stalled {
            return -1;
        }
        frame = r.head - 1;
    } else {
        return -1;
    }
    let rb = rb_of(&s).expect("s.rb is nil");
    log_sent(&rb, frame as i32, local_bits);
    if !rb.borrow().reconnecting {
        // else resent once the friend says what it has
        send_input_wire(frame as i32, local_bits, &s);
    }
    sync_poll(h, &s);
    if is_session(h.ol(), &s) {
        resync_step(h, &s);
    }
    frame
}

/// Transfers on the emulated cable: a linked game keeps it moving.
pub fn transfers(ol: &OnlineLink) -> isize {
    if let Some(r) = ol.rb_gb.as_ref() {
        r.link.transfers as isize
    } else if let Some(r) = ol.rb_gba.as_ref() {
        r.link.transfers
    } else {
        0
    }
}

pub fn reconnecting(ol: &OnlineLink) -> bool {
    match &ol.session {
        Some(s) => match &s.borrow().rb {
            Some(rb) => rb.borrow().reconnecting,
            None => false,
        },
        None => false,
    }
}

/// Both cores' fingerprint (equal on both sides at the same confirmed
/// frame, or the link has desynced).
pub fn checksum(ol: &mut OnlineLink) -> u64 {
    if let Some(r) = ol.rb_gb.as_mut() {
        r.checksum()
    } else if let Some(r) = ol.rb_gba.as_mut() {
        r.checksum()
    } else {
        0
    }
}

pub fn confirmed(ol: &OnlineLink) -> isize {
    if let Some(r) = ol.rb_gb.as_ref() {
        r.confirmed
    } else if let Some(r) = ol.rb_gba.as_ref() {
        r.confirmed
    } else {
        -1
    }
}

pub fn head(ol: &OnlineLink) -> isize {
    if let Some(r) = ol.rb_gb.as_ref() {
        r.head
    } else if let Some(r) = ol.rb_gba.as_ref() {
        r.head
    } else {
        -1
    }
}

// ───────────────────────── sync checks ─────────────────────────
// web/netplay.js "Sync checks"; formal/WebState/LinkSync.lean. Every 120
// frames the engine fingerprints both games once that frame is final; the
// two sides' fingerprints cross (16). Different: each proposes to stop a
// second ahead (17), both stop at the later, each sends its own game's state
// there (18/19), and with the friend's in hand restarts the session from the
// two states on fresh cores, as the start builds them, and says so (20).

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncStats {
    pub checks: isize,
    pub mismatches: isize,
    pub resyncs: isize,
    pub ms: Vec<isize>,
}

pub fn sync_stats(ol: &OnlineLink) -> SyncStats {
    let mut result = SyncStats::default();
    if let Some(s) = &ol.session {
        if let Some(rb) = &s.borrow().rb {
            let r = rb.borrow();
            result = SyncStats {
                checks: r.sync_checks,
                mismatches: r.sync_mismatches,
                resyncs: r.resyncs,
                ms: r.resync_ms.clone(),
            };
        }
    }
    result
}

/// No frame past the stop frame, or past our own proposal until the
/// friend's is in. Once restarted, a new session the old stop says nothing
/// about.
pub fn at_barrier(ol: &OnlineLink) -> bool {
    let rs = match &ol.session {
        Some(s) => match &s.borrow().rb {
            Some(rb) => match &rb.borrow().resync {
                Some(rs) => rs.clone(),
                None => return false,
            },
            None => return false,
        },
        None => return false,
    };
    let rs = rs.borrow();
    if rs.applied {
        return false;
    }
    head(ol) > (if rs.target >= 0 { rs.target } else { rs.mine_t })
}

/// The session the engine is in: a re-sync's once this side has restarted.
fn session_gen(rb: &RB) -> u8 {
    match &rb.resync {
        Some(rs) if rs.borrow().applied => rs.borrow().gen_,
        _ => rb.resync_gen,
    }
}

fn keep(t: &mut OrderedTable) {
    while t.len() > SYNC_KEEP {
        let first = t.v[0].0;
        t.del(first);
    }
}

fn pop_sync(ol: &mut OnlineLink, frame: &mut isize, hash: &mut u64) -> bool {
    if let Some(r) = ol.rb_gb.as_mut() {
        if r.sync_out.len() > 0 {
            (*frame, *hash) = r.sync_out[0];
            r.sync_out.remove(0);
            return true;
        }
    } else if let Some(r) = ol.rb_gba.as_mut() {
        if r.sync_out.len() > 0 {
            (*frame, *hash) = r.sync_out[0];
            r.sync_out.remove(0);
            return true;
        }
    }
    false
}

fn resync_begin(h: &mut dyn OnlineHost, rb: &RbRef, s: &SessionRef) {
    {
        let r = rb.borrow();
        if r.resync.is_some() || !r.inited || r.reconnecting || !r.peer_sync {
            return;
        }
    }
    let gen_ = rb.borrow().resync_gen + 1;
    let mine_t = head(h.ol()) + RESYNC_MARGIN;
    let t0 = now(h);
    rb.borrow_mut().resync = Some(Rc::new(RefCell::new(Resync { gen_, mine_t, target: -1, t0, ..Default::default() })));
    let mut rest = vec![gen_];
    rest.extend(be32(mine_t as u32));
    send(s, &msg(K_RESYNC, &rest));
}

fn sync_compare(h: &mut dyn OnlineHost, rb: &RbRef, s: &SessionRef, frame: u32) {
    let (mine, theirs) = {
        let mut r = rb.borrow_mut();
        let pending = match &r.resync {
            Some(rs) => !rs.borrow().applied,
            None => false,
        };
        if !r.sync_mine.contains(frame) || !r.sync_theirs.contains(frame) || pending {
            return;
        }
        let mine = r.sync_mine.get(frame);
        let theirs = r.sync_theirs.get(frame);
        r.sync_mine.del(frame);
        r.sync_theirs.del(frame);
        r.sync_checks += 1;
        if mine == theirs {
            return;
        }
        r.sync_mismatches += 1;
        (mine, theirs)
    };
    let _ = (mine, theirs);
    log(h, &format!("online: out of sync at frame {} - re-syncing", frame));
    resync_begin(h, rb, s);
}

/// Fingerprints the engine has made final: send each, compare.
fn sync_poll(h: &mut dyn OnlineHost, s: &SessionRef) {
    let rb = match rb_of(s) {
        Some(r) => r,
        None => return,
    };
    if !rb.borrow().inited {
        return;
    }
    let mut f: isize = 0;
    let mut hh: u64 = 0;
    while pop_sync(h.ol(), &mut f, &mut hh) {
        let frame = f as u32;
        let send_it = {
            let mut r = rb.borrow_mut();
            r.sync_mine.set(frame, hh);
            keep(&mut r.sync_mine);
            if r.peer_sync && !r.reconnecting { Some(session_gen(&r)) } else { None }
        };
        if let Some(gen_) = send_it {
            let mut rest = vec![gen_];
            rest.extend(be32(frame));
            rest.extend(be32((hh >> 32) as u32));
            rest.extend(be32((hh & 0xFFFFFFFFu64) as u32));
            send(s, &msg(K_SYNC, &rest));
        }
        sync_compare(h, &rb, s, frame);
    }
}

fn dump_packed(ol: &mut OnlineLink, player: isize) -> Vec<u8> {
    if let Some(r) = ol.rb_gb.as_mut() {
        pack_state(&r.link.cores[player as usize].state_bytes(false))
    } else if let Some(r) = ol.rb_gba.as_mut() {
        pack_state(&r.link.cores[player as usize].state_bytes(false))
    } else {
        Vec::new()
    }
}

/// Several re-syncs close together: they will keep coming, so say why.
fn resync_warn(h: &mut dyn OnlineHost, rb: &RbRef) {
    let now = now(h);
    let m = {
        let mut r = rb.borrow_mut();
        let mut recent: Vec<i64> = Vec::new();
        for &t in r.resync_at.iter() {
            if now - t < RESYNC_WARN_MS {
                recent.push(t);
            }
        }
        recent.push(now);
        let n = recent.len();
        r.resync_at = recent;
        if r.resync_warned || n < RESYNC_WARN {
            return;
        }
        r.resync_warned = true;
        let mut m =
            "The link keeps drifting out of sync with your friend's game. If it goes on, report a bug.".to_string();
        if r.peer_core != 0 && CORE_ID != 0 && r.peer_core != CORE_ID {
            m = "You and your friend run different versions of dingbat's emulator, so your games keep drifting apart. "
                .to_string()
                + (if r.peer_built != 0 && BUILD_TIME != 0 {
                    if r.peer_built < BUILD_TIME {
                        "Your friend's is older: updating it keeps you in step."
                    } else {
                        "Yours is older: updating it keeps you in step."
                    }
                } else {
                    "Updating the older one keeps you in step."
                });
        }
        m
    };
    toast(h.ol(), &m);
}

/// The session again from the two states on fresh cores, as try_init
/// builds it (the web's rollback_init): every frame count starts over at 0
/// on both sides. The old cores stay until the new ones are up, so a
/// failure still ends with this player's own game.
fn resync_apply(h: &mut dyn OnlineHost, rb: &RbRef, rs: &ResyncRef, s: &SessionRef) {
    let (local_player, epoch) = {
        let r = rb.borrow();
        (r.local_player, r.epoch)
    };
    let (host, guest) = {
        let x = rs.borrow();
        let host = if local_player == 0 { x.mine.clone() } else { x.in_buf.clone() };
        let guest = if local_player == 0 { x.in_buf.clone() } else { x.mine.clone() };
        (host, guest)
    };
    let ol = h.ol();
    let (mut old_gba, mut old_gb) = (ol.rb_gba.take(), ol.rb_gb.take());
    // the old local core's wrapper passes through from now
    if let Some(r) = old_gba.as_mut() {
        r.mute_replays = false;
    }
    if let Some(r) = old_gb.as_mut() {
        r.mute_replays = false;
    }
    let paths = ol.rb_paths.clone();
    let ok = build_cores(h, &paths[0], &paths[1], local_player, epoch as i64)
        && load_core_state(h.ol(), 0, &host, epoch as i64)
        && load_core_state(h.ol(), 1, &guest, epoch as i64);
    if !ok {
        let ol = h.ol();
        unmute(ol);
        ol.rb_gba = old_gba;
        ol.rb_gb = old_gb;
        peer_gone(h, "Couldn't re-sync with your friend");
        return;
    }
    {
        let mut r = rb.borrow_mut();
        r.last_rx = -1;
        r.sent_count = 0;
        r.sync_mine.clear();
        r.sync_theirs.clear();
    }
    let gen_ = {
        let mut x = rs.borrow_mut();
        x.applied = true;
        x.mine = Vec::new();
        x.in_buf = Vec::new();
        x.gen_
    };
    send(s, &msg(K_RESYNC_READY, &[gen_]));
    if h.has_resynced() {
        h.resynced();
    }
}

fn resync_step(h: &mut dyn OnlineHost, s: &SessionRef) {
    let rb = match rb_of(s) {
        Some(r) => r,
        None => return,
    };
    let rs = match rb.borrow().resync.clone() {
        Some(rs) => rs,
        None => return,
    };
    if rs.borrow().target < 0 {
        return;
    }
    // At the stop frame with every input to it: our own game's state is final.
    let (sent, target) = {
        let x = rs.borrow();
        (x.sent, x.target)
    };
    if !sent && head(h.ol()) == target + 1 && confirmed(h.ol()) == target {
        let local_player = rb.borrow().local_player;
        let st = dump_packed(h.ol(), local_player);
        if st.len() == 0 {
            peer_gone(h, "Couldn't re-sync with your friend");
            return;
        }
        let gen_ = rs.borrow().gen_;
        rs.borrow_mut().mine = st.clone();
        let mut rest = vec![gen_];
        rest.extend(be32(st.len() as u32));
        send(s, &msg(K_RESYNC_BEGIN, &rest));
        let mut off = 0usize;
        while off < st.len() {
            let e = (off + CHUNK).min(st.len());
            send(s, &msg(K_RESYNC_CHUNK, &st[off..e]));
            off = e;
        }
        rs.borrow_mut().sent = true;
    }
    let ready = {
        let x = rs.borrow();
        x.sent && !x.applied && x.has_in && x.in_buf.len() as isize >= x.in_len
    };
    if ready {
        resync_apply(h, &rb, &rs, s);
        if !is_session(h.ol(), s) || !opt_is(&s.borrow().rb, &rb) {
            return;
        }
    }
    let (applied, friend_ready, gen_, t0) = {
        let x = rs.borrow();
        (x.applied, x.friend_ready, x.gen_, x.t0)
    };
    if applied && friend_ready {
        let ms = (now(h) - t0) as isize;
        {
            let mut r = rb.borrow_mut();
            r.resync_gen = gen_;
            r.resync = None;
            r.resyncs += 1;
            r.resync_ms.push(ms);
        }
        log(h, &format!("online: back in sync with the friend ({} ms)", ms));
        resync_warn(h, &rb);
    }
}

fn read64(d: &[u8], at: usize) -> u64 {
    ((read32(d, at) as u64) << 32) | (read32(d, at + 4) as u64)
}

fn sync_message(h: &mut dyn OnlineHost, kind: u8, data: &[u8], rb: &RbRef, s: &SessionRef) {
    match kind {
        K_SYNC => {
            if data.len() < 14 || data[1] != session_gen(&rb.borrow()) {
                return;
            }
            let frame = read32(data, 2);
            {
                let mut r = rb.borrow_mut();
                r.sync_theirs.set(frame, read64(data, 6));
                keep(&mut r.sync_theirs);
            }
            sync_compare(h, rb, s, frame);
            if !is_session(h.ol(), s) {
                return;
            }
        }
        K_RESYNC => {
            if data.len() < 6 || data[1] != rb.borrow().resync_gen + 1 {
                return;
            }
            if rb.borrow().resync.is_none() {
                resync_begin(h, rb, s);
            }
            let rs = match rb.borrow().resync.clone() {
                Some(rs) => rs,
                None => return,
            };
            let mut x = rs.borrow_mut();
            x.target = x.mine_t.max(read32(data, 2) as isize);
        }
        K_RESYNC_BEGIN => {
            let rs = rb.borrow().resync.clone();
            let rs = match rs {
                Some(rs) if data.len() >= 6 && data[1] == rs.borrow().gen_ => rs,
                _ => return,
            };
            let in_len = read32(data, 2) as isize;
            rs.borrow_mut().in_len = in_len;
            if in_len <= 0 || in_len > STATE_MAX {
                peer_gone(h, "Couldn't re-sync with your friend");
                return;
            }
            let mut x = rs.borrow_mut();
            x.in_buf = Vec::with_capacity(in_len as usize);
            x.has_in = true;
        }
        K_RESYNC_CHUNK => {
            let rs = rb.borrow().resync.clone();
            let rs = match rs {
                Some(rs) if rs.borrow().has_in => rs,
                _ => return,
            };
            let mut x = rs.borrow_mut();
            if x.in_buf.len() as isize + data.len() as isize - 1 > x.in_len {
                return;
            }
            x.in_buf.extend_from_slice(&data[1..]);
        }
        K_RESYNC_READY => {
            let rs = rb.borrow().resync.clone();
            if let Some(rs) = rs {
                if data.len() >= 2 && data[1] == rs.borrow().gen_ {
                    rs.borrow_mut().friend_ready = true;
                }
            }
        }
        _ => {}
    }
    resync_step(h, s);
}

// Tests: this side's copy of the friend's game, as it is now / set back to an
// earlier image (a divergence no input explains).
pub fn debug_remote_state(ol: &mut OnlineLink) -> Vec<u8> {
    let other = (1 - ol.rb_local) as usize;
    if let Some(r) = ol.rb_gb.as_mut() {
        r.link.cores[other].state_bytes(false)
    } else if let Some(r) = ol.rb_gba.as_mut() {
        r.link.cores[other].state_bytes(false)
    } else {
        Vec::new()
    }
}

pub fn debug_load_remote(ol: &mut OnlineLink, image: &[u8]) -> bool {
    let epoch = match &ol.session {
        Some(s) => match &s.borrow().rb {
            Some(rb) => rb.borrow().epoch as i64,
            None => 0,
        },
        None => 0,
    };
    let other = 1 - ol.rb_local;
    load_core_state(ol, other, image, epoch)
}

// ───────────────────────── away ─────────────────────────

fn peer_away(h: &mut dyn OnlineHost, on: bool) {
    if on {
        if h.ol().peer_away_at >= 0 {
            return;
        }
        let t = now(h);
        h.ol().peer_away_at = t;
        log(h, "friend switched away");
        cancel(&h.ol().away_card);
        let t = schedule(h, AWAY_CARD_DELAY, TimerFn::AwayCard);
        h.ol().away_card = Some(t);
        return;
    }
    if h.ol().peer_away_at < 0 {
        return;
    }
    let away = now(h) - h.ol().peer_away_at;
    log(h, &format!("friend back after {}", fmt_away(away)));
    clear_peer_away(h.ol());
    if away >= AWAY_TOAST_AFTER {
        toast(h.ol(), "Friend's back - link resumed");
    }
}

fn clear_peer_away(ol: &mut OnlineLink) {
    cancel(&ol.away_card);
    ol.away_card = None;
    ol.peer_away_at = -1;
    ol.peer_away_shown = false;
}

// ───────────────────────── resume ─────────────────────────
// A dropped connection needn't end the session: both games are frozen at
// the prediction limit, so the link picks up where it stopped. The host
// deals a retry code and a session id at the start; the guest echoes them.
// On a drop both rendezvous on the retry code, open a new connection and
// swap RESUME: each resends the inputs the other missed, then its pause
// and 2x state, and they play on (web "Resume" in netplay.js).

fn can_resume(ol: &OnlineLink) -> bool {
    match &ol.session {
        Some(s) => {
            let sb = s.borrow();
            sb.started
                && match &sb.rb {
                    Some(rb) => {
                        let r = rb.borrow();
                        r.resume_ok && !r.bye_in
                    }
                    None => false,
                }
        }
        None => false,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResumeState {
    pub paused: bool,
    pub double: bool,
}

/// The pause and 2x both sides take after a resume, from the two RESUMEs'
/// flags (1 away, 2 paused, 4 2x): running wins, except that a side
/// paused and away keeps both paused; slow wins. Symmetric (web
/// rbResumeState; formal/WebState/LinkResume.lean finalPause).
pub fn resume_state(mine: u8, theirs: u8) -> ResumeState {
    let paused_away = |f: u8| -> bool { (f & 3) == 3 };
    ResumeState {
        paused: (mine & theirs & 2) != 0 || paused_away(mine) || paused_away(theirs),
        double: (mine & theirs & 4) != 0,
    }
}

/// Let go of the dead or half-made connection: the server socket, the
/// pairing in flight, an adopted channel, and their timers.
fn rs_detach(rb: &RbRef, s: &SessionRef) {
    {
        let r = rb.borrow();
        cancel(&r.rs_timer);
        cancel(&r.rs_rewait);
        cancel(&r.disc_timer);
    }
    let ws = rb.borrow().rs_ws.clone();
    close_sig(&ws);
    rb.borrow_mut().rs_ws = None;
    let a = rb.borrow().rs_peer.clone();
    let b = s.borrow().peer.clone();
    {
        let mut r = rb.borrow_mut();
        r.rs_peer = None;
        r.rs_open = false;
        r.rs_sdp_in = false;
        r.rs_early = Vec::new();
    }
    s.borrow_mut().peer = None;
    s.borrow_mut().rtc_connected = false;
    close_peer(&a);
    if !opt_eq(&b, &a) {
        close_peer(&b);
    }
}

/// This attempt is over: dial again, backing off within the server's
/// rendezvous rate, until resumed or given up.
fn rs_again(h: &mut dyn OnlineHost, rb: &RbRef, s: &SessionRef, why: &str, now_: bool) {
    if !is_session(h.ol(), s) || !rb.borrow().reconnecting {
        return;
    }
    let reconnect_at = rb.borrow().reconnect_at;
    if now(h) - reconnect_at > h.ol().resume_give_up as i64 {
        peer_gone(h, "Couldn't reconnect");
        return;
    }
    log(h, &format!("redial: {}", why));
    rs_detach(rb, s);
    let attempt = rb.borrow().rs_attempt;
    let delay = if now_ { 0 } else { (2000.0 * 2.0f64.powf(attempt as f64)).min(15000.0) as isize };
    if !now_ {
        rb.borrow_mut().rs_attempt += 1;
    }
    let t = schedule(h, delay, TimerFn::RsDial { rb: rb.clone(), s: s.clone() });
    rb.borrow_mut().rs_timer = Some(t);
}

/// Stop redialing (resumed, or ending). An adopted channel stays.
fn rs_stop(ol: &mut OnlineLink, rb: &RbRef) {
    rb.borrow_mut().reconnecting = false;
    ol.reconnecting_since = -1;
    ol.reconnect_away = false;
    {
        let r = rb.borrow();
        cancel(&r.give_up);
        cancel(&r.rs_timer);
        cancel(&r.rs_rewait);
        cancel(&r.disc_timer);
    }
    let ws = rb.borrow().rs_ws.clone();
    close_sig(&ws);
    rb.borrow_mut().rs_ws = None;
    let rs_peer = rb.borrow().rs_peer.clone();
    if let Some(p) = &rs_peer {
        let other = match &ol.session {
            None => true,
            Some(s) => !opt_is(&s.borrow().peer, p),
        };
        if other {
            close_peer(&rs_peer);
        }
    }
    rb.borrow_mut().rs_peer = None;
}

fn begin_resume(h: &mut dyn OnlineHost, why: &str) {
    let s = match h.ol().session.clone() {
        Some(s) => s,
        None => return,
    };
    let rb = match rb_of(&s) {
        Some(r) => r,
        None => return,
    };
    if rb.borrow().reconnecting {
        rs_again(h, &rb, &s, why, false); // a new channel died before the friend's RESUME
        return;
    }
    let last = rb.borrow().last_msg_at;
    if now(h) - last > h.ol().resume_give_up as i64 {
        log(h, &format!("{} after a long silence - the friend has given up", why));
        peer_gone(h, "Lost the connection to your friend");
        return;
    }
    let t = now(h);
    {
        let mut r = rb.borrow_mut();
        r.reconnecting = true;
        r.rs_attempt = 0;
        r.reconnect_at = t;
    }
    let ol = h.ol();
    ol.reconnect_away = ol.peer_away_at >= 0;
    ol.reconnecting_since = rb.borrow().reconnect_at;
    mark_live(h.ol(), &rb);
    log(h, &format!("{} - redialing on the retry code", why));
    rs_detach(&rb, &s);
    cancel(&rb.borrow().give_up);
    let give_up = h.ol().resume_give_up;
    let t = schedule(h, give_up, TimerFn::GiveUp { rb: rb.clone(), s: s.clone() });
    rb.borrow_mut().give_up = Some(t);
    rs_dial(h, &rb, &s);
}

/// The connection is gone: redial if both sides can, else end. A re-sync's
/// frame counts and states don't survive a redial (the two sides may
/// already be on different sessions).
fn dropped(h: &mut dyn OnlineHost, why: &str, end_msg: &str) {
    let resyncing = match &h.ol().session {
        Some(s) => match &s.borrow().rb {
            Some(rb) => rb.borrow().resync.is_some(),
            None => false,
        },
        None => false,
    };
    if resyncing {
        peer_gone(h, "Lost the link while getting back in sync with your friend");
    } else if can_resume(h.ol()) {
        begin_resume(h, why);
    } else {
        let bye = match &h.ol().session {
            Some(s) => match &s.borrow().rb {
                Some(rb) => rb.borrow().bye_in,
                None => false,
            },
            None => false,
        };
        peer_gone(h, if bye { "Your friend disconnected" } else { end_msg });
    }
}

/// "disconnected" may recover; past the grace it redials.
fn watch_disconnected(h: &mut dyn OnlineHost, peer: &PeerRef, st: &str, s: &SessionRef) {
    let rb = match rb_of(s) {
        Some(r) => r,
        None => return,
    };
    cancel(&rb.borrow().disc_timer);
    rb.borrow_mut().disc_timer = None;
    if st != "disconnected" {
        return;
    }
    let t = schedule(h, DISCONNECTED_GRACE, TimerFn::DiscGrace { s: s.clone(), peer: peer.clone() });
    rb.borrow_mut().disc_timer = Some(t);
}

/// The new channel is open: it becomes the session's and says what this
/// side has. Inputs, pause and 2x stay held until the friend's RESUME.
fn rs_adopt(h: &mut dyn OnlineHost, rb: &RbRef, s: &SessionRef, peer: &PeerRef) {
    if opt_is(&s.borrow().peer, peer) || (opt_is(&rb.borrow().rs_peer, peer) && rb.borrow().rs_open) {
        return;
    }
    if !is_session(h.ol(), s) || !rb.borrow().reconnecting || !opt_is(&rb.borrow().rs_peer, peer) {
        close_peer(&Some(peer.clone()));
        return;
    }
    rb.borrow_mut().rs_open = true;
    cancel(&rb.borrow().rs_timer);
    s.borrow_mut().peer = Some(peer.clone());
    s.borrow_mut().rtc_connected = true;
    {
        let mut p = peer.borrow_mut();
        p.on_state = Some(PeerState::Adopted { s: s.clone() });
        p.on_closed = Some(PeerClosed::Adopted { s: s.clone() });
        p.on_low = Some(PeerLow::Wire { s: s.clone() });
    }
    let t =
        schedule(h, RESUME_ANSWER_DEADLINE, TimerFn::ResumeAnswer { rb: rb.clone(), s: s.clone(), peer: peer.clone() });
    rb.borrow_mut().rs_timer = Some(t);
    let away = if h.away() { 1u8 } else { 0u8 };
    let flags = away | (if h.paused() { 2u8 } else { 0 }) | (if h.double() { 4u8 } else { 0 });
    rb.borrow_mut().rs_flags = flags; // the friend decides from these, and so must we
    let (sid, last_rx) = {
        let r = rb.borrow();
        (r.resume_sid, r.last_rx)
    };
    let mut rest = be32(sid);
    rest.extend(be32(last_rx as u32));
    rest.push(flags);
    send(s, &msg(K_RESUME, &rest));
    log(h, &format!("redial: channel open, last input from the friend {}", last_rx));
    let early = std::mem::take(&mut rb.borrow_mut().rs_early);
    for d in early {
        rb_message(h, &d, s);
    }
}

fn rs_start_rtc(h: &mut dyn OnlineHost, rb: &RbRef, s: &SessionRef, ws: &SigRef, offerer: bool) {
    let peer = match new_peer(h.ol(), offerer) {
        Some(p) => p,
        None => {
            rs_again(h, rb, s, "no peer connection", false);
            return;
        }
    };
    {
        let mut r = rb.borrow_mut();
        r.rs_peer = Some(peer.clone());
        r.rs_open = false;
        r.rs_sdp_in = false;
    }
    cancel(&rb.borrow().rs_timer);
    let t =
        schedule(h, RESUME_PAIR_DEADLINE, TimerFn::PairDeadline { rb: rb.clone(), s: s.clone(), peer: peer.clone() });
    rb.borrow_mut().rs_timer = Some(t);
    let mut p = peer.borrow_mut();
    p.on_desc = Some(PeerSend::Sig { ws: ws.clone() });
    p.on_cand = Some(PeerSend::Sig { ws: ws.clone() });
    p.on_state = Some(PeerState::Resume { rb: rb.clone(), s: s.clone() });
    p.on_open = Some(PeerOpen::Resume { rb: rb.clone(), s: s.clone() });
    // Wired from the start: a message can land before our open.
    p.on_message = Some(PeerMessage::Resume { rb: rb.clone(), s: s.clone() });
}

/// One rendezvous on the retry code. The socket stays until the friend's
/// RESUME: leaving at our own open would make the server close the
/// friend's socket while its channel may still be opening.
fn rs_dial(h: &mut dyn OnlineHost, rb: &RbRef, s: &SessionRef) {
    if !is_session(h.ol(), s) || !rb.borrow().reconnecting {
        return;
    }
    let ws = new_sig(h.ol(), "");
    rb.borrow_mut().rs_ws = Some(ws.clone());
    {
        let mut w = ws.borrow_mut();
        w.on_open = Some(SigCb::Resume { rb: rb.clone(), s: s.clone() });
        w.on_close = Some(SigCb::Resume { rb: rb.clone(), s: s.clone() });
        w.on_message = Some(SigCb::Resume { rb: rb.clone(), s: s.clone() });
    }
    if ws.borrow().done {
        rs_again(h, rb, s, "no socket", false);
    }
}

/// The friend's RESUME: resend what it missed (from the log, in order),
/// take its state, play on. Both sides decide pause and 2x from the same
/// two RESUMEs (`resume_state`), so they agree without another message.
fn resume_in(h: &mut dyn OnlineHost, data: &[u8], rb: &RbRef, s: &SessionRef) {
    {
        let r = rb.borrow();
        if !r.reconnecting || !r.rs_open || data.len() < 10 {
            return;
        }
    }
    if read32(data, 1) != rb.borrow().resume_sid {
        peer_gone(h, "Couldn't resume the link");
        return;
    }
    let theirs = read32(data, 5) as i32;
    let flags = data[9];
    let mut gap: Vec<usize> = Vec::new();
    let first_gap_frame = {
        let r = rb.borrow();
        for n in 0.max(r.sent_count - SENT_LOG_MAX)..r.sent_count {
            let i = (n % SENT_LOG_MAX) as usize;
            if r.sent_frames[i] > theirs {
                gap.push(i);
            }
        }
        if gap.len() > 0 { Some(r.sent_frames[gap[0]]) } else { None }
    };
    if let Some(f) = first_gap_frame {
        if f > theirs + 1 {
            log(h, "the friend's gap is older than the input log");
            peer_gone(h, "Couldn't resume the link");
            return;
        }
    }
    let since = if h.ol().reconnecting_since >= 0 { h.ol().reconnecting_since } else { now(h) };
    rs_stop(h.ol(), rb);
    mark_live(h.ol(), rb);
    for &i in gap.iter() {
        let (f, b) = {
            let r = rb.borrow();
            (r.sent_frames[i], r.sent_bits[i])
        };
        send_input_wire(f, b, s);
    }
    let t = now(h);
    log(h, &format!("resumed after {} (resent {} inputs from frame {})", fmt_away(t - since), gap.len(), theirs + 1));
    toast(h.ol(), "Reconnected - link resumed");
    if (flags & 1) != 0 {
        peer_away(h, true);
    } else {
        clear_peer_away(h.ol());
    }
    let rs_flags = rb.borrow().rs_flags;
    let want = resume_state(rs_flags, flags);
    // Presses count again from this decision, which both sides hold as the
    // host's press 0.
    {
        let mut r = rb.borrow_mut();
        r.pause_reg = Press { on: want.paused, host: true, ..Default::default() };
        r.speed_reg = Press { on: want.double, host: true, ..Default::default() };
    }
    let paused = h.paused();
    if paused != ((rs_flags & 2) != 0) {
        // Paused or unpaused after our RESUME went out: newer than that
        // decision; it holds, and goes to the friend like any other.
        if paused != want.paused {
            send_pause(h.ol(), paused);
        }
    } else if paused != want.paused {
        h.remote_pause(want.paused);
    }
    if h.double() != want.double {
        h.remote_speed(want.double);
    }
}

// ───────────────────────── goodbyes ─────────────────────────

/// The signaling server's /bye, from its WebSocket URL.
fn bye_url(ol: &OnlineLink) -> String {
    let mut u = ol.signal_url.clone();
    if u.starts_with("wss://") {
        u = format!("https://{}", &u[6..]);
    } else if u.starts_with("ws://") {
        u = format!("http://{}", &u[5..]);
    }
    // No "://": 2 (a not-found -1, plus 3)
    let scheme_end = match u.find("://") {
        Some(i) => i + 3,
        None => 2,
    };
    let slash = if scheme_end <= u.len() {
        u.as_bytes()[scheme_end..].iter().position(|&c| c == b'/').map(|i| i + scheme_end)
    } else {
        None
    };
    format!(
        "{}/bye",
        match slash {
            Some(i) => &u[..i],
            None => &u[..],
        }
    )
}

fn post_bye(ol: &OnlineLink, code: &str, id: &str, why: &str) -> bool {
    https_post(&bye_url(ol), &json!({"code": code, "id": id, "why": why}).to_string()) >= 0
}

/// The session is ending here and the friend may be redialing: leave a
/// goodbye on the retry code, so it ends at once instead of after its own
/// give-up (web rbLeaveNote; formal/WebState/LinkRedial.lean).
fn leave_note(h: &mut dyn OnlineHost, rb: &RbRef, why: &str) -> bool {
    {
        let r = rb.borrow();
        if r.resume_code.len() == 0 || r.bye_in || r.note_left {
            return false;
        }
    }
    log(h, &format!("goodbye note on the retry code ({})", why));
    let code = rb.borrow().resume_code.clone();
    let page_id = h.ol().page_id.clone();
    if !post_bye(h.ol(), &code, &page_id, why) {
        return false;
    }
    rb.borrow_mut().note_left = true;
    true
}

/// At launch: the last run's session never ended here.
pub fn bye_on_relaunch(h: &mut dyn OnlineHost) {
    let live_path = h.ol().live_path.clone();
    if live_path.len() == 0 || !std::path::Path::new(&live_path).is_file() {
        return;
    }
    let j: Option<Value> = std::fs::read_to_string(&live_path).ok().and_then(|t| serde_json::from_str(&t).ok());
    clear_live(h.ol());
    let j = match j {
        Some(j) if j.is_object() => j,
        _ => return,
    };
    let code = get_str(Some(&j), "code", "");
    let id = get_str(Some(&j), "id", "");
    let at = j.get("at").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if code.len() == 0 || id.len() == 0 || epoch_time() - at >= LIVE_MAX_AGE {
        return;
    }
    log(h, "the last session never ended: goodbye note on its retry code");
    let _ = post_bye(h.ol(), &code, &id, "left");
}

/// The app is quitting: a deliberate end (BYE), so the friend mustn't
/// redial, and the goodbye note given a moment: nothing runs after this.
pub fn quitting(h: &mut dyn OnlineHost) {
    let s = match h.ol().session.clone() {
        Some(s) => s,
        None => return,
    };
    let noted = s.borrow().started
        && match rb_of(&s) {
            Some(rb) => {
                let r = rb.borrow();
                r.resume_code.len() > 0 && !r.bye_in && !r.note_left
            }
            None => false,
        };
    shutdown(h, "left");
    if noted {
        let t0 = now(h);
        let me = h.ol().link_id;
        let mut e = NetEvent::default();
        'wait: while now(h) - t0 < 1500 {
            while next_event(me, &mut e) {
                let done = matches!(e, EvHttpDone { .. });
                dispatch(h, e.clone());
                if done {
                    break 'wait;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

// ───────────────────────── endings ─────────────────────────

/// Setup failed: say why in the window, which stays up for a retry.
fn fail(h: &mut dyn OnlineHost, m: &str) {
    if started(h.ol()) {
        peer_gone(h, m);
        return;
    }
    log(h, m);
    shutdown(h, "left");
    set_status(h.ol(), m, true);
}

/// The friend is gone: this game keeps running with the cable pulled.
fn peer_gone(h: &mut dyn OnlineHost, m: &str) {
    let s = match h.ol().session.clone() {
        Some(s) => s,
        None => return,
    };
    let started = s.borrow().started;
    log(h, m);
    shutdown(h, "gave-up");
    if started {
        toast(h.ol(), &format!("{} - your game keeps running", m));
    } else {
        set_status(h.ol(), m, true);
    }
}

/// The player's Disconnect (or Cancel before linking).
pub fn disconnect(h: &mut dyn OnlineHost) {
    let started = started(h.ol());
    log(h, "disconnected by you");
    shutdown(h, "left");
    set_status(h.ol(), "", false);
    if started {
        toast(h.ol(), "Disconnected");
    }
}

/// End everything. A session that built its cores hands this player's
/// core back to the app (`ended`). `why` is the goodbye note's reason:
/// "left" unless the session failed ("gave-up").
pub fn shutdown(h: &mut dyn OnlineHost, why: &str) {
    h.ol().mismatch_question = None;
    let s = match h.ol().session.clone() {
        Some(s) => s,
        None => {
            h.ol().connecting = false;
            return;
        }
    };
    if let Some(rb) = rb_of(&s) {
        rs_stop(h.ol(), &rb);
        // A deliberate end: the friend mustn't redial. It says why.
        if s.borrow().started && !rb.borrow().bye_in {
            send(&s, &msg(K_BYE, if why == "gave-up" { &[1u8] } else { &[0u8] }));
        }
        if s.borrow().started {
            leave_note(h, &rb, why);
        }
        clear_live(h.ol());
    }
    h.ol().session = None;
    clear_peer_away(h.ol());
    cancel(&s.borrow().timer);
    cancel(&s.borrow().ping);
    let had_cores = rb_active(h.ol());
    let peer = s.borrow().peer.clone();
    close_peer(&peer);
    s.borrow_mut().peer = None;
    let ws = s.borrow().ws.clone();
    close_sig(&ws);
    s.borrow_mut().ws = None;
    cancel(&s.borrow().setup);
    s.borrow_mut().rb = None; // the ROMs and states of a setup that never started
    let ol = h.ol();
    ol.linked = false;
    ol.connecting = false;
    if had_cores {
        if s.borrow().started {
            h.ended();
        }
        if rb_active(h.ol()) {
            drop_cores(h.ol());
        }
    }
}

/// This link's network events (and the ones held for it), in arrival order;
/// see the top.
pub fn pump_network(h: &mut dyn OnlineHost) {
    let me = h.ol().link_id;
    let mut e = NetEvent::default();
    while next_event(me, &mut e) {
        dispatch(h, std::mem::take(&mut e));
    }
}

/// Once per main-loop iteration: network events, due timers, the sync
/// checks.
pub fn service(h: &mut dyn OnlineHost) {
    pump_network(h);
    run_timers(h);
    let s = h.ol().session.clone();
    if let Some(s) = s {
        if s.borrow().started {
            sync_poll(h, &s);
            if is_session(h.ol(), &s) {
                resync_step(h, &s);
            }
        }
    }
}

pub fn active(ol: &OnlineLink) -> bool {
    ol.session.is_some()
}

/// Fuzzing (crates/dingbat-tests fuzz.rs, target `link`): a session whose
/// channel has just opened, as the host or the guest, its HELLO sent. With
/// the network's stubs nothing leaves; what the friend says comes in by
/// `fuzz_message`.
#[cfg(feature = "test_harness")]
#[doc(hidden)]
pub fn fuzz_open(h: &mut dyn OnlineHost, host: bool) {
    let s: SessionRef = Rc::new(RefCell::new(Session {
        is_host: if host { 1 } else { 0 },
        rtc_connected: true,
        ..Default::default()
    }));
    // A channel that takes nothing (dc -1): a send fails as on a full one.
    let owner = h.ol().link_id;
    s.borrow_mut().peer = Some(Rc::new(RefCell::new(Peer {
        pc: -1,
        dc: -1,
        offerer: host,
        closed: false,
        owner,
        on_desc: None,
        on_cand: None,
        on_state: None,
        on_open: None,
        on_closed: None,
        on_message: None,
        on_low: None,
    })));
    h.ol().session = Some(s.clone());
    h.ol().linked = true;
    rb_connect(h, &s);
}

#[cfg(feature = "test_harness")]
thread_local! {
    static FUZZ_SENT: RefCell<Option<Vec<Vec<u8>>>> = const { RefCell::new(None) };
}

/// Fuzzing: from `on`, every message this side tries to send is kept; the
/// call returns (and clears) what was kept so far. The fuzz target's seeds
/// are a friend's genuine messages: this side's own, played back.
#[cfg(feature = "test_harness")]
#[doc(hidden)]
pub fn fuzz_sent(on: bool) -> Vec<Vec<u8>> {
    FUZZ_SENT.with(|v| {
        let kept = v.borrow_mut().take().unwrap_or_default();
        *v.borrow_mut() = if on { Some(Vec::new()) } else { None };
        kept
    })
}

/// One message from the friend on the session's channel, as it arrives.
#[cfg(feature = "test_harness")]
#[doc(hidden)]
pub fn fuzz_message(h: &mut dyn OnlineHost, data: &[u8]) {
    let s = h.ol().session.clone();
    if let Some(s) = s {
        rb_message(h, data, &s);
    }
}

/// Tests: the connection dies under a running session, as a network
/// would drop it.
pub fn debug_drop(h: &mut dyn OnlineHost) {
    if started(h.ol()) {
        dropped(h, "connection dropped (test)", "Lost the connection to your friend");
    }
}
