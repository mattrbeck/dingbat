//! Port of tools/gbprobe/dingbat_shot.nim: gbprobe's dingbat leg. One ROM,
//! one model, N frames from power-on (skip-boot), one P6 PPM out.
//!
//!   dingbat_shot <rom> <model> <frames> <out.ppm> [buttons]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use dingbat_tools::nimstd::*;

const GREY4: [u8; 4] = [0xFF, 0xAD, 0x52, 0x00];

fn revision_of(token: &str) -> (GbRevision, bool) {
    match token.to_ascii_lowercase().as_str() {
        "dmg0" => (grDmg0, false),
        "dmg" | "dmgabc" => (grDmgABC, false),
        "mgb" => (grMgb, false),
        "sgb" => (grSgb, false),
        "sgb2" => (grSgb2, false),
        "cgb0" => (grCgb0, true),
        "cgbab" | "cgba" | "cgbb" => (grCgbAB, true),
        "cgbc" | "cgb" => (grCgbC, true),
        "cgbd" => (grCgbD, true),
        "cgbe" => (grCgbE, true),
        "agb" => (grAgb, true),
        _ => {
            eprintln!("unknown model {}", token);
            std::process::exit(2);
        }
    }
}

fn press(emu: &mut Gb, keys: &str) {
    let j = &mut emu.joypad;
    j.up = keys.contains('u');
    j.down = keys.contains('d');
    j.left = keys.contains('l');
    j.right = keys.contains('r');
    j.a = keys.contains('a');
    j.b = keys.contains('b');
    j.start = keys.contains('s');
    j.jselect = keys.contains('e');
    joypad_update(emu);
}

fn write_ppm(path: &str, buf: &[u16], dmg: bool) {
    let mut f: Vec<u8> = Vec::new();
    f.extend_from_slice(b"P6\n160 144\n255\n");
    for &pixel in buf {
        if dmg {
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

fn main() {
    let args = command_line_params();
    if args.len() != 4 && args.len() != 5 {
        println!("usage: dingbat_shot <rom> <model> <frames> <out.ppm> [buttons]");
        std::process::exit(2);
    }
    let (rev, want_cgb) = revision_of(&args[1]);
    let frames = parse_int(&args[2]);

    // The model token decides which machine the probes run on.
    let mut emu = or_die(new_gb("", &args[0], true, false, want_cgb, !want_cgb));
    gb_set_revision(&mut emu, rev);
    post_init(&mut emu);

    if args.len() == 5 && args[4].len() > 0 {
        for step in args[4].split(',') {
            let parts: Vec<&str> = step.split(':').collect();
            press(&mut emu, if parts.len() > 1 { parts[1] } else { "" });
            for _ in 0..parse_int(parts[0]) {
                step_frame(&mut emu);
            }
        }
        press(&mut emu, "");
    }

    for _ in 0..frames {
        step_frame(&mut emu);
    }
    let dmg = !emu.cgb_enabled;
    write_ppm(&args[3], &emu.ppu.framebuffer, dmg);
}
