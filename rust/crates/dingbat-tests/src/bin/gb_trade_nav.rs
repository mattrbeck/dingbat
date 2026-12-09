//! Drives two linked GB cores from the Cable Club counter INTO an actual
//! party-data trade, monitoring the serial-transfer stream for a stall (port
//! of tests/gb_trade_nav.nim; Nim builds it with -d:gbLinkTrace, which it does
//! not use).
//!   cargo build --profile testrel -p dingbat-tests --bin gb_trade_nav
//!   gb_trade_nav <rom1> <rom2> <frames> <shotdir> [--enter=N] [--up=N] [--a2=N]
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
fn make_gb(rom: &str) -> Box<Gb> {
    enable_deterministic_gb_rtc(1_700_000_000);
    let mut result = new_gb("", rom, true, false, false, false).expect("new_gb");
    post_init(&mut result);
    result
}

fn hold(link: &mut GbLink, inp: Input, on: bool) {
    for c in 0..=1 {
        handle_input(&mut link.cores[c], inp, on);
    }
}

const MOVE: isize = 18; // frames to hold a direction for one tile step

fn route(inp: &[Input], f: isize, base: isize) -> Input {
    let i = (f - base) / MOVE;
    if i < inp.len() as isize { inp[i as usize] } else { Input::SELECT } // SELECT = unused sentinel = no move
}

fn main() {
    let mut pos: Vec<String> = Vec::new();
    let mut enterF: isize = 760; // A-mash: intro+Continue+attendant -> into the room
    let mut upF: isize = 60; // then walk UP toward the trade table
    let mut a2F: isize = 40; // then A-mash again to initiate the trade at the table
    for a in std::env::args().skip(1) {
        if let Some(v) = a.strip_prefix("--enter=") {
            enterF = v.parse().unwrap();
        } else if let Some(v) = a.strip_prefix("--up=") {
            upF = v.parse().unwrap();
        } else if let Some(v) = a.strip_prefix("--a2=") {
            a2F = v.parse().unwrap();
        } else {
            pos.push(a);
        }
    }
    let rom1 = pos[0].clone();
    let rom2 = pos[1].clone();
    let frames: isize = pos[2].parse().unwrap();
    let shotdir = pos[3].clone();
    std::fs::create_dir_all(&shotdir).expect("createDir");
    let mut link = new_gb_link(vec![make_gb(&rom1), make_gb(&rom2)]);

    // Per-core D-pad route from the Trade Center spawn (4,7, facing up) to
    // the console, ending facing it (pokecrystal maps/TradeCenter.asm):
    //   master (internal clock) -> west seat (3,4): Left,Up,Up,Up, face Right
    //   guest  (external clock) -> east seat (6,4): Right,Right,Up,Up,Up, face Left
    let westRoute = [Input::LEFT, Input::UP, Input::UP, Input::UP, Input::RIGHT]; // core 1 (master)
    let eastRoute = [Input::RIGHT, Input::RIGHT, Input::UP, Input::UP, Input::UP, Input::LEFT]; // core 0 (guest)
    let navEnd = enterF + (westRoute.len().max(eastRoute.len()) as isize) * MOVE;

    let mut lastTransfers: isize = 0;
    let mut stall: isize = 0;
    let mut maxStallAfterTrade: isize = 0;
    let mut tradeStartFrame: isize = -1;
    for f in 0..frames {
        for c in 0..=1 {
            for &i in Input::ALL {
                handle_input(&mut link.cores[c], i, false);
            }
        }
        if f < enterF {
            // phase 1: enter room (A-mash; keeps the dialog prompts synced)
            hold(&mut link, Input::A, (f % 24) < 8);
        } else if f < navEnd {
            // phase 2: walk each core to its console, ending facing it
            let d0 = route(&eastRoute, f, enterF);
            let d1 = route(&westRoute, f, enterF);
            if d0 != Input::SELECT {
                handle_input(&mut link.cores[0], d0, true);
            }
            if d1 != Input::SELECT {
                handle_input(&mut link.cores[1], d1, true);
            }
        } else {
            // phase 3: press A at the console -> initiate the party-data trade
            hold(&mut link, Input::A, (f % 24) < 8);
        }
        step_frame_link(&mut link);
        if link.transfers != lastTransfers {
            if tradeStartFrame < 0 && link.transfers > 40 {
                tradeStartFrame = f;
            }
            lastTransfers = link.transfers;
            stall = 0;
        } else {
            stall += 1;
            if tradeStartFrame >= 0 {
                maxStallAfterTrade = maxStallAfterTrade.max(stall);
            }
        }
        if f % 150 == 0 || f == frames - 1 {
            for c in 0..=1usize {
                write_ppm(
                    &Path::new(&shotdir).join(format!("c{}_f{:0>5}.ppm", c, f)),
                    &link.cores[c].ppu.framebuffer,
                );
            }
            println!("frame {}: transfers={} stall={}", f, link.transfers, stall);
        }
    }
    println!(
        "DONE transfers={} tradeStart={} maxStallAfterTrade={}",
        link.transfers, tradeStartFrame, maxStallAfterTrade
    );
    for c in 0..=1usize {
        write_ppm(&Path::new(&shotdir).join(format!("c{}_final.ppm", c)), &link.cores[c].ppu.framebuffer);
    }
}
