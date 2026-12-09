//! The modes of `tests/dingbat_test.nim` that need `gba/netcore.rs`,
//! `gba/netlink.rs` or `gba/rollback.rs`: the networked link test, the
//! speculative-rollback link checks and the RollbackSession tests.
use super::*;
use dingbat_core::common::linkproto::{crc32, LINK_BYE_FINISHED};
use dingbat_core::common::linksync::sync_hash;
use dingbat_core::gba::*;
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

// Networked link acceptance: two dingbat processes run the linktest ROM over
// TCP, one with --listen PORT (unit 0) and one with --connect HOST:PORT
// (unit 1); each asserts its own unit's EWRAM log. --netlink-delay-ms N
// delays every send.
pub fn netlink_test(
    rom: &str,
    bios_path: &str,
    listen_port: isize,
    connect_to: &str,
    timeout: isize,
    delay_ms: isize,
    contract: LinkContract,
) -> i32 {
    let emu = make_test_gba(bios_path, rom);

    let sock: TcpStream;
    let id: isize;
    if listen_port > 0 {
        // PORT: std's TcpListener::bind sets SO_REUSEADDR (Nim: OptReuseAddr).
        let server = match TcpListener::bind(("0.0.0.0", listen_port as u16)) {
            Ok(s) => s,
            Err(e) => die(&format!("{e} [OSError]")),
        };
        println!("NETLINK: listening on port {listen_port}");
        // selectRead(fds, 30_000): wait for the peer without blocking forever.
        let _ = server.set_nonblocking(true);
        let deadline = Instant::now() + Duration::from_millis(30_000);
        let accepted = loop {
            match server.accept() {
                Ok((s, _)) => break Some(s),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => die(&format!("{e} [OSError]")),
            }
        };
        let Some(s) = accepted else {
            println!("NETLINK: FAIL — no peer connected within 30 s");
            return 1;
        };
        let _ = s.set_nonblocking(false);
        sock = s;
        drop(server);
        id = 0;
    } else {
        let colon = connect_to.rfind(':');
        let Some(colon) = colon else {
            println!("NETLINK: FAIL — --connect wants HOST:PORT, got {connect_to}");
            return 1;
        };
        let host = &connect_to[..colon];
        let port = parse_int_or_die(&connect_to[colon + 1..]) as u16;
        let mut connected = None;
        for _attempt in 0..40 {
            // the listener may still be starting up
            match TcpStream::connect((host, port)) {
                Ok(s) => {
                    connected = Some(s);
                    break;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(250)),
            }
        }
        let Some(s) = connected else {
            println!("NETLINK: FAIL — could not connect to {connect_to}");
            return 1;
        };
        sock = s;
        id = 1;
    }
    let who = if id == 0 { "parent" } else { "child" };

    let mut frames = 0;
    let mut verdict = 1;
    let rom_bytes = match std::fs::read(rom) {
        Ok(b) => b,
        Err(e) => die(&format!("cannot open: {rom} ({e}) [IOError]")),
    };
    let r = (|| -> Result<(), NetLinkError> {
        let mut nl = new_net_link(emu, sock, id, crc32(&rom_bytes), delay_ms, false, HELLO_TIMEOUT_MS)
            .map_err(|(e, _)| e)?;
        println!(
            "NETLINK: linked as unit {id} ({who}){}",
            if delay_ms > 0 { format!(", +{delay_ms} ms send delay") } else { String::new() }
        );
        let t0 = Instant::now();
        let mut sent_done = false;
        while frames < timeout {
            step_frame_net_link(&mut nl)?;
            frames += 1;
            if linktest_finished(&nl.core.gba) && !sent_done {
                send_bye_net_link(&mut nl, LINK_BYE_FINISHED); // tell the peer we are done; keep beaconing until it is
                sent_done = true;
            }
            if sent_done && peer_done(&nl) {
                break;
            }
        }
        let elapsed_ms = t0.elapsed().as_millis();
        if !linktest_finished(&nl.core.gba) {
            println!("NETLINK LINKTEST FAIL: {who} never finished (done flag missing after {frames} frames)");
        } else {
            let failures = check_link_unit(&nl.core.gba, id, "NETLINK LINKTEST", contract);
            println!(
                "NETLINK {who} rounds complete: {frames} frames, {elapsed_ms} ms, {} stalls",
                stall_count(&nl)
            );
            if failures == 0 {
                println!(
                    "NETLINK LINKTEST: PASS (unit {id}, {} {}, over TCP)",
                    link_rounds(contract),
                    link_desc(contract)
                );
                verdict = 0;
            } else {
                println!("NETLINK LINKTEST: FAIL ({failures} failed checks)");
            }
        }
        close(&mut nl);
        Ok(())
    })();
    if let Err(e) = r {
        println!("NETLINK LINKTEST: FAIL — {}", e.msg);
    }
    verdict
}

// Speculative-rollback acceptance: two NetCores in-process through a
// deterministic coordinator with a fixed per-message latency in coordinator
// iterations (not wall-clock), so OFF/ON runs are directly comparable. The
// bar is the EWRAM round log, which is timing-tolerant by construction;
// speculation must reproduce it bit-for-bit even under forced mispredicts.

/// FNV-1a over the EWRAM region the link ROMs log to (0x000..0x810: both
/// receive-latch tables, role snapshot, IRQ count, done flag).
pub fn ewram_log_hash(g: &Gba) -> u32 {
    let mut result = 0x811C9DC5u32;
    for off in 0..0x810usize {
        result = (result ^ g.bus.wram_board[off] as u32) * 0x01000193u32;
    }
    result
}

#[derive(Clone, Default)]
pub struct SpecRun {
    pub hash0: u32,
    pub hash1: u32,
    pub fail0: isize,
    pub fail1: isize,
    pub done0: bool,
    pub done1: bool,
    pub stalls0: isize,
    pub stalls1: isize,
    pub steps: isize,
    pub hits: isize,
    pub misses: isize,
    pub rollbacks: isize,
    /// honest CPU cost: cycles re-emulated by rollbacks
    pub replay_cycles: i64,
    /// rollbacks that outran the log (lossy → diverges)
    pub replay_overrun: isize,
    /// wall/CPU time of the whole run
    pub cpu_ms: f64,
    pub dbg0: String,
}

// Deterministic two-core coordinator. `delay` is the per-message latency in
// coordinator iterations (post-handshake only, like netlink's --netlink-delay).
// `mispredict` forces the master to guess wrong for the first N rounds.
// `echo_predict` picks the predictor (true = echo-aware, false = plain last-word).
pub fn run_spec_link(
    rom: &str,
    bios_path: &str,
    contract: LinkContract,
    speculative: bool,
    delay: isize,
    mispredict: isize,
    timeout_frames: isize,
    echo_predict: bool,
    check_contract: bool,
) -> SpecRun {
    let mut result = SpecRun::default();
    let make_gba = || make_test_gba(bios_path, rom);
    let g0 = make_gba();
    let g1 = make_gba();
    let crc = match std::fs::read(rom) {
        Ok(b) => crc32(&b),
        Err(e) => die(&format!("cannot open: {rom} ({e}) [IOError]")),
    };
    // Only the initiator (unit 0) predicts; the responder runs the blocking
    // path either way, as a real frontend would enable it.
    let mut nc0 = new_net_core(g0, 0, crc, true, NETLINK_LEAD, NETLINK_LEAD, speculative, true);
    let mut nc1 = new_net_core(g1, 1, crc, true, NETLINK_LEAD, NETLINK_LEAD, false, true);
    set_echo_predict(&mut nc0, echo_predict);
    if mispredict > 0 {
        force_mispredict(&mut nc0, mispredict);
    }

    // In-flight message queues: (deliver_at_step, frame_bytes).
    let mut q01: Vec<(isize, Vec<u8>)> = Vec::new(); // 0->1
    let mut q10: Vec<(isize, Vec<u8>)> = Vec::new(); // 1->0
    let mut step: isize = 0;
    let collect = |src: &mut NetCore, dst: &mut Vec<(isize, Vec<u8>)>, step: isize| {
        let due = step + (if src.hello == hsDone && delay > 0 { delay } else { 0 });
        for f in take_outgoing(src) {
            dst.push((due, f));
        }
    };
    let deliver = |q: &mut Vec<(isize, Vec<u8>)>, dst: &mut NetCore, step: isize| {
        let mut keep: Vec<(isize, Vec<u8>)> = Vec::new();
        for (due, data) in q.drain(..) {
            if due <= step {
                if let Err(e) = feed_net_core(dst, &data) {
                    die(&format!("{} [LinkProtoError]", e.msg));
                }
            } else {
                keep.push((due, data));
            }
        }
        *q = keep;
    };

    let cap = timeout_frames * 400; // generous iteration bound
    // PORT: Nim's cpuTime() (process CPU time) -> wall time; only printed.
    let t0 = Instant::now();
    while step < cap {
        step += 1;
        deliver(&mut q01, &mut nc1, step);
        deliver(&mut q10, &mut nc0, step);
        let r0 = try_advance(&mut nc0);
        collect(&mut nc0, &mut q01, step);
        let r1 = try_advance(&mut nc1);
        collect(&mut nc1, &mut q10, step);
        if r0 == naStalled {
            result.stalls0 += 1;
        }
        if r1 == naStalled {
            result.stalls1 += 1;
        }
        // Done once both ROMs finished AND every latched round is confirmed by a
        // real reply. Beacons flow forever while the ROMs spin, so do not wait
        // for the queues to empty.
        let settled = (!speculative) || all_confirmed(&nc0);
        if linktest_finished(&nc0.gba) && linktest_finished(&nc1.gba) && settled {
            break;
        }
    }
    result.cpu_ms = t0.elapsed().as_secs_f64() * 1000.0;
    result.steps = step;
    result.done0 = linktest_finished(&nc0.gba);
    result.done1 = linktest_finished(&nc1.gba);
    result.hash0 = ewram_log_hash(&nc0.gba);
    result.hash1 = ewram_log_hash(&nc1.gba);
    if check_contract {
        result.fail0 = check_link_unit(&nc0.gba, 0, "SPECLINK", contract);
        result.fail1 = check_link_unit(&nc1.gba, 1, "SPECLINK", contract);
    }
    (result.hits, result.misses, result.rollbacks) = pred_stats(&nc0);
    result.replay_cycles = replay_cost(&nc0);
    result.replay_overrun = replay_overruns(&nc0);
    result.dbg0 = debug_state(&nc0);
    result
}

/// Self-contained: run the blocking path (reference), then speculation ON at
/// a couple of latencies, then ON with forced mispredictions — all must
/// reproduce the reference EWRAM log and pass the ROM contract.
pub fn spec_link_test(rom: &str, bios_path: &str, contract: LinkContract, delay: isize, timeout_frames: isize) -> i32 {
    let mut verdict = 0;
    macro_rules! require {
        ($cond:expr, $msg:expr $(,)?) => {
            if !$cond {
                println!("SPECLINK FAIL: {}", $msg);
                verdict = 1;
            }
        };
    }

    let base = run_spec_link(rom, bios_path, contract, false, delay, 0, timeout_frames, true, true);
    require!(base.done0 && base.done1, "reference (spec OFF) never finished");
    require!(base.fail0 == 0 && base.fail1 == 0, "reference contract checks failed");
    println!(
        "SPECLINK reference (OFF, delay {delay}): unit0 hash {}, unit1 hash {}, {} steps, {}+{} stalls",
        nim_to_hex(base.hash0 as u64, 8),
        nim_to_hex(base.hash1 as u64, 8),
        base.steps,
        base.stalls0,
        base.stalls1
    );

    for d in [0, delay] {
        let on = run_spec_link(rom, bios_path, contract, true, d, 0, timeout_frames, true, true);
        require!(on.done0 && on.done1, format!("spec ON (delay {d}) never finished/settled"));
        require!(on.fail0 == 0 && on.fail1 == 0, format!("spec ON (delay {d}) contract checks failed"));
        require!(
            on.hash0 == base.hash0 && on.hash1 == base.hash1,
            format!(
                "spec ON (delay {d}) EWRAM log differs from blocking path (unit0 {} vs {}, unit1 {} vs {})",
                nim_to_hex(on.hash0 as u64, 8),
                nim_to_hex(base.hash0 as u64, 8),
                nim_to_hex(on.hash1 as u64, 8),
                nim_to_hex(base.hash1 as u64, 8)
            )
        );
        println!(
            "SPECLINK ON  (delay {d}): MATCH, {} steps, {}+{} stalls, hits={} misses={} rollbacks={}",
            on.steps, on.stalls0, on.stalls1, on.hits, on.misses, on.rollbacks
        );
    }

    // Forced-misprediction recovery: predictor returns wrong words for the first
    // 20 rounds; rollback must still land on the reference log.
    let bad = run_spec_link(rom, bios_path, contract, true, delay, 20, timeout_frames, true, true);
    require!(bad.done0 && bad.done1, "forced-mispredict run never finished/settled");
    require!(bad.fail0 == 0 && bad.fail1 == 0, "forced-mispredict contract checks failed");
    require!(
        bad.hash0 == base.hash0 && bad.hash1 == base.hash1,
        "forced-mispredict EWRAM log differs from blocking path (rollback did not recover)"
    );
    require!(bad.rollbacks > 0, "forced mispredict produced no rollbacks (hook inert?)");
    println!(
        "SPECLINK ON  (delay {delay}, forced mispredict): MATCH, {} steps, hits={} misses={} rollbacks={}",
        bad.steps, bad.hits, bad.misses, bad.rollbacks
    );

    // Speed proxy: reply_wait/lead stalls should collapse under latency.
    let on_hi = run_spec_link(rom, bios_path, contract, true, delay, 0, timeout_frames, true, true);
    println!(
        "SPECLINK speed (delay {delay}): OFF {} stalls / {} steps  vs  ON {} stalls / {} steps",
        base.stalls0 + base.stalls1,
        base.steps,
        on_hi.stalls0 + on_hi.stalls1,
        on_hi.steps
    );
    require!(on_hi.stalls0 <= base.stalls0, "speculation did not reduce master stalls under latency");

    if verdict == 0 {
        println!(
            "SPECLINK: PASS (blocking-path-identical under speculation + rollback recovery, {})",
            link_desc(contract)
        );
    } else {
        println!("SPECLINK: FAIL");
    }
    verdict
}

/// Speculation benchmark on the long symmetric speclinkbench handshake:
/// OFF, then ON with the old "same as last" predictor and with the default
/// echo-aware one, at 0 and `delay` latency. Reports `replay_cyc` (cycles
/// re-emulated by rollbacks), `overrun` (rollbacks that outran the log) and
/// CPU ms; asserts the default predictor is bit-identical to the blocking
/// path and cuts the old predictor's re-emulation.
pub fn spec_link_bench(rom: &str, bios_path: &str, contract: LinkContract, delay: isize, timeout_frames: isize) -> i32 {
    let mut verdict = 0;
    macro_rules! require {
        ($cond:expr, $msg:expr $(,)?) => {
            if !$cond {
                println!("SPECBENCH FAIL: {}", $msg);
                verdict = 1;
            }
        };
    }

    let report = |tag: &str, r: &SpecRun, base: &SpecRun| {
        println!(
            "SPECBENCH {tag}: steps={} hits={} misses={} rollbacks={} replay_cyc={} overrun={} match={} cpu={:.1}ms",
            r.steps,
            r.hits,
            r.misses,
            r.rollbacks,
            r.replay_cycles,
            r.replay_overrun,
            r.hash0 == base.hash0 && r.hash1 == base.hash1,
            r.cpu_ms
        );
    };

    let base = run_spec_link(rom, bios_path, contract, false, delay, 0, timeout_frames, true, false);
    require!(base.done0 && base.done1, "reference (OFF) never finished");
    report(&format!("OFF        (delay {delay})"), &base, &base);

    for d in [0, delay] {
        let new_p = run_spec_link(rom, bios_path, contract, true, d, 0, timeout_frames, true, false);
        report(&format!("ON new-pred (delay {d})"), &new_p, &base);
        let old_p = run_spec_link(rom, bios_path, contract, true, d, 0, timeout_frames, false, false);
        report(&format!("ON old-pred (delay {d})"), &old_p, &base);
        // Default predictor: MUST be exactly the blocking path, with no lossy overrun.
        require!(
            new_p.hash0 == base.hash0 && new_p.hash1 == base.hash1,
            format!("NEW predictor (delay {d}) diverged from blocking path")
        );
        require!(
            new_p.replay_overrun == 0,
            format!("NEW predictor (delay {d}) hit the lossy replay-overrun path")
        );
        // At real latency the echo predictor eliminates the rollback re-emulation
        // the old one wastes on the symmetric handshake.
        if d > 0 {
            require!(
                new_p.misses < old_p.misses,
                format!("NEW predictor did not cut mispredictions vs OLD (delay {d})")
            );
            require!(
                new_p.replay_cycles * 4 < old_p.replay_cycles,
                format!(
                    "NEW predictor did not slash re-emulation vs OLD (delay {d}): new {} vs old {}",
                    new_p.replay_cycles, old_p.replay_cycles
                )
            );
            if old_p.hash0 != base.hash0 || old_p.hash1 != base.hash1 {
                println!(
                    "SPECBENCH note: OLD predictor diverged under thrash (overrun={}) — extreme rollback outran the log; the echo predictor avoids the regime entirely.",
                    old_p.replay_overrun
                );
            }
        }
    }

    if verdict == 0 {
        println!(
            "SPECBENCH: PASS (echo predictor bit-identical AND cuts rollback re-emulation, {})",
            link_desc(contract)
        );
    } else {
        println!("SPECBENCH: FAIL");
    }
    verdict
}

// PORT: Nim's `tick` / `feed_remote` raise StateError on a failed
// checkpoint load, uncaught here; the Rust ones return it.
fn tick(sess: &mut RollbackSession, local_bits: u16) -> RollbackStatus {
    match tick_session(sess, local_bits) {
        Ok(v) => v,
        Err(e) => die(&format!("{} [StateError]", e.msg)),
    }
}

fn feed(sess: &mut RollbackSession, frame: isize, bits: u16) {
    if let Err(e) = feed_remote(sess, frame, bits) {
        die(&format!("{} [StateError]", e.msg));
    }
}

/// Two RollbackSessions, peer A driving player 0 and peer B player 1, each
/// with its own 2-core link, exchanging only per-frame inputs over DELAY.
/// Both must match a ground-truth run with all inputs known upfront and
/// agree with each other.
pub fn rollback_net_test(rom: &str, bios_path: &str) -> i32 {
    const FRAMES: isize = 120;
    const DELAY: isize = 3; // inputs arrive this many coordinator steps late
    const MAXAHEAD: isize = 12;
    let make_link = || -> Link {
        let mk = || make_test_gba(bios_path, rom);
        new_link(vec![mk(), mk()])
    };

    // Per-frame held-buttons per player, as a bitmask (bit i = Input(i)). Both
    // players change often so both peers exercise the rollback path.
    let mask = |s: &[Input]| -> u16 {
        let mut result = 0u16;
        for &i in s {
            result = result | (1u16 << i.ord());
        }
        result
    };
    let mut p0 = [0u16; FRAMES as usize];
    let mut p1 = [0u16; FRAMES as usize];
    for f in 0..FRAMES as usize {
        // PORT: set[Input] built in ordinal order, then masked.
        let mut s0: Vec<Input> = Vec::new();
        let mut s1: Vec<Input> = Vec::new();
        if f % 2 == 0 {
            s0.push(Input::A);
        }
        if f % 5 == 0 {
            s0.push(Input::RIGHT);
        }
        if f % 7 == 0 {
            s0.push(Input::START);
        }
        if f % 3 == 0 {
            s1.push(Input::B);
        }
        if f % 4 == 0 {
            s1.push(Input::LEFT);
        }
        if f % 9 == 0 {
            s1.push(Input::UP);
        }
        p0[f] = mask(&s0);
        p1[f] = mask(&s1);
    }

    let applyMask = |link: &mut Link, f: usize| {
        for i in 0..10isize {
            let inp = Input::from_ord(i).unwrap();
            handle_input(&mut link.cores[0], inp, ((p0[f] >> i) & 1) != 0);
            handle_input(&mut link.cores[1], inp, ((p1[f] >> i) & 1) != 0);
        }
    };
    let mut truth = make_link();
    for f in 0..FRAMES as usize {
        applyMask(&mut truth, f);
        step_frame_link(&mut truth);
    }
    let want = state_checksum(&mut truth);

    // Two peers. A = player 0 local, B = player 1 local.
    let mut a = new_rollback_session(make_link(), 0, MAXAHEAD, 120);
    let mut b = new_rollback_session(make_link(), 1, MAXAHEAD, 120);
    let mut q_ab: Vec<(isize, isize, u16)> = Vec::new(); // (deliver_at, frame, bits)
    let mut q_ba: Vec<(isize, isize, u16)> = Vec::new();
    let mut step: isize = 0;
    let cap = FRAMES * 20;
    while (a.head < FRAMES || b.head < FRAMES || a.confirmed < FRAMES - 1 || b.confirmed < FRAMES - 1) && step < cap {
        step += 1;
        let mut keepAB: Vec<(isize, isize, u16)> = Vec::new();
        for &m in &q_ab {
            if m.0 <= step {
                feed(&mut b, m.1, m.2);
            } else {
                keepAB.push(m);
            }
        }
        q_ab = keepAB;
        let mut keepBA: Vec<(isize, isize, u16)> = Vec::new();
        for &m in &q_ba {
            if m.0 <= step {
                feed(&mut a, m.1, m.2);
            } else {
                keepBA.push(m);
            }
        }
        q_ba = keepBA;
        if a.head < FRAMES && { let bits = p0[a.head as usize]; tick(&mut a, bits) } == rbAdvanced {
            q_ab.push((step + DELAY, a.head - 1, p0[(a.head - 1) as usize]));
        }
        if b.head < FRAMES && { let bits = p1[b.head as usize]; tick(&mut b, bits) } == rbAdvanced {
            q_ba.push((step + DELAY, b.head - 1, p1[(b.head - 1) as usize]));
        }
    }

    let mut ok = true;
    macro_rules! check {
        ($cond:expr, $msg:expr $(,)?) => {
            if !$cond {
                println!("ROLLBACKNET FAIL: {}", $msg);
                ok = false;
            }
        };
    }
    check!(a.head == FRAMES && b.head == FRAMES, "peers did not both reach the end");
    check!(a.confirmed == FRAMES - 1 && b.confirmed == FRAMES - 1, "peers did not fully confirm");
    check!(a.rollbacks > 0 && b.rollbacks > 0, "no rollbacks — test would be vacuous");
    check!(checksum(&mut a) == want, "peer A diverged from ground truth");
    check!(checksum(&mut b) == want, "peer B diverged from ground truth");
    check!(checksum(&mut a) == checksum(&mut b), "the two peers disagree (desync)");
    if ok {
        println!(
            "ROLLBACKNET: PASS ({FRAMES} frames, delay {DELAY}; A rollbacks={} stalls={}, B rollbacks={} stalls={}; both peers bit-identical to ground truth)",
            a.rollbacks, a.stalls, b.rollbacks, b.stalls
        );
        return 0;
    }
    println!("ROLLBACKNET: FAIL");
    1
}

/// Link sync checks on two RollbackSessions exchanging inputs over a delay
/// (as rollback_net_test). The fingerprints (rollback.rs sync_every) come
/// out at the same frames with the same values on both peers and as a
/// ground-truth run. Poking one side's copy of the friend's game makes the
/// next one differ. A re-sync as netplay.js does it (both stop at a frame,
/// swap their own game's state, start fresh sessions from the two states)
/// brings them back into agreement, and each player's own game is the
/// same state it was.
pub fn rollback_sync_test(rom: &str, bios_path: &str) -> i32 {
    const EVERY: isize = 30;
    const DELAY: isize = 3;
    const MAXAHEAD: isize = 12;
    let mk = || make_test_gba(bios_path, rom);
    let mask = |s: &[Input]| -> u16 {
        let mut result = 0u16;
        for &i in s {
            result = result | (1u16 << i.ord());
        }
        result
    };
    let p0 = |f: isize| -> u16 {
        let mut s: Vec<Input> = Vec::new();
        if f % 2 == 0 {
            s.push(Input::A);
        }
        if f % 5 == 0 {
            s.push(Input::RIGHT);
        }
        if f % 7 == 0 {
            s.push(Input::START);
        }
        mask(&s)
    };
    let p1 = |f: isize| -> u16 {
        let mut s: Vec<Input> = Vec::new();
        if f % 3 == 0 {
            s.push(Input::B);
        }
        if f % 4 == 0 {
            s.push(Input::LEFT);
        }
        if f % 9 == 0 {
            s.push(Input::UP);
        }
        mask(&s)
    };
    let fp = |link: &mut Link| -> u64 {
        let mut result = 0u64;
        for c in link.cores.iter_mut() {
            result = sync_hash(&state_bytes(c, false), result);
        }
        result
    };
    let apply = |link: &mut Link, f: isize, off: isize| {
        for i in 0..10isize {
            let inp = Input::from_ord(i).unwrap();
            handle_input(&mut link.cores[0], inp, ((p0(f + off) >> i) & 1) != 0);
            handle_input(&mut link.cores[1], inp, ((p1(f + off) >> i) & 1) != 0);
        }
    };

    let mut ok = true;
    macro_rules! check {
        ($cond:expr, $msg:expr $(,)?) => {
            if !$cond {
                println!("ROLLBACKSYNC FAIL: {}", $msg);
                ok = false;
            }
        };
    }

    // Both peers run to head == stopAt (frames [0, stopAt) simulated) and on
    // until both have every input: confirmed == stopAt-1, the re-sync barrier.
    let run = |a: &mut RollbackSession, b: &mut RollbackSession, stopAt: isize, off: isize| {
        let mut qab: Vec<(isize, isize, u16)> = Vec::new();
        let mut qba: Vec<(isize, isize, u16)> = Vec::new();
        let mut step: isize = 0;
        while (a.head < stopAt || b.head < stopAt || a.confirmed < stopAt - 1 || b.confirmed < stopAt - 1)
            && step < stopAt * 40
        {
            step += 1;
            let mut keep: Vec<(isize, isize, u16)> = Vec::new();
            for &m in &qab {
                if m.0 <= step {
                    feed(b, m.1, m.2);
                } else {
                    keep.push(m);
                }
            }
            qab = keep;
            keep = Vec::new();
            for &m in &qba {
                if m.0 <= step {
                    feed(a, m.1, m.2);
                } else {
                    keep.push(m);
                }
            }
            qba = keep;
            if a.head < stopAt && tick(a, p0(a.head + off)) == rbAdvanced {
                qab.push((step + DELAY, a.head - 1, p0(a.head - 1 + off)));
            }
            if b.head < stopAt && tick(b, p1(b.head + off)) == rbAdvanced {
                qba.push((step + DELAY, b.head - 1, p1(b.head - 1 + off)));
            }
        }
    };

    let prints = |s: &mut RollbackSession| -> Vec<(isize, u64)> { core::mem::take(&mut s.sync_out) };

    // Ground truth: one link, every input known, fingerprinted before each
    // EVERY-th frame as the sessions do.
    let mut truth = new_link(vec![mk(), mk()]);
    let mut want: Vec<(isize, u64)> = Vec::new();
    for f in 0..240isize {
        if f > 0 && f % EVERY == 0 {
            want.push((f, fp(&mut truth)));
        }
        apply(&mut truth, f, 0);
        step_frame_link(&mut truth);
    }
    want.push((240, fp(&mut truth)));

    // 1. Agreement: frames 0..179 on both, delayed inputs (rollbacks happen).
    let mut a = new_rollback_session(new_link(vec![mk(), mk()]), 0, MAXAHEAD, EVERY);
    let mut b = new_rollback_session(new_link(vec![mk(), mk()]), 1, MAXAHEAD, EVERY);
    run(&mut a, &mut b, 180, 0);
    let pa = prints(&mut a);
    let pb = prints(&mut b);
    // Frames 30..180: the state before 180 is final once frame 179's input is in.
    check!(pa.len() == 6, format!("peer A gave {} fingerprints for 180 frames, not 6 (30..180)", pa.len()));
    check!(pa == pb, "the peers' fingerprints differ with nothing wrong");
    check!(pa == want[0..6], "the fingerprints differ from the ground-truth run");
    check!(a.rollbacks > 0 && b.rollbacks > 0, "no rollbacks: the replay path went untested");

    // 2. Divergence: B's copy of A's game (core 0 on B) gets one EWRAM byte
    // A's never had; the next fingerprint must tell them apart.
    let ew = 0x02000100u32;
    let was = read_byte_internal(&mut b.link.cores[0], ew);
    write_byte_internal(&mut b.link.cores[0], ew, was ^ 0x5Au8);
    run(&mut a, &mut b, 240, 0);
    let da = prints(&mut a);
    let db = prints(&mut b);
    check!(da.len() == 2 && db.len() == 2, "expected fingerprints at 210 and 240");
    if da.len() == 2 && db.len() == 2 {
        check!(da[0].1 != db[0].1, "a poked copy went unnoticed at frame 210");
        check!(da == want[6..8], "the unpoked side drifted from the ground truth");
    }

    // 3. Re-sync at the barrier both now sit at (head 240, confirmed 239):
    // each side's own game is what it sends; both start fresh sessions.
    let aOwn = state_bytes(&mut a.link.cores[0], false);
    let bOwn = state_bytes(&mut b.link.cores[1], false);
    let fromStates = |local: isize| -> RollbackSession {
        let mut l = new_link(vec![mk(), mk()]);
        assert!(load_state_bytes(&mut l.cores[0], &aOwn));
        assert!(load_state_bytes(&mut l.cores[1], &bOwn));
        new_rollback_session(l, local, MAXAHEAD, EVERY)
    };
    let mut a2 = fromStates(0);
    let mut b2 = fromStates(1);
    check!(fingerprint(&mut a2) == fingerprint(&mut b2), "the re-synced sessions start apart");
    check!(state_bytes(&mut a2.link.cores[0], false) == aOwn, "A's own game changed in the re-sync");
    check!(state_bytes(&mut b2.link.cores[1], false) == bOwn, "B's own game changed in the re-sync");

    // 4. After it: agreement again, and with a run of the same two states with
    // every input known (frame numbers start at 0 again; inputs continue).
    run(&mut a2, &mut b2, 120, 240);
    let ra = prints(&mut a2);
    let rb2 = prints(&mut b2);
    let mut ref2 = new_link(vec![mk(), mk()]);
    assert!(load_state_bytes(&mut ref2.cores[0], &aOwn));
    assert!(load_state_bytes(&mut ref2.cores[1], &bOwn));
    let mut want2: Vec<(isize, u64)> = Vec::new();
    for f in 0..120isize {
        if f > 0 && f % EVERY == 0 {
            want2.push((f, fp(&mut ref2)));
        }
        apply(&mut ref2, f, 240);
        step_frame_link(&mut ref2);
    }
    want2.push((120, fp(&mut ref2)));
    check!(ra.len() == 4 && ra == rb2, "after the re-sync the peers still disagree");
    check!(ra == want2, "after the re-sync the peers differ from a run of the same states");

    if ok {
        println!(
            "ROLLBACKSYNC: PASS (fingerprints every {EVERY} frames match both peers and the ground truth; a poked copy caught at the next one; re-synced peers agree again; A rollbacks={}, B rollbacks={})",
            a.rollbacks, b.rollbacks
        );
        return 0;
    }
    println!("ROLLBACKSYNC: FAIL");
    1
}
