// Headless input-latency probe: how many emulated frames pass between a
// keypress (applied at a frame boundary, exactly like the frontends do) and
// the first framebuffer that differs because of it?
//
// Method: run two identical GBA cores through the same warmup, press a key in
// one of them only, then step both in lockstep and report the first frame
// index (1 = the very next frame) where their framebuffers diverge. Works on
// animated screens too, since the control core animates identically.
//
// Usage: latency_probe <rom> [warmup=300] [input=A] [hold=60]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use dingbat_util::hash::fb_hash;
use dingbat_util::num::int_arg;
use dingbat_util::unhandled;

/// An Input by name: first character exact, the rest case- and
/// underscore-insensitive.
fn parse_input(s: &str) -> Input {
    fn norm(x: &str) -> String {
        let mut r = String::new();
        for (i, c) in x.chars().enumerate() {
            if i == 0 {
                r.push(c);
            } else if c != '_' {
                r.push(c.to_ascii_lowercase());
            }
        }
        r
    }
    for &v in Input::ALL {
        if norm(&format!("{:?}", v)) == norm(s) {
            return v;
        }
    }
    unhandled(&format!("Invalid enum value: {}", s), "ValueError")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let param_count = args.len() - 1;
    if param_count < 1 {
        println!("usage: latency_probe <rom> [warmup] [input] [hold]");
        std::process::exit(1);
    }
    let rom = args[1].clone();
    let warmup = if param_count >= 2 { int_arg(&args[2]) } else { 300 };
    let inp = if param_count >= 3 { parse_input(&args[3]) } else { Input::A };
    let hold = if param_count >= 4 { int_arg(&args[4]) } else { 60 };

    let make = || -> Box<Gba> {
        let mut result = match new_gba("", &rom, false, true, false) {
            Ok(g) => g,
            Err(e) => unhandled(&e.to_string(), "IOError"),
        };
        if let Err(e) = result.post_init() {
            unhandled(&e.to_string(), "IOError");
        }
        result
    };

    let mut pressed = make();
    let mut control = make();
    for wf in 0..warmup {
        pressed.step_frame();
        control.step_frame();
    }
    if fb_hash(&pressed.ppu.framebuffer) != fb_hash(&control.ppu.framebuffer) {
        println!("NONDETERMINISTIC: cores diverged during warmup; results invalid");
        std::process::exit(2);
    }

    // Press in one core only, at the frame boundary (vblank start), exactly
    // where the frontends apply input between step_frame calls.
    pressed.handle_input(inp, true);
    let mut released = false;
    let mut pram_frame = 0;
    let mut seen_frame = 0;
    for frame in 1..=hold * 2 {
        if frame > hold && !released {
            pressed.handle_input(inp, false);
            released = true;
        }
        KEYINPUT_READS.with(|c| c.set(0));
        KEYINPUT_LAST_READ.with(|c| c.set(0xFFFFu16));
        pressed.step_frame();
        if seen_frame == 0 {
            let reads = KEYINPUT_READS.with(|c| c.get());
            let last = KEYINPUT_LAST_READ.with(|c| c.get());
            if reads > 0 && (last & 0x3FF) != 0x3FF {
                seen_frame = frame;
                println!("game read pressed KEYINPUT during frame {} (reads this frame: {})", frame, reads);
            } else if reads == 0 {
                println!("frame {}: no KEYINPUT reads", frame);
            }
        }
        control.step_frame();
        if pram_frame == 0 && pressed.ppu.pram != control.ppu.pram {
            pram_frame = frame;
            println!("PRAM diverged at frame {}", frame);
        }
        if fb_hash(&pressed.ppu.framebuffer) != fb_hash(&control.ppu.framebuffer) {
            println!("DIVERGED at frame {} after press (1 = next frame)", frame);
            std::process::exit(0);
        }
    }
    println!(
        "NO DIVERGENCE within {} frames — input {:?} may not affect this screen (try more warmup or another key)",
        hold * 2,
        inp
    );
    std::process::exit(3);
}
