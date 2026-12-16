//! Fixes from the homebrew compatibility sweep (docs/nds/compat.md), each
//! pinned on the whole machine: a tiny synthesized cart boots (HLE BIOS), then
//! single instructions run on the ARM9 / ARM7 through the real bus maps, or
//! registers are driven as the CPUs would. Expected values cite GBATEK or the test ROM that showed the
//! bug.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::nds::cpu::{self, FLAG_F, FLAG_I, FLAG_T};
use dingbat_core::nds::nds::{load_nds, new_nds};
use dingbat_core::nds::spu;
use dingbat_core::nds::types::*;
use dingbat_core::util::float_str;
use std::cell::Cell;
use std::path::Path;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        failures.set(failures.get() + 1);
    }
}

fn nds_roms_dir() -> String {
    std::env::var("DINGBAT_NDS_ROMS")
        .unwrap_or_else(|_| format!("{}/{}", std::env::var("HOME").unwrap_or_default(), ".cache/dingbat-nds/roms"))
}

fn w32(r: &mut Vec<u8>, o: usize, v: u32) {
    for i in 0..=3 {
        r[o + i] = (v >> (8 * i)) as u8;
    }
}

/// A header plus two "b ." loops: ARM9 at 0x02000000, ARM7 at 0x037F8000.
fn tiny_rom() -> Vec<u8> {
    let mut result = vec![0u8; 0x400];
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

fn machine() -> Box<Nds> {
    new_nds(tiny_rom(), Vec::new(), Vec::new(), Vec::new(), false, NdsBoot::Direct)
}

/// One ARM instruction at `at` on the ARM9.
fn run9(n: &mut Nds, instr: u32, at: u32) {
    for i in 0..=3 {
        n.main_ram[(at & 0x3FFFFF) as usize + i] = (instr >> (8 * i)) as u8;
    }
    n.arm9.cpsr = n.arm9.cpsr & !FLAG_T;
    n.arm9.next_pc = at;
    n.cpu_step::<Arm9Bus>();
}

const RUN9_AT: u32 = 0x0200_0100u32;

fn cp15_write9(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32, v: u32) {
    <Arm9Bus as ArmBus>::cp15_write(n, op1, cn, cm, op2, v);
}

// ---------------------------------------------------------------------------
// Direct boot leaves the firmware's protection regions (scene_sd4k enables
// the PU after defining only its ITCM region and runs from main RAM)

fn boot_regions() {
    println!("direct boot CP15");
    let mut nb = machine();
    let n = &mut *nb;
    check((n.cp15.control & 1) == 0, "protection unit off at the entry point", "");
    check(n.cp15.prot_regions[1] == 0x0200_002Bu32, "region 1: main RAM 4 MB", "");
    check(n.cp15.prot_regions[6] == 0xFFFF_001Du32, "region 6: BIOS", "");
    check(
        n.cp15.data_perm == 0x1511_1011u32 && n.cp15.code_perm == 0x0510_0011u32,
        "permissions as the firmware leaves them",
        "",
    );
    // what sd4k's crt0 does: add region 5, turn the PU on, keep running
    cp15_write9(n, 0, 6, 5, 0, 0x0100_001Du32);
    let c = n.cp15.control | 1;
    cp15_write9(n, 0, 1, 0, 0, c);
    n.arm9.set_cpsr(CpuMode::Sys as u32);
    n.arm9.r[0] = 0x0200_0800;
    run9(n, 0xE590_2000u32, RUN9_AT); // ldr r2, [r0]
    n.cpu_step::<Arm9Bus>(); // b . at 0x02000104 (zeroed RAM: andeq)
    check((n.arm9.cpsr & 0x1F) == CpuMode::Sys as u32, "code and data in main RAM run with the PU on", "");
}

// ---------------------------------------------------------------------------
// ARM9 protection unit aborts (nds-examples exceptionTest: a store to
// 0x2000, outside every region, must reach libnds's data-abort handler)

const STR_R1_R0: u32 = 0xE580_1000u32; // str r1, [r0]
const LDR_R2_R0: u32 = 0xE590_2000u32; // ldr r2, [r0]
const LDM_USER: u32 = 0xE8D0_0006u32; // ldmia r0, {r1, r2}^
const BX_R0: u32 = 0xE12F_FF10u32; // bx r0

/// Region 0: everything at AP 3 except what region 1 overrides;
/// region 1: palette 0x05000000-0x0500FFFF at `ap_main`; region 2:
/// 0x05010000-0x0501FFFF (palette mirrors), no access (AP 0);
/// 0x0C000000+ is outside region 0 (0x00000000-0x07FFFFFF) and so
/// background. (Data accesses to main RAM and DTCM are not checked:
/// bus9.rs pu_check9.)
fn setup(n: &mut Nds, ap_main: u32) {
    cp15_write9(n, 0, 9, 1, 1, 0); // ITCM off the low addresses
    cp15_write9(n, 0, 6, 0, 0, 0x0000_0035u32); // 0, 2^27 = 128 MB
    cp15_write9(n, 0, 6, 1, 0, 0x0500_001Fu32); // 0x05000000, 2^16
    cp15_write9(n, 0, 6, 2, 0, 0x0501_001Fu32); // 0x05010000, 2^16
    cp15_write9(n, 0, 6, 7, 0, 0xFFFF_0017u32); // BIOS 4 KB, for the vectors
    cp15_write9(n, 0, 5, 0, 2, 0x3000_0003u32 | (ap_main << 4));
    cp15_write9(n, 0, 5, 0, 3, 0x3000_0003u32);
    let c = n.cp15.control | 1;
    cp15_write9(n, 0, 1, 0, 0, c); // PU on
    n.arm9.set_cpsr(CpuMode::Sys as u32);
}

fn protection_unit() {
    println!("protection unit");
    {
        let mut nb = machine();
        let n = &mut *nb;
        setup(n, 5); // palette privileged read-only
        n.gpu.palette[0x80] = 0x78;
        n.arm9.r[0] = 0x0500_0100;
        n.arm9.r[1] = 0xAABB_CCDDu32;
        run9(n, STR_R1_R0, RUN9_AT);
        check((n.arm9.cpsr & 0x1F) == CpuMode::Abt as u32, "store to a read-only region: data abort (ABT mode)", "");
        check(
            n.arm9.next_pc == 0xFFFF_0010u32,
            "vector 0x10 at the high vector base",
            &format!("pc={}", n.arm9.next_pc),
        );
        check(n.arm9.r[14] == 0x0200_0108u32, "lr_abt = opcode + 8", "");
        check(n.gpu.palette[0x80] == 0x78, "the refused store wrote nothing", "");
        check((n.arm9.spsr & 0x1F) == CpuMode::Sys as u32, "SPSR_abt holds the caller's mode", "");
    }

    {
        let mut nb = machine();
        let n = &mut *nb;
        setup(n, 5);
        n.arm9.r[0] = 0x0500_0100;
        n.gpu.palette[0x80] = 0x5A;
        run9(n, LDR_R2_R0, RUN9_AT);
        check(
            (n.arm9.cpsr & 0x1F) == CpuMode::Sys as u32 && n.arm9.r[2] == 0x5A,
            "load from a privileged read-only region: no abort",
            "",
        );
    }

    {
        let mut nb = machine();
        let n = &mut *nb;
        setup(n, 3);
        n.arm9.r[0] = 0x0C00_0000;
        run9(n, STR_R1_R0, RUN9_AT);
        check((n.arm9.cpsr & 0x1F) == CpuMode::Abt as u32, "store to the background region: data abort", "");
    }

    {
        let mut nb = machine();
        let n = &mut *nb;
        setup(n, 3);
        n.arm9.r[0] = 0x0501_0000;
        run9(n, LDR_R2_R0, RUN9_AT);
        check((n.arm9.cpsr & 0x1F) == CpuMode::Abt as u32, "load from an AP 0 region: data abort", "");
    }

    {
        let mut nb = machine();
        let n = &mut *nb;
        setup(n, 2); // privileged R/W, user read-only
        n.arm9.set_cpsr(CpuMode::Usr as u32);
        n.arm9.r[0] = 0x0500_0100;
        run9(n, LDR_R2_R0, RUN9_AT);
        check((n.arm9.cpsr & 0x1F) == CpuMode::Usr as u32, "AP 2: user-mode load allowed", "");
        run9(n, STR_R1_R0, RUN9_AT);
        check((n.arm9.cpsr & 0x1F) == CpuMode::Abt as u32, "AP 2: user-mode store aborts", "");
    }

    {
        // SoulSilver: its scheduler's ldmia rX, {..}^ runs in a privileged mode
        // over AP 1 (privileged-only) RAM; the user-bank transfer must not
        // count as a user-mode access
        let mut nb = machine();
        let n = &mut *nb;
        setup(n, 1);
        n.arm9.set_cpsr(CpuMode::Irq as u32);
        n.arm9.r[0] = 0x0500_0100;
        run9(n, LDM_USER, RUN9_AT);
        check((n.arm9.cpsr & 0x1F) == CpuMode::Irq as u32, "LDM^ (user bank) from IRQ mode over AP 1: no abort", "");
    }

    {
        let mut nb = machine();
        let n = &mut *nb;
        setup(n, 3);
        n.arm9.r[0] = 0x0C00_0000;
        run9(n, BX_R0, RUN9_AT);
        n.cpu_step::<Arm9Bus>(); // the fetch at 0x0C000000
        check(
            (n.arm9.cpsr & 0x1F) == CpuMode::Abt as u32 && n.arm9.next_pc == 0xFFFF_000Cu32,
            "fetch from the background region: prefetch abort (vector 0x0C)",
            "",
        );
        check(n.arm9.r[14] == 0x0C00_0004u32, "lr_abt = opcode + 4", "");
    }

    {
        // control-only writes switch the unit without rebuilding the tables
        // (the BIOS toggles it in a loop): off lets the store through, on
        // refuses it again
        let mut nb = machine();
        let n = &mut *nb;
        setup(n, 5);
        n.arm9.r[0] = 0x0500_0100;
        n.arm9.r[1] = 0x1111;
        let c = n.cp15.control & !1u32;
        cp15_write9(n, 0, 1, 0, 0, c);
        run9(n, STR_R1_R0, RUN9_AT);
        check(
            (n.arm9.cpsr & 0x1F) == CpuMode::Sys as u32 && n.gpu.palette[0x80] == 0x1111,
            "PU switched off by a control write: the store goes through",
            "",
        );
        let c = n.cp15.control | 1;
        cp15_write9(n, 0, 1, 0, 0, c);
        run9(n, STR_R1_R0, RUN9_AT);
        check((n.arm9.cpsr & 0x1F) == CpuMode::Abt as u32, "switched back on: the store aborts again", "");
    }

    {
        let mut nb = machine(); // PU off: nothing aborts
        let n = &mut *nb;
        n.arm9.r[0] = 0x0C00_0000;
        n.arm9.set_cpsr(CpuMode::Sys as u32);
        run9(n, STR_R1_R0, RUN9_AT);
        check((n.arm9.cpsr & 0x1F) == CpuMode::Sys as u32, "protection unit off: no abort", "");
    }
}

// ---------------------------------------------------------------------------
// ARM9 branch refill also for a jump back into the word just fetched: a
// two-opcode Thumb loop (SUB/BGT, WaitByLoop's) costs 4 cycles a pass with
// the code cached (GBATEK "WaitByLoop": 20BAh*2 passes per ms at 67 MHz)

fn loop_cycles(passes: u32) -> i64 {
    let mut nb = machine();
    let n = &mut *nb;
    let c = n.cp15.control | 0x1005;
    cp15_write9(n, 0, 1, 0, 0, c); // PU + caches
    for (a, v) in [(0x100usize, 0x3801u16), (0x102, 0xDCFDu16), (0x104, 0xE7FEu16)] {
        n.main_ram[a] = v as u8;
        n.main_ram[a + 1] = (v >> 8) as u8;
    }
    n.arm9.set_cpsr((CpuMode::Sys as u32) | FLAG_T);
    n.arm9.r[0] = passes;
    n.arm9.next_pc = 0x0200_0100;
    let mut k = 0;
    while n.arm9.next_pc != 0x0200_0104u32 && k < 100_000 {
        n.cpu_step::<Arm9Bus>();
        k += 1;
    }
    n.arm9.cycles
}

fn branch_refill() {
    println!("ARM9 branch refill");
    let per = (loop_cycles(300) - loop_cycles(100)) / 200;
    check(per == 4, "Thumb SUB/BGT loop: 4 ARM9 cycles a pass", &format!("{} cycles", per));
}

// ---------------------------------------------------------------------------
// HLE BIOS SWIs cost what the BIOS's own code costs in this core (an HLE
// run of nds-examples allocation_test ran a frame ahead of the real BIOS)

fn go<B: ArmBus>(n: &mut Nds, arm9: bool, code: u32, num: u32, regs: &[u32]) -> i64 {
    B::write32(n, code, 0xEF000000u32 | (num << 16));
    B::cpu(n).set_mode_sp(CpuMode::Svc, if arm9 { 0x0080_3F00u32 } else { 0x0380_FF00u32 });
    B::cpu(n).set_mode_sp(CpuMode::Sys, if arm9 { 0x0080_3D00u32 } else { 0x0380_F000u32 });
    B::cpu(n).set_cpsr((CpuMode::Sys as u32) | FLAG_I | FLAG_F);
    for (i, &v) in regs.iter().enumerate() {
        B::cpu(n).r[i] = v;
    }
    B::cpu(n).next_pc = code;
    let t0 = B::cpu(n).cycles;
    let mut k = 0;
    while B::cpu(n).next_pc != code + 4 && k < 1_000_000 {
        n.cpu_step::<B>();
        k += 1;
    }
    B::cpu(n).cycles - t0
}

fn cost(bios9: &[u8], bios7: &[u8], hle: bool, arm9: bool, num: u32, regs: &[u32]) -> i64 {
    let mut nb = new_nds(tiny_rom(), bios9.to_vec(), bios7.to_vec(), Vec::new(), hle, NdsBoot::Direct);
    let n = &mut *nb;
    let code = if arm9 { 0x0200_0100u32 } else { 0x0380_0100u32 };
    if arm9 {
        // protection unit and caches on, as programs run
        let c = n.cp15.control | 0x1005;
        cp15_write9(n, 0, 1, 0, 0, c);
    }
    if arm9 { go::<Arm9Bus>(n, arm9, code, num, regs) } else { go::<Arm7Bus>(n, arm9, code, num, regs) }
}

fn hle_swi_cost() {
    println!("HLE SWI cycles");
    let dir = std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default();
    if dir.len() == 0 || !Path::new(&format!("{}/{}", dir, "bios9.bin")).is_file() {
        println!("  (skipped: no BIOS dumps in $DINGBAT_NDS_BIOS)");
    } else {
        let bios9 = std::fs::read(format!("{}/{}", dir, "bios9.bin")).unwrap();
        let bios7 = std::fs::read(format!("{}/{}", dir, "bios7.bin")).unwrap();
        for arm9 in [true, false] {
            for (name, num, r2) in [
                ("CpuSet copy 16", 0x0Bu32, 200u32),
                ("CpuSet fill 32", 0x0Bu32, 200u32 | (5u32 << 24)),
                ("CpuFastSet copy", 0x0Cu32, 200u32),
                ("GetCRC16", 0x0Eu32, 300u32),
            ] {
                let regs = if num == 0x0E {
                    vec![0xFFFFu32, 0x0200_1000u32, r2]
                } else {
                    vec![0x0200_1000u32, 0x0200_8000u32, r2]
                };
                let real = cost(&bios9, &bios7, false, arm9, num, &regs);
                let hle = cost(&bios9, &bios7, true, arm9, num, &regs);
                check(
                    (hle - real).abs() * 50 <= real,
                    &format!("{}{}: HLE within 2% of the BIOS's cycles", if arm9 { "ARM9 " } else { "ARM7 " }, name),
                    &format!("real {} hle {}", real, hle),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// ARM7 memory timing (tests/nds/src/arm7_timing, built by
// tests/nds/tools/build_arm7_timing.sh): 256 passes of each loop, in bus
// cycles. Main-RAM data accesses follow GBATEK's "DS Memory Timings" NDS7/DATA
// row (N16 9, N32 10, S32 2: the reference runs are 3 cycles cheaper per
// nonsequential access, docs/dev/oracles.md); branches cost 3 cycles where
// GBATEK's WaitByLoop table implies 4 (docs/nds/accuracy.md, open).

fn res7(n: &mut Nds, k: isize) -> u32 {
    <Arm9Bus as ArmBus>::read32(n, 0x0220_0000u32 + (4 * k) as u32) / 256
}

fn arm7_timing() {
    println!("ARM7 timing (arm7_timing ROM)");
    let path = format!("{}/{}", nds_roms_dir(), "arm7_timing.nds");
    if !Path::new(&path).is_file() {
        println!("  (skipped: build it with tests/nds/tools/build_arm7_timing.sh)");
    } else {
        let mut nb = load_nds(&path, "", NdsBoot::Direct);
        let n = &mut *nb;
        for f in 0..10 {
            n.run_frame();
        }
        check(<Arm9Bus as ArmBus>::read32(n, 0x0220_0000u32) == 0x4952_4550u32, "the ARM7 finished", "");
        let res = res7;
        check(res(n, 4) == 27, "8 LDRH from ARM7 WRAM + loop: 8 x 3 + 3", &format!("{}", res(n, 4)));
        check(res(n, 5) == 91, "8 LDRH from main RAM: 1S + N16 (9) + 1I each", &format!("{}", res(n, 5)));
        check(res(n, 6) == 99, "8 LDR from main RAM: 1S + N32 (10) + 1I each", &format!("{}", res(n, 6)));
        check(res(n, 7) == 91, "8 STR to main RAM: 1N code + N32 (10) each", &format!("{}", res(n, 7)));
        check(res(n, 8) == 29, "LDMIA 8 from main RAM: N32 + 7 S32 (2) + 1S + 1I", &format!("{}", res(n, 8)));
        check(res(n, 9) == 19, "8 MUL (one I each) + loop", &format!("{}", res(n, 9)));
        // code in main RAM: a data access between two opcode fetches makes the
        // next fetch nonsequential (N32 9 instead of S32 2; bus7.rs
        // break_fetch7). The reference: 157 / 157 / 49 / 85.
        check(res(n, 16) == 173, "main-RAM code, 8 LDR main RAM: each LDR's next fetch N", &format!("{}", res(n, 16)));
        check(
            res(n, 17) == 165,
            "main-RAM code, 8 STR main RAM: each STR's next fetch N (2N)",
            &format!("{}", res(n, 17)),
        );
        check(res(n, 18) == 29, "main-RAM code, 8 MOV: sequential fetches S32 2", &format!("{}", res(n, 18)));
        check(res(n, 19) == 52, "main-RAM code, a word copy LDR + STR", &format!("{}", res(n, 19)));
        check(res(n, 21) == 101, "main-RAM code, 8 LDR WRAM: the fetch after each N", &format!("{}", res(n, 21)));
        // wifi regions by WIFIWAITCNT (GBATEK; the reference measures the same)
        let wwc = <Arm9Bus as ArmBus>::read32(n, 0x0220_0000u32 + 4 * 26);
        check(wwc == 0x30, "WIFIWAITCNT after direct boot = 0030h (the firmware's)", &format!("{:08X}", wwc));
        check(res(n, 22) == 99, "8 LDRH wifi RAM, WS0 N = 10", &format!("{}", res(n, 22)));
        check(res(n, 23) == 147, "8 LDR wifi RAM, WS0 N + S = 10 + 6", &format!("{}", res(n, 23)));
        check(res(n, 24) == 139, "8 STR wifi RAM, WS0 N + S", &format!("{}", res(n, 24)));
        check(res(n, 25) == 67, "8 LDRH WS1, N = 6", &format!("{}", res(n, 25)));
        check(res(n, 27) == 163, "WIFIWAITCNT 7: WS0 N = 18", &format!("{}", res(n, 27)));
        check(res(n, 28) == 99, "WIFIWAITCNT 7: WS1 N = 10", &format!("{}", res(n, 28)));
        let r1 = res(n, 1);
        let r13 = res(n, 13);
        println!("  (info: Thumb SUB/BGT pass {} cycles, BIOS WaitByLoop pass {}; GBATEK's table: 4)", r1, r13);
    }
}

// ---------------------------------------------------------------------------
// ARM9 load/store times (tests/nds/src/disp_cpu9time, built by
// tests/nds/tools/build_3d.sh): 256 x the bus cycles of one pass of 8
// accesses + SUBS/BGT, code from the instruction cache. GBATEK's NDS9/DATA
// table gives whole load/store times: the access overlaps the opcode's own
// cycle (arm/cpu.rs single_access, bus9.rs overlap9); docs/nds/accuracy.md.

/// A pass's bus cycles x 256, rounded to whole cycles (the timer samples can
/// land a cycle apart).
fn cell(n: &mut Nds, page: isize, row: isize, col: isize) -> u32 {
    (<Arm9Bus as ArmBus>::read32(n, 0x0230_0100u32 + (4 * (page * 96 + row * 4 + col)) as u32) + 0x80) & !0xFFu32
}

fn arm9_timing() {
    println!("ARM9 timing (disp_cpu9time ROM)");
    let path = format!("{}/{}/{}", nds_roms_dir(), "3d", "disp_cpu9time.nds");
    if !Path::new(&path).is_file() {
        println!("  (skipped: build it with tests/nds/tools/build_3d.sh disp_cpu9time)");
    } else {
        let mut nb = load_nds(&path, "", NdsBoot::Direct);
        let n = &mut *nb;
        for f in 0..70 {
            n.run_frame();
        }
        check(
            cell(n, 0, 2, 0) == 0x2200,
            "8 LDR from I/O: 4 bus cycles each (NDS9/DATA N32)",
            &format!("{:08X}", cell(n, 0, 2, 0)),
        );
        check(
            cell(n, 0, 2, 2) == 0x2200,
            "8 STR to I/O: 4 each (STR 1S+1N in parallel)",
            &format!("{:08X}", cell(n, 0, 2, 2)),
        );
        check(
            cell(n, 0, 17, 0) == 0x2600,
            "8 x (LDR I/O + TST of it): no interlock cycle",
            &format!("{:08X}", cell(n, 0, 17, 0)),
        );
        check(cell(n, 0, 7, 0) == 0x600, "8 LDR from DTCM: 0.5 each (TCM)", &format!("{:08X}", cell(n, 0, 7, 0)));
        check(cell(n, 0, 5, 0) == 0x5200, "8 LDR uncached main RAM: 10 each", &format!("{:08X}", cell(n, 0, 5, 0)));
        check(cell(n, 0, 10, 0) == 0x2A00, "8 LDR VRAM: 5 each", &format!("{:08X}", cell(n, 0, 10, 0)));
        check(
            cell(n, 1, 14, 0) == 0x7000,
            "uncached main-RAM code, 8 LDR I/O: codetime + datatime - 2",
            &format!("{:08X}", cell(n, 1, 14, 0)),
        );
        check(
            cell(n, 1, 2, 0) == 0x200,
            "SUBS/BGT from the cache: 4 cycles (GBATEK WaitByLoop)",
            &format!("{:08X}", cell(n, 1, 2, 0)),
        );
    }
}

// ---------------------------------------------------------------------------
// Power-off (ColecoDS, StellaDS, ... exit through libnds's shutdown: the ARM7
// writes power manager register 0 bit 6; GBATEK "DS Power Management
// Device": "DS System Power (0=Normal, 1=Shut Down)")

fn spi7(n: &mut Nds, v: u16, hold: bool) {
    <Arm7Bus as ArmBus>::write16(n, 0x0400_01C0u32, 0x8002u16 | (if hold { 0x800u16 } else { 0 })); // PM, 1 MHz
    <Arm7Bus as ArmBus>::write16(n, 0x0400_01C2u32, v);
    let t = n.sched.now + 2000;
    n.run_until(t); // the byte's time
}

fn power_off() {
    println!("power-off");
    let mut nb = machine();
    let n = &mut *nb;
    for f in 0..=2 {
        n.run_frame();
    }
    for i in 0..256 * 192 {
        n.gpu.top[i] = 0x7FFF;
        n.gpu.bottom[i] = 0x001F; // something on screen
    }
    spi7(n, 0x00, true); // register 0, write
    check(!n.powered_off(), "the index byte alone doesn't power off", "");
    spi7(n, 0x40 | 0x0C, false); // backlights + shut down
    check(n.powered_off(), "register 0 bit 6 powers the DS off", "");
    let t0 = n.sched.now;
    let i9 = n.arm9.instr_count;
    let i7 = n.arm7.instr_count;
    let f0 = n.gpu.frame_count;
    let _ = n.spu.take_samples();
    for f in 0..=4 {
        n.run_frame();
    }
    check(
        n.sched.now == t0 && n.arm9.instr_count == i9 && n.arm7.instr_count == i7,
        "both CPUs and the clock stop",
        "",
    );
    check(n.gpu.frame_count == f0 && n.spu.sample_count() == 0, "no frames, no sound", "");
    let mut lit = 0;
    for i in 0..256 * 192 {
        if n.gpu.top[i] != 0 || n.gpu.bottom[i] != 0 {
            lit += 1;
        }
    }
    check(lit == 0, "both screens black", &format!("{} lit pixels", lit));
    n.set_button(nbA, true);
    n.set_touch(100, 100, true);
    n.run_frame();
    check(n.powered_off() && n.sched.now == t0, "input doesn't turn it back on", "");
}

// ---------------------------------------------------------------------------
// ARM9 DMA timing (tests/nds/src/disp_dmatime, build_3d.sh): page 2 lists,
// for 1..20 units, the bus cycles an immediate DMA holds the CPU. The cost
// per unit (the step from n to n+1, averaged over n = 2..20) is the
// reference runs' (docs/dev/oracles.md): main RAM -> main RAM 18, -> VRAM 3,
// -> shared WRAM 2, -> I/O 2, VRAM -> main RAM 4, 16-bit units 2. Golden
// Sun: Dark Dawn's title ran at 40 fps with the earlier estimate
// (docs/nds/commercial.md).

/// A hex number t3d_print drew on the bottom screen (3x5 glyphs drawn 2x
/// wide in rows 1-5 of an 8x8 cell); -1 where a cell holds no hex digit.
fn text_hex(n: &Nds, col: isize, row: isize, digits: isize) -> isize {
    const DIGITS: [&str; 16] = [
        "####.##.##.####",
        ".#.##..#..#.###",
        "###..#####..###",
        "###..####..####",
        "#.##.####..#..#",
        "####..###..####",
        "####..####.####",
        "###..#..#..#..#",
        "####.#####.####",
        "####.####..####",
        "####.#####.##.#",
        "##.#.###.#.###.",
        "####..#..#..###",
        "##.#.##.##.###.",
        "####..####..###",
        "####..####..#..",
    ];
    let mut result: isize = 0;
    for d in 0..digits {
        let mut bits = String::new();
        for gy in 1..=5 {
            for gx in 0..=2 {
                let x = (col + d) * 8 + gx * 2 + 1;
                bits.push(if (n.gpu.bottom[((row * 8 + gy) * 256 + x) as usize] & 0x7FFF) != 0 { '#' } else { '.' });
            }
        }
        let k = DIGITS.iter().position(|&s| s == bits).map(|p| p as isize).unwrap_or(-1);
        if k < 0 {
            return -1;
        }
        result = result * 16 + k;
    }
    result
}

fn dma_timing() {
    println!("ARM9 DMA timing (disp_dmatime ROM)");
    let path = format!("{}/{}/{}", nds_roms_dir(), "3d", "disp_dmatime.nds");
    if !Path::new(&path).is_file() {
        println!("  (skipped: build it with tests/nds/tools/build_3d.sh disp_dmatime)");
    } else {
        let mut nb = load_nds(&path, "", NdsBoot::Direct);
        let n = &mut *nb;
        for f in 0..70 {
            n.run_frame();
        }
        const COLS: [(&str, f64); 6] = [
            ("main -> main, 32-bit", 18.0),
            ("main -> VRAM, 32-bit", 3.0),
            ("main -> WRAM, 32-bit", 2.0),
            ("main -> I/O, 32-bit", 2.0),
            ("VRAM -> main, 32-bit", 4.0),
            ("main -> VRAM, 16-bit", 2.0),
        ];
        for (k, (name, want)) in COLS.iter().enumerate() {
            let k = k as isize;
            let t2 = text_hex(n, 3 + k * 5, 3, 4);
            let t20 = text_hex(n, 3 + k * 5, 21, 4);
            let per = (t20 - t2) as f64 / 18.0;
            check(
                t2 > 0 && t20 > 0 && (per - want).abs() < 0.2,
                &format!("{}: {} cycles a unit", name, float_str(*want)),
                &float_str(per),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The HLE BIOS9 holds the card's logo at 0xFFFF0020, where the real BIOS
// keeps its own copy (Pokemon Mystery Dungeon reads it from 0xFFFF0024 and
// its quiz background moved with it: docs/nds/commercial.md)

fn hle_logo() {
    println!("HLE BIOS9 logo");
    let mut rom = tiny_rom();
    for i in 0..0x9C {
        rom[0xC0 + i] = (i * 7 + 3) as u8;
    }
    let mut nb = new_nds(rom.clone(), Vec::new(), Vec::new(), Vec::new(), false, NdsBoot::Direct);
    let n = &mut *nb;
    let mut same = true;
    for i in 0..0x9C {
        if <Arm9Bus as ArmBus>::read8(n, 0xFFFF_0020u32 + i as u32) != rom[0xC0 + i] as u32 {
            same = false;
        }
    }
    check(n.hle_bios9 && same, "0xFFFF0020-0xFFFF00BB = header 0C0h-15Bh", "");
}

// ---------------------------------------------------------------------------
// Boot info a direct boot leaves as the real firmware does (the user's dumps
// booted with --boot firmware; GBATEK "BIOS RAM Usage"): the firmware part-5
// CRC16, the ARM7 RAM address, the boot flags, the GBA-slot flags byte

fn m32(n: &Nds, a: u32) -> u32 {
    let i = (a & 0x3FFFFF) as usize;
    (n.main_ram[i] as u32)
        | ((n.main_ram[i + 1] as u32) << 8)
        | ((n.main_ram[i + 2] as u32) << 16)
        | ((n.main_ram[i + 3] as u32) << 24)
}

fn boot_info() {
    println!("direct boot info");
    let nb = machine();
    let n = &*nb;
    let fw26 = (n.spi.firmware[0x26] as u32) | ((n.spi.firmware[0x27] as u32) << 8);
    check(
        m32(n, 0x027FF874u32) == fw26,
        "27FF874h = firmware[026h], 27FF876h = 0",
        &format!("{:08X}", m32(n, 0x027FF874u32)),
    );
    check(m32(n, 0x027FF860u32) == 0x037F_8000u32, "27FF860h = cart[038h]", "");
    check(m32(n, 0x027FF890u32) == 0xB000_2A22u32, "27FF890h = B0002A22h", "");
    check(n.main_ram[0x3FFC35] == 0, "27FFC35h (GBA-slot flags) = 00h, empty slot", "");
}

fn main() {
    boot_regions();
    protection_unit();
    branch_refill();
    hle_swi_cost();
    arm7_timing();
    arm9_timing();
    power_off();
    dma_timing();
    hle_logo();
    boot_info();

    if failures.get() > 0 {
        println!("{} failed", failures.get());
        std::process::exit(1);
    }
    println!("all passed");
}
