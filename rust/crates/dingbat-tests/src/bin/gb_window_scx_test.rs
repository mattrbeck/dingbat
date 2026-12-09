//! Where a window that starts left of the screen sits, across WX x SCX & 7
//! (WIN_FINE_PAD, WIN_WX0_PHASE; docs/dev/gb-failure-triage.md I6). Pan Docs,
//! "Window": the window's top-left pixel is at WX - 7, and only WX = 0 is
//! shifted left by SCX & 7.
//!
//! No ROM on disk: one program, assembled here from bytes, draws a window of
//! two black tiles at map row 0 with WX and SCX patched in, on a DMG and on a
//! CGB in CGB mode. DINGBAT_WINSCX_ROMS=<dir> also writes each ROM there.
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

fn program(wx: isize, scx: isize) -> Vec<isize> {
    let mut result: Vec<isize> = vec![
        0xF3, // di
        0xF0, 0x44, 0xFE, 0x90, // wait: ldh a,[LY]; cp 144
        0x20, 0xFA, //   jr nz,wait
        0xAF, 0xE0, 0x40, // xor a; ldh [LCDC],a      LCD off in V-blank
        0x21, 0x00, 0x90, // ld hl,$9000              tile 0: colour 0
        0x06, 0x10, // ld b,16
        0x22, 0x05, 0x20, 0xFC, //   ld [hl+],a; dec b; jr nz
        0x3E, 0xFF, 0x06, 0x10, // ld a,$FF; ld b,16        tile 1: colour 3
        0x22, 0x05, 0x20, 0xFC, //   ld [hl+],a; dec b; jr nz
        0x21, 0x00, 0x9C, // ld hl,$9C00              window map: tile 0
        0x01, 0x00, 0x04, // ld bc,$0400
        0xAF, 0x22, 0x0B, 0x78, 0xB1, //   xor a; ld [hl+],a; dec bc; ld a,b; or c
        0x20, 0xF9, //   jr nz
        0x3E, 0x01, // ld a,1                   map row 0, columns 0-1:
        0xEA, 0x00, 0x9C, //   ld [$9C00],a           tile 1
        0xEA, 0x01, 0x9C, //   ld [$9C01],a
        0x3E, 0x80, 0xE0, 0x68, // ld a,$80; ldh [BCPS],a   CGB BG palette 0:
    ];
    for _ in 0..3 {
        //   colours 0..2 white
        result.extend_from_slice(&[0x3E, 0xFF, 0xE0, 0x69, 0x3E, 0x7F, 0xE0, 0x69]);
    }
    result.extend_from_slice(&[
        0xAF, 0xE0, 0x69, 0xE0, 0x69, // colour 3 black (a DMG ignores all this)
        0x3E, 0xE4, 0xE0, 0x47, // ld a,$E4; ldh [BGP],a
        0xAF, 0xE0, 0x4A, 0xE0, 0x42, // WY = 0, SCY = 0
        0x3E, wx, 0xE0, 0x4B, // WX
        0x3E, scx, 0xE0, 0x43, // SCX
        0x3E, 0xE1, 0xE0, 0x40, // LCDC = on, window map $9C00, window on, BG on
        0x18, 0xFE, // jr $
    ]);
    result
}

fn make_rom(code: &[isize], cgb: bool) -> Vec<u8> {
    let mut result = vec![0u8; 0x8000];
    for (i, b) in [0xC3, 0x50, 0x01].iter().enumerate() {
        result[0x100 + i] = *b as u8; // jp $0150
    }
    for (i, b) in code.iter().enumerate() {
        result[0x150 + i] = *b as u8;
    }
    if cgb {
        result[0x143] = 0x80;
    }
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - result[a] as isize - 1;
    }
    result[0x14D] = (sum & 0xFF) as u8;
    result
}

/// (first black x, black count) for lines 0..7, then the count on the
/// lines below them (all white).
fn black_run(dump_dir: &str, tmp_rom: &str, wx: isize, scx: isize, cgb: bool) -> Vec<(isize, isize)> {
    let mut result: Vec<(isize, isize)> = Vec::new();
    let rom = make_rom(&program(wx, scx), cgb);
    std::fs::write(tmp_rom, &rom).unwrap();
    if dump_dir.len() > 0 {
        let name = format!(
            "{}_wx{}_scx{}{}",
            if cgb { "cgb" } else { "dmg" },
            wx,
            scx,
            if cgb { ".gbc" } else { ".gb" }
        );
        std::fs::write(std::path::Path::new(dump_dir).join(name), &rom).unwrap();
    }
    let mut emu = new_gb("", tmp_rom, true, false, cgb, !cgb).unwrap();
    gb_set_revision(&mut emu, if cgb { grCgbE } else { grDmgABC });
    post_init(&mut emu);
    emu.cartridge.sav_path = String::new();
    for _ in 0..4 {
        step_frame(&mut emu);
    }
    let black = if cgb { 0x0000u16 } else { DMG_COLORS[3] };
    let mut below = 0;
    for y in 0..GB_HEIGHT {
        let mut first: isize = -1;
        let mut n: isize = 0;
        for x in 0..GB_WIDTH {
            if emu.ppu.framebuffer[(y * GB_WIDTH + x) as usize] == black {
                if first < 0 {
                    first = x;
                }
                n += 1;
            }
        }
        if y < 8 {
            result.push((first, n));
        } else {
            below += n;
        }
    }
    result.push((-1, below));
    result
}

/// Two black tiles from window x 0: screen x WX - 7 - shift, where the
/// shift is SCX & 7 at WX = 0 only.
fn expect(wx: isize, s: isize) -> (isize, isize) {
    let left = wx - 7 - (if wx == 0 { s } else { 0 });
    (core::cmp::max(0, left), left + 16 - core::cmp::max(0, left))
}

fn main() {
    let dump_dir = std::env::var("DINGBAT_WINSCX_ROMS").unwrap_or_default();
    let tmp_rom = std::env::temp_dir()
        .join(format!("dingbat_winscx_{}.gb", std::process::id()))
        .to_string_lossy()
        .into_owned();

    println!("Window position, WX x SCX & 7");
    for cgb in [false, true] {
        for wx in 0..=8isize {
            for s in 0..=7isize {
                // WX = 0 with SCX & 7 in 1..6 (1..7 on a CGB) is a hardware question:
                // DocBoy and SameBoy drop one more pixel there (docs/dev/gb-failure-triage.md
                // I6, I8); Pan Docs and dingbat do not. Not asserted.
                if wx == 0 && s > 0 && (s < 7 || cgb) {
                    continue;
                }
                let got = black_run(&dump_dir, &tmp_rom, wx, s, cgb);
                let want = expect(wx, s);
                let dev = if cgb { "CGB" } else { "DMG" };
                for y in 0..8 {
                    check(
                        got[y] == want,
                        &format!(
                            "{} WX={} SCX={} line {}: black from x {} for {}, want from {} for {}",
                            dev, wx, s, y, got[y].0, got[y].1, want.0, want.1
                        ),
                    );
                }
                check(
                    got[8].1 == 0,
                    &format!("{} WX={} SCX={}: {} black pixels below line 8", dev, wx, s, got[8].1),
                );
            }
        }
    }

    let _ = std::fs::remove_file(&tmp_rom);
    if failures.get() > 0 {
        println!("FAILED: {} of {} checks", failures.get(), checks.get());
        std::process::exit(1);
    }
    println!("all {} checks passed", checks.get());
}
