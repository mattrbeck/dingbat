//! Frame pacing across an LCD enable (LCD_ON_FRAME_DOTS, ppu). An enable
//! restarts the PPU at line 0, so its first vblank is 144 lines (65664 dots)
//! on; the rule under test pushes a frame at the enable when that leaves every
//! interval nearer the 70224-dot period, which puts the threshold at 37392 and
//! keeps every interval within 32832 dots of a period.
//!
//! No ROM on disk: each program waits for vblank, switches the LCD off, idles
//! for a swept time (0 to about two frames, in steps of 1/64 frame) and
//! switches it on again; every step_frame is measured in dots.
//!
//! Build: cargo build --profile testrel --target-dir target/dotcounter
//!          -p dingbat-tests --bin gb_lcd_on_pacing_test --features gb_dot_counter
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::gb::*;

const FRAME: isize = 70224;
const FIRST_VBLANK: isize = 144 * 456;
const SLACK: isize = 64; // one instruction, and step_frame's run to the end of mode 3

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static checks: Cell<isize> = const { Cell::new(0) };
    static worst_long: Cell<isize> = const { Cell::new(0) };
    static worst_short: Cell<isize> = const { Cell::new(0) };
    static pushed: Cell<isize> = const { Cell::new(0) };
    static waited: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str) {
    checks.set(checks.get() + 1);
    if !cond {
        failures.set(failures.get() + 1);
        if failures.get() <= 40 {
            println!("  [FAIL] {}", msg);
        }
    }
}

/// `idle` turns of a 7-M-cycle (28-dot) loop with the LCD off.
fn program(idle: isize) -> Vec<isize> {
    vec![
        0xF3, // di
        0xF0,
        0x44,
        0xFE,
        0x90, // wait: ldh a,[LY]; cp 144
        0x20,
        0xFA, //   jr nz,wait
        0xAF,
        0xE0,
        0x40, // xor a; ldh [LCDC],a      LCD off in vblank
        0x01,
        idle & 0xFF,
        idle >> 8, // ld bc,idle
        0x0B,
        0x78,
        0xB1,
        0x20,
        0xFB, //   dec bc; ld a,b; or c; jr nz
        0x3E,
        0x91,
        0xE0,
        0x40, // ld a,$91; ldh [LCDC],a   LCD on
        0x18,
        0xFE, // jr -2
    ]
}

fn make_rom(code: &[isize], cgb: bool) -> String {
    let mut rom = vec![0u8; 0x8000];
    for v in [0x40, 0x48, 0x50, 0x58, 0x60] {
        rom[v] = 0xD9;
    }
    for (i, b) in [0x00u8, 0xC3, 0x50, 0x01].iter().enumerate() {
        rom[0x100 + i] = *b;
    }
    rom[0x143] = if cgb { 0x80 } else { 0x00 };
    for (i, b) in code.iter().enumerate() {
        rom[0x150 + i] = (b & 0xFF) as u8;
    }
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - rom[a] as isize - 1;
    }
    rom[0x14D] = (sum & 0xFF) as u8;
    let result = std::env::temp_dir().join("dingbat_lcdon_pacing.gb").to_string_lossy().into_owned();
    std::fs::write(&result, rom).unwrap();
    result
}

fn run(idle: isize, cgb: bool) {
    let path = make_rom(&program(idle), cgb);
    let mut emu = new_gb("", &path, true, false, false, false).unwrap();
    post_init(&mut emu);
    // Up to the frame that ends on the first vblank the program waits for (the
    // hand-off is mid-frame, which is not what is measured here).
    step_frame(&mut emu);
    // The program switches the LCD off within a few instructions of that
    // vblank, so the first frame from here that ends with the LCD on is the
    // one the enable fell in.
    let mut enabled = false;
    for f in 1..=6 {
        let before = gb_total_dots.get();
        step_frame(&mut emu);
        let gap = (gb_total_dots.get() - before) as isize;
        let dev = gap - FRAME;
        if dev > worst_long.get() {
            worst_long.set(dev);
        }
        if -dev > worst_short.get() {
            worst_short.set(-dev);
        }
        check(
            dev.abs() <= FIRST_VBLANK / 2 + SLACK,
            &format!(
                "idle {}{} frame {}: {} dots, {} from a frame period",
                idle,
                if cgb { " cgb" } else { " dmg" },
                f,
                gap,
                dev
            ),
        );
        if lcd_enabled(&emu.ppu) && !enabled {
            enabled = true;
            // It ended at the enable (line 0) if the core pushed, at the first
            // vblank if it waited.
            let at_enable = emu.ppu.ly == 0;
            if at_enable {
                pushed.set(pushed.get() + 1);
            } else {
                waited.set(waited.get() + 1);
            }
            // Dots since the last present when the enable landed.
            let d = if at_enable { gap } else { gap - FIRST_VBLANK };
            if LCD_ON_FRAME_DOTS != 0 && (d - LCD_ON_FRAME_DOTS).abs() > SLACK {
                check(
                    at_enable == (d > LCD_ON_FRAME_DOTS),
                    &format!(
                        "idle {}: enable {} dots after a present {}",
                        idle,
                        d,
                        if at_enable { "pushed" } else { "waited" }
                    ),
                );
            }
        }
    }
    check(enabled, &format!("idle {}: the LCD came back on", idle));
    // Nim `defer`: the ROM and its save go at the end of the proc.
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(change_file_ext(&path, "sav"));
}

fn main() {
    for cgb in [false, true] {
        let mut idle = 1;
        while idle < 2 * FRAME / 28 {
            run(idle, cgb);
            idle += FRAME / 28 / 64;
        }
    }

    check(
        pushed.get() > 0 && waited.get() > 0,
        &format!("the sweep reaches both answers ({} pushed, {} waited)", pushed.get(), waited.get()),
    );
    println!(
        "LCD_ON_FRAME_DOTS = {}: {} enables pushed a frame, {} waited; longest interval +{} dots, shortest -{} against a {}-dot frame",
        LCD_ON_FRAME_DOTS,
        pushed.get(),
        waited.get(),
        worst_long.get(),
        worst_short.get(),
        FRAME
    );
    if failures.get() == 0 {
        println!("ALL {} LCD-ON PACING CHECKS PASSED", checks.get());
    } else {
        println!("{} of {} LCD-ON PACING CHECKS FAILED", failures.get(), checks.get());
        std::process::exit(1);
    }
}
