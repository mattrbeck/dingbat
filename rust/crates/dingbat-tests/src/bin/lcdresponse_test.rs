//! Unit tests for the LCD response model (port of tests/lcdresponse_test.nim):
//! static content bit-exact, every transition finishes, the two directions
//! differ the way real TN cells differ, and an alternate-frame flicker
//! settles near its average instead of strobing.
//!   cargo build --profile testrel -p dingbat-tests --bin lcdresponse_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::lcd_response::*;

fn check(failures: &mut isize, cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}", msg);
        *failures += 1;
    }
}

const W: usize = 4;
const H: usize = 4;
const N: usize = W * H;

fn mk(c: u16) -> [u16; N] {
    let mut result = [0u16; N];
    for i in 0..N {
        result[i] = c;
    }
    result
}

fn rgb(r: isize, g: isize, b: isize) -> u16 {
    (r as u16) | ((g as u16) << 5) | ((b as u16) << 10)
}

/// One frame in, the displayed value of pixel 0 out.
fn push(r: &mut LcdResponse, frame: &mut [u16; N]) -> u16 {
    let p = apply(r, &frame[..], N as isize);
    p[0]
}

fn main() {
    let mut failures: isize = 0;

    // ─────────────────────────── the table itself ───────────────────────────
    println!("=== fixed points and convergence ===");
    {
        for panel in [lpDmg, lpCgb, lpAgb, lpAgs] {
            let mut r = LcdResponse::default();
            set_panel(&mut r, panel, 0.0);
            // A settled cell must map to itself for every code, or static content
            // would drift.
            let mut exact = true;
            for code in 0..=31 {
                let mut f = mk(rgb(code, code, code));
                let _ = push(&mut r, &mut f); // seeds the state
                for _ in 0..8 {
                    if push(&mut r, &mut f) != rgb(code, code, code) {
                        exact = false;
                    }
                }
                reset(&mut r);
            }
            check(
                &mut failures,
                exact,
                &format!("{}: a static frame is bit-exact for all 32 codes", lcd_panel_str(panel)),
            );

            // Every transition must land exactly on the target, both ways, in a
            // bounded number of frames: an exponential that rounds to a zero step
            // would leave a permanent fractional ghost.
            let mut worst = 0;
            let mut stuck = -1;
            for a in 0..=31 {
                for b in 0..=31 {
                    if a == b {
                        continue;
                    }
                    reset(&mut r);
                    let mut fa = mk(rgb(a, a, a));
                    let _ = push(&mut r, &mut fa);
                    let mut fb = mk(rgb(b, b, b));
                    let mut n = 0;
                    while n < 400 && push(&mut r, &mut fb) != rgb(b, b, b) {
                        n += 1;
                    }
                    if n >= 400 {
                        stuck = a * 100 + b;
                    }
                    if n > worst {
                        worst = n;
                    }
                }
            }
            check(
                &mut failures,
                stuck < 0,
                &format!("{}: every code-to-code transition reaches its target", lcd_panel_str(panel)),
            );
            check(
                &mut failures,
                worst <= 120,
                &format!("{}: slowest transition settles in {} frames (<= 120)", lcd_panel_str(panel), worst),
            );
        }
    }

    // ─────────────────────────── off is a no-op ───────────────────────────
    println!("=== off ===");
    {
        let mut r = LcdResponse::default();
        set_panel(&mut r, lpOff, 0.0);
        check(&mut failures, !active(&r), "lpOff reports inactive");
        let f = mk(rgb(9, 9, 9));
        let p = apply(&mut r, &f[..], N as isize);
        check(
            &mut failures,
            std::ptr::eq(p.as_ptr(), f.as_ptr()),
            "lpOff hands back the core's own framebuffer (zero copy)",
        );
    }

    // ─────────────────────────── the asymmetry ───────────────────────────
    println!("=== asymmetry: relaxing toward light is the slow direction ===");
    {
        // Datasheet-style: arrived when the displayed value crosses 90% of the step
        // in LINEAR LIGHT (TR/TF are specified 10%-90%). Waiting for the exact
        // 5-bit code would let gamma hide the tail (near white one code spans ~14%
        // of linear light) and collapse the fast panels to a tie.
        fn lum(c: u16) -> f64 {
            ((c & 31) as f64 / 31.0).powf(2.2)
        }
        for panel in [lpDmg, lpCgb, lpAgb, lpAgs] {
            let mut r = LcdResponse::default();
            set_panel(&mut r, panel, 0.0);
            let mut white = mk(rgb(31, 31, 31));
            let mut black = mk(rgb(0, 0, 0));

            reset(&mut r);
            let _ = push(&mut r, &mut white);
            let mut to_dark = 0;
            while to_dark < 400 && lum(push(&mut r, &mut black)) > 0.1 {
                to_dark += 1;
            }

            reset(&mut r);
            let _ = push(&mut r, &mut black);
            let mut to_light = 0;
            while to_light < 400 && lum(push(&mut r, &mut white)) < 0.9 {
                to_light += 1;
            }

            check(
                &mut failures,
                to_light > to_dark,
                &(format!("{}: black->white ({} frames to 90% light) is ", lcd_panel_str(panel), to_light)
                    + &format!("slower than white->black ({} frames to 10%)", to_dark)),
            );
        }
    }

    println!("=== panel ordering: DMG slowest, AGS-101 quickest ===");
    {
        fn settle_frames(panel: LcdPanel) -> isize {
            let mut result: isize = 0;
            let mut r = LcdResponse::default();
            set_panel(&mut r, panel, 0.0);
            let mut black = mk(rgb(0, 0, 0));
            let mut white = mk(rgb(31, 31, 31));
            let _ = push(&mut r, &mut black);
            while result < 400 && push(&mut r, &mut white) != rgb(31, 31, 31) {
                result += 1;
            }
            result
        }
        let d = settle_frames(lpDmg);
        let c = settle_frames(lpCgb);
        let a = settle_frames(lpAgb);
        let s = settle_frames(lpAgs);
        println!("    dmg={} agb={} cgb={} ags={} frames to full white", d, a, c, s);
        check(&mut failures, d > a && a > c && c > s, "settling time orders dmg > agb > cgb > ags");
    }

    // ─────────────────────── flicker transparency ───────────────────────
    println!("=== alternate-frame flicker reads as a steady mid-tone ===");
    {
        for panel in [lpDmg, lpCgb, lpAgb, lpAgs] {
            let mut r = LcdResponse::default();
            set_panel(&mut r, panel, 0.0);
            let mut white = mk(rgb(31, 31, 31));
            let mut black = mk(rgb(0, 0, 0));
            let _ = push(&mut r, &mut white);
            let mut lo = 999;
            let mut hi = -1;
            for i in 0..60 {
                let v = ((if i % 2 == 0 { push(&mut r, &mut black) } else { push(&mut r, &mut white) }) & 31) as isize;
                if i >= 40 {
                    if v < lo {
                        lo = v;
                    }
                    if v > hi {
                        hi = v;
                    }
                }
            }
            let swing = hi - lo;
            println!("    {}: displayed {}..{} (swing {}/31)", lcd_panel_str(panel), lo, hi, swing);
            // Raw, the pixel would swing the full 31. The panels that games actually
            // relied on for this have to knock that down to a few codes.
            if [lpDmg, lpAgb].contains(&panel) {
                check(
                    &mut failures,
                    swing <= 2,
                    &format!("{}: 30 Hz flicker swing {} <= 2 codes", lcd_panel_str(panel), swing),
                );
            } else {
                check(
                    &mut failures,
                    swing < 31,
                    &format!("{}: 30 Hz flicker swing {} is attenuated", lcd_panel_str(panel), swing),
                );
            }
        }
    }

    // ─────────────── a scene cut is not a symmetric double exposure ───────────────
    println!("=== scene cut ===");
    {
        // A 50/50 blend would put BOTH directions at exactly 15/31 one frame after
        // a cut, a double exposure. The panel does not: measure how far each
        // direction has left to go in light; darkening should be nearly finished.
        let mut r = LcdResponse::default();
        set_panel(&mut r, lpDmg, 0.0);
        let mut white = mk(rgb(31, 31, 31));
        let mut black = mk(rgb(0, 0, 0));
        // Read progress in LIGHT, not codes: display gamma squashes the bright
        // end.
        fn light(code: isize) -> f64 {
            (code as f64 / 31.0).powf(2.2)
        }
        reset(&mut r);
        let _ = push(&mut r, &mut white);
        let dark_done = 1.0 - light((push(&mut r, &mut black) & 31) as isize);
        reset(&mut r);
        let _ = push(&mut r, &mut black);
        let light_done = light((push(&mut r, &mut white) & 31) as isize);
        println!(
            "{}",
            "    one frame after a cut, in light: white->black is ".to_string()
                + &format!(
                    "{}% done, black->white is {}% done",
                    (dark_done * 100.0) as isize,
                    (light_done * 100.0) as isize
                )
        );
        check(
            &mut failures,
            dark_done > 2.0 * light_done,
            "darkening is more than twice as far along as lightening after one frame",
        );
        // A 50/50 blend would report the SAME number for both directions. That the
        // two disagree at all is the property a symmetric blend cannot have.
        check(
            &mut failures,
            (dark_done - light_done).abs() > 0.2,
            "the two directions of a cut do not land in the same place",
        );
    }

    println!("=== display gamma follows the correction chain ===");
    {
        // With GBA color correction on, the chain after the model raises codes to
        // the 4th power instead of 2.2, so the AGB table is built at gamma 4.0.
        // Same guarantees as the default table:
        let mut r = LcdResponse::default();
        set_panel(&mut r, lpAgb, 4.0);
        let mut exact = true;
        for code in 0..=31 {
            let mut f = mk(rgb(code, code, code));
            let _ = push(&mut r, &mut f);
            for _ in 0..8 {
                if push(&mut r, &mut f) != rgb(code, code, code) {
                    exact = false;
                }
            }
            reset(&mut r);
        }
        check(&mut failures, exact, "agb@4.0: a static frame is bit-exact for all 32 codes");
        let mut stuck = false;
        for a in 0..=31 {
            for b in 0..=31 {
                if a == b {
                    continue;
                }
                reset(&mut r);
                let mut fa = mk(rgb(a, a, a));
                let _ = push(&mut r, &mut fa);
                let mut fb = mk(rgb(b, b, b));
                let mut n = 0;
                while n < 400 && push(&mut r, &mut fb) != rgb(b, b, b) {
                    n += 1;
                }
                if n >= 400 {
                    stuck = true;
                }
            }
        }
        check(&mut failures, !stuck, "agb@4.0: every code-to-code transition reaches its target");

        // Both tables must deliver the same PHOTONS: map each displayed code
        // through its own chain's curve and compare the black->white trajectories.
        // They can only disagree by quantization (one top-end gamma-4 code ~12%).
        let mut r22 = LcdResponse::default();
        set_panel(&mut r22, lpAgb, 0.0);
        let mut white = mk(rgb(31, 31, 31));
        let mut black = mk(rgb(0, 0, 0));
        reset(&mut r);
        reset(&mut r22);
        let _ = push(&mut r, &mut black);
        let _ = push(&mut r22, &mut black);
        let mut worst = 0.0f64;
        for _ in 0..12 {
            let p40 = ((push(&mut r, &mut white) & 31) as f64 / 31.0).powf(4.0);
            let p22 = ((push(&mut r22, &mut white) & 31) as f64 / 31.0).powf(2.2);
            worst = worst.max((p40 - p22).abs());
        }
        check(
            &mut failures,
            worst < 0.13,
            &("agb@4.0 and agb@2.2 deliver the same photons (worst gap ".to_string()
                + &format!("{}% <= one top-end gamma-4 code)", (worst * 100.0) as isize)),
        );
    }

    println!();
    if failures == 0 {
        println!("lcd_response: all checks passed");
    } else {
        println!("lcd_response: {} check(s) FAILED", failures);
        std::process::exit(1);
    }
}
