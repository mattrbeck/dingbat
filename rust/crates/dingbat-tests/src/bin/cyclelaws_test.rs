//! The cycle laws measured on an AGB SP, held against the core without the
//! console: tests/roms/cyclelaws/ is tools/hwlink/lawrom.py's freeze of the
//! recorded tables (breakram-agb.json, r0-agb.json) -- one ROM per payload
//! that runs it once per recorded argument and leaves each answer in EWRAM --
//! and laws.json says how to read each word and what the console answered.
//!
//! The mGBA suite cannot stand in for this: its rows are sums, and two terms a
//! cycle out in opposite directions pass it (docs/dev/cycle-hunt-method.md).
//! These cells are the terms.
//!
//! Runs under the HLE BIOS always, and under Nintendo's as well when
//! DINGBAT_GBA_BIOS (or tests/roms/gba_bios.bin) is there -- it never is in CI.
//! Run from the repo root.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use dingbat_util::json::Json;
use std::path::Path;

const Dir: &str = "tests/roms/cyclelaws";
const Results: u32 = 0x02000000;
const Marker: u32 = 0x02000FFC; // payloadrun.s: every argument has run

fn word(emu: &mut Gba, a: u32) -> u32 {
    let mut result = 0u32;
    for k in 0u32..=3 {
        result = result | ((emu.read_byte(a + k) as u32) << (8 * k));
    }
    result
}

/// tools/hwlink/breakram.py `show`, by the kind lawrom.py wrote down
fn show(kind: &str, v: u32) -> String {
    if kind == "hex" {
        return format!("{:08X}", v);
    }
    if v == 0xFFFFFFFFu32 {
        return "WD".to_string();
    }
    match kind {
        "edge" => format!("{:03b} v{}", (v & 7) as isize, v >> 8),
        "stamp" => {
            let reads = v & 0xFFFF;
            format!("T={} ", v >> 16) + &(if reads >= 0x4000 { "-".to_string() } else { reads.to_string() })
        }
        _ => {
            if (v >> 8) >= 0x4000 {
                "-".to_string()
            } else {
                format!("{}@{}", v >> 8, v & 0xFF)
            }
        }
    }
}

fn run(failures: &mut isize, bios: &str) {
    let label = if bios.len() == 0 { "HLE" } else { "real BIOS" };
    let mut total = 0isize;
    let mut bad = 0isize;
    let laws = Json::read(&format!("{}/laws.json", Dir)).expect("laws.json");
    for law in laws.items() {
        let rom = format!("{}/{}", Dir, law.get("rom").get_str());
        let data = std::fs::read(&rom).expect("read rom");
        if sha1_smol::Sha1::from(&data).digest().to_string() != law.get("sha1").get_str().to_ascii_lowercase() {
            println!("  FAIL {} is not the ROM laws.json describes; run tools/hwlink/lawrom.py", rom);
            *failures += 1;
            continue;
        }
        let mut emu = new_gba(bios, &rom, false, bios.len() == 0, false).expect("new_gba");
        emu.post_init().expect("post_init");
        // No peeking until the run is over: a debugger's read moves the open-bus
        // latch like any other, and breakram's loop is reading that latch.
        for _ in 1..=law.get("frames").get_int() {
            emu.step_frame();
        }
        if word(&mut emu, Marker) != 0x600D0000u32 {
            println!("  FAIL {} {} never finished", label, rom);
            *failures += 1;
            continue;
        }
        // a racing cell (lawrom.py, r0table.RACES) is one word per phase: it holds
        // when every word the console answered is among the core's
        let mut races: Vec<(String, (Vec<String>, Vec<String>))> = Vec::new();
        let mut i = 0u32;
        for cell in law.get("cells").items() {
            let got = show(&cell.get("kind").get_str(), word(&mut emu, Results + 4 * i));
            i += 1;
            if cell.has_key("race") {
                let id = cell.get("race").get_str();
                if !races.iter().any(|(k, _)| *k == id) {
                    let mut console: Vec<String> = Vec::new();
                    for w in cell.get("console").items() {
                        console.push(w.get_str().to_string());
                    }
                    races.push((id.to_string(), (console, Vec::new())));
                }
                races.iter_mut().find(|(k, _)| *k == id).unwrap().1.1.push(got);
                continue;
            }
            let want = if bios.len() == 0 && cell.has_key("hle_want") {
                cell.get("hle_want").get_str()
            } else {
                cell.get("want").get_str()
            };
            total += 1;
            if got != want {
                bad += 1;
                println!("  FAIL {} {}: {}, console {}", label, cell.get("id").get_str(), got, want);
            }
        }
        for (id, (console, got)) in &races {
            total += 1;
            if console.iter().any(|it| !got.contains(it)) {
                bad += 1;
                let mut dedup: Vec<String> = Vec::new();
                for g in got {
                    if !dedup.contains(g) {
                        dedup.push(g.clone());
                    }
                }
                println!(
                    "  FAIL {} {}: {} over the phases, console {}",
                    label,
                    id,
                    dedup.join(" | "),
                    console.join(" | ")
                );
            }
        }
    }
    println!("{}: {}/{} cells are the console's", label, total - bad, total);
    *failures += bad;
}

fn main() {
    let mut failures = 0isize;
    run(&mut failures, "");
    let bios = std::env::var("DINGBAT_GBA_BIOS").unwrap_or_else(|_| "tests/roms/gba_bios.bin".to_string());
    if Path::new(&bios).is_file() {
        run(&mut failures, &bios);
    } else {
        println!("real BIOS: not here, skipped");
    }

    if failures == 0 {
        println!("ALL CYCLE LAWS HOLD");
    } else {
        println!("{} FAILURES", failures);
        std::process::exit(1);
    }
}
