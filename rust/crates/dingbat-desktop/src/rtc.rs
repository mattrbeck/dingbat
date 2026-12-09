//! Port of src/dingbat/frontend/rtc.nim: the online link's network layer,
//! libdatachannel's C API (WebRTC data channels) and rtc_shim.c's event
//! queue, signaling WebSocket and goodbye POST. Everything arrives through
//! poll_event on the main loop's thread.
//!
//! PORT: the C calls are sys/rtc.rs's; built without feature `online` they
//! are its stubs (an unreachable network), where the Nim refuses to build
//! without deps/webrtc. build.rs compiles rtc_shim.c and links the library.

use crate::sys::rtc::*;
use std::cell::Cell;

// The roots the signaling server's certificate must chain to: Let's
// Encrypt's (ISRG Root X1 and X2, Root YE and YR), which issue
// signal.dingbat.gg's.
const LINK_ROOTS: &str = include_str!("../../../../src/dingbat/frontend/link_roots.pem");

dingbat_core::nim_enum! {
    /// rtc_shim.c's EV_*
    enum ShimEvent {
        seNone,
        seLocalDesc = 1, // pc: s1 sdp, s2 type
        seLocalCand,     // pc: s1 candidate, s2 mid
        seState,         // pc: a = RTC state
        seGathering,     // pc: a = gathering state
        seDataChannel,   // pc: a = the friend's channel
        seDcOpen,        // dc
        seDcClosed,      // dc
        seDcMessage,     // dc: data
        seDcLow,         // dc: buffered amount fell to the threshold
        seWsOpen,        // ws
        seWsClosed,      // ws: a = 1 if it had opened
        seWsMessage,     // ws: s1 text
        seHttpDone,      // request: a = HTTP status, 0 when it failed
    }
}
use ShimEvent::*;

/// An event from the network threads. `id` is the peer connection (Pc*),
/// data channel (Dc*), websocket (Ws*) or request (HttpDone) it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetEvent {
    EvNone { id: isize },
    EvLocalDesc { id: isize, sdp: String, desc_type: String },
    EvLocalCand { id: isize, candidate: String, mid: String },
    EvPcState { id: isize, state: isize },         // an RTC_* state
    EvPcGathering { id: isize, gathering: isize }, // RTC_GATHERING_*
    EvDataChannel { id: isize, channel: isize },   // the friend's channel
    EvDcOpen { id: isize },
    EvDcClosed { id: isize },
    EvDcMessage { id: isize, data: Vec<u8> },
    EvDcLow { id: isize }, // buffered amount fell to the threshold
    EvWsOpen { id: isize },
    EvWsClosed { id: isize, had_opened: bool },
    EvWsMessage { id: isize, text: String },
    EvHttpDone { id: isize, status: isize }, // HTTP status, 0 when it failed
}
pub use NetEvent::*;

impl Default for NetEvent {
    fn default() -> Self {
        EvNone { id: 0 }
    }
}

impl NetEvent {
    /// Nim's `e.id` (every branch has it).
    pub fn id(&self) -> isize {
        match self {
            EvNone { id }
            | EvLocalDesc { id, .. }
            | EvLocalCand { id, .. }
            | EvPcState { id, .. }
            | EvPcGathering { id, .. }
            | EvDataChannel { id, .. }
            | EvDcOpen { id }
            | EvDcClosed { id }
            | EvDcMessage { id, .. }
            | EvDcLow { id }
            | EvWsOpen { id }
            | EvWsClosed { id, .. }
            | EvWsMessage { id, .. }
            | EvHttpDone { id, .. } => *id,
        }
    }
}

pub const RTC_CONNECTED: isize = 2;
pub const RTC_DISCONNECTED: isize = 3;
pub const RTC_FAILED: isize = 4;
pub const RTC_CLOSED: isize = 5;
pub const RTC_GATHERING_COMPLETE: isize = 2;

thread_local! {
    static net_ready: Cell<bool> = const { Cell::new(false) };
}

/// Once, before any other call here. false: the roots did not parse (the
/// WebRTC side still works; every wss:// dial will fail).
pub fn net_init() -> bool {
    if net_ready.get() {
        return true;
    }
    net_ready.set(true);
    dbn_init(LINK_ROOTS, LINK_ROOTS.len() as i32) == 0
}

/// The next event from the network threads, if any.
pub fn poll_event(e: &mut NetEvent) -> bool {
    // PORT: sys::rtc::dbn_poll copies the event out and frees it
    // (dbn_event_free), so the strings and data below are already Rust's.
    let c = match dbn_poll() {
        Some(c) => c,
        None => return false,
    };
    let id = c.id as isize;
    let a = c.a as isize;
    let s1 = c.s1.unwrap_or_default();
    let s2 = c.s2.unwrap_or_default();
    *e = match ShimEvent::from_ord(c.kind as isize).expect("rtc: unknown shim event") {
        seNone => EvNone { id },
        seLocalDesc => EvLocalDesc { id, sdp: s1, desc_type: s2 },
        seLocalCand => EvLocalCand { id, candidate: s1, mid: s2 },
        seState => EvPcState { id, state: a },
        seGathering => EvPcGathering { id, gathering: a },
        seDataChannel => EvDataChannel { id, channel: a },
        seDcOpen => EvDcOpen { id },
        seDcClosed => EvDcClosed { id },
        seDcMessage => EvDcMessage { id, data: c.data },
        seDcLow => EvDcLow { id },
        seWsOpen => EvWsOpen { id },
        seWsClosed => EvWsClosed { id, had_opened: a == 1 },
        seWsMessage => EvWsMessage { id, text: s1 },
        seHttpDone => EvHttpDone { id, status: a },
    };
    true
}

/// A peer connection, every callback wired; -1 on failure.
pub fn pc_create(ice_servers: &[&str]) -> isize {
    dbn_pc_create(ice_servers, ice_servers.len() as i32) as isize
}

/// The offerer's reliable, ordered channel (it makes the offer); -1 on
/// failure.
pub fn dc_create(pc: isize, label: &str) -> isize {
    dbn_dc_create(pc as i32, label) as isize
}

pub fn set_remote_description(pc: isize, sdp: &str, typ: &str) -> bool {
    rtcSetRemoteDescription(pc as i32, sdp, typ) >= 0
}

pub fn add_remote_candidate(pc: isize, cand: &str, mid: &str) {
    if cand.len() > 0 {
        let _ = rtcAddRemoteCandidate(pc as i32, cand, if mid.len() > 0 { mid } else { "0" });
    }
}

/// One binary message; false if the channel is not open.
pub fn dc_send(dc: isize, data: &[u8]) -> bool {
    if dc < 0 || !rtcIsOpen(dc as i32) {
        return false;
    }
    rtcSendMessage(dc as i32, data, data.len() as i32) >= 0
}

pub fn dc_is_open(dc: isize) -> bool {
    dc >= 0 && rtcIsOpen(dc as i32)
}

pub fn dc_buffered(dc: isize) -> isize {
    if dc < 0 {
        0
    } else {
        0.max(rtcGetBufferedAmount(dc as i32) as isize)
    }
}

pub fn dc_set_low_threshold(dc: isize, n: isize) {
    if dc >= 0 {
        let _ = rtcSetBufferedAmountLowThreshold(dc as i32, n as i32);
    }
}

pub fn dc_free(dc: isize) {
    if dc >= 0 {
        let _ = rtcClose(dc as i32);
        let _ = rtcDelete(dc as i32);
    }
}

/// Blocks until libdatachannel has finished any callback in flight.
pub fn pc_free(pc: isize) {
    if pc >= 0 {
        let _ = rtcClosePeerConnection(pc as i32);
        let _ = rtcDeletePeerConnection(pc as i32);
    }
}

pub fn ws_open(url: &str) -> isize {
    dbn_ws_open(url) as isize
}

pub fn ws_send(ws: isize, text: &str) {
    if ws >= 0 {
        dbn_ws_send(ws as i32, text, text.len() as i32);
    }
}

/// Our own close: no evWsClosed for it.
pub fn ws_close(ws: isize) {
    if ws >= 0 {
        dbn_ws_close(ws as i32);
    }
}

pub fn https_post(url: &str, body: &str) -> isize {
    dbn_https_post(url, body) as isize
}
