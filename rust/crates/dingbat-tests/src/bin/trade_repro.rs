// Cross-version trade reproduction harness (tests/trade_repro.nim; MANUAL
// regression tool, not part of CI).
//
// Drives two REAL Pokemon ROMs (FireRed = core 0, Emerald = core 1), each
// pre-positioned at the Cable Club, into the cross-version link trade and
// checks the multi-mode SIO exchange completes without the "communication
// error" teardown, over each link path (--path=):
//   lockstep  link.rs: new_link([fr, em]) + step_frame_link(); SIO resolved
//             in-process.
//   netcore   two NetCore peers (netcore.rs) over in-memory queues with a
//             network delay (--delay), like run_spec_link.
//   rollback  the browser's default online path: one RollbackSession over a
//             2-core Link; core 1's inputs arrive --delay frames late via
//             feed_remote(), so the exchange runs through re-simulation.
//
// REQUIRES THE REAL ROMS, each with its battery save as a sibling <rom>.sav,
// both players standing at the Cable Club trade table. The trade performs an
// in-game save, so re-copy the pristine .sav files before each run.
//
// RUN
//   trade_repro --path=<lockstep|netcore|rollback> \
//     <fr.gba> <em.gba> <nav.txt> <frames> <shotdir> \
//     [--delay=N] [--shots=N] [--no-shots] [--resync-at=N] [--state0=P] [--state1=P]
//
// PORT: the Nim build uses -d:linkTrace for the optional coalesce counter and
// the TRACELOG trace; both hooks are dropped in the Rust core, so
// coalesceEvents is always 0 and TRACELOG is ignored.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::input::*;
use dingbat_core::common::input::Input::*;
use dingbat_core::common::linkproto::crc32;
use dingbat_core::gba::*;
use std::io::Write;

// ---------------------------------------------------------------- nav script --

// PORT: `set[Input]` is a bit mask, bit = ordinal.
type InputSet = u32;

fn has(s: InputSet, i: Input) -> bool {
    s & (1 << i.ord()) != 0
}

#[derive(Clone, Default)]
struct Cmd {
    frame: isize,
    core: isize,
    held: InputSet,
}

fn parseButtons(toks: &[&str]) -> InputSet {
    let mut result: InputSet = 0;
    for t in toks {
        match t.to_ascii_uppercase().as_str() {
            "A" => result |= 1 << A.ord(),
            "B" => result |= 1 << B.ord(),
            "UP" => result |= 1 << UP.ord(),
            "DOWN" => result |= 1 << DOWN.ord(),
            "LEFT" => result |= 1 << LEFT.ord(),
            "RIGHT" => result |= 1 << RIGHT.ord(),
            "START" => result |= 1 << START.ord(),
            "SELECT" => result |= 1 << SELECT.ord(),
            "L" => result |= 1 << L.ord(),
            "R" => result |= 1 << R.ord(),
            "NONE" | "-" => {}
            _ => {}
        }
    }
    result
}

/// PORT: an uncaught Nim exception: its message, then exit 1.
fn unhandled(msg: &str, kind: &str) -> ! {
    eprintln!("Error: unhandled exception: {} [{}]", msg, kind);
    std::process::exit(1);
}

fn parseInt(s: &str) -> isize {
    match s.trim_start_matches('+').parse::<isize>() {
        Ok(v) if !s.is_empty() => v,
        _ => unhandled(&format!("invalid integer: {}", s), "ValueError"),
    }
}

// Nav line: "<frame> <core> <tok...>" sets that core's HELD buttons from <frame>
// onward (persists until the next line for that core). E.g. "120 0 A START".
fn loadScript(path: &str) -> Result<Vec<Cmd>, String> {
    if path.len() == 0 || !std::path::Path::new(path).is_file() {
        return Err(format!("nav script not found: {}", path));
    }
    let mut result = Vec::new();
    let text = std::fs::read(path).map_err(|e| e.to_string())?;
    for line in String::from_utf8_lossy(&text).lines() {
        let s = line.trim();
        if s.len() == 0 || s.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = s.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        result.push(Cmd { frame: parseInt(parts[0]), core: parseInt(parts[1]), held: parseButtons(&parts[2..]) });
    }
    Ok(result)
}

// heldPerFrame[core][f] = what core `core` holds while running frame f.
fn expandHeld(cmds: &[Cmd], frames: isize) -> [Vec<InputSet>; 2] {
    let mut result: [Vec<InputSet>; 2] = [vec![0; frames as usize], vec![0; frames as usize]];
    let mut held: [InputSet; 2] = [0; 2];
    let mut si = 0;
    for f in 0..frames {
        while si < cmds.len() && cmds[si].frame <= f {
            if cmds[si].core == 0 || cmds[si].core == 1 {
                held[cmds[si].core as usize] = cmds[si].held;
            }
            si += 1;
        }
        for c in 0..=1 {
            result[c][f as usize] = held[c];
        }
    }
    result
}

fn mask(s: InputSet) -> u16 {
    let mut result = 0u16;
    for &i in Input::ALL {
        if has(s, i) {
            result = result | (1u16 << i.ord());
        }
    }
    result
}

// Push a held-set change into a core as press/release edges.
fn applyHeld(g: &mut Gba, oldH: InputSet, newH: InputSet) {
    for &i in Input::ALL {
        let w = has(newH, i);
        if w != has(oldH, i) {
            handle_input(g, i, w);
        }
    }
}

// ---------------------------------------------------------- IWRAM + PPM dump --

// IWRAM (0x03000000) readers — bus.wram_chip, offset = addr & 0x7FFF.
fn iw32(g: &Gba, adr: isize) -> u32 {
    let o = (adr & 0x7FFF) as usize;
    let w = &g.bus.wram_chip;
    w[o] as u32 | ((w[o + 1] as u32) << 8) | ((w[o + 2] as u32) << 16) | ((w[o + 3] as u32) << 24)
}
fn iw16(g: &Gba, adr: isize) -> u16 {
    let o = (adr & 0x7FFF) as usize;
    g.bus.wram_chip[o] as u16 | ((g.bus.wram_chip[o + 1] as u16) << 8)
}
fn iw8(g: &Gba, adr: isize) -> u8 {
    g.bus.wram_chip[(adr & 0x7FFF) as usize]
}

fn dumpPPM(g: &Gba, path: &str) {
    let fb = &g.ppu.framebuffer;
    let mut out: Vec<u8> = Vec::with_capacity(15 + fb.len() * 3);
    out.extend_from_slice(b"P6\n240 160\n255\n");
    for &c in fb.iter() {
        out.push(((c & 0x1F) << 3) as u8); // R
        out.push((((c >> 5) & 0x1F) << 3) as u8); // G
        out.push((((c >> 10) & 0x1F) << 3) as u8); // B
    }
    if let Err(e) = std::fs::write(path, &out) {
        unhandled(&format!("cannot open: {}", path), "IOError");
    }
}

// ---------------------------------------------------- comm-error detector -----

// FireRed rev1 (BPRE 1.1) gLink fields.
const G_STATUS: isize = 0x03003F20; // gLinkStatus; bit 0x2000 = LINK_STAT_ERROR_CHECKSUM
const G_BADCHK: isize = 0x03003FC1; // gLink.badChecksum (nonzero once a checksum mismatch hits)

// Watches FireRed (core 0) for the trade "communication error" teardown. The
// link is "live" once SIOCNT enters an active multi mode (0x6xxx) or
// gLinkStatus's low byte is populated. From then on, SIOCNT reset to 0x2000
// WITH a gLinkStatus error bit, or a nonzero badChecksum, is the failure.
#[derive(Clone, Default)]
struct CommState {
    linkLive: bool, // reached the Cable Club link negotiation
    commError: bool,
    errFrame: isize,
    errKind: String,
}

fn observe(cs: &mut CommState, g0: &Gba, f: isize) {
    let sio = g0.serial.siocnt;
    let st = iw32(g0, G_STATUS);
    let bad = iw8(g0, G_BADCHK);
    if (sio & 0x6000u16) == 0x6000u16 || (st & 0x00FFu32) != 0 {
        cs.linkLive = true;
    }
    if cs.commError {
        return;
    }
    // Any high-16 gLinkStatus bit is a LINK_STAT_ERROR_* (checksum 0x2000 is
    // in the low half; lag-master is bit 16), so test both halves.
    let teardown = cs.linkLive && sio == 0x2000u16 && ((st & 0x2000u32) != 0 || (st >> 16) != 0);
    if teardown || bad != 0u8 {
        cs.commError = true;
        cs.errFrame = f;
        cs.errKind = if teardown {
            format!("teardown siocnt=0x2000 gLinkStatus={:08X}", st)
        } else {
            format!("badChecksum={:02X}", bad)
        };
    }
}

// ------------------------------------------------------------------ verdict ---

#[derive(Clone, Default)]
struct Verdict {
    path: String,
    reachedLink: bool,
    commError: bool,
    errFrame: isize,
    errKind: String,
    deadlock: bool,
    framesRun: isize,
    summary: String, // concise per-path metrics line
}

fn pass(v: &Verdict) -> bool {
    v.reachedLink && !v.commError && !v.deadlock
}

fn report(v: &Verdict) {
    println!("---- {} ----", v.path);
    println!("  {}", v.summary);
    println!(
        "  reached-link={} commError={}{} deadlock={} framesRun={}",
        v.reachedLink,
        v.commError,
        if v.commError { format!(" @f{} ({})", v.errFrame, v.errKind) } else { String::new() },
        v.deadlock,
        v.framesRun
    );
    if pass(v) {
        println!("{}: PASS (reached trade negotiation, no comm error, no deadlock)", v.path.to_ascii_uppercase());
    } else {
        let why = if !v.reachedLink {
            "never reached link negotiation"
        } else if v.commError {
            "communication error"
        } else if v.deadlock {
            "deadlock / did not complete"
        } else {
            "unknown"
        };
        println!("{}: FAIL ({})", v.path.to_ascii_uppercase(), why);
    }
}

// --------------------------------------------------------------- shared cfg ---

#[derive(Clone, Default)]
struct Config {
    rom0: String,
    rom1: String,
    state0: String, // optional .state files (full save states)
    state1: String,
    held: [Vec<InputSet>; 2], // heldPerFrame[core][frame]
    frames: isize,
    shotdir: String,
    shotEvery: isize,
    shots: bool,
    delay: isize,
    resyncAt: isize, // lockstep: -1 = never
}

fn mk(rom: &str, statePath: &str) -> Box<Gba> {
    let mut result = match new_gba("", rom, false, true, false) {
        Ok(g) => g,
        Err(e) => unhandled(&e.to_string(), "IOError"),
    };
    if let Err(e) = post_init(&mut result) {
        unhandled(&e.to_string(), "IOError");
    }
    enable_deterministic_rtc(&mut result, 1_700_000_000i64);
    if statePath.len() > 0 {
        if !load_state(&mut result, statePath) {
            println!("FATAL: could not load state {}", statePath);
            std::process::exit(2);
        }
        println!("loaded state {}", statePath);
    }
    result
}

fn shoot(cfg: &Config, g0: &Gba, g1: &Gba, f: isize) {
    if !cfg.shots {
        return;
    }
    if f % cfg.shotEvery != 0 && f != cfg.frames {
        return;
    }
    let dir = std::path::Path::new(&cfg.shotdir);
    dumpPPM(g0, &dir.join(format!("c0_f{:05}.ppm", f)).to_string_lossy());
    dumpPPM(g1, &dir.join(format!("c1_f{:05}.ppm", f)).to_string_lossy());
}

// ------------------------------------------------------------ path: lockstep --

fn runLockstep(cfg: &Config) -> Verdict {
    let mut result = Verdict { path: "lockstep".to_string(), ..Default::default() };
    let g0 = mk(&cfg.rom0, &cfg.state0);
    let g1 = mk(&cfg.rom1, &cfg.state1);
    // PORT: the link owns both machines: g0 / g1 are lnk.cores[0] / [1].
    let mut lnk = new_link(vec![g0, g1]);
    // PORT: dropped when defined(linkTrace) (the coalesce/round/big-step hooks
    // and the TRACELOG writer).
    let coalesce = 0;
    let mut cs = CommState::default();
    let mut prev: [InputSet; 2] = [0; 2];
    for f in 0..cfg.frames {
        if f == cfg.resyncAt {
            let images = [state_bytes(&mut lnk.cores[0], false), state_bytes(&mut lnk.cores[1], false)];
            let mut fresh: Vec<Box<Gba>> = Vec::new();
            for (c, rom) in [&cfg.rom0, &cfg.rom1].into_iter().enumerate() {
                let mut g = mk(rom, "");
                assert!(load_state_bytes(&mut g, &images[c]), "re-sync load");
                enable_deterministic_rtc(&mut g, 1_700_000_000i64);
                fresh.push(g);
            }
            lnk = new_link(fresh);
            prev = [0, 0];
            println!("re-sync at frame {}: cores rebuilt", f);
        }
        for c in 0..=1 {
            applyHeld(&mut lnk.cores[c], prev[c], cfg.held[c][f as usize]);
            prev[c] = cfg.held[c][f as usize];
        }
        step_frame_link(&mut lnk);
        observe(&mut cs, &lnk.cores[0], f);
        shoot(cfg, &lnk.cores[0], &lnk.cores[1], f + 1);
    }
    result.reachedLink = cs.linkLive;
    result.commError = cs.commError;
    result.errFrame = cs.errFrame;
    result.errKind = cs.errKind;
    result.framesRun = cfg.frames;
    result.summary = format!("frames={} coalesceEvents={}", cfg.frames, coalesce);
    if coalesce != 0 {
        result.summary.push_str(" (WARN: expected 0 coalesce events)");
    }
    result
}

// ------------------------------------------------------------- path: netcore --

// In-flight message queues (deliver_at_step, frame_bytes) — like run_spec_link.
fn collect(src: &mut NetCore, dst: &mut Vec<(isize, Vec<u8>)>, step: isize, delay: isize) {
    let due = step + if src.hello == hsDone && delay > 0 { delay } else { 0 };
    for fr in take_outgoing(src) {
        dst.push((due, fr));
    }
}

fn deliver(q: &mut Vec<(isize, Vec<u8>)>, dst: &mut NetCore, step: isize) {
    let mut keep: Vec<(isize, Vec<u8>)> = Vec::new();
    for (due, data) in core::mem::take(q) {
        if due <= step {
            if let Err(e) = feed_net_core(dst, &data) {
                unhandled(&e.msg, "LinkProtoError");
            }
        } else {
            keep.push((due, data));
        }
    }
    *q = keep;
}

fn read_rom(path: &str) -> Vec<u8> {
    match std::fs::read(path) {
        Ok(b) => b,
        Err(_) => unhandled(&format!("cannot open: {}", path), "IOError"),
    }
}

fn runNetcore(cfg: &Config) -> Verdict {
    let mut result = Verdict { path: "netcore".to_string(), ..Default::default() };
    let g0 = mk(&cfg.rom0, &cfg.state0);
    let g1 = mk(&cfg.rom1, &cfg.state1);
    // PORT: dropped when defined(linkTrace) (the TRACELOG writer).
    let crc0 = crc32(&read_rom(&cfg.rom0));
    let crc1 = crc32(&read_rom(&cfg.rom1));
    // strict_crc=false is REQUIRED for cross-version (different CRCs, link-compatible).
    // PORT: each NetCore owns its machine: g0 / g1 are nc0.gba / nc1.gba.
    let mut nc0 = new_net_core(g0, 0, crc0, false, NETLINK_LEAD, NETLINK_LEAD, false, true);
    let mut nc1 = new_net_core(g1, 1, crc1, false, NETLINK_LEAD, NETLINK_LEAD, false, true);

    let mut q01: Vec<(isize, Vec<u8>)> = Vec::new();
    let mut q10: Vec<(isize, Vec<u8>)> = Vec::new();
    let mut step: isize = 0;

    // Per-core nav cadence: before running frame k, hold heldPerFrame[c][k].
    let mut prev: [InputSet; 2] = [0; 2];
    let mut framedone: [isize; 2] = [0; 2];
    let setHeld = |nc: &mut NetCore, prev: &mut [InputSet; 2], c: usize, f: isize| {
        let nf = cfg.held[c][f.min(cfg.frames - 1) as usize];
        applyHeld(&mut nc.gba, prev[c], nf);
        prev[c] = nf;
    };
    setHeld(&mut nc0, &mut prev, 0, 0);
    setHeld(&mut nc1, &mut prev, 1, 0);

    let mut cs = CommState::default();
    let mut lastProgress: isize = 0;
    let mut iter: isize = 0;
    let cap = cfg.frames * 200 + 100_000;
    const STUCK: isize = 200_000;
    while iter < cap {
        iter += 1;
        step += 1;
        deliver(&mut q01, &mut nc1, step);
        deliver(&mut q10, &mut nc0, step);
        let r0 = try_advance(&mut nc0);
        collect(&mut nc0, &mut q01, step, cfg.delay);
        let r1 = try_advance(&mut nc1);
        collect(&mut nc1, &mut q10, step, cfg.delay);
        if r1 == naFrame {
            framedone[1] += 1;
            setHeld(&mut nc1, &mut prev, 1, framedone[1]);
            lastProgress = iter;
        }
        if r0 == naFrame {
            framedone[0] += 1;
            setHeld(&mut nc0, &mut prev, 0, framedone[0]);
            lastProgress = iter;
            observe(&mut cs, &nc0.gba, framedone[0]);
            shoot(cfg, &nc0.gba, &nc1.gba, framedone[0]);
        }
        if framedone[0] >= cfg.frames && framedone[1] >= cfg.frames {
            break;
        }
        if iter - lastProgress > STUCK {
            result.deadlock = true;
            break;
        }
    }

    result.reachedLink = cs.linkLive;
    result.commError = cs.commError;
    result.errFrame = cs.errFrame;
    result.errKind = cs.errKind;
    result.framesRun = framedone[0];
    result.summary = format!(
        "delay={} f0={} f1={} steps={} stalls={}+{}",
        cfg.delay, framedone[0], framedone[1], step, nc0.stall_count, nc1.stall_count
    );
    result
}

// ------------------------------------------------------------ path: rollback --

fn runRollback(cfg: &Config) -> Verdict {
    let mut result = Verdict { path: "rollback".to_string(), ..Default::default() };
    let g0 = mk(&cfg.rom0, &cfg.state0);
    let g1 = mk(&cfg.rom1, &cfg.state1);
    // PORT: the session's link owns both machines: g0 / g1 are
    // sess.link.cores[0] / [1].
    let lnk = new_link(vec![g0, g1]);
    let mut sess = new_rollback_session(lnk, 0, 12isize.max(cfg.delay + 6), 120);
    // Precompute per-frame input masks: core 0 local (drives tick), core 1 remote.
    let mut p0 = vec![0u16; cfg.frames as usize];
    let mut p1 = vec![0u16; cfg.frames as usize];
    for f in 0..cfg.frames as usize {
        p0[f] = mask(cfg.held[0][f]);
        p1[f] = mask(cfg.held[1][f]);
    }

    // PORT: dropped when defined(linkTrace) (the coalesce hook).
    let coalesce = 0;

    // PORT: Nim lets a StateError out of tick / feed_remote escape main.
    let ok = |r: Result<(), StateError>| {
        if let Err(e) = r {
            unhandled(&e.msg, "StateError");
        }
    };

    let mut cs = CommState::default();
    let mut fedUpTo: isize = -1;
    let mut steps: isize = 0;
    let stepCap = cfg.frames * 4 + 1000;
    while sess.confirmed < cfg.frames - 1 && steps < stepCap {
        steps += 1;
        if sess.head < cfg.frames {
            let bits = p0[sess.head as usize];
            let stt = match tick_session(&mut sess, bits) {
                Ok(s) => s,
                Err(e) => unhandled(&e.msg, "StateError"),
            };
            if stt == rbStalled {
                if fedUpTo + 1 < cfg.frames {
                    fedUpTo += 1;
                    ok(feed_remote(&mut sess, fedUpTo, p1[fedUpTo as usize]));
                }
                continue;
            }
        }
        // Release remote inputs DELAY frames behind the local head.
        let due = if sess.head < cfg.frames { sess.head - 1 - cfg.delay } else { cfg.frames - 1 };
        while fedUpTo < due && fedUpTo + 1 < cfg.frames {
            fedUpTo += 1;
            ok(feed_remote(&mut sess, fedUpTo, p1[fedUpTo as usize]));
        }
        let cf = sess.head - 1;
        if cf >= 0 {
            observe(&mut cs, &sess.link.cores[0], cf);
            if (cf + 1) % cfg.shotEvery == 0 {
                shoot(cfg, &sess.link.cores[0], &sess.link.cores[1], cf + 1);
            }
        }
    }

    // Deadlock: ran out of the step budget before every frame confirmed.
    result.deadlock = sess.confirmed < cfg.frames - 1;
    result.reachedLink = cs.linkLive;
    result.commError = cs.commError;
    result.errFrame = cs.errFrame;
    result.errKind = cs.errKind;
    result.framesRun = sess.head;
    result.summary = format!(
        "delay={} head={} confirmed={} rollbacks={} stalls={} coalesceEvents={}",
        cfg.delay, sess.head, sess.confirmed, sess.rollbacks, sess.stalls, coalesce
    );
    if coalesce != 0 {
        result.summary.push_str(" (WARN: expected 0 coalesce events)");
    }
    result
}

// ---------------------------------------------------------------------- main --

fn main() {
    let mut pathSel = std::env::var("TRADE_PATH").unwrap_or_default();
    // env PATH is only honoured if it happens to name a valid path (never the
    // system PATH), so the shell's PATH does not accidentally select a mode.
    let envPath = std::env::var("PATH").unwrap_or_default();
    if pathSel.len() == 0 && ["lockstep", "netcore", "rollback"].contains(&envPath.as_str()) {
        pathSel = envPath;
    }
    let mut pos: Vec<String> = Vec::new();
    let mut state0 = String::new();
    let mut state1 = String::new();
    let mut delay: isize = 0;
    let mut shotEvery: isize = 300;
    let mut shots = true;
    let mut resyncAt: isize = -1;
    for a in std::env::args().skip(1) {
        if let Some(v) = a.strip_prefix("--path=") {
            pathSel = v.to_string();
        } else if let Some(v) = a.strip_prefix("--state0=") {
            state0 = v.to_string();
        } else if let Some(v) = a.strip_prefix("--state1=") {
            state1 = v.to_string();
        } else if let Some(v) = a.strip_prefix("--delay=") {
            delay = parseInt(v);
        } else if let Some(v) = a.strip_prefix("--shots=") {
            shotEvery = parseInt(v);
        } else if a == "--no-shots" {
            shots = false;
        } else if let Some(v) = a.strip_prefix("--resync-at=") {
            resyncAt = parseInt(v);
        } else if a.starts_with("--") {
            println!("unknown flag: {}", a);
            std::process::exit(1);
        } else {
            pos.push(a);
        }
    }

    if pos.len() < 5 || !["lockstep", "netcore", "rollback"].contains(&pathSel.as_str()) {
        println!(
            "usage: trade_repro --path=<lockstep|netcore|rollback> <fr.gba> <em.gba> <nav.txt> <frames> <shotdir> [--delay=N] [--shots=N] [--no-shots]"
        );
        std::process::exit(1);
    }

    let mut cfg = Config {
        rom0: pos[0].clone(),
        rom1: pos[1].clone(),
        state0,
        state1,
        frames: parseInt(&pos[3]),
        shotdir: pos[4].clone(),
        shotEvery,
        shots,
        delay,
        resyncAt,
        ..Default::default()
    };
    let script = match loadScript(&pos[2]) {
        Ok(s) => s,
        Err(msg) => unhandled(&msg, "IOError"),
    };
    cfg.held = expandHeld(&script, cfg.frames);
    if cfg.shots {
        let _ = std::fs::create_dir_all(&cfg.shotdir);
    }

    println!(
        "trade_repro path={} frames={} delay={} fr={} em={}",
        pathSel, cfg.frames, cfg.delay, cfg.rom0, cfg.rom1
    );
    let _ = std::io::stdout().flush();
    let v = match pathSel.as_str() {
        "lockstep" => runLockstep(&cfg),
        "netcore" => runNetcore(&cfg),
        _ => runRollback(&cfg),
    };
    report(&v);
    std::process::exit(if pass(&v) { 0 } else { 1 });
}
