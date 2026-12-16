//! The web front end's Rust half (dingbat-em, dingbat-em-nds) driven natively,
//! as web/index.js drives it: what one call leaves behind for the next.
#![allow(non_snake_case, non_upper_case_globals)]

use dingbat_core::gb::PrnState;
use dingbat_em::dingbat_wasm::*;
use dingbat_em_nds::dingbat_nds_wasm as dsw;
use std::cell::Cell;
use std::path::Path;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {msg}");
    } else {
        println!("  [FAIL] {msg}");
        failures.set(failures.get() + 1);
    }
}

fn add_u32(s: &mut Vec<u8>, v: u32) {
    s.extend_from_slice(&v.to_le_bytes());
}

/// A 32 KiB MBC3+TIMER+RAM+BATTERY cart that spins in place (JR -2 at the
/// entry point).
fn rtc_rom(name: &str) {
    let mut rom = vec![0u8; 0x8000];
    rom[0x100] = 0x18;
    rom[0x101] = 0xFE;
    rom[0x147] = 0x10;
    rom[0x149] = 0x03;
    std::fs::write(name, rom).unwrap();
}

/// A battery file with the MBC3 clock footer: live registers `live`, dumped
/// at unix second `ts`.
fn rtc_sav(name: &str, live: [u8; 5], ts: i64) {
    let mut s = vec![0u8; 0x8000];
    for v in live {
        add_u32(&mut s, v as u32);
    }
    for _ in 0..5 {
        add_u32(&mut s, 0);
    }
    s.extend_from_slice(&ts.to_le_bytes());
    std::fs::write(name, s).unwrap();
}

fn rtc_live(em: &mut Em) -> [u8; 5] {
    em.state_gb.as_mut().map(|g| g.cartridge.mbc3_ref().rtc_live).unwrap_or_default()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

const EPOCH: f64 = 1_700_000_000.0;

fn gb_clock_after_online(em: &mut Em) {
    println!("GB: an online session's frozen clock stays with it");
    rtc_rom("a.gb");
    rtc_rom("b.gb");
    check(rollback_init(em, "a.gb", "b.gb", 0, EPOCH) == 1, "a GB online session starts");
    rollback_exit(em);
    rtc_rom("rom.gb");
    // a day, an hour, a minute and a second ago
    rtc_sav("rom.sav", [5, 10, 3, 100, 0], unix_now() - 90061);
    init_from_emscripten(em, "rom.gb");
    let r = rtc_live(em);
    check(
        (r[0] == 6 || r[0] == 7) && r[1..] == [11, 4, 101, 0],
        &format!("the next game's clock catches up to now, not to the session's epoch (got {r:?})"),
    );

    check(rollback_init(em, "a.gb", "b.gb", 0, EPOCH) == 1, "another GB online session starts");
    check(rollback_exit_to_single(em) == 1, "and goes on alone");
    let before = rtc_live(em);
    for _ in 0..130 {
        loop_tick(em);
    }
    let after = rtc_live(em);
    check(after != before, &format!("the clock runs on alone ({before:?} -> {after:?})"));
}

/// An online GB session that began an hour ago, then play alone: the clock
/// has the hour, and ticks. A state kept during the session ticks too.
fn gb_clock_catches_up(em: &mut Em) {
    println!("GB: the clock after an online session has the session's time in it");
    let epoch = unix_now() - 3600;
    check(rollback_init(em, "a.gb", "b.gb", 0, epoch as f64) == 1, "a session starts");
    let kept = em.state_gb_rollback.as_mut().map(|rb| rb.link.cores[0].state_bytes(false)).unwrap_or_default();
    check(rollback_exit_to_single(em) == 1, "and goes on alone");
    let r = rtc_live(em);
    check(r[0] <= 5 && r[1..] == [0, 1, 0, 0], &format!("an hour has passed (got {r:?})"));
    check(wasm_load_state(em, Some(&kept), 0) == 1, "a state kept in the session loads");
    let before = rtc_live(em);
    for _ in 0..130 {
        loop_tick(em);
    }
    let after = rtc_live(em);
    check(after != before, &format!("its clock runs ({before:?} -> {after:?})"));
}

fn gba_clock_off(em: &mut Em) -> i64 {
    em.state_gba.as_ref().map_or(i64::MAX, |g| (g.rtc_source_seconds() - unix_now()).abs())
}

/// The GBA's clock after an online session, and from a state kept in one.
fn gba_clock_after_online(em: &mut Em) {
    println!("GBA: an online session's frozen clock stays with it");
    let mut rom = vec![0u8; 0x1000];
    rom[0x200..0x20B].copy_from_slice(b"SIIRTC_V001");
    std::fs::write("a.gba", &rom).unwrap();
    std::fs::write("b.gba", &rom).unwrap();
    check(rollback_init(em, "a.gba", "b.gba", 0, EPOCH) == 1, "a GBA online session starts");
    let kept = em.state_rollback.as_mut().map(|rb| rb.link.cores[0].state_bytes(false)).unwrap_or_default();
    check(rollback_exit_to_single(em) == 1, "and goes on alone");
    let d = gba_clock_off(em);
    check(d <= 2, &format!("the clock is the host's again ({d} s off)"));
    check(wasm_load_state(em, Some(&kept), 0) == 1, "a state kept in the session loads");
    let d = gba_clock_off(em);
    check(d <= 2, &format!("its clock is the host's ({d} s off)"));
}

fn printer_mid_packet(em: &mut Em) {
    if let Some(d) = em.state_gb.as_mut().and_then(|g| g.serial.driver.as_mut()) {
        d.printer_driver().printer.state = PrnState::Data;
    }
}

fn printer_at_start(em: &mut Em) -> bool {
    em.state_gb
        .as_mut()
        .and_then(|g| g.serial.driver.as_mut())
        .is_some_and(|d| matches!(d.printer_driver().printer.state, PrnState::Magic1))
}

fn repo_file(rel: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(rel)
}

fn gb_going_back(em: &mut Em) {
    println!("GB: going back takes the clip ring and the printer with it");
    std::fs::copy(repo_file("tests/roms/lcdflicker.gb"), "game.gb").unwrap();
    set_rewind_enabled(em, 1);
    init_from_emscripten(em, "game.gb");
    for _ in 0..300 {
        loop_tick(em);
    }
    let before = clip_history_frames(em);
    printer_mid_packet(em);
    // (the first step is to the newest snapshot: this very frame)
    check(wasm_rewind_pop(em) == 1 && wasm_rewind_pop(em) == 1, "two rewind steps");
    let after = clip_history_frames(em);
    check(after < before, &format!("the clip ring forgets the frames stepped back over ({before} -> {after})"));
    check(printer_at_start(em), "the printer starts its protocol over after a rewind step");

    check(wasm_state_plain_size(em) > 0, "a state");
    let s = em.state_image.clone();
    for _ in 0..120 {
        loop_tick(em);
    }
    printer_mid_packet(em);
    check(wasm_load_state(em, Some(&s), 0) == 1, "a state loads");
    let h = clip_history_frames(em);
    check(h == 0, &format!("the clip ring starts over at a loaded state (got {h})"));
    check(printer_at_start(em), "the printer starts its protocol over after a state load");

    for _ in 0..300 {
        loop_tick(em);
    }
    let before = clip_history_frames(em);
    let n = wasm_rewind_scrub_generate(em, 16);
    check(n > 1 && wasm_rewind_commit(em, n - 1) == 1, "a commit to the oldest moment");
    let after = clip_history_frames(em);
    check(after < before, &format!("the clip ring forgets the frames after a commit ({before} -> {after})"));
}

fn ds_lid_after_rewind(dir: &Path) {
    println!("DS: a rewind step leaves the lid where the page has it");
    let roms = std::env::var("DINGBAT_NDS_ROMS")
        .unwrap_or_else(|_| format!("{}/.cache/dingbat-nds/roms", std::env::var("HOME").unwrap_or_default()));
    let src = Path::new(&roms).join("2d_text.nds");
    if !src.is_file() {
        println!("  skip (no {})", src.display());
        return;
    }
    let rom = dir.join("2d_text.nds");
    std::fs::copy(&src, &rom).unwrap();
    let rom = std::fs::read(&rom).unwrap();
    dsw::with_ds(|ds| {
        check(dsw::nds_load(ds, &rom, &[], &[], &[]) == 1, "a DS game boots");
        dsw::nds_rewind_enable(ds, 1, 0);
        for _ in 0..120 {
            dsw::nds_run_frame(ds);
        }
        dsw::nds_set_lid(ds, 1);
        check(dsw::nds_rewind_pop(ds) == 1, "a rewind step");
        let closed = ds.core.as_ref().is_some_and(|c| c.input.lid_closed);
        check(closed, "the lid stays closed");
        dsw::nds_unload(ds);
    });
}

fn main() {
    let dir = std::env::temp_dir().join(format!("dingbat_web_api_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_current_dir(&dir).unwrap();
    with_em(|em| {
        wasm_set_audio_silent(em, 1);
        gb_clock_after_online(em);
        gb_clock_catches_up(em);
        gba_clock_after_online(em);
        gb_going_back(em);
    });
    ds_lid_after_rewind(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let n = failures.get();
    if n > 0 {
        println!("{n} FAILED");
        std::process::exit(1);
    }
    println!("all passed");
}
