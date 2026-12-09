//! Port of tools/romfuzz/dingbat_nav.nim: headless GBA runner for
//! cross-emulator screenshot comparison (the C runners' CLI, plus states).
//!
//! Usage: dingbat_nav <rom.gba> <bios.bin|hle> <outprefix> <script> <shots> [--state]
//!
//! PORT: the -d:psgdim wave-RAM exerciser is dropped.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use dingbat_tools::nimstd::*;

fn write_ppm(path: &str, buf: &[u16]) {
    let mut f: Vec<u8> = Vec::new();
    f.extend_from_slice(b"P6\n240 160\n255\n");
    for &pixel in buf {
        bgr555_rgb(pixel, &mut f);
    }
    write_file(path, &f);
}

fn main() {
    dingbat_tools::nimstd::install_local_zone_offset();
    let args = command_line_params();
    if args.len() < 5 {
        println!("Usage: dingbat_nav <rom> <bios|hle> <outprefix> <script> <shots> [--state]");
        std::process::exit(2);
    }
    let rom_path = &args[0];
    let bios = &args[1];
    let prefix = &args[2];
    let script = parse_script(&args[3]);
    let mut shots: Vec<isize> = Vec::new();
    for tok in args[4].split(',') {
        if tok.len() > 0 {
            shots.push(parse_int(tok));
        }
    }
    let want_state = args.len() > 5 && args[5] == "--state";

    let use_hle = bios == "hle";
    // ROMFUZZ_RUN_BIOS plays the full boot (needs a real BIOS).
    let run_bios = get_env("ROMFUZZ_RUN_BIOS") != "" && !use_hle;
    let mut emu = or_die(new_gba(if use_hle { "" } else { bios }, rom_path, run_bios, use_hle, false));
    emu.test_output = Some(Box::new(new_test_output()));
    or_die(post_init(&mut emu));
    // Holds the idle-loop fast-forward out of an A/B.
    if get_env("DINGBAT_NO_WAITLOOP") == "1" {
        emu.cpu.attempt_waitloop_detection = false;
    }
    // RTC carts read the host wall clock: freeze it for reproducible states.
    let rtc_epoch = get_env("ROMFUZZ_RTC_EPOCH");
    if rtc_epoch.len() > 0 {
        enable_deterministic_rtc(&mut emu, parse_int(&rtc_epoch) as i64);
    }

    let mut max_frame: isize = 0;
    for &s in &shots {
        max_frame = max_frame.max(s);
    }

    for f in 0..=max_frame {
        for ev in &script {
            if ev.0 == f {
                handle_input(&mut emu, ev.1, ev.2);
            }
        }
        // PORT: dropped when defined(psgdim)
        step_frame(&mut emu);
        if shots.contains(&f) {
            write_ppm(&format!("{}.f{:04}.ppm", prefix, f), &emu.ppu.framebuffer);
            if want_state {
                if !save_state(&mut emu, &format!("{}.f{:04}.state", prefix, f), false) {
                    eprintln!("save_state failed at frame {}", f);
                }
            }
        }
    }
}
