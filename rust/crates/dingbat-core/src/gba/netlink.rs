//! TCP transport for the network link (src/dingbat/gba/netlink.nim): a
//! socket pump around netcore.rs, which holds all sync/stall/transfer logic.
//! This module moves bytes, waits with timeouts, simulates latency
//! (--netlink-delay-ms) and closes gracefully.
//!
//! PORT: sockets are `std::net::TcpStream`. std has no select: a wait for
//! readable bytes is a read with a timeout (`read_within`). Nim's `gba`
//! field is `core.gba` (the NetCore owns the machine, see netcore.rs); a
//! closed socket is `sock: None`. NetLinkError raises are `Err`.
// Nim: a compile error under emscripten (the wasm build talks to a browser
// bridge speaking the same linkproto wire format instead).
#![cfg(not(target_arch = "wasm32"))]
use super::*;
use crate::common::linkproto::LINK_BYE_FINISHED;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

/// A single stall longer than this means the peer is gone; give up.
const STALL_TIMEOUT_MS: isize = 30_000;
pub const HELLO_TIMEOUT_MS: isize = 30_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetLinkError {
    pub msg: String,
}

impl std::fmt::Display for NetLinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for NetLinkError {}

fn net_link_error(msg: impl Into<String>) -> NetLinkError {
    NetLinkError { msg: msg.into() }
}

pub struct NetLink {
    pub core: NetCore,
    pub sock: Option<TcpStream>,
    // Outgoing delay queue (--netlink-delay-ms); bypassed when delay_ms == 0.
    pub delay_ms: isize,
    pub outq: Vec<(Instant, Vec<u8>)>,
    // Bytes not yet accepted by the nonblocking socket. Never block in send:
    // with both sides emitting beacons, two blocking sends into full kernel
    // buffers deadlock the pair.
    pub wire_out: Vec<u8>,
    pub wire_pos: usize,
    // Kept across step_frame_for calls so a stall the UI keeps returning
    // from still ends.
    pub stall_timeout_ms: isize,
    pub stalling: bool,
    pub stall_deadline: Instant,
    pub hello_deadline: Instant, // wall time by which the peer's HELLO must arrive
}

fn after_ms(t: Instant, ms: isize) -> Instant {
    t + Duration::from_millis(ms.max(0) as u64)
}

// Accessors kept from the pre-netcore API
pub fn id(nl: &NetLink) -> isize {
    nl.core.id
}
pub fn peer_done(nl: &NetLink) -> bool {
    nl.core.peer_done
}
pub fn stalled(nl: &NetLink) -> bool {
    nl.core.stalled
}
pub fn stall_count(nl: &NetLink) -> isize {
    nl.core.stall_count
}
pub fn peer_paused(nl: &NetLink) -> bool {
    nl.core.peer_paused
}
/// PORT: Nim `mid_frame(nl)` (netcore's keeps the name).
pub fn mid_frame_net_link(nl: &NetLink) -> bool {
    mid_frame(&nl.core)
}
/// PORT: Nim `send_bye(nl, reason = LINK_BYE_FINISHED)` (netcore's keeps the name).
pub fn send_bye_net_link(nl: &mut NetLink, reason: u8) {
    send_bye(&mut nl.core, reason);
}

// ---------------- wire helpers ----------------

fn is_transient(err: &std::io::Error) -> bool {
    err.kind() == ErrorKind::WouldBlock
}

/// PORT: selectRead(timeout_ms) then recv, in one: a nonblocking read for
/// 0 ms, else a blocking read with that timeout (the socket goes back to
/// nonblocking for the sends).
fn read_within(sock: &mut TcpStream, buf: &mut [u8], timeout_ms: isize) -> std::io::Result<usize> {
    if timeout_ms <= 0 {
        return sock.read(buf);
    }
    sock.set_nonblocking(false)?;
    sock.set_read_timeout(Some(Duration::from_millis(timeout_ms as u64)))?;
    let r = sock.read(buf);
    sock.set_nonblocking(true)?;
    r
}

/// Push as much of wire_out into the socket as it will take right now.
fn try_drain(nl: &mut NetLink) -> Result<(), NetLinkError> {
    while nl.wire_pos < nl.wire_out.len() {
        let r = nl.sock.as_mut().expect("netlink: socket closed").write(&nl.wire_out[nl.wire_pos..]);
        match r {
            Ok(n) if n > 0 => nl.wire_pos += n,
            // PORT: a zero-byte send (no errno in Nim's terms) retries on the next flush.
            Ok(_) => break,
            Err(err) => {
                if err.kind() == ErrorKind::Interrupted {
                    continue;
                }
                if is_transient(&err) {
                    break; // kernel buffer full; retry on next flush
                }
                // The OS's words ("Connection reset by peer") go to the log only.
                eprintln!("NETLINK: send failed: {}", err);
                return Err(net_link_error("lost the connection to your friend"));
            }
        }
    }
    if nl.wire_pos >= nl.wire_out.len() {
        nl.wire_out.clear();
        nl.wire_pos = 0;
    } else if nl.wire_pos > 65536 {
        nl.wire_out = nl.wire_out[nl.wire_pos..].to_vec();
        nl.wire_pos = 0;
    }
    Ok(())
}

fn flush_outgoing(nl: &mut NetLink) -> Result<(), NetLinkError> {
    // The artificial delay applies to gameplay traffic only, not the handshake.
    for data in take_outgoing(&mut nl.core) {
        if nl.delay_ms <= 0 || nl.core.hello != hsDone {
            nl.wire_out.extend_from_slice(&data);
        } else {
            nl.outq.push((after_ms(Instant::now(), nl.delay_ms), data));
        }
    }
    if nl.outq.len() > 0 {
        let t = Instant::now();
        let mut i = 0;
        while i < nl.outq.len() && nl.outq[i].0 <= t {
            let d = core::mem::take(&mut nl.outq[i].1);
            nl.wire_out.extend_from_slice(&d);
            i += 1;
        }
        if i > 0 {
            nl.outq.drain(0..i);
        }
    }
    try_drain(nl)
}

// ---------------- receive pump ----------------

/// Pull whatever bytes are available into the protocol core, waiting up to
/// timeout_ms for the first byte. Returns true if anything arrived.
fn poll_socket(nl: &mut NetLink, timeout_ms: isize) -> Result<bool, NetLinkError> {
    let mut buf = [0u8; 4096];
    let r = read_within(nl.sock.as_mut().expect("netlink: socket closed"), &mut buf, timeout_ms);
    let n = match r {
        Ok(n) => n,
        Err(err) => {
            // PORT: nothing within the timeout (select <= 0) or a transient recv.
            if is_transient(&err) || err.kind() == ErrorKind::TimedOut || err.kind() == ErrorKind::Interrupted {
                return Ok(false);
            }
            eprintln!("NETLINK: recv failed: {}", err); // the OS's words: log only
            return Err(net_link_error("lost the connection to your friend"));
        }
    };
    if n == 0 {
        if nl.core.peer_done {
            return Ok(false); // orderly close after BYE
        }
        return Err(net_link_error("your friend disconnected"));
    }
    if let Err(e) = feed_net_core(&mut nl.core, &buf[..n]) {
        // A malformed stream is a broken link, not a crash: callers handle
        // NetLinkError (the peer is untrusted input).
        return Err(net_link_error(format!("bad data from your friend's game: {}", e.msg)));
    }
    Ok(true)
}

/// Service the socket once: flush delayed sends, ingest bytes (waiting up
/// to timeout_ms), flush the core's responses.
fn pump(nl: &mut NetLink, timeout_ms: isize) -> Result<(), NetLinkError> {
    flush_outgoing(nl)?;
    let _ = poll_socket(nl, timeout_ms)?;
    flush_outgoing(nl)
}

// ---------------- frame loop ----------------

/// Run the local core until a video frame completes (true) or, parked on
/// the peer, until budget_ms of wall time has passed (false; budget_ms < 0
/// waits as long as the stall clock allows). Err when the peer has been
/// silent for stall_timeout_ms, not counting time it reported itself paused.
fn advance(nl: &mut NetLink, budget_ms: isize) -> Result<bool, NetLinkError> {
    let give_up = after_ms(Instant::now(), budget_ms.max(0));
    loop {
        let r = try_advance(&mut nl.core);
        flush_outgoing(nl)?;
        match r {
            naFrame => {
                nl.stalling = false;
                return Ok(true);
            }
            naProgress => {
                nl.stalling = false;
                pump(nl, 0)?;
            }
            naStalled => {
                if !nl.stalling {
                    nl.stalling = true;
                    nl.stall_deadline = after_ms(Instant::now(), nl.stall_timeout_ms);
                }
                pump(nl, 1)?;
                let now = Instant::now();
                if nl.core.peer_paused {
                    // A paused peer is not a lost one: its stall clock starts again
                    // when it resumes.
                    nl.stall_deadline = after_ms(now, nl.stall_timeout_ms);
                }
                if now > nl.stall_deadline {
                    return Err(net_link_error(format!(
                        "stalled waiting for your friend for {}",
                        if nl.stall_timeout_ms % 1000 == 0 {
                            format!("{} s", nl.stall_timeout_ms / 1000)
                        } else {
                            format!("{} ms", nl.stall_timeout_ms)
                        }
                    )));
                }
                if budget_ms >= 0 && now >= give_up {
                    return Ok(false);
                }
            }
            naHello => {
                return Err(net_link_error(format!("link not established: {}", nl.core.hello_error)));
            }
        }
    }
}

/// Advance the local core one video frame, servicing the socket between
/// slices. When the core parks on the peer this blocks until socket traffic
/// unparks it or the stall clock runs out. For a loop that must keep
/// handling input and drawing, use step_frame_for.
/// PORT: Nim `step_frame(nl)`; the name is the machine's.
pub fn step_frame_net_link(nl: &mut NetLink) -> Result<(), NetLinkError> {
    let _ = advance(nl, -1)?;
    Ok(())
}

/// step_frame that hands back after budget_ms parked on the peer: true when
/// a frame completed, false when the core is still inside one (the next
/// call resumes it; the stall clock keeps running across calls).
pub fn step_frame_for(nl: &mut NetLink, budget_ms: isize) -> Result<bool, NetLinkError> {
    advance(nl, budget_ms)
}

/// Mirror the user's pause to the peer (CLOCK's paused bit).
/// PORT: Nim `set_paused(nl, paused)` (netcore's keeps the name).
pub fn set_paused_net_link(nl: &mut NetLink, paused: bool) -> Result<(), NetLinkError> {
    set_paused(&mut nl.core, paused);
    flush_outgoing(nl)
}

/// Service the socket without emulating (the user paused): the peer's BYE
/// or loss is still seen, and the stall clock restarts on resume.
/// PORT: Nim `idle(nl)`; the name is the scheduler's.
pub fn idle_net_link(nl: &mut NetLink) -> Result<(), NetLinkError> {
    nl.stalling = false;
    pump(nl, 0)
}

// ---------------- construction & handshake ----------------

/// Send our HELLO over a connected socket; poll_hello (once per main-loop
/// iteration) finishes the handshake. Until then the core keeps its own
/// driver and runs single-player. id 0 = listener = multi-mode unit 0.
/// allow_crc_mismatch accepts differing ROM CRCs (cross-version trades
/// such as Ruby<->Sapphire). hello_timeout_ms is wall time.
/// (Nim defaults: delay_ms = 0, allow_crc_mismatch = false,
/// hello_timeout_ms = HELLO_TIMEOUT_MS.)
/// PORT: the Err hands the machine back (the Nim caller still holds its ref).
pub fn begin_net_link(
    gba: Box<Gba>,
    sock: TcpStream,
    id: isize,
    rom_crc: u32,
    delay_ms: isize,
    allow_crc_mismatch: bool,
    hello_timeout_ms: isize,
) -> Result<NetLink, (NetLinkError, Box<Gba>)> {
    // PORT: Nim raises OSError from these two; here they are a NetLinkError.
    if let Err(e) = sock.set_nodelay(true) {
        return Err((net_link_error(e.to_string()), gba));
    }
    // Sends must never block (see wire_out); the HELLO wait is a timed read.
    if let Err(e) = sock.set_nonblocking(true) {
        return Err((net_link_error(e.to_string()), gba));
    }
    let core = new_net_core(
        gba,
        id,
        rom_crc,
        !allow_crc_mismatch,
        NETLINK_LEAD,
        NETLINK_LEAD,
        false,
        false,
    );
    let t = Instant::now();
    let mut result = NetLink {
        core,
        sock: Some(sock),
        delay_ms,
        outq: Vec::new(),
        wire_out: Vec::new(),
        wire_pos: 0,
        stall_timeout_ms: STALL_TIMEOUT_MS,
        stalling: false,
        stall_deadline: t,
        hello_deadline: after_ms(t, hello_timeout_ms),
    };
    // our HELLO
    if let Err(e) = flush_outgoing(&mut result) {
        return Err((e, result.core.gba));
    }
    Ok(result)
}

/// Service a handshake begun by begin_net_link, waiting at most wait_ms:
/// true once the peer's HELLO is accepted (the core now uses the link).
/// Err on a rejection (ours goes out as a BYE), a hang-up, or no HELLO by
/// the deadline. (Nim default: wait_ms = 0.)
pub fn poll_hello(nl: &mut NetLink, wait_ms: isize) -> Result<bool, NetLinkError> {
    if nl.core.hello == hsDone {
        return Ok(true);
    }
    flush_outgoing(nl)?;
    let _ = poll_socket(nl, wait_ms)?;
    flush_outgoing(nl)?; // BYE on rejection / first CLOCK on acceptance
    match nl.core.hello {
        hsDone => {
            run_net_core(&mut nl.core, |g| set_sio_driver(g, SioDriver { kind: SioDriverKind::Remote }));
            Ok(true)
        }
        hsFailed => Err(net_link_error(nl.core.hello_error.clone())),
        hsWait => {
            if Instant::now() > nl.hello_deadline {
                return Err(net_link_error("timed out waiting for your friend's game to answer"));
            }
            Ok(false)
        }
    }
}

/// Give up a handshake in progress: a BYE if the socket takes it at once,
/// then close. Never waits or fails; the core was never plugged in.
pub fn abandon(nl: &mut NetLink) {
    send_bye_net_link(nl, LINK_BYE_FINISHED);
    let _ = flush_outgoing(nl);
    nl.sock = None;
}

/// begin_net_link, then wait for the handshake (blocking): for callers with
/// no loop to return to, such as the test harness.
/// PORT: the Err hands the machine back, as begin_net_link's does.
pub fn new_net_link(
    gba: Box<Gba>,
    sock: TcpStream,
    id: isize,
    rom_crc: u32,
    delay_ms: isize,
    allow_crc_mismatch: bool,
    hello_timeout_ms: isize,
) -> Result<NetLink, (NetLinkError, Box<Gba>)> {
    let mut result = begin_net_link(gba, sock, id, rom_crc, delay_ms, allow_crc_mismatch, hello_timeout_ms)?;
    loop {
        match poll_hello(&mut result, 50) {
            Ok(true) => break,
            Ok(false) => {}
            Err(e) => return Err((e, result.core.gba)),
        }
    }
    Ok(result)
}

/// Flush our remaining bytes (the final BYE), half-close, then drain the
/// peer until EOF: closing with unread beacons in the kernel buffer would
/// RST the connection and the peer could lose our BYE.
pub fn close(nl: &mut NetLink) {
    let deadline = after_ms(Instant::now(), 3000);
    while (nl.outq.len() > 0 || nl.wire_pos < nl.wire_out.len() || has_outgoing(&nl.core))
        && Instant::now() < deadline
    {
        if flush_outgoing(nl).is_err() {
            nl.sock = None;
            return; // peer already gone; nothing left to flush to
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let _ = nl.sock.as_mut().expect("netlink: socket closed").shutdown(Shutdown::Write);
    while Instant::now() < deadline {
        let mut buf = [0u8; 4096];
        match read_within(nl.sock.as_mut().expect("netlink: socket closed"), &mut buf, 50) {
            Ok(0) => break, // EOF: peer gone
            Ok(_) => {}
            Err(err) => {
                if is_transient(&err) || err.kind() == ErrorKind::TimedOut || err.kind() == ErrorKind::Interrupted {
                    continue; // nothing within 50 ms
                }
                break; // error: peer gone
            }
        }
    }
    nl.sock = None;
}

/// End the link from this side: BYE, close, and unplug the core (the
/// no-cable driver; an exchange parked on the peer completes as a pulled
/// cable). Never fails: the peer may already be gone.
/// (Nim default: reason = LINK_BYE_FINISHED.)
pub fn shutdown(nl: &mut NetLink, reason: u8) {
    send_bye_net_link(nl, reason);
    if nl.sock.is_some() {
        close(nl);
    }
    run_net_core(&mut nl.core, |g| set_sio_driver(g, SioDriver { kind: SioDriverKind::Null }));
}
