//! GB online-rollback verification (MANUAL, needs real ROMs + Cable-Club
//! saves; port of tests/gb_rollback_test.nim). Two independent rollback
//! sessions (peer A drives core 0, peer B drives core 1) exchange only
//! per-frame inputs over a fixed latency and must converge to the same state.
//!   cargo build --profile testrel -p dingbat-tests --bin gb_rollback_test
//!   gb_rollback_test <rom1> <rom2> <frames> [--delay=N] [--delay2=N] [--shots=DIR]
//! Each ROM loads its sibling <rom>.sav (pre-positioned at the Cable Club).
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
    // Fixed RTC epoch so both peers + the ground truth load identical MBC3
    // clock state (real netplay passes a shared epoch from the host's hello).
    enable_deterministic_gb_rtc(1_700_000_000);
    let mut result = new_gb("", rom, true, false, false, false).expect("new_gb");
    post_init(&mut result);
    result
}

fn make_link(rom1: &str, rom2: &str) -> GbLink {
    new_gb_link(vec![make_gb(rom1), make_gb(rom2)])
}

// Per-frame held buttons for each player: A-mash, phase-shifted between
// players so the handshake isn't perfectly symmetric.
fn input_mask(player: isize, f: isize) -> u16 {
    let ph = if player == 1 { f + 11 } else { f };
    if (ph % 24) < 8 { 1u16 << (Input::A as u16) } else { 0u16 }
}

fn apply_mask(link: &mut GbLink, f: isize) {
    for p in 0..=1 {
        let m = input_mask(p, f);
        for i in 0..10 {
            handle_input(&mut link.cores[p as usize], Input::from_ord(i).unwrap(), ((m >> i) & 1) != 0);
        }
    }
}

fn main() {
    let mut pos: Vec<String> = Vec::new();
    let mut delay: isize = 3;
    let mut delay2: isize = 5;
    let mut shotdir = String::new();
    for a in std::env::args().skip(1) {
        if let Some(v) = a.strip_prefix("--delay2=") {
            delay2 = v.parse().unwrap();
        } else if let Some(v) = a.strip_prefix("--delay=") {
            delay = v.parse().unwrap();
        } else if let Some(v) = a.strip_prefix("--shots=") {
            shotdir = v.to_string();
        } else {
            pos.push(a);
        }
    }
    if pos.len() < 3 {
        println!("usage: gb_rollback_test <rom1> <rom2> <frames> [--delay=N] [--shots=DIR]");
        std::process::exit(1);
    }
    let rom1 = pos[0].clone();
    let rom2 = pos[1].clone();
    let frames: isize = pos[2].parse().unwrap();

    // Ground truth: one link, both inputs applied every frame.
    let mut truth = make_link(&rom1, &rom2);
    for f in 0..frames {
        apply_mask(&mut truth, f);
        step_frame_link(&mut truth);
    }
    let want = state_checksum(&mut truth);

    // Two peers, each with its OWN 2-core link. A drives player 0, B drives 1.
    const MAXAHEAD: isize = 12;
    let mut a = new_gb_rollback_session(make_link(&rom1, &rom2), 0, MAXAHEAD, 120);
    let mut b = new_gb_rollback_session(make_link(&rom1, &rom2), 1, MAXAHEAD, 120);
    let mut q_ab: Vec<(isize, isize, u16)> = Vec::new(); // (deliver_at, frame, bits)
    let mut q_ba: Vec<(isize, isize, u16)> = Vec::new();
    let mut step = 0;
    let cap = frames * 20;
    while (a.head < frames || b.head < frames || a.confirmed < frames - 1 || b.confirmed < frames - 1) && step < cap {
        step += 1;
        let mut keepAB: Vec<(isize, isize, u16)> = Vec::new();
        for m in &q_ab {
            if m.0 <= step {
                feed_remote(&mut b, m.1, m.2).expect("feed_remote");
            } else {
                keepAB.push(*m);
            }
        }
        q_ab = keepAB;
        let mut keepBA: Vec<(isize, isize, u16)> = Vec::new();
        for m in &q_ba {
            if m.0 <= step {
                feed_remote(&mut a, m.1, m.2).expect("feed_remote");
            } else {
                keepBA.push(*m);
            }
        }
        q_ba = keepBA;
        if a.head < frames && {
            let m = input_mask(0, a.head);
            tick_session(&mut a, m).expect("tick")
        } == grbAdvanced
        {
            q_ab.push((step + delay, a.head - 1, input_mask(0, a.head - 1)));
        }
        if b.head < frames && {
            let m = input_mask(1, b.head);
            tick_session(&mut b, m).expect("tick")
        } == grbAdvanced
        {
            q_ba.push((step + delay2, b.head - 1, input_mask(1, b.head - 1)));
        }
    }

    if shotdir.len() > 0 {
        std::fs::create_dir_all(&shotdir).expect("createDir");
        write_ppm(&Path::new(&shotdir).join("peerA_core0.ppm"), &a.link.cores[0].ppu.framebuffer);
        write_ppm(&Path::new(&shotdir).join("peerB_core1.ppm"), &b.link.cores[1].ppu.framebuffer);
    }

    let mut ok = true;
    let mut check = |cond: bool, msg: &str| {
        if !cond {
            println!("GBROLLBACK FAIL: {}", msg);
            ok = false;
        }
    };
    check(a.head == frames && b.head == frames, "peers did not both reach the end");
    check(a.confirmed == frames - 1 && b.confirmed == frames - 1, "peers did not fully confirm");
    check(a.rollbacks > 0 && b.rollbacks > 0, "no rollbacks — test would be vacuous");
    // The netplay correctness bar: both peers, rolling back independently at
    // their own latency, must converge to byte-identical state.
    let ca = checksum(&mut a);
    let cb = checksum(&mut b);
    check(ca == cb, "the two peers disagree (DESYNC — trade would corrupt)");
    // Informational: parity with a straight (non-rollback) run.
    let truthParity = ca == want && cb == want;
    println!(
        "  peers agree (A==B): {} | straight-run parity: {} | A rollbacks={} B rollbacks={}",
        ca == cb,
        truthParity,
        a.rollbacks,
        b.rollbacks
    );
    if ok {
        println!(
            "GBROLLBACK: PASS ({} frames, delay {}/{}; peers bit-identical after independent rollback{})",
            frames,
            delay,
            delay2,
            if truthParity { " AND matching a straight run" } else { "" }
        );
        std::process::exit(0);
    }
    println!("GBROLLBACK: FAIL");
    std::process::exit(1);
}
