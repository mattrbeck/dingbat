//! Port of tools/gbapu/ssdump.nim: dump a SameSuite APU ROM's result buffer
//! (`$C000`, `$CFFE` the ROM's verdict) on a chosen revision.
//!
//!     ssdump <rom.gb> [frames] [model] [count]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use dingbat_tools::nimstd::*;

fn main() {
    let args = command_line_params();
    if args.len() < 1 {
        println!("usage: ssdump <rom> [frames] [model] [count]");
        std::process::exit(1);
    }
    let frames = if args.len() > 1 { parse_int(&args[1]) } else { 400 };
    let model = if args.len() > 2 { args[2].clone() } else { "cgbE".to_string() };
    let count = if args.len() > 3 { parse_int(&args[3]) } else { 16 };
    let mut emu = or_die(new_gb("", &args[0], true, false, false, false));
    let (rev, ok) = gb_revision_from_name(&model);
    if !ok {
        println!("unknown model: {}", model);
        std::process::exit(1);
    }
    gb_set_revision(&mut emu, rev);
    post_init(&mut emu);
    for _ in 0..frames {
        step_frame(&mut emu);
    }
    let mut line = String::new();
    for i in 0..count {
        line.push_str(&to_hex(emu.memory.wram[0][i as usize] as u64, 2).to_ascii_lowercase());
    }
    println!("{}", line);
}
