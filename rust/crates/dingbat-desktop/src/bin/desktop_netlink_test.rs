//! The desktop Link Cable over real loopback sockets
//! (link_cable.rs, dingbat-core gba/netlink.rs), with a scripted peer: a raw
//! socket speaking linkproto, so each case controls exactly what the other
//! side sends. Guards tools/formal/DESKTOP-FINDINGS.md 7, 8, 11, 20, 21, the
//! Low link items, and that nothing in pairing waits on the network
//! (--listen, the HELLO handshake, a connect). No GUI; linktest.gba is the
//! core. Port of tests/desktop_netlink_test.nim; run from the repo root.
//!
//! PORT: the core moves into the handshake and the link and comes back on
//! cancel / failure / teardown (link_cable.rs): each Nim `gba` is a slot
//! `Option<Box<Gba>>`, read through the link (`nl.core.gba`) or the pending
//! handshake (`pending_gba`) while they hold it.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::linkproto::{
    LINK_CLOCK_PAUSED, LINK_MODE_MULTI, LINK_MODE_NORMAL8, LINK_SYSTEM_GBA, LinkDecoder, LinkMsg, LinkMsgType,
    MsgClock, encode_clock, encode_hello, feed, kind, lmBye, lmHello, next,
};
use dingbat_core::gba::{
    Gba, NetLink, SioDriverKind, id, new_gba, peer_paused, post_init, run_until_frame, set_paused_net_link, stalled,
    step_frame_for,
};
use dingbat_desktop::link_cable::*;
use dingbat_desktop::sys::net::{SOMAXCONN, select_read};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

fn check(failures: &mut isize, cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}", msg);
        *failures += 1;
    }
}

const ROM: &str = "tests/roms/linktest.gba";
// Ports away from LINK_DEFAULT_PORT, so a running dingbat is not disturbed.
const BASE_PORT: isize = 47930;

fn new_core() -> Box<Gba> {
    let mut result = new_gba("", ROM, false, true, false).unwrap();
    post_init(&mut result).unwrap();
    result
}

fn ms_since(t: Instant) -> i64 {
    t.elapsed().as_millis() as i64
}

fn is_remote(g: &Gba) -> bool {
    g.serial.driver.as_ref().map_or(false, |d| d.kind == SioDriverKind::Remote)
}

fn loopback(port: isize) -> SockAddr {
    SockAddr::from(SocketAddr::from(([127, 0, 0, 1], port as u16)))
}

/// newSocket + OptReuseAddr + bindAddr(Port(port)) (0.0.0.0) + listen.
fn listen_reuse(port: isize, backlog: i32) -> std::io::Result<Socket> {
    let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    s.set_reuse_address(true)?;
    s.bind(&SockAddr::from(SocketAddr::from(([0, 0, 0, 0], port as u16))))?;
    s.listen(backlog)?;
    Ok(s)
}

/// newSocket + a blocking connect to 127.0.0.1.
fn connect_sock(port: isize) -> Socket {
    let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).unwrap();
    s.connect(&loopback(port)).unwrap();
    s
}

// ---- the scripted peer ----

struct Peer {
    sock: TcpStream,
    dec: LinkDecoder,
}

fn send(p: &mut Peer, data: &[u8]) {
    p.sock.write_all(data).unwrap();
}

fn hello(p: &mut Peer) {
    send(p, &encode_hello(LINK_SYSTEM_GBA, 1, 0));
}

/// (Nim defaults: mode = LINK_MODE_NORMAL8, flags = 0.)
fn clock(p: &mut Peer, clock: i64, mode: u8, flags: u8) {
    send(p, &encode_clock(clock, mode, flags));
}

/// Everything the peer received within wait_ms (stops early at EOF).
fn read_msgs(p: &mut Peer, wait_ms: i64) -> Vec<LinkMsg> {
    let mut result = Vec::new();
    let t0 = Instant::now();
    while ms_since(t0) < wait_ms {
        if select_read(&p.sock, 10) <= 0 {
            continue;
        }
        let mut buf = [0u8; 4096];
        let n = match p.sock.read(&mut buf) {
            Ok(n) => n as isize,
            Err(_) => -1,
        };
        if n <= 0 {
            break;
        }
        feed(&mut p.dec, &buf[..n as usize]);
    }
    let mut m = LinkMsg::default();
    while next(&mut p.dec, &mut m).unwrap() {
        result.push(m);
    }
    result
}

fn connect_peer(port: isize) -> Peer {
    Peer { sock: TcpStream::from(connect_sock(port)), dec: LinkDecoder::default() }
}

/// `lc` hosts on `port`; the peer connects and sends its HELLO, and lc
/// accepts and finishes the handshake over the next few iterations.
fn host_and_pair(lc: &mut LinkCable, gba: &mut Option<Box<Gba>>, port: isize) -> (Option<NetLink>, Peer) {
    lc.port = port as i32;
    start_host(lc, true);
    let mut peer = connect_peer(port);
    hello(&mut peer);
    let mut nl: Option<NetLink> = None;
    let t0 = Instant::now();
    while nl.is_none() && ms_since(t0) < 2000 {
        nl = service_setup(lc, Some(gba), ROM, link_now_ms());
    }
    (nl, peer)
}

fn silent_listener(port: isize) -> Socket {
    // A host that accepts (the kernel does) but never says HELLO.
    listen_reuse(port, SOMAXCONN).unwrap()
}

fn join(lc: &mut LinkCable, port: isize) {
    set_join_host(lc, "127.0.0.1");
    lc.port = port as i32;
    start_join(lc, true);
}

fn kinds_str(kinds: &[LinkMsgType]) -> String {
    format!("@[{}]", kinds.iter().map(|k| format!("{:?}", k)).collect::<Vec<_>>().join(", "))
}

fn main() {
    let mut failures: isize = 0;
    let f = &mut failures;

    // ---- 8: a malformed frame after the handshake ----
    {
        println!("8: a malformed frame from the peer ends the link, not the app");
        let mut lc = init_link_cable();
        let mut gba = Some(new_core());
        let (mut nl, mut peer) = host_and_pair(&mut lc, &mut gba, BASE_PORT);
        check(f, nl.is_some(), "paired with the scripted peer");
        send(&mut peer, b"\x00\x00\x00\x00"); // payload length 0: not a legal frame
        let mut raised = String::new();
        for _ in 0..200 {
            if let Err(e) = step_frame_for(nl.as_mut().unwrap(), 20) {
                raised = format!("NetLinkError: {}", e.msg);
                break;
            }
        }
        check(
            f,
            raised.starts_with("NetLinkError"),
            &format!("the bad frame raises NetLinkError, which the main loop catches (got {})", raised),
        );
        teardown(&mut lc, &mut gba, &mut nl, "test");
        drop(peer);
    }

    // ---- 11: a paused peer is not a lost one; waiting never blocks the loop ----
    {
        println!("11: pausing freezes neither window, and never times the link out");
        let mut lc = init_link_cable();
        let mut gba = Some(new_core());
        let (mut nl, mut peer) = host_and_pair(&mut lc, &mut gba, BASE_PORT + 1);
        check(f, nl.is_some(), "paired with the scripted peer");
        // The peer's clock stays at 0: a frame waiting on it hands back to the
        // loop (input, drawing) instead of blocking until the stall clock ends.
        clock(&mut peer, 0, LINK_MODE_NORMAL8, 0);
        nl.as_mut().unwrap().stall_timeout_ms = 2000;
        let mut worst = 0i64;
        let mut lost = false;
        let mut c0 = Instant::now();
        for _ in 0..5 {
            c0 = Instant::now();
            if step_frame_for(nl.as_mut().unwrap(), 20).is_err() {
                lost = true;
                worst = worst.max(ms_since(c0));
                break;
            }
            worst = worst.max(ms_since(c0));
        }
        check(
            f,
            !lost && worst < 200,
            &format!("a stalled frame hands back to the loop (longest call {} ms, budget 20)", worst),
        );
        // Now it says it paused. (Skipped if the frame blocks: that would hang.)
        nl.as_mut().unwrap().stall_timeout_ms = 300;
        clock(&mut peer, 0, LINK_MODE_NORMAL8, LINK_CLOCK_PAUSED);
        let t0 = Instant::now();
        while worst < 200 && ms_since(t0) < 1000 {
            if step_frame_for(nl.as_mut().unwrap(), 20).is_err() {
                lost = true;
                break;
            }
        }
        check(f, !lost, "a peer paused for 1 s (over 3x the stall timeout) keeps the link");
        check(f, peer_paused(nl.as_ref().unwrap()), "the window can say your friend paused");
        // The peer resumes but never advances: now it is a lost peer.
        clock(&mut peer, 0, LINK_MODE_NORMAL8, 0);
        let t1 = Instant::now();
        while ms_since(t1) < 3000 {
            if step_frame_for(nl.as_mut().unwrap(), 20).is_err() {
                lost = true;
                break;
            }
        }
        check(
            f,
            lost && ms_since(t1) < 2000,
            &format!("a resumed peer that stops answering still times out ({} ms)", ms_since(t1)),
        );
        let _ = read_msgs(&mut peer, 50); // drain what the host sent so far
        // This side's pause reaches the peer as CLOCK's paused bit.
        let mut gba2 = Some(new_core());
        let (mut nl2, mut peer2) = host_and_pair(&mut lc, &mut gba2, BASE_PORT + 2);
        let _ = read_msgs(&mut peer2, 100);
        set_paused_net_link(nl2.as_mut().unwrap(), true).unwrap();
        let mut got_paused = false;
        for m in read_msgs(&mut peer2, 200) {
            if let MsgClock(c) = m {
                if (c.flags & LINK_CLOCK_PAUSED) != 0 {
                    got_paused = true;
                }
            }
        }
        check(f, got_paused, "pausing sends a CLOCK with the paused bit");
        set_paused_net_link(nl2.as_mut().unwrap(), false).unwrap();
        let mut got_resumed = false;
        for m in read_msgs(&mut peer2, 200) {
            if let MsgClock(c) = m {
                if (c.flags & LINK_CLOCK_PAUSED) == 0 {
                    got_resumed = true;
                }
            }
        }
        check(f, got_resumed, "resuming sends a CLOCK without it");
        teardown(&mut lc, &mut gba, &mut nl, "");
        teardown(&mut lc, &mut gba2, &mut nl2, "");
        drop(peer);
        drop(peer2);
    }

    // ---- 20: an exchange parked on a lost peer completes; BYE is sent ----
    {
        println!("20: ending the link mid-exchange unplugs the cable cleanly");
        let mut lc = init_link_cable();
        let mut gba = Some(new_core());
        let (mut nl, mut peer) = host_and_pair(&mut lc, &mut gba, BASE_PORT + 3);
        check(f, nl.is_some(), "paired with the scripted peer");
        // The peer is in multi mode and far ahead (no lead stall), and never
        // answers a TRANSFER: the parent's first round parks at S+D.
        clock(&mut peer, i32::MAX as i64, LINK_MODE_MULTI, 0);
        let t0 = Instant::now();
        while ms_since(t0) < 3000 {
            if !step_frame_for(nl.as_mut().unwrap(), 20).unwrap() && stalled(nl.as_ref().unwrap()) {
                break;
            }
        }
        let busy_before = (nl.as_ref().unwrap().core.gba.serial.siocnt & 0x80) != 0;
        check(
            f,
            stalled(nl.as_ref().unwrap()) && busy_before,
            "the parent's transfer is parked waiting for the REPLY (SIOCNT busy)",
        );
        teardown(&mut lc, &mut gba, &mut nl, "lost the connection to your friend");
        check(f, nl.is_none(), "the link is gone");
        check(
            f,
            gba.as_ref().map_or(false, |g| (g.serial.siocnt & 0x80) == 0),
            "the parked transfer completed as a pulled cable (SIOCNT not busy)",
        );
        check(f, lc.status.starts_with("Link ended: "), &format!("the window says the link ended ({})", lc.status));
        let mut got_bye = false;
        for m in read_msgs(&mut peer, 200) {
            if kind(&m) == lmBye {
                got_bye = true;
            }
        }
        check(f, got_bye, "the peer got a BYE");
        drop(peer);
    }

    // ---- 7 and the ROM-file case: begin_handshake refuses rather than crash ----
    {
        println!("7: begin_handshake with no GBA core, or the ROM file gone");
        let mut lc = init_link_cable();
        let server = listen_reuse(BASE_PORT + 4, SOMAXCONN).unwrap();
        let a = connect_sock(BASE_PORT + 4);
        let (b, _) = server.accept().unwrap();
        lc.auto = true;
        begin_handshake(&mut lc, a, 1, &mut None, ROM);
        check(
            f,
            lc.setup == lsNone && service_setup(&mut lc, None, ROM, 0).is_none(),
            "no GBA core (a GB game is loaded): refused, no crash",
        );
        check(f, !lc.auto, "auto-pairing stopped, so the window shows why");
        drop(b);
        let c = connect_sock(BASE_PORT + 4);
        let (d, _) = server.accept().unwrap();
        begin_handshake(&mut lc, c, 1, &mut Some(new_core()), "/nonexistent/moved.gba");
        check(
            f,
            lc.setup == lsNone && lc.status.starts_with("Handshake failed"),
            "ROM file moved away: refused with a status line, no crash",
        );
        drop(d);
        drop(server);
        // Setup that outlives its GBA game is dropped, not handed a nil core.
        let mut lc2 = init_link_cable();
        lc2.port = (BASE_PORT + 5) as i32;
        start_host(&mut lc2, true);
        let mut e = connect_peer(BASE_PORT + 5);
        hello(&mut e);
        check(
            f,
            service_setup(&mut lc2, None, "", 0).is_none() && lc2.setup == lsNone,
            "a pending Host with a GB game loaded is cancelled",
        );
        drop(e);
    }

    // ---- 21: retries count wall time, not loop iterations ----
    {
        println!("21: connect retries are paced by wall time");
        let mut lc = init_link_cable();
        lc.port = (BASE_PORT + 6) as i32; // nothing listens here
        start_join(&mut lc, true);
        let mut gba = Some(new_core());
        for _ in 0..1000 {
            let _ = service_setup(&mut lc, Some(&mut gba), ROM, 0);
        }
        check(
            f,
            probes(&lc) == 1,
            &format!("1000 iterations in the same millisecond make one attempt ({})", probes(&lc)),
        );
        check(f, lc.setup == lsConnecting, "and a Join is still trying");
        let _ = service_setup(&mut lc, Some(&mut gba), ROM, LINK_PROBE_INTERVAL_MS as i64 - 1);
        let _ = service_setup(&mut lc, Some(&mut gba), ROM, LINK_PROBE_INTERVAL_MS as i64);
        #[cfg(windows)]
        {
            // Windows retries a refused localhost connect for about 2 s before
            // reporting it, so the first attempt may still be in flight here: the
            // pacing law is "no more than one attempt per interval".
            check(
                f,
                (1..=2).contains(&probes(&lc)),
                &format!("the next attempt waits LINK_PROBE_INTERVAL_MS ({})", probes(&lc)),
            );
        }
        #[cfg(not(windows))]
        check(f, probes(&lc) == 2, "the next attempt waits LINK_PROBE_INTERVAL_MS");
        let _ = service_setup(&mut lc, Some(&mut gba), ROM, LINK_JOIN_GIVE_UP_MS as i64 - 1);
        check(f, lc.setup == lsConnecting, "Join keeps trying for its five seconds");
        let _ = service_setup(&mut lc, Some(&mut gba), ROM, LINK_JOIN_GIVE_UP_MS as i64);
        check(f, lc.setup == lsNone && lc.status.starts_with("Couldn't reach"), "and then gives up with a status line");
        // Auto-pair: three refused probes (~0.5 s), then host.
        let mut la = init_link_cable();
        la.auto_port = BASE_PORT + 7;
        auto_start(&mut la, true, false);
        let mut t = 0i64;
        for _ in 0..100 {
            let _ = service_setup(&mut la, Some(&mut gba), ROM, t);
        }
        check(f, la.setup == lsConnecting, "auto-pair does not host after 100 same-ms iterations");
        while la.setup == lsConnecting && t < 2000 {
            t += 10;
            let _ = service_setup(&mut la, Some(&mut gba), ROM, t);
        }
        check(
            f,
            la.setup == lsListening && t >= 2 * LINK_PROBE_INTERVAL_MS as i64,
            &format!("auto-pair hosts after {} probes ({} ms)", LINK_AUTO_CONNECT_TRIES, t),
        );
        auto_stop(&mut la, &mut gba);
    }

    // ---- Low: auto probes 127.0.0.1; a failed auto handshake is shown ----
    {
        println!("Low: auto-pair probes 127.0.0.1 and reports a failed handshake");
        let listener = listen_reuse(BASE_PORT + 8, SOMAXCONN).unwrap();
        let mut lc = init_link_cable();
        lc.auto_port = BASE_PORT + 8;
        lc.hello_timeout_ms = 300;
        const typed: &str = "256.1.1.1"; // what an earlier Join left in the box
        for (i, c) in typed.bytes().enumerate() {
            lc.host_buf[i] = c;
        }
        update_auto(&mut lc, &mut None, true, true, false);
        check(f, lc.auto && lc.setup == lsConnecting, "opening the window starts auto-pairing");
        // The listener never sends HELLO: the handshake times out.
        let mut gba = Some(new_core());
        let mut nl: Option<NetLink> = None;
        let t0 = Instant::now();
        while nl.is_none() && lc.setup != lsNone && ms_since(t0) < 3000 {
            nl = service_setup(&mut lc, Some(&mut gba), ROM, ms_since(t0));
        }
        check(f, select_read(&listener, 0) > 0, "the probe went to 127.0.0.1, not the Join box's address");
        check(
            f,
            nl.is_none() && !lc.auto && lc.status.starts_with("Handshake failed"),
            "the failed handshake ends auto-pairing with a reason, not \"Waiting to pair...\"",
        );
        drop(listener);
    }

    // ---- Low: a closed window hosts nothing ----
    {
        println!("Low: closing the window stops a manual Host");
        let mut lc = init_link_cable();
        lc.auto_port = BASE_PORT + 11;
        update_auto(&mut lc, &mut None, true, true, false);
        auto_stop(&mut lc, &mut None);
        cancel_setup(&mut lc, &mut None);
        lc.port = (BASE_PORT + 9) as i32;
        start_host(&mut lc, true);
        check(f, lc.setup == lsListening, "Advanced > Host game listens");
        update_auto(&mut lc, &mut None, false, true, false);
        check(f, lc.setup == lsNone, "closing the window ends the Host");
        let freed = listen_reuse(BASE_PORT + 9, SOMAXCONN).is_ok();
        check(f, freed, "and its listening socket is closed");
    }

    // ---- Low: re-pairing right after a session (TIME_WAIT) ----
    {
        println!("Low: auto-pair can host again right after a session");
        let mut lc = init_link_cable();
        lc.auto_port = BASE_PORT + 10;
        lc.hello_timeout_ms = 2000;
        let mut gba = Some(new_core());
        auto_start(&mut lc, true, false);
        let mut t = 0i64;
        while lc.setup == lsConnecting && t < 2000 {
            t += LINK_PROBE_INTERVAL_MS as i64;
            let _ = service_setup(&mut lc, Some(&mut gba), ROM, t);
        }
        check(f, lc.setup == lsListening, "auto-pair hosts");
        // A second listener on the port is still refused: the race breaker.
        let rival_bound = listen_reuse(BASE_PORT + 10, SOMAXCONN).is_ok();
        check(f, !rival_bound, "a second listener on the auto port is refused");
        let mut peer = connect_peer(BASE_PORT + 10);
        hello(&mut peer);
        let mut nl: Option<NetLink> = None;
        while nl.is_none() && t < 4000 {
            t += 10;
            nl = service_setup(&mut lc, Some(&mut gba), ROM, t);
        }
        check(f, nl.is_some(), "the peer paired");
        // The host closes first, so its end of the port sits in TIME_WAIT.
        teardown(&mut lc, &mut gba, &mut nl, "");
        drop(peer);
        auto_start(&mut lc, true, false);
        let t_end = t + 2000;
        while lc.setup == lsConnecting && t < t_end {
            t += LINK_PROBE_INTERVAL_MS as i64;
            let _ = service_setup(&mut lc, Some(&mut gba), ROM, t);
        }
        // Measured on macOS (SO_REUSEADDR). Windows binds with
        // SO_EXCLUSIVEADDRUSE instead, whose TIME_WAIT rules are not measured.
        #[cfg(not(windows))]
        check(f, lc.setup == lsListening, "and hosts again at once, TIME_WAIT or not");
        auto_stop(&mut lc, &mut gba);
    }

    // ---- nothing in pairing waits on the network ----

    {
        println!("Open: a peer that never answers HELLO does not stop the loop");
        let listener = silent_listener(BASE_PORT + 12);
        let mut lc = init_link_cable();
        lc.hello_timeout_ms = 600;
        let mut gba = Some(new_core());
        join(&mut lc, BASE_PORT + 12);
        let mut nl: Option<NetLink> = None;
        let mut worst = 0i64;
        let mut saw_handshake = false;
        let mut plugged = false;
        let t0 = Instant::now();
        while nl.is_none() && lc.setup != lsNone && ms_since(t0) < 5000 {
            let c0 = Instant::now();
            nl = service_setup(&mut lc, Some(&mut gba), ROM, ms_since(t0));
            worst = worst.max(ms_since(c0));
            if lc.setup == lsHandshake {
                saw_handshake = true;
                // The game keeps running single-player meanwhile, on its own cable.
                let g = pending_gba(&mut lc).unwrap();
                run_until_frame(g);
                if is_remote(g) {
                    plugged = true;
                }
            }
        }
        let took = ms_since(t0);
        check(f, saw_handshake, "connected, then waited for the HELLO in its own phase");
        check(f, worst < 100, &format!("no call waited on the peer (longest {} ms)", worst));
        check(
            f,
            nl.is_none()
                && lc.setup == lsNone
                && lc.status.starts_with("Handshake failed")
                && lc.status.contains("timed out"),
            &format!("gave up with a reason ({})", lc.status),
        );
        check(
            f,
            took >= 600 && took < 2000,
            &format!("at the handshake's deadline, counted in wall time ({} ms)", took),
        );
        check(
            f,
            !plugged && !gba.as_ref().map_or(true, |g| is_remote(g)),
            "the game ran on its own cable throughout: the link never plugged in",
        );
        drop(listener);
    }

    {
        println!("Open: Cancel, closing the window, or another game end a handshake");
        let listener = silent_listener(BASE_PORT + 13);
        let mut gba = Some(new_core());
        for how in ["Cancel", "window closed", "another game"] {
            let mut lc = init_link_cable();
            join(&mut lc, BASE_PORT + 13);
            let t0 = Instant::now();
            while lc.setup != lsHandshake && ms_since(t0) < 2000 {
                let _ = service_setup(&mut lc, Some(&mut gba), ROM, ms_since(t0));
            }
            let (s, _) = listener.accept().unwrap();
            let mut peer = Peer { sock: TcpStream::from(s), dec: LinkDecoder::default() };
            match how {
                "Cancel" => cancel_setup(&mut lc, &mut gba),
                "window closed" => {
                    update_auto(&mut lc, &mut gba, true, true, false);
                    update_auto(&mut lc, &mut gba, false, true, false);
                }
                _ => {
                    let _ = service_setup(&mut lc, Some(&mut Some(new_core())), ROM, ms_since(t0));
                }
            }
            check(
                f,
                lc.setup == lsNone && service_setup(&mut lc, Some(&mut gba), ROM, ms_since(t0)).is_none(),
                &format!("{}: the handshake is over", how),
            );
            let mut kinds: Vec<LinkMsgType> = Vec::new();
            for m in read_msgs(&mut peer, 300) {
                kinds.push(kind(&m));
            }
            check(
                f,
                kinds == vec![lmHello, lmBye],
                &format!("{}: the peer got our HELLO, then a BYE ({})", how, kinds_str(&kinds)),
            );
            let mut buf = [0u8; 16];
            check(
                f,
                select_read(&peer.sock, 200) > 0 && matches!(peer.sock.read(&mut buf), Ok(0)),
                &format!("{}: and the socket is closed", how),
            );
            drop(peer);
        }
        drop(listener);
    }

    {
        println!("Open: a Join to a host that drops SYNs does not stop the loop");
        // A listener whose backlog is full: the kernel drops further SYNs, as a
        // firewalled or vanished host does, so a connect gets no answer at all.
        let full = listen_reuse(BASE_PORT + 14, 1).unwrap();
        let mut fill: Vec<Socket> = Vec::new();
        let mut blackhole = false;
        for _ in 0..32 {
            let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).unwrap();
            match s.connect_timeout(&loopback(BASE_PORT + 14), Duration::from_millis(200)) {
                Ok(()) => fill.push(s),
                Err(e) if e.kind() == ErrorKind::TimedOut || e.kind() == ErrorKind::WouldBlock => {
                    drop(s);
                    blackhole = true;
                    break;
                }
                Err(_) => {
                    drop(s);
                    break;
                }
            }
        }
        if !blackhole {
            println!("  (this OS refuses rather than drops a SYN to a full backlog: skipped)");
        } else {
            let mut lc = init_link_cable();
            join(&mut lc, BASE_PORT + 14);
            let mut gba = Some(new_core());
            let mut worst = 0i64;
            let mut t = 0i64;
            let t0 = Instant::now();
            while lc.setup == lsConnecting && ms_since(t0) < 3000 {
                let c0 = Instant::now();
                let _ = service_setup(&mut lc, Some(&mut gba), ROM, t);
                worst = worst.max(ms_since(c0));
                t += 50; // the Join's give-up clock, fast-forwarded
            }
            check(f, worst < 100, &format!("no call waited on the unanswered connect (longest {} ms)", worst));
            check(
                f,
                lc.setup == lsNone && lc.status.starts_with("Couldn't reach"),
                &format!("and the Join gave up after its {} ms with a reason ({})", LINK_JOIN_GIVE_UP_MS, lc.status),
            );
        }
        drop(fill);
        drop(full);
    }

    {
        println!("Open: --listen and --connect start at once; the loop pairs them");
        let mut host = init_link_cable();
        let mut guest = init_link_cable();
        let t0 = Instant::now();
        check(
            f,
            start_cli(&mut host, BASE_PORT + 15, "", true)
                && start_cli(&mut guest, 0, &format!("127.0.0.1:{}", BASE_PORT + 15), true),
            "both open the window on their status",
        );
        check(
            f,
            ms_since(t0) < 100 && host.setup == lsListening && guest.setup == lsConnecting,
            &format!("--listen hosts and --connect joins without waiting for the peer ({} ms)", ms_since(t0)),
        );
        check(
            f,
            join_host(&guest) == "127.0.0.1" && guest.port as isize == BASE_PORT + 15,
            "--connect fills the Join box",
        );
        // One thread, both windows' loops interleaved: only possible when neither
        // the accept, the connect nor the handshake waits on the other side.
        let mut ga = Some(new_core());
        let mut gb = Some(new_core());
        let mut la: Option<NetLink> = None;
        let mut lb: Option<NetLink> = None;
        let mut worst = 0i64;
        while (la.is_none() || lb.is_none()) && ms_since(t0) < 5000 {
            let c0 = Instant::now();
            if la.is_none() {
                la = service_setup(&mut host, Some(&mut ga), ROM, ms_since(t0));
            }
            if lb.is_none() {
                lb = service_setup(&mut guest, Some(&mut gb), ROM, ms_since(t0));
            }
            worst = worst.max(ms_since(c0));
        }
        check(
            f,
            la.is_some() && lb.is_some() && id(la.as_ref().unwrap()) == 0 && id(lb.as_ref().unwrap()) == 1,
            "the two paired as host and guest",
        );
        check(f, worst < 100, &format!("no iteration waited on the other (longest {} ms)", worst));
        check(
            f,
            la.as_ref().map_or(false, |n| is_remote(&n.core.gba))
                && lb.as_ref().map_or(false, |n| is_remote(&n.core.gba)),
            "both cores now talk through the link",
        );
        let mut frames = 0;
        let t1 = Instant::now();
        while frames < 30 && ms_since(t1) < 5000 {
            if step_frame_for(la.as_mut().unwrap(), 8).unwrap() {
                frames += 1;
            }
            let _ = step_frame_for(lb.as_mut().unwrap(), 8).unwrap();
        }
        check(f, frames == 30, &format!("and the link runs frames ({} in {} ms)", frames, ms_since(t1)));
        teardown(&mut host, &mut ga, &mut la, "");
        teardown(&mut guest, &mut gb, &mut lb, "");
        let mut bad = init_link_cable();
        check(
            f,
            !start_cli(&mut bad, BASE_PORT + 16, "", false) && bad.setup == lsNone,
            "a GB game: no link, the game runs single-player",
        );
        check(
            f,
            start_cli(&mut bad, 0, "host:x", true)
                && bad.setup == lsNone
                && bad.status.starts_with("--connect wants HOST:PORT"),
            "a bad --connect is shown in the window, not a crash",
        );
    }

    // ---- Low: --connect HOST:x ----
    {
        println!("Low: --connect parsing");
        check(f, !parse_host_port("host:x").2, "a non-numeric port is refused, not a crash");
        check(f, !parse_host_port("host").2, "no colon is refused");
        check(f, !parse_host_port("host:70000").2, "an out-of-range port is refused");
        let r = parse_host_port("10.0.0.2:47810");
        check(f, r.2 && r.0 == "10.0.0.2" && r.1 == 47810, "HOST:PORT parses");
    }

    if failures > 0 {
        println!("{} check(s) failed", failures);
        std::process::exit(1);
    }
    println!("ok");
}
