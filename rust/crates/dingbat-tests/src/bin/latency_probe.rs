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
// Port of tests/latency_probe.nim.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;

/// PORT: an uncaught Nim exception (readFile, parseInt, parseEnum) prints
/// its message and exits 1; so does this.
fn die(msg: &str, kind: &str) -> ! {
    eprintln!("Error: unhandled exception: {} [{}]", msg, kind);
    std::process::exit(1)
}

/// strutils.parseInt
fn parse_int(s: &str) -> isize {
    let b = s.as_bytes();
    let mut i = 0;
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    if i >= b.len() || !b[i].is_ascii_digit() {
        die(&format!("invalid integer: {}", s), "ValueError");
    }
    let mut v: i64 = 0;
    while i < b.len() {
        if b[i] == b'_' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            i += 1;
            continue;
        }
        if !b[i].is_ascii_digit() {
            die(&format!("invalid integer: {}", s), "ValueError");
        }
        v = match v.checked_mul(10).and_then(|x| x.checked_add((b[i] - b'0') as i64)) {
            Some(x) => x,
            None => die(&format!("invalid integer: {}", s), "ValueError"),
        };
        i += 1;
    }
    (if neg { -v } else { v }) as isize
}

/// strutils.parseEnum[Input]: names compared as nimIdentNormalize does
/// (first character exact, the rest case- and underscore-insensitive).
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
    die(&format!("Invalid enum value: {}", s), "ValueError")
}

fn fb_hash(fb: &[u16]) -> u32 {
    let mut result = 0x811C9DC5u32;
    for &v in fb {
        result = (result ^ ((v & 0xFF) as u32)) * 0x01000193u32;
        result = (result ^ ((v >> 8) as u32)) * 0x01000193u32;
    }
    result
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let param_count = args.len() - 1;
    if param_count < 1 {
        println!("usage: latency_probe <rom> [warmup] [input] [hold]");
        std::process::exit(1);
    }
    let rom = args[1].clone();
    let warmup = if param_count >= 2 { parse_int(&args[2]) } else { 300 };
    let inp = if param_count >= 3 { parse_input(&args[3]) } else { Input::A };
    let hold = if param_count >= 4 { parse_int(&args[4]) } else { 60 };

    let make = || -> Box<Gba> {
        let mut result = match new_gba("", &rom, false, true, false) {
            Ok(g) => g,
            Err(e) => die(&e.to_string(), "IOError"),
        };
        if let Err(e) = post_init(&mut result) {
            die(&e.to_string(), "IOError");
        }
        result
    };

    let mut pressed = make();
    let mut control = make();
    for wf in 0..warmup {
        step_frame(&mut pressed);
        step_frame(&mut control);
    }
    if fb_hash(&pressed.ppu.framebuffer) != fb_hash(&control.ppu.framebuffer) {
        println!("NONDETERMINISTIC: cores diverged during warmup; results invalid");
        std::process::exit(2);
    }

    // Press in one core only, at the frame boundary (vblank start), exactly
    // where the frontends apply input between step_frame calls.
    handle_input(&mut pressed, inp, true);
    let mut released = false;
    let mut pram_frame = 0;
    let mut seen_frame = 0;
    for frame in 1..=hold * 2 {
        if frame > hold && !released {
            handle_input(&mut pressed, inp, false);
            released = true;
        }
        keyinput_reads.with(|c| c.set(0));
        keyinput_last_read.with(|c| c.set(0xFFFFu16));
        step_frame(&mut pressed);
        if seen_frame == 0 {
            let reads = keyinput_reads.with(|c| c.get());
            let last = keyinput_last_read.with(|c| c.get());
            if reads > 0 && (last & 0x3FF) != 0x3FF {
                seen_frame = frame;
                println!("game read pressed KEYINPUT during frame {} (reads this frame: {})", frame, reads);
            } else if reads == 0 {
                println!("frame {}: no KEYINPUT reads", frame);
            }
        }
        step_frame(&mut control);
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
