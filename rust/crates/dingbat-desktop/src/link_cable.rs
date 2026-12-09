//! The Link Cable window's socket side, apart from its drawing: pairing
//! (zero-config on 127.0.0.1, manual Host/Join under Advanced), the HELLO
//! hand-off to gba/netlink.rs, and ending a link. No SDL, ImGui or GL, so
//! desktop_netlink_test drives it over real loopback sockets.
//!
//! Nothing here waits on the network: accepts, connects (one attempt per
//! LINK_PROBE_INTERVAL_MS) and the HELLO handshake (poll_hello) are all
//! polled, so the window keeps drawing and Cancel, closing it or loading a
//! game end the wait whatever the peer does.
//!
//! PORT: the core moves (rust/DESKTOP_SPLIT.md rules 3-4). `pending_gba` is
//! gone: a handshake owns its core (`pending.core.gba`, reached through
//! `pending_gba()`), and the procs that begin or drop one take the app's
//! slot `gba: &mut Option<Box<Gba>>` right after `lc` and move the core out
//! of it or back into it (back only while the slot is empty: a slot holding
//! a core again means another game was loaded, and the old core goes).
//! service_setup's Nim `gba == nil` is `gba: None`.
#![forbid(unsafe_code)]

use crate::sys::net::*;
use dingbat_core::common::linkproto::{crc32, LINK_BYE_FINISHED};
use dingbat_core::gba::{abandon, begin_net_link, poll_hello, shutdown, Gba, NetLink};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::OnceLock;
use std::time::Instant;

pub const LINK_DEFAULT_PORT: isize = 47810;
/// Auto-pairing finds another window on this machine only; the Join
/// box's address is for Advanced > Join.
pub const LINK_AUTO_HOST: &str = "127.0.0.1";
/// One connect attempt per this much wall time (~6/s).
pub const LINK_PROBE_INTERVAL_MS: isize = 150;
/// Auto-pair: refused probes before this side hosts instead (~0.5 s).
pub const LINK_AUTO_CONNECT_TRIES: isize = 3;
/// Manual Join: stop retrying a host that refuses, or never answers,
/// after this long.
pub const LINK_JOIN_GIVE_UP_MS: isize = 5000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum LinkSetup {
    /// no link setup in progress
    #[default]
    lsNone,
    /// hosting: waiting for a peer to connect
    lsListening,
    /// joining: connect attempts spread over time
    lsConnecting,
    /// connected: waiting for the peer's HELLO
    lsHandshake,
}
pub use LinkSetup::*;

pub struct LinkCable {
    pub setup: LinkSetup,
    /// Zero-config pairing: probe LINK_AUTO_HOST, failing that host,
    /// until a peer appears. `setup` still tracks the socket phase.
    pub auto: bool,
    pub auto_port: isize,         // the port auto-pairing uses (tests move it)
    pub port: i32,                // Advanced: the Host/Join port input
    pub host_buf: [u8; 64],       // Advanced: the Join address input
    pub status: String,           // last error / status line shown in the window
    pub hello_timeout_ms: isize,  // how long a handshake waits for the peer's HELLO
    pub delay_ms: isize,          // --netlink-delay-ms: simulated send latency
    pub window_prev: bool,        // the window was open last iteration
    pub server: Option<Socket>,
    pub conn: Option<Socket>,     // a connect attempt still in progress
    pub conn_ms: i64,             // when that attempt began
    pub pending: Option<NetLink>, // lsHandshake: the handshake being polled (owns the core)
    pub probes: isize,            // connect attempts since this setup began
    pub started_ms: i64,          // wall time of the first attempt
    pub next_probe_ms: i64,
}

impl Default for LinkCable {
    fn default() -> Self {
        LinkCable {
            setup: lsNone,
            auto: false,
            auto_port: 0,
            port: 0,
            host_buf: [0; 64],
            status: String::new(),
            hello_timeout_ms: 0,
            delay_ms: 0,
            window_prev: false,
            server: None,
            conn: None,
            conn_ms: 0,
            pending: None,
            probes: 0,
            started_ms: 0,
            next_probe_ms: 0,
        }
    }
}

pub fn init_link_cable() -> LinkCable {
    let mut result = LinkCable {
        auto_port: LINK_DEFAULT_PORT,
        port: LINK_DEFAULT_PORT as i32,
        hello_timeout_ms: 30_000,
        ..Default::default()
    };
    for (i, c) in LINK_AUTO_HOST.bytes().enumerate() {
        result.host_buf[i] = c;
    }
    result
}

/// Wall time for service_setup's retry pacing.
/// PORT: getMonoTime().ticks div 1_000_000: milliseconds of a monotonic
/// clock counted from its first read in this process (only differences
/// are used).
pub fn link_now_ms() -> i64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as i64
}

/// Connect attempts since this setup began.
pub fn probes(lc: &LinkCable) -> isize {
    lc.probes
}

pub fn join_host(lc: &LinkCable) -> String {
    let mut result: Vec<u8> = Vec::new();
    for &c in lc.host_buf.iter() {
        if c == 0 {
            break;
        }
        result.push(c);
    }
    String::from_utf8_lossy(&result).into_owned()
}

/// Fill the Join address box (`--connect HOST:PORT`); truncated to fit.
pub fn set_join_host(lc: &mut LinkCable, host: &str) {
    let host = host.as_bytes();
    for i in 0..lc.host_buf.len() {
        lc.host_buf[i] = if i < host.len().min(lc.host_buf.len() - 1) { host[i] } else { 0 };
    }
}

/// The core of the handshake in progress (the app's core while it pairs).
/// PORT: no Nim counterpart; Nim reaches it as `pending_gba`.
pub fn pending_gba(lc: &mut LinkCable) -> Option<&mut Gba> {
    lc.pending.as_mut().map(|nl| &mut *nl.core.gba)
}

/// PORT: an OSError's `msg`: the OS's text (strerror), without std's
/// " (os error N)".
pub fn os_error_msg(e: &io::Error) -> String {
    let s = e.to_string();
    match s.rfind(" (os error ") {
        Some(i) if s.ends_with(')') => s[..i].to_string(),
        _ => s,
    }
}

fn close_server(lc: &mut LinkCable) {
    if lc.server.is_some() {
        lc.server = None;
    }
}

fn close_conn(lc: &mut LinkCable) {
    if lc.conn.is_some() {
        lc.conn = None;
    }
}

fn drop_pending(lc: &mut LinkCable, gba: &mut Option<Box<Gba>>) {
    if let Some(mut nl) = lc.pending.take() {
        abandon(&mut nl);
        // PORT: lc.pending_gba = nil: the core goes back to the app.
        if gba.is_none() {
            *gba = Some(nl.core.gba);
        }
    }
}

pub fn cancel_setup(lc: &mut LinkCable, gba: &mut Option<Box<Gba>>) {
    close_server(lc);
    close_conn(lc);
    drop_pending(lc, gba);
    lc.setup = lsNone;
}

fn begin_connecting(lc: &mut LinkCable) {
    lc.probes = 0;
    lc.setup = lsConnecting;
}

/// Probe for an existing host on LINK_AUTO_HOST first; service_setup
/// flips to hosting if nobody answers.
pub fn auto_start(lc: &mut LinkCable, ready: bool, linked: bool) {
    if !ready || linked || lc.auto || lc.setup != lsNone {
        return;
    }
    lc.auto = true;
    begin_connecting(lc);
    lc.status = String::new();
    println!("NETLINK: auto-pair — probing {}:{}", LINK_AUTO_HOST, lc.auto_port);
}

pub fn auto_stop(lc: &mut LinkCable, gba: &mut Option<Box<Gba>>) {
    if !lc.auto {
        return;
    }
    cancel_setup(lc, gba);
    lc.auto = false;
}

fn port_ok(lc: &mut LinkCable) -> bool {
    let result = lc.port >= 1 && lc.port <= 65535;
    if !result {
        lc.status = "The port must be between 1 and 65535".to_string();
    }
    result
}

/// std/net's `newSocket(buffered = false)`: AF_INET, SOCK_STREAM, TCP.
fn new_socket() -> io::Result<Socket> {
    Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))
}

/// std/net's `bindAddr(Port(port))` (address "": 0.0.0.0). Its OSError
/// carries "address: "" port: N" as additional info.
fn bind_addr(sock: &Socket, port: isize) -> Result<(), String> {
    let addr = SocketAddr::from(([0, 0, 0, 0], port as u16));
    sock.bind(&SockAddr::from(addr))
        .map_err(|e| format!("{}\nAdditional info: address: \"\" port: {}", os_error_msg(&e), port))
}

/// Bind + listen (non-blocking); service_setup accepts the peer later.
pub fn start_host(lc: &mut LinkCable, ready: bool) {
    if !ready {
        lc.status = "Load a GBA ROM first".to_string();
        return;
    }
    if !port_ok(lc) {
        return;
    }
    let r = (|| -> Result<Socket, String> {
        let server = new_socket().map_err(|e| os_error_msg(&e))?;
        server.set_reuse_address(true).map_err(|e| os_error_msg(&e))?;
        bind_addr(&server, lc.port as isize)?;
        server.listen(SOMAXCONN).map_err(|e| os_error_msg(&e))?;
        server.set_nonblocking(true).map_err(|e| os_error_msg(&e))?;
        Ok(server)
    })();
    match r {
        Ok(server) => {
            lc.server = Some(server);
            lc.setup = lsListening;
            lc.status = String::new();
            println!("NETLINK: hosting on port {} — waiting for a peer", lc.port);
        }
        Err(msg) => {
            lc.status = format!("Couldn't host on port {}: {}", lc.port, msg);
        }
    }
}

/// Begin joining; service_setup runs the (non-freezing) connect retries.
pub fn start_join(lc: &mut LinkCable, ready: bool) {
    if !ready {
        lc.status = "Load a GBA ROM first".to_string();
        return;
    }
    if !port_ok(lc) {
        return;
    }
    begin_connecting(lc);
    lc.status = String::new();
}

/// Auto-pair host leg: bind + listen on the auto port; listener = unit 0.
/// Two windows racing must not both end up listening, so the bind has to
/// fail while another socket listens on the port. POSIX refuses that even
/// with SO_REUSEADDR (measured on macOS), and SO_REUSEADDR lets the bind
/// succeed over a finished session's TIME_WAIT (~30 s) or a live session's
/// endpoint, which otherwise block re-pairing. Windows' SO_REUSEADDR would
/// allow a second listener; SO_EXCLUSIVEADDRUSE is its "refuse" instead.
fn auto_listen(lc: &mut LinkCable) -> bool {
    let r = (|| -> Result<Socket, String> {
        let server = new_socket().map_err(|e| os_error_msg(&e))?;
        #[cfg(windows)]
        set_exclusive_addr_use(&server).map_err(|e| os_error_msg(&e))?;
        #[cfg(not(windows))]
        server.set_reuse_address(true).map_err(|e| os_error_msg(&e))?;
        bind_addr(&server, lc.auto_port)?;
        server.listen(SOMAXCONN).map_err(|e| os_error_msg(&e))?;
        server.set_nonblocking(true).map_err(|e| os_error_msg(&e))?;
        Ok(server)
    })();
    match r {
        Ok(server) => {
            lc.server = Some(server);
            lc.setup = lsListening;
            println!("NETLINK: auto-pair — hosting on port {}", lc.auto_port);
            true
        }
        // port already taken (peer is hosting); caller keeps probing it
        Err(_) => false,
    }
}

/// A peer is connected: send our HELLO and wait for theirs in lsHandshake
/// (service_setup polls). Fails (socket closed, `status` says why) with no
/// GBA core or an unreadable ROM file. Auto-pairing stops either way, so
/// the window shows the outcome rather than "Waiting to pair...".
/// PORT: `gba` is the app's slot (None = Nim nil); the core moves into the
/// handshake.
pub fn begin_handshake(lc: &mut LinkCable, sock: Socket, id: isize, gba: &mut Option<Box<Gba>>,
                       rom_path: &str) {
    lc.auto = false;
    lc.setup = lsNone;
    if gba.is_none() {
        lc.status = "Load a GBA ROM first".to_string();
        drop(sock);
        return;
    }
    // Relaxed CRC: same-ROM sessions still match exactly, and cross-version
    // link games (e.g. Ruby<->Sapphire trades) with differing CRCs link fine.
    // IOError (the ROM file moved since it was loaded) or OSError (socket
    // options): neither may end the app.
    let rom = match std::fs::read(rom_path) {
        Ok(b) => b,
        Err(_) => {
            // PORT: readFile's IOError text.
            let msg = format!("cannot open: {}", rom_path);
            println!("NETLINK: handshake failed: {}", msg);
            lc.status = format!("Handshake failed: {}", msg);
            drop(sock);
            return;
        }
    };
    let core = gba.take().unwrap();
    match begin_net_link(core, TcpStream::from(sock), id, crc32(&rom), lc.delay_ms, true,
                         lc.hello_timeout_ms) {
        Ok(nl) => lc.pending = Some(nl),
        Err(e) => {
            // PORT: begin_net_link consumed the core and returns none on
            // failure (socket options, the HELLO's send), so the app's core
            // is lost here; the Nim app keeps it.
            println!("NETLINK: handshake failed: {}", e.msg);
            lc.status = format!("Handshake failed: {}", e.msg);
            return;
        }
    }
    lc.setup = lsHandshake;
    lc.status = String::new();
    println!("NETLINK: connected as unit {} — waiting for the peer's HELLO", id);
}

/// lsHandshake, once per iteration, never waiting: the new link once the
/// peer's HELLO is in; None while waiting, or on failure (rejected, peer
/// hung up, hello_timeout_ms passed) with `status` saying why.
fn poll_handshake(lc: &mut LinkCable, gba: &mut Option<Box<Gba>>) -> Option<NetLink> {
    if lc.setup != lsHandshake {
        return None;
    }
    let nl = lc.pending.as_mut().unwrap();
    match poll_hello(nl, 0) {
        Ok(false) => return None,
        Ok(true) => {}
        Err(e) => {
            println!("NETLINK: handshake failed: {}", e.msg);
            lc.status = format!("Handshake failed: {}", e.msg);
            drop_pending(lc, gba);
            lc.setup = lsNone;
            return None;
        }
    }
    let nl = lc.pending.take().unwrap();
    lc.setup = lsNone;
    let id = dingbat_core::gba::id(&nl);
    println!("NETLINK: linked as unit {}{}{}", id,
             if id == 0 { " (host)" } else { " (guest)" },
             if lc.delay_ms > 0 { format!(", +{} ms send delay", lc.delay_ms) } else { String::new() });
    lc.status = format!("Linked as {}", if id == 0 { "host (unit 0)" } else { "guest (unit 1)" });
    Some(nl)
}

/// A non-blocking connect: 1 connected, -1 failed, 0 still in progress.
fn connect_state(sock: &Socket) -> isize {
    if select_write(sock, 0) > 0 {
        // PORT: getSockOptInt(SO_ERROR) == 0; a failing getsockopt (Nim
        // raises) counts as failed.
        return if matches!(sock.take_error(), Ok(None)) { 1 } else { -1 };
    }
    #[cfg(windows)]
    {
        // Windows reports a failed connect in the exception set, not as writable.
        if select_except(sock, 0) > 0 {
            return -1;
        }
    }
    0
}

/// std/net's `connect(host, port, timeout)` steps: Ok(true) connected,
/// Ok(false) for TimeoutError (left non-blocking, in progress), Err for
/// OSError.
fn connect_timeout(sock: &Socket, host: &str, port: isize, timeout: i32) -> io::Result<bool> {
    sock.set_nonblocking(true)?;
    // connectAsync: getAddrInfo(name, port, AF_INET), then each address.
    let addrs: Vec<SocketAddr> = (host, port as u16).to_socket_addrs()?.filter(|a| a.is_ipv4()).collect();
    let mut success = false;
    let mut last_error = io::Error::other("unknown OS error");
    for a in addrs.iter() {
        match sock.connect(&SockAddr::from(*a)) {
            Ok(()) => {
                success = true;
                break;
            }
            Err(e) => {
                if connect_in_progress(&e) {
                    success = true;
                    break;
                }
                last_error = e;
            }
        }
    }
    if !success {
        return Err(last_error);
    }
    if timeout_write(sock, timeout) != 1 {
        return Ok(false);
    }
    if let Some(e) = sock.take_error()? {
        return Err(e);
    }
    sock.set_nonblocking(false)?;
    Ok(true)
}

/// Begin a connect that never waits: the socket and its connect_state.
fn start_connect(host: &str, port: isize) -> (Option<Socket>, isize) {
    // PORT: newSocket's OSError (outside the Nim's try) fails the attempt.
    let sock = match new_socket() {
        Ok(s) => s,
        Err(_) => return (None, -1),
    };
    // timeout 0: std/net starts the connect non-blocking and raises
    // TimeoutError if it has not finished at once, leaving it in progress.
    match connect_timeout(&sock, host, port, 0) {
        Ok(true) => (Some(sock), 1),
        Ok(false) => (Some(sock), 0),
        Err(_) => {
            drop(sock);
            (None, -1)
        }
    }
}

/// Per main-loop iteration: poll the pending accept, connect or handshake,
/// or start the next connect attempt when one is due. Returns the new link
/// when a peer paired. Never waits on the network.
/// PORT: `gba` None is the Nim nil; Some is the app's slot.
pub fn service_setup(lc: &mut LinkCable, gba: Option<&mut Option<Box<Gba>>>, rom_path: &str,
                     now_ms: i64) -> Option<NetLink> {
    let gba = match gba {
        Some(g) => g,
        None => {
            if lc.setup != lsNone {
                // Setup outlived its GBA game: nothing can be linked any more.
                let mut none = None;
                auto_stop(lc, &mut none);
                cancel_setup(lc, &mut none);
            }
            return None;
        }
    };
    match lc.setup {
        lsListening => {
            if select_read(lc.server.as_ref().unwrap(), 0) <= 0 {
                return None;
            }
            let sock = match lc.server.as_ref().unwrap().accept() {
                Ok((s, _)) => s,
                Err(e) => {
                    close_server(lc);
                    if lc.auto {
                        // Fall back to probing for a peer instead of surfacing an error.
                        begin_connecting(lc);
                    } else {
                        lc.status = format!("Accept failed: {}", os_error_msg(&e));
                        lc.setup = lsNone;
                    }
                    return None;
                }
            };
            close_server(lc);
            begin_handshake(lc, sock, 0, gba, rom_path);
            poll_handshake(lc, gba)
        }
        lsConnecting => {
            if lc.probes == 0 && lc.conn.is_none() {
                lc.started_ms = now_ms;
                lc.next_probe_ms = now_ms;
            }
            let host = if lc.auto { LINK_AUTO_HOST.to_string() } else { join_host(lc) };
            let port = if lc.auto { lc.auto_port } else { lc.port as isize };
            if !lc.auto && lc.probes > 0 && now_ms - lc.started_ms >= LINK_JOIN_GIVE_UP_MS as i64 {
                // Refused throughout, or an attempt still unanswered (a host that
                // drops SYNs would hold a blocking connect for over a minute).
                close_conn(lc);
                lc.status = format!("Couldn't reach {}:{}", host, port);
                lc.setup = lsNone;
                return None;
            }
            let mut state: isize;
            if lc.conn.is_some() {
                state = connect_state(lc.conn.as_ref().unwrap());
                if state == 0 && lc.auto && now_ms - lc.conn_ms >= LINK_PROBE_INTERVAL_MS as i64 {
                    state = -1; // 127.0.0.1 answers at once: a silent probe found nobody
                }
                if state == 0 {
                    return None;
                }
            } else {
                if now_ms < lc.next_probe_ms {
                    return None;
                }
                lc.next_probe_ms = now_ms + LINK_PROBE_INTERVAL_MS as i64;
                lc.probes += 1;
                (lc.conn, state) = start_connect(&host, port);
                lc.conn_ms = now_ms;
                if state == 0 {
                    return None;
                }
            }
            if state < 0 {
                close_conn(lc);
                if lc.auto && lc.probes >= LINK_AUTO_CONNECT_TRIES {
                    // No host answered: become the host. If the bind fails (a peer took
                    // the port first, or a simultaneous start), keep probing that peer.
                    if !auto_listen(lc) {
                        lc.probes = 0;
                    }
                }
                return None;
            }
            let sock = lc.conn.take().unwrap();
            begin_handshake(lc, sock, 1, gba, rom_path);
            poll_handshake(lc, gba)
        }
        lsHandshake => {
            if gba.is_some() {
                // Another game under the handshake: it would link the wrong core.
                cancel_setup(lc, gba);
                return None;
            }
            poll_handshake(lc, gba)
        }
        lsNone => None,
    }
}

/// Drive pairing off the Link Cable window: opening it starts auto-pairing
/// (nothing else in progress); while it is closed nothing hosts or joins,
/// so a peer can't link to a window nobody is looking at.
pub fn update_auto(lc: &mut LinkCable, gba: &mut Option<Box<Gba>>, window: bool, ready: bool,
                   linked: bool) {
    if window && !lc.window_prev {
        if ready && !linked && lc.setup == lsNone {
            auto_start(lc, ready, linked);
        }
    } else if !window {
        auto_stop(lc, gba);
        cancel_setup(lc, gba);
    }
    lc.window_prev = window;
}

/// End the link: BYE to the peer, close, unplug the core. `why` (empty for
/// the user's own Disconnect) becomes the window's "Link ended" line.
/// PORT: the core comes back to the app's slot `gba`. (Nim default: why = "".)
pub fn teardown(lc: &mut LinkCable, gba: &mut Option<Box<Gba>>, nl: &mut Option<NetLink>, why: &str) {
    if nl.is_none() {
        return;
    }
    shutdown(nl.as_mut().unwrap(), LINK_BYE_FINISHED);
    let n = nl.take().unwrap();
    if gba.is_none() {
        *gba = Some(n.core.gba);
    }
    lc.status = if why.len() > 0 { format!("Link ended: {}", why) } else { String::new() };
}

/// Nim's strutils.parseInt: an optional sign, digits ('_' allowed after a
/// digit), nothing else; None for ValueError (also on overflow).
pub fn nim_parse_int(s: &str) -> Option<i64> {
    let s = s.as_bytes();
    let mut sign: i64 = -1;
    let mut i = 0;
    if i < s.len() {
        if s[i] == b'+' {
            i += 1;
        } else if s[i] == b'-' {
            i += 1;
            sign = 1;
        }
    }
    if !(i < s.len() && s[i].is_ascii_digit()) {
        return None;
    }
    let mut b: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        let c = (s[i] - b'0') as i64;
        if b >= (i64::MIN + c) / 10 {
            b = b * 10 - c;
        } else {
            return None;
        }
        i += 1;
        while i < s.len() && s[i] == b'_' {
            i += 1;
        }
    }
    if sign == -1 && b == i64::MIN {
        return None;
    }
    if i != s.len() {
        return None;
    }
    Some(b * sign)
}

/// `--connect HOST:PORT`. ok = false for a missing colon or a port that is
/// not a number in 1..65535.
pub fn parse_host_port(s: &str) -> (String, isize, bool) {
    let mut result = (String::new(), 0isize, false);
    let colon = match s.rfind(':') {
        Some(c) => c,
        None => return result,
    };
    if let Some(port) = nim_parse_int(&s[colon + 1..]) {
        if port >= 1 && port <= 65535 {
            result = (s[..colon].to_string(), port as isize, true);
        }
    }
    result
}

/// `--listen PORT` / `--connect HOST:PORT`: Advanced > Host / Join begun
/// before the main loop, which services it. true: open the window on the
/// status.
pub fn start_cli(lc: &mut LinkCable, listen_port: isize, connect_to: &str, ready: bool) -> bool {
    if !ready {
        println!("NETLINK: link mode needs a GBA ROM; continuing single-player");
        return false;
    }
    if listen_port > 0 {
        lc.port = listen_port.min(65536) as i32; // port_ok refuses > 65535
        start_host(lc, true);
    } else {
        let (host, port, ok) = parse_host_port(connect_to);
        if !ok {
            println!("NETLINK: --connect wants HOST:PORT, got {}", connect_to);
            lc.status = format!("--connect wants HOST:PORT, got {}", connect_to);
        } else {
            set_join_host(lc, &host);
            lc.port = port as i32;
            println!("NETLINK: joining {}", connect_to);
            start_join(lc, true);
        }
    }
    true
}
