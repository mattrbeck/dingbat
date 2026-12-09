// Headless benchmark harness: run a ROM for N frames and report wall time.
// Build: cargo build --release -p dingbat-tests --bin dingbat_bench
// Usage: dingbat_bench <rom> [frames] [warmup_frames] [input_script]
//
// input_script drives the keypad so a benchmark can navigate menus into real
// gameplay and then play during the measured window, e.g.
// "600:START,700:A,900:RIGHT:120". Each entry presses the key at that frame
// and releases it 10 frames later, or after an optional hold duration.
//
// Port of tests/dingbat_bench.nim.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::input::Input;
use dingbat_core::common::lcd_response::{apply, parse_panel, set_panel, LcdResponse};
use dingbat_core::common::test_output::new_test_output;
use dingbat_core::gb;
use dingbat_core::gb::Gb;
use dingbat_core::gba;
use dingbat_core::gba::Gba;
use std::io::Write;
use std::time::Instant;

type InputEvent = (isize, Input, bool); // (frame, key, pressed)

/// PORT: an uncaught Nim exception (readFile, open, parseInt, parseEnum)
/// prints its message and exits 1; so does this.
fn die(msg: &str, kind: &str) -> ! {
    eprintln!("Error: unhandled exception: {} [{}]", msg, kind);
    std::process::exit(1)
}

/// os.getEnv(key, default): the default only when the variable is unset.
fn get_env(key: &str, default: &str) -> String {
    match std::env::var(key) {
        Ok(v) => v,
        Err(_) => default.to_string(),
    }
}

/// strutils.parseInt / parseBiggestInt
fn parse_int(s: &str) -> i64 {
    let b = s.as_bytes();
    let mut i = 0;
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    if i >= b.len() || !b[i].is_ascii_digit() {
        die(&format!("invalid integer: {}", s), "ValueError");
    }
    let mut v: i64 = 0;
    while i < b.len() {
        if b[i] == b'_' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            i += 1;
            continue;
        }
        if !b[i].is_ascii_digit() {
            die(&format!("invalid integer: {}", s), "ValueError");
        }
        v = match v.checked_mul(10).and_then(|x| x.checked_add((b[i] - b'0') as i64)) {
            Some(x) => x,
            None => die(&format!("invalid integer: {}", s), "ValueError"),
        };
        i += 1;
    }
    if neg { -v } else { v }
}

/// strutils.parseEnum[Input]: names compared as nimIdentNormalize does
/// (first character exact, the rest case- and underscore-insensitive).
fn parse_input(s: &str) -> Input {
    fn norm(x: &str) -> String {
        let mut r = String::new();
        for (i, c) in x.chars().enumerate() {
            if i == 0 {
                r.push(c);
            } else if c != '_' {
                r.push(c.to_ascii_lowercase());
            }
        }
        r
    }
    for &v in Input::ALL {
        if norm(&format!("{:?}", v)) == norm(s) {
            return v;
        }
    }
    die(&format!("Invalid enum value: {}", s), "ValueError")
}

fn read_file(path: &str) -> Vec<u8> {
    match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => die(&format!("cannot open: {}", path), "IOError"),
    }
}

fn create_file(path: &str) -> std::fs::File {
    match std::fs::File::create(path) {
        Ok(f) => f,
        Err(e) => die(&format!("cannot open: {}", path), "IOError"),
    }
}

fn u16_bytes(buf: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(buf.len() * 2);
    for &v in buf {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

// ---- Frame-sequence dump (DINGBAT_BENCH_DUMP_SEQ=<first>:<count>) ----
// Writes `count` consecutive framebuffers to DUMP_PATH as one file (an
// alternate-frame flicker cannot be judged from one screenshot).
// DINGBAT_BENCH_LCD=<off|on|dmg|cgb|agb|ags> runs them through the shipping
// panel model; the four panel names force one panel regardless of machine.
#[derive(Default)]
struct SeqDump {
    first: isize,
    count: isize,
    fh: Option<std::fs::File>,
    open: bool,
    lcd: LcdResponse,
}

fn seq_dump_init(gba: bool, cgb: bool, sgb: bool) -> SeqDump {
    let mut result = SeqDump::default();
    let spec = get_env("DINGBAT_BENCH_DUMP_SEQ", "");
    if spec.len() == 0 {
        return result;
    }
    let parts: Vec<&str> = spec.split(':').collect();
    result.first = parse_int(parts[0]) as isize;
    result.count = if parts.len() > 1 { parse_int(parts[1]) as isize } else { 1 };
    result.fh = Some(create_file(&get_env("DINGBAT_BENCH_DUMP_PATH", "/tmp/fbseq.bin")));
    result.open = true;
    set_panel(&mut result.lcd, parse_panel(&get_env("DINGBAT_BENCH_LCD", "off"), gba, cgb, sgb), 0.0);
    result
}

/// Called for EVERY frame, not just the dumped ones: the panel has to settle
/// through the run-up or the first dumped frame would be freshly seeded and
/// show no response at all.
fn seq_dump_tick(d: &mut SeqDump, frame: isize, fb: &[u16]) {
    if d.count == 0 {
        return;
    }
    let p = apply(&mut d.lcd, fb, fb.len() as isize);
    if !d.open || frame < d.first || frame >= d.first + d.count {
        return;
    }
    let _ = d.fh.as_mut().unwrap().write_all(&u16_bytes(&p[..fb.len()]));
    if frame == d.first + d.count - 1 {
        d.fh = None; // close
        d.open = false;
    }
}

fn seq_dump_done(d: &SeqDump) -> bool {
    d.count > 0 && !d.open
}

fn parse_script(script: &str) -> Vec<InputEvent> {
    let mut result = Vec::new();
    for entry in script.split(',') {
        if entry.len() == 0 {
            continue;
        }
        let parts: Vec<&str> = entry.split(':').collect();
        let frame = parse_int(parts[0]) as isize;
        let key = parse_input(&parts[1].to_ascii_uppercase());
        let hold = if parts.len() > 2 { parse_int(parts[2]) as isize } else { 10 };
        result.push((frame, key, true));
        result.push((frame + hold, key, false));
    }
    result
}

// With DINGBAT_BENCH_HASH=1, print a rolling FNV-1a hash of the framebuffer
// after every frame, for pixel-exact A/B comparison between builds.
fn fnv(h: u64, buf: &[u16]) -> u64 {
    let mut result = h;
    for &v in buf {
        result = (result ^ v as u64) * 0x100000001B3u64;
    }
    result
}

// ---- Hardware counters (macOS) ----
// Wall-clock fps cannot resolve a percent-level A/B: two builds differing
// only in code the ROM never executes measure ~1.3% apart from link layout.
// Instructions-retired counts work done, not where it lives.
// PORT: the Nim reads proc_pid_rusage(RUSAGE_INFO_V4) on macOS; that is an
// FFI call, which this crate (safe Rust only) cannot make, so every platform
// takes the Nim's non-macOS branch: (0, 0). DINGBAT_BENCH_COUNTERS=1 still
// prints its line, with zeros.
fn hw_counters() -> (u64, u64) {
    (0u64, 0u64)
}

// ---- Rewind capture cost (everything that touches common/rewind.rs) ----
// DINGBAT_BENCH_REWIND selects what the frontends do:
//   off     no ring (the baseline)
//   native  maybe_push(payload): src/dingbat.nim passes no thumbnail proc
//   web     maybe_push(payload, thumb): src/dingbat_wasm.nim does
// DINGBAT_BENCH_REWIND_CAP overrides the ring cap in bytes (web: 16 MB on
// iOS, 64 MB elsewhere); DINGBAT_BENCH_REWIND_INTERVAL the snapshot interval.
mod bench_rewind {
    use super::*;
    use dingbat_core::common::rewind::*;
    use dingbat_core::common::serialize::bgr555_bytes;

    pub use dingbat_core::common::rewind::Rewind;

    pub fn rewind_mode() -> String {
        get_env("DINGBAT_BENCH_REWIND", "off")
    }

    pub fn make_bench_rewind() -> Option<Rewind> {
        if rewind_mode() == "off" {
            return None;
        }
        let cap = parse_int(&get_env("DINGBAT_BENCH_REWIND_CAP", &REWIND_CAP_BYTES.to_string())) as isize;
        let iv = parse_int(&get_env("DINGBAT_BENCH_REWIND_INTERVAL", &REWIND_INTERVAL.to_string())) as isize;
        Some(new_rewind(cap, iv, REWIND_KEY_EVERY))
    }

    pub fn report_rewind(rw: &Option<Rewind>, frames: isize, elapsed: f64) {
        let rw = match rw {
            Some(rw) => rw,
            None => return,
        };
        let MemBreakdown { deltas: d, latest: l, thumbs: t, keyframes: k } = rw.mem_breakdown();
        println!(
            "  rewind[{}]: snapshots={} mem={:.2} MB (deltas {:.2} latest {:.2} thumbs {:.2} keys {:.2})",
            rewind_mode(),
            rw.len(),
            rw.mem_used() as f64 / 1048576.0,
            d as f64 / 1048576.0,
            l as f64 / 1048576.0,
            t as f64 / 1048576.0,
            k as f64 / 1048576.0
        );
        // PORT: dropped when defined(rewindprof)
    }

    pub fn rewind_tick_gba(rw: &mut Option<Rewind>, mode: &str, emu: &mut Gba) {
        if let Some(rw) = rw {
            if mode == "web" {
                let _ = rw.maybe_push(
                    emu,
                    &mut |g: &mut Gba| gba::state_payload(g),
                    Some(&mut |g: &mut Gba| RewindThumb { w: 240, h: 160, pixels: bgr555_bytes(&g.ppu.framebuffer) }),
                );
            } else {
                let _ = rw.maybe_push(emu, &mut |g: &mut Gba| gba::state_payload(g), None);
            }
        }
    }

    pub fn rewind_tick_gb(rw: &mut Option<Rewind>, mode: &str, emu: &mut Gb) {
        if let Some(rw) = rw {
            if mode == "web" {
                let _ = rw.maybe_push(
                    emu,
                    &mut |g: &mut Gb| gb::state_payload(g),
                    Some(&mut |g: &mut Gb| RewindThumb { w: 160, h: 144, pixels: bgr555_bytes(&g.ppu.framebuffer) }),
                );
            } else {
                let _ = rw.maybe_push(emu, &mut |g: &mut Gb| gb::state_payload(g), None);
            }
        }
    }

    fn pop(rw: &mut Rewind) -> Vec<u8> {
        match rw.pop() {
            Ok(s) => s,
            Err(e) => die(&e, "ValueError"),
        }
    }

    // DINGBAT_BENCH_REWIND_VERIFY=1: pop every retained snapshot, apply it to
    // the live core, re-serialize and require the bytes back; covers the
    // codec, the delta chain and the core's load path on a real game.
    pub fn rewind_verify_gba(rw: &mut Option<Rewind>, emu: &mut Gba) {
        if let Some(rw) = rw {
            if get_env("DINGBAT_BENCH_REWIND_VERIFY", "") == "1" {
                let mut checked = 0;
                let mut bad = 0;
                loop {
                    let snap = pop(rw);
                    if snap.len() == 0 {
                        break;
                    }
                    if let Err(e) = gba::apply_state_payload(emu, &snap) {
                        die(&e.to_string(), "StateError");
                    }
                    if gba::state_payload(emu) != snap {
                        bad += 1;
                    }
                    checked += 1;
                }
                println!(
                    "  rewind verify: {} snapshots restored, {} mismatches{}",
                    checked,
                    bad,
                    if bad == 0 { "  OK" } else { "  *** FAILED ***" }
                );
            }
        }
    }

    pub fn rewind_verify_gb(rw: &mut Option<Rewind>, emu: &mut Gb) {
        if let Some(rw) = rw {
            if get_env("DINGBAT_BENCH_REWIND_VERIFY", "") == "1" {
                let mut checked = 0;
                let mut bad = 0;
                loop {
                    let snap = pop(rw);
                    if snap.len() == 0 {
                        break;
                    }
                    if let Err(e) = gb::apply_state_payload(emu, &snap) {
                        die(&e.to_string(), "StateError");
                    }
                    if gb::state_payload(emu) != snap {
                        bad += 1;
                    }
                    checked += 1;
                }
                println!(
                    "  rewind verify: {} snapshots restored, {} mismatches{}",
                    checked,
                    bad,
                    if bad == 0 { "  OK" } else { "  *** FAILED ***" }
                );
            }
        }
    }
}
use bench_rewind::*;

fn run_scripted_gba(emu: &mut Gba, script: &[InputEvent], f: isize) {
    for &(frame, key, pressed) in script {
        if frame == f {
            gba::handle_input(emu, key, pressed);
        }
    }
    gba::step_frame(emu);
}

fn file_stem(p: &str) -> String {
    std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn report_speed(rom_path: &str, frames: isize, elapsed: f64) {
    println!(
        "{}: {} frames in {:.3}s = {:.1} fps ({:.2}x realtime)",
        file_stem(rom_path),
        frames,
        elapsed,
        frames as f64 / elapsed,
        frames as f64 / elapsed / 59.7275
    );
}

fn state_hash(payload: &[u8]) -> u64 {
    let mut sh = 0xCBF29CE484222325u64;
    for &c in payload {
        sh = (sh ^ c as u64) * 0x100000001B3u64;
    }
    sh
}

fn main_gba(rom_path: &str, frames: isize, warmup: isize, script: &[InputEvent]) {
    let test_out = new_test_output();
    // DINGBAT_BENCH_BIOS points at a real BIOS image; default is HLE
    let bios = get_env("DINGBAT_BENCH_BIOS", "");
    let mut emu = match gba::new_gba(&bios, rom_path, false, bios.len() == 0, false) {
        Ok(e) => e,
        Err(e) => die(&e.to_string(), "IOError"),
    };
    emu.test_output = Some(Box::new(test_out));
    if let Err(e) = gba::post_init(&mut emu) {
        die(&e.to_string(), "IOError");
    }
    // DINGBAT_BENCH_RTC_EPOCH freezes a cartridge RTC's clock (unix seconds),
    // so two runs of an RTC game can be compared state for state
    if get_env("DINGBAT_BENCH_RTC_EPOCH", "").len() > 0 {
        gba::enable_deterministic_rtc(&mut emu, parse_int(&get_env("DINGBAT_BENCH_RTC_EPOCH", "")));
    }
    // DINGBAT_BENCH_STATE loads a .state image before the warmup, to measure
    // a specific in-game scene; it must come from the same ROM.
    let state_path = get_env("DINGBAT_BENCH_STATE", "");
    if state_path.len() > 0 {
        if !gba::load_state_bytes(&mut emu, &read_file(&state_path)) {
            println!("bench: state load REJECTED (ROM/version mismatch): {}", state_path);
            std::process::exit(1);
        }
    }
    // DINGBAT_NO_WAITLOOP=1 turns off idle-loop fast-forwarding, which snaps
    // scheduler.cycles to the next pending event and so moves emulated timing
    // when a change only REMOVES scheduler events. Set it on both builds to
    // A/B a scheduler change.
    if get_env("DINGBAT_NO_WAITLOOP", "") == "1" {
        emu.cpu.attempt_waitloop_detection = false;
    }
    if get_env("DINGBAT_MP2K", "") == "1" {
        emu.mp2k_hle = true;
    }
    // DINGBAT_BENCH_FIFO_INTERP=0 turns off the cubic FIFO reconstruction
    // (the web's "Audio interpolation", default on).
    if get_env("DINGBAT_BENCH_FIFO_INTERP", "") == "0" {
        gba::set_fifo_interp(&mut emu, false);
    }
    // DINGBAT_BENCH_SILENT=1: nobody hears it (the web's mute / volume 0);
    // =toggle flips it every 37 frames of a hash run (the HLE re-latch).
    let silent_mode = get_env("DINGBAT_BENCH_SILENT", "");
    if silent_mode == "1" {
        gba::set_audio_silent(&mut emu, true);
    }
    if get_env("DINGBAT_MP2K_DUMP", "") == "1" {
        // Exploratory: MP2K detection + SoundInfo dump. Passes are detected
        // from the driver's own writes (mp2k.nim "Runtime detection").
        emu.mp2k_hle = true;
        for f in 0..warmup {
            for &(frame, key, pressed) in script {
                if frame == f {
                    gba::handle_input(&mut emu, key, pressed);
                }
            }
            gba::step_frame(&mut emu);
        }
        let sip = gba::read_word_internal(&mut emu, 0x03007FF0u32);
        println!("SoundInfo ptr @03007FF0 = 0x{:08X}", sip);
        if (sip >> 24) != 0 {
            let magic = gba::read_word_internal(&mut emu, sip);
            println!("  magic = 0x{:08X}  (ok={})", magic, magic == 0x68736D54u32);
            let max_chans = gba::read_byte_internal(&mut emu, sip + 6);
            let master_vol = gba::read_byte_internal(&mut emu, sip + 7);
            println!("  maxChans={} masterVol={}", max_chans, master_vol);
            println!("  engaged={} compressed_skipped={}", emu.mp2k_ref().engaged, emu.mp2k_ref().compressed_skipped);
            let mut active = 0;
            for i in 0..12u32 {
                let cb = sip + 0x50u32 + i * 64;
                let status = gba::read_byte_internal(&mut emu, cb);
                if (status & 0xC7u8) != 0 {
                    active += 1;
                    let wave = gba::read_word_internal(&mut emu, cb + 0x24);
                    let type_ = gba::read_byte_internal(&mut emu, cb + 1);
                    let env_vol = gba::read_byte_internal(&mut emu, cb + 9);
                    let freq = gba::read_word_internal(&mut emu, cb + 0x20);
                    println!(
                        "  ch{} status=0x{:02X} type=0x{:02X} envVol={} freq={} wave=0x{:08X}",
                        i, status, type_, env_vol, freq, wave
                    );
                }
            }
            println!("  active channels = {}", active);
        }
        return;
    }
    if get_env("DINGBAT_BENCH_HASH", "") == "1" {
        let mut h = 0xCBF29CE484222325u64;
        for f in 0..warmup + frames {
            for &(frame, key, pressed) in script {
                if frame == f {
                    gba::handle_input(&mut emu, key, pressed);
                }
            }
            if silent_mode == "toggle" && f % 37 == 0 {
                let on = !emu.apu.silent;
                gba::set_audio_silent(&mut emu, on);
            }
            gba::step_frame(&mut emu);
            h = fnv(h, &emu.ppu.framebuffer);
            println!("{} {:016X}", f, h);
        }
        // The whole machine at the end, not just what it drew
        let payload = gba::state_payload(&mut emu);
        println!("state {:016X}", state_hash(&payload));
        if get_env("DINGBAT_BENCH_STATE_OUT", "").len() > 0 {
            let path = get_env("DINGBAT_BENCH_STATE_OUT", "");
            if std::fs::write(&path, gba::state_payload(&mut emu)).is_err() {
                die(&format!("cannot open: {}", path), "IOError");
            }
        }
        return;
    }
    let mut sq = seq_dump_init(true, false, false);
    if sq.count > 0 {
        let mut f = 0;
        while !seq_dump_done(&sq) && f < 1_000_000 {
            run_scripted_gba(&mut emu, script, f);
            seq_dump_tick(&mut sq, f, &emu.ppu.framebuffer);
            f += 1;
        }
        println!("bench: dumped {} frames from {}", sq.count, sq.first);
        return;
    }
    let dump_frame = get_env("DINGBAT_BENCH_DUMP", "");
    if dump_frame.len() > 0 {
        for f in 0..=parse_int(&dump_frame) as isize {
            run_scripted_gba(&mut emu, script, f);
        }
        let mut fh = create_file(&get_env("DINGBAT_BENCH_DUMP_PATH", "/tmp/fb.bin"));
        let _ = fh.write_all(&u16_bytes(&emu.ppu.framebuffer));
        return;
    }
    // DINGBAT_BENCH_SAVESTATE: as on the GB path, write a .state after the
    // warmup so later runs resume the scene with DINGBAT_BENCH_STATE.
    let save_path = get_env("DINGBAT_BENCH_SAVESTATE", "");
    if save_path.len() > 0 {
        for f in 0..warmup {
            run_scripted_gba(&mut emu, script, f);
        }
        if !gba::save_state(&mut emu, &save_path, false) {
            std::process::exit(1);
        }
        println!("bench: wrote state after {} frames: {}", warmup, save_path);
        return;
    }
    for f in 0..warmup {
        run_scripted_gba(&mut emu, script, f);
    }
    let mut rw = make_bench_rewind();
    let mode = rewind_mode();
    let (ins0, cyc0) = hw_counters();
    let start = Instant::now();
    for i in 0..frames {
        run_scripted_gba(&mut emu, script, warmup + i);
        rewind_tick_gba(&mut rw, &mode, &mut emu);
    }
    let elapsed = start.elapsed().as_nanos() as f64 / 1e9;
    let (ins1, cyc1) = hw_counters();
    report_speed(rom_path, frames, elapsed);
    if get_env("DINGBAT_BENCH_COUNTERS", "") == "1" {
        println!("  instructions={} hwcycles={}", ins1 - ins0, cyc1 - cyc0);
    }
    report_rewind(&rw, frames, elapsed);
    rewind_verify_gba(&mut rw, &mut emu);
    if emu.mp2k.is_some() && emu.mp2k_hle {
        let m = emu.mp2k_ref();
        println!(
            "  mp2k: passes={} engaged={} avg_out_energy={}",
            m.dbg_hook_fires,
            m.engaged,
            if m.dbg_out_count > 0 {
                format!("{:.4}", m.dbg_out_energy / m.dbg_out_count as f64)
            } else {
                "0".to_string()
            }
        );
    }
    // PORT: dropped when defined(contObjVerify), defined(fetchprof),
    // defined(pcprofile)
}

fn main_gb(rom_path: &str, frames: isize, warmup: isize, script: &[InputEvent]) {
    let test_out = new_test_output();
    // DINGBAT_BENCH_RTC_EPOCH freezes an MBC3/HuC3/TAMA5 clock, as on the GBA
    // path, so a cartridge clock cannot make two runs differ.
    if get_env("DINGBAT_BENCH_RTC_EPOCH", "").len() > 0 {
        gb::enable_deterministic_gb_rtc(parse_int(&get_env("DINGBAT_BENCH_RTC_EPOCH", "")));
    }
    // DINGBAT_BENCH_GB_DMG=1 runs a CGB-flagged cart on DMG hardware (a
    // dual-mode cart as a DMG would run it).
    let mut emu = match gb::new_gb("", rom_path, true, false, false, get_env("DINGBAT_BENCH_GB_DMG", "") == "1") {
        Ok(e) => e,
        Err(e) => die(&e.to_string(), "IOError"),
    };
    emu.test_output = Some(Box::new(test_out));
    // DINGBAT_BENCH_SGB=1 plugs an SGB-flagged cart into the adapter (the
    // web's "Super Game Boy mode"); the cart header still decides.
    emu.sgb_requested = get_env("DINGBAT_BENCH_SGB", "") == "1";
    gb::post_init(&mut emu);
    let silent_mode = get_env("DINGBAT_BENCH_SILENT", ""); // as on the GBA path
    if silent_mode == "1" {
        emu.apu.silent = true;
    }
    // As on the GBA path: load an in-game scene; a title screen exercises
    // almost none of the PPU or CPU that gameplay does.
    let state_path = get_env("DINGBAT_BENCH_STATE", "");
    if state_path.len() > 0 {
        if !gb::load_state_bytes(&mut emu, &read_file(&state_path)) {
            println!("bench: state load REJECTED (ROM/version mismatch): {}", state_path);
            std::process::exit(1);
        }
    }

    // The GB core emits frames while the LCD is off (lcd_off_frame), so a fixed
    // frame count is not a fixed amount of work. Stepping by hand lets the
    // rebase return value be summed into an exact emulated-cycle total, which
    // IS comparable across builds.
    let mut total_cycles = 0u64;
    let run_scripted = |emu: &mut Gb, total_cycles: &mut u64, f: isize| {
        for &(frame, key, pressed) in script {
            if frame == f {
                gb::handle_input(emu, key, pressed);
            }
        }
        gb::apply_cheats(emu);
        while !emu.ppu.frame {
            gb::tick(emu);
        }
        emu.ppu.frame = false;
        // gb_rebase, not scheduler.rebase: it also catches the lazily-advanced
        // APU channels up and moves their deadlines with the events, as
        // step_frame does.
        *total_cycles += gb::gb_rebase(emu) as u64;
    };

    if get_env("DINGBAT_BENCH_HASH", "") == "1" {
        let mut h = 0xCBF29CE484222325u64;
        for f in 0..warmup + frames {
            if silent_mode == "toggle" && f % 37 == 0 {
                emu.apu.silent = !emu.apu.silent;
            }
            run_scripted(&mut emu, &mut total_cycles, f);
            h = fnv(h, &emu.ppu.framebuffer);
            println!("{} {:016X}", f, h);
        }
        // The whole machine at the end, as on the GBA path
        let payload = gb::state_payload(&mut emu);
        println!("state {:016X}", state_hash(&payload));
        return;
    }
    // Writes a .state after the warmup, so a scripted run can manufacture the
    // in-game scene that later runs load with DINGBAT_BENCH_STATE.
    let save_path = get_env("DINGBAT_BENCH_SAVESTATE", "");
    if save_path.len() > 0 {
        for f in 0..warmup {
            run_scripted(&mut emu, &mut total_cycles, f);
        }
        if !gb::save_state(&mut emu, &save_path, false) {
            std::process::exit(1);
        }
        println!("bench: wrote state after {} frames: {}", warmup, save_path);
        return;
    }
    let cgb = emu.cgb_enabled;
    let sgb = gb::sgb_active(&mut emu);
    let mut sq = seq_dump_init(false, cgb, sgb);
    if sq.count > 0 {
        let mut f = 0;
        while !seq_dump_done(&sq) && f < 1_000_000 {
            run_scripted(&mut emu, &mut total_cycles, f);
            seq_dump_tick(&mut sq, f, &emu.ppu.framebuffer);
            f += 1;
        }
        println!("bench: dumped {} frames from {}", sq.count, sq.first);
        return;
    }
    let dump_frame = get_env("DINGBAT_BENCH_DUMP", "");
    if dump_frame.len() > 0 {
        for f in 0..=parse_int(&dump_frame) as isize {
            run_scripted(&mut emu, &mut total_cycles, f);
        }
        let mut fh = create_file(&get_env("DINGBAT_BENCH_DUMP_PATH", "/tmp/fb.bin"));
        let _ = fh.write_all(&u16_bytes(&emu.ppu.framebuffer));
        return;
    }

    for f in 0..warmup {
        run_scripted(&mut emu, &mut total_cycles, f);
    }
    let mut rw = make_bench_rewind();
    let mode = rewind_mode();
    total_cycles = 0;
    let (ins0, cyc0) = hw_counters();
    let start = Instant::now();
    for i in 0..frames {
        run_scripted(&mut emu, &mut total_cycles, warmup + i);
        rewind_tick_gb(&mut rw, &mode, &mut emu);
    }
    let elapsed = start.elapsed().as_nanos() as f64 / 1e9;
    let (ins1, cyc1) = hw_counters();
    report_speed(rom_path, frames, elapsed);
    report_rewind(&rw, frames, elapsed);
    rewind_verify_gb(&mut rw, &mut emu);
    println!("  cycles={} mcps={:.2}", total_cycles, total_cycles as f64 / elapsed / 1e6);
    // Emulated cycles are the "same work?" check; instructions are the
    // layout-immune cost measure. A/B is only meaningful when cycles match.
    if get_env("DINGBAT_BENCH_COUNTERS", "") == "1" {
        println!(
            "  instructions={} hwcycles={} ins_per_emucycle={:.5}",
            ins1 - ins0,
            cyc1 - cyc0,
            (ins1 - ins0) as f64 / total_cycles as f64
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 1 {
        println!("Usage: dingbat_bench <rom> [frames] [warmup]");
        std::process::exit(1);
    }
    let rom_path = args[0].clone();
    let frames = if args.len() > 1 { parse_int(&args[1]) as isize } else { 600 };
    let warmup = if args.len() > 2 { parse_int(&args[2]) as isize } else { 120 };
    let script = if args.len() > 3 { parse_script(&args[3]) } else { Vec::new() };

    let ext = match std::path::Path::new(&rom_path).extension() {
        Some(e) => format!(".{}", e.to_string_lossy()).to_ascii_lowercase(),
        None => String::new(),
    };

    if ext == ".gba" || ext == ".bin" {
        main_gba(&rom_path, frames, warmup, &script);
    } else {
        main_gb(&rom_path, frames, warmup, &script);
    }
}
