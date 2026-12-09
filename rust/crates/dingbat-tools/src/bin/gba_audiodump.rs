//! Port of tools/nbadiff/gba_audiodump.nim: headless GBA audio dump (real
//! BIOS, N frames unthrottled; DINGBAT_GBA_AUDIO_DUMP captures the mix).
//!
//! Usage: DINGBAT_GBA_AUDIO_DUMP=out.s16 gba_audiodump <bios> <rom> <frames> [zoh|mp2k]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use dingbat_tools::nimstd::*;

fn main() {
    dingbat_tools::nimstd::install_local_zone_offset();
    let args = command_line_params();
    if args.len() < 3 {
        println!("Usage: gba_audiodump <bios> <rom> <frames> [zoh]");
        std::process::exit(1);
    }
    let mut emu = or_die(new_gba(&args[0], &args[1], true, false, false));
    emu.test_output = Some(Box::new(new_test_output()));
    or_die(post_init(&mut emu));
    if args.len() > 3 {
        match args[3].as_str() {
            "zoh" => emu.apu.dma_channels.fifo_interp = false,
            "mp2k" => emu.mp2k_hle = true,
            _ => {
                println!("unknown mode: {}", args[3]);
                std::process::exit(1);
            }
        }
        println!("mode: {}", args[3]);
    }
    for f in 0..parse_int(&args[2]) {
        step_frame(&mut emu);
    }
    println!("ran {} frames", args[2]);
}
