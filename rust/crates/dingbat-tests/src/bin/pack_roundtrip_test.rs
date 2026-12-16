//! The packers the apps use, round-tripped byte for byte on a real game:
//! every REWIND_INTERVAL frames the state payload goes through zippy at
//! BEST_SPEED (packed states, the web and iOS snapshots) and miniz_oxide's
//! inflate, and the XOR delta from the one before through the rewind ring's
//! codec (`encode_delta` / `decode_delta`).
//!
//! Usage: pack_roundtrip_test <rom> [frames] [warmup]
#![forbid(unsafe_code)]

use dingbat_core::common::rewind::{REWIND_INTERVAL, decode_delta, encode_delta};
use dingbat_core::common::test_output::TestOutput;
use dingbat_core::common::zippy;
use dingbat_util::num::int_arg;

fn fail(msg: &str) -> ! {
    println!("FAIL {}", msg);
    std::process::exit(1)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        println!("usage: pack_roundtrip_test <rom> [frames] [warmup]");
        std::process::exit(1);
    }
    let rom = &args[0];
    let frames = if args.len() > 1 { int_arg(&args[1]) } else { 1200 };
    let warmup = if args.len() > 2 { int_arg(&args[2]) } else { 120 };
    let lower = rom.to_ascii_lowercase();
    let mut step: Box<dyn FnMut() -> Vec<u8>> = if lower.ends_with(".gb") || lower.ends_with(".gbc") {
        let mut g = dingbat_core::gb::new_gb("", rom, true, false, false, false).unwrap();
        g.test_output = Some(Box::new(TestOutput::default()));
        g.post_init();
        Box::new(move || {
            g.step_frame();
            g.state_payload()
        })
    } else {
        let mut g = dingbat_core::gba::new_gba("", rom, false, true, false).unwrap();
        g.test_output = Some(Box::new(TestOutput::default()));
        g.post_init().unwrap();
        Box::new(move || {
            g.step_frame();
            g.state_payload()
        })
    };
    for _ in 0..warmup {
        step();
    }
    let mut prev: Vec<u8> = Vec::new();
    let (mut payloads, mut deltas) = (0, 0);
    for i in 0..frames {
        let cur = step();
        if (i + 1) % REWIND_INTERVAL != 0 {
            continue;
        }
        let z = zippy::compress(&cur, zippy::BEST_SPEED, zippy::dfZlib).expect("zippy");
        match miniz_oxide::inflate::decompress_to_vec_zlib(&z) {
            Ok(back) if back == cur => payloads += 1,
            Ok(_) => fail(&format!("zippy at frame {}: inflates to other bytes", warmup + i + 1)),
            Err(e) => fail(&format!("zippy at frame {}: {:?}", warmup + i + 1, e.status)),
        }
        if !prev.is_empty() {
            match decode_delta(&cur, &encode_delta(&prev, &cur)) {
                Ok(back) if back == prev => deltas += 1,
                Ok(_) => fail(&format!("rewind delta at frame {}: decodes to other bytes", warmup + i + 1)),
                Err(e) => fail(&format!("rewind delta at frame {}: {}", warmup + i + 1, e)),
            }
        }
        prev = cur;
    }
    println!("PASS {} payloads, {} deltas", payloads, deltas);
}
