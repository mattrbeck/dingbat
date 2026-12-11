//! Unit tests for the WSOLA time-stretch helper (port of
//! tests/timestretch_test.nim): (a) count-exactness: pulling exactly half as
//! many frames as pushed is sustainable with no drift and a one-time warm-up
//! gap; (b) pitch is preserved, not doubled as plain decimation would; plus
//! finiteness and mono/stereo correctness.
//!   cargo build --profile testrel -p dingbat-tests --bin timestretch_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::timestretch::*;
use std::f64::consts::PI;

const SR: f64 = 32768.0;

fn check(failures: &mut isize, cond: bool, msg: &str) {
    if cond {
        println!("  ok: {}", msg);
    } else {
        println!("  FAIL: {}", msg);
        *failures += 1;
    }
}

/// Nim's `{x:.0f}`: no fraction digits but the decimal point kept ("220.").
fn f0(x: f64) -> String {
    format!("{:.0}.", x)
}

// (b) Dominant output frequency ~= input frequency, by zero-crossing rate.
fn zeroCrossFreq(samples: &[f32], nFrames: isize) -> f64 {
    let mut crossings = 0;
    for i in 1..nFrames as usize {
        if (samples[i - 1] < 0.0f32) != (samples[i] < 0.0f32) {
            crossings += 1;
        }
    }
    // crossings per output-sample = 2*f/SR  =>  f = crossings * SR / (2*N)
    crossings as f64 * SR / (2.0 * nFrames as f64)
}

fn runSine(f: f64) -> (f64, bool, f32) {
    let mut ts = TimeStretch::new();
    const N: isize = 32768 * 2; // ~2 s of input
    let mut phase = 0.0f64;
    let mut outv: Vec<f32> = Vec::new();
    let mut anyNaN = false;
    let mut maxAbs = 0.0f32;
    // Drive push/pull interleaved at the emscripten cadence (pull every 2nd push)
    let mut parity = false;
    for i in 0..N {
        let s = phase.sin() as f32;
        phase += 2.0 * PI * f / SR;
        ts.push(s, s);
        parity = !parity;
        if parity {
            let (l, r) = ts.pull();
            if l.is_nan() || l.is_infinite() {
                anyNaN = true;
            }
            outv.push(l);
            if l.abs() > maxAbs {
                maxAbs = l.abs();
            }
        }
    }
    // Skip the warm-up region (first FRAME output frames) when measuring pitch.
    let skip = FRAME * 2;
    let mut trimmed: Vec<f32> = Vec::new();
    for i in skip as usize..outv.len() {
        trimmed.push(outv[i]);
    }
    (zeroCrossFreq(&trimmed, trimmed.len() as isize), anyNaN, maxAbs)
}

fn main() {
    let mut failures: isize = 0;

    // (a) Feed a continuous sine in fixed buffers, pull exactly half after each:
    // the output FIFO must neither underflow after warm-up nor grow.
    'count_exactness: {
        println!("test: count-exactness (2:1, no drift)");
        let mut ts = TimeStretch::new();
        const P: isize = 512; // native GBA buffer = 512 stereo frames
        const BUFFERS: isize = 200;
        let mut f = 440.0f64;
        let mut phase = 0.0f64;
        let mut totalSilent: isize = 0;
        let mut totalReal: isize = 0;
        let mut maxAvail: isize = 0;
        let mut warmupSilent: isize = 0;
        for b in 0..BUFFERS {
            for i in 0..P {
                let s = phase.sin() as f32;
                phase += 2.0 * PI * f / SR;
                ts.push(s, s);
            }
            // Pull exactly half — the pacing contract.
            let mut bufSilent: isize = 0;
            for i in 0..(P / 2) {
                let (l, r) = ts.pull();
                if l == 0.0f32 && r == 0.0f32 {
                    bufSilent += 1;
                } else {
                    totalReal += 1;
                }
            }
            totalSilent += bufSilent;
            if b == 0 {
                warmupSilent = bufSilent;
            }
            if ts.available() > maxAvail {
                maxAvail = ts.available();
            }
        }

        check(
            &mut failures,
            warmupSilent <= FRAME,
            &format!("warm-up silence bounded to one segment (got {} <= {})", warmupSilent, FRAME),
        );
        // After the first buffer there must be no further underflow: continuous input,
        // exactly-half pull, exact 2:1 production => steady state.
        check(
            &mut failures,
            totalSilent == warmupSilent,
            &format!("no underflow after warm-up (extra silent frames = {})", totalSilent - warmupSilent),
        );
        check(
            &mut failures,
            maxAvail < FRAME * 3,
            &format!("FIFO bounded, no drift/growth (max available = {} frames)", maxAvail),
        );
        let expectedReal = P / 2 * BUFFERS - warmupSilent;
        check(
            &mut failures,
            totalReal == expectedReal,
            &format!("produced real frame count is exact ({} == {})", totalReal, expectedReal),
        );
    }

    'pitch_preservation: {
        println!("test: pitch-preservation (frequency not doubled)");
        for f in [220.0f64, 440.0, 1000.0, 3000.0] {
            let (measured, anyNaN, maxAbs) = runSine(f);
            let ratio = measured / f;
            check(&mut failures, !anyNaN, &format!("no NaN/Inf in output at {} Hz", f0(f)));
            check(
                &mut failures,
                maxAbs <= 1.05f32,
                &format!("no clipping blow-up at {} Hz (max |x| = {:.3})", f0(f), maxAbs),
            );
            check(
                &mut failures,
                ratio > 0.9 && ratio < 1.1,
                &(format!("output ~{} Hz preserved (measured {} Hz, ratio {:.3}), ", f0(f), f0(measured), ratio)
                    + &format!("NOT doubled ({} Hz)", f0(2.0 * f))),
            );
        }
    }

    // (d) Identical L/R in => identical L/R out; distinct channels stay
    // distinct and finite.
    'mono_stereo: {
        println!("test: mono/stereo handling");
        'mono: {
            let mut ts = TimeStretch::new();
            let mut phase = 0.0f64;
            let mut mismatches = 0;
            for i in 0..40000isize {
                let s = phase.sin() as f32;
                phase += 2.0 * PI * 440.0 / SR;
                ts.push(s, s);
                if (i & 1) == 1 {
                    let f = ts.pull();
                    if f.0 != f.1 {
                        mismatches += 1;
                    }
                }
            }
            check(&mut failures, mismatches == 0, "mono input (R=L) yields R==L output");
        }
        'stereo: {
            let mut ts = TimeStretch::new();
            let mut pl = 0.0f64;
            let mut pr = 0.0f64;
            let mut anyNaN = false;
            let mut distinctSeen = false;
            for i in 0..40000isize {
                let sl = pl.sin() as f32;
                let sr = (0.7 * pr.sin()) as f32; // different amplitude + frequency
                pl += 2.0 * PI * 440.0 / SR;
                pr += 2.0 * PI * 660.0 / SR;
                ts.push(sl, sr);
                if (i & 1) == 1 {
                    let (l, r) = ts.pull();
                    // Nim: classify in {fcNan, fcInf} (not fcNegInf).
                    if l.is_nan() || l == f32::INFINITY || r.is_nan() || r == f32::INFINITY {
                        anyNaN = true;
                    }
                    if (l - r).abs() > 1e-4f32 {
                        distinctSeen = true;
                    }
                }
            }
            check(&mut failures, !anyNaN, "stereo output finite");
            check(&mut failures, distinctSeen, "distinct L/R channels stay distinct");
        }
    }

    println!();
    if failures == 0 {
        println!("ALL TIMESTRETCH TESTS PASSED");
        std::process::exit(0);
    } else {
        println!("{} TIMESTRETCH TEST(S) FAILED", failures);
        std::process::exit(1);
    }
}
