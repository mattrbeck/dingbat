//! mGBA suite "Misc. edge case tests", driven through the INTERACTIVE ROM's
//! menus the way a person does: A on the suite runs it (the verdicts the
//! auto-run fork reports), then A on each test opens its results page, which
//! RUNS THE TEST AGAIN from inside the menu loop -- a second run the fork never
//! makes, starting from whatever the first left behind (a stale H-blank IF bit
//! after `H-blank bit start`). Prints the suite run's debug lines and each
//! results page's text, read from the ROM's textGrid in IWRAM.
//!
//!   mgba_misc_drive <interactive suite.gba> [bios.bin] [boot frames] [frames between keys]
//!
//! PRE=3,4 runs those suites (menu index) first: suites that register IRQ
//! handlers leave them in libgba's table, and each one makes VBlankIntrWait
//! return later, so `DMA Prefetch Break` moves -- on hardware too; the fork
//! calls irqInit() between suites for this reason. NOWL=1 turns the waitloop
//! skip off. The ROM's own "Got X vs Y" log lines print expected first.
//! Exit 1 if the suite run or any results page shows a failure.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::input::Input::*;
use dingbat_core::gba::*;
use std::io::Write;

struct Drive {
    gap: isize,
    failed: bool,
}

fn out(line: &[u8]) {
    let so = std::io::stdout();
    let mut so = so.lock();
    so.write_all(line).unwrap();
    so.write_all(b"\n").unwrap();
}

/// ASCII whitespace: space, tab, VT, CR, LF, FF.
fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | 0x0B | b'\r' | b'\n' | 0x0C)
}
fn strip(s: &[u8]) -> &[u8] {
    let mut a = 0;
    let mut b = s.len();
    while a < b && is_ws(s[a]) {
        a += 1;
    }
    while b > a && is_ws(s[b - 1]) {
        b -= 1;
    }
    &s[a..b]
}
fn strip_trailing(s: &[u8]) -> &[u8] {
    let mut b = s.len();
    while b > 0 && is_ws(s[b - 1]) {
        b -= 1;
    }
    &s[..b]
}
fn contains(s: &[u8], sub: &[u8]) -> bool {
    s.windows(sub.len()).any(|w| w == sub)
}
/// Non-overlapping occurrences of `sub` in `s`.
fn count(s: &[u8], sub: &[u8]) -> isize {
    let mut n = 0;
    let mut i = 0;
    while i + sub.len() <= s.len() {
        if &s[i..i + sub.len()] == sub {
            n += 1;
            i += sub.len();
        } else {
            i += 1;
        }
    }
    n
}
/// The lines of `s` (\n, \r\n and \r end a line).
fn split_lines(s: &[u8]) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    let mut cur = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c == b'\n' || c == b'\r' {
            result.push(core::mem::take(&mut cur));
            if c == b'\r' && i + 1 < s.len() && s[i + 1] == b'\n' {
                i += 1;
            }
        } else {
            cur.push(c);
        }
        i += 1;
    }
    result.push(cur);
    result
}

fn tap(d: &Drive, emu: &mut Gba, key: Input) {
    emu.handle_input(key, true);
    for _ in 0..3 {
        emu.step_frame();
    }
    emu.handle_input(key, false);
    for _ in 0..d.gap {
        emu.step_frame();
    }
}

fn wait(emu: &mut Gba, n: isize) {
    for _ in 0..n {
        emu.step_frame();
    }
}

/// textGrid[32..] holds the suite / page title; search IWRAM for it
fn find_grid(emu: &mut Gba) -> isize {
    let w = &emu.bus.wram_chip;
    for needle in ["Misc. edge case", "Miscellaneous"] {
        let needle = needle.as_bytes();
        for i in 0..=(w.len() as isize - needle.len() as isize) {
            let mut ok = true;
            for (k, c) in needle.iter().enumerate() {
                if w[i as usize + k] != *c {
                    ok = false;
                    break;
                }
            }
            if ok && i >= 32 {
                return i - 32;
            }
        }
    }
    -1
}

fn grid_text(emu: &mut Gba) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    let g = find_grid(emu);
    if g < 0 {
        return result;
    }
    let w = &emu.bus.wram_chip;
    for row in 0..20isize {
        let mut s: Vec<u8> = Vec::new();
        for col in 0..32isize {
            let c = w[(g + row * 32 + col) as usize];
            s.push(if c == 0 { b' ' } else { c });
        }
        if strip(&s).len() > 0 {
            result.push(strip_trailing(&s).to_vec());
        }
    }
    result
}

/// the page is cleared and redrawn every loop pass: keep the fullest capture
fn dump(d: &mut Drive, emu: &mut Gba, label: &str) {
    let mut best: Vec<Vec<u8>> = Vec::new();
    for _ in 0..20 {
        let t = grid_text(emu);
        if t.len() > best.len() {
            best = t;
        }
        emu.step_frame();
    }
    println!("--- {}", label);
    for l in &best {
        let mut line = b"  |".to_vec();
        line.extend_from_slice(l);
        out(&line);
        if contains(l, b"!=") {
            d.failed = true;
        }
    }
}

fn ends(emu: &mut Gba) -> isize {
    count(&emu.test_output.as_ref().unwrap().mgba_debug_output, b"END:")
}

fn run_suite(d: &Drive, emu: &mut Gba) {
    let n = ends(emu);
    tap(d, emu, A);
    let mut f = 0;
    while ends(emu) == n && f < 60 * 600 {
        emu.step_frame();
        f += 1;
    }
    wait(emu, 10);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let param_count = args.len() - 1;
    let mut d = Drive { gap: 3, failed: false };
    let rom_src = args[1].clone();
    let bios = if param_count >= 2 { args[2].clone() } else { String::new() };
    let pre: isize = if param_count >= 3 { args[3].parse().expect("boot frames") } else { 30 };
    if param_count >= 4 {
        d.gap = args[4].parse().expect("frames between keys");
    }
    let work = std::env::temp_dir().join(format!("misc_drive_{}", std::process::id()));
    std::fs::create_dir_all(&work).expect("create work dir");
    let rom = work.join("suite.gba");
    std::fs::copy(&rom_src, &rom).expect("copy rom");
    let rom = rom.to_string_lossy().into_owned();
    let lle = bios.len() > 0;
    let mut emu = new_gba(&bios, &rom, lle, !lle, false).expect("new_gba");
    emu.test_output = Some(Box::new(TestOutput::default()));
    emu.post_init().expect("post_init");
    if std::env::var("NOWL").unwrap_or_default() == "1" {
        emu.cpu.attempt_waitloop_detection = false;
    }
    wait(&mut emu, if lle { pre + 400 } else { pre });
    let mut cur = 0isize;
    let pre_suites = std::env::var("PRE").unwrap_or_default();
    if pre_suites.len() > 0 {
        for p in pre_suites.split(',') {
            let idx: isize = p.parse().expect("PRE index");
            while cur < idx {
                tap(&d, &mut emu, DOWN);
                cur += 1;
            }
            run_suite(&d, &mut emu);
            let lines = split_lines(&emu.test_output.as_ref().unwrap().mgba_debug_output);
            let mut line = format!("--- ran suite {}: ", idx).into_bytes();
            line.extend_from_slice(&lines[lines.len() - 2]);
            out(&line);
            tap(&d, &mut emu, B);
            wait(&mut emu, 10);
        }
    }
    while cur < 12 {
        tap(&d, &mut emu, DOWN);
        cur += 1;
    }
    emu.test_output.as_mut().unwrap().mgba_debug_output.clear();
    run_suite(&d, &mut emu); // Misc. edge case tests
    println!("--- run-phase debug output");
    for l in split_lines(&emu.test_output.as_ref().unwrap().mgba_debug_output) {
        if strip(&l).len() > 0 {
            let mut line = b"  ".to_vec();
            line.extend_from_slice(&l);
            out(&line);
        }
        if l.starts_with(b"FAIL:") {
            d.failed = true;
        }
    }
    dump(&mut d, &mut emu, "list");
    for t in 0..3 {
        tap(&d, &mut emu, A); // show page: re-runs the test
        wait(&mut emu, 120);
        dump(&mut d, &mut emu, &format!("show #{}", t));
        tap(&d, &mut emu, B);
        wait(&mut emu, 10);
        tap(&d, &mut emu, DOWN);
    }
    if d.failed {
        std::process::exit(1); // the work dir stays
    }
    let _ = std::fs::remove_dir_all(&work);
}
