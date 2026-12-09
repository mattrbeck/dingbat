//! Port of tools/gbfuzz/dingbat_gb_fps.nim: frames per emulated second of
//! the GB/GBC core, counted against the 4194304 Hz panel dot clock.
//!
//! Usage: dingbat_gb_fps <rom> <bootromdir|none> <frames> [skip] [script] [window]
//!
//! Build (Nim's -d:gb_dot_counter): cargo build --profile testrel
//!   --target-dir target/dotcounter -p dingbat-tools --bin dingbat_gb_fps
//!   --features gb_dot_counter
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use dingbat_tools::nimstd::*;

fn main() {
    let args = command_line_params();
    if args.len() < 3 {
        println!("Usage: dingbat_gb_fps <rom> <bootromdir|none> <frames> [skip] [script] [window]");
        std::process::exit(2);
    }
    let rom_path = &args[0];
    let bootdir = &args[1];
    let want = parse_int(&args[2]);
    let skip = if args.len() > 3 { parse_int(&args[3]) } else { 0 };
    let script = if args.len() > 4 { parse_script(&args[4]) } else { Vec::new() };
    let window = if args.len() > 5 { parse_int(&args[5]) } else { 0 };
    let run_bios = get_env("GBFUZZ_SKIP_BIOS") == "" && bootdir != "none";
    let mut bootrom = String::new();
    if run_bios {
        let mut hdr = vec![0u8; 0x150];
        let data = read_file(rom_path);
        let n = data.len().min(hdr.len());
        hdr[..n].copy_from_slice(&data[..n]);
        bootrom = join_path(bootdir, if (hdr[0x143] & 0x80) != 0 { "cgb_boot.bin" } else { "dmg_boot.bin" });
    }

    let mut emu = or_die(new_gb(&bootrom, rom_path, true, run_bios, false, false));
    post_init(&mut emu);

    let mut frames: isize = 0;
    let mut counted: isize = 0;
    let (mut base, mut prev, mut wprev): (isize, isize, isize) = (0, 0, 0);
    let (mut n0, mut o0, mut e0): (u64, u64, u64) = (0, 0, 0);
    let mut mind = isize::MAX;
    let mut maxd: isize = 0;
    let mut wframes: isize = 0;
    let mut hist = [0isize; 128];
    while counted < want {
        for ev in &script {
            if ev.0 == frames {
                handle_input(&mut emu, ev.1, ev.2);
            }
        }
        step_frame(&mut emu);
        frames += 1;
        let now = gb_total_dots.get() as isize;
        if frames <= skip {
            base = now;
            prev = now;
            wprev = now;
            n0 = gb_frame_normal.get();
            o0 = gb_frame_lcd_off.get();
            e0 = gb_frame_lcd_on.get();
            continue;
        }
        counted += 1;
        let d = now - prev;
        prev = now;
        if d < mind {
            mind = d;
        }
        if d > maxd {
            maxd = d;
        }
        let mut b = d / 1000;
        if b > 127 {
            b = 127;
        }
        hist[b as usize] += 1;
        wframes += 1;
        if window > 0 && wframes == window {
            let ws = (now - wprev) as f64 / 4194304.0;
            println!("  win frame={} fps={}", frames, fmt_dec(wframes as f64 / ws, 4));
            wprev = now;
            wframes = 0;
        }
    }
    let dots = gb_total_dots.get() as isize - base;
    let secs = dots as f64 / 4194304.0;
    println!(
        "emu=dingbat rom={} frames={} dots={} secs={} fps={}",
        rom_path,
        counted,
        dots,
        fmt_dec(secs, 6),
        fmt_dec(counted as f64 / secs, 4)
    );
    println!("  per-frame dots: min={} max={} mean={}", mind, maxd, fmt_dec(dots as f64 / counted as f64, 1));
    println!(
        "  pushes: normal={} lcd_off={} lcd_on_catchup={}",
        gb_frame_normal.get() - n0,
        gb_frame_lcd_off.get() - o0,
        gb_frame_lcd_on.get() - e0
    );
    let mut s = "  hist(kdots):".to_string();
    for (i, &c) in hist.iter().enumerate() {
        if c > 0 {
            s.push_str(&format!(" {}:{}", i, c));
        }
    }
    println!("{}", s);
}
