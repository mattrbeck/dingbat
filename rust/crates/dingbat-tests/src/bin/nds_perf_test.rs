// DS speed-ups that must not change anything (docs/nds/perf.md): idle-loop
// skipping (arm/cpu.nim loop_edge, nds.nim quiet) and 3D frame reuse
// (gpu3d.nim render_frame). Each ROM runs on two machines, one with both
// on and one with both off; the whole machine state (the save-state
// payload), both screens and the sound must agree, and the fast machine
// must actually have skipped. Plus save states taken while skipping, odd
// run_until steps, and texture changes behind a reused frame.
//
// Test ROMs come from ${DINGBAT_NDS_ROMS:-~/.cache/dingbat-nds/roms}
// (tests/nds/README.md); BIOS dumps from $DINGBAT_NDS_BIOS when set (the HLE
// BIOS otherwise). A missing ROM skips its case.
//
// Port of tests/nds_perf_test.nim.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::rtc_calendar::to_calendar_seconds;
use dingbat_core::nds::*;
use std::cell::Cell;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        failures.with(|c| c.set(c.get() + 1));
    }
}

/// os.`/` (joinPath) for the paths used here.
fn join(head: &str, tail: &str) -> String {
    if head.len() == 0 {
        tail.to_string()
    } else if head.ends_with('/') {
        format!("{}{}", head, tail)
    } else {
        format!("{}/{}", head, tail)
    }
}

fn file_exists(p: &str) -> bool {
    std::path::Path::new(p).is_file()
}

fn rom_dir() -> String {
    match std::env::var("DINGBAT_NDS_ROMS") {
        Ok(v) if v.len() > 0 => v,
        _ => {
            let home = std::env::var("HOME").unwrap_or_default();
            join(&join(&home, ""), ".cache/dingbat-nds/roms")
        }
    }
}

fn bios_dir() -> String {
    std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default()
}

fn file(p: &str) -> Vec<u8> {
    if p.len() == 0 || !file_exists(p) {
        Vec::new()
    } else {
        std::fs::read(p).unwrap_or_else(|e| {
            eprintln!("Error: unhandled exception: {} [IOError]", e);
            std::process::exit(1)
        })
    }
}

fn machine(rom: &str, skip: bool) -> Box<Nds> {
    let b = bios_dir();
    let mut result = nds::new_nds(
        file(rom),
        file(&join(&b, "bios9.bin")),
        file(&join(&b, "bios7.bin")),
        file(&join(&b, "firmware.bin")),
        false,
        nbDirect,
    );
    rtc::set_fixed_clock(&mut result.rtc, &mut result.sched, to_calendar_seconds(2004, 1, 1, 0, 0, 0));
    result.arm9.wl_on = skip;
    result.arm7.wl_on = skip;
    result.gpu3d.reuse_on = skip;
    result.gpu.engine_a.lc_on = skip;
    result.gpu.engine_b.lc_on = skip;
    result.long_on = skip;
    result
}

fn screens_equal(a: &Nds, b: &Nds) -> bool {
    a.gpu.top == b.gpu.top && a.gpu.bottom == b.gpu.bottom
}

fn first_diff(a: &[u8], b: &[u8]) -> isize {
    for i in 0..a.len().min(b.len()) {
        if a[i] != b[i] {
            return i as isize;
        }
    }
    if a.len() != b.len() { a.len().min(b.len()) as isize } else { -1 }
}

fn state_payload(n: &mut Nds) -> Vec<u8> {
    savestate::state_payload(n, false)
}

fn state_bytes(n: &mut Nds) -> Vec<u8> {
    savestate::state_bytes(n, false)
}

/// Runs `rom` skip-on and skip-off frame by frame; returns the fast machine
/// (None when the ROM is missing).
fn compare_runs(name: &str, rom: &str, frames: isize, every: isize, keys: &[(isize, NdsButton)]) -> Option<Box<Nds>> {
    if !file_exists(rom) {
        println!("  [SKIP] {}: {} not found", name, rom);
        return None;
    }
    let mut a = machine(rom, true);
    let mut b = machine(rom, false);
    let (mut same_state, mut same_screens, mut same_audio) = (true, true, true);
    let mut where_ = String::new();
    for f in 0..frames {
        for &(at, k) in keys {
            if f == at {
                nds::set_button(&mut a, k, true);
                nds::set_button(&mut b, k, true);
            }
            if f == at + 3 {
                nds::set_button(&mut a, k, false);
                nds::set_button(&mut b, k, false);
            }
        }
        nds::run_frame(&mut a);
        nds::run_frame(&mut b);
        if same_screens && !screens_equal(&a, &b) {
            same_screens = false;
            where_.push_str(&format!(" screens@{}", f));
        }
        if same_audio && spu::take_samples(&mut a.spu) != spu::take_samples(&mut b.spu) {
            same_audio = false;
            where_.push_str(&format!(" audio@{}", f));
        }
        if same_state && (f % every == every - 1 || f == frames - 1) {
            let sa = state_payload(&mut a);
            let sb = state_payload(&mut b);
            if sa != sb {
                same_state = false;
                where_.push_str(&format!(" state@{} byte {}", f, first_diff(&sa, &sb)));
            }
        }
    }
    check(
        same_state && same_screens && same_audio,
        &format!("{}: {} frames, skipping on == off (state, screens, sound)", name, frames),
        &where_,
    );
    Some(a)
}

fn pct(n: &Nds, cycles: i64) -> String {
    format!("{:.1}%", 100.0 * cycles as f64 / n.sched.now.max(1) as f64)
}

// ---- long slices ----

/// A header plus two "b ." loops: ARM9 at 0x02000000, ARM7 at 0x037F8000.
fn tiny_rom() -> Vec<u8> {
    let mut result = vec![0u8; 0x400];
    fn w32(r: &mut Vec<u8>, o: usize, v: u32) {
        for i in 0..=3 {
            r[o + i] = (v >> (8 * i)) as u8;
        }
    }
    w32(&mut result, 0x20, 0x200);
    w32(&mut result, 0x24, 0x0200_0000);
    w32(&mut result, 0x28, 0x0200_0000);
    w32(&mut result, 0x2C, 4);
    w32(&mut result, 0x30, 0x300);
    w32(&mut result, 0x34, 0x037F_8000);
    w32(&mut result, 0x38, 0x037F_8000);
    w32(&mut result, 0x3C, 4);
    w32(&mut result, 0x200, 0xEAFF_FFFEu32);
    w32(&mut result, 0x300, 0xEAFF_FFFEu32);
    result
}

const LOOP: [u32; 2] = [0xE251_1001u32, 0x1AFF_FFFDu32]; // SUBS r1, r1, #1; BNE back
const IO: u32 = 0xE3A0_0301u32; // MOV r0, #0x04000000
const ACK_HANDLER: [u32; 9] = [
    IO,
    0xE280_0C02u32,
    0xE280_0014u32, // r0 = IF
    0xE3A0_1801u32,
    0xE580_1000u32, // IF = bit 16 (IPC sync)
    0xE3A0_1008u32,
    0xE580_1000u32, // IF = bit 3 (timer 0)
    0xE285_5001u32,
    0xE12F_FF1Eu32, // r5 += 1; BX LR
];

fn w7_32(n: &mut Nds, a: u32, v: u32) {
    <Arm7Bus as ArmBus>::write32(n, a, v)
}

fn w9_32(n: &mut Nds, a: u32, v: u32) {
    <Arm9Bus as ArmBus>::write32(n, a, v)
}

/// The running CPU (ARM9 or ARM7) runs MOV r1, #passes; LOOP; `body`;
/// then MOV r1, #200; LOOP; B . -- the other is halted.
fn long_case(name: &str, runner9: bool, body: &[u32], setup: fn(&mut Nds)) {
    let mut same = true;
    let mut where_ = String::new();
    for passes in 1u32..=40 {
        let mut ms: Vec<Box<Nds>> = Vec::new();
        for k in 0..=1 {
            let mut n = nds::new_nds(tiny_rom(), Vec::new(), Vec::new(), Vec::new(), false, nbDirect);
            rtc::set_fixed_clock(&mut n.rtc, &mut n.sched, to_calendar_seconds(2004, 1, 1, 0, 0, 0));
            n.arm9.wl_on = k == 0;
            n.arm7.wl_on = k == 0;
            n.long_on = k == 0;
            let code = if runner9 { 0x0210_0000u32 } else { 0x0380_1000u32 };
            let mut prog: Vec<u32> = vec![0xE3A0_1000u32 | passes];
            prog.extend_from_slice(&LOOP);
            prog.extend_from_slice(body);
            prog.push(0xE3A0_10C8u32);
            prog.extend_from_slice(&LOOP);
            prog.push(0xEAFF_FFFEu32);
            for (i, &w) in prog.iter().enumerate() {
                w7_32(&mut n, code + (4 * i) as u32, w);
            }
            for (i, &w) in ACK_HANDLER.iter().enumerate() {
                w7_32(&mut n, 0x0210_1000u32 + (4 * i) as u32, w); // ARM9's handler
                w7_32(&mut n, 0x0380_2000u32 + (4 * i) as u32, w); // ARM7's
            }
            w9_32(&mut n, 0x0080_3FFCu32, 0x0210_1000u32); // DTCM + 3FFCh
            w7_32(&mut n, 0x0380_FFFCu32, 0x0380_2000u32);
            for c in [&mut n.irq9, &mut n.irq7] {
                c.ime = 1;
                c.ie = 0;
                c.iff = 0;
            }
            if runner9 {
                cpu::set_cpsr(&mut n.arm9, 0x1F);
                n.arm9.next_pc = code;
                cpu::set_cpsr(&mut n.arm7, 0x1F);
                n.arm7.halted = true;
            } else {
                cpu::set_cpsr(&mut n.arm7, 0x1F);
                n.arm7.next_pc = code;
                cpu::set_cpsr(&mut n.arm9, 0x1F);
                n.arm9.halted = true;
            }
            setup(&mut n);
            for _ in 0..3 {
                let t = n.sched.now + 7000;
                nds::run_until(&mut n, t);
            }
            ms.push(n);
        }
        let s0 = state_payload(&mut ms[0]);
        let s1 = state_payload(&mut ms[1]);
        if s0 != s1 {
            same = false;
            where_.push_str(&format!(" {}", passes));
        }
    }
    check(same, &format!("{}: long slices give the step loop's state", name), &format!("differs after{}", where_));
}

// IPCSYNC bit 13 to the other CPU, whose IPCSYNC bit 14 and IE bit 16 are on
const SYNC_IRQ: [u32; 4] = [IO, 0xE280_0E18u32, 0xE3A0_2A02u32, 0xE580_2000u32];
// timer 0, reload FFF0h, enabled with its IRQ: an event booked mid-run
const TIMER: [u32; 6] = [IO, 0xE280_0C01u32, 0xE3A0_18C0u32, 0xE381_1CFFu32, 0xE381_10F0u32, 0xE580_1000u32];

// DMA0 (r3 SAD, r4 DAD, r5 CNT): 400 words, fixed destination, into TM0CNT:
// the timer is booked and the DMA holds the CPU past the next event, so the
// run ends at the access that booked it (its `attn` never looked at)
fn dma_setup(n: &mut Nds, cpu9: bool) {
    for i in 0u32..400 {
        w7_32(n, 0x0220_0000u32 + 4 * i, 0x00C0_FFF0u32);
    }
    let r = if cpu9 { &mut n.arm9.r } else { &mut n.arm7.r };
    r[3] = 0x0220_0000u32;
    r[4] = 0x0400_0100u32;
    r[5] = 0x8440_0000u32 | 400;
    if cpu9 {
        n.irq9.ie = 8;
    } else {
        n.irq7.ie = 8;
    }
}
const DMA: [u32; 3] = [IO, 0xE280_00B0u32, 0xE880_0038u32];

// ---- passable events ----

/// The ARM9 runs `code9` at 0x02100000, the ARM7 `code7` at 0x03801000
/// (each with r3 = 0x02180000, a RAM word); skipping on and off, the
/// state compared every frame.
fn pass_case(name: &str, code9: &[u32], code7: &[u32], setup: fn(&mut Nds), frames: isize) {
    let mut ms: Vec<Box<Nds>> = Vec::new();
    for k in 0..=1 {
        let mut n = nds::new_nds(tiny_rom(), Vec::new(), Vec::new(), Vec::new(), false, nbDirect);
        rtc::set_fixed_clock(&mut n.rtc, &mut n.sched, to_calendar_seconds(2004, 1, 1, 0, 0, 0));
        n.arm9.wl_on = k == 0;
        n.arm7.wl_on = k == 0;
        n.long_on = k == 0;
        for (i, &w) in code9.iter().enumerate() {
            w7_32(&mut n, 0x0210_0000u32 + (4 * i) as u32, w);
        }
        for (i, &w) in code7.iter().enumerate() {
            w7_32(&mut n, 0x0380_1000u32 + (4 * i) as u32, w);
        }
        for (i, &w) in ACK_HANDLER.iter().enumerate() {
            w7_32(&mut n, 0x0210_1000u32 + (4 * i) as u32, w);
            w7_32(&mut n, 0x0380_2000u32 + (4 * i) as u32, w);
        }
        w9_32(&mut n, 0x0080_3FFCu32, 0x0210_1000u32);
        w7_32(&mut n, 0x0380_FFFCu32, 0x0380_2000u32);
        for c in [&mut n.irq9, &mut n.irq7] {
            c.ime = 1;
            c.ie = 0;
            c.iff = 0;
        }
        cpu::set_cpsr(&mut n.arm9, 0x1F);
        n.arm9.next_pc = 0x0210_0000u32;
        n.arm9.r[3] = 0x0218_0000u32;
        cpu::set_cpsr(&mut n.arm7, 0x1F);
        n.arm7.next_pc = 0x0380_1000u32;
        n.arm7.r[3] = 0x0218_0000u32;
        n.arm9.halted = code9.len() == 0;
        n.arm7.halted = code7.len() == 0;
        setup(&mut n);
        ms.push(n);
    }
    let mut same = true;
    let mut at: isize = -1;
    for f in 0..frames {
        nds::run_frame(&mut ms[0]);
        nds::run_frame(&mut ms[1]);
        if same {
            let s0 = state_payload(&mut ms[0]);
            let s1 = state_payload(&mut ms[1]);
            if s0 != s1 {
                same = false;
                at = f;
            }
        }
    }
    check(same, name, &format!("differs at frame {}", at));
    check(ms[0].arm9.wl_skipped + ms[0].arm7.wl_skipped > 0, &format!("{}: the fast machine skipped", name), "");
}

// loop: LDR r1, [r3]; CMP r1, #0; BEQ loop  (a RAM word nothing sets)
const RAM_WAIT: [u32; 3] = [0xE593_1000u32, 0xE351_0000u32, 0x0AFF_FFFCu32];
// r2 = 100; wait: until VCOUNT == r2 (a steady register: its reads bump
// no epoch); then r6 += timer 0's counter (when it saw the line), r2 += 1,
// back to 100 after 189
const VCOUNT_WAIT: [u32; 12] = [
    IO,
    0xE3A0_2064u32,
    0xE1D0_10B6u32,
    0xE151_0002u32,
    0x1AFF_FFFCu32, // wait: LDRH VCOUNT; CMP; BNE
    0xE280_4C01u32,
    0xE1D4_50B0u32,
    0xE086_6005u32, // r6 += TM0CNT_L
    0xE282_2001u32,
    0xE352_00BEu32,
    0x03A0_2064u32, // r2 += 1; == 190: 100
    0xEAFF_FFF5u32, // B wait
];

fn timer0_on(n: &mut Nds, arm9: bool) {
    if arm9 {
        w9_32(n, 0x0400_0100u32, 0x0080_0000u32);
    } else {
        w7_32(n, 0x0400_0100u32, 0x0080_0000u32);
    }
}

// the ARM9 spins on RAM; a timer IRQ, which leaves the loop proven, runs a
// handler that wakes the halted ARM7 (IPCSYNC): the interrupt is work, so
// the machine is not quiet (nds.nim quiet) and the wake lands in its step
const WAKE_HANDLER: [u32; 9] = [
    IO,
    0xE3A0_1A02u32,
    0xE580_1180u32, // IPCSYNC: IRQ to the ARM7
    0xE280_0C02u32,
    0xE280_0014u32,
    0xE3A0_1008u32,
    0xE580_1000u32, // IF = timer 0
    0xE285_5001u32,
    0xE12F_FF1Eu32, // r5 += 1; BX LR
];
const WOKEN_HANDLER: [u32; 9] = [
    IO,
    0xE280_4C01u32,
    0xE1D4_50B0u32,
    0xE086_6005u32, // r6 += TM0CNT_L
    0xE280_0C02u32,
    0xE280_0014u32,
    0xE3A0_1801u32,
    0xE580_1000u32, // IF = IPC sync
    0xE12F_FF1Eu32,
];
const HALT_LOOP: [u32; 5] = [
    IO,
    0xE280_0C03u32,
    0xE3A0_1080u32, // r0 = HALTCNT - 1, r1 = halt
    0xE5C0_1001u32,
    0xEAFF_FFFDu32, // loop: STRB r1, [r0, #1]; B loop
];

fn main() {
    let rom_dir = rom_dir();

    println!("== idle-loop skipping");

    {
        // fb_both: both CPUs end in `B .`; the frames go on being drawn
        let n = compare_runs("fb_both", &join(&rom_dir, "fb_both.nds"), 120, 10, &[]);
        if let Some(n) = n {
            check(
                n.arm9.wl_skipped > n.sched.now / 2 && n.arm7.wl_skipped > n.sched.now / 2,
                "fb_both: most of both CPUs' time skipped",
                &format!("arm9 {}, arm7 {}", pct(&n, n.arm9.wl_skipped), pct(&n, n.arm7.wl_skipped)),
            );
        }
    }

    {
        // snd_tone: sound running from timers and the SPU while the CPUs spin
        let n = compare_runs("snd_tone", &join(&rom_dir, "snd_tone.nds"), 120, 10, &[]);
        if let Some(n) = n {
            check(
                n.arm9.wl_skipped > 0 || n.arm7.wl_skipped > 0,
                "snd_tone: some time skipped",
                &format!("arm9 {}, arm7 {}", pct(&n, n.arm9.wl_skipped), pct(&n, n.arm7.wl_skipped)),
            );
        }
    }

    // libnds programs (halting and polling, IRQs, IPC, the console), the CPU
    // test ROMs (loops of every shape) and the peripheral suite (timers, SPI and
    // RTC busy flags polled)
    for (name, path, frames) in [
        ("hello_world", "homebrew-ex/hello_world.nds", 120),
        ("pxi", "homebrew-ex/pxi.nds", 120),
        ("timercallback", "homebrew-ex/timercallback.nds", 120),
        ("armwrestler", "armwrestler.nds", 120),
        ("arm7wrestler", "arm7wrestler.nds", 120),
        ("periph_suite", "periph_suite.nds", 240),
        ("snd_suite", "snd_suite.nds", 240),
        // render registers changed mid-frame and inside V-blank: frame reuse
        // must see the per-line re-renders (docs/nds/accuracy.md)
        ("3d_render_timing", "3d/3d_render_timing.nds", 380),
        // exits through the power manager: the machine stops, screens black
        ("colecods power-off", "homebrew/colecods.nds", 30),
    ] {
        let _ = compare_runs(name, &join(&rom_dir, path), frames, 10, &[]);
    }

    {
        // keys pressed mid-run: a loop polling KEYINPUT must see them on time
        let _ = compare_runs(
            "keyboard_async + keys",
            &join(&rom_dir, "homebrew-ex/keyboard_async.nds"),
            180,
            10,
            &[(40, nbA), (70, nbDown), (100, nbStart)],
        );
    }

    {
        // odd run_until steps land anywhere in a skipped stretch
        let rom = join(&rom_dir, "fb_both.nds");
        if file_exists(&rom) {
            let mut a = machine(&rom, true);
            let mut b = machine(&rom, false);
            let mut ok = true;
            for i in 0..3000 {
                let t = a.sched.now + 61 + (i % 7) as i64 * 997;
                nds::run_until(&mut a, t);
                nds::run_until(&mut b, t);
                if i % 250 == 0 && state_payload(&mut a) != state_payload(&mut b) {
                    ok = false;
                }
            }
            let cond = ok && state_payload(&mut a) == state_payload(&mut b);
            check(cond, "fb_both: odd run_until steps, skipping on == off", "");
        }
    }

    {
        // a state saved while a loop is being skipped loads into a fresh machine
        // that goes on exactly as the one that saved it (nothing hidden is lost)
        let rom = join(&rom_dir, "fb_both.nds");
        if file_exists(&rom) {
            let mut a = machine(&rom, true);
            for _ in 0..30 {
                nds::run_frame(&mut a);
            }
            let t = a.sched.now + 500_017;
            nds::run_until(&mut a, t);
            let st = state_bytes(&mut a);
            let mut c = machine(&rom, true);
            check(savestate::load_state_bytes(&mut c, &st), "fb_both: state taken mid-skip loads", "");
            for _ in 0..30 {
                nds::run_frame(&mut a);
                nds::run_frame(&mut c);
            }
            let cond = state_payload(&mut a) == state_payload(&mut c) && screens_equal(&a, &c);
            check(cond, "fb_both: the loaded machine runs on identically", "");
        }
    }

    println!("== 3D frame reuse");

    {
        let n = compare_runs("Textured_Cube", &join(&rom_dir, "homebrew-ex/Textured_Cube.nds"), 90, 10, &[]);
        if let Some(n) = n {
            check(n.gpu3d.reused > 30, "Textured_Cube: unchanged frames reused", &format!("{} reused", n.gpu3d.reused));
        }
    }

    for (name, path, frames) in [
        ("Simple_Tri", "homebrew-ex/Simple_Tri.nds", 60),
        ("3d_texfmt", "3d/3d_texfmt.nds", 60),
        ("3d_rearbitmap", "3d/3d_rearbitmap.nds", 60),
        ("3d_fog", "3d/3d_fog.nds", 60),
        ("disp_capture", "3d/disp_capture.nds", 60),
        ("3d_timing_rdlines", "3d/3d_timing_rdlines.nds", 60),
    ] {
        let _ = compare_runs(name, &join(&rom_dir, path), frames, 10, &[]);
    }

    {
        // a texture changed behind a reused frame: banks A-D taken to LCDC,
        // rewritten, given back to the texture slots (as games load textures);
        // the next frame must be drawn again, as with reuse off
        let rom = join(&rom_dir, "homebrew-ex/Textured_Cube.nds");
        if file_exists(&rom) {
            let mut a = machine(&rom, true);
            let mut b = machine(&rom, false);
            for _ in 0..40 {
                nds::run_frame(&mut a);
                nds::run_frame(&mut b);
            }
            let reused_before = a.gpu3d.reused;
            for n in [&mut *a, &mut *b] {
                let saved = <Arm9Bus as ArmBus>::read32(n, 0x0400_0240u32);
                w9_32(n, 0x0400_0240u32, 0x8080_8080u32); // A-D: LCDC
                for i in 0u32..0x8000 {
                    w9_32(n, 0x0680_0000u32 + i * 4, i * 0x0001_0001u32);
                }
                w9_32(n, 0x0400_0240u32, saved);
            }
            nds::run_frame(&mut a);
            nds::run_frame(&mut b);
            check(a.gpu3d.reused == reused_before, "Textured_Cube: a remap forces a fresh render", "");
            for _ in 0..5 {
                nds::run_frame(&mut a);
                nds::run_frame(&mut b);
            }
            let cond = state_payload(&mut a) == state_payload(&mut b) && screens_equal(&a, &b);
            check(cond, "Textured_Cube: rewritten textures, reuse on == off", "");
            // and a loaded state never reuses the frame the machine had before
            let st = state_bytes(&mut a);
            let mut c = machine(&rom, true);
            for _ in 0..3 {
                nds::run_frame(&mut c);
            }
            check(savestate::load_state_bytes(&mut c, &st), "Textured_Cube: state loads over a running machine", "");
            for _ in 0..10 {
                nds::run_frame(&mut a);
                nds::run_frame(&mut c);
            }
            let cond = state_payload(&mut a) == state_payload(&mut c) && screens_equal(&a, &c);
            check(cond, "Textured_Cube: the loaded machine draws what the saving one does", "");
        }
    }

    println!("== 2D line reuse");

    {
        let n = compare_runs("scrolling (lines)", &join(&rom_dir, "homebrew-ex/scrolling.nds"), 60, 10, &[]);
        if let Some(n) = n {
            check(
                n.gpu.engine_a.lc_reused + n.gpu.engine_b.lc_reused > 80 * 192,
                "scrolling: unchanged lines reused",
                &format!("{} + {} reused", n.gpu.engine_a.lc_reused, n.gpu.engine_b.lc_reused),
            );
        }
    }

    // scrolling, affine and rotscale BGs, sprites (affine, extended palettes),
    // windows (mid-frame and H-blank driven), bitmaps, 3D under 2D, capture
    for (name, path, frames) in [
        ("2d_text", "2d_text.nds", 60),
        ("2d_bitmap", "2d_bitmap.nds", 60),
        ("2d_sprites", "2d_sprites.nds", 60),
        ("window-basic", "window/window-basic.nds", 60),
        ("window-hblank", "window/window-hblank.nds", 60),
        ("window-midframe", "window/window-midframe.nds", 60),
        ("scrolling", "homebrew-ex/scrolling.nds", 120),
        ("rotation", "homebrew-ex/rotation.nds", 120),
        ("rotscale_text", "homebrew-ex/rotscale_text.nds", 120),
        ("sprite_rotate", "homebrew-ex/sprite_rotate.nds", 120),
        ("sprite_extended_palettes", "homebrew-ex/sprite_extended_palettes.nds", 60),
        ("animate_simple", "homebrew-ex/animate_simple.nds", 120),
        ("16bit_color_bmp", "homebrew-ex/16bit_color_bmp.nds", 60),
        ("2Dplus3D", "homebrew-ex/2Dplus3D.nds", 120),
        ("Mixed_Text_3D", "homebrew-ex/Mixed_Text_3D.nds", 120),
    ] {
        let _ = compare_runs(name, &join(&rom_dir, path), frames, 10, &[]);
    }

    {
        // memory changed behind reused lines, through the bus as a program (or
        // DMA) would: a palette entry of each engine, an OAM entry, a BG map entry
        // in VRAM, a remap; the next frame must equal the one drawn without reuse
        let rom = join(&rom_dir, "homebrew-ex/scrolling.nds");
        if file_exists(&rom) {
            let mut a = machine(&rom, true);
            let mut b = machine(&rom, false);
            for _ in 0..30 {
                nds::run_frame(&mut a);
                nds::run_frame(&mut b);
            }
            let mut same = true;
            let mut where_ = String::new();
            {
                let mut poke = |what: &str, f: &dyn Fn(&mut Nds)| {
                    for n in [&mut *a, &mut *b] {
                        f(n);
                    }
                    for _ in 0..2 {
                        nds::run_frame(&mut a);
                        nds::run_frame(&mut b);
                        if !screens_equal(&a, &b) && same {
                            same = false;
                            where_ = what.to_string();
                        }
                    }
                };
                poke("A palette", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0500_0002u32, 0x001F));
                poke("B palette", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0500_0402u32, 0x7C00));
                poke("B backdrop", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0500_0400u32, 0x03E0));
                poke("B OBJ setup", &|n| {
                    // bank I as B's OBJ VRAM, solid tiles, OBJs on
                    <Arm9Bus as ArmBus>::write8(n, 0x0400_0249u32, 0x82);
                    for i in 0u32..0x1000 {
                        <Arm9Bus as ArmBus>::write16(n, 0x0660_0000u32 + i * 2, 0x1111);
                    }
                    <Arm9Bus as ArmBus>::write16(n, 0x0500_0602u32, 0x03FF);
                    let v = (<Arm9Bus as ArmBus>::read16(n, 0x0400_1000u32) | 0x1000) as u16;
                    <Arm9Bus as ArmBus>::write16(n, 0x0400_1000u32, v);
                    w9_32(n, 0x0700_0400u32, 0x4000_0010u32); // 16x16 at (0, 16)
                    <Arm9Bus as ArmBus>::write16(n, 0x0700_0404u32, 0x0001);
                });
                // OAM alone changes from here on: the lines the OBJ leaves and enters
                poke("OBJ moved", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0700_0400u32, 0x0060));
                poke("OBJ grown", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0700_0402u32, 0x8000));
                poke("OBJ affine, double size", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0700_0400u32, 0x0330));
                poke("affine parameter", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0700_0406u32, 0x7FFF));
                poke("OBJ wraps past line 255", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0700_0400u32, 0x03F0));
                poke("OBJ hidden", &|n| <Arm9Bus as ArmBus>::write16(n, 0x0700_0400u32, 0x0200));
                poke("BG VRAM", &|n| {
                    for i in 0u32..0x800 {
                        <Arm9Bus as ArmBus>::write16(n, 0x0600_0000u32 + i * 2, (i * 7) as u16);
                    }
                    for i in 0u32..0x800 {
                        <Arm9Bus as ArmBus>::write16(n, 0x0620_0000u32 + i * 2, (i * 5) as u16);
                    }
                });
                poke("remap", &|n| {
                    let saved = <Arm9Bus as ArmBus>::read32(n, 0x0400_0240u32);
                    w9_32(n, 0x0400_0240u32, 0x8080_8080u32);
                    w9_32(n, 0x0400_0240u32, saved);
                });
            }
            for _ in 0..3 {
                nds::run_frame(&mut a);
                nds::run_frame(&mut b);
            }
            let cond = same && state_payload(&mut a) == state_payload(&mut b) && screens_equal(&a, &b);
            check(
                cond,
                "scrolling: palette, OAM and VRAM changed behind reused lines, reuse on == off",
                &format!("screens differ after the {} change", where_),
            );
            // a loaded state never reuses the lines the machine had before
            let st = state_bytes(&mut a);
            let mut c = machine(&rom, true);
            for _ in 0..3 {
                nds::run_frame(&mut c);
            }
            check(savestate::load_state_bytes(&mut c, &st), "scrolling: state loads over a running machine", "");
            for _ in 0..5 {
                nds::run_frame(&mut a);
                nds::run_frame(&mut c);
            }
            let cond = state_payload(&mut a) == state_payload(&mut c) && screens_equal(&a, &c);
            check(cond, "scrolling: the loaded machine draws what the saving one does", "");
        }
    }

    println!("== long slices");

    // nds.nim run_long / slice_cut: one CPU halted with no interrupt to wake
    // it, the other runs straight to the next event, stopping on the SLICE grid
    // when it wakes the halted one, books or moves an event, or puts the
    // machine to sleep. Small programs on both CPUs do each of those after a
    // loop of 1..40 passes (so the access falls at every point of a step) and
    // run with long slices on and off: the whole state must agree.

    long_case("ARM9 wakes the halted ARM7", true, &SYNC_IRQ, |n| {
        <Arm7Bus as ArmBus>::write16(n, 0x0400_0180u32, 0x4000);
        n.irq7.ie = 1u32 << 16;
    });
    long_case("ARM7 wakes the halted ARM9", false, &SYNC_IRQ, |n| {
        <Arm9Bus as ArmBus>::write16(n, 0x0400_0180u32, 0x4000);
        n.irq9.ie = 1u32 << 16;
    });
    long_case("ARM9 books a timer event", true, &TIMER, |n| n.irq9.ie = 8);
    long_case("ARM7 books a timer event", false, &TIMER, |n| n.irq7.ie = 8);
    // HALTCNT = sleep: the step loop stops at the end of that step
    long_case(
        "ARM7 goes to sleep",
        false,
        &[IO, 0xE280_0C03u32, 0xE280_0001u32, 0xE3A0_10C0u32, 0xE5C0_1000u32],
        |n| {},
    );
    long_case("ARM9 DMA books an event and stalls the CPU", true, &DMA, |n| dma_setup(n, true));
    long_case("ARM7 DMA books an event and stalls the CPU", false, &DMA, |n| dma_setup(n, false));

    println!("== passable events");

    // arm/cpu.nim loop_edge: events and frontend calls bump `ev_epoch`, which
    // only a loop that read a device must see; a loop polling RAM stays proven.
    // Each rule here, broken, lets the skipping machine run ahead of the one
    // that executes every pass. The CPU without code is halted with no
    // interrupt to wake it, so the one spinning runs straight to each event.

    pass_case("an ARM9 loop polling VCOUNT ends when the line changes", &VCOUNT_WAIT, &[], |n| timer0_on(n, true), 8);
    pass_case("an ARM7 loop polling VCOUNT ends when the line changes", &[], &VCOUNT_WAIT, |n| timer0_on(n, false), 8);
    // H-blank DMA, repeating, copying 4 unchanging words: memory stays the same,
    // but each transfer holds the bus (dma_stall) for less than a pass of
    // repeats would take
    pass_case(
        "a RAM loop held by H-blank DMA keeps its timing",
        &RAM_WAIT,
        &[],
        |n| {
            w9_32(n, 0x0400_00B0u32, 0x0220_0000u32);
            w9_32(n, 0x0400_00B4u32, 0x0221_0000u32);
            w9_32(n, 0x0400_00B8u32, 0x9600_0004u32);
        },
        8,
    );
    pass_case(
        "an interrupt taken in a RAM loop is work",
        &RAM_WAIT,
        &HALT_LOOP,
        |n| {
            for (i, &w) in WAKE_HANDLER.iter().enumerate() {
                w7_32(n, 0x0210_1000u32 + (4 * i) as u32, w);
            }
            for (i, &w) in WOKEN_HANDLER.iter().enumerate() {
                // the ARM7 notes when it woke
                w7_32(n, 0x0380_2000u32 + (4 * i) as u32, w);
            }
            timer0_on(n, false);
            n.irq9.ie = 8;
            n.irq7.ie = 1u32 << 16;
            <Arm7Bus as ArmBus>::write16(n, 0x0400_0180u32, 0x4000); // ARM7 IPC IRQ on
            w9_32(n, 0x0400_0100u32, 0x00C0_C000u32); // timer 0, IRQ
        },
        8,
    );

    {
        // a state loaded over a machine spinning in a proven RAM loop: the loaded
        // memory differs, so the proof must not survive the load (after_load)
        fn spin_machine() -> Box<Nds> {
            let mut result = nds::new_nds(tiny_rom(), Vec::new(), Vec::new(), Vec::new(), false, nbDirect);
            rtc::set_fixed_clock(&mut result.rtc, &mut result.sched, to_calendar_seconds(2004, 1, 1, 0, 0, 0));
            let mut prog: Vec<u32> = RAM_WAIT.to_vec();
            prog.extend_from_slice(&[0xE3A0_2005u32, 0xE583_2004u32, 0xEAFF_FFFEu32]);
            for (i, &w) in prog.iter().enumerate() {
                w7_32(&mut result, 0x0210_0000u32 + (4 * i) as u32, w); // then [r3+4] = 5
            }
            cpu::set_cpsr(&mut result.arm9, 0x1F);
            result.arm9.next_pc = 0x0210_0000u32;
            result.arm9.r[3] = 0x0218_0000u32;
            result
        }
        let mut a = spin_machine();
        for _ in 0..3 {
            nds::run_frame(&mut a);
        }
        check(cpu::idle_now::<Arm9Bus>(&mut a), "the loop is proven", "");
        let mut c = spin_machine();
        let sa = state_bytes(&mut a);
        check(savestate::load_state_bytes(&mut c, &sa), "state loads", "");
        c.main_ram[0x18_0000] = 1; // the flag, set behind the CPU's back
        let s1 = state_bytes(&mut c);
        let mut d = spin_machine();
        let cond = savestate::load_state_bytes(&mut a, &s1) && savestate::load_state_bytes(&mut d, &s1);
        check(cond, "the flag-set state loads", "");
        for _ in 0..2 {
            nds::run_frame(&mut a);
            nds::run_frame(&mut d);
        }
        let cond = state_payload(&mut a) == state_payload(&mut d) && a.main_ram[0x18_0004] == 5;
        check(cond, "loaded over the spinning machine, it runs as on a fresh one", "");
    }

    println!();
    let f = failures.with(|c| c.get());
    if f == 0 {
        println!("All DS perf checks passed");
    } else {
        println!("{} DS perf check(s) FAILED", f);
        std::process::exit(1);
    }
}
