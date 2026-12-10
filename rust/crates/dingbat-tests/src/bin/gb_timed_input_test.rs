//! Timed joypad input (support/gb_timed_input.rs, dingbat_test --input): an
//! event at dot t is seen from the M-cycle that starts on the first 4-dot step
//! at or after t, by a P1 read, by an IF read and by HALT and STOP, across
//! frame rebases and in double speed.
//!
//! No ROM on disk: each program is assembled here from bytes. M-cycle counts
//! are from the hand-off (M0 = the fetch at $0100, dot 0..3); every program
//! starts `jp $0150` (M0-M3).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/gb_timed_input.rs"]
mod gb_timed_input;

use std::cell::{Cell, RefCell};

use dingbat_core::gb::*;
use gb_timed_input::*;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static checks: Cell<isize> = const { Cell::new(0) };
    static rom_seq: Cell<isize> = const { Cell::new(0) };
    static rom_files: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn check(cond: bool, msg: &str) {
    checks.set(checks.get() + 1);
    if !cond {
        failures.set(failures.get() + 1);
        if failures.get() <= 40 {
            println!("  [FAIL] {}", msg);
        }
    }
}

fn make_rom(code: &[isize], cgb: bool, isr: &[isize]) -> Vec<u8> {
    let mut result = vec![0u8; 0x8000];
    for (i, b) in [0xC3, 0x50, 0x01].iter().enumerate() {
        result[0x100 + i] = *b as u8; // jp $0150
    }
    for (i, b) in code.iter().enumerate() {
        result[0x150 + i] = *b as u8;
    }
    for (i, b) in isr.iter().enumerate() {
        result[0x60 + i] = *b as u8; // joypad vector
    }
    if cgb {
        result[0x143] = 0x80;
    }
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - result[a] as isize - 1;
    }
    result[0x14D] = (sum & 0xFF) as u8;
    result
}

fn rom_file(code: &[isize], cgb: bool, isr: &[isize]) -> String {
    rom_seq.set(rom_seq.get() + 1);
    let result = std::env::temp_dir()
        .join(format!(
            "dingbat_timed_input_{}_{}{}",
            std::process::id(),
            rom_seq.get(),
            if cgb { ".gbc" } else { ".gb" }
        ))
        .to_string_lossy()
        .into_owned();
    std::fs::write(&result, make_rom(code, cgb, isr)).unwrap();
    rom_files.with_borrow_mut(|f| f.push(result.clone()));
    result
}

fn run(rom: &str, spec: &str, frames: isize) -> Box<Gb> {
    let mut result = new_gb("", rom, true, false, false, false).unwrap();
    post_init(&mut result);
    arm_timed_inputs(&mut result, &parse_timed_inputs(spec).unwrap());
    for _ in 0..frames {
        step_frame(&mut result);
    }
    result
}

fn wram(emu: &Gb, a: isize) -> isize {
    emu.memory.wram[0][(a - 0xC000) as usize] as isize
}

fn step_m(t: isize) -> isize {
    (t + 3) / 4 // the M-cycle an event at dot t lands on (single speed)
}

fn hex2(v: isize) -> String {
    format!("{:02X}", v & 0xFF)
}

// ---------------------------------------------------------------------------
// 1. Sampling program: P1 and IF read every 10 M-cycles into $C000.
//    3E 10 E0 00   P1 = $10 (buttons)     M4-M8
//    AF E0 0F      IF = 0                 M9-M12
//    E0 FF         IE = 0                 M13-M15
//    21 00 C0      hl = $C000             M16-M18
//    [40]          ld b,b (variant)       M19
//    block j (10 M): F0 00 22 F0 0F 22 -> P1 read on its 3rd M-cycle, IF on its 8th
const Blocks: isize = 60;
fn sampler(ldbb: bool) -> (Vec<isize>, isize) {
    let mut code: Vec<isize> = vec![0x3E, 0x10, 0xE0, 0x00, 0xAF, 0xE0, 0x0F, 0xE0, 0xFF, 0x21, 0x00, 0xC0];
    if ldbb {
        code.push(0x40);
    }
    for _ in 0..Blocks {
        code.extend_from_slice(&[0xF0, 0x00, 0x22, 0xF0, 0x0F, 0x22]);
    }
    code.extend_from_slice(&[0x18, 0xFE]);
    (code, if ldbb { 20 } else { 19 }) // M-cycle the first block starts on
}

fn p1_at(emu: &Gb, j: isize) -> isize {
    wram(emu, 0xC000 + 2 * j)
}
fn if_at(emu: &Gb, j: isize) -> isize {
    wram(emu, 0xC001 + 2 * j)
}

// ---------------------------------------------------------------------------
// 2. Counting poll loop across frame rebases: bc = iterations until A reads
//    pressed. 3E 10 E0 00 (M4-M8); 01 00 00 (M9-M11); loop i (9 M, from
//    M12+9i): 03 | F0 00 (P1 read on M16+9i) | 1F | 38 FA; then bc -> $C000.
fn counter_code(prefix: &[isize]) -> Vec<isize> {
    let mut result: Vec<isize> = prefix.to_vec();
    result.extend_from_slice(&[
        0x3E, 0x10, 0xE0, 0x00, 0x01, 0x00, 0x00, 0x03, 0xF0, 0x00, 0x1F, 0x38, 0xFA, 0x78, 0xEA, 0x00, 0xC0, 0x79,
        0xEA, 0x01, 0xC0, 0x18, 0xFE,
    ]);
    result
}

fn count_of(emu: &Gb) -> isize {
    wram(emu, 0xC000) * 256 + wram(emu, 0xC001)
}

fn first_released(emu: &Gb) -> isize {
    for j in 0..200 {
        if (wram(emu, 0xC010 + j) & 1) != 0 {
            return j;
        }
    }
    -1
}

fn main() {
    println!("P1 / IF visibility, single speed");
    {
        let (code, base) = sampler(false);
        let rom = rom_file(&code, false, &[]);
        // A press at every dot from M20 to the end of the samples.
        for t in 80..=4 * (base + 10 * 25) {
            let emu = run(&rom, &format!("{}:a:press", t), 1);
            let m = step_m(t);
            for j in 0..Blocks {
                let p1_m = base + 10 * j + 2;
                let if_m = base + 10 * j + 7;
                check(
                    ((p1_at(&emu, j) & 1) == 0) == (p1_m >= m),
                    &format!("press at dot {}: P1 read on M{} = ${}", t, p1_m, hex2(p1_at(&emu, j))),
                );
                check(
                    ((if_at(&emu, j) & 0x10) != 0) == (if_m >= m),
                    &format!("press at dot {}: IF read on M{} = ${}", t, if_m, hex2(if_at(&emu, j))),
                );
            }
        }
        // Release: A held from dot 0, so selecting the buttons at M8 is the edge
        // (cleared by the IF write); the release is a rising edge and raises nothing.
        for t in (80..=4 * (base + 10 * 25)).step_by(3) {
            let emu = run(&rom, &format!("0:a:press,{}:a:release", t), 1);
            let m = step_m(t);
            for j in 0..Blocks {
                let p1_m = base + 10 * j + 2;
                check(
                    ((p1_at(&emu, j) & 1) != 0) == (p1_m >= m),
                    &format!("release at dot {}: P1 read on M{}", t, p1_m),
                );
                check((if_at(&emu, j) & 0x10) == 0, &format!("release at dot {} raised IF bit 4", t));
            }
        }
    }

    println!("One event per 4-dot step, in list order; KEY+KEY is one event");
    {
        let (code, base) = sampler(false);
        let rom = rom_file(&code, false, &[]);
        let j = 20;
        let m = base + 10 * j + 2; // the P1 read of block j
        let tie = run(&rom, &format!("{}:a:press,{}:b:press", 4 * m, 4 * m), 1);
        check((p1_at(&tie, j) & 3) == 2, &format!("tied presses: A on M{}, B a step later", m));
        check((p1_at(&tie, j + 1) & 3) == 0, "tied presses: both by the next read");
        let both = run(&rom, &format!("{}:a+b:press", 4 * m), 1);
        check((p1_at(&both, j) & 3) == 0, "a+b lands on one M-cycle");
        // List order breaks the tie, not the key.
        let order = run(&rom, &format!("{}:b:press,{}:a:press", 4 * m, 4 * m), 1);
        check((p1_at(&order, j) & 3) == 1, "tied presses: B first when listed first");
        // A backlog drains one per step: three tied presses take M, M+1, M+2.
        let three = format!("{}:a:press,{}:b:press,{}:select:press", 4 * (m - 2), 4 * (m - 2), 4 * (m - 2));
        check((p1_at(&run(&rom, &three, 1), j) & 7) == 0, "a backlog of three by M+2");
        let late = format!("{}:a:press,{}:b:press,{}:select:press", 4 * (m - 1), 4 * (m - 1), 4 * (m - 1));
        check((p1_at(&run(&rom, &late, 1), j) & 7) == 4, "the third of three one step late");
        // A later-listed event due earlier is not held up by one not yet due.
        let ahead = run(&rom, &format!("{}:b:press,{}:a:press", 4 * m + 4, 4 * m), 1);
        check((p1_at(&ahead, j) & 3) == 2, "an event due earlier goes first");
    }

    println!("@op: applied on the M-cycle after the opcode fetch");
    {
        let (code, base) = sampler(true);
        let rom = rom_file(&code, false, &[]);
        // ld b,b is fetched on M19, so @40 is the same as a timed event at M20.
        let by_op = run(&rom, "@40:a:press", 1);
        let by_time = run(&rom, &format!("{}:a:press", 4 * 20), 1);
        let mut same = true;
        for j in 0..Blocks {
            if p1_at(&by_op, j) != p1_at(&by_time, j) || if_at(&by_op, j) != if_at(&by_time, j) {
                same = false;
            }
        }
        check(same, "@40 matches a press at dot 80");
        check(
            timed_inputs_left() == 0 && (p1_at(&by_time, 0) & 1) == 0 && base == 20,
            "the first sample after ld b,b sees the press",
        );
        let rom2 = rom_file(&sampler(false).0, false, &[]);
        let _ = run(&rom2, "@40:a:press", 1);
        check(timed_inputs_left() == 1, "an opcode that never runs leaves its event pending");
    }

    println!("Across frame boundaries (counting loop)");
    {
        let rom = rom_file(&counter_code(&[]), false, &[]);
        for f in [1isize, 2, 5] {
            for k in (-400isize..=400).step_by(7) {
                let t = f * 70224 + k;
                let emu = run(&rom, &format!("{}:a:press", t), f + 2);
                let m = step_m(t);
                let want = (m - 16 + 8) / 9 + 1;
                check(
                    count_of(&emu) == want,
                    &format!("press at dot {}: {} iterations, want {}", t, count_of(&emu), want),
                );
            }
        }
    }

    println!("Double speed: 2 dots per M-cycle after a KEY1 switch");
    {
        // 3E 01 E0 4D 10 00: KEY1 = 1; stop -> double speed; then the counting loop.
        let rom = rom_file(&counter_code(&[0x3E, 0x01, 0xE0, 0x4D, 0x10, 0x00]), true, &[]);
        let mut prev: isize = -1;
        for k in (0isize..=36 * 6).step_by(4) {
            let t = 3 * 70224 + k;
            let emu = run(&rom, &format!("{}:a:press", t), 6);
            check(emu.memory.current_speed == 1, "the switch ran");
            let n = count_of(&emu);
            if prev >= 0 {
                check((0..=1).contains(&(n - prev)), "4 dots move the count by at most one");
            }
            prev = n;
        }
        let a = count_of(&run(&rom, &format!("{}:a:press", 3 * 70224), 6));
        let b = count_of(&run(&rom, &format!("{}:a:press", 3 * 70224 + 36), 6));
        let c = count_of(&run(&rom, &format!("{}:a:press", 3 * 70224 + 36 * 5), 6));
        check(b - a == 2, &format!("36 dots = 18 M-cycles = 2 iterations ({} -> {})", a, b));
        check(c - a == 10, &format!("180 dots = 10 iterations ({} -> {})", a, c));
        // Booked before the switch and carried through its rescale.
        let d = count_of(&run(&rom, "100000:a:press", 6));
        let e = count_of(&run(&rom, "100036:a:press", 6));
        check(e - d == 2, "an event booked before the switch keeps real time");
    }

    // ---------------------------------------------------------------------------
    // 3. Idle poll loop vs the same loop with a register change in it (which no
    //    idle skip can take): the exit time, read off TIMA at 4 M-cycles a tick,
    //    must agree for every press time. 3E 10 E0 00 (P1); E0 04 (DIV reset);
    //    3E 05 E0 07 (TAC = 262144 Hz); AF E0 05 (TIMA = 0);
    //    idle: F0 00 | CB 47 | 20 FA     busy: F0 00 | 1F | 1C | 38 FA   (8 M each)
    //    then F0 05 EA 00 C0 18 FE.
    println!("Idle-loop skip and HALT keep the event's M-cycle");
    {
        let head: Vec<isize> = vec![0x3E, 0x10, 0xE0, 0x00, 0xE0, 0x04, 0x3E, 0x05, 0xE0, 0x07, 0xAF, 0xE0, 0x05];
        let tail: Vec<isize> = vec![0xF0, 0x05, 0xEA, 0x00, 0xC0, 0x18, 0xFE];
        let idle =
            rom_file(&[head.clone(), vec![0xF0, 0x00, 0xCB, 0x47, 0x20, 0xFA], tail.clone()].concat(), false, &[]);
        let busy =
            rom_file(&[head.clone(), vec![0xF0, 0x00, 0x1F, 0x1C, 0x38, 0xFA], tail.clone()].concat(), false, &[]);
        for k in (-1500isize..=1500).step_by(11) {
            let t = 70224 + k;
            let a = wram(&run(&idle, &format!("{}:a:press", t), 3), 0xC000);
            let b = wram(&run(&busy, &format!("{}:a:press", t), 3), 0xC000);
            check(a == b, &format!("press at dot {}: idle loop TIMA ${}, busy loop ${}", t, hex2(a), hex2(b)));
        }
        // HALT with IE = joypad: the handler reads TIMA. 3E 10 E0 00; AF E0 0F;
        // 3E 10 E0 FF (IE); E0 04; 3E 05 E0 07; AF E0 05; FB 76 00 18 FE.
        let halt = rom_file(
            &[
                0x3E, 0x10, 0xE0, 0x00, 0xAF, 0xE0, 0x0F, 0x3E, 0x10, 0xE0, 0xFF, 0xE0, 0x04, 0x3E, 0x05, 0xE0, 0x07,
                0xAF, 0xE0, 0x05, 0xFB, 0x76, 0x00, 0x18, 0xFE,
            ],
            false,
            &tail,
        );
        let mut prev: isize = -1;
        let mut steps: isize = 0;
        for k in (0isize..=4 * 400).step_by(4) {
            let t = 70224 + k;
            let v = wram(&run(&halt, &format!("{}:a:press", t), 3), 0xC000);
            if prev >= 0 {
                let d = (v - prev + 256) % 256;
                check((0..=1).contains(&d), &format!("HALT wake at dot {} moved TIMA by {}", t, d));
                steps += d;
            }
            prev = v;
        }
        check(steps == 100, &format!("HALT: 400 M-cycles of press time = 100 TIMA ticks ({})", steps));
    }

    // ---------------------------------------------------------------------------
    // 4. STOP: the scheduler stands still, the input clock does not.
    //    3E 10 E0 00 (P1); AF E0 0F E0 FF (IF = IE = 0); 10 00 (stop);
    //    3E 01 EA 00 C0 (marker); 21 10 C0 (hl); then sampling blocks of P1 only:
    //    F0 00 22 (5 M).
    println!("STOP mode");
    {
        let mut code: Vec<isize> = vec![
            0x3E, 0x10, 0xE0, 0x00, 0xAF, 0xE0, 0x0F, 0xE0, 0xFF, 0x10, 0x00, 0x3E, 0x01, 0xEA, 0x00, 0xC0, 0x21, 0x10,
            0xC0,
        ];
        for _ in 0..200 {
            code.extend_from_slice(&[0xF0, 0x00, 0x22]);
        }
        code.extend_from_slice(&[0x18, 0xFE]);
        let rom = rom_file(&code, false, &[]);
        let idle = run(&rom, "", 4);
        check(idle.cpu.stopped && wram(&idle, 0xC000) != 1, "STOP waits without a press");
        check(wram(&run(&rom, "100000:a:press", 4), 0xC000) == 1, "a press ends STOP");
        // After the wake (and its 2^17-clock restart, stop_mode_exit) the clock runs
        // on: a release swept in 4-dot steps moves the first released sample by one
        // every 5 M-cycles.
        let mut idx: Vec<isize> = Vec::new();
        for k in (0isize..=4 * 5 * 40).step_by(4) {
            let emu = run(&rom, &format!("100000:a:press,{}:a:release", 100000 + 131072 + 2000 + k), 4);
            idx.push(first_released(&emu));
        }
        check(idx[0] > 0, &format!("the release lands inside the samples ({})", idx[0]));
        for i in 5..idx.len() {
            check(idx[i] == idx[i - 5] + 1, &format!("STOP release step {}: {} -> {}", i, idx[i - 5], idx[i]));
        }
    }

    println!("Parsing");
    {
        let evs = parse_timed_inputs("0:a:press, 131072:a:released,@49:up+down:release").unwrap();
        check(
            evs.len() == 3
                && evs[0].at == 0
                && evs[0].down
                && evs[1].at == 131072
                && !evs[1].down
                && evs[2].op == 0x49
                && evs[2].keys.len() == 2,
            "three events parsed",
        );
        let mut bad = 0;
        for s in ["1:a", "x:a:press", "1:q:press", "1:a:hold", "@100:a:press"] {
            match parse_timed_inputs(s) {
                Ok(_) => {}
                Err(_) => bad += 1,
            }
        }
        check(bad == 5, &format!("malformed items are refused ({}/5)", bad));
    }

    rom_files.with_borrow(|fs| {
        for f in fs.iter() {
            let _ = std::fs::remove_file(f);
        }
    });
    if failures.get() > 0 {
        println!("FAILED: {} of {} checks", failures.get(), checks.get());
        std::process::exit(1);
    }
    println!("all {} checks passed", checks.get());
}
