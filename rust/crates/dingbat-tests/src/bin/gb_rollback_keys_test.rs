//! GB input rollback with buttons changing every frame (gb/rollback.rs): two
//! sessions, each rolling back at its own latency, must end byte-identical to
//! each other and to a straight run (port of tests/gb_rollback_keys_test.nim).
//! Run from the repo root.
//!   cargo build --profile testrel -p dingbat-tests --bin gb_rollback_keys_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use std::cell::Cell;

const ROM: &str = "tests/roms/gblinktest.gb";
const FRAMES: isize = 600;

fn make_link() -> GbLink {
    let mut cores: Vec<Box<Gb>> = Vec::new();
    for i in 0..=1 {
        let mut c = new_gb("", ROM, true, false, false, false).expect("new_gb");
        post_init(&mut c);
        cores.push(c);
    }
    new_gb_link(cores)
}

thread_local! {
    /// player 1 holds nothing: A never mispredicts, so never rolls back
    static quietB: Cell<bool> = const { Cell::new(false) };
}

fn mask(player: isize, f: isize) -> u16 {
    if quietB.get() && player == 1 {
        return 0;
    }
    let mut h = (f as u32) * 2654435761u32 + (player as u32) * 40503u32;
    h = h ^ (h >> 15);
    h = h * 0x2c1b3c6du32;
    h = h ^ (h >> 12);
    (h & 0x3ff) as u16
}

fn run(delay_a: isize, delay_b: isize, want: u64) -> bool {
    let mut a = new_gb_rollback_session(make_link(), 0, 12, 120);
    let mut b = new_gb_rollback_session(make_link(), 1, 12, 120);
    let mut to_b: Vec<(isize, isize, u16)> = Vec::new(); // (deliver at step, frame, bits)
    let mut to_a: Vec<(isize, isize, u16)> = Vec::new();
    let mut step = 0;
    while (a.head < FRAMES || b.head < FRAMES || a.confirmed < FRAMES - 1 || b.confirmed < FRAMES - 1)
        && step < FRAMES * 20
    {
        step += 1;
        let mut keep: Vec<(isize, isize, u16)> = Vec::new();
        for m in &to_b {
            if m.0 <= step {
                feed_remote(&mut b, m.1, m.2).expect("feed_remote");
            } else {
                keep.push(*m);
            }
        }
        to_b = keep;
        keep = Vec::new();
        for m in &to_a {
            if m.0 <= step {
                feed_remote(&mut a, m.1, m.2).expect("feed_remote");
            } else {
                keep.push(*m);
            }
        }
        to_a = keep;
        if a.head < FRAMES && {
            let m = mask(0, a.head);
            tick_session(&mut a, m).expect("tick")
        } == grbAdvanced
        {
            to_b.push((step + delay_a, a.head - 1, mask(0, a.head - 1)));
        }
        if b.head < FRAMES && {
            let m = mask(1, b.head);
            tick_session(&mut b, m).expect("tick")
        } == grbAdvanced
        {
            to_a.push((step + delay_b, b.head - 1, mask(1, b.head - 1)));
        }
    }
    // The sync fingerprints too (every 120 frames, taken from the checkpoint
    // ring with the live HeldKeys put back): the same on both peers.
    let prints = a.sync_out.len() as isize == FRAMES / 120 && a.sync_out == b.sync_out;
    let ca = checksum(&mut a);
    let cb = checksum(&mut b);
    let ok = ca == cb && ca == want && prints;
    println!(
        "  [{}] latency {}/{}: peers agree {}, straight run {}, fingerprints {} (rollbacks {}/{})",
        if ok { "PASS" } else { "FAIL" },
        delay_a,
        delay_b,
        ca == cb,
        ca == want,
        prints,
        a.rollbacks,
        b.rollbacks
    );
    ok
}

fn truth() -> u64 {
    let mut t = make_link();
    for f in 0..FRAMES {
        for p in 0..=1 {
            let m = mask(p, f);
            for i in 0..10 {
                handle_input(&mut t.cores[p as usize], Input::from_ord(i).unwrap(), ((m >> i) & 1) != 0);
            }
        }
        step_frame_link(&mut t);
    }
    state_checksum(&mut t)
}

fn main_() -> isize {
    let mut result = 0;
    let want = truth();
    for (da, db) in [(1, 5), (5, 1), (3, 3), (2, 9), (7, 2)] {
        if !run(da, db, want) {
            result += 1;
        }
    }
    // A side that never rolls back: its sync fingerprints come from the ring
    // with nothing replayed after, so only the live HeldKeys put back keep its
    // next frame's joypad edges what they were.
    quietB.set(true);
    println!("  player 1 idle (A never rolls back):");
    let want2 = truth();
    for (da, db) in [(3, 3), (2, 9)] {
        if !run(da, db, want2) {
            result += 1;
        }
    }
    result
}

fn main() {
    let failures = main_();
    if failures > 0 {
        println!("{} FAILED", failures);
        std::process::exit(1);
    }
    println!("ALL PASS");
}
