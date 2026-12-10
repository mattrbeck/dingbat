//! Integration test: an enabled cheat is written into live emulator memory
//! by the per-frame apply_cheats hook on both cores (port of
//! tests/cheats_integration_test.nim). Run from the repo root (ROM paths are
//! relative, as in Nim).
//!   cargo build --profile testrel -p dingbat-tests --bin cheats_integration_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::cheats::*;
use dingbat_core::{gb, gba};

macro_rules! check {
    ($failures:ident, $label:expr, $cond:expr) => {
        if $cond {
            println!("  ok  {}", $label);
        } else {
            println!("  FAIL {}", $label);
            $failures += 1;
        }
    };
}

fn main() {
    let mut failures = 0;

    println!("== GB GameShark writes WRAM via apply_cheats ==");
    {
        let mut gb = gb::new_gb("", "tests/roms/gblinktest.gb", true, false, false, false).expect("new_gb");
        gb::post_init(&mut gb);
        // 014200C0 -> write 0x42 to 0xC000 (WRAM, byte-swapped address).
        let mut c =
            Cheat { name: "poke".to_string(), codes: "014200C0".to_string(), enabled: true, ..Cheat::default() };
        reparse(gb.cheats.as_deref().unwrap(), &mut c);
        check!(failures, "parsed", c.error.len() == 0 && c.ops.len() == 1);
        gb.cheats.as_deref_mut().unwrap().cheats.push(c);
        gb::apply_cheats(&mut gb);
        check!(failures, "0xC000 == 0x42", gb::read_byte(&mut gb, 0xC000) == 0x42u8);
        // Disable -> value no longer forced (write it away, re-apply, stays away).
        gb.cheats.as_deref_mut().unwrap().cheats[0].enabled = false;
        gb::write_byte(&mut gb, 0xC000, 0x00u8);
        gb::apply_cheats(&mut gb);
        check!(failures, "disabled cheat does nothing", gb::read_byte(&mut gb, 0xC000) == 0x00u8);
    }

    println!("== GBA raw code writes EWRAM via apply_cheats ==");
    {
        let mut gba = gba::new_gba("", "tests/roms/attachtest.gba", false, false, false).expect("new_gba");
        gba::post_init(&mut gba).expect("post_init");
        // raw PARv3 32-bit assign of 0x000000AB to 0x02002000 (EWRAM).
        let mut c = Cheat {
            name: "poke".to_string(),
            codes: "04202000 000000AB".to_string(),
            format: cfGbaRaw,
            enabled: true,
            ..Cheat::default()
        };
        reparse(gba.cheats.as_deref().unwrap(), &mut c);
        check!(failures, "parsed", c.error.len() == 0 && c.ops.len() == 1);
        check!(failures, "is a 32-bit write", c.ops[0].action == caWrite32);
        gba.cheats.as_deref_mut().unwrap().cheats.push(c);
        gba::apply_cheats(&mut gba);
        check!(failures, "0x02002000 == 0xAB", gba::read_word_internal(&mut gba, 0x02002000u32) == 0xABu32);
    }

    println!();
    if failures == 0 {
        println!("ALL CHEAT INTEGRATION TESTS PASSED");
    } else {
        println!("{} FAILURES", failures);
        std::process::exit(1);
    }
}
