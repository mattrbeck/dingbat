//! GBA input rollback with buttons changing every frame, the GBA twin of
//! gb_rollback_keys_test: two sessions, each rolling back at its own latency,
//! must end byte-identical to each other and to a straight run. The ROM
//! (tests/roms/swihalt.s) enables the keypad interrupt on A, so a checkpoint
//! restored with another frame's KEYINPUT raises it on one peer only.
//! Run from the repo root.
//!   cargo build --profile testrel -p dingbat-tests --bin gba_rollback_keys_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::test_output::TestOutput;
use dingbat_core::gba::*;
use std::cell::Cell;

const ROM: &str = "tests/roms/swihalt.gba";
const FRAMES: isize = 600;

fn make_link() -> Link {
    let mut cores: Vec<Box<Gba>> = Vec::new();
    for _ in 0..=1 {
        let mut c = new_gba("", ROM, false, true, false).expect("new_gba");
        c.test_output = Some(Box::new(TestOutput::default()));
        c.post_init().expect("post_init");
        cores.push(c);
    }
    new_link(cores)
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
    let mut a = new_rollback_session(make_link(), 0, 12, 120);
    let mut b = new_rollback_session(make_link(), 1, 12, 120);
    let mut to_b: Vec<(isize, isize, u16)> = Vec::new(); // (deliver at step, frame, bits)
    let mut to_a: Vec<(isize, isize, u16)> = Vec::new();
    let mut step = 0;
    while (a.head < FRAMES || b.head < FRAMES || a.confirmed < FRAMES - 1 || b.confirmed < FRAMES - 1)
        && step < FRAMES * 20
    {
        step += 1;
        to_b.retain(|m| {
            if m.0 <= step {
                b.feed_remote(m.1, m.2).expect("feed_remote");
                false
            } else {
                true
            }
        });
        to_a.retain(|m| {
            if m.0 <= step {
                a.feed_remote(m.1, m.2).expect("feed_remote");
                false
            } else {
                true
            }
        });
        if a.head < FRAMES && a.tick_session(mask(0, a.head)).expect("tick") == RollbackStatus::Advanced {
            to_b.push((step + delay_a, a.head - 1, mask(0, a.head - 1)));
        }
        if b.head < FRAMES && b.tick_session(mask(1, b.head)).expect("tick") == RollbackStatus::Advanced {
            to_a.push((step + delay_b, b.head - 1, mask(1, b.head - 1)));
        }
    }
    let prints = a.sync_out.len() as isize == FRAMES / 120 && a.sync_out == b.sync_out;
    let ca = a.checksum();
    let cb = b.checksum();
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
                t.cores[p as usize].handle_input(Input::from_ord(i).unwrap(), ((m >> i) & 1) != 0);
            }
        }
        t.step_frame_link();
    }
    t.state_checksum()
}

fn main_() -> isize {
    let mut result = 0;
    let want = truth();
    for (da, db) in [(1, 5), (5, 1), (3, 3), (2, 9), (7, 2)] {
        if !run(da, db, want) {
            result += 1;
        }
    }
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
