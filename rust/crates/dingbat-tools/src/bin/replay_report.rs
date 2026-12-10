//! Port of tools/replay_report.nim: replay a bug report the iOS app made
//! after a core fault (report version 2) from where the device's game last
//! started fresh, holding the report's buttons frame by frame, and stop
//! where the core faults.
//!
//!   ./replay_report <rom> <report.json> [--after N] [--shot out.ppm]
//!
//! PORT: Nim catches the fault (`except Exception`) and goes on; a Rust
//! panic aborts. A panic hook prints the same verdict and "stopped on
//! replay frame ..." lines (the name is `panic`, the location stands in for
//! the stack trace) and exits 0. Its --shot is the last finished frame (the
//! hook cannot reach the machine), not the half-drawn faulting one. A
//! StateError from the run-ahead apply is caught as in Nim.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../../../dingbat-tests/src/support/json_lite.rs"]
mod json_lite;

use dingbat_core::common::input::Input;
use dingbat_core::common::serialize::{StateError, last_state_error};
use dingbat_core::{gb, gba};
use dingbat_tools::nimstd::*;
use json_lite::*;
use std::cell::RefCell;

fn usage() -> ! {
    println!("usage: replay_report <rom> <report.json> [--after N] [--shot out.ppm]");
    std::process::exit(2);
}

fn write_ppm(path: &str, fb: &[u16], w: isize, h: isize) {
    let mut f: Vec<u8> = format!("P6\n{} {}\n255\n", w, h).into_bytes();
    for &p in fb {
        for sh in [0, 5, 10] {
            let c = ((p >> sh) & 0x1F) as isize;
            f.push(((c << 3) | (c >> 2)) as u8);
        }
    }
    write_file(path, &f);
}

/// Nim `node{key}`: nil (None) when missing or not an object.
fn jget<'a>(n: Option<&'a JsonNode>, key: &str) -> Option<&'a JsonNode> {
    match n {
        Some(x) if x.has_key(key) => Some(x.get(key)),
        _ => None,
    }
}

/// Nim `node[key]`: KeyError when missing.
fn jidx<'a>(n: &'a JsonNode, key: &str) -> &'a JsonNode {
    if !n.has_key(key) {
        unhandled(&format!("key not found: {}", key), "KeyError");
    }
    n.get(key)
}

fn get_str(n: Option<&JsonNode>) -> String {
    n.map(|x| x.get_str()).unwrap_or_default()
}

fn get_int(n: Option<&JsonNode>) -> isize {
    n.map(|x| x.get_int()).unwrap_or(0)
}

fn get_bool(n: Option<&JsonNode>) -> bool {
    matches!(n, Some(JsonNode::Bool(true)))
}

/// std/base64 `decode` (standard and URL alphabets, trailing whitespace and
/// `=` stripped, whitespace skipped between quads).
fn decode(s: &str) -> Vec<u8> {
    let s = s.as_bytes();
    let mut result: Vec<u8> = Vec::new();
    if s.len() == 0 {
        return result;
    }
    let table = |ch: u8| -> u8 {
        match ch {
            b'A'..=b'Z' => ch - 0x41,
            b'a'..=b'z' => ch - 0x47,
            b'0'..=b'9' => ch + 4,
            b'+' | b'-' => 0x3E,
            b'/' | b'_' => 0x3F,
            _ => 255,
        }
    };
    let mut input_index: usize = 0;
    let mut input_len = s.len();
    macro_rules! input_char {
        () => {{
            let x = table(s[input_index]);
            if x == 255 {
                unhandled(
                    &format!(
                        "Invalid base64 format character `{}` (ord {}) at location {}.",
                        s[input_index] as char, s[input_index], input_index
                    ),
                    "ValueError",
                );
            }
            input_index += 1;
            x as u32
        }};
    }
    while input_len > 0 && matches!(s[input_len - 1], b'\n' | b'\r' | b' ' | b'=') {
        input_len -= 1;
    }
    let input_ends = input_len as isize - 4;
    while input_index as isize <= input_ends {
        while matches!(s[input_index], b'\n' | b'\r' | b' ') {
            input_index += 1;
        }
        if input_index as isize > input_ends {
            break;
        }
        let a = input_char!();
        let b = input_char!();
        let c = input_char!();
        let d = input_char!();
        result.push(((a << 2) | (b >> 4)) as u8);
        result.push(((b << 4) | (c >> 2)) as u8);
        result.push(((c << 6) | d) as u8);
    }
    let left_len = ((input_index as isize - input_len as isize) % 4).abs();
    if left_len == 2 {
        let a = input_char!();
        let b = input_char!();
        result.push(((a << 2) | (b >> 4)) as u8);
    } else if left_len == 3 {
        let a = input_char!();
        let b = input_char!();
        let c = input_char!();
        result.push(((a << 2) | (b >> 4)) as u8);
        result.push(((b << 4) | (c >> 2)) as u8);
    }
    result
}

fn fnv64(s: &[u8]) -> u64 {
    let mut result = 14695981039346656037u64;
    for &c in s {
        result = (result ^ c as u64).wrapping_mul(1099511628211u64);
    }
    result
}

/// What the fault path prints: the check tally, where the replay is, and
/// the last finished frame for --shot (see the header).
#[derive(Default)]
struct Progress {
    checks_len: usize,
    matched: isize,
    last_match: isize,
    first_miss: isize,
    f: isize,
    from_frame: isize,
    shot: String,
    fb: Vec<u16>,
    w: isize,
    h: isize,
}

thread_local! {
    static PROGRESS: RefCell<Progress> = RefCell::new(Progress::default());
}

fn verdict(p: &Progress) {
    if p.checks_len == 0 {
        return;
    }
    if p.first_miss >= 0 {
        println!(
            "left the device's path: state differs from the device's at frame {}{}",
            p.first_miss,
            if p.last_match >= 0 { format!(" (matched through frame {})", p.last_match) } else { String::new() }
        );
    } else {
        println!(
            "matched the device's state at all {} of {} checks{}",
            p.matched,
            p.checks_len,
            if p.last_match >= 0 { format!(" (last at frame {})", p.last_match) } else { String::new() }
        );
    }
}

/// The `except Exception` branch.
fn stopped(p: &Progress, name: &str, msg: &str, trace: &str) {
    let at = if p.from_frame >= 0 { format!(" (frame {})", p.from_frame + p.f) } else { String::new() };
    verdict(p);
    println!("stopped on replay frame {}{}: {}: {}", p.f, at, name, msg);
    if trace.len() > 0 {
        println!("{}", trace);
    } else {
        println!("(build with --stackTrace:on --lineTrace:on for where)");
    }
    if p.shot.len() > 0 {
        write_ppm(&p.shot, &p.fb, p.w, p.h);
    }
}

enum Core {
    Gb(Box<gb::Gb>),
    Gba(Box<gba::Gba>),
}

fn main() {
    dingbat_tools::nimstd::install_local_zone_offset();
    let args = command_line_params();
    if args.len() < 2 {
        usage();
    }
    let rom_path = args[0].clone();
    let report = match parse_json(&String::from_utf8_lossy(&read_file(&args[1]))) {
        Ok(j) => j,
        Err(e) => unhandled(&e, "JsonParsingError"),
    };
    let rep = Some(&report);
    let mut after: isize = 0;
    let mut shot = String::new();
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--after" => {
                if i + 1 >= args.len() {
                    unhandled(&format!("index {} not in 0 .. {}", i + 1, args.len() - 1), "IndexDefect");
                }
                after = parse_int(&args[i + 1]);
                i += 2;
            }
            "--shot" => {
                if i + 1 >= args.len() {
                    unhandled(&format!("index {} not in 0 .. {}", i + 1, args.len() - 1), "IndexDefect");
                }
                shot = args[i + 1].clone();
                i += 2;
            }
            _ => usage(),
        }
    }
    if get_str(jget(rep, "kind")) != "dingbat-bug-report" {
        quit_msg("not a dingbat bug report");
    }
    let power_on = jget(rep, "replay").is_some() && get_bool(jget(Some(jidx(&report, "replay")), "fromPowerOn"));
    let state_node = jget(rep, "state");
    if state_node.is_none() {
        // PORT: Nim reads `.kind` of a nil node here and dies of SIGSEGV
        eprintln!("SIGSEGV: Illegal storage access. (Attempt to read from nil?)");
        std::process::exit(139);
    }
    if !matches!(state_node, Some(JsonNode::Str(_))) && !power_on {
        quit_msg("the report has nothing to start from");
    }
    let image = if power_on { Vec::new() } else { decode(&jidx(&report, "state").get_str()) };
    let mut buttons: Vec<u16> = Vec::new();
    let mut from_frame: isize = -1;
    if jget(rep, "replay").is_some() {
        // Runs: uint16 buttons then uint32 frames held, little-endian.
        let raw = decode(&jidx(jidx(&report, "replay"), "runs").get_str());
        for k in 0..raw.len() / 6 {
            let o = 6 * k;
            let mask = (raw[o] as u16) | ((raw[o + 1] as u16) << 8);
            let mut n: isize = 0;
            for b in 0..=3 {
                n = n | ((raw[o + 2 + b] as isize) << (8 * b));
            }
            for _ in 0..n {
                buttons.push(mask);
            }
        }
        from_frame = jidx(jidx(&report, "replay"), "fromFrame").get_int();
    }
    let mut checks: Vec<(isize, String)> = Vec::new();
    if jget(rep, "replay").is_some() && jget(Some(jidx(&report, "replay")), "checks").is_some() {
        for item in jidx(jidx(&report, "replay"), "checks").get_str().split(',') {
            let kv: Vec<&str> = item.split(':').collect();
            if kv.len() == 2 {
                checks.push((parse_int(kv[0]), kv[1].to_string()));
            }
        }
    }
    let fault = jget(rep, "fault");
    if let Some(fl) = fault {
        println!(
            "reported: {} on frame {} (stop {})",
            jidx(fl, "message").get_str(),
            jidx(fl, "frame").get_int(),
            jidx(fl, "count").get_int()
        );
    }
    println!(
        "game: {} · from {} · {} frames of buttons",
        get_str(jget(rep, "game")),
        if power_on { "power-on".to_string() } else { get_str(jget(rep, "savedFrom")) },
        buttons.len()
    );

    let ext = split_file(&rom_path).2.to_ascii_lowercase();
    let is_gb = ext == ".gb" || ext == ".gbc" || ext == ".sgb";
    let mut core = if is_gb {
        let mut c = or_die(gb::new_gb("", &rom_path, true, false, false, false));
        gb::post_init(&mut c);
        c.cartridge.sav_path = String::new(); // never write the game's save
        // The app keeps a Game Boy Printer on every GB game's link port.
        gb::set_serial_driver(
            &mut c,
            gb::GbSerialDriver {
                kind: gb::GbSerialDriverKind::Printer(gb::GbPrinterDriver { printer: gb::new_gb_printer() }),
            },
        );
        if !power_on && !gb::load_state_bytes(&mut c, &image) {
            quit_msg(&format!("the state does not load: {}", last_state_error()));
        }
        Core::Gb(c)
    } else {
        let mut c = or_die(gba::new_gba("", &rom_path, false, true, false));
        or_die(gba::post_init(&mut c));
        if !power_on && !gba::load_state_bytes(&mut c, &image) {
            quit_msg(&format!("the state does not load: {}", last_state_error()));
        }
        Core::Gba(c)
    };

    fn hold(core: &mut Core, mask: u16) {
        for b in 0..=(Input::R as usize) {
            let down = (mask & (1u16 << b)) != 0;
            let inp = Input::from_ord(b as isize).unwrap();
            match core {
                Core::Gb(c) => gb::handle_input(c, inp, down),
                Core::Gba(c) => gba::handle_input(c, inp, down),
            }
        }
    }

    fn framebuffer(core: &Core) -> (&[u16], isize, isize) {
        match core {
            Core::Gb(c) => (&c.ppu.framebuffer, gb::GB_WIDTH, gb::GB_HEIGHT),
            Core::Gba(c) => (&c.ppu.framebuffer, 240, 160),
        }
    }

    PROGRESS.with_borrow_mut(|p| {
        p.checks_len = checks.len();
        p.last_match = -1;
        p.first_miss = -1;
        p.from_frame = from_frame;
        p.shot = shot.clone();
        if shot.len() > 0 {
            let (fb, w, h) = framebuffer(&core);
            p.fb = fb.to_vec();
            p.w = w;
            p.h = h;
        }
    });
    std::panic::set_hook(Box::new(|info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            String::new()
        };
        let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        PROGRESS.with(|p| match p.try_borrow() {
            Ok(p) => stopped(&p, "panic", &msg, &loc),
            Err(_) => println!("stopped: panic: {} at {}", msg, loc),
        });
        let _ = std::io::Write::flush(&mut std::io::stdout());
        std::process::exit(0);
    }));

    let mut ci: usize = 0;
    let mut check_state = |core: &mut Core, frame: isize| {
        while ci < checks.len() && checks[ci].0 < frame {
            ci += 1;
        }
        if ci < checks.len() && checks[ci].0 == frame {
            let p = match core {
                Core::Gb(c) => gb::state_payload(c),
                Core::Gba(c) => gba::state_payload(c),
            };
            if to_hex(fnv64(&p), 16) == checks[ci].1 {
                PROGRESS.with_borrow_mut(|pr| {
                    pr.matched += 1;
                    pr.last_match = frame;
                });
            } else if PROGRESS.with_borrow(|pr| pr.first_miss) < 0 {
                PROGRESS.with_borrow_mut(|pr| pr.first_miss = frame);
            }
        }
    };

    let total = buttons.len() as isize + after;
    let mut f: isize = 0;
    let r: Result<(), StateError> = (|| {
        while f < total {
            if from_frame >= 0 {
                check_state(&mut core, from_frame + f);
            }
            let mask = if f < buttons.len() as isize { buttons[f as usize] } else { 0u16 };
            hold(&mut core, mask);
            match &mut core {
                Core::Gb(c) => gb::step_frame(c),
                Core::Gba(c) => gba::step_frame(c),
            }
            if (mask & 0x8000u16) != 0 {
                // run-ahead: its own state back on
                match &mut core {
                    Core::Gb(c) => {
                        let p = gb::state_payload(c);
                        gb::apply_state_payload(c, &p)?;
                    }
                    Core::Gba(c) => {
                        let p = gba::state_payload(c);
                        gba::apply_state_payload(c, &p)?;
                    }
                }
            }
            f += 1;
            PROGRESS.with_borrow_mut(|p| {
                p.f = f;
                if p.shot.len() > 0 {
                    let (fb, _, _) = framebuffer(&core);
                    p.fb.copy_from_slice(fb);
                }
            });
        }
        Ok(())
    })();
    if let Err(e) = r {
        PROGRESS.with_borrow_mut(|p| {
            p.f = f;
            if p.shot.len() > 0 {
                let (fb, _, _) = framebuffer(&core);
                p.fb.copy_from_slice(fb);
            }
        });
        PROGRESS.with_borrow(|p| stopped(p, "StateError", &e.msg, ""));
        std::process::exit(0);
    }
    let (matched, first_miss, last_match) = PROGRESS.with_borrow(|p| (p.matched, p.first_miss, p.last_match));
    PROGRESS.with_borrow(|p| verdict(p));
    println!("replayed {} frames without a fault", f);
    if fault.is_some()
        && get_int(jget(fault, "count")) > 0
        && first_miss < 0
        && checks.len() > 0
        && f >= buttons.len() as isize
    {
        println!("the device faulted on the last of them; the replay matched it all the way and ran it clean:");
        if power_on {
            println!("this build does not reach the fault (fixed, or another setting: see the report's settings)");
        } else {
            println!("this build has the fix, or what stopped the device is core state a save state does not hold");
        }
    }
    if shot.len() > 0 {
        let (fb, w, h) = framebuffer(&core);
        write_ppm(&shot, fb, w, h);
    }
    std::process::exit(1);
}
