//! The web front end's Rust half (dingbat-em, dingbat-em-nds) driven natively,
//! as web/index.js drives it: what one call leaves behind for the next.
#![allow(non_snake_case, non_upper_case_globals)]

use dingbat_em::dingbat_wasm::*;
use std::cell::Cell;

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

fn main() {
    let dir = std::env::temp_dir().join(format!("dingbat_web_api_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_current_dir(&dir).unwrap();
    with_em(|em| {
        wasm_set_audio_silent(em, 1);
        gb_clock_after_online(em);
    });
    let _ = std::fs::remove_dir_all(&dir);
    let n = failures.get();
    if n > 0 {
        println!("{n} FAILED");
        std::process::exit(1);
    }
    println!("all passed");
}
