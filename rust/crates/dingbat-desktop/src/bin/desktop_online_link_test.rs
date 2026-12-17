//! The desktop's online link (online_link.rs) between two links in this
//! process, over real WebRTC data channels and a local signaling server
//! (web/signaling/server.js, so node must be on PATH). Each side's game is its
//! own solo core, snapshotted as the app would. Checks: pairing, the rollback
//! cores agreeing bit for bit, the link itself working through them
//! (attachtest.gba's rounds), a cross-game ROM transfer, a dropped connection
//! resuming, Disconnect handing each player back a solo core, and a Game Boy
//! pair. And the sync checks (docs/dev/multiplayer.md): fingerprints agree in
//! step; one side's copy of the friend's game set back is caught, both re-sync
//! on fresh cores, and they agree again after.
//!
//! Needs feature `online` (deps/webrtc) to pass; without it rtc.rs's stub
//! fails every connection, so only the last block can. Run from the repo
//! root: cargo build --profile testrel -p dingbat-desktop
//! --no-default-features --features test_harness,online --bin desktop_online_link_test
//!
//! Each side is an `OnlineHost`; the buttons come from a small xorshift
//! (nothing checks their values); a setup error is an `Err`, printed as an
//! unhandled exception (exit 1).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::linksync::BiosIdentity;
use dingbat_core::gb::{self, Gb};
use dingbat_core::gba::{self, Gba};
use dingbat_desktop::online_link::*;
use std::cell::Cell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}", msg);
        failures.set(failures.get() + 1);
    }
}

fn now_ms() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// `a` joined with `b`.
fn j(a: &str, b: &str) -> String {
    std::path::Path::new(a).join(b).to_string_lossy().into_owned()
}

/// A list printed as `@[1, 2]`.
fn list_str(v: &[isize]) -> String {
    format!("@[{}]", v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", "))
}

/// The buttons' xorshift (see the top).
#[derive(Clone, Copy)]
struct Rand(u64);

impl Rand {
    fn new(seed: u64) -> Rand {
        Rand(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    /// 0..=max
    fn rand(&mut self, max: isize) -> isize {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x % (max as u64 + 1)) as isize
    }
}

const ATTACH_ROM: &str = "tests/roms/attachtest.gba";
const GB_ROM: &str = "tests/roms/gblinktest.gb";
const SYNC_GBA_ROM: &str = "tests/roms/inputrec.gba"; // no link traffic: a copy set back can't stall the cable
const ROUNDS: usize = 16;

fn ew16(g: &Gba, offset: usize) -> u16 {
    (g.bus.wram_board[offset] as u16) | ((g.bus.wram_board[offset + 1] as u16) << 8)
}

/// attachtest.gba's EWRAM contract (tests/roms/attachtest.s): done mark,
/// and every round's two receive latches.
fn rounds_ok(g: &Gba) -> bool {
    if ew16(g, 0x800) != 0xCAFEu16 {
        return false;
    }
    for k in 0..ROUNDS {
        if ew16(g, k * 2) != (0xA000u16 | k as u16) {
            return false;
        }
        if ew16(g, 0x400 + k * 2) != (0xB000u16 | k as u16) {
            return false;
        }
    }
    true
}

struct Side {
    name: String,
    rom: String,
    solo_gba: Option<Box<Gba>>,
    solo_gb: Option<Box<Gb>>,
    ol: OnlineLink,
    started: isize,
    ended: isize,
    resynced: isize,
    paused: bool,
    double: bool,
    rng: Rand,
    bits: u16,
    // What `bios` returns (None: no BIOS hook), set by the sync block
    bios: Option<BiosIdentity>,
    // The answer this player gives the different-game question
    agree: bool,
}

impl OnlineHost for Side {
    fn ol(&mut self) -> &mut OnlineLink {
        &mut self.ol
    }
    fn now_ms(&mut self) -> i64 {
        now_ms()
    }
    fn has_log(&self) -> bool {
        true
    }
    fn log(&mut self, m: &str) {
        println!("    {}: {}", self.name, m);
    }
    fn capture(&mut self) -> (String, Vec<u8>) {
        if let Some(g) = self.solo_gb.as_mut() {
            (self.rom.clone(), g.state_bytes(false))
        } else {
            (self.rom.clone(), self.solo_gba.as_mut().expect("solo_gba is nil").state_bytes(false))
        }
    }
    fn make_gba(&mut self, p: &str) -> Result<Option<Box<Gba>>, String> {
        let mut result = gba::new_gba("", p, false, true, false).map_err(|e| e.to_string())?;
        result.post_init().map_err(|e| e.to_string())?;
        Ok(Some(result))
    }
    fn make_gb(&mut self, p: &str, rtc_epoch: i64) -> Result<Option<Box<Gb>>, String> {
        let mut result = gb::new_gb("", p, true, false, false, false).map_err(|e| e.to_string())?;
        result.freeze_rtc(rtc_epoch).map_err(|e| e.to_string())?;
        result.post_init();
        Ok(Some(result))
    }
    fn started(&mut self) {
        self.started += 1;
    }
    fn has_resynced(&self) -> bool {
        true
    }
    fn resynced(&mut self) {
        self.resynced += 1;
    }
    fn ended(&mut self) {
        self.ended += 1;
        let (a, b) = take_solo(&mut self.ol);
        if a.is_some() {
            self.solo_gba = a;
        }
        if b.is_some() {
            self.solo_gb = b;
        }
    }
    fn has_bios(&self) -> bool {
        self.bios.is_some()
    }
    fn bios(&mut self) -> BiosIdentity {
        self.bios.unwrap()
    }
    fn remote_pause(&mut self, on: bool) {
        self.paused = on;
    }
    fn remote_speed(&mut self, on: bool) {
        self.double = on;
    }
    fn paused(&mut self) -> bool {
        self.paused
    }
    fn double(&mut self) -> bool {
        self.double
    }
    fn away(&mut self) -> bool {
        false
    }
}

fn make_side(name: &str, rom: &str, tmp: &str, port: isize) -> Result<Side, String> {
    let mut solo_gba = None;
    let mut solo_gb = None;
    if rom.ends_with(".gb") {
        let mut g = gb::new_gb("", rom, true, false, false, false).map_err(|e| e.to_string())?;
        g.post_init();
        for _ in 0..20 {
            g.run_until_frame();
        }
        solo_gb = Some(g);
    } else {
        let mut g = gba::new_gba("", rom, false, true, false).map_err(|e| e.to_string())?;
        g.post_init().map_err(|e| e.to_string())?;
        for _ in 0..20 {
            g.run_until_frame();
        }
        solo_gba = Some(g);
    }
    let ol = new_online_link(
        &j(&j(tmp, name), "cache"),
        &j(&j(tmp, name), "live.json"),
        &format!("ws://127.0.0.1:{}", port),
    );
    Ok(Side {
        name: name.to_string(),
        rom: rom.to_string(),
        solo_gba,
        solo_gb,
        ol,
        started: 0,
        ended: 0,
        resynced: 0,
        paused: false,
        double: false,
        rng: Rand::new(name.as_bytes()[0] as u64 * 7919),
        bits: 0,
        bios: None,
        agree: true,
    })
}

fn service_all(sides: &mut [&mut Side]) {
    for s in sides.iter_mut() {
        service(&mut **s);
        if s.ol.mismatch_question.is_some() {
            let yes = s.agree;
            answer_mismatch(&mut **s, yes);
        }
    }
}

fn wait_until(sides: &mut [&mut Side], ms: i64, cond: &mut dyn FnMut(&mut [&mut Side]) -> bool) -> bool {
    let t0 = now_ms();
    while now_ms() - t0 < ms {
        service_all(sides);
        if cond(sides) {
            return true;
        }
        sleep(2);
    }
    false
}

fn pair(a: &mut Side, b: &mut Side, code: &str) -> bool {
    connect(a, code);
    connect(b, code);
    wait_until(&mut [a, b], 20000, &mut |s| started(&s[0].ol) && started(&s[1].ol))
}

/// Both sides to frame `n` with random buttons, then until each has the
/// other's every input: the two pairs of cores are then in the same state.
fn run_frames(a: &mut Side, b: &mut Side, n: isize, ms: i64) -> bool {
    let t0 = now_ms();
    while now_ms() - t0 < ms {
        for s in [&mut *a, &mut *b] {
            if started(&s.ol) && head(&s.ol) < n {
                // New buttons every frame: nearly every frame rolls back.
                let bits = s.rng.rand(0x3ff) as u16;
                let _ = tick(s, bits);
            }
        }
        service_all(&mut [&mut *a, &mut *b]);
        if head(&a.ol) >= n && head(&b.ol) >= n && confirmed(&a.ol) >= n - 1 && confirmed(&b.ol) >= n - 1 {
            return true;
        }
        sleep(1);
    }
    false
}

/// The signaling server, stopped (and, for the first, the temp dir removed)
/// when dropped.
struct Server {
    child: std::process::Child,
    remove: Option<String>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(tmp) = &self.remove {
            let _ = std::fs::remove_dir_all(tmp);
        }
    }
}

fn start_server(port: isize) -> Result<std::process::Child, String> {
    let mut result = std::process::Command::new("node")
        .args(["web/signaling/server.js", &port.to_string()])
        .spawn()
        .map_err(|e| e.to_string())?;
    for _ in 0..100 {
        let addr: std::net::SocketAddr = format!("127.0.0.1:{}", port).parse().unwrap();
        match std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            Ok(sock) => {
                drop(sock);
                return Ok(result);
            }
            Err(_) => sleep(50),
        }
    }
    let _ = result.kill();
    let _ = result.wait();
    Err("signaling server didn't start".to_string())
}

fn main_() -> Result<(), String> {
    assert!(net_init());
    let mut rng = Rand::new(
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1),
    );
    let port = 20000 + rng.rand(20000);
    let tmp = j(&std::env::temp_dir().to_string_lossy(), &format!("dingbat-online-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let _server = match start_server(port) {
        Ok(c) => Server { child: c, remove: Some(tmp.clone()) },
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };

    println!("== same game: pairing, rollback agreement, the link through it ==");
    {
        let mut a = make_side("a", ATTACH_ROM, &tmp, port)?;
        let mut b = make_side("b", ATTACH_ROM, &tmp, port)?;
        check(pair(&mut a, &mut b, &format!("SAME{}", port)), "both sides paired and started");
        check(a.started == 1 && b.started == 1, "started once each");
        check(a.ol.rb_local != b.ol.rb_local, "one side hosts, the other joins");
        check(run_frames(&mut a, &mut b, 600, 60000), "600 frames confirmed on both sides");
        check(checksum(&mut a.ol) == checksum(&mut b.ol), "both sides' cores agree");
        {
            let cores = &a.ol.rb_gba.as_ref().expect("rb_gba is nil").link.cores;
            check(rounds_ok(&cores[0]) && rounds_ok(&cores[1]), "attachtest rounds completed over the rollback link");
        }
        let before = transfers(&a.ol);
        check(before > 0, &format!("the cable carried transfers ({})", before));

        println!("== a dropped connection resumes ==");
        let dropped_head = head(&a.ol);
        debug_drop(&mut a);
        check(
            wait_until(&mut [&mut a, &mut b], 30000, &mut |s| {
                !reconnecting(&s[0].ol) && !reconnecting(&s[1].ol) && started(&s[0].ol) && started(&s[1].ol)
            }),
            "both sides reconnected",
        );
        check(run_frames(&mut a, &mut b, dropped_head + 300, 60000), "300 more frames confirmed after the resume");
        check(checksum(&mut a.ol) == checksum(&mut b.ol), "still in agreement after the resume");

        println!("== Disconnect hands each player back a solo core ==");
        disconnect(&mut a);
        check(wait_until(&mut [&mut a, &mut b], 10000, &mut |s| !active(&s[1].ol)), "the friend saw the BYE");
        check(a.ended == 1 && b.ended == 1, "both sides ended once");
        check(
            a.solo_gba.is_some() && b.solo_gba.is_some() && !rb_active(&a.ol) && !rb_active(&b.ol),
            "each side keeps its own core",
        );
        let mut told = false;
        for t in b.ol.toasts.iter() {
            if t.contains("Your friend disconnected") {
                told = true;
            }
        }
        check(told, "the friend was told why");
        check(
            !std::path::Path::new(&j(&j(&tmp, "a"), "live.json")).is_file()
                && !std::path::Path::new(&j(&j(&tmp, "b"), "live.json")).is_file(),
            "no relaunch goodbye left behind",
        );
    }

    println!("== cross-game: each side's ROM crosses ==");
    {
        let other = j(&j(&tmp, "other"), "attachtest-b.gba");
        std::fs::create_dir_all(j(&tmp, "other")).map_err(|e| e.to_string())?;
        let mut bytes = std::fs::read(ATTACH_ROM).map_err(|e| e.to_string())?;
        bytes.extend_from_slice(b"\xff\xff\xff\xff");
        std::fs::write(&other, &bytes).map_err(|e| e.to_string())?;
        let mut a = make_side("c", ATTACH_ROM, &tmp, port)?;
        let mut b = make_side("d", &other, &tmp, port)?;
        check(pair(&mut a, &mut b, &format!("CROSS{}", port)), "cross-game pair started");
        let cached = j(&j(&j(&tmp, "c"), "cache"), &format!("rbrom{}.gba", 1 - a.ol.rb_local));
        check(std::path::Path::new(&cached).is_file(), "the friend's ROM was written to the cache");
        check(
            std::fs::read(&cached).map_err(|e| e.to_string())?.len()
                == std::fs::read(&other).map_err(|e| e.to_string())?.len(),
            "it is the friend's game, not ours",
        );
        check(run_frames(&mut a, &mut b, 300, 60000), "300 frames confirmed");
        check(checksum(&mut a.ol) == checksum(&mut b.ol), "cross-game cores agree");
        disconnect(&mut b);
        let _ = wait_until(&mut [&mut a, &mut b], 10000, &mut |s| !active(&s[0].ol));
    }

    println!("== cross-game, declined: nothing crosses ==");
    {
        let other = j(&j(&tmp, "other"), "attachtest-b.gba");
        let mut a = make_side("e", ATTACH_ROM, &tmp, port)?;
        let mut b = make_side("f", &other, &tmp, port)?;
        b.agree = false;
        connect(&mut a, &format!("NOPE{}", port));
        connect(&mut b, &format!("NOPE{}", port));
        let _ = wait_until(&mut [&mut a, &mut b], 20000, &mut |s| !active(&s[1].ol));
        check(!active(&b.ol) && !started(&a.ol), "the player who said no left; nothing started");
        let _ = wait_until(&mut [&mut a, &mut b], 15000, &mut |s| !active(&s[0].ol));
        for (side, dir) in [(&a, "e"), (&b, "f")] {
            let cached = j(&j(&j(&tmp, dir), "cache"), &format!("rbrom{}.gba", 1 - side.ol.rb_local));
            check(!std::path::Path::new(&cached).exists(), &format!("{}: no friend's ROM in the cache", dir));
        }
    }

    println!("== Game Boy ==");
    {
        let mut a = make_side("e", GB_ROM, &tmp, port)?;
        let mut b = make_side("f", GB_ROM, &tmp, port)?;
        check(pair(&mut a, &mut b, &format!("GAMEBOY{}", port)), "GB pair started");
        check(run_frames(&mut a, &mut b, 600, 60000), "600 GB frames confirmed");
        check(checksum(&mut a.ol) == checksum(&mut b.ol), "GB cores agree");
        disconnect(&mut a);
        check(wait_until(&mut [&mut a, &mut b], 10000, &mut |s| !active(&s[1].ol)), "GB friend saw the BYE");
        check(a.solo_gb.is_some() && b.solo_gb.is_some(), "GB solo cores back");
    }

    // Sync checks. A's copy of B's game goes back 150 frames at frame 300
    // (all inputs in, so no rollback undoes it): no input explains it. A
    // server of their own: the pairings above use up the per-IP rendezvous
    // allowance.
    let sync_port = port + 1;
    let _sync_server = Server { child: start_server(sync_port)?, remove: None };
    for (rom, label) in [(GB_ROM, "GB"), (SYNC_GBA_ROM, "GBA")] {
        println!("== sync checks, {}: in step, then a copy set back and re-synced ==", label);
        let mut a = make_side(&format!("s{}", label), rom, &tmp, sync_port)?;
        let mut b = make_side(&format!("t{}", label), rom, &tmp, sync_port)?;
        if label == "GB" {
            // A names a real-BIOS setup, B none: both sessions on HLE (the same answer).
            a.bios = Some(BiosIdentity { mode: 1u8, hash: 0xB105u32 });
        }
        check(pair(&mut a, &mut b, &format!("SYNC{}{}", label, sync_port)), &format!("{} pair started", label));
        check(
            a.ol.session_bios_hle == (label == "GB") && b.ol.session_bios_hle == (label == "GB"),
            if label == "GB" { "BIOSes differ: both on HLE" } else { "BIOSes the same: each its own" },
        );
        check(run_frames(&mut a, &mut b, 150, 60000), "to frame 150");
        let old = debug_remote_state(&mut a.ol);
        check(run_frames(&mut a, &mut b, 300, 60000), "to frame 300");
        let st0 = sync_stats(&a.ol);
        check(st0.checks == 2 && st0.mismatches == 0, &format!("two fingerprints agreed ({})", st0.checks));
        check(debug_load_remote(&mut a.ol, &old), "A's copy of B's game set back");
        let t0 = now_ms();
        while now_ms() - t0 < 30000 && (sync_stats(&a.ol).resyncs < 1 || sync_stats(&b.ol).resyncs < 1) {
            for x in [&mut a, &mut b] {
                if started(&x.ol) {
                    let bits = x.rng.rand(0x3ff) as u16;
                    let _ = tick(x, bits);
                }
            }
            service_all(&mut [&mut a, &mut b]);
            sleep(1);
        }
        let sa = sync_stats(&a.ol);
        let sb = sync_stats(&b.ol);
        check(sa.mismatches == 1 && sb.mismatches == 1, "both caught it once");
        check(sa.resyncs == 1 && sb.resyncs == 1, &format!("both re-synced once ({} ms)", list_str(&sa.ms)));
        check(a.resynced == 1 && b.resynced == 1, "fresh cores handed to each app");
        check(started(&a.ol) && started(&b.ol), "the session goes on");
        // The engine restarted at frame 0.
        check(run_frames(&mut a, &mut b, 360, 60000), "360 frames more");
        check(checksum(&mut a.ol) == checksum(&mut b.ol), "both sides' cores agree after the re-sync");
        let sa2 = sync_stats(&a.ol);
        check(sa2.mismatches == 1 && sa2.checks >= 4, &format!("checks carried on and agreed ({})", sa2.checks));
        disconnect(&mut a);
        check(wait_until(&mut [&mut a, &mut b], 10000, &mut |s| !active(&s[1].ol)), "friend saw the BYE");
    }

    println!("== a bad code and an unreachable server fail in the window ==");
    {
        let mut a = make_side("g", ATTACH_ROM, &tmp, port)?;
        connect(&mut a, "x!");
        check(a.ol.status_error && !active(&a.ol), "a code under 3 characters is refused");
        // A host of its own that logs as `a` does (the other hooks are never
        // reached).
        let mut dead = Side {
            name: a.name.clone(),
            rom: a.rom.clone(),
            solo_gba: None,
            solo_gb: None,
            ol: new_online_link(&j(&tmp, "h"), "", "ws://127.0.0.1:1"),
            started: 0,
            ended: 0,
            resynced: 0,
            paused: false,
            double: false,
            rng: a.rng,
            bits: 0,
            bios: None,
            agree: true,
        };
        connect(&mut dead, "NOSERVER");
        check(
            wait_until(&mut [&mut a], 10000, &mut |_| {
                service(&mut dead);
                dead.ol.status_error
            }),
            "no server: an error, not a hang",
        );
        check(dead.ol.status.contains("linking server"), &format!("it names the server ({})", dead.ol.status));
    }
    Ok(())
}

fn main() {
    // main() returns first: its guards stop the signaling servers
    if let Err(e) = main_() {
        eprintln!("Error: unhandled exception: {}", e);
        std::process::exit(1);
    }
    if failures.get() > 0 {
        println!("{} FAILED", failures.get());
        std::process::exit(1);
    }
    println!("ALL PASS");
}
