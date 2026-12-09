//! Port of tools/gbfuzz/dingbat_gb_nav.nim: headless GB/GBC runner for
//! cross-emulator screenshot comparison (the C runners' CLI, plus states).
//!
//! Usage: dingbat_gb_nav <rom.gb> <bootromdir|none> <outprefix> <script> <shots> [--state]
//!
//! PORT: the -d:gbfuzz_trace instruction log (GBFUZZ_TRACE) is dropped.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use dingbat_tools::nimstd::*;

/// Shared four-shade DMG ramp (see the C runners).
const GREY4: [u8; 4] = [0xFF, 0xAD, 0x52, 0x00];

fn write_ppm(path: &str, buf: &[u16], dmg: bool) {
    let mut f: Vec<u8> = Vec::new();
    f.extend_from_slice(b"P6\n160 144\n255\n");
    for &pixel in buf {
        if dmg {
            // An unknown value falls through to the generic path so it shows
            // up as a difference rather than being silently quantised away.
            let mut shade: isize = -1;
            for (i, &c) in DMG_COLORS.iter().enumerate() {
                if c == pixel {
                    shade = i as isize;
                    break;
                }
            }
            if shade >= 0 {
                let v = GREY4[shade as usize];
                f.push(v);
                f.push(v);
                f.push(v);
                continue;
            }
        }
        bgr555_rgb(pixel, &mut f);
    }
    write_file(path, &f);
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
            shots.push(parse_int(tok));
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
    post_init(&mut emu);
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
            step_frame(&mut emu);
            n += 1;
        }
        println!("boot_frames {}", n);
        std::process::exit(0);
    }

    // PORT: dropped when defined(gbfuzz_trace)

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
        step_frame(&mut emu);
        if shots.contains(&f) {
            write_ppm(&format!("{}.f{:04}.ppm", prefix, f), &emu.ppu.framebuffer, dmg);
            if get_env("GBFUZZ_DUMP") != "" {
                write_dump(&format!("{}.f{:04}.mem", prefix, f), &emu);
            }
            if want_state {
                if !save_state(&mut emu, &format!("{}.f{:04}.state", prefix, f), false) {
                    eprintln!("save_state failed at frame {}", f);
                }
            }
        }
    }
}
