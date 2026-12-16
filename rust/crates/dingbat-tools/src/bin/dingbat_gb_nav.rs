//! Headless GB/GBC runner for cross-emulator screenshot comparison (the C
//! runners' CLI, plus states).
//!
//! Usage: dingbat_gb_nav <rom.gb> <bootromdir|none> <outprefix> <script> <shots> [--state]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use dingbat_tools::cli::*;
use dingbat_util::image;

fn write_ppm(path: &str, buf: &[u16], dmg: bool) {
    write_file(path, &image::ppm(160, 144, buf, if dmg { dmg_grey_rgb } else { image::bgr555_rgb }));
}

/// Companion to the SameBoy runner's GBFUZZ_DUMP: the PPU-visible memory
/// behind a shot, in the same layout.
fn write_dump(path: &str, emu: &Gb) {
    let mut f: Vec<u8> = Vec::new();
    f.extend_from_slice(&emu.ppu.sprite_table);
    for bank in 0..=1 {
        f.extend_from_slice(&emu.ppu.vram[bank]);
    }
    f.extend_from_slice(&emu.ppu.pram);
    f.extend_from_slice(&emu.ppu.obj_pram);
    for bank in 0..=7 {
        f.extend_from_slice(&emu.memory.wram[bank]);
    }
    f.extend_from_slice(&emu.memory.hram);
    write_file(path, &f);
}

fn main() {
    let args = command_line_params();
    if args.len() < 5 {
        println!("Usage: dingbat_gb_nav <rom> <bootromdir|none> <outprefix> <script> <shots> [--state]");
        std::process::exit(2);
    }
    let rom_path = &args[0];
    let bootdir = &args[1];
    let prefix = &args[2];
    let script = parse_script(&args[3]);
    let mut shots: Vec<isize> = Vec::new();
    for tok in args[4].split(',') {
        if tok.len() > 0 {
            shots.push(int_arg(tok));
        }
    }
    let flags = &args[5..];
    let want_state = flags.iter().any(|x| x == "--state");
    let run_bios = get_env("GBFUZZ_SKIP_BIOS") == "" && bootdir != "none";
    let mut bootrom = String::new();
    if run_bios {
        // 0x143 bit 7 picks the model, exactly as the other two runners do.
        let mut hdr = vec![0u8; 0x150];
        let data = read_file(rom_path);
        let n = data.len().min(hdr.len());
        hdr[..n].copy_from_slice(&data[..n]);
        bootrom = join_path(bootdir, if (hdr[0x143] & 0x80) != 0 { "cgb_boot.bin" } else { "dmg_boot.bin" });
    }

    let mut emu = or_die(new_gb(&bootrom, rom_path, true, run_bios, false, false));
    emu.post_init();
    let dmg = !emu.cgb_enabled;

    let chsel = get_env("GBFUZZ_CHANNELS");
    if chsel.len() == 4 {
        for i in 0..=3 {
            emu.apu.channel_mask[i] = chsel.as_bytes()[i] != b'0';
        }
    }

    if get_env("GBFUZZ_BOOT_FRAMES") != "" {
        let mut n = 0;
        while n < 1000 && emu.memory.bootrom.len() > 0 {
            emu.step_frame();
            n += 1;
        }
        println!("boot_frames {}", n);
        std::process::exit(0);
    }

    let mut max_frame: isize = 0;
    for &s in &shots {
        max_frame = max_frame.max(s);
    }

    for f in 0..=max_frame {
        for ev in &script {
            if ev.0 == f {
                emu.handle_input(ev.1, ev.2);
            }
        }
        emu.step_frame();
        if shots.contains(&f) {
            write_ppm(&format!("{}.f{:04}.ppm", prefix, f), &emu.ppu.framebuffer, dmg);
            if get_env("GBFUZZ_DUMP") != "" {
                write_dump(&format!("{}.f{:04}.mem", prefix, f), &emu);
            }
            if want_state {
                if !emu.save_state(&format!("{}.f{:04}.state", prefix, f), false) {
                    eprintln!("save_state failed at frame {}", f);
                }
            }
        }
    }
}
