// What the link sync checks cost (gba/rollback.rs, gb/rollback.rs sync_every):
// per game, a frame of the 2-core link, one fingerprint (both cores'
// state_bytes + sync_hash), the re-sync payload (pack_state), and two
// rollback sessions over a 3-step input delay with the checks on and off.
//
//   cargo build --profile testrel -p dingbat-tests --bin linksync_bench
//   linksync_bench game.gba [game2.gbc ...]
// A .sav beside a ROM is read (copy it first: cores write it back).
//
// Port of tests/linksync_bench.nim.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::input::Input::*;
use dingbat_core::common::input::*;
use dingbat_core::common::linksync::sync_hash;
use dingbat_core::common::serialize::pack_state;
use dingbat_core::common::test_output::new_test_output;
use dingbat_core::gb;
use dingbat_core::gb::Gb;
use dingbat_core::gba;
use dingbat_core::gba::Gba;
use std::time::{Duration, Instant};

fn ms(d: Duration) -> f64 {
    d.as_nanos() as f64 / 1e6
}

fn median(xs: &mut Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    xs[xs.len() / 2]
}

fn min(xs: &[f64]) -> f64 {
    xs.iter().copied().fold(f64::INFINITY, f64::min)
}

/// Busy buttons, so both players' inputs change and predictions miss.
fn p0(f: isize) -> u16 {
    let mut v = 0u16;
    if f % 2 == 0 {
        v = v | (1u16 << A.ord());
    }
    if f % 5 == 0 {
        v = v | (1u16 << RIGHT.ord());
    }
    if f % 11 == 0 {
        v = v | (1u16 << START.ord());
    }
    v
}

fn p1(f: isize) -> u16 {
    let mut v = 0u16;
    if f % 3 == 0 {
        v = v | (1u16 << B.ord());
    }
    if f % 4 == 0 {
        v = v | (1u16 << LEFT.ord());
    }
    if f % 13 == 0 {
        v = v | (1u16 << A.ord());
    }
    v
}

fn input(i: isize) -> Input {
    Input::from_ord(i).unwrap()
}

// PORT: the Nim template; `$m` is the system's module (gb or gba), whose
// step_frame_link / capture_state / restore_state / tick_session /
// feed_remote / handle_input / state_bytes share names.
macro_rules! bench_game {
    ($gameTitle:expr, $mkCore:expr, $m:ident, $newLink:path, $newSess:path, $rbAdv:path) => {{
        let mkCore = $mkCore;
        // One game: everything above, printed as a block.
        let warm = 900;
        let mut l = $newLink(vec![mkCore(), mkCore()]);
        for f in 0..warm {
            for i in 0..10isize {
                $m::handle_input(&mut l.cores[0], input(i), ((p0(f) >> i) & 1) != 0);
                $m::handle_input(&mut l.cores[1], input(i), ((p1(f) >> i) & 1) != 0);
            }
            $m::step_frame_link(&mut l);
        }
        // A frame of both cores.
        let mut frames: Vec<f64> = Vec::new();
        for f in 0..600 {
            let t = Instant::now();
            for i in 0..10isize {
                $m::handle_input(&mut l.cores[0], input(i), ((p0(f) >> i) & 1) != 0);
                $m::handle_input(&mut l.cores[1], input(i), ((p1(f) >> i) & 1) != 0);
            }
            $m::step_frame_link(&mut l);
            frames.push(ms(t.elapsed()));
        }
        // One fingerprint, and its parts.
        let mut fps: Vec<f64> = Vec::new();
        let mut ser: Vec<f64> = Vec::new();
        let mut hsh: Vec<f64> = Vec::new();
        let mut img0: Vec<u8> = Vec::new();
        let mut img1: Vec<u8> = Vec::new();
        for r in 0..200 {
            let mut t = Instant::now();
            img0 = $m::state_bytes(&mut l.cores[0], false);
            img1 = $m::state_bytes(&mut l.cores[1], false);
            ser.push(ms(t.elapsed()));
            t = Instant::now();
            let _ = sync_hash(&img1, sync_hash(&img0, 0));
            hsh.push(ms(t.elapsed()));
            t = Instant::now();
            let mut h = 0u64;
            for c in l.cores.iter_mut() {
                h = sync_hash(&$m::state_bytes(c, false), h);
            }
            fps.push(ms(t.elapsed()));
        }
        // What the fingerprint of an earlier frame adds: the live state out, the
        // ring's in, and back (rollback.rs sync_flush).
        let mut swaps: Vec<f64> = Vec::new();
        let mut after: Vec<f64> = Vec::new();
        for r in 0..100 {
            let t = Instant::now();
            let live = $m::capture_state(&mut l);
            $m::restore_state(&mut l, &live).unwrap();
            swaps.push(ms(t.elapsed()));
        }
        // And a frame just after a swap, against one without (warm caches lost?).
        for r in 0..100 {
            let live = $m::capture_state(&mut l);
            $m::restore_state(&mut l, &live).unwrap();
            let t = Instant::now();
            $m::step_frame_link(&mut l);
            after.push(ms(t.elapsed()));
        }
        println!(
            "  state out and back in    {:7.3} ms; the frame after it {:.3} ms",
            median(&mut swaps),
            median(&mut after)
        );
        let mut packs: Vec<f64> = Vec::new();
        let mut packed: Vec<u8> = Vec::new();
        for r in 0..20 {
            let t = Instant::now();
            packed = pack_state(&img0);
            packs.push(ms(t.elapsed()));
        }
        let frame = median(&mut frames);
        let fpm = median(&mut fps);
        let title = $gameTitle;
        println!("{}", title);
        println!("  frame, both cores        {:7.3} ms (median of 600)", frame);
        println!(
            "  fingerprint, both cores  {:7.3} ms = state_bytes {:.3} + hash {:.3} (median of 200)",
            fpm,
            median(&mut ser),
            median(&mut hsh)
        );
        println!(
            "  state image per core     {} KB plain, {} KB packed ({:.2} ms to pack): a re-sync sends one each way",
            img0.len() / 1024,
            packed.len() / 1024,
            median(&mut packs)
        );
        println!(
            "  every 120 frames         {:7.1} us a frame on average = {:.2}% of a frame",
            fpm / 120.0 * 1000.0,
            fpm / 120.0 / frame * 100.0
        );
        // Two sessions, inputs 3 steps late, with the checks every 120 frames and
        // without; the time is both peers together, so halve it for one.
        let session = |every: isize| -> (f64, isize, isize) {
            let mut a = $newSess($newLink(vec![mkCore(), mkCore()]), 0, 12, every);
            let mut b = $newSess($newLink(vec![mkCore(), mkCore()]), 1, 12, every);
            let mut qab: Vec<(isize, isize, u16)> = Vec::new();
            let mut qba: Vec<(isize, isize, u16)> = Vec::new();
            const N: isize = 1800;
            let mut step: isize = 0;
            let t = Instant::now();
            while (a.head < N || b.head < N) && step < N * 10 {
                step += 1;
                let mut keep: Vec<(isize, isize, u16)> = Vec::new();
                for m in qab.iter() {
                    if m.0 <= step {
                        $m::feed_remote(&mut b, m.1, m.2).unwrap();
                    } else {
                        keep.push(*m);
                    }
                }
                qab = keep;
                keep = Vec::new();
                for m in qba.iter() {
                    if m.0 <= step {
                        $m::feed_remote(&mut a, m.1, m.2).unwrap();
                    } else {
                        keep.push(*m);
                    }
                }
                qba = keep;
                if a.head < N && { let bits = p0(a.head); $m::tick_session(&mut a, bits) }.unwrap() == $rbAdv {
                    qab.push((step + 3, a.head - 1, p0(a.head - 1)));
                }
                if b.head < N && { let bits = p1(b.head); $m::tick_session(&mut b, bits) }.unwrap() == $rbAdv {
                    qba.push((step + 3, b.head - 1, p1(b.head - 1)));
                }
            }
            (
                ms(t.elapsed()),
                a.rollbacks + b.rollbacks,
                (a.sync_out.len() + b.sync_out.len()) as isize,
            )
        };
        // Alternating, fastest of five each: the overhead, not the machine's noise.
        let mut on: Vec<f64> = Vec::new();
        let mut off: Vec<f64> = Vec::new();
        let mut rollbacks = 0;
        let mut prints = 0;
        for r in 0..5 {
            let (tOff, _, _) = session(0);
            let (tOn, rb, pr) = session(120);
            off.push(tOff);
            on.push(tOn);
            rollbacks = rb;
            prints = pr;
        }
        let perOff = min(&off) / 2.0 / 1800.0;
        let perOn = min(&on) / 2.0 / 1800.0;
        println!(
            "  session, one peer        {:7.3} ms a frame checks off, {:.3} on (+{:.2}%; 1800 frames, {} rollbacks, {} fingerprints)",
            perOff,
            perOn,
            (perOn - perOff) / perOff * 100.0,
            rollbacks,
            prints
        );
    }};
}

fn main() {
    let gbaBios = "";
    for path in std::env::args().skip(1) {
        let p = std::path::Path::new(&path);
        let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default().to_ascii_lowercase();
        let file_name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if ext == ".gba" {
            let mk = || -> Box<Gba> {
                let mut result = gba::new_gba(gbaBios, &path, false, true, false)
                    .unwrap_or_else(|e| panic!("cannot open {}: {}", path, e));
                result.test_output = Some(Box::new(new_test_output()));
                gba::post_init(&mut result).expect("post_init");
                result
            };
            bench_game!(file_name, mk, gba, gba::new_link, gba::new_rollback_session, gba::rbAdvanced);
        } else {
            let mkgb = || -> Box<Gb> {
                let mut result = gb::new_gb("", &path, true, false, false, false)
                    .unwrap_or_else(|e| panic!("cannot open {}: {}", path, e));
                gb::post_init(&mut result);
                result
            };
            bench_game!(file_name, mkgb, gb, gb::new_gb_link, gb::new_gb_rollback_session, gb::grbAdvanced);
        }
    }
}
