//! GB/GBC link-trade reproduction harness (MANUAL regression tool; port of
//! tests/gb_trade_repro.nim). Drives two real GB/GBC ROMs through the
//! in-process lockstep GB link.
//!   --mode=stability   Two cores from power-on with an identical input
//!       script must stay bit-identical (checksummed every frame).
//!   --mode=trade   Two battery saves at the Cable Club plus a per-core nav
//!       script; reports whether the serial handshake ran.
//!   cargo build --profile testrel -p dingbat-tests --bin gb_trade_repro
//!   gb_trade_repro --mode=stability <rom> <frames> [--shots=DIR]
//!   gb_trade_repro --mode=trade <rom1> <rom2> <nav1.txt> <nav2.txt> <frames> [--shots=DIR]
//! Nav line: "<frame> <tok...>" sets that core's HELD buttons from <frame>
//! onward. Tokens: A B UP DOWN LEFT RIGHT START SELECT NONE(-).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use std::io::Write;
use std::path::Path;

// set[Input] -> bit mask, bit = ordinal.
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
            _ => {}
        }
    }
    result
}

fn loadScript(path: &str) -> Result<Vec<(isize, u32)>, String> {
    let mut result = Vec::new();
    if path.len() == 0 {
        return Ok(result);
    }
    if !Path::new(path).is_file() {
        return Err(format!("nav script not found: {}", path));
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    for line in text.lines() {
        let s = line.trim();
        if s.len() == 0 || s.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = s.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        result.push((parts[0].parse().unwrap(), parseButtons(&parts[1..])));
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

#[derive(Clone, Default)]
struct Driver {
    cmds: Vec<(isize, u32)>,
    held: u32,
    si: usize,
}

fn apply(link: &mut GbLink, d: &mut [Driver], f: isize) {
    for c in 0..link.cores.len() {
        while d[c].si < d[c].cmds.len() && d[c].cmds[d[c].si].0 <= f {
            let want = d[c].cmds[d[c].si].1;
            for &inp in Input::ALL {
                let bit = 1u32 << inp.ord();
                if (want & bit) != 0 && (d[c].held & bit) == 0 {
                    handle_input(&mut link.cores[c], inp, true);
                }
                if (want & bit) == 0 && (d[c].held & bit) != 0 {
                    handle_input(&mut link.cores[c], inp, false);
                }
            }
            d[c].held = want;
            d[c].si += 1;
        }
    }
}

fn make_gb(rom: &str) -> Box<Gb> {
    let mut result = new_gb("", rom, true, false, false, false).expect("new_gb");
    post_init(&mut result);
    result
}

fn fb_hash(fb: &[u16]) -> u32 {
    let mut result = 0x811C9DC5u32;
    for &v in fb {
        result = (result ^ ((v & 0xFF) as u32)) * 0x01000193u32;
        result = (result ^ ((v >> 8) as u32)) * 0x01000193u32;
    }
    result
}

/// Two identical cores, identical input, stepped under the lockstep
/// coordinator. They must stay bit-identical; fail on first divergence.
fn stability(rom: &str, frames: isize, shotdir: &str) -> i32 {
    let mut link = new_gb_link(vec![make_gb(rom), make_gb(rom)]);
    // Mash A identically on both cores so game logic runs past the title.
    let mut press = false;
    for f in 0..frames {
        if f % 20 == 0 {
            press = !press;
            for c in 0..2 {
                handle_input(&mut link.cores[c], Input::A, press);
            }
        }
        step_frame_link(&mut link);
        let h0 = fb_hash(&link.cores[0].ppu.framebuffer);
        let h1 = fb_hash(&link.cores[1].ppu.framebuffer);
        if h0 != h1 {
            println!("STABILITY FAIL: cores diverged at frame {} ({:08X} vs {:08X})", f, h0, h1);
            return 1;
        }
    }
    if shotdir.len() > 0 {
        std::fs::create_dir_all(shotdir).expect("createDir");
        write_ppm(&Path::new(shotdir).join("core0.ppm"), &link.cores[0].ppu.framebuffer);
    }
    println!(
        "STABILITY: PASS ({} frames, two Crystal cores bit-identical under the lockstep link, {} serial transfers)",
        frames, link.transfers
    );
    0
}

fn trade(rom1: &str, rom2: &str, nav1: &str, nav2: &str, frames: isize, shotdir: &str) -> i32 {
    let mut link = new_gb_link(vec![make_gb(rom1), make_gb(rom2)]);
    let mut drivers: [Driver; 2] = Default::default();
    // PORT: Nim raises IOError (uncaught) on a missing script.
    for (i, nav) in [nav1, nav2].iter().enumerate() {
        match loadScript(nav) {
            Ok(c) => drivers[i].cmds = c,
            Err(e) => {
                eprintln!("Error: unhandled exception: {} [IOError]", e);
                std::process::exit(1);
            }
        }
    }
    if shotdir.len() > 0 {
        std::fs::create_dir_all(shotdir).expect("createDir");
    }
    let mut max_transfers: isize = 0;
    let mut link_seen_frame: isize = -1;
    for f in 0..frames {
        apply(&mut link, &mut drivers, f);
        step_frame_link(&mut link);
        if link.transfers > max_transfers {
            max_transfers = link.transfers;
            if link_seen_frame < 0 {
                link_seen_frame = f;
            }
        }
        if shotdir.len() > 0 && f % 300 == 0 {
            for c in 0..2usize {
                write_ppm(
                    &Path::new(shotdir).join(format!("c{}_f{:0>6}.ppm", c, f)),
                    &link.cores[c].ppu.framebuffer,
                );
            }
        }
    }
    if shotdir.len() > 0 {
        for c in 0..2usize {
            write_ppm(&Path::new(shotdir).join(format!("c{}_final.ppm", c)), &link.cores[c].ppu.framebuffer);
        }
    }
    println!(
        "TRADE: {} serial transfers over the cable{}; flush saves and inspect screenshots to confirm the in-game trade.",
        max_transfers,
        if link_seen_frame >= 0 { format!(" (link first active at frame {})", link_seen_frame) } else { String::new() }
    );
    if max_transfers > 0 { 0 } else { 1 }
}

fn main() {
    let mut mode = "stability".to_string();
    let mut shotdir = String::new();
    let mut pos: Vec<String> = Vec::new();
    for arg in std::env::args().skip(1) {
        if let Some(v) = arg.strip_prefix("--mode=") {
            mode = v.to_string();
        } else if let Some(v) = arg.strip_prefix("--shots=") {
            shotdir = v.to_string();
        } else {
            pos.push(arg);
        }
    }
    match mode.as_str() {
        "stability" => {
            if pos.len() < 2 {
                println!("usage: gb_trade_repro --mode=stability <rom> <frames> [--shots=DIR]");
                std::process::exit(1);
            }
            std::process::exit(stability(&pos[0], pos[1].parse().unwrap(), &shotdir));
        }
        "trade" => {
            if pos.len() < 5 {
                println!("usage: gb_trade_repro --mode=trade <rom1> <rom2> <nav1> <nav2> <frames> [--shots=DIR]");
                std::process::exit(1);
            }
            std::process::exit(trade(&pos[0], &pos[1], &pos[2], &pos[3], pos[4].parse().unwrap(), &shotdir));
        }
        _ => {
            println!("unknown mode: {} (use stability or trade)", mode);
            std::process::exit(1);
        }
    }
}
