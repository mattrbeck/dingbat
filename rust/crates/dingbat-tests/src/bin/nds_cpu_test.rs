//! Port of tests/nds_cpu_test.nim: the DS CPU interpreter's edge cases, one
//! instruction at a time on a flat 64 KB test bus, for both instantiations
//! (ARMv5TE = ARM9, ARMv4T = ARM7). Expected values are GBATEK's or hardware
//! results the wrestler ROMs encode (tests/nds/README.md).
//!
//! PORT: Nim's test bus is an object of its own (`TestBus`, the CPU generic
//! over it). Rust's `ArmBus` serves a CPU inside an `Nds`, so each test CPU
//! owns a blank `Nds` (`Nds::default()`, never powered on) as its host: the
//! 64 KB memory is that machine's `main_ram`, `cp15_pid` its
//! `cp15.trace_pid`, and the CPU is its `arm9` (V5Bus) or `arm7` (V4Bus).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::nds::cpu::{FLAG_Q, FLAG_T, arm_fixed, new_arm_cpu, thumb_fixed};
use dingbat_core::nds::types::*;
use std::cell::Cell;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

struct V5Bus;
struct V4Bus;

macro_rules! bus_procs {
    ($B:ty, $armv5:expr, $cpu:ident, $arm_t:ident, $thumb_t:ident) => {
        impl ArmBus for $B {
            const ARMV5: bool = $armv5;
            fn cpu(n: &mut Nds) -> &mut ArmCpu {
                &mut n.$cpu
            }
            fn read8(n: &mut Nds, a: u32) -> u32 {
                n.main_ram[(a & 0xFFFF) as usize] as u32
            }
            fn read16(n: &mut Nds, a: u32) -> u32 {
                Self::read8(n, a) | (Self::read8(n, a + 1) << 8)
            }
            fn read32(n: &mut Nds, a: u32) -> u32 {
                Self::read16(n, a) | (Self::read16(n, a + 2) << 16)
            }
            fn write8(n: &mut Nds, a: u32, v: u8) {
                n.main_ram[(a & 0xFFFF) as usize] = v;
            }
            fn write16(n: &mut Nds, a: u32, v: u16) {
                Self::write8(n, a, v as u8);
                Self::write8(n, a + 1, (v >> 8) as u8);
            }
            fn write32(n: &mut Nds, a: u32, v: u32) {
                Self::write16(n, a, v as u16);
                Self::write16(n, a + 2, (v >> 16) as u16);
            }
            fn fetch16(n: &mut Nds, a: u32) -> u32 {
                Self::read16(n, a)
            }
            fn fetch32(n: &mut Nds, a: u32) -> u32 {
                Self::read32(n, a)
            }
            fn irq_line(n: &mut Nds) -> bool {
                false
            }
            fn irq_wake(n: &mut Nds) -> bool {
                false
            }
            fn access_cycles(n: &mut Nds) -> i64 {
                0
            }
            fn data_overlap(n: &mut Nds) {}
            fn swi_hook(n: &mut Nds, comment: u32) -> bool {
                false
            }
            fn cp15_read(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32) -> u32 {
                if cn == 13 { n.cp15.trace_pid } else { 0x41059461u32 }
            }
            fn cp15_write(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32, v: u32) {
                if cn == 13 {
                    n.cp15.trace_pid = v;
                }
            }
            // PORT: the mixins below are not defined on Nim's test bus (step
            // never reaches them; Nim would not compile if it did).
            fn idle_epoch(n: &mut Nds) -> u64 {
                unreachable!("idle_epoch")
            }
            fn ev_epoch(n: &mut Nds) -> u64 {
                unreachable!("ev_epoch")
            }
            fn dev_read(n: &mut Nds) -> bool {
                unreachable!("dev_read")
            }
            fn clear_dev(n: &mut Nds) {
                unreachable!("clear_dev")
            }
            fn idle_sig(n: &mut Nds) -> IdleSig {
                unreachable!("idle_sig")
            }
            fn data_cached(n: &mut Nds, a: u32) -> bool {
                unreachable!("data_cached")
            }
            fn slice_cut(n: &mut Nds) -> i64 {
                unreachable!("slice_cut")
            }
            fn arm_table() -> &'static [ArmExec; 4096] {
                &$arm_t
            }
            fn thumb_table() -> &'static [ArmExec; 1024] {
                &$thumb_t
            }
        }
    };
}

bus_procs!(V5Bus, true, arm9, ARM_TABLE_V5, THUMB_TABLE_V5);
bus_procs!(V4Bus, false, arm7, ARM_TABLE_V4, THUMB_TABLE_V4);
// dispatch_tables(V5Bus), dispatch_tables(V4Bus)
static ARM_TABLE_V5: [ArmExec; 4096] = dingbat_core::nds_arm_lut!(ArmExec, exec_arm_k, V5Bus, arm_fixed);
static THUMB_TABLE_V5: [ArmExec; 1024] = dingbat_core::nds_thumb_lut!(ArmExec, exec_thumb_k, V5Bus, thumb_fixed);
static ARM_TABLE_V4: [ArmExec; 4096] = dingbat_core::nds_arm_lut!(ArmExec, exec_arm_k, V4Bus, arm_fixed);
static THUMB_TABLE_V4: [ArmExec; 1024] = dingbat_core::nds_thumb_lut!(ArmExec, exec_thumb_k, V4Bus, thumb_fixed);

/// Nim `ArmCpu[B]` with its bus: derefs to the CPU, `.bus` is the host.
struct TestCpu<B: ArmBus> {
    bus: Box<Nds>,
    _b: PhantomData<B>,
}

impl<B: ArmBus> Deref for TestCpu<B> {
    type Target = ArmCpu;
    fn deref(&self) -> &ArmCpu {
        if B::ARMV5 { &self.bus.arm9 } else { &self.bus.arm7 }
    }
}
impl<B: ArmBus> DerefMut for TestCpu<B> {
    fn deref_mut(&mut self) -> &mut ArmCpu {
        B::cpu(&mut self.bus)
    }
}

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(name: &str, cond: bool) {
    if !cond {
        failures.set(failures.get() + 1);
        println!("FAIL {}", name);
    }
}

fn new_test_cpu<B: ArmBus>(base_cycles: i64) -> TestCpu<B> {
    // a default machine's main RAM, of which the test bus uses the first 64 KiB
    let bus = Box::new(Nds::default());
    let mut result = TestCpu::<B> { bus: bus, _b: PhantomData };
    *result = new_arm_cpu(base_cycles);
    result
}

fn v5() -> TestCpu<V5Bus> {
    let mut result = new_test_cpu::<V5Bus>(2);
    result.set_cpsr(CpuMode::Sys as u32);
    result
}
fn v4() -> TestCpu<V4Bus> {
    let mut result = new_test_cpu::<V4Bus>(4);
    result.set_cpsr(CpuMode::Sys as u32);
    result
}

/// Execute one ARM instruction placed at `at`.
fn run_arm<B: ArmBus>(c: &mut TestCpu<B>, instr: u32, at: u32) {
    B::write32(&mut c.bus, at, instr);
    c.cpsr = c.cpsr & !FLAG_T;
    c.next_pc = at;
    c.bus.cpu_step::<B>();
}

fn run_thumb<B: ArmBus>(c: &mut TestCpu<B>, instr: u16, at: u32) {
    B::write16(&mut c.bus, at, instr);
    c.cpsr = c.cpsr | FLAG_T;
    c.next_pc = at;
    c.bus.cpu_step::<B>();
}

const DATA: u32 = 0x1000u32;

fn fill<B: ArmBus>(c: &mut TestCpu<B>) {
    for i in 0u32..=15 {
        B::write32(&mut c.bus, DATA + i * 4, 0xA0000000u32 + i);
    }
}

fn main() {
    // --- LDM/STM writeback (GBATEK; rockwrestler ARMv5 "LDM / STM") ----------

    {
        // ldmia r1!, {r1}: ARMv5 writes back when Rb is the only register
        let mut c = v5();
        fill(&mut c);
        c.r[1] = DATA;
        run_arm(&mut c, 0xE8B10002u32, 0x100);
        check("v5 ldm rb only -> writeback", c.r[1] == DATA + 4);
        let mut d = v4();
        fill(&mut d);
        d.r[1] = DATA;
        run_arm(&mut d, 0xE8B10002u32, 0x100);
        check("v4 ldm rb in list -> loaded", d.r[1] == 0xA0000000u32);
    }
    {
        // ldmia r2!, {r1-r3}: Rb not last -> writeback (v5), loaded (v4)
        let mut c = v5();
        fill(&mut c);
        c.r[2] = DATA;
        run_arm(&mut c, 0xE8B2000Eu32, 0x100);
        check("v5 ldm rb not last -> writeback", c.r[2] == DATA + 12 && c.r[3] == 0xA0000002u32);
        let mut d = v4();
        fill(&mut d);
        d.r[2] = DATA;
        run_arm(&mut d, 0xE8B2000Eu32, 0x100);
        check("v4 ldm rb not last -> loaded", d.r[2] == 0xA0000001u32);
    }
    {
        // ldmia r3!, {r1-r3}: Rb last -> loaded value on both
        let mut c = v5();
        fill(&mut c);
        c.r[3] = DATA;
        run_arm(&mut c, 0xE8B3000Eu32, 0x100);
        check("v5 ldm rb last -> loaded", c.r[3] == 0xA0000002u32);
    }
    {
        // stmia r1!, {r0,r1}: Rb not first -> v4 stores the new base, v5 the old
        let mut c = v5();
        c.r[0] = 7;
        c.r[1] = DATA;
        run_arm(&mut c, 0xE8A10003u32, 0x100);
        check("v5 stm rb not first -> old base", V5Bus::read32(&mut c.bus, DATA + 4) == DATA);
        let mut d = v4();
        d.r[0] = 7;
        d.r[1] = DATA;
        run_arm(&mut d, 0xE8A10003u32, 0x100);
        check("v4 stm rb not first -> new base", V4Bus::read32(&mut d.bus, DATA + 4) == DATA + 8);
    }
    {
        // ldmia r0!, {}: v5 transfers nothing, base += 0x40; v4 loads r15
        let mut c = v5();
        fill(&mut c);
        c.r[0] = DATA;
        run_arm(&mut c, 0xE8B00000u32, 0x100);
        check("v5 empty ldm", c.r[0] == DATA + 0x40 && c.next_pc == 0x104);
        let mut d = v4();
        fill(&mut d);
        d.r[0] = DATA;
        run_arm(&mut d, 0xE8B00000u32, 0x100);
        check("v4 empty ldm loads pc", d.r[0] == DATA + 0x40 && d.next_pc == 0xA0000000u32);
    }
    {
        // IRQ mode ldmia r13!, {r14}^: r14_usr loaded, writeback to r13_irq
        let mut c = v5();
        fill(&mut c);
        c.r[13] = 0x5555;
        c.r[14] = 0;
        c.set_cpsr(CpuMode::Irq as u32);
        c.r[13] = DATA;
        c.r[14] = 0;
        run_arm(&mut c, 0xE8FD4000u32, 0x100);
        check("ldm^ writeback in irq bank", c.r[13] == DATA + 4 && c.r[14] == 0);
        c.set_cpsr(CpuMode::Sys as u32);
        check("ldm^ loads usr r14", c.r[14] == 0xA0000000u32 && c.r[13] == 0x5555);
    }
    {
        // Thumb ldmia r1!, {r1,r2}: no writeback on either core
        let mut c = v5();
        fill(&mut c);
        c.r[1] = DATA;
        run_thumb(&mut c, 0xC906u16, 0x100);
        check("v5 thumb ldmia rb in list", c.r[1] == 0xA0000000u32 && c.r[2] == 0xA0000001u32);
    }

    // --- Loads into r15 -----------------------------------------------------

    {
        let mut c = v5();
        c.r[0] = DATA;
        V5Bus::write32(&mut c.bus, DATA, 0x2001u32);
        run_arm(&mut c, 0xE590F000u32, 0x100); // ldr pc, [r0]
        check("v5 ldr pc interworks", c.thumb() && c.next_pc == 0x2000);
        let mut n = v5();
        n.r[0] = DATA;
        n.no_load_interwork = true;
        V5Bus::write32(&mut n.bus, DATA, 0x2001u32);
        run_arm(&mut n, 0xE590F000u32, 0x100);
        check("v5 ldr pc with CP15 bit 15", !n.thumb() && n.next_pc == 0x2000);
        let mut d = v4();
        d.r[0] = DATA;
        V4Bus::write32(&mut d.bus, DATA, 0x2001u32);
        run_arm(&mut d, 0xE590F000u32, 0x100);
        check("v4 ldr pc stays ARM", !d.thumb() && d.next_pc == 0x2000);
    }
    {
        let mut c = v5();
        c.r[13] = DATA;
        V5Bus::write32(&mut c.bus, DATA, 0x3000u32);
        run_thumb(&mut c, 0xBD00u16, 0x100); // pop {pc}
        check("v5 pop pc to ARM", !c.thumb() && c.next_pc == 0x3000 && c.r[13] == DATA + 4);
    }

    // --- Halfword loads -----------------------------------------------------

    {
        let mut c = v5();
        c.r[0] = DATA + 1;
        V5Bus::write32(&mut c.bus, DATA, 0x8899AABBu32);
        run_arm(&mut c, 0xE1D010B0u32, 0x100); // ldrh r1, [r0]
        check("v5 misaligned ldrh forced align", c.r[1] == 0xAABBu32);
        run_arm(&mut c, 0xE1D010F0u32, 0x100); // ldrsh r1, [r0]
        check("v5 misaligned ldrsh", c.r[1] == 0xFFFFAABBu32);
        let mut d = v4();
        d.r[0] = DATA + 1;
        V4Bus::write32(&mut d.bus, DATA, 0x8899AABBu32);
        run_arm(&mut d, 0xE1D010B0u32, 0x100);
        check("v4 misaligned ldrh rotates", d.r[1] == 0xBB0000AAu32);
        run_arm(&mut d, 0xE1D010F0u32, 0x100);
        check("v4 misaligned ldrsh = ldrsb", d.r[1] == 0xFFFFFFAAu32);
    }

    // --- ARMv5TE arithmetic -------------------------------------------------

    {
        let mut c = v5();
        c.r[1] = 0x7000_0000u32;
        c.r[2] = 0x2000_0000u32;
        run_arm(&mut c, 0xE1020051u32, 0x100); // qadd r0, r1, r2
        check("qadd saturates", c.r[0] == 0x7FFF_FFFFu32 && (c.cpsr & FLAG_Q) != 0);
        c.cpsr = c.cpsr & !FLAG_Q;
        c.r[1] = 0;
        c.r[2] = 0xC000_0000u32; // 2 * -2^30 = -2^31: no saturation
        run_arm(&mut c, 0xE1420051u32, 0x100); // qdadd r0, r1, r2
        check("qdadd exact -2^31", c.r[0] == 0x8000_0000u32 && (c.cpsr & FLAG_Q) == 0);
        c.r[2] = 0xBFFF_FFFFu32; // doubling saturates first
        run_arm(&mut c, 0xE1420051u32, 0x100);
        check("qdadd doubling saturates", c.r[0] == 0x8000_0000u32 && (c.cpsr & FLAG_Q) != 0);
    }
    {
        let mut c = v5();
        c.r[1] = 0x0001_0000u32;
        c.r[2] = 0x0000_FFFFu32;
        c.r[3] = 5;
        run_arm(&mut c, 0xE1203281u32, 0x100); // smlawb r0, r1, r2, r3: (0x10000 * -1) >> 16 + 5
        check("smlawb", c.r[0] == 4);
        c.r[2] = 0x0002_0000u32;
        run_arm(&mut c, 0xE12002E1u32, 0x100); // smulwt r0, r1, r2: (0x10000 * 2) >> 16
        check("smulwt", c.r[0] == 2);
        c.r[0] = 0xFFFF_FFFFu32;
        c.r[1] = 0;
        c.r[2] = 2;
        c.r[3] = 3;
        run_arm(&mut c, 0xE1410382u32, 0x100); // smlalbb r0, r1, r2, r3
        check("smlalbb carries into hi", c.r[0] == 5 && c.r[1] == 1);
    }
    {
        let mut c = v5();
        c.r[1] = 0x0000_4D33u32;
        run_arm(&mut c, 0xE16F0F11u32, 0x100); // clz r0, r1
        check("clz", c.r[0] == 17);
        c.r[1] = 0;
        run_arm(&mut c, 0xE16F0F11u32, 0x100);
        check("clz 0", c.r[0] == 32);
    }
    {
        let mut c = v5();
        run_arm(&mut c, 0xFA000040u32, 0x100); // blx #0x100 (at 0x100)
        check("blx imm", c.thumb() && c.next_pc == 0x208 && c.r[14] == 0x104);
        let mut h = v5();
        run_arm(&mut h, 0xFB000040u32, 0x100); // H = 1: +2
        check("blx imm H", h.thumb() && h.next_pc == 0x20A);
    }
    {
        let mut c = v5();
        c.r[0] = 0x400;
        run_thumb(&mut c, 0x4780u16, 0x100); // blx r0
        check("thumb blx reg", !c.thumb() && c.next_pc == 0x400 && c.r[14] == 0x103);
    }

    // --- Coprocessors -------------------------------------------------------

    {
        let mut c = v5();
        c.r[0] = 0x12345678;
        run_arm(&mut c, 0xEE0D0F30u32, 0x100); // mcr p15, 0, r0, c13, c0, 1
        run_arm(&mut c, 0xEE1D1F30u32, 0x100); // mrc p15, 0, r1, c13, c0, 1
        check("cp15 c13 round trip via bus", c.r[1] == 0x12345678);
    }
    {
        // ARM7: MRC p14 does not trap (arm7wrestler), MRC p15 does
        let mut d = v4();
        d.r[0] = 99;
        run_arm(&mut d, 0xEE100E10u32, 0x100); // mrc p14, 0, r0, c0, c0, 0
        check("v4 mrc p14 no trap", d.mode() == CpuMode::Sys as u32 && d.r[0] == 0);
        run_arm(&mut d, 0xEE100F10u32, 0x100); // mrc p15
        check("v4 mrc p15 traps", d.mode() == CpuMode::Und as u32 && d.next_pc == 0x04);
        let mut c = v5();
        run_arm(&mut c, 0xEE100E10u32, 0x100);
        check("v5 mrc p14 traps", c.mode() == CpuMode::Und as u32);
    }

    // --- ARMv5-only opcodes on the ARM7 (arm7wrestler) ----------------------

    {
        let mut d = v4();
        d.r[0] = DATA;
        d.r[2] = 1;
        d.r[3] = 2;
        run_arm(&mut d, 0xE04020D1u32, 0x100); // ldrd r2, [r0], #-1
        check(
            "v4 ldrd: no load, base written back",
            d.r[2] == 1 && d.r[3] == 2 && d.r[0] == DATA - 1 && d.mode() == CpuMode::Sys as u32,
        );
        let mut e = v4();
        e.r[0] = 5;
        e.r[1] = 0x7000;
        e.r[2] = 0x7000;
        e.r[3] = 0x5000_0000;
        run_arm(&mut e, 0xE1410382u32, 0x100); // smlalbb: nothing happens
        check("v4 smlalbb is a no-op", e.r[0] == 5 && e.r[1] == 0x7000 && e.mode() == CpuMode::Sys as u32);
        let mut f = v4();
        f.r[1] = 1;
        run_arm(&mut f, 0xE16F0F11u32, 0x100); // clz: undefined
        check("v4 clz undefined", f.mode() == CpuMode::Und as u32);
        let mut g = v4();
        run_arm(&mut g, 0xFA000040u32, 0x100); // cond NV: undefined on v4
        check("v4 cond NV undefined", g.mode() == CpuMode::Und as u32);
    }

    // --- PSR ----------------------------------------------------------------

    {
        let mut c = v5();
        c.r[0] = 0xF800_0000u32;
        run_arm(&mut c, 0xE128F000u32, 0x100); // msr cpsr_f, r0
        check("v5 msr sets Q", (c.cpsr & 0xF800_0000u32) == 0xF800_0000u32);
        let mut d = v4();
        d.r[0] = 0xF800_0000u32;
        run_arm(&mut d, 0xE128F000u32, 0x100);
        check("v4 msr has no Q", (d.cpsr & 0xF800_0000u32) == 0xF000_0000u32);
    }

    if failures.get() > 0 {
        println!("{} failure(s)", failures.get());
        std::process::exit(1);
    }
    println!("nds cpu: all passed");
}
