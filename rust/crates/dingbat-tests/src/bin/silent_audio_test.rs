//! APU.silent is unobservable: a core that skips mixing (muted, volume 0, a
//! run-ahead lookahead, link player 2) runs exactly as one that mixes.
//! Port of tests/silent_audio_test.nim; see there.
//!   ./silent_audio_test [filter]
//!
//! Two cores per case, one mixing throughout and one turning silent on and off
//! every few frames (GBA through set_audio_silent, which re-latches the sound
//! HLEs; the MP2K HLE is on in both). Their state payloads must match after
//! every frame. Cases: every ROM committed under tests/roms and the state
//! soak's seeded random programs (support/state_soak.rs).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/state_soak.rs"]
mod state_soak;
use state_soak::*;

use dingbat_core::gb;
use dingbat_core::gba;

const SilentFlip: [isize; 5] = [7, 13, 3, 29, 11]; // frames between silent toggles, cycled
const SilentRandomFrames: isize = 600; // per random program (the soak runs 1200)

fn twin_run<T: SoakCore, F: Fn() -> Box<T>>(
    label: &str,
    make: F,
    frames: isize,
    seed: u64,
    poke: Poke<T>,
    set_silent: fn(&mut T, bool),
) {
    let mut loud = make();
    let mut quiet = make();
    let mut next_flip = SilentFlip[0];
    let mut flips: isize = 0;
    let mut silent = false;
    let mut distinct_seen: Vec<u64> = Vec::new();
    // PORT: Nim catches CatchableError and Defect here; nothing in the loop
    // returns an error in Rust, and a panic aborts.
    for f in 0..frames {
        if f == next_flip {
            silent = !silent;
            set_silent(&mut quiet, silent);
            flips += 1;
            next_flip = f + SilentFlip[(flips % SilentFlip.len() as isize) as usize];
        }
        if let Some(poke) = poke {
            poke(&mut loud, seed, f);
            poke(&mut quiet, seed, f);
        }
        loud.step_frame();
        quiet.step_frame();
        let a = loud.state_payload();
        let b = quiet.state_payload();
        if a != b {
            fail(&format!(
                "{}: the {} core diverged from the mixing one at frame {}: {}",
                label,
                if silent { "silent" } else { "resumed" },
                f,
                diff_note(&a, &b)
            ));
            return;
        }
        if distinct_seen.len() < 64 && !distinct_seen.contains(&fnv(&a)) {
            distinct_seen.push(fnv(&a));
        }
    }
    if distinct_seen.len() < 8 {
        fail(&format!("{}: only {} distinct states in {} frames", label, distinct_seen.len(), frames));
        return;
    }
    println!("  [PASS] {}: {} frames, {} silent toggles", label, frames, flips);
}

/// Channel 1 triggered over and over with an upward sweep that overflows at
/// once: each trigger's stop lands a few cycles later (ch1_sweep_due),
/// after the duty has stepped at a high frequency. The stop freezes the
/// phase wherever the channel was last observed, so a silent core must
/// observe it as a mixing one does (gb/apu.nim get_sample).
fn gb_sweep_stop_program(seed: u64) -> Vec<u8> {
    let mut r = Rng { s: seed };
    let mut rom = vec![0u8; 0x8000];
    let mut pc: isize = 0;
    macro_rules! emit {
        ($($b:expr),* $(,)?) => {{
            let bs: &[isize] = &[$(($b) as isize),*];
            for &b in bs {
                rom[pc as usize] = (b & 0xFF) as u8;
                pc += 1;
            }
        }};
    }
    pc = 0x100;
    emit!(0x00, 0xC3, 0x50, 0x01); // nop; jp $0150
    pc = 0x150;
    emit!(0xF3, 0x31, 0xFE, 0xFF); // di; ld sp, $FFFE
    for (lo, v) in [(0x26, 0x80), (0x25, 0xFF), (0x24, 0x77)] {
        emit!(0x3E, v, 0xE0, lo); // NR52 on, routed, loud
    }
    let loop_start = pc;
    while pc < 0x7F00 {
        emit!(0x3E, ((1 + r.below(7)) << 4) | (1 + r.below(3)), 0xE0, 0x10); // NR10: up, shift 1-3
        emit!(0x3E, r.below(4) << 6, 0xE0, 0x11); // NR11: duty
        emit!(0x3E, 0xF0, 0xE0, 0x12); // NR12: DAC on
        emit!(0x3E, 0xC0 + r.below(0x40), 0xE0, 0x13); // NR13: period <= 64 ticks
        emit!(0x3E, 0x87, 0xE0, 0x14); // NR14: trigger, frequency 0x7xx
        let n = 1 + r.below(60);
        emit!(0x01, n, 0x00, 0x0B, 0x78, 0xB1, 0x20, 0xFB); // ld bc,n; delay loop
    }
    emit!(0xC3, loop_start & 0xFF, loop_start >> 8);
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - (rom[a] as isize) - 1;
    }
    rom[0x14D] = (sum & 0xFF) as u8;
    rom
}

/// Channel 1 triggered over and over at frequencies >= 0x400 with a shift-0
/// sweep: the AGB's f + f check stops it a few cycles after the trigger
/// (ch1_settle), and the silent core must observe that as a mixing one does
/// (gba/apu.nim get_sample).
fn gba_shift0_stop_program(seed: u64) -> Vec<u8> {
    let mut r = Rng { s: seed };
    let mut code: Vec<u32> = Vec::new();
    // strh r5, [r4, #off]
    fn strh(code: &mut Vec<u32>, off: u32, v: u32) {
        load_short(code, 5, v);
        code.push(0xE1C450B0u32 | ((off >> 4) << 8) | (off & 0xF));
    }
    load_short(&mut code, 4, 0x04000000u32);
    strh(&mut code, 0x84, 0x80); // SOUNDCNT_X: master on
    strh(&mut code, 0x80, 0xFF77); // SOUNDCNT_L: all routed, loud
    strh(&mut code, 0x82, 0x0002); // SOUNDCNT_H: PSG 100%
    let loop_start = code.len();
    while code.len() * 4 < 0x20000 {
        if r.chance(3) {
            // a master off/on now and then
            strh(&mut code, 0x84, 0x00);
            strh(&mut code, 0x84, 0x80);
        }
        strh(&mut code, 0x60, ((1 + r.below(7)) as u32) << 4); // SOUND1CNT_L: shift 0
        strh(&mut code, 0x62, 0xF000u32 | ((r.below(4) as u32) << 6)); // envelope 15, duty
        strh(&mut code, 0x64, 0x8000u32 | ((0x400 + r.below(0x400)) as u32)); // trigger, f >= 0x400
        load_short(&mut code, 8, (1 + r.below(200)) as u32);
        code.push(0xE2588001u32); // subs r8, r8, #1
        code.push(0x1AFFFFFDu32); // bne (back one)
    }
    let back = (loop_start as i32) - (code.len() as i32) - 2;
    code.push(0xEA000000u32 | ((back as u32) & 0xFFFFFF));
    let mut result = vec![0u8; code.len() * 4];
    for (i, &w) in code.iter().enumerate() {
        for b in 0..=3 {
            result[i * 4 + b] = ((w >> (8 * b)) & 0xFF) as u8;
        }
    }
    result
}

fn gba_silent(e: &mut gba::Gba, on: bool) {
    gba::set_audio_silent(e, on)
}
fn gb_silent(e: &mut gb::Gb, on: bool) {
    e.apu.silent = on
}

fn gba_hle_maker(path: &str) -> impl Fn() -> Box<gba::Gba> {
    let path = path.to_string();
    move || {
        let mut result = gba::new_gba("", &path, false, true, false).expect("new_gba");
        result.mp2k_hle = true;
        gba::post_init(&mut result).expect("post_init");
        result
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 {
        set_only(&args[1]);
    }
    let tmp = std::env::temp_dir().join(format!("dingbat_silent_audio_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let t_start = epoch_time();

    for (i, (path, rel)) in committed_roms().iter().enumerate() {
        let label = format!("rom {}", rel);
        if !wanted(&label) {
            continue;
        }
        let copy = tmp.join(format!("{}_{}", i, file_name(path))); // .sav lands in tmp
        std::fs::copy(path, &copy).unwrap();
        let copy = copy.to_string_lossy().into_owned();
        if ext_lower(path) == ".gba" {
            twin_run(&label, gba_hle_maker(&copy), RomFrames, 0, None, gba_silent);
        } else {
            twin_run(&label, gb_maker(&copy), RomFrames, 0, None, gb_silent);
        }
    }

    for seed in [0x5701u64, 0x5702] {
        for cgb in [false, true] {
            let label = format!("gb sweep stops {} {:#x}", if cgb { "cgb" } else { "dmg" }, seed);
            if !wanted(&label) {
                continue;
            }
            let path = tmp.join(format!("sweep_{:x}_{}.gb", seed, cgb as isize));
            let mut rom = gb_sweep_stop_program(seed);
            rom[0x143] = if cgb { 0x80 } else { 0x00 };
            std::fs::write(&path, rom).unwrap();
            let path = path.to_string_lossy().into_owned();
            twin_run(&label, gb_maker(&path), RomFrames, seed, None, gb_silent);
        }
    }

    for seed in [0x5A01u64, 0x5A02] {
        let label = format!("gba shift-0 stops {:#x}", seed);
        if !wanted(&label) {
            continue;
        }
        let path = tmp.join(format!("shift0_{:x}.gba", seed));
        std::fs::write(&path, gba_shift0_stop_program(seed)).unwrap();
        let path = path.to_string_lossy().into_owned();
        twin_run(&label, gba_hle_maker(&path), RomFrames, seed, None, gba_silent);
    }

    for seed in [0x6B01u64, 0x6B02, 0x6B03] {
        for cgb in [false, true] {
            let label = format!("random gb {} {:#x}", if cgb { "cgb" } else { "dmg" }, seed);
            if !wanted(&label) {
                continue;
            }
            let path = tmp.join(format!("random_{:x}_{}.gb", seed, cgb as isize));
            std::fs::write(&path, gb_program(seed, cgb)).unwrap();
            let path = path.to_string_lossy().into_owned();
            twin_run(&label, gb_maker(&path), SilentRandomFrames, seed, Some(gb_harness_poke), gb_silent);
        }
    }

    for seed in [0xA901u64, 0xA902, 0xA903] {
        let label = format!("random gba {:#x}", seed);
        if !wanted(&label) {
            continue;
        }
        let path = tmp.join(format!("random_{:x}.gba", seed));
        std::fs::write(&path, gba_program(seed)).unwrap();
        let path = path.to_string_lossy().into_owned();
        twin_run(&label, gba_hle_maker(&path), SilentRandomFrames, seed, Some(gba_harness_poke), gba_silent);
    }

    let _ = std::fs::remove_dir_all(&tmp);

    println!("silent audio: {:.1}s", epoch_time() - t_start);
    if failures() == 0 {
        println!("ALL SILENT AUDIO CHECKS PASS");
    } else {
        println!("{} FAILURE(S)", failures());
        std::process::exit(1);
    }
}
