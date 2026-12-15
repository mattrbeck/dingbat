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
//!
//! JSON and SHA-1 are hand-written (support/json_lite.rs and `sha1_hex`
//! below); no crate.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/json_lite.rs"]
mod json_lite;

use dingbat_core::gba::*;
use json_lite::*;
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

/// SHA-1, upper-case hex.
fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for t in 0..16 {
            w[t] = u32::from_be_bytes([chunk[4 * t], chunk[4 * t + 1], chunk[4 * t + 2], chunk[4 * t + 3]]);
        }
        for t in 16..80 {
            w[t] = (w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for t in 0..80 {
            let (f, k) = match t {
                0..=19 => ((b & c) | (!b & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let tmp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(w[t]);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{:08X}", x)).collect()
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
    let laws = parse_file(&format!("{}/laws.json", Dir)).expect("laws.json");
    for law in laws.items() {
        let rom = format!("{}/{}", Dir, law.get("rom").get_str());
        let data = std::fs::read(&rom).expect("read rom");
        if sha1_hex(&data) != law.get("sha1").get_str().to_ascii_uppercase() {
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
                        console.push(w.get_str());
                    }
                    races.push((id.clone(), (console, Vec::new())));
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
