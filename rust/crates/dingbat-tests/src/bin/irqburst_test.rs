//! A timer interrupt raised just before a preemptible DMA burst is still
//! taken (tests/roms/irqburst.s). Port of tests/irqburst_test.nim; see there.
//! Run from the repo root.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;

const Rom: &str = "tests/roms/irqburst.gba";
const Period: isize = 1231; // the ROM's TM0 period, in cycles
const Reload: isize = 0x10000 - Period;
const Frames: isize = 30; // 6840 overflows; every phase of the line ~5 times
const MaxLatency: isize = 160; // cycles from overflow to the handler's TM0 read

fn word(emu: &mut Gba, a: u32) -> u32 {
    let mut result = 0u32;
    for k in 0u32..=3 {
        result = result | ((read_byte(emu, a + k) as u32) << (8 * k));
    }
    result
}

fn run(failures: &mut isize, label: &str, waitloop: bool) {
    let mut emu = new_gba("", Rom, false, true, false).expect("new_gba");
    post_init(&mut emu).expect("post_init");
    emu.cpu.attempt_waitloop_detection = waitloop;
    emu.storage.save_path = String::new();
    step_frame(&mut emu); // the ROM's setup; the timer starts in it
    let start = word(&mut emu, 0x02000000);
    let t0 = emu.rebased + emu.scheduler.cycles as i64;
    for _ in 1..=Frames {
        step_frame(&mut emu);
    }
    let taken = (word(&mut emu, 0x02000000) - start) as isize;
    let elapsed = emu.rebased + emu.scheduler.cycles as i64 - t0;
    let overflows = (elapsed / Period as i64) as isize;
    let latency = word(&mut emu, 0x02000004) as isize - Reload;
    let mut bad = false;
    if (taken - overflows).abs() > 1 {
        bad = true;
        println!("  FAIL {}: {} interrupts taken for {} timer overflows", label, taken, overflows);
    }
    if latency < 0 || latency > MaxLatency {
        bad = true;
        println!(
            "  FAIL {}: an interrupt was taken {} cycles after its overflow (at most {})",
            label, latency, MaxLatency
        );
    }
    if bad {
        *failures += 1;
    } else {
        println!("{}: {} interrupts for {} overflows, the latest {} cycles", label, taken, overflows, latency);
    }
}

fn main() {
    let mut failures = 0isize;
    run(&mut failures, "waitloop skipping on", true);
    run(&mut failures, "waitloop skipping off", false);

    if failures == 0 {
        println!("EVERY TIMER INTERRUPT TAKEN AROUND THE DMA BURSTS");
    } else {
        println!("{} FAILURES", failures);
        std::process::exit(1);
    }
}
