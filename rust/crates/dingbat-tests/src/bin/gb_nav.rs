//! GB scripted navigation driver (MANUAL tool, not part of CI; port of
//! tests/gb_nav.nim). Drives one GB/GBC core with a per-frame held-button
//! script and dumps screenshots; used to build the Cable Club saves for
//! gb_trade_repro.
//!
//! Nav line: "<frame> <core> <tok...>" sets HELD buttons from <frame> onward.
//! <core> is ignored. Tokens: A B UP DOWN LEFT RIGHT START SELECT NONE(-).
//!   cargo build --profile testrel -p dingbat-tests --bin gb_nav
//!   gb_nav <rom> <script.txt> <frames> <shotdir> [--shots=N]
//! The cart's battery save (.sav next to the ROM) is loaded at boot and
//! flushed on exit; run against a COPY of the ROM.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use std::io::Write;
use std::path::Path;

// set[Input] -> bit mask, bit = ordinal.
#[derive(Clone)]
struct Cmd {
    frame: isize,
    held: u32,
}

fn parseButtons(toks: &[&str]) -> u32 {
    let mut result = 0u32;
    for t in toks {
        match t.to_ascii_uppercase().as_str() {
            "A" => result |= 1 << Input::A.ord(),
            "B" => result |= 1 << Input::B.ord(),
            "UP" => result |= 1 << Input::UP.ord(),
            "DOWN" => result |= 1 << Input::DOWN.ord(),
            "LEFT" => result |= 1 << Input::LEFT.ord(),
            "RIGHT" => result |= 1 << Input::RIGHT.ord(),
            "START" => result |= 1 << Input::START.ord(),
            "SELECT" => result |= 1 << Input::SELECT.ord(),
            "NONE" | "-" => {}
            _ => {}
        }
    }
    result
}

fn loadScript(path: &str) -> Result<Vec<Cmd>, String> {
    if !Path::new(path).is_file() {
        return Err(format!("nav script not found: {}", path));
    }
    let mut result = Vec::new();
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    for line in text.lines() {
        let s = line.trim();
        if s.len() == 0 || s.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = s.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        result.push(Cmd { frame: parts[0].parse().unwrap(), held: parseButtons(&parts[2..]) });
    }
    Ok(result)
}

fn bgr555_to_rgb(c: u16) -> [u8; 3] {
    let r5 = (c & 0x1F) as isize;
    let g5 = ((c >> 5) & 0x1F) as isize;
    let b5 = ((c >> 10) & 0x1F) as isize;
    [((r5 << 3) | (r5 >> 2)) as u8, ((g5 << 3) | (g5 >> 2)) as u8, ((b5 << 3) | (b5 >> 2)) as u8]
}

fn write_ppm(path: &Path, buf: &[u16]) {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).expect("open"));
    f.write_all(format!("P6\n{} {}\n255\n", GB_WIDTH, GB_HEIGHT).as_bytes()).unwrap();
    for &pixel in buf {
        let rgb = bgr555_to_rgb(pixel);
        f.write_all(&rgb).unwrap();
    }
}

fn main() {
    let (mut rom, mut script, mut shotdir) = (String::new(), String::new(), String::new());
    let mut frames: isize = 0;
    let mut shot_every: isize = 0;
    let mut positional = 0;
    for arg in std::env::args().skip(1) {
        if let Some(v) = arg.strip_prefix("--shots=") {
            shot_every = v.parse().unwrap();
        } else {
            match positional {
                0 => rom = arg,
                1 => script = arg,
                2 => frames = arg.parse().unwrap(),
                3 => shotdir = arg,
                _ => {}
            }
            positional += 1;
        }
    }
    if shotdir.len() == 0 {
        println!("usage: gb_nav <rom> <script.txt> <frames> <shotdir> [--shots=N]");
        std::process::exit(1);
    }
    std::fs::create_dir_all(&shotdir).expect("createDir");

    // PORT: Nim raises IOError (uncaught) on a missing script.
    let cmds = match loadScript(&script) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: unhandled exception: {} [IOError]", e);
            std::process::exit(1);
        }
    };
    let mut emu = new_gb("", &rom, true, false, false, false).expect("new_gb");
    post_init(&mut emu);

    let mut held = 0u32;
    let mut si = 0;
    for f in 0..frames {
        while si < cmds.len() && cmds[si].frame <= f {
            for &inp in Input::ALL {
                let bit = 1u32 << inp.ord();
                if (cmds[si].held & bit) != 0 && (held & bit) == 0 {
                    handle_input(&mut emu, inp, true);
                }
                if (cmds[si].held & bit) == 0 && (held & bit) != 0 {
                    handle_input(&mut emu, inp, false);
                }
            }
            held = cmds[si].held;
            si += 1;
        }
        step_frame(&mut emu);
        if shot_every > 0 && f % shot_every == 0 {
            write_ppm(&Path::new(&shotdir).join(format!("f{:0>6}.ppm", f)), &emu.ppu.framebuffer);
        }
    }
    write_ppm(&Path::new(&shotdir).join("final.ppm"), &emu.ppu.framebuffer);
    mbc_save(&mut emu.cartridge);
    println!("ran {} frames; final screenshot + save flushed", frames);
}
