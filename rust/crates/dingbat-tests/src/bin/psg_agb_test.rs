//! The shared PSG's AGB-only behaviour, as the GBA SP answered it, and the
//! GB core keeping the CGB's. Every expected value here was read off the
//! console (docs/dev/gbatek-upstream.md §1.14), so a change to
//! `common/psg_channels` that moves one is a regression on hardware, not a
//! refit: wave RAM banks (wavebank.s, wavedly.s), NR22 rewrites of a period-0
//! note (nrx2table.s; the CGB leaves 7, 9, 7 where the AGB leaves 6, 8, 6),
//! noise shift 14 freezing the LFSR (zombie.s v2).
//!
//! No ROM on disk: each core runs a spin loop assembled here, and the test
//! drives the PSG registers through the bus between frames.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::gb;
use dingbat_core::gb::Gb;
use dingbat_core::gba;
use dingbat_core::gba::Gba;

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

// ── GBA ──────────────────────────────────────────────────────────────────────

fn gba_rom() -> Vec<u8> {
    let mut result = vec![0u8; 0x200];
    for (i, b) in [0xFEu8, 0xFF, 0xFF, 0xEA].iter().enumerate() {
        result[i] = *b; // b .
    }
    result
}

// PORT: w / r / wave_word / master_reset close over the module's `agb` in Nim;
// here they take it.
fn w(agb: &mut Gba, a: u32, v: u8) {
    gba::write_byte(agb, 0x04000000u32 + a, v);
}
fn r(agb: &mut Gba, a: u32) -> u8 {
    gba::read_byte(agb, 0x04000000u32 + a)
}
fn wave_word(agb: &mut Gba, i: isize) -> u32 {
    let mut result: u32 = 0;
    for k in 0..=3 {
        result = result | ((r(agb, 0x90u32 + (4 * i + k) as u32) as u32) << (8 * k));
    }
    result
}
fn master_reset(agb: &mut Gba) {
    w(agb, 0x84, 0x00);
    w(agb, 0x84, 0x80);
    w(agb, 0x80, 0x77);
    w(agb, 0x81, 0xFF);
    w(agb, 0x82, 0x02);
}

fn agb_nr22(agb: &mut Gba, old: u8, new: u8) -> u8 {
    master_reset(agb);
    w(agb, 0x68, 0x80);
    w(agb, 0x69, old); // duty 2, NR22 = old
    w(agb, 0x6C, 0x7D);
    w(agb, 0x6D, 0x87); // f = 1917, trigger
    gba::step_frame(agb);
    w(agb, 0x69, new);
    agb.apu.channel2.current_volume
}

fn agb_lfsr_moves(agb: &mut Gba, nr43: u8) -> bool {
    master_reset(agb);
    w(agb, 0x79, 0xF0);
    w(agb, 0x7C, nr43);
    w(agb, 0x7D, 0x80);
    gba::step_frame(agb);
    let before = agb.apu.channel4.lfsr;
    for f in 1..=4 {
        gba::step_frame(agb);
    }
    agb.apu.channel4.lfsr != before
}

// ── GB, CGB mode: the same writes keep the CGB's table ─────────────────────

fn gb_rom() -> Vec<u8> {
    let mut result = vec![0u8; 0x8000];
    for (i, b) in [0x00u8, 0xC3, 0x50, 0x01].iter().enumerate() {
        result[0x100 + i] = *b; // jp $0150
    }
    for (i, b) in [0xF3u8, 0x18, 0xFE].iter().enumerate() {
        result[0x150 + i] = *b; // di; jr @
    }
    result[0x143] = 0x80; // CGB
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - result[a] as isize - 1;
    }
    result[0x14D] = (sum & 0xFF) as u8;
    result
}

fn gw(cgb: &mut Gb, a: isize, v: u8) {
    gb::write_byte(cgb, a, v);
}
fn gb_reset(cgb: &mut Gb) {
    gw(cgb, 0xFF26, 0x00);
    gw(cgb, 0xFF26, 0x80);
    gw(cgb, 0xFF24, 0x77);
    gw(cgb, 0xFF25, 0xFF);
}

fn gb_nr22(cgb: &mut Gb, old: u8, new: u8) -> u8 {
    gb_reset(cgb);
    gw(cgb, 0xFF16, 0x80);
    gw(cgb, 0xFF17, old);
    gw(cgb, 0xFF18, 0x7D);
    gw(cgb, 0xFF19, 0x87);
    gb::step_frame(cgb);
    gw(cgb, 0xFF17, new);
    cgb.apu.channel2.current_volume
}

fn main() {
    let gba_path = std::env::temp_dir().join("dingbat_psgagb.gba").to_string_lossy().into_owned();
    std::fs::write(&gba_path, gba_rom()).unwrap();
    let mut agb = gba::new_gba("", &gba_path, false, false, false).unwrap();
    gba::post_init(&mut agb).unwrap();
    let agb = &mut *agb;

    println!("wave RAM banks (wavebank.s)");
    master_reset(agb);
    w(agb, 0x70, 0x00); // bank 0 selected, DAC off
    for i in 0..=15u32 {
        w(agb, 0x90u32 + i, (0x10 + i) as u8);
    }
    w(agb, 0x70, 0x40); // bank 1 selected
    for i in 0..=15u32 {
        w(agb, 0x90u32 + i, (0x20 + i) as u8);
    }
    check(
        wave_word(agb, 0) == 0x23222120u32 && wave_word(agb, 3) == 0x2F2E2D2Cu32,
        "idle, bank 1 selected: B (SP words 4..7)",
    );
    w(agb, 0x70, 0x00);
    check(
        wave_word(agb, 0) == 0x13121110u32 && wave_word(agb, 3) == 0x1F1E1D1Cu32,
        "idle, bank 0 selected: A (SP words 0..3)",
    );
    w(agb, 0x70, 0x80); // DAC on, bank 0
    w(agb, 0x72, 0x00);
    w(agb, 0x73, 0x20); // volume 100%
    w(agb, 0x74, 0x00);
    w(agb, 0x75, 0x80); // f = 0, trigger, no length
    check((r(agb, 0x84) & 0x04) != 0, "channel 3 on");
    check(
        wave_word(agb, 0) == 0x13121110u32 && wave_word(agb, 3) == 0x1F1E1D1Cu32,
        "at the trigger: what was written, not the byte playing (SP words 8..11)",
    );
    gba::step_frame(agb);
    check(
        (r(agb, 0x84) & 0x04) != 0 && wave_word(agb, 0) == 0x13121110u32,
        "a frame into the note: still what was written (SP words 12..15)",
    );
    w(agb, 0x70, 0xC0);
    check(
        wave_word(agb, 0) == 0x23222120u32 && wave_word(agb, 3) == 0x2F2E2D2Cu32,
        "bank 1 selected while playing: B (SP words 16..19)",
    );

    println!("64-sample mode (wavedly.s)");
    master_reset(agb);
    w(agb, 0x70, 0xA0); // 64 samples, DAC on, bank 0
    w(agb, 0x72, 0x00);
    w(agb, 0x73, 0x20);
    w(agb, 0x74, 0xFF);
    w(agb, 0x75, 0x87); // f = 0x7FF, trigger
    for f in 1..=3 {
        gba::step_frame(agb);
        check(
            r(agb, 0x70) == 0xA0 && r(agb, 0x84) == 0x84,
            &format!("frame {}: NR30 reads 0xA0 as written, SOUNDCNT_X 0x84 (SP 0x84A0)", f),
        );
    }

    println!("NR22 rewrite of a period-0 note (nrx2table.s)");
    check(agb_nr22(agb, 0x80, 0x88) == 6, "AGB 0x88 over 0x80: 6 (CGB 7)");
    check(agb_nr22(agb, 0x60, 0x68) == 8, "AGB 0x68 over 0x60: 8 (CGB 9)");
    check(agb_nr22(agb, 0x68, 0x68) == 6, "AGB 0x68 over 0x68: 6 (CGB 7)");
    check(agb_nr22(agb, 0x68, 0x60) == 10, "AGB 0x60 over 0x68: 10, as the CGB");

    println!("noise shift 14 (zombie.s)");
    check(!agb_lfsr_moves(agb, 0xE0), "AGB shift 14: the LFSR holds");
    check(agb_lfsr_moves(agb, 0xD0), "AGB shift 13: the LFSR steps (control)");

    let gb_path = std::env::temp_dir().join("dingbat_psgagb.gbc").to_string_lossy().into_owned();
    std::fs::write(&gb_path, gb_rom()).unwrap();
    let mut cgb = gb::new_gb("", &gb_path, true, false, true, false).unwrap();
    gb::post_init(&mut cgb);
    let cgb = &mut *cgb;

    println!("GB core, CGB mode");
    check(gb_nr22(cgb, 0x80, 0x88) == 7, "CGB 0x88 over 0x80: 7");
    check(gb_nr22(cgb, 0x60, 0x68) == 9, "CGB 0x68 over 0x60: 9");
    check(gb_nr22(cgb, 0x68, 0x68) == 7, "CGB 0x68 over 0x68: 7");
    check(gb_nr22(cgb, 0x68, 0x60) == 10, "CGB 0x60 over 0x68: 10");

    println!();
    if failures.get() == 0 {
        println!("ALL PSG AGB TESTS PASSED");
    } else {
        println!("{} FAILURES", failures.get());
        std::process::exit(1);
    }
}
