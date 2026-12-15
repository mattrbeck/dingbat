//! A timer interrupt raised just before a preemptible DMA burst is still
//! taken (tests/roms/irqburst.s). Run from the repo root.
//!
//! The check recognising a timer interrupt can be drained inside a DMA burst
//! that a higher-priority channel could preempt; check_interrupts then
//! leaves the recognition to the burst's end (dma.rs run_pending). For a
//! raise from before the burst that end booked nothing, so the interrupt
//! sat pending with IME, CPSR.I and IE open and every later raise rode with
//! it (docs/dev/playtest-bugs.md §100, Famicom Mini Nazo no Murasamejou). The
//! ROM walks a timer 0 overflow one cycle a line across an H-blank DMA3 burst
//! made preemptible by an armed DMA0, and counts the interrupts it takes.
//! Every overflow must be taken, each soon after it: the latency bound is
//! the BIOS's dispatch plus one four-word burst, not a recorded value.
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
        result = result | ((emu.read_byte(a + k) as u32) << (8 * k));
    }
    result
}

fn run(failures: &mut isize, label: &str, waitloop: bool) {
    let mut emu = new_gba("", Rom, false, true, false).expect("new_gba");
    emu.post_init().expect("post_init");
    emu.cpu.attempt_waitloop_detection = waitloop;
    emu.storage.save_path = String::new();
    emu.step_frame(); // the ROM's setup; the timer starts in it
    let start = word(&mut emu, 0x02000000);
    let t0 = emu.rebased + emu.scheduler.cycles as i64;
    for _ in 1..=Frames {
        emu.step_frame();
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
