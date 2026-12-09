//! Reproduce a stuck GB link trade OFFLINE from two dumped save states (port
//! of tests/gb_trade_states.nim; Nim builds it with -d:gbLinkTrace, which it
//! does not use). Loads each state onto its ROM, wires them into a lockstep
//! GbLink and steps, monitoring the serial transfer stream.
//!   cargo build --profile testrel -p dingbat-tests --bin gb_trade_states
//!   gb_trade_states <rom0> <state0> <rom1> <state1> <frames> <shotdir>
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use std::io::Write;
use std::path::Path;

fn bgr_rgb(c: u16) -> [u8; 3] {
    let r = (c & 0x1F) as isize;
    let g = ((c >> 5) & 0x1F) as isize;
    let b = ((c >> 10) & 0x1F) as isize;
    [((r << 3) | (r >> 2)) as u8, ((g << 3) | (g >> 2)) as u8, ((b << 3) | (b >> 2)) as u8]
}
fn write_ppm(path: &Path, buf: &[u16]) {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).expect("open"));
    f.write_all(format!("P6\n{} {}\n255\n", GB_WIDTH, GB_HEIGHT).as_bytes()).unwrap();
    for &px in buf {
        let c = bgr_rgb(px);
        f.write_all(&c).unwrap();
    }
}

fn load(rom: &str, state: &str) -> Box<Gb> {
    enable_deterministic_gb_rtc(1_700_000_000); // freeze; state carries the value
    let mut result = new_gb("", rom, true, false, false, false).expect("new_gb");
    post_init(&mut result);
    let data = std::fs::read(state).expect("readFile");
    if !load_state_bytes(&mut result, &data) {
        // PORT: Nim raises ValueError (uncaught).
        eprintln!("Error: unhandled exception: failed to load state {} onto {} [ValueError]", state, rom);
        std::process::exit(1);
    }
    result
}

fn main() {
    let p: Vec<String> = std::env::args().skip(1).collect();
    if p.len() < 6 {
        println!("usage: gb_trade_states <rom0> <state0> <rom1> <state1> <frames> <shotdir>");
        std::process::exit(1);
    }
    let frames: isize = p[4].parse().unwrap();
    let shotdir = p[5].clone();
    std::fs::create_dir_all(&shotdir).expect("createDir");
    let mut link = new_gb_link(vec![load(&p[0], &p[1]), load(&p[2], &p[3])]);

    let mut lastTransfers: isize = -1;
    let mut stall: isize = 0;
    let mut maxStall: isize = 0;
    for f in 0..frames {
        // No input (the trade "Please Wait!" runs with the players idle).
        step_frame_link(&mut link);
        if link.transfers != lastTransfers {
            lastTransfers = link.transfers;
            stall = 0;
        } else {
            stall += 1;
            maxStall = maxStall.max(stall);
        }
        if f % 60 == 0 || f == frames - 1 {
            for c in 0..=1usize {
                write_ppm(
                    &Path::new(&shotdir).join(format!("c{}_f{:0>5}.ppm", c, f)),
                    &link.cores[c].ppu.framebuffer,
                );
            }
            println!("frame {}: transfers={} stall={}", f, link.transfers, stall);
        }
    }
    for c in 0..=1usize {
        write_ppm(&Path::new(&shotdir).join(format!("c{}_final.ppm", c)), &link.cores[c].ppu.framebuffer);
    }
    println!(
        "DONE transfers={} maxStall={}{}",
        link.transfers,
        maxStall,
        if maxStall > 300 { "  <-- STALLED (trade hang reproduced)" } else { "" }
    );
}
