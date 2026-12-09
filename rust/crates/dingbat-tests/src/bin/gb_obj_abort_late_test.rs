//! The late object abort (OBJ_ABORT_LATE, fifo_obj_abort_late) belongs to the
//! mode 3 that armed it: an LCDC.1 clear in H-Blank or V-Blank must not run
//! the refund's pipeline dots there (the shifter once wrote past the
//! framebuffer). No ROM on disk: the program puts ten objects on lines
//! 136..143 and toggles LCDC.1 in a loop whose period drifts against the line.
//! The test only asks that the core survives and draws nothing outside mode 3.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::gb::*;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static checks: Cell<isize> = const { Cell::new(0) };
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

fn program(pad: isize) -> Vec<isize> {
    let mut result: Vec<isize> = vec![
        0xF3, // di
        0xF0, 0x44, 0xFE, 0x90, // wait: ldh a,[LY]; cp 144
        0x20, 0xFA, //   jr nz,wait
        0xAF, 0xE0, 0x40, // xor a; ldh [LCDC],a      LCD off in V-blank
        0x21, 0x10, 0x80, // ld hl,$8010              tile 1: colour 3
        0x3E, 0xFF, 0x06, 0x10, // ld a,$FF; ld b,16
        0x22, 0x05, 0x20, 0xFC, //   ld [hl+],a; dec b; jr nz
        0x21, 0x00, 0xFE, // ld hl,$FE00              OAM: all off screen
        0xAF, 0x06, 0xA0, // xor a; ld b,160
        0x22, 0x05, 0x20, 0xFC, //   ld [hl+],a; dec b; jr nz
        0x21, 0x00, 0xFE, // ld hl,$FE00              ten objects, Y 152
        0x0E, 0x08, // ld c,8                   (lines 136..143),
        0x06, 0x0A, // ld b,10                  X 8, 24, ... 152
        0x3E, 0x98, 0x22, //   ld a,152; ld [hl+],a
        0x79, 0x22, //   ld a,c; ld [hl+],a
        0xC6, 0x10, 0x4F, //   add 16; ld c,a
        0x3E, 0x01, 0x22, //   ld a,1; ld [hl+],a
        0xAF, 0x22, //   xor a; ld [hl+],a
        0x05, 0x20, 0xF1, //   dec b; jr nz
        0x3E, 0xE4, 0xE0, 0x47, // ld a,$E4; ldh [BGP],a
        0xE0, 0x48, // ldh [OBP0],a
        0x3E, 0x83, 0xE0, 0x40, // ld a,$83; ldh [LCDC],a   LCD, OBJ and BG on
    ];
    // loop: OBJ off, OBJ on, `pad` nops: 13 + pad M-cycles a turn.
    result.extend_from_slice(&[0x3E, 0x81, 0xE0, 0x40, 0x3E, 0x83, 0xE0, 0x40]);
    for _ in 0..pad {
        result.push(0x00);
    }
    result.extend_from_slice(&[0x18, -(10 + pad) & 0xFF]);
    result
}

fn make_rom(code: &[isize]) -> Vec<u8> {
    let mut result = vec![0u8; 0x8000];
    for (i, b) in [0xC3, 0x50, 0x01].iter().enumerate() {
        result[0x100 + i] = *b as u8; // jp $0150
    }
    for (i, b) in code.iter().enumerate() {
        result[0x150 + i] = *b as u8;
    }
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - result[a] as isize - 1;
    }
    result[0x14D] = (sum & 0xFF) as u8;
    result
}

fn main() {
    let tmp_rom = std::env::temp_dir()
        .join(format!("dingbat_objabortlate_{}.gb", std::process::id()))
        .to_string_lossy()
        .into_owned();

    println!("Late object abort outside mode 3");
    for pad in 0..=2isize {
        std::fs::write(&tmp_rom, make_rom(&program(pad))).unwrap();
        let mut emu = new_gb("", &tmp_rom, true, false, false, true).unwrap();
        gb_set_revision(&mut emu, grDmgABC);
        post_init(&mut emu);
        emu.cartridge.sav_path = String::new();
        let mut frame = 0;
        // PORT: Nim catches IndexDefect here; a Rust index panic aborts the
        // process instead (the release profile aborts on panic), so `err` stays
        // empty and a regression shows as a crash with a non-zero exit.
        let err = String::new();
        let mut black = 0; // object pixels on line 143, over every frame
        while frame < 120 {
            step_frame(&mut emu);
            frame += 1;
            for x in 0..GB_WIDTH {
                if emu.ppu.framebuffer[(143 * GB_WIDTH + x) as usize] == DMG_COLORS[3] {
                    black += 1;
                }
            }
        }
        let loop_ = format!("loop of {} M-cycles", 13 + pad);
        check(err.len() == 0, &format!("{}: {} in frame {}", loop_, err, frame));
        // The objects were fetched on the line the window outlived.
        check(err.len() > 0 || black > 0, &format!("{}: no object pixels on line 143", loop_));
    }

    let _ = std::fs::remove_file(&tmp_rom);
    if failures.get() > 0 {
        println!("FAILED: {} of {} checks", failures.get(), checks.get());
        std::process::exit(1);
    }
    println!("all {} checks passed", checks.get());
}
