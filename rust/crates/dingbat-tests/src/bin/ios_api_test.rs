//! The iOS app's C API (dingbat-ios), driven the way the Swift shell drives
//! it, on committed ROMs. Covers load, frames, state round trips and
//! refusals, hold-to-rewind, the rewind scrubber's commit, clip replay,
//! run-ahead, cheats, the LCD response and the Super Game Boy border; and DS games on the DS test ROMs, where they
//! are built (~/.cache/dingbat-nds/roms): both screens, the stylus, X/Y, the
//! lid, the battery and flash files, power-off, states, sound, the switch
//! between cores, and the frame time of a commercial game when one is at hand.
//!   cargo build --profile testrel -p dingbat-tests --bin ios_api_test
//!
//! Built with test_harness like every test, so the GB/GBA APUs skip the
//! audio queue the iOS audio ring stands in for. The DS's sound is queued by
//! the API itself, so its part of the ring is covered.
//!
//! The test calls the safe functions behind the exported C symbols inside the
//! API's state (`with_state`) and reads the buffers their pointers point at
//! through it.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb;
use dingbat_core::nds;
use dingbat_ios::api::*;
use dingbat_ios::audio;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

struct T {
    failures: isize,
}

impl T {
    fn check(&mut self, cond: bool, what: &str) {
        if cond {
            println!("  ok   {}", what);
        } else {
            println!("  FAIL {}", what);
            self.failures += 1;
        }
    }
}

/// A float32 as text, always with a `.0` or exponent (`2.0`, not `2`).
fn f32s(x: f32) -> String {
    let s = format!("{}", x);
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("NaN") { s } else { s + ".0" }
}

fn frameHash(st: &mut State) -> u64 {
    let n = (dingbat_fb_width(st) * dingbat_fb_height(st)) as usize;
    let fb = framebuffer_vec(st);
    let mut result = 1469598103934665603u64;
    for i in 0..n {
        result = (result ^ fb[i] as u64).wrapping_mul(1099511628211u64);
    }
    result
}

fn takeState(st: &mut State) -> Vec<u8> {
    let n = dingbat_state_size(st);
    if n > 0 { st.state_image[..n as usize].to_vec() } else { Vec::new() }
}

fn applyState(st: &mut State, s: &[u8], keep: bool) -> bool {
    dingbat_load_state(st, Some(s), keep as i32) == 1
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `path` with its extension replaced by `.sav`.
fn sav_of(path: &str) -> String {
    Path::new(path).with_extension("sav").to_string_lossy().into_owned()
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn tmp() -> PathBuf {
    std::env::temp_dir().join("dingbat_ios_api_test")
}

/// A writable copy: the core writes the battery save beside the ROM.
fn staged(src: &str) -> String {
    let result = tmp().join(Path::new(src).file_name().unwrap());
    fs::copy(root().join(src), &result).expect("copyFile");
    let r = path_s(&result);
    let _ = fs::remove_file(sav_of(&r));
    r
}

fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

fn utf16(s: &str) -> Vec<u8> {
    let mut result = Vec::new();
    for c in s.bytes() {
        result.push(c);
        result.push(0);
    }
    result
}

fn read_file(p: &str) -> Vec<u8> {
    fs::read(p).expect("readFile")
}

fn nds_roms() -> String {
    std::env::var("DINGBAT_NDS_ROMS")
        .unwrap_or_else(|_| format!("{}/.cache/dingbat-nds/roms", std::env::var("HOME").unwrap_or_default()))
}

fn nds_tmp() -> PathBuf {
    tmp().join("nds")
}

/// A copy of test ROM `name` in the temp dir, its battery file removed (or
/// `save` written as it).
fn ndsStaged(name: &str, save: &[u8]) -> String {
    let result = path_s(&nds_tmp().join(Path::new(name).file_name().unwrap()));
    fs::copy(Path::new(&nds_roms()).join(name), &result).expect("copyFile");
    let _ = fs::remove_file(sav_of(&result));
    if !save.is_empty() {
        fs::write(sav_of(&result), save).expect("writeFile");
    }
    result
}

fn ndsHave(names: &[&str]) -> bool {
    for n in names {
        let p = Path::new(&nds_roms()).join(n);
        if !p.is_file() {
            println!("  skip (no {})", path_s(&p));
            return false;
        }
    }
    true
}

fn ndsFrames(st: &mut State) -> isize {
    ios_nds_core(st).unwrap().gpu.frame_count
}

/// The composite's BGR555 pixel (top screen rows 0..191, bottom 192..383).
fn px(st: &mut State, x: usize, y: usize) -> u16 {
    game_fb_vec(st)[y * 256 + x] & 0x7FFF
}

fn bottomRows(st: &mut State, n: usize) -> Vec<u16> {
    let fb = game_fb_vec(st);
    let mut result = Vec::new();
    for i in 0..256 * n {
        result.push(fb[192 * 256 + i]);
    }
    result
}

/// The HD picture against the 1x one scaled up k x (nearest): how many HD
/// pixels match and how many do not.
fn hdAsUpscale(st: &mut State, k: usize) -> (isize, isize) {
    let lo = game_fb_vec(st);
    let hd = st.nds_hd_composite.clone();
    let (mut same, mut differs) = (0isize, 0isize);
    let w = 256 * k;
    for y in 0..384 * k {
        for x in 0..w {
            if (hd[y * w + x] & 0x7FFF) == (lo[(y / k) * 256 + x / k] & 0x7FFF) {
                same += 1;
            } else {
                differs += 1;
            }
        }
    }
    (same, differs)
}

fn lines_with_3d(st: &mut State) -> isize {
    let lines = ios_nds_core(st).unwrap().gpu.gpu_lines.clone();
    let mut shown = 0;
    for y in 0..192 {
        if (lines[y * 8] & 5) == 5 {
            shown += 1;
        }
    }
    shown
}

struct Report {
    size: isize,
    start: isize,
    powerOn: isize,
    runs: isize,
    state: Vec<u8>,
    inputs: Vec<u16>,
    checks: String,
}

fn takeReport(st: &mut State, t: &mut T) -> Report {
    let size = dingbat_fault_report_size(st, 10) as isize;
    let state = if size > 0 { st.state_image[..size as usize].to_vec() } else { Vec::new() };
    let start = dingbat_fault_report_from(st) as isize;
    let powerOn = dingbat_fault_report_power_on(st) as isize;
    // Runs: uint16 buttons, uint32 frames, little-endian; no two in a row alike.
    let rn = dingbat_fault_report_runs_size(st) as usize;
    let raw: Vec<u8> = if rn > 0 { st.fault_runs[..rn].to_vec() } else { Vec::new() };
    let runs = (raw.len() / 6) as isize;
    let mut inputs: Vec<u16> = Vec::new();
    let mut prev: isize = -1;
    for k in 0..runs as usize {
        let mask = (raw[6 * k] as isize) | ((raw[6 * k + 1] as isize) << 8);
        let mut n: isize = 0;
        for b in 0..=3 {
            n |= (raw[6 * k + 2 + b] as isize) << (8 * b);
        }
        t.check(mask != prev && n > 0, &format!("run {} is a change", k));
        prev = mask;
        for _ in 0..n {
            inputs.push(mask as u16);
        }
    }
    t.check(
        raw.len() % 6 == 0 && inputs.len() as i32 == dingbat_fault_report_input_count(st),
        &format!("the runs cover input_count's {} frames", dingbat_fault_report_input_count(st)),
    );
    let checks = dingbat_fault_report_checks(st);
    Report { size, start, powerOn, runs, state, inputs, checks }
}

fn replay(st: &mut State, inputs: &[u16]) {
    for i in 0..inputs.len() - 1 {
        for b in 0..=9 {
            dingbat_set_input(st, b, ((inputs[i] >> b) & 1) as i32);
        }
        dingbat_run_frame(st);
    }
}

fn main() {
    let failures = with_state(run);
    if failures > 0 {
        println!("{} failure(s)", failures);
        std::process::exit(1);
    }
    println!("all passed");
}

fn run(st: &mut State) -> isize {
    let mut t = T { failures: 0 };
    let t = &mut t;
    fs::create_dir_all(tmp()).expect("createDir");

    println!("GBA: load, frames, states");
    {
        dingbat_set_rewind(st, 1, 0);
        t.check(dingbat_load_rom(st, &staged("tests/roms/gbaedge.gba"), None) == 0, "loads");
        t.check(dingbat_loaded(st) == 1 && dingbat_is_gb(st) == 0, "a GBA core runs");
        for _ in 0..240 {
            dingbat_run_frame(st);
        }
        t.check(!dingbat_game_fb(st).is_null(), "a picture to present");
        let s = takeState(st);
        t.check(s.starts_with(b"DGBSTATE"), "state image");
        let at = frameHash(st);
        for _ in 0..60 {
            dingbat_run_frame(st);
        }
        t.check(applyState(st, &s, false), "state loads");
        t.check(frameHash(st) == at, "state brings the picture back");
        let junk = b"not a state at all";
        t.check(!applyState(st, junk, false) && dingbat_state_error_kind(st) == 1, "junk refused as not a state");
    }

    println!("GBA: hold-to-rewind and the scrubber");
    {
        for _ in 0..300 {
            dingbat_run_frame(st);
        }
        t.check(dingbat_rewind_pop(st) == 1, "rewind pops a snapshot");
        let n = dingbat_rewind_scrub_generate(st, 16);
        t.check(
            n > 1 && dingbat_rewind_scrub_thumb_w(st) == 240 && dingbat_rewind_scrub_thumb_h(st) == 160,
            "scrub strip of whole 240x160 frames",
        );
        t.check(!dingbat_rewind_scrub_thumbs(st).is_null(), "the strip's pictures");
        dingbat_rewind_scrub_release(st);
        t.check(dingbat_rewind_scrub_thumbs(st).is_null(), "released once copied (the samples stay good below)");
        let oldest = n - 1;
        t.check(dingbat_rewind_scrub_seconds_ago(st, oldest) > 0, "oldest sample is in the past");
        t.check(dingbat_rewind_commit(st, oldest) == 1, "commit to the oldest moment");
        t.check(dingbat_rewind_scrub_generate(st, 16) <= 2, "commit drops the newer history");
    }

    println!("GBA: run-ahead leaves the canonical timeline alone");
    {
        let s = takeState(st);
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        let plain = takeState(st);
        t.check(applyState(st, &s, false), "back to the start");
        for _ in 0..30 {
            dingbat_run_frame_ahead(st, 2);
        }
        let ahead = takeState(st);
        // The state header carries no wall clock, so equal images mean the same
        // emulated machine.
        t.check(plain == ahead, "30 frames with run-ahead 2 = 30 plain frames");
    }

    println!("GBA: a clip replays the frames the player saw");
    {
        // 3 s of play with inputs changing, every frame's picture hashed.
        let mut seen: Vec<u64> = Vec::new();
        for f in 0..180 {
            dingbat_set_input(st, 4, (f / 7) % 2);
            dingbat_set_input(st, 3, (f / 23) % 2);
            dingbat_run_frame(st);
            seen.push(frameHash(st));
        }
        dingbat_set_input(st, 4, 0);
        dingbat_set_input(st, 3, 0);
        let live = takeState(st);
        // The frames 150..90 frames back: seen[30 ..< 90].
        let n = dingbat_clip_begin(st, 150, 90);
        t.check(n == 60, &format!("the replay runs the 60 frames asked for (got {})", n));
        let mut same = true;
        for i in 0..n as usize {
            if dingbat_clip_tick(st) < 0 {
                same = false;
                break;
            }
            if frameHash(st) != seen[30 + i] {
                same = false;
            }
        }
        t.check(same, "every replayed frame matches what was seen");
        t.check(dingbat_clip_tick(st) == -1, "the replay ends");
        t.check(takeState(st) == live, "the live game is back, untouched");
        t.check(dingbat_clip_scrub_generate(st, 16) >= 3, "the clip strip has a thumbnail per second");
    }

    println!("GBA: a clip replays at 1x whatever the player's speed");
    {
        // 2x halves the samples a frame and is not in a state: a replay that kept
        // it gave a clip half the sound of its pictures. ClipExporter sets the
        // volume (apply_audio) after clip_begin, so that must not bring 2x back.
        dingbat_set_turbo(st, 1);
        for _ in 0..120 {
            dingbat_run_frame(st);
        }
        t.check(core_turbo(st), "2x is on the live core");
        let mut n = dingbat_clip_begin(st, 90, 0);
        t.check(n > 0 && !core_turbo(st), "the replay runs at 1x");
        dingbat_set_volume(st, 100, 0);
        t.check(!core_turbo(st), "and stays at 1x when the exporter sets its volume");
        for _ in 0..n {
            let _ = dingbat_clip_tick(st);
        }
        t.check(dingbat_clip_tick(st) == -1 && core_turbo(st), "2x is back once it ends");
        dingbat_set_turbo(st, 0);
        n = dingbat_clip_begin(st, 90, 0);
        dingbat_set_turbo(st, 1);
        t.check(n > 0 && !core_turbo(st), "2x picked during a replay waits for its end");
        dingbat_clip_abort(st);
        t.check(core_turbo(st), "a cancelled replay leaves the speed picked during it");
        dingbat_set_turbo(st, 0);
    }

    println!("GBA: cheats");
    {
        t.check(dingbat_load_cheats(st, "[x] Good\n82000000 0001\n\n") == "", "a valid code parses");
        t.check(dingbat_load_cheats(st, "[x] Bad\nnot a code\n\n").starts_with("Bad:"), "a bad code is named");
        t.check(dingbat_load_cheats(st, "") == "", "clearing");
    }

    println!("GBA: online link rollback");
    {
        // Two sessions from the same states: one hears the friend at once, one
        // 6 frames late (predicting, then rolling back). They must end identical.
        let rom = staged("tests/roms/gbaedge.gba");
        let friendRom = path_s(&tmp().join("friend.gba"));
        fs::copy(&rom, &friendRom).expect("copyFile");
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads");
        for _ in 0..120 {
            dingbat_run_frame(st);
        }
        let mine = takeState(st);
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        let theirs = takeState(st);
        let lb = |f: i32| -> i32 { if (f / 9) % 2 == 0 { 1 << 4 } else { 1 << 3 } };
        let rb = |f: i32| -> i32 { if (f / 5) % 3 == 0 { 1 << 7 } else { 1 << 2 } };
        let run = |st: &mut State, delay: i32| -> Vec<u8> {
            assert!(dingbat_rollback_init(st, Some(&rom), Some(&friendRom), 0, 1_700_000_000.0) == 1);
            assert!(dingbat_rollback_load_state(st, 0, Some(&mine)) == 1);
            assert!(dingbat_rollback_load_state(st, 1, Some(&theirs)) == 1);
            let mut f = 0;
            let mut fed = 0;
            while f < 240 {
                while fed <= f - delay {
                    dingbat_rollback_feed(st, fed, rb(fed));
                    fed += 1;
                }
                let got = dingbat_rollback_tick(st, lb(f));
                assert!(got == f, "tick {} gave {}", f, got);
                f += 1;
            }
            while fed < 240 {
                dingbat_rollback_feed(st, fed, rb(fed));
                fed += 1;
            }
            takeState(st)
        };
        let direct = run(st, 0);
        t.check(dingbat_rollback_active(st) == 1, "a session runs");
        dingbat_run_frame(st);
        t.check(takeState(st) == direct, "solo frames refuse while linked");
        t.check(!applyState(st, &mine, false), "states refuse while linked");
        let late = run(st, 6);
        t.check(late == direct, "6 frames of prediction + rollback = the inputs on time");
        t.check(dingbat_rollback_exit_to_single(st) == 1 && dingbat_rollback_active(st) == 0, "back to solo");
        dingbat_run_frame(st);
        t.check(takeState(st) != late, "the kept core plays on");
        t.check(dingbat_rollback_init(st, Some(&rom), Some(&friendRom), 1, 1.0) == 1, "a second session");
        t.check(
            dingbat_load_rom(st, &rom, None) == 0 && dingbat_rollback_active(st) == 0,
            "loading a game ends a session",
        );
    }

    println!("Local 2P link");
    {
        let fbHash = |st: &mut State, p: i32, n: usize| -> u64 {
            let fb = link_fb_vec(st, p);
            let mut result = 1469598103934665603u64;
            for i in 0..n {
                result = (result ^ fb[i] as u64).wrapping_mul(1099511628211u64);
            }
            result
        };
        let one = staged("tests/roms/linktest.gba");
        let two = path_s(&tmp().join("linktest-p2.gba"));
        fs::copy(&one, &two).expect("copyFile");
        t.check(dingbat_link_init(st, Some(&one), Some(&two)) == 1 && dingbat_link_active(st) == 1, "two cores linked");
        for _ in 0..240 {
            dingbat_link_tick(st);
        }
        t.check(!dingbat_game_fb(st).is_null() && !dingbat_link_fb(st, 1).is_null(), "both pictures");
        let before = takeState(st);
        dingbat_run_frame(st);
        t.check(takeState(st) == before, "solo frames refuse while linked");
        dingbat_link_input(st, 1, 7, 1);
        for _ in 0..10 {
            dingbat_link_tick(st);
        }
        dingbat_link_input(st, 1, 7, 0);
        for _ in 0..60 {
            dingbat_link_tick(st);
        }
        dingbat_link_exit(st);
        t.check(dingbat_link_active(st) == 0 && dingbat_loaded(st) == 0, "exit leaves nothing loaded");
        let g1 = staged("tests/roms/gblinktest.gb");
        let g2 = path_s(&tmp().join("gblinktest-p2.gb"));
        fs::copy(&g1, &g2).expect("copyFile");
        t.check(dingbat_link_init(st, Some(&g1), Some(&g2)) == 1 && dingbat_is_gb(st) == 1, "a GB pair");
        for _ in 0..240 {
            dingbat_link_tick(st);
        }
        t.check(fbHash(st, 0, 160 * 144) != 0u64, "GB frames run");
        t.check(dingbat_load_rom(st, &g1, None) == 0 && dingbat_link_active(st) == 0, "loading a game ends the pair");
    }

    println!("GB: LCD response");
    {
        dingbat_set_sgb(st, 0);
        t.check(dingbat_load_rom(st, &staged("tests/roms/lcdflicker.gb"), None) == 0, "loads");
        t.check(dingbat_is_gb(st) == 1 && dingbat_fb_width(st) == 160, "a GB core runs");
        dingbat_set_lcd_response(st, 1);
        for _ in 0..60 {
            dingbat_run_frame(st);
        }
        t.check(dingbat_game_fb(st) != dingbat_framebuffer(st), "LCD response presents its own buffer");
        dingbat_set_lcd_response(st, 0);
        dingbat_run_frame(st);
        t.check(dingbat_game_fb(st) == dingbat_framebuffer(st), "off: the core's framebuffer");
    }

    println!("GB: going back takes the clip ring and the printer with it");
    {
        dingbat_set_sgb(st, 0);
        dingbat_set_rewind(st, 1, 0);
        t.check(dingbat_load_rom(st, &staged("tests/roms/lcdflicker.gb"), None) == 0, "loads");
        for _ in 0..300 {
            dingbat_run_frame(st);
        }
        let before = dingbat_clip_history_frames(st);
        let mid_packet = |st: &mut State| {
            if let Some(p) = st.cores.printer() {
                p.state = gb::PrnState::Data;
            }
        };
        let at_start = |st: &mut State| st.cores.printer().is_some_and(|p| matches!(p.state, gb::PrnState::Magic1));
        mid_packet(st);
        // (the first step is to the newest snapshot: this very frame)
        t.check(dingbat_rewind_pop(st) == 1 && dingbat_rewind_pop(st) == 1, "two rewind steps");
        let after = dingbat_clip_history_frames(st);
        t.check(after < before, &format!("the clip ring forgets the frames stepped back over ({before} -> {after})"));
        t.check(at_start(st), "the printer starts its protocol over after a rewind step");
        let s = takeState(st);
        for _ in 0..120 {
            dingbat_run_frame(st);
        }
        mid_packet(st);
        t.check(applyState(st, &s, false), "a state loads");
        t.check(
            dingbat_clip_history_frames(st) == 0,
            &format!("the clip ring starts over at a loaded state (got {})", dingbat_clip_history_frames(st)),
        );
        t.check(at_start(st), "the printer starts its protocol over after a state load");
        dingbat_unload(st, 0);
    }

    println!("GB: Super Game Boy border");
    {
        dingbat_set_sgb(st, 1);
        t.check(dingbat_load_rom(st, &staged("tests/roms/sgbtest.gb"), None) == 0, "loads");
        for _ in 0..600 {
            dingbat_run_frame(st);
        }
        if dingbat_sgb_border(st) == 1 {
            t.check(dingbat_out_width(st) == 256, "border widens the output");
        } else {
            println!("  note sgbtest.gb sent no border in 600 frames");
        }
        dingbat_set_input(st, 7, 1);
        dingbat_run_frame(st);
        dingbat_set_input(st, 7, 0);
        t.check(dingbat_reset(st) == 0, "reset reloads");
        dingbat_unload(st, 1);
        t.check(dingbat_loaded(st) == 0 && dingbat_game_fb(st).is_null(), "unload drops the core");
    }

    println!("GB: a core fault stays in the core");
    {
        // An IndexDefect inside a frame (faultInjectFrame, as the 2026-10-31 PPU bug
        // raised) used to escape dingbat_run_frame and leave every export lying.
        dingbat_set_sgb(st, 0);
        dingbat_set_rewind(st, 1, 0);
        t.check(dingbat_load_rom(st, &staged("tests/roms/lcdflicker.gb"), None) == 0, "loads");
        const FAULT: i32 = 900;
        let mut hashes: Vec<u64> = Vec::new(); // the picture after each frame
        for f in 0..FAULT {
            // Buttons that change, so the report's input log carries something.
            dingbat_set_input(st, 4 + (f / 37) % 2, (f % 7 < 3) as i32);
            dingbat_run_frame(st);
            hashes.push(frameHash(st));
        }
        st.fault_inject_frame = FAULT as isize;
        dingbat_run_frame(st);
        t.check(dingbat_fault(st) == 1, "the frame faults the core");
        t.check(
            dingbat_fault_message(st) == "IndexDefect: index 23840 not in 0 .. 23039 (injected)",
            &format!("the message names the exception: {}", dingbat_fault_message(st)),
        );
        t.check(
            dingbat_fault_frame(st) == FAULT && dingbat_fault_count(st) == 1 && dingbat_fault_same(st) == 0,
            &format!("frame {}, first fault", dingbat_fault_frame(st)),
        );
        // What the zombie runtime got wrong: these read true state again.
        t.check(
            !dingbat_framebuffer(st).is_null()
                && dingbat_fb_width(st) == 160
                && dingbat_out_width(st) == 160
                && dingbat_sgb_active(st) == 0
                && dingbat_rumble(st) == 0,
            "the picture, its size, SGB and the motor read sanely",
        );
        let stuck = frameHash(st);
        dingbat_run_frame(st);
        dingbat_run_frame_ahead(st, 2);
        t.check(frameHash(st) == stuck && dingbat_fault(st) == 1, "a faulted core runs no frames");
        t.check(dingbat_state_size(st) == 0, "and gives no state to checkpoint");
        t.check(
            dingbat_fault_history(st) >= 10,
            &format!("the clip ring reaches back {} s", dingbat_fault_history(st)),
        );

        // The report: this session began at power-on, so its replay does too: no
        // state, every frame's buttons from frame 0 through the faulting one.
        let first = takeReport(st, t);
        t.check(
            first.size == 0 && first.powerOn == 1 && first.start == 0,
            &format!("the replay starts at power-on (size {}, from {})", first.size, first.start),
        );
        t.check(
            first.inputs.len() as i32 == FAULT + 1,
            &format!("{} frames of buttons, through the faulting one", first.inputs.len()),
        );
        t.check(
            first.runs * 6 < first.inputs.len() as isize * 2,
            &format!("{} runs: smaller than a uint16 per frame ({} bytes)", first.runs, first.runs * 6),
        );
        t.check(first.checks.matches(':').count() >= 10, "a state fingerprint per anchor after the start");
        t.check(dingbat_fault(st) == 1, "building it leaves the core faulted");

        // Going back clears the fault, and the same run reaches it again.
        t.check(dingbat_fault_go_back(st, 10) == 10, "goes back 10 s");
        t.check(dingbat_fault(st) == 0, "the fault is cleared");
        t.check(frameHash(st) == hashes[(FAULT - 600 - 1) as usize], "the picture is the anchor's");
        for f in FAULT - 600..FAULT {
            dingbat_set_input(st, 4 + (f / 37) % 2, (f % 7 < 3) as i32);
            dingbat_run_frame(st);
        }
        t.check(frameHash(st) == hashes[(FAULT - 1) as usize], "replaying the same buttons draws the same frames");
        dingbat_run_frame(st);
        t.check(
            dingbat_fault(st) == 1 && dingbat_fault_count(st) == 2 && dingbat_fault_same(st) == 1,
            "it stops again on the same frame, and says so",
        );

        // Now the session last started fresh where going back put it: the replay
        // starts there, with that state.
        let second = takeReport(st, t);
        t.check(
            second.size > 0 && second.powerOn == 0 && second.start == (FAULT - 600) as isize,
            &format!("the replay starts at the state going back loaded (frame {})", second.start),
        );
        t.check(second.inputs.len() == 601, &format!("{} frames of buttons", second.inputs.len()));

        // Each report replays on its own and lands on the picture before the fault.
        st.fault_inject_frame = -1;
        t.check(dingbat_load_rom(st, &path_s(&tmp().join("lcdflicker.gb")), None) == 0, "power-on again");
        replay(st, &first.inputs);
        t.check(frameHash(st) == hashes[(FAULT - 1) as usize], "the power-on report re-runs the player's frames");
        t.check(applyState(st, &second.state, false), "the second report's state loads");
        t.check(dingbat_fault(st) == 0, "a loaded state clears the fault");
        replay(st, &second.inputs);
        t.check(frameHash(st) == hashes[(FAULT - 1) as usize], "so does the one from a state");

        // Past the record's cap (as in a link session) nothing reaches back to a
        // fresh start: the report starts at the clip anchor 10 s back instead.
        st.seg_max_runs = 50;
        t.check(dingbat_load_rom(st, &path_s(&tmp().join("lcdflicker.gb")), None) == 0, "power-on once more");
        for f in 0..FAULT {
            dingbat_set_input(st, 4 + (f / 37) % 2, (f % 7 < 3) as i32);
            dingbat_run_frame(st);
        }
        st.fault_inject_frame = FAULT as isize;
        dingbat_run_frame(st);
        t.check(dingbat_fault(st) == 1, "the same frame faults with the record capped");
        let capped = takeReport(st, t);
        st.seg_max_runs = SEG_MAX_RUNS;
        t.check(
            capped.size > 0 && capped.powerOn == 0 && capped.start == (FAULT - 600) as isize,
            &format!("the capped report starts at the anchor 10 s back (frame {})", capped.start),
        );
        t.check(capped.inputs.len() == 601, &format!("{} frames of buttons from the clip ring", capped.inputs.len()));
        st.fault_inject_frame = -1;
        t.check(applyState(st, &capped.state, false), "its state loads");
        replay(st, &capped.inputs);
        t.check(frameHash(st) == hashes[(FAULT - 1) as usize], "and it re-runs the player's last 10 s");

        st.fault_inject_frame = 120;
        t.check(dingbat_reset(st) == 0, "reset reloads");
        for _ in 0..121 {
            dingbat_run_frame(st);
        }
        t.check(dingbat_fault(st) == 1 && dingbat_fault_count(st) == 4, "a reset keeps counting");
        t.check(dingbat_reset(st) == 0 && dingbat_fault(st) == 0, "and clears the fault");
        st.fault_inject_frame = -1;
        for _ in 0..10 {
            dingbat_run_frame(st);
        }
        t.check(dingbat_fault(st) == 0, "the restarted game runs");
        dingbat_unload(st, 1);
        t.check(dingbat_fault_count(st) == 0, "unload forgets the game's faults");
    }

    // --- Nintendo DS ---
    // Homebrew test ROMs from ~/.cache/dingbat-nds/roms (built by
    // tests/nds/tools; never in the repo), copied into a temp dir so the battery
    // and flash files land there. Skipped where they are missing (CI).
    fs::create_dir_all(nds_tmp()).expect("createDir");

    println!("DS: boot, both screens in one picture");
    if ndsHave(&["fb_both.nds"]) {
        dingbat_set_fast_forward(st, 1); // nothing drains the audio ring here
        let rom = ndsStaged("fb_both.nds", b"");
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads");
        t.check(dingbat_is_nds(st) == 1 && dingbat_is_gb(st) == 0 && dingbat_loaded(st) == 1, "a DS core runs");
        t.check(
            dingbat_fb_width(st) == 256
                && dingbat_fb_height(st) == 384
                && dingbat_out_width(st) == 256
                && dingbat_out_height(st) == 384,
            "256x384 out",
        );
        let f0 = ndsFrames(st);
        for _ in 0..10 {
            dingbat_run_frame(st);
        }
        t.check(ndsFrames(st) == f0 + 10, "ten frames ran");
        t.check(dingbat_game_fb(st) == dingbat_framebuffer(st), "the picture is the composite");
        // fb_both: top = a gradient from blue (left) to red (right), bottom =
        // solid magenta 0x7C1F.
        let tl = px(st, 1, 1);
        let tr = px(st, 254, 1);
        t.check((tl >> 10) > 24 && (tl & 0x1F) < 6, &format!("top screen's top left is blue: {:04X}", tl));
        t.check((tr & 0x1F) > 24 && (tr >> 10) < 6, &format!("top screen's top right is red: {:04X}", tr));
        t.check(px(st, 128, 192) == 0x7C1F && px(st, 255, 383) == 0x7C1F, "rows 192..383 are the bottom screen");
        let _ = dingbat_framebuffer_rgba(st);
        let rgba = st.rgba_buffer.clone();
        let _ = dingbat_nds_top_rgba(st);
        let top = st.nds_top_rgba.clone();
        let mut same = true;
        for i in 0..256 * 192 {
            if rgba[i] != top[i] {
                same = false;
            }
        }
        t.check(same && rgba[200 * 256] == 0xFFFF00FFu32, "RGBA: the composite, and the top screen alone");
        let glow = dingbat_glow_sample(st, 4, 8, 0, 0, 0, 0, 0);
        t.check(!glow.is_null() && st.glow_buffer[7 * 4] == 0xFFFF00FFu32, "the glow samples the composite");
        t.check(dingbat_frame_static(st) == 0, "frame_static: always 0 on the DS");
    }

    println!("DS: HD 3D");
    if ndsHave(&["fb_both.nds"]) {
        t.check(dingbat_load_rom(st, &ndsStaged("fb_both.nds", b""), None) == 0, "loads");
        for _ in 0..10 {
            dingbat_run_frame(st);
        }
        t.check(
            dingbat_nds_hd_scale(st) == 1 && dingbat_nds_hd_fb(st).is_null() && dingbat_nds_hd_fb_width(st) == 0,
            "HD off by default: no HD picture",
        );
        let lo = frameHash(st);
        dingbat_nds_set_hd(st, 2);
        t.check(
            dingbat_nds_hd_scale(st) == 2
                && !dingbat_nds_hd_fb(st).is_null()
                && dingbat_nds_hd_fb_width(st) == 512
                && dingbat_nds_hd_fb_height(st) == 768,
            "2x: a 512x768 HD picture at once",
        );
        t.check(hdAsUpscale(st, 2).1 == 0, "until a frame runs, the 1x picture scaled up");
        for _ in 0..5 {
            dingbat_run_frame(st);
        }
        t.check(
            dingbat_fb_width(st) == 256 && dingbat_fb_height(st) == 384 && frameHash(st) == lo,
            "the 1x picture is unchanged",
        );
        t.check(hdAsUpscale(st, 2).1 == 0, "no 3D: every 2x2 block is the 1x pixel");
        let s = takeState(st);
        for _ in 0..5 {
            dingbat_run_frame(st);
        }
        t.check(
            applyState(st, &s, false) && dingbat_nds_hd_scale(st) == 2 && hdAsUpscale(st, 2).1 == 0,
            "a state load keeps HD",
        );
        t.check(dingbat_reset(st) == 0 && dingbat_nds_hd_scale(st) == 2, "a reset keeps HD");
        for _ in 0..5 {
            dingbat_run_frame(st);
        }
        t.check(dingbat_nds_hd_fb_width(st) == 512 && hdAsUpscale(st, 2).1 == 0, "and draws it");
        dingbat_nds_set_hd(st, 1);
        t.check(
            dingbat_nds_hd_scale(st) == 1
                && dingbat_nds_hd_fb(st).is_null()
                && dingbat_fb_width(st) == 256
                && dingbat_fb_height(st) == 384,
            "1: back to 256x384 alone",
        );
    }

    if ndsHave(&["built/Simple_Quad.nds"]) {
        let rom = ndsStaged("built/Simple_Quad.nds", b"");
        t.check(dingbat_load_rom(st, &rom, None) == 0, "a 3D game loads");
        for _ in 0..60 {
            dingbat_run_frame(st);
        }
        let plain = frameHash(st);
        dingbat_nds_set_hd(st, 3);
        t.check(
            dingbat_load_rom(st, &rom, None) == 0 && dingbat_nds_hd_scale(st) == 3,
            "a scale set before a load is the next game's",
        );
        for _ in 0..60 {
            dingbat_run_frame(st);
        }
        t.check(frameHash(st) == plain, "the 1x picture is the one HD off draws");
        let up = hdAsUpscale(st, 3);
        t.check(
            dingbat_nds_hd_fb_width(st) == 768 && up.1 > 0 && up.0 > up.1,
            &format!("3x: the 3D drawn sharper than the 1x scaled up: {} of {}", up.1, up.0 + up.1),
        );
        dingbat_set_rewind(st, 1, 0);
        for _ in 0..120 {
            dingbat_run_frame(st);
        }
        t.check(
            dingbat_rewind_pop(st) == 1 && dingbat_nds_hd_scale(st) == 3 && dingbat_nds_hd_fb_width(st) == 768,
            "a rewind keeps HD",
        );
        dingbat_run_frame(st);
        t.check(hdAsUpscale(st, 3).1 > 0, "and draws 3D in HD again");
        dingbat_nds_set_hd(st, 1);
        t.check(dingbat_nds_hd_fb(st).is_null(), "off");
    }

    println!("DS: the GPU export (the app's Metal 3D)");
    if ndsHave(&["built/Simple_Quad.nds"]) {
        let rom = ndsStaged("built/Simple_Quad.nds", b"");
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads");
        for _ in 0..60 {
            dingbat_run_frame(st);
        }
        let plain = frameHash(st);
        t.check(
            dingbat_nds_gpu_frames(st) == 0
                && dingbat_nds_gpu_scene(st).is_null()
                && dingbat_nds_gpu_lines(st).is_null(),
            "off by default: no export",
        );
        dingbat_nds_set_gpu(st, 1);
        t.check(dingbat_load_rom(st, &rom, None) == 0, "a setting made before a load is the next game's");
        for _ in 0..60 {
            dingbat_run_frame(st);
        }
        let shown = lines_with_3d(st);
        t.check(
            dingbat_nds_gpu_frames(st) == 60
                && !dingbat_nds_gpu_scene(st).is_null()
                && dingbat_nds_gpu_scene_len(st) > 48
                && ios_nds_core(st).unwrap().gpu3d.gpu_scene[1] > 0
                && !dingbat_nds_gpu_tex(st).is_null()
                && !dingbat_nds_gpu_pal(st).is_null()
                && !dingbat_nds_gpu_plane(st, 0).is_null()
                && !dingbat_nds_gpu_plane(st, 1).is_null()
                && shown == 192,
            &format!("on: each frame's scene, texture images, planes and lines ({} lines show 3D)", shown),
        );
        let _ = dingbat_nds_gpu_rows(st, 0);
        let row100 = ios_nds_core(st).unwrap().gpu.gpu_row_at[100];
        t.check(
            row100 > 0 && row100 <= dingbat_nds_gpu_epoch(st),
            "the planes' rows carry the epoch they were written at",
        );
        t.check(frameHash(st) == plain, "the 1x picture is the one the export off draws");
        dingbat_nds_set_gpu_skip(st, 1);
        for _ in 0..5 {
            dingbat_run_frame(st);
        }
        t.check(frameHash(st) != plain, "the skip: the 1x picture lacks the 3D (the GPU draws it)");
        t.check(dingbat_nds_gpu_current(st) == 1, "the export is of the frame shown");
        let s = takeState(st);
        t.check(
            applyState(st, &s, false) && dingbat_nds_gpu_current(st) == 0,
            "a state load: the GPU's picture is of another moment until a frame runs",
        );
        dingbat_run_frame(st);
        t.check(dingbat_nds_gpu_current(st) == 1, "and current again after one");
        // Every display setting is applied at once: the export set on again keeps
        // this frame's (it used to be cleared: no line showing 3D).
        dingbat_nds_set_gpu(st, 1);
        let again = lines_with_3d(st);
        t.check(
            dingbat_nds_gpu_current(st) == 1 && again == 192,
            &format!("the export set on again keeps the frame's ({} lines)", again),
        );
        dingbat_nds_set_gpu(st, 0);
        dingbat_nds_set_gpu(st, 1);
        t.check(dingbat_nds_gpu_current(st) == 0, "turned off and on: not current until a frame runs");
        dingbat_run_frame(st);
        dingbat_set_rewind(st, 1, 0);
        for _ in 0..25 {
            dingbat_run_frame(st);
        }
        t.check(
            dingbat_nds_gpu_current(st) == 1 && dingbat_rewind_pop(st) == 1 && dingbat_nds_gpu_current(st) == 0,
            "a rewind: not current until a frame runs",
        );
        dingbat_set_rewind(st, 0, 0);
        dingbat_run_frame(st);
        // The app puts the GPU's screens into the core's before taking a picture.
        let pat = vec![0x7C1Fu16; 256 * 192];
        dingbat_nds_put_screens(st, Some(&pat), Some(&pat));
        let fbp = framebuffer_vec(st);
        t.check(
            fbp[0] == 0x7C1Fu16 && fbp[256 * 384 - 1] == 0x7C1Fu16 && dingbat_nds_gpu_current(st) == 1,
            "put_screens: the composite is the GPU's screens (and stays current)",
        );
        dingbat_run_frame(st);
        let fbp = framebuffer_vec(st);
        let mut kept = 0;
        for i in 0..256 * 384 {
            if fbp[i] == 0x7C1Fu16 {
                kept += 1;
            }
        }
        t.check(
            kept < 256 * 384 / 2,
            &format!("the next frame draws the screens again ({} dots of the put picture left)", kept),
        );
        dingbat_nds_set_gpu_skip(st, 0);
        dingbat_nds_set_gpu(st, 0);
        for _ in 0..5 {
            dingbat_run_frame(st);
        }
        t.check(
            dingbat_nds_gpu_frames(st) == 0 && dingbat_nds_gpu_scene(st).is_null() && frameHash(st) == plain,
            "off again: no export, the 3D drawn by the core",
        );
        // Under the skip, a rewind snapshot's frame is drawn whole: a rewind hold
        // shows the 3D (the same picture as without the GPU).
        let popped = |st: &mut State, skip: bool| -> u64 {
            dingbat_nds_set_gpu(st, if skip { 1 } else { 0 });
            dingbat_nds_set_gpu_skip(st, if skip { 1 } else { 0 });
            let _ = dingbat_load_rom(st, &rom, None);
            dingbat_set_rewind(st, 1, 0);
            for _ in 0..95 {
                dingbat_run_frame(st);
            }
            let _ = dingbat_rewind_pop(st);
            let result = frameHash(st);
            dingbat_set_rewind(st, 0, 0);
            result
        };
        let cpuPop = popped(st, false);
        let gpuPop = popped(st, true);
        dingbat_nds_set_gpu_skip(st, 0);
        dingbat_nds_set_gpu(st, 0);
        t.check(gpuPop == cpuPop, "a rewind under the skip shows the 3D, as without it");
    }

    println!("DS: things the DS core lacks refuse cleanly");
    if ndsHave(&["fb_both.nds"]) {
        let rom = ndsStaged("fb_both.nds", b"");
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads");
        dingbat_set_rewind(st, 1, 0);
        let f0 = ndsFrames(st);
        for _ in 0..200 {
            dingbat_run_frame_ahead(st, 2);
        }
        t.check(ndsFrames(st) == f0 + 200, "run-ahead runs plain frames");
        t.check(
            dingbat_clip_history_frames(st) == 0 && dingbat_clip_begin(st, 60, 0) == 0 && dingbat_clip_tick(st) == -1,
            "no clips",
        );
        t.check(dingbat_load_cheats(st, "[x] Good\n82000000 0001\n\n") == "", "cheats: nothing to load into");
        t.check(dingbat_sgb_border(st) == 0 && dingbat_rumble(st) == 0, "no SGB, no rumble");
        dingbat_set_channel_mutes(st, 0x3F);
        dingbat_set_lcd_response(st, 1);
        dingbat_run_frame(st);
        t.check(dingbat_game_fb(st) == dingbat_framebuffer(st), "LCD response leaves the DS picture alone");
        dingbat_set_channel_mutes(st, 0);
        dingbat_set_lcd_response(st, 0);
        t.check(
            dingbat_rollback_init(st, Some(&rom), Some(&rom), 0, 1.0) == 0
                && dingbat_link_init(st, Some(&rom), Some(&rom)) == 0,
            "link refuses a DS game",
        );
        t.check(
            dingbat_is_nds(st) == 1 && dingbat_rollback_active(st) == 0 && dingbat_link_active(st) == 0,
            "and leaves it running",
        );
        dingbat_run_frame(st);
        t.check(ndsFrames(st) == f0 + 202, "frames still run");
        let s = takeState(st);
        t.check(s.starts_with(b"DGBSTATE"), "a DS state");
        let stamp = frameHash(st);
        t.check(dingbat_reset(st) == 0 && dingbat_is_nds(st) == 1 && ndsFrames(st) == 0, "reset reboots in place");
        t.check(applyState(st, &s, false) && frameHash(st) == stamp, "the state loads after the reset");
        let junk = b"not a state at all";
        t.check(!applyState(st, junk, false) && dingbat_state_error_kind(st) == 1, "junk refused as not a state");
    }

    println!("DS: hold-to-rewind, the scrubber and Report a Bug's timeline");
    if ndsHave(&["fb_both.nds"]) {
        dingbat_set_rewind(st, 1, 0);
        t.check(dingbat_load_rom(st, &ndsStaged("fb_both.nds", b""), None) == 0, "loads");
        for _ in 0..300 {
            dingbat_run_frame(st);
        }
        let f1 = ndsFrames(st);
        t.check(
            dingbat_rewind_pop(st) == 1 && dingbat_rewind_pop(st) == 1 && ndsFrames(st) < f1,
            "rewind pops snapshots: an earlier frame",
        );
        let n = dingbat_rewind_scrub_generate(st, 16);
        t.check(
            n > 1 && dingbat_rewind_scrub_thumb_w(st) == 256 && dingbat_rewind_scrub_thumb_h(st) == 384,
            &format!("a strip of 256x384 thumbs (both screens whole): {}", n),
        );
        let oldest = n - 1;
        t.check(dingbat_rewind_scrub_seconds_ago(st, oldest) > 0, "the oldest sample is in the past");
        let live = takeState(st);
        let at = ndsFrames(st);
        let size = dingbat_rewind_scrub_state_size(st, oldest);
        let old: Vec<u8> = if size > 0 { st.state_image[..size as usize].to_vec() } else { Vec::new() };
        t.check(old.starts_with(b"DGBSTATE") && ndsFrames(st) == at, "a sample's state, the live core put back");
        t.check(
            dingbat_rewind_scrub_save_differs(st, oldest) == 0 && ndsFrames(st) == at,
            "the save chip is unchanged across it",
        );
        t.check(dingbat_rewind_commit(st, oldest) == 1 && ndsFrames(st) < at - 100, "commit to the oldest moment");
        let back = frameHash(st);
        t.check(dingbat_rewind_scrub_generate(st, 16) <= 2, "commit drops the newer history");
        t.check(applyState(st, &live, true) && ndsFrames(st) == at, "undo: the state from before");
        t.check(applyState(st, &old, false) && frameHash(st) == back, "the sample's state is that moment");
        dingbat_set_rewind(st, 0, 0);
        for _ in 0..20 {
            dingbat_run_frame(st);
        }
        t.check(dingbat_rewind_pop(st) == 0 && dingbat_rewind_scrub_generate(st, 16) == 0, "rewind off: no ring");
        dingbat_set_rewind(st, 1, 0);
    }

    println!("DS: the stylus, X and Y, the lid");
    if ndsHave(&["built/touch_test.nds"]) {
        t.check(dingbat_load_rom(st, &ndsStaged("built/touch_test.nds", b""), None) == 0, "loads");
        for _ in 0..120 {
            dingbat_run_frame(st);
        }
        // touch_test prints the touch position on the bottom screen's console
        // (its first rows, before the console scrolls).
        let settle = |st: &mut State| {
            for _ in 0..8 {
                dingbat_run_frame(st);
            }
        };
        dingbat_nds_touch(st, 100, 80, 1);
        settle(st);
        let at = bottomRows(st, 9);
        {
            let core = ios_nds_core(st).unwrap();
            let ok = core.input.touching && core.input.touch_x == 100 && core.input.touch_y == 80;
            t.check(ok, "a touch reaches the core");
        }
        dingbat_nds_touch(st, 0, 0, 0);
        settle(st);
        dingbat_nds_touch(st, 30, 150, 1);
        settle(st);
        let elsewhere = bottomRows(st, 9);
        t.check(at != elsewhere, "the game reads the point: its readout moves");
        dingbat_nds_touch(st, 0, 0, 0);
        dingbat_set_input(st, 10, 1);
        t.check((ios_nds_core(st).unwrap().input.extkeyin() & 1) == 0, "X reaches EXTKEYIN");
        dingbat_set_input(st, 11, 1);
        t.check((ios_nds_core(st).unwrap().input.extkeyin() & 2) == 0, "Y reaches EXTKEYIN");
        dingbat_set_input(st, 10, 0);
        dingbat_set_input(st, 11, 0);
        t.check((ios_nds_core(st).unwrap().input.extkeyin() & 3) == 3, "and let go");
        dingbat_set_input(st, 4, 1);
        t.check((ios_nds_core(st).unwrap().input.keyinput() & 1) == 0, "A reaches KEYINPUT");
        dingbat_set_input(st, 4, 0);
        let open = takeState(st);
        dingbat_nds_set_lid(st, 1);
        t.check(ios_nds_core(st).unwrap().input.lid_closed, "the lid closes");
        dingbat_nds_touch(st, 50, 50, 1);
        t.check(!ios_nds_core(st).unwrap().input.touching, "no touch lands on a closed console");
        t.check(
            applyState(st, &open, false) && ios_nds_core(st).unwrap().input.lid_closed,
            "a state load keeps the lid shut",
        );
        dingbat_nds_set_lid(st, 0);
        t.check(!ios_nds_core(st).unwrap().input.lid_closed, "and it opens");
        let mut hum = vec![0i16; 1600];
        for i in 0..hum.len() {
            hum[i] = ((i % 40) * 800) as i16 - 16000;
        }
        dingbat_nds_push_mic(st, Some(&hum), 16000);
        dingbat_run_frame(st);
        t.check(dingbat_is_nds(st) == 1, "microphone samples go in");
    }

    println!("DS: the battery save comes back");
    if ndsHave(&["save_write.nds"]) {
        // save_write counts its boots in a 0.5K EEPROM ("DGB" + count).
        let rom = ndsStaged("save_write.nds", &[0xFFu8; 512]);
        let sav = sav_of(&rom);
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads");
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        dingbat_flush_save(st);
        t.check(
            read_file(&sav).len() == 512 && read_file(&sav)[0..=3] == *b"DGB\x01",
            "the first boot's write is on disk",
        );
        dingbat_unload(st, 1);
        t.check(dingbat_loaded(st) == 0 && dingbat_is_nds(st) == 0 && dingbat_game_fb(st).is_null(), "unloaded");
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads again");
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        dingbat_unload(st, 1);
        t.check(read_file(&sav)[0..=3] == *b"DGB\x02", "the second boot read it and counted on");
    }

    println!("DS: the firmware flash and power-off");
    if ndsHave(&["fw_power.nds"]) {
        // fw_power writes the nickname FWTEST<n> each boot (n = one more than the
        // flash it booted on said) and switches the DS off on START.
        let flash = path_s(&nds_tmp().join("flash.bin"));
        let _ = fs::remove_file(&flash);
        dingbat_set_nds_flash_path(st, Some(&flash));
        let rom = ndsStaged("fw_power.nds", b"");
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads");
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        dingbat_flush_save(st);
        t.check(
            Path::new(&flash).is_file() && contains_bytes(&read_file(&flash), &utf16("FWTEST1")),
            "the flash it wrote is kept",
        );
        t.check(read_file(&flash).ends_with(b"built-in\x08\x00\x00\x00DGBNDSFW"), "with its base");
        dingbat_set_input(st, 7, 1);
        for _ in 0..10 {
            dingbat_run_frame(st);
        }
        dingbat_set_input(st, 7, 0);
        t.check(dingbat_nds_powered_off(st) == 1, "START switches it off");
        t.check(dingbat_state_size(st) == 0, "no state of a console that is off");
        t.check(px(st, 10, 10) == 0 && px(st, 10, 300) == 0, "both screens black");
        t.check(dingbat_reset(st) == 0 && dingbat_nds_powered_off(st) == 0, "reset switches it on");
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        dingbat_unload(st, 1);
        t.check(
            contains_bytes(&read_file(&flash), &utf16("FWTEST2")),
            "a reset keeps the flash: the second boot counted on",
        );
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads again");
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        dingbat_flush_save(st);
        t.check(contains_bytes(&read_file(&flash), &utf16("FWTEST3")), "the next load boots on the kept flash");
        // A firmware dump is another base: the record written on the built-in
        // firmware does not apply to it. (The dump here is this build's own
        // synthesized image, no console's.)
        let dump = path_s(&nds_tmp().join("firmware.bin"));
        fs::write(&dump, nds::boot::synth_firmware()).expect("writeFile");
        dingbat_set_nds_bios(st, None, None, Some(&dump));
        t.check(dingbat_load_rom(st, &rom, None) == 0, "loads on the dump");
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        dingbat_flush_save(st);
        let rec = read_file(&flash);
        t.check(
            contains_bytes(&rec, &utf16("FWTEST1")) && !rec.ends_with(b"built-in\x08\x00\x00\x00DGBNDSFW"),
            "a dump starts from its own settings, kept under its own base",
        );
        dingbat_set_nds_bios(st, None, None, None);
        dingbat_unload(st, 1);
        dingbat_set_nds_flash_path(st, None);
    }

    println!("audio: a gap fades instead of clicking");
    {
        audio::dingbat_audio_open(1, 32768, 1);
        audio::dingbat_audio_set_free(0);
        audio::dingbat_audio_set_target(1081);
        audio::dingbat_audio_clear();
        let tone = vec![0.5f32; 2 * 2000];
        let mut got: Vec<f32> = Vec::new();
        let mut buf = vec![0f32; 2 * 128];
        let mut pull = |got: &mut Vec<f32>, times: usize| {
            for _ in 0..times {
                let n = audio::dingbat_audio_read(&mut buf, 128) as usize;
                for i in 0..n {
                    got.push(buf[2 * i]);
                }
                for _ in n..128 {
                    got.push(0f32); // the caller's zero fill
                }
            }
        };
        for _round in 0..2 {
            audio::dingbat_audio_put(audio::Samples::F32(&tone));
            pull(&mut got, 40);
        }
        let mut jump = 0f32;
        let mut loud = 0;
        for i in 1..got.len() {
            jump = f32::max(jump, (got[i] - got[i - 1]).abs());
            if got[i] > 0.45 {
                loud += 1;
            }
        }
        t.check(jump < 0.02, &format!("no step between samples through two gaps: {}", f32s(jump)));
        t.check(loud > 2500, &format!("the tone plays between them: {}", loud));
        t.check(got[got.len() - 1].abs() < 0.001, "and it ends in silence");
        audio::dingbat_audio_clear();
    }

    println!("DS: sound into the ring at the DS's rate");
    if ndsHave(&["snd_tone.nds"]) {
        t.check(dingbat_load_rom(st, &ndsStaged("snd_tone.nds", b""), None) == 0, "loads");
        t.check(
            audio::dingbat_audio_sample_rate() == 32728,
            &format!("the ring runs at the DS's rate: {}", audio::dingbat_audio_sample_rate()),
        );
        for _ in 0..20 {
            dingbat_run_frame(st);
        }
        dingbat_set_fast_forward(st, 0);
        audio::dingbat_audio_set_free(1); // plain pops: count what arrives
        audio::dingbat_audio_clear();
        let mut buf = vec![0f32; 2 * 8192];
        let mut drain = || -> (isize, f32, f32) {
            let (mut n, mut got) = (0isize, 0isize);
            let (mut l, mut r) = (0f32, 0f32);
            loop {
                got = audio::dingbat_audio_read(&mut buf, 8192) as isize;
                if got <= 0 {
                    break;
                }
                for i in 0..got as usize {
                    l = f32::max(l, buf[2 * i].abs());
                    r = f32::max(r, buf[2 * i + 1].abs());
                }
                n += got;
            }
            (n, l, r)
        };
        let mut total: isize = 0;
        let (mut peakL, mut peakR) = (0f32, 0f32);
        for _ in 0..60 {
            dingbat_run_frame(st);
            let (n, l, r) = drain();
            total += n;
            peakL = f32::max(peakL, l);
            peakR = f32::max(peakR, r);
        }
        // 60 frames of 1120380 master cycles, a sample every 2048: 60 x 547.06.
        t.check(total >= 60 * 546 && total <= 60 * 548, &format!("a frame's worth of samples a frame: {}", total));
        t.check(peakL > 0.01 && peakR > 0.01, "both channels sound");
        t.check(dingbat_audio_ahead(st) == 0, "drained: not ahead");
        dingbat_run_frame(st);
        t.check(dingbat_audio_ahead(st) == 1, "a frame queued: ahead (the pacing contract)");
        let _ = drain();
        dingbat_set_turbo(st, 1);
        for _ in 0..4 {
            dingbat_run_frame(st);
            let _ = drain();
        }
        total = 0;
        for _ in 0..20 {
            dingbat_run_frame(st);
            total += drain().0;
        }
        t.check((total - 20 * 547 / 2).abs() <= 2, &format!("2x: half the samples: {}", total));
        dingbat_set_turbo(st, 0);
        dingbat_set_volume(st, 0, 0);
        dingbat_run_frame(st);
        let (n, l, _) = drain();
        t.check(n > 500 && l == 0.0, "volume 0: silence, still paced");
        dingbat_set_volume(st, 100, 0);
        dingbat_nds_set_lid(st, 1); // snd_tone does not sleep; a sleeping DS pads silence
        dingbat_nds_set_lid(st, 0);
        dingbat_set_fast_forward(st, 1);
        audio::dingbat_audio_set_free(0);
    }

    println!("DS -> GBA -> DS");
    if ndsHave(&["fb_both.nds"]) {
        let ds = ndsStaged("fb_both.nds", b"");
        t.check(dingbat_load_rom(st, &ds, None) == 0 && dingbat_is_nds(st) == 1, "a DS game");
        for _ in 0..5 {
            dingbat_run_frame(st);
        }
        t.check(dingbat_load_rom(st, &staged("tests/roms/gbaedge.gba"), None) == 0, "a GBA game");
        t.check(
            dingbat_is_nds(st) == 0
                && ios_nds_core(st).is_none()
                && dingbat_fb_width(st) == 240
                && dingbat_fb_height(st) == 160,
            "the DS core is gone",
        );
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        dingbat_set_input(st, 10, 1);
        dingbat_set_input(st, 11, 1); // DS-only ids: ignored
        dingbat_run_frame(st);
        t.check(dingbat_nds_top_rgba(st).is_null() && dingbat_nds_powered_off(st) == 0, "DS calls are no-ops");
        dingbat_nds_touch(st, 10, 10, 1);
        dingbat_nds_set_lid(st, 1);
        dingbat_nds_set_lid(st, 0);
        t.check(
            dingbat_load_rom(st, &ds, None) == 0 && dingbat_is_nds(st) == 1 && dingbat_fb_height(st) == 384,
            "and a DS game again",
        );
        for _ in 0..5 {
            dingbat_run_frame(st);
        }
        t.check(px(st, 128, 300) == 0x7C1F, "drawing");
        let gbaState = {
            let _ = dingbat_load_rom(st, &staged("tests/roms/gbaedge.gba"), None);
            takeState(st)
        };
        let _ = dingbat_load_rom(st, &ds, None);
        t.check(
            !applyState(st, &gbaState, false) && dingbat_state_error_kind(st) == 2,
            "a GBA state is the wrong core",
        );
        dingbat_unload(st, 1);
    }

    println!("DS: the real BIOS");
    let biosDir = std::env::var("DINGBAT_NDS_BIOS").unwrap_or_else(|_| {
        format!("{}/Documents/emu/nds/NDS Bios & Firmware", std::env::var("HOME").unwrap_or_default())
    });
    let b9 = path_s(&Path::new(&biosDir).join("bios9.bin"));
    let b7 = path_s(&Path::new(&biosDir).join("bios7.bin"));
    if ndsHave(&["fb_both.nds"]) && Path::new(&b9).is_file() && Path::new(&b7).is_file() {
        dingbat_set_nds_bios(st, Some(&b9), Some(&b7), None);
        t.check(dingbat_load_rom(st, &ndsStaged("fb_both.nds", b""), None) == 0, "loads on the dumps");
        let (h9, h7) = {
            let n = ios_nds_core(st).unwrap();
            (n.hle_bios9, n.hle_bios7)
        };
        t.check(!h9 && !h7, "the real BIOS");
        for _ in 0..10 {
            dingbat_run_frame(st);
        }
        t.check(px(st, 128, 300) == 0x7C1F, "drawing");
        dingbat_set_nds_bios(st, None, None, None);
        dingbat_unload(st, 1);
    } else {
        println!("  skip (no BIOS dumps)");
    }

    println!("DS: frame time");
    {
        let ss = std::env::var("DINGBAT_NDS_BENCH_ROM").unwrap_or_else(|_| {
            format!("{}/Documents/emu/nds/PokemonSoulSilver.nds", std::env::var("HOME").unwrap_or_default())
        });
        let name = path_s(Path::new(Path::new(&ss).file_name().unwrap_or_default()));
        if !Path::new(&ss).is_file() {
            println!("  skip (no {})", ss);
        } else {
            // A link in the temp dir, so the battery file would land there.
            let link = path_s(&nds_tmp().join("bench.nds"));
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(&ss, &link).expect("createSymlink");
            let _ = fs::remove_file(sav_of(&link));
            t.check(dingbat_load_rom(st, &link, None) == 0, &format!("loads {}", name));
            for _ in 0..600 {
                dingbat_run_frame(st);
            }
            let t0 = Instant::now();
            for _ in 0..900 {
                dingbat_run_frame(st);
            }
            let ms = t0.elapsed().as_micros() as f64 / 1000.0 / 900.0;
            println!(
                "  note {} frames 600..1500 (intro, HLE BIOS): {:.2} ms/frame ({:.0}. fps)",
                name,
                ms,
                1000.0 / ms
            );
            dingbat_unload(st, 0);
            let _ = fs::remove_file(&link);
        }
    }

    t.failures
}
