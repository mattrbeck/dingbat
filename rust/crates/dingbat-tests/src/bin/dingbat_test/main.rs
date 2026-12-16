//! The single-ROM harness every ROM suite runs through (`tests/README.md`
//! lists the modes). dingbat_test_runner parses its stdout and exit codes.
//!
//! Split by what each part needs: `gb_modes.rs` / `gba_modes.rs` drive one
//! core; `link_modes.rs` holds every mode that needs link play, rollback or
//! rewind (`gb/link.rs`, `gba/link.rs`, `gba/netcore.rs`, `gba/netlink.rs`,
//! `gba/rollback.rs`, `common/linkproto.rs`, `common/linksync.rs`,
//! `common/rewind.rs`).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, non_camel_case_types, unused)]

/// The test output a machine was given (the core owns it).
macro_rules! tout {
    ($emu:expr) => {
        $emu.test_output.as_mut().unwrap()
    };
}

#[path = "../../support/gb_timed_input.rs"]
mod gb_timed_input;

mod gb_modes;
mod gba_modes;
mod link_modes;
mod link_net_modes;

use std::io::Write;

use dingbat_util::hash::fb_hash;
use dingbat_util::image;
use dingbat_util::num::{int_arg, parse_hex_int, parse_int};
use dingbat_util::opts::{Arg, Opts};

use dingbat_core::common::input::Input;
use dingbat_core::common::test_output::TestOutput;
use dingbat_core::gb as gbcore;
use dingbat_core::gba as gbacore;

use gb_modes::*;
use gb_timed_input::{TimedInput, TimedInputSyntax, arm_timed_inputs, parse_timed_inputs, timed_inputs_left};
use gba_modes::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TestMode {
    tmSerial,
    tmSram,
    tmMooneye,
    tmMgba,
    tmMgbaSuite,
    tmScreenshot,
    tmStateRoundtrip,
    tmRewindTest,
    tmLinkTest,
    tmNormLinkTest,
    tmNorm32LinkTest,
    tmAttachTest,
    tmNetLink,
    tmSpecLink,
    tmSpecLinkBench,
    tmRollback,
    tmRollbackNet,
    tmRollbackSync,
    tmGbLinkTest,
    tmJsmolka,
    tmFuzzArm,
    tmMagenGreen,
    tmMagenNoRed,
    tmGambatte,
    tmMicrotest,
    tmMbc30Test,
    tmDocboy,
}
use TestMode::*;

// ==================== Exit, output and parsing helpers ====================

/// Exit with `code`; stdout is flushed first (a LineWriter holds nothing
/// after a newline, but a partial line must not be lost).
pub fn quit(code: i32) -> ! {
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(code)
}

/// An unrecoverable error: the message to stderr, exit 1.
pub fn die(msg: &str) -> ! {
    let _ = std::io::stdout().flush();
    eprintln!("Error: unhandled exception: {msg}");
    quit(1)
}

/// Print a line of arbitrary bytes to stdout.
pub fn echo_bytes(b: &[u8]) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(b);
    let _ = o.write_all(b"\n");
    let _ = o.flush();
}

/// Write a line of arbitrary bytes to stderr.
pub fn stderr_line(b: &[u8]) {
    let mut o = std::io::stderr().lock();
    let _ = o.write_all(b);
    let _ = o.write_all(b"\n");
}

/// ASCII whitespace: space, tab, VT, CR, LF, FF.
fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | 0x0B | b'\r' | b'\n' | 0x0C)
}

/// Trim whitespace at both ends.
pub fn strip_ws(b: &[u8]) -> &[u8] {
    let mut a = 0;
    let mut e = b.len();
    while a < e && is_ws(b[a]) {
        a += 1;
    }
    while e > a && is_ws(b[e - 1]) {
        e -= 1;
    }
    &b[a..e]
}

pub fn strip_ws_str(s: &str) -> String {
    String::from_utf8_lossy(strip_ws(s.as_bytes())).into_owned()
}

/// Trim trailing whitespace.
pub fn strip_ws_end(b: &[u8]) -> &[u8] {
    let mut e = b.len();
    while e > 0 && is_ws(b[e - 1]) {
        e -= 1;
    }
    &b[..e]
}

/// Whether `n` occurs in `h`.
pub fn bytes_contains(h: &[u8], n: &[u8]) -> bool {
    if n.is_empty() {
        return true;
    }
    h.windows(n.len()).any(|w| w == n)
}

/// The variable, "" when unset.
pub fn get_env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

/// The file's extension with its dot, "" when it has none.
pub fn split_file_ext(path: &str) -> String {
    let b = path.as_bytes();
    let mut dot_pos = 0usize;
    let mut i = b.len();
    while i > 0 {
        i -= 1;
        if b[i] == b'/' || i == 0 {
            if dot_pos > i {
                return path[dot_pos..].to_string();
            }
            return String::new();
        } else if b[i] == b'.' && i > 0 && i < b.len() - 1 && b[i - 1] != b'/' && b[i + 1] != b'.' && dot_pos == 0 {
            dot_pos = i;
        }
    }
    String::new()
}

/// `path` with its extension replaced by `ext` (ext with its dot).
pub fn change_file_ext(path: &str, ext: &str) -> String {
    let b = path.as_bytes();
    let mut ext_pos: isize = -1;
    let mut i = b.len() as isize - 1;
    while i >= 1 {
        if b[i as usize] == b'.' {
            ext_pos = i;
            break;
        } else if b[i as usize] == b'/' {
            break;
        }
        i -= 1;
    }
    if ext_pos < 0 { format!("{path}{ext}") } else { format!("{}{ext}", &path[..ext_pos as usize]) }
}

/// The part after the last `/`.
pub fn extract_filename(path: &str) -> String {
    match path.rfind('/') {
        Some(p) => path[p + 1..].to_string(),
        None => path.to_string(),
    }
}

/// `a / b` on paths: an empty head gives the tail alone.
pub fn path_join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// A constructor's `IOError` that nothing catches.
pub fn ok_or_die<T>(r: std::io::Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => die(&format!("{e} [IOError]")),
    }
}

// ==================== shared helpers ====================

// BGR555 -> 8-bit greyscale, mapping DMG_COLORS to the mealybug expected values.
// DMG_COLORS (four greys, lightest first) -> greyscale [0xFF, 0xAA, 0x55, 0x00]
pub fn bgr555_to_grey(c: u16) -> u8 {
    const greys: [u8; 4] = [0xFFu8, 0xAA, 0x55, 0x00];
    let shade = gbcore::dmg_shade(c);
    if shade >= 0 {
        greys[shade as usize]
    } else {
        // Fallback for non-DMG colors: generic BGR555 to greyscale
        let r = (c & 0x1F) as isize * 255 / 31;
        let g = ((c >> 5) & 0x1F) as isize * 255 / 31;
        let b = ((c >> 10) & 0x1F) as isize * 255 / 31;
        ((r + g + b) / 3) as u8
    }
}

pub fn write_ppm(path: &str, buf: &[u16], w: isize, h: isize, color: bool) {
    let rgb = |c| if color { image::bgr555_rgb(c) } else { [bgr555_to_grey(c); 3] };
    if let Err(e) = std::fs::write(path, image::ppm(w as usize, h as usize, buf, rgb)) {
        die(&format!("cannot open: {path} ({e}) [IOError]"));
    }
}

/// `new_gba(actual_bios, rom, run_bios = false, use_hle = is_hle)` with a
/// fresh test output, then post_init: the `make_gba` every GBA mode repeats.
pub fn make_test_gba(bios_path: &str, rom: &str) -> Box<gbacore::Gba> {
    let is_hle = bios_path == "hle" || bios_path == "";
    let actual_bios = if is_hle { "" } else { bios_path };
    let mut result = ok_or_die(gbacore::new_gba(actual_bios, rom, false, is_hle, false));
    result.test_output = Some(Box::new(TestOutput::default()));
    ok_or_die(result.post_init());
    result
}

/// `new_gb("", rom, headless = true, run_bios = false)` with a fresh test
/// output, then post_init.
pub fn make_test_gb(rom: &str) -> Box<gbcore::Gb> {
    let mut result = ok_or_die(gbcore::new_gb("", rom, true, false, false, false));
    result.test_output = Some(Box::new(TestOutput::default()));
    result.post_init();
    result
}

// ==================== main ====================

fn main() {
    let mut rom_path = String::new();
    let mut rom_path2 = String::new();
    let mut bios_path = String::new();
    let mut mode = tmSerial;
    let mut timeout_frames: isize = 1800;
    let mut warmup_frames: isize = 600;
    let mut screenshot_path = String::new();
    let mut color_mode = false;
    let mut sio_driver = "null".to_string();
    let mut listen_port: isize = 0;
    let mut connect_to = String::new();
    let mut netlink_delay: isize = 0;
    let mut link_contract = lcMulti;
    let mut attach_after: isize = 10;
    let mut force_cgb = false;
    let mut force_dmg = false; // --dmg: run a CGB-flagged cart on DMG hardware
    let mut force_sgb = false; // --sgb: run the cart in a Super Game Boy
    let mut no_save = false; // --nosave: blank cart RAM and detach the .sav file
    let mut screen_check = false; // --screen-check: panel settled + not blank (see below)
    let mut console_text = false; // --console: print the text of libgba's console (GBA)
    let mut ed_breakpoint = false; // --ed-breakpoint: 0xED ends a run (wilbertpol mooneye)
    let mut bb_breakpoint = false; // --bb-breakpoint: LD B,B always ends a run (AGE)
    let mut model_override = String::new(); // mooneye per-model boot table (--model=dmg0|mgb|sgb|sgb2|cgb0|agb...)
    let mut max_fails: isize = 500; // fuzzarm mode: cap on reported failures per ROM
    let mut list_path = String::new(); // gambatte mode: batch list file
    let mut out_path = String::new(); // gambatte mode: verdict file (see gambatte_batch)
    let mut gambatte_frames: isize = GambatteFrames;
    let mut dump_tiles: isize = 0; // gambatte mode: dump the first N top-row tiles
    let mut presses: Vec<(isize, Input, bool)> = Vec::new(); // --press: (frame, button, down) on the GB frame loop
    let mut mbc30_screen = "rom".to_string(); // mbc30test mode: which of the ROM's two screens (rom|sram)
    let mut serial_pass = String::new(); // serial mode: the ROM's own pass text (default blargg's "Passed")
    let mut serial_fail = String::new(); // serial mode: the ROM's own failure text, ends the run early
    let mut timed_inputs: Vec<TimedInput> = Vec::new(); // --input: exact-time key changes (gb_timed_input.rs)

    let mut p = Opts::from_env();
    let mut positional = 0;
    while let Some(arg) = p.next() {
        match arg {
            Arg::Word(w) => {
                if positional == 0 {
                    rom_path = w;
                    positional += 1;
                } else if positional == 1 {
                    rom_path2 = w;
                    positional += 1;
                }
            }
            Arg::Opt(key, val) => match key.as_str() {
                "mode" => {
                    let v = p.value(val);
                    match v.to_ascii_lowercase().as_str() {
                        "serial" => mode = tmSerial,
                        "sram" => mode = tmSram,
                        "mooneye" => mode = tmMooneye,
                        "mgba" => mode = tmMgba,
                        "mgba-suite" => mode = tmMgbaSuite,
                        "screenshot" => mode = tmScreenshot,
                        "stateroundtrip" => mode = tmStateRoundtrip,
                        "rewindtest" => mode = tmRewindTest,
                        "linktest" => mode = tmLinkTest,
                        "normlinktest" => mode = tmNormLinkTest,
                        "norm32linktest" => mode = tmNorm32LinkTest,
                        "attachtest" => mode = tmAttachTest,
                        "netlink" => mode = tmNetLink,
                        "speclink" => mode = tmSpecLink,
                        "speclinkbench" => mode = tmSpecLinkBench,
                        "rollback" => mode = tmRollback,
                        "rollbacknet" => mode = tmRollbackNet,
                        "rollbacksync" => mode = tmRollbackSync,
                        "gblinktest" => mode = tmGbLinkTest,
                        "jsmolka" => mode = tmJsmolka,
                        "fuzzarm" => mode = tmFuzzArm,
                        "magen-green" => mode = tmMagenGreen,
                        "magen-nored" => mode = tmMagenNoRed,
                        "gambatte" => mode = tmGambatte,
                        "microtest" => mode = tmMicrotest,
                        "mbc30test" => mode = tmMbc30Test,
                        "docboy" => mode = tmDocboy,
                        _ => {
                            println!("Unknown mode: {v}");
                            quit(1);
                        }
                    }
                }
                "timeout" => {
                    let v = p.value(val);
                    timeout_frames = int_arg(&v);
                }
                "frames" => {
                    let v = p.value(val);
                    warmup_frames = int_arg(&v);
                }
                "screenshot" => {
                    let v = p.value(val);
                    screenshot_path = v;
                }
                "color" => color_mode = true,
                "cgb" => force_cgb = true,
                "dmg" => force_dmg = true,
                "sgb" => force_sgb = true,
                "nosave" => no_save = true,
                "screen-check" => screen_check = true,
                "console" => console_text = true,
                "ed-breakpoint" => ed_breakpoint = true,
                "bb-breakpoint" => bb_breakpoint = true,
                "model" => {
                    let v = p.value(val);
                    model_override = v.to_ascii_lowercase();
                }
                "cgb-rev" => {
                    // Sugar over --model for the CGB axis: --cgb-rev=D is --model=cgbd.
                    // Same variable, so the two cannot disagree.
                    let mut v = p.value(val);
                    v = v.to_ascii_lowercase();
                    let vb = v.as_bytes();
                    if vb.len() == 1 && (vb[0] == b'0' || (b'a'..=b'e').contains(&vb[0])) {
                        model_override = format!("cgb{v}");
                    } else {
                        model_override = v;
                    }
                }
                "bios" => {
                    let v = p.value(val);
                    bios_path = v;
                }
                "sio" => {
                    let v = p.value(val);
                    match v.to_ascii_lowercase().as_str() {
                        "null" => sio_driver = "null".to_string(),
                        "loopback" => sio_driver = "loopback".to_string(),
                        _ => {
                            println!("Unknown sio driver: {v}");
                            quit(1);
                        }
                    }
                }
                "listen" => {
                    let v = p.value(val);
                    listen_port = int_arg(&v);
                }
                "connect" => {
                    let v = p.value(val);
                    connect_to = v;
                }
                "netlink-delay-ms" => {
                    let v = p.value(val);
                    netlink_delay = int_arg(&v);
                }
                "link-contract" => {
                    let v = p.value(val);
                    match v.to_ascii_lowercase().as_str() {
                        "multi" => link_contract = lcMulti,
                        "normal" => link_contract = lcNormal,
                        "normal32" => link_contract = lcNormal32,
                        _ => {
                            println!("Unknown link contract: {v} (use multi, normal, or normal32)");
                            quit(1);
                        }
                    }
                }
                "attach-after" => {
                    let v = p.value(val);
                    attach_after = int_arg(&v);
                }
                "max-fails" => {
                    // fuzzarm: cap on reported failures; each costs two frames of
                    // button-ack.
                    let v = p.value(val);
                    max_fails = int_arg(&v);
                }
                "list" => {
                    let v = p.value(val);
                    list_path = v;
                }
                "out" => {
                    let v = p.value(val);
                    out_path = v;
                }
                "gambatte-frames" => {
                    let v = p.value(val);
                    gambatte_frames = int_arg(&v);
                }
                "press" => {
                    // --press=F:BTN[+BTN],... holds the buttons from frame F for 6 frames
                    // (a ROM's menu or "press every key" prompt; the bundle's rtc3test and
                    // tellinglys howtos). Buttons: a b select start up down left right.
                    let v = p.value(val);
                    for item in v.split(',') {
                        let parts: Vec<&str> = item.split(':').collect();
                        let f = int_arg(parts[0]);
                        // A missing `:BTN` part exits 1.
                        let Some(btns) = parts.get(1) else { die("index 1 not in 0 .. 0 [IndexDefect]") };
                        for b in btns.split('+') {
                            let inp = match b.to_ascii_lowercase().as_str() {
                                "a" => Input::A,
                                "b" => Input::B,
                                "select" => Input::SELECT,
                                "start" => Input::START,
                                "up" => Input::UP,
                                "down" => Input::DOWN,
                                "left" => Input::LEFT,
                                "right" => Input::RIGHT,
                                _ => {
                                    println!("Unknown button: {b}");
                                    quit(1);
                                }
                            };
                            presses.push((f, inp, true));
                            presses.push((f + 6, inp, false));
                        }
                    }
                }
                "mbc30-screen" => {
                    let v = p.value(val);
                    mbc30_screen = v.to_ascii_lowercase();
                }
                "serial-pass" => {
                    let v = p.value(val);
                    serial_pass = v;
                }
                "serial-fail" => {
                    let v = p.value(val);
                    serial_fail = v;
                }
                "input" => {
                    // --input=WHEN:KEY[+KEY]:press|release,... places each key change at
                    // an exact machine time (support/gb_timed_input.rs; README "Timed
                    // joypad input"). GB only; --press stays the between-frames form.
                    let v = p.value(val);
                    match parse_timed_inputs(&v) {
                        Ok(evs) => timed_inputs.extend(evs),
                        Err(e) => {
                            println!("Bad --input: {e} ({TimedInputSyntax})");
                            quit(1);
                        }
                    }
                }
                "dump-tiles" => {
                    let v = p.value(val);
                    dump_tiles = int_arg(&v);
                }
                _ => {}
            },
        }
    }

    if mode == tmGambatte {
        if list_path.len() == 0 {
            println!("gambatte mode wants --list=<file> (see gambatte_batch)");
            quit(1);
        }
        quit(gambatte_batch(&list_path, &out_path, gambatte_frames, dump_tiles));
    }

    if mode == tmDocboy {
        if list_path.len() == 0 {
            println!("docboy mode wants --list=<file> (see docboy_batch)");
            quit(1);
        }
        quit(docboy_batch(&list_path, &out_path));
    }

    // microtest takes EITHER one ROM (the original path, still used by hand) or
    // --list for the batched sweep the runner drives.
    if mode == tmMicrotest && list_path.len() > 0 {
        quit(microtest_batch(&list_path, &out_path));
    }

    if rom_path.len() == 0 {
        println!(
            "Usage: dingbat_test <rom_path> --mode <serial|sram|mooneye|mgba|mgba-suite|jsmolka|fuzzarm|microtest|screenshot|stateroundtrip> [--timeout <frames>] [--frames <warmup>] [--screenshot <path.ppm>] [--max-fails <n>] [--nosave] [--screen-check] [--cgb|--dmg|--sgb] [--cgb-rev <0|A|B|C|D|E>] [--model <token>]"
        );
        quit(1);
    }

    if mode == tmMbc30Test {
        quit(mbc30test_run(&rom_path, &mbc30_screen, force_dmg, timeout_frames));
    }
    if mode == tmStateRoundtrip {
        quit(state_roundtrip(&rom_path, &bios_path, warmup_frames));
    }
    if mode == tmRewindTest {
        quit(link_modes::rewind_test(&rom_path, &bios_path));
    }
    if mode == tmJsmolka {
        quit(jsmolka_test(&rom_path, &bios_path, timeout_frames));
    }
    if mode == tmFuzzArm {
        quit(fuzzarm_test(&rom_path, &bios_path, timeout_frames, max_fails));
    }
    if mode == tmMagenGreen || mode == tmMagenNoRed {
        quit(magen_test(&rom_path, timeout_frames, mode == tmMagenGreen));
    }
    if mode == tmLinkTest || mode == tmNormLinkTest || mode == tmNorm32LinkTest {
        // Second positional arg is core 2's ROM; defaults to running the same
        // ROM on both cores. The normal-mode variants run the same coordinator
        // with their own EWRAM contract.
        let rom2 = if rom_path2.len() > 0 { rom_path2.clone() } else { rom_path.clone() };
        let contract = match mode {
            tmNormLinkTest => lcNormal,
            tmNorm32LinkTest => lcNormal32,
            _ => lcMulti,
        };
        quit(link_modes::link_test(&rom_path, &rom2, &bios_path, timeout_frames, contract));
    }
    if mode == tmGbLinkTest {
        let rom2 = if rom_path2.len() > 0 { rom_path2.clone() } else { rom_path.clone() };
        quit(link_modes::gb_link_test(&rom_path, &rom2, timeout_frames));
    }
    if mode == tmAttachTest {
        quit(link_modes::attach_test(&rom_path, &bios_path, timeout_frames, attach_after));
    }
    if mode == tmSpecLink {
        let delay = if netlink_delay > 0 { netlink_delay } else { 20 };
        quit(link_modes::spec_link_test(&rom_path, &bios_path, link_contract, delay, timeout_frames));
    }
    if mode == tmSpecLinkBench {
        let delay = if netlink_delay > 0 { netlink_delay } else { 50 };
        quit(link_modes::spec_link_bench(&rom_path, &bios_path, link_contract, delay, timeout_frames));
    }
    if mode == tmRollback {
        quit(link_modes::rollback_test(&rom_path, &bios_path));
    }
    if mode == tmRollbackNet {
        quit(link_modes::rollback_net_test(&rom_path, &bios_path));
    }
    if mode == tmRollbackSync {
        quit(link_modes::rollback_sync_test(&rom_path, &bios_path));
    }
    if mode == tmNetLink {
        if (listen_port > 0) == (connect_to.len() > 0) {
            println!("netlink mode needs exactly one of --listen PORT or --connect HOST:PORT");
            quit(1);
        }
        quit(link_modes::netlink_test(
            &rom_path,
            &bios_path,
            listen_port,
            &connect_to,
            timeout_frames,
            netlink_delay,
            link_contract,
        ));
    }

    let ext = split_file_ext(&rom_path).to_ascii_lowercase();
    let is_gba = ext == ".gba" || ext == ".bin";
    let mut test_out = TestOutput::default();
    test_out.ed_breakpoint = ed_breakpoint;
    test_out.bb_breakpoint = bb_breakpoint;

    if is_gba && timed_inputs.len() > 0 {
        println!("--input is Game Boy only");
        quit(1);
    }
    let test_out: TestOutput = if is_gba {
        let is_hle = bios_path == "hle" || bios_path == "";
        let actual_bios = if is_hle { "" } else { bios_path.as_str() };
        let mut emu = ok_or_die(gbacore::new_gba(actual_bios, &rom_path, false, is_hle, false));
        emu.test_output = Some(Box::new(test_out));
        ok_or_die(emu.post_init());
        if no_save {
            // new_gba loads <rom>.sav when one exists, so a ROM sitting in a shared
            // library boots from whatever save is beside it and a run leaves one
            // behind; a GBA run would then diverge from the frame the game first reads
            // its save.
            // Blank means a fresh chip, as new_storage builds one with no .sav: every
            // backup type starts erased at $FF (jsmolka/alyosha save/* read 0 as
            // written data and fail their first check).
            for i in 0..emu.storage.memory.len() {
                emu.storage.memory[i] = 0xFF;
            }
            emu.storage.save_path = String::new();
        }
        // Same knob as dingbat_bench: idle-loop fast-forward snaps scheduler.cycles
        // to the next event, so a spin loop's exit cycle depends on what is
        // queued. Off, a real timing error is separable from sampling resolution.
        if get_env("DINGBAT_NO_WAITLOOP") == "1" {
            emu.cpu.attempt_waitloop_detection = false;
        }
        // DINGBAT_LAYER_MASK=<hex>: composite only these layers (bits 0-3 = BG0-3,
        // bit 4 = OBJ), the debug panel's per-layer toggle reached headlessly.
        let layer_mask = get_env("DINGBAT_LAYER_MASK");
        if layer_mask.len() > 0 {
            let m = match parse_hex_int(&layer_mask) {
                Ok(v) => v,
                Err(e) => die(&format!("{e} [ValueError]")),
            };
            emu.ppu.debug_layer_mask = m as u16;
            emu.ppu.render_dirty = true;
        }
        if sio_driver == "loopback" {
            emu.set_sio_driver(gbacore::SioDriver { kind: gbacore::SioDriverKind::Loopback });
        }
        for frame in 0..timeout_frames {
            if tout!(emu).finished {
                break;
            }
            emu.step_frame();
            if mode == tmMgba && tout!(emu).mgba_debug_output.len() > 0 {
                let output = &tout!(emu).mgba_debug_output;
                if bytes_contains(output, b"FAIL")
                    || bytes_contains(output, b"PASS")
                    || bytes_contains(output, b"fail")
                    || bytes_contains(output, b"pass")
                {
                    tout!(emu).finished = true;
                }
            }
            if mode == tmMgbaSuite && bytes_contains(&tout!(emu).mgba_debug_output, b"ALL DONE") {
                tout!(emu).finished = true;
            }
            if tout!(emu).agbeeg_log.ends_with(b"DONE\0") {
                tout!(emu).finished = true;
            }
        }
        if tout!(emu).agbeeg_log.len() > 0 {
            // One `AGBEEG <name> <verdict>` line per test the cartridge reported
            let fields: Vec<Vec<u8>> = tout!(emu).agbeeg_log.split(|&c| c == 0).map(|s| s.to_vec()).collect();
            let mut i = 0;
            while i + 1 < fields.len() && fields[i] != b"DONE" {
                let mut line = b"AGBEEG ".to_vec();
                line.extend(fields[i].iter().map(|&c| if c == b' ' { b'_' } else { c }));
                line.push(b' ');
                line.extend_from_slice(&fields[i + 1]);
                echo_bytes(&line);
                i += 2;
            }
        }
        if console_text {
            for line in gba_console_text(&mut emu) {
                println!("CONSOLE {line}");
            }
        }
        if mode == tmScreenshot && screenshot_path.len() > 0 {
            // Always colour on GBA: greyscale is a Game Boy notion (the DMG
            // screenshot suites compare against grey references), and a
            // greyscaled GBA frame differs from any colour reference in every
            // lit pixel, which reads as a state divergence that grows as a
            // scene fades in.
            write_ppm(&screenshot_path, &emu.ppu.framebuffer, 240, 160, true);
            println!("{screenshot_path}");
            quit(0);
        }
        *emu.test_output.take().unwrap()
    } else {
        // External screenshot suites name the DEVICE per test, so in
        // --mode=screenshot the absence of --cgb means "run on a DMG", or a cart
        // with $0143 = $80 is silently scored on the wrong hardware (the same
        // contract as --mode=gambatte). Other modes let the header pick.
        let dmg = force_dmg || (mode == tmScreenshot && !force_cgb);
        let mut emu = ok_or_die(gbcore::new_gb("", &rom_path, true, false, force_cgb, dmg));
        if force_sgb {
            // --sgb names the device the way --cgb does; the core still header-gates
            // it (the desktop sets it from cfg.sgb_enable), so a
            // cart without the SGB flag pair runs as a plain DMG.
            emu.sgb_requested = true;
        }
        if model_override.len() > 0 {
            // One token selects the whole machine: gb_revision_from_name -> GbRevision,
            // and gb_set_revision derives the boot table and quirk set from it.
            let (rev, ok) = gbcore::gb_revision_from_name(&model_override);
            if !ok {
                println!("Unknown model: {model_override}");
                quit(1);
            }
            emu.gb_set_revision(rev);
        }
        emu.test_output = Some(Box::new(test_out));
        emu.post_init();
        if no_save {
            // A battery-backed suite ROM otherwise drops a .sav next to the ROM in
            // the shared cache dir and the next run loads it as power-on state.
            // Blank the RAM (mbc_load already ran in new_gb) and detach the file.
            for i in 0..emu.cartridge.ram.len() {
                emu.cartridge.ram[i] = 0;
            }
            emu.cartridge.sav_path = String::new();
        }
        if mode == tmSram {
            // blargg's SRAM-reporting ROMs must run against a blank battery: a .sav
            // from an earlier run is loaded at construction and its finished status
            // byte would be read as this run's verdict.
            for i in 0..emu.cartridge.ram.len() {
                emu.cartridge.ram[i] = 0;
            }
            emu.cartridge.sav_path = String::new();
        }
        if timed_inputs.len() > 0 {
            arm_timed_inputs(&mut emu, &timed_inputs);
        }
        for frame in 0..timeout_frames {
            if tout!(emu).finished {
                break;
            }
            for &(f, inp, down) in &presses {
                if f == frame {
                    emu.handle_input(inp, down);
                }
            }
            emu.step_frame();
            if mode == tmSerial && serial_pass.len() > 0 {
                // A ROM with its own verdict text (deltabeard's simple-mbc3O-test:
                // "All banks OK" / "Bank check fail").
                let t = tout!(emu);
                if bytes_contains(&t.serial_buffer, serial_pass.as_bytes())
                    || (serial_fail.len() > 0 && bytes_contains(&t.serial_buffer, serial_fail.as_bytes()))
                {
                    t.finished = true;
                }
            } else if mode == tmSerial && tout!(emu).serial_buffer.len() > 0 {
                let t = tout!(emu);
                if bytes_contains(&t.serial_buffer, b"Passed") || bytes_contains(&t.serial_buffer, b"Failed") {
                    t.finished = true;
                }
            }
            if mode == tmSram && emu.cartridge.ram.len() >= 4 {
                // Signature "DEB061" at $A001..$A003 marks the result block valid, but
                // blargg's framework writes it up front with status $80 = "still
                // running" and only replaces that byte with the verdict (0 = pass) when
                // the test ends. Latching $80 scores every test as a failure.
                if emu.cartridge.ram[1] == 0xDEu8
                    && emu.cartridge.ram[2] == 0xB0u8
                    && emu.cartridge.ram[3] == 0x61u8
                    && emu.cartridge.ram[0] != 0x80u8
                {
                    let status = emu.cartridge.ram[0];
                    let mut text: Vec<u8> = Vec::new();
                    for i in 4..emu.cartridge.ram.len() {
                        let b = emu.cartridge.ram[i];
                        if b == 0 {
                            break;
                        }
                        text.push(b);
                    }
                    let t = tout!(emu);
                    t.sram_status = status;
                    t.sram_text = text;
                    t.finished = true;
                }
            }
        }
        if timed_inputs.len() > 0 && timed_inputs_left() > 0 {
            stderr_line(
                format!("INPUT: {} of {} --input event(s) never applied", timed_inputs_left(), timed_inputs.len())
                    .as_bytes(),
            );
        }
        // --screen-check: the panel settles and shows more than one shade. No
        // glyph comparison: which of blargg's console cells land depends on
        // sub-scanline phase (tests/README.md, "blargg's on-screen text is NOT
        // an oracle").
        if screen_check {
            // The serial verdict arrives before the console has finished drawing it,
            // so give the panel a bounded settling budget rather than sampling
            // immediately: 10 identical frames in a row, within 240 frames.
            let mut prev = emu.ppu.framebuffer.clone();
            let mut run = 0;
            let mut stable = false;
            for _ in 0..240 {
                emu.step_frame();
                if emu.ppu.framebuffer == prev {
                    run += 1;
                } else {
                    run = 0;
                }
                prev = emu.ppu.framebuffer.clone();
                if run >= 10 {
                    stable = true;
                    break;
                }
            }
            let mut shades = 0;
            let mut seen: Vec<u16> = Vec::new();
            for &px in &emu.ppu.framebuffer {
                if !seen.contains(&px) {
                    seen.push(px);
                    shades += 1;
                    if shades > 1 {
                        break;
                    }
                }
            }
            if !stable {
                println!("SCREENCHECK: FAIL (framebuffer never settled within 240 frames of the verdict)");
                quit(1);
            }
            if shades < 2 {
                println!("SCREENCHECK: FAIL (framebuffer is one flat colour)");
                quit(1);
            }
            // Silent on success: this line would otherwise land in every cpu_instrs
            // row's output column in results.md.
        }

        if mode == tmScreenshot && screenshot_path.len() > 0 {
            write_ppm(
                &screenshot_path,
                &emu.ppu.framebuffer,
                gbcore::GB_WIDTH as isize,
                gbcore::GB_HEIGHT as isize,
                color_mode,
            );
            println!("{screenshot_path}");
            quit(0);
        }
        if mode == tmMicrotest {
            let actual = emu.memory.hram[0]; // $FF80
            let expected = emu.memory.hram[1]; // $FF81
            let verdict = emu.memory.hram[2]; // $FF82
            println!(
                "MICROTEST actual=0x{:02X} expected=0x{:02X} verdict=0x{:02X}",
                actual as u8, expected as u8, verdict as u8
            );
            if verdict == 0x01u8 {
                println!("MICROTEST: PASS");
                quit(0);
            }
            println!("MICROTEST: FAIL");
            quit(1);
        }
        *emu.test_output.take().unwrap()
    };

    let mut passed = false;
    let mut output: Vec<u8> = Vec::new();

    match mode {
        tmSerial => {
            output = test_out.serial_buffer.clone();
            passed = if serial_pass.len() > 0 {
                bytes_contains(&output, serial_pass.as_bytes())
                    && !(serial_fail.len() > 0 && bytes_contains(&output, serial_fail.as_bytes()))
            } else {
                bytes_contains(&output, b"Passed")
            };
        }
        tmSram => {
            output = test_out.sram_text.clone();
            // `finished` says the ROM actually reported: sram_status is only latched
            // out of a valid "DEB061" block and its 0 initializer is blargg's PASS
            // code, so a ROM that hangs or outruns its budget (blargg's standalone
            // 7-timing_effect) would otherwise score a pass on saying nothing.
            passed = test_out.finished && test_out.sram_status == 0;
        }
        tmMooneye => {
            passed = test_out.mooneye_pass == Some(true);
            output = if passed { b"Mooneye: PASS".to_vec() } else { b"Mooneye: FAIL".to_vec() };
        }
        tmMgba => {
            output = test_out.mgba_debug_output.clone();
            passed = bytes_contains(&output, b"PASS") || bytes_contains(&output, b"pass");
        }
        tmMgbaSuite => {
            output = test_out.mgba_debug_output.clone();
            passed = bytes_contains(&output, b"ALL DONE");
        }
        tmScreenshot => {
            println!("Screenshot mode requires --screenshot path");
            quit(1);
        }
        tmMicrotest => {
            println!("microtest mode is Game Boy only");
            quit(1);
        }
        tmStateRoundtrip | tmRewindTest | tmLinkTest | tmNormLinkTest | tmNorm32LinkTest | tmAttachTest | tmNetLink
        | tmSpecLink | tmSpecLinkBench | tmRollback | tmRollbackNet | tmRollbackSync | tmGbLinkTest | tmJsmolka
        | tmFuzzArm | tmMagenGreen | tmMagenNoRed | tmGambatte | tmMbc30Test | tmDocboy => {} // handled (and exited) above
    }

    if output.len() > 0 {
        echo_bytes(&output);
    }
    if !test_out.finished {
        println!("TIMEOUT after {timeout_frames} frames");
    }
    if passed {
        quit(0);
    } else {
        quit(1);
    }
}
