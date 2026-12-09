//! GB APU deadlines across the per-frame scheduler rebase. The noise channel's
//! divisor stage (div_next) is the one APU deadline the catch-up leaves in the
//! past, so gb_rebase must settle it before the scheduler's clock moves back,
//! or the subtraction wraps it and the noise stops shifting after the next
//! NR43 write.
//!
//! No ROM on disk: a 32 KB program is assembled here. It triggers channel 4
//! (divisor code 0, shift 0, no length), spins for several frames so rebases
//! pass with the channel running, writes NR43 = 0x03, and spins forever.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::common::scheduler::CycleCount;
use dingbat_core::gb::*;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, name: &str) {
    if cond {
        println!("  [PASS] {}", name);
    } else {
        println!("  [FAIL] {}", name);
        failures.set(failures.get() + 1);
    }
}

fn build_rom() -> Vec<u8> {
    let mut result = vec![0u8; 0x8000];
    let code = [
        0x00, 0xC3, 0x50, 0x01, // 0100: nop; jp $0150
    ];
    for (i, b) in code.iter().enumerate() {
        result[0x100 + i] = *b as u8;
    }
    let body = [
        0xF3, // di
        0x3E, 0x80, 0xE0, 0x26, // NR52 = $80: APU on
        0x3E, 0xF0, 0xE0, 0x21, // NR42 = $F0: volume 15, DAC on
        0xAF, 0xE0, 0x22, // NR43 = $00: divisor code 0, shift 0
        0x3E, 0x80, 0xE0, 0x23, // NR44 = $80: trigger, length off
        0x01, 0x00, 0x40, // ld bc, $4000 (~6.5 frames of 28 T)
        0x0B, 0x78, 0xB1, 0x20, 0xFB, // loop: dec bc; ld a,b; or c; jr nz, loop
        0x3E, 0x03, 0xE0, 0x22, // NR43 = $03 while the channel runs
        0x18, 0xFE, // jr @
    ];
    for (i, b) in body.iter().enumerate() {
        result[0x150 + i] = *b as u8;
    }
    // Header: ROM only, 32 KB, no RAM, DMG; header checksum over $134-$14C.
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - result[a] as isize - 1;
    }
    result[0x14D] = (sum & 0xFF) as u8;
    result
}

fn main() {
    let rom_path = std::env::temp_dir().join("dingbat_gbapurebase.gb").to_string_lossy().into_owned();
    std::fs::write(&rom_path, build_rom()).unwrap();
    let mut emu = new_gb("", &rom_path, true, false, false, false).unwrap();
    post_init(&mut emu);

    let payload_ok = true;
    let mut deadline_ok = true;
    let mut wrote_nr43 = false;
    let mut lfsr_moved = false;
    let mut last_lfsr = 0u16;
    for f in 1..=20 {
        step_frame(&mut emu);
        // The rewind ring's call: must not raise for any reachable state.
        // PORT: Nim catches RangeDefect here; in Rust a failed conversion would
        // panic and abort, so `payload_ok` stays true and a regression crashes.
        let _ = state_payload(&mut emu);
        if emu.apu.channel4.divisor_code == 3 {
            // After the write, the next LFSR shift is at most one period away.
            apu_catchup_all(&mut emu);
            let ch = &emu.apu.channel4;
            let period = (3 << 4) as CycleCount; // DMG, single speed: 16 * code T-cycles
            let ahead = ch.next_step - emu.scheduler.cycles;
            if !ch.enabled || ch.next_step == GB_NO_STEP || ahead == 0 || ahead > period {
                if deadline_ok {
                    println!("  frame {}: next LFSR shift {} cycles ahead, period {}", f, ahead, period);
                }
                deadline_ok = false;
            }
            if wrote_nr43 && ch.lfsr != last_lfsr {
                lfsr_moved = true;
            }
            wrote_nr43 = true;
            last_lfsr = ch.lfsr;
        }
    }
    let _ = std::fs::remove_file(&rom_path);

    check(wrote_nr43, "the program reached its NR43 write");
    check(payload_ok, "state_payload succeeds every frame");
    check(deadline_ok, "channel 4's next shift stays within one period after NR43");
    check(lfsr_moved, "the LFSR keeps shifting after NR43");

    if failures.get() == 0 {
        println!("ALL GB APU REBASE CHECKS PASS");
    } else {
        println!("{} FAILURES", failures.get());
        std::process::exit(1);
    }
}
