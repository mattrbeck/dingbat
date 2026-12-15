//! Halt and Stop called from the cartridge, in every BIOS mode
//! (tests/roms/swihalt.s): each call comes back to the instruction after it
//! with the System and SVC stacks where they were and the registers the
//! dispatcher saves intact.
//!
//! With Nintendo's image mapped and the HLE taking SWIs (hle_after_bios, or
//! use_hle with a BIOS file given) a Halt from ROM must not go into the HLE,
//! which would park in the image's code over its own three-word SVC frame
//! while the image's return pops four (docs/dev/playtest-bugs.md, "Metroid
//! Fusion hung at boot over Nintendo's BIOS"). Runs under the HLE BIOS
//! always; over a stand-in image made here (no Nintendo code in it) in all
//! three modes, which is enough to see where a cartridge Halt goes: to the
//! image's own SWI vector; and over Nintendo's image in all three when
//! DINGBAT_GBA_BIOS (or tests/roms/gba_bios.bin) is there -- it never is in
//! CI.
//! Run from the repo root.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::input::Input::*;
use dingbat_core::gba::*;
use std::path::Path;

const Rom: &str = "tests/roms/swihalt.gba";
const Results: u32 = 0x02000000;
const Done: u32 = 0x02000100;
const Calls: u32 = 8;
const UserSp: u32 = 0x03007F00;
const SvcSp: u32 = 0x03007FE0;

fn word(emu: &mut Gba, a: u32) -> u32 {
    let mut result = 0u32;
    for k in 0u32..=3 {
        result = result | ((emu.read_byte(a + k) as u32) << (8 * k));
    }
    result
}

fn fail(failures: &mut isize, msg: &str) {
    println!("  FAIL {}", msg);
    *failures += 1;
}

/// A 16 KB image of our own: an IRQ vector that calls the user handler as
/// the console's does, and an SWI vector whose Halt (2) and Stop (3) write
/// HALTCNT from BIOS code with a four-word SVC frame {spsr, r11, r12, lr}
/// (written from GBATEK's description of the calls, not taken from any BIOS).
fn standin_image(path: &Path) {
    let mut img = vec![0u8; 0x4000];
    fn put(img: &mut [u8], a: usize, w: u32) {
        for k in 0..=3 {
            img[a + k] = (w >> (8 * k)) as u8;
        }
    }
    put(&mut img, 0x08, 0xEA000000u32 | ((0x100 - 0x08 - 8) / 4) as u32); // b 0x100
    put(&mut img, 0x18, 0xEA000000u32 | ((0x200 - 0x18 - 8) / 4) as u32); // b 0x200
    // SWI: 0x100
    let swi = [
        0xE92D5800u32, // push {r11, r12, lr}
        0xE14FB000u32, // mrs  r11, spsr
        0xE92D0800u32, // push {r11}
        0xE55EC002u32, // ldrb r12, [lr, #-2] (the comment, ARM or Thumb)
        0xE3A0B301u32, // mov  r11, #0x04000000
        0xE35C0003u32, // cmp  r12, #3
        0x03A0C080u32, // moveq r12, #0x80 (Stop)
        0x13A0C000u32, // movne r12, #0    (Halt)
        0xE5CBC301u32, // strb r12, [r11, #0x301]
        0xE8BD0800u32, // pop  {r11}
        0xE169F00Bu32, // msr  spsr_fc, r11
        0xE8BD5800u32, // pop  {r11, r12, lr}
        0xE1B0F00Eu32, // movs pc, lr
    ];
    for (i, w) in swi.iter().enumerate() {
        put(&mut img, 0x100 + 4 * i, *w);
    }
    // IRQ: 0x200
    let irq = [
        0xE92D500Fu32, // push {r0-r3, r12, lr}
        0xE3A00301u32, // mov  r0, #0x04000000
        0xE28FE000u32, // add  lr, pc, #0
        0xE510F004u32, // ldr  pc, [r0, #-4]
        0xE8BD500Fu32, // pop  {r0-r3, r12, lr}
        0xE25EF004u32, // subs pc, lr, #4
    ];
    for (i, w) in irq.iter().enumerate() {
        put(&mut img, 0x200 + 4 * i, *w);
    }
    std::fs::write(path, &img).expect("write stand-in image");
}

fn run(failures: &mut isize, label: &str, bios: &str, use_hle: bool, hle_after_bios: bool) {
    let mut emu = new_gba(bios, Rom, false, use_hle, hle_after_bios).expect("new_gba");
    emu.post_init().expect("post_init");
    let mut held = 0;
    for _ in 1..=300 {
        emu.step_frame();
        // The Stops wait for the keypad interrupt: A while stopped, for a frame
        if held > 0 {
            held -= 1;
            if held == 0 {
                emu.handle_input(A, false);
            }
        } else if emu.cpu.stopped {
            emu.handle_input(A, true);
            held = 1;
        }
        if word(&mut emu, Done) == 0x600DD0E5u32 && held == 0 {
            break;
        }
    }
    let mut bad = 0isize;
    for k in 0u32..Calls {
        let r = Results + 16 * k;
        let what = format!(
            "{}{}",
            if k < 6 { "Halt" } else { "Stop" },
            if [0u32, 1, 2, 6].contains(&k) { " (ARM)" } else { " (Thumb)" }
        );
        let got = [word(&mut emu, r), word(&mut emu, r + 4), word(&mut emu, r + 8), word(&mut emu, r + 12)];
        let want = [0x600D0000u32 | k, UserSp, 0x11110000u32 | k, 0x10100000u32 | k];
        if got != want {
            bad += 1;
            fail(
                failures,
                &format!(
                    "{} call {} {}: marker {:08X} sp {:08X} r11 {:08X} r10 {:08X} (want {:08X} {:08X} {:08X} {:08X})",
                    label, k, what, got[0], got[1], got[2], got[3], want[0], want[1], want[2], want[3]
                ),
            );
        }
    }
    if word(&mut emu, Done) != 0x600DD0E5u32 {
        bad += 1;
        let msg = format!("{}: never finished (pc {:08X}, cpsr {:08X})", label, emu.cpu.r[15], emu.cpu.cpsr.0);
        fail(failures, &msg);
    }
    let svc = emu.cpu.reg_banks[mode_bank(CpuMode::SVC) as usize][5];
    if svc != SvcSp {
        bad += 1;
        fail(failures, &format!("{}: SVC sp {:08X} after the calls, want {:08X}", label, svc, SvcSp));
    }
    println!(
        "{}: {}/{} calls came back intact{}",
        label,
        Calls as isize - core::cmp::min(bad, Calls as isize),
        Calls,
        if bad == 0 { String::new() } else { format!(" ({} problems)", bad) }
    );
}

fn main() {
    let mut failures = 0isize;
    run(&mut failures, "HLE BIOS", "", true, false);
    let standin = std::env::temp_dir().join("dingbat_swihalt_image.bin");
    standin_image(&standin);
    let s = standin.to_string_lossy().into_owned();
    run(&mut failures, "stand-in image, HLE after it", &s, false, true);
    run(&mut failures, "stand-in image, HLE", &s, true, false);
    run(&mut failures, "stand-in image", &s, false, false);
    let _ = std::fs::remove_file(&standin);
    let bios = std::env::var("DINGBAT_GBA_BIOS").unwrap_or_else(|_| "tests/roms/gba_bios.bin".to_string());
    if Path::new(&bios).is_file() {
        run(&mut failures, "Nintendo's BIOS", &bios, false, false);
        run(&mut failures, "Nintendo's BIOS, HLE after it", &bios, false, true);
        run(&mut failures, "Nintendo's BIOS, HLE", &bios, true, false);
    } else {
        println!("Nintendo's BIOS: not here, skipped");
    }

    if failures == 0 {
        println!("ALL SWI HALT/STOP RETURNS INTACT");
    } else {
        println!("{} FAILURES", failures);
        std::process::exit(1);
    }
}
