//! Port of tools/gbppu/hdmaresults.nim: dump mealybug `dma/hdma_timing-C`'s
//! own result buffer, sub-test by sub-test.
//!
//! Usage: hdmaresults <rom> [frames] [model]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use dingbat_tools::nimstd::*;

const Expected: [u8; 48] = [
    // SCX = 1
    0x83, 0x80, 0x80, 0x82, 0x00, 0xff, 0xff, 0xff,
    // SCX = 2 -- HDMA delayed by the longer mode 3
    0x83, 0x80, 0x80, 0x82, 0x00, 0x00, 0xff, 0xff,
    // HDMA duration measured with DIV
    0x01, 0x02, 0x01, 0x02, 0x03, 0x04, 0x03, 0x04,
    // SCX = 1, double speed
    0x83, 0x80, 0x80, 0x82, 0x00, 0xff, 0xff, 0xff,
    // SCX = 2, double speed
    0x83, 0x80, 0x80, 0x82, 0x00, 0x00, 0xff, 0xff,
    // duration with DIV, double speed
    0x03, 0x04, 0x03, 0x04, 0x07, 0x08, 0x07, 0x08,
];

const GroupNames: [&str; 6] = [
    "SCX=1            STAT x4 / HDMA5 x4",
    "SCX=2            STAT x4 / HDMA5 x4",
    "DIV duration     16B x4 / 32B x4",
    "SCX=1 2x speed   STAT x4 / HDMA5 x4",
    "SCX=2 2x speed   STAT x4 / HDMA5 x4",
    "DIV duration 2x  16B x4 / 32B x4",
];

fn main() {
    let args = command_line_params();
    if args.len() < 1 {
        println!("usage: hdmaresults <rom> [frames] [model]");
        std::process::exit(1);
    }
    let frames = if args.len() > 1 { parse_int(&args[1]) } else { 400 };
    let model = if args.len() > 2 { args[2].clone() } else { "cgbc".to_string() };

    let mut emu = or_die(new_gb("", &args[0], true, false, false, false));
    let (rev, _) = gb_revision_from_name(&model);
    gb_set_revision(&mut emu, rev);
    post_init(&mut emu);
    for _ in 0..frames {
        step_frame(&mut emu);
    }

    // Find the results page.
    let mut found: isize = -1;
    let mut bank: usize = 0;
    for b in 0..emu.memory.wram.len() {
        if emu.memory.wram[b].len() == 0 {
            continue;
        }
        let mut off: usize = 0;
        while off + 256 <= emu.memory.wram[b].len() {
            let cnt = emu.memory.wram[b][off + 254];
            let res = emu.memory.wram[b][off + 255];
            if cnt == 48u8 && (res == b'P' || res == b'F') {
                found = off as isize;
                bank = b;
            }
            off += 256;
        }
    }
    if found < 0 {
        println!("results buffer not located (ROM may not have finished; try more frames)");
        std::process::exit(2);
    }
    let found = found as usize;

    let verdict = emu.memory.wram[bank][found + 255] as char;
    println!("model={}  frames={}  bank={}  offset=0x{:04X}  verdict={}", model, frames, bank, found, verdict);
    let mut wrong = 0;
    for g in 0..6 {
        let mut line = String::new();
        let mut bad = 0;
        for i in 0..8 {
            let idx = g * 8 + i;
            let got = emu.memory.wram[bank][found + idx];
            let exp = Expected[idx];
            if got == exp {
                line.push_str(&format!("  {:02X}    ", got));
            } else {
                line.push_str(&format!("  {:02X}!={:02X}", got, exp));
                bad += 1;
                wrong += 1;
            }
            if i == 3 {
                line.push_str(" |");
            }
        }
        println!("  [{}] {}", g, GroupNames[g]);
        println!("      {}   ({} wrong)", line, bad);
    }
    println!("TOTAL WRONG: {} / 48", wrong);
}
