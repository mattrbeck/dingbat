//! Port of tests/nds_hle_bios_test.nim: the DS HLE BIOS against the real
//! BIOS, SWI by SWI, inside the emulator.
//!
//! Each case puts a two-instruction program in main RAM (`swi N` then
//! `b .`), sets the registers and the memory the SWI reads, runs the machine
//! until the CPU reaches the `b .`, and compares registers and the memory
//! the SWI writes. With Nintendo's dumps present (--bios DIR,
//! $DINGBAT_NDS_BIOS, or the default path below) every case runs on both
//! BIOSes and must agree; without them the HLE side is checked against the
//! expected results this file computes itself.
//!
//!   nds_hle_bios_test [--bios DIR] [-v]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::nds::cpu::{FLAG_F, FLAG_I, FLAG_T};
use dingbat_core::nds::nds::new_nds;
use dingbat_core::nds::types::*;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

// ---------------------------------------------------------------------------
// PORT: Nim's std/random (2.4.2: xoroshiro128+, initRand's seeding, rand's
// rejection loop, shuffle), so the generated streams are Nim's.

#[derive(Clone)]
struct Rand {
    a0: u64,
    a1: u64,
}

fn rotl(x: u64, k: u64) -> u64 {
    (x << k) | (x >> (64u64 - k))
}

fn next(r: &mut Rand) -> u64 {
    let s0 = r.a0;
    let mut s1 = r.a1;
    let result = s0 + s1;
    s1 = s1 ^ s0;
    r.a0 = rotl(s0, 55) ^ s1 ^ (s1 << 14); // a, b
    r.a1 = rotl(s1, 36); // c
    result
}

fn skip_random_numbers(s: &mut Rand) {
    const helper: [u64; 2] = [0xbeac0467eba5facbu64, 0xd86b048b86aa9922u64];
    let mut s0 = 0u64;
    let mut s1 = 0u64;
    for i in 0..helper.len() {
        for b in 0..64 {
            if (helper[i] & (1u64 << b)) != 0 {
                s0 = s0 ^ s.a0;
                s1 = s1 ^ s.a1;
            }
            let _ = next(s);
        }
    }
    s.a0 = s0;
    s.a1 = s1;
}

fn init_rand(seed: i64) -> Rand {
    const seedFallback0: i64 = i32::MAX as i64;
    let seed = if seed != 0 { seed } else { seedFallback0 };
    let mut result = Rand { a0: (seed >> 16) as u64, a1: (seed & 0xffff) as u64 };
    skip_random_numbers(&mut result);
    let _ = next(&mut result);
    result
}

fn rand_u64(r: &mut Rand, max: u64) -> u64 {
    const randMax: u64 = u64::MAX;
    if max == 0 {
        return 0;
    }
    if max == u64::MAX {
        return next(r);
    }
    let mut iters = 0;
    loop {
        let x = next(r);
        if x <= randMax - (randMax % max) || iters > 20 {
            return x % (max + 1);
        } else {
            iters += 1;
        }
    }
}

fn rand(r: &mut Rand, max: isize) -> isize {
    rand_u64(r, max as u64) as isize
}

fn shuffle<T>(r: &mut Rand, x: &mut [T]) {
    for i in (1..=x.len() as isize - 1).rev() {
        let j = rand(r, i);
        x.swap(i as usize, j as usize);
    }
}

// ---------------------------------------------------------------------------

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static passes: Cell<isize> = const { Cell::new(0) };
    static verbose: Cell<bool> = const { Cell::new(false) };
    static trace_name: RefCell<String> = RefCell::new(std::env::var("HLE_TRACE").unwrap_or_default());
    static have_real: Cell<bool> = const { Cell::new(false) };
    static bios9: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static bios7: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static rom: Vec<u8> = mini_rom();
    static rng: RefCell<Rand> = RefCell::new(init_rand(0x5EED));
}

fn check(cond: bool, msg: &str, detail: &str) {
    if cond {
        passes.set(passes.get() + 1);
        if verbose.get() {
            println!("  [PASS] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        }
    } else {
        println!("  [FAIL] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        failures.set(failures.get() + 1);
    }
}

fn h(v: u32) -> String {
    format!("0x{:08X}", v)
}

/// Nim's `$` of a `seq[uint32]`.
fn seq_str(s: &[u32]) -> String {
    let parts: Vec<String> = s.iter().map(|v| v.to_string()).collect();
    format!("@[{}]", parts.join(", "))
}

// ---------------------------------------------------------------------------
// Machine

const CODE9: u32 = 0x02100000u32; // the swi + b . for the ARM9
const CODE7: u32 = 0x02180000u32; // ... and for the ARM7
const SRC: u32 = 0x02200000u32; // SWI input data
const DST: u32 = 0x02280000u32; // SWI output
const INFO: u32 = 0x02300000u32; // BitUnPack info, callback table, temp buffer
const CB: u32 = 0x02310000u32; // callback code
const HANDLER: u32 = 0x02320000u32; // user IRQ handler
const LOG: u32 = 0x02330000u32; // what the probing IRQ handler saw
const SENTINEL: u32 = 0x5E5E5E5Eu32; // fills the stacks, to show what was written
const DTCM_BASE: u32 = 0x00800000u32; // where direct boot puts the ARM9 DTCM

/// A header plus `b .` for each CPU: ARM9 at 0x02000000, ARM7 at
/// 0x02380000. The cases take a CPU over from there.
fn mini_rom() -> Vec<u8> {
    let mut result = vec![0u8; 0x1000];
    fn w32(r: &mut Vec<u8>, o: isize, v: u32) {
        for i in 0..=3 {
            r[(o + i) as usize] = ((v >> (8 * i)) & 0xFF) as u8;
        }
    }
    for (i, c) in "HLEBIOSTEST".bytes().enumerate() {
        result[i] = c;
    }
    w32(&mut result, 0x20, 0x200);
    w32(&mut result, 0x24, 0x02000000);
    w32(&mut result, 0x28, 0x02000000);
    w32(&mut result, 0x2C, 4);
    w32(&mut result, 0x30, 0x204);
    w32(&mut result, 0x34, 0x02380000);
    w32(&mut result, 0x38, 0x02380000);
    w32(&mut result, 0x3C, 4);
    w32(&mut result, 0x200, 0xEAFFFFFEu32);
    w32(&mut result, 0x204, 0xEAFFFFFEu32);
    result
}

fn machine(hle: bool) -> Box<Nds> {
    new_nds(
        rom.with(|r| r.clone()),
        bios9.with(|b| b.borrow().clone()),
        bios7.with(|b| b.borrow().clone()),
        Vec::new(),
        hle,
        NdsBoot::Direct,
    )
}

fn w8(n: &mut Nds, a: u32, v: u8) {
    <Arm9Bus as ArmBus>::write8(n, a, v)
}
fn w16(n: &mut Nds, a: u32, v: u16) {
    <Arm9Bus as ArmBus>::write16(n, a, v)
}
fn w32(n: &mut Nds, a: u32, v: u32) {
    <Arm9Bus as ArmBus>::write32(n, a, v)
}
fn r8(n: &mut Nds, a: u32) -> u8 {
    <Arm9Bus as ArmBus>::read8(n, a) as u8
}
fn r32(n: &mut Nds, a: u32) -> u32 {
    <Arm9Bus as ArmBus>::read32(n, a)
}
fn w32_7(n: &mut Nds, a: u32, v: u32) {
    <Arm7Bus as ArmBus>::write32(n, a, v)
}
fn r32_7(n: &mut Nds, a: u32) -> u32 {
    <Arm7Bus as ArmBus>::read32(n, a)
}

fn put(n: &mut Nds, a: u32, data: &[u8]) {
    for (i, &b) in data.iter().enumerate() {
        w8(n, a + i as u32, b);
    }
}

fn get(n: &mut Nds, a: u32, len: isize) -> Vec<u8> {
    let mut result = Vec::new();
    for i in 0..len {
        result.push(r8(n, a + i as u32));
    }
    result
}

// ---------------------------------------------------------------------------
// Running one SWI

#[derive(Clone, Default)]
struct Outcome {
    returned: bool,
    r: [u32; 16],
    cpsr: u32,
    mem: Vec<Vec<u8>>,
    words: Vec<u32>, // extra words a case reads back (flags, logs)
}

#[derive(Clone, Default)]
struct Watch {
    name: String,
    a: u32,
    expect: u32,
    mask: u32, // the bits that count
}

type Setup = Option<Rc<dyn Fn(&mut Nds)>>;
type Readback = Option<Rc<dyn Fn(&mut Nds) -> Vec<u32>>>;

#[derive(Clone, Default)]
struct Case {
    name: String,
    arm9: bool,
    num: u32,
    thumb: bool,
    regs: [u32; 13],
    irqs_on: bool, // CPSR I clear while the SWI runs
    flags: u32,    // the caller's N/Z/C/V
    limit: i64,    // master cycles before giving up
    setup: Setup,
    windows: Vec<(u32, isize)>,
    readback: Readback,
    ignore: u32,                    // registers (16 = cpsr) not compared with the real BIOS (bit set)
    expect_mem: Vec<Vec<u8>>,       // HLE-only check, per window (empty = skip)
    expect_regs: Vec<(isize, u32)>, // HLE-only check (16 = cpsr)
    watch: Vec<Watch>,              // memory words read back after the run, and what the HLE must leave in them
    expect_return: bool,
}

fn default_regs() -> [u32; 13] {
    let mut result = [0u32; 13];
    for i in 0..=12 {
        result[i] = 0xA0A0A000u32 + i as u32;
    }
    result
}

fn run_cpu<B: ArmBus>(n: &mut Nds, c: &Case, code: u32) -> Outcome {
    let mut result = Outcome::default();
    let done = if c.thumb { code + 2 } else { code + 4 };
    if c.thumb {
        w16(n, code, (0xDF00u32 | c.num) as u16);
        w16(n, code + 2, 0xE7FEu16);
    } else {
        w32(n, code, 0xEF000000u32 | (c.num << 16));
        w32(n, code + 4, 0xEAFFFFFEu32);
    }
    if c.arm9 {
        (B::cpu(n)).set_mode_sp(CpuMode::Svc, DTCM_BASE + 0x3F00);
        (B::cpu(n)).set_mode_sp(CpuMode::Irq, DTCM_BASE + 0x3E00);
        (B::cpu(n)).set_mode_sp(CpuMode::Sys, DTCM_BASE + 0x3D00);
    } else {
        (B::cpu(n)).set_mode_sp(CpuMode::Svc, 0x0380FF00u32);
        (B::cpu(n)).set_mode_sp(CpuMode::Irq, 0x0380FE00u32);
        (B::cpu(n)).set_mode_sp(CpuMode::Sys, 0x0380F000u32);
    }
    B::cpu(n).set_cpsr((CpuMode::Sys as u32) | (if c.irqs_on { 0u32 } else { FLAG_I }) | FLAG_F | c.flags);
    if c.thumb {
        B::cpu(n).cpsr = B::cpu(n).cpsr | FLAG_T;
    }
    for i in 0..=12 {
        B::cpu(n).r[i] = c.regs[i];
    }
    B::cpu(n).r[14] = 0x0E0E0E0Eu32;
    B::cpu(n).next_pc = code;
    B::cpu(n).halted = false;
    let limit = n.sched.now + if c.limit > 0 { c.limit } else { 4_000_000i64 };
    let tn = trace_name.with(|t| t.borrow().clone());
    if tn.len() > 0 && c.name.starts_with(&tn) {
        // HLE_TRACE=<case name prefix>: single-step the CPU under test, print
        for _ in 0..400 {
            println!("  {}  {}", h(B::cpu(n).next_pc), B::cpu(n).reg_dump());
            if B::cpu(n).next_pc == done {
                break;
            }
            n.cpu_step::<B>();
        }
    }
    while n.sched.now < limit {
        let t = n.sched.now + 64;
        n.run_until(t);
        if B::cpu(n).next_pc == done && !B::cpu(n).halted {
            result.returned = true;
            break;
        }
    }
    for i in 0..=14 {
        result.r[i] = B::cpu(n).r[i];
    }
    result.r[15] = B::cpu(n).next_pc;
    result.cpsr = B::cpu(n).cpsr;
    result
}

fn run_case(c: &Case, hle: bool) -> Outcome {
    let mut n = machine(hle);
    if let Some(setup) = &c.setup {
        setup(&mut n);
    }
    let mut result = if c.arm9 { run_cpu::<Arm9Bus>(&mut n, c, CODE9) } else { run_cpu::<Arm7Bus>(&mut n, c, CODE7) };
    for &(a, len) in &c.windows {
        result.mem.push(get(&mut n, a, len));
    }
    if let Some(readback) = &c.readback {
        result.words = readback(&mut n);
    }
    for w in &c.watch {
        // the ARM7's own RAM (its stacks) is only on its bus
        let v = if (w.a >> 24) == 3 { r32_7(&mut n, w.a) } else { r32(&mut n, w.a) };
        result.words.push(v & w.mask);
    }
    result
}

fn hexdiff(a: &[u8], b: &[u8]) -> String {
    for i in 0..a.len().min(b.len()) {
        if a[i] != b[i] {
            return format!("first difference at +0x{:04X}: {:02X} vs {:02X}", i, a[i], b[i]);
        }
    }
    format!("lengths {} vs {}", a.len(), b.len())
}

fn run(c: &Case) {
    let tag = String::from(if c.arm9 { "ARM9 " } else { "ARM7 " }) + &c.name;
    let hle = run_case(c, true);
    check(
        hle.returned == c.expect_return,
        &format!("{}: HLE {}", tag, if c.expect_return { "returns" } else { "keeps waiting" }),
        &format!("pc={}", h(hle.r[15])),
    );
    for (wi, exp) in c.expect_mem.iter().enumerate() {
        if exp.len() > 0 {
            check(
                hle.mem[wi] == *exp,
                &format!("{}: HLE output window {} as expected", tag, wi),
                &hexdiff(&hle.mem[wi], exp),
            );
        }
    }
    for &(ri, v) in &c.expect_regs {
        let got = if ri == 16 { hle.cpsr } else { hle.r[ri as usize] };
        check(
            got == v,
            &format!("{}: HLE {} = {}", tag, if ri == 16 { String::from("cpsr") } else { format!("r{}", ri) }, h(v)),
            &format!("got {}", h(got)),
        );
    }
    let watched = hle.words.len() - c.watch.len();
    for (i, w) in c.watch.iter().enumerate() {
        check(
            hle.words[watched + i] == w.expect,
            &format!("{}: HLE {} = {}", tag, w.name, h(w.expect)),
            &format!("got {}", h(hle.words[watched + i])),
        );
    }
    if !have_real.get() {
        return;
    }
    let real = run_case(c, false);
    check(
        real.returned == hle.returned,
        &format!("{}: returns like the real BIOS", tag),
        &format!("real {} hle {}", real.returned, hle.returned),
    );
    if !real.returned {
        return;
    }
    for i in 0..=15 {
        if (c.ignore & (1u32 << i)) == 0 {
            check(
                real.r[i] == hle.r[i],
                &format!("{}: r{} matches the real BIOS", tag, i),
                &format!("real {} hle {}", h(real.r[i]), h(hle.r[i])),
            );
        }
    }
    if (c.ignore & (1u32 << 16)) == 0 {
        check(
            real.cpsr == hle.cpsr,
            &format!("{}: cpsr matches the real BIOS", tag),
            &format!("real {} hle {}", h(real.cpsr), h(hle.cpsr)),
        );
    }
    for wi in 0..real.mem.len() {
        check(
            real.mem[wi] == hle.mem[wi],
            &format!("{}: memory window {} matches the real BIOS", tag, wi),
            &hexdiff(&real.mem[wi], &hle.mem[wi]),
        );
    }
    for wi in 0..real.words.len() {
        let what = if wi < watched { format!("readback word {}", wi) } else { c.watch[wi - watched].name.clone() };
        check(
            real.words[wi] == hle.words[wi],
            &format!("{}: {} matches the real BIOS", tag, what),
            &format!("real {} hle {}", h(real.words[wi]), h(hle.words[wi])),
        );
    }
}

fn base_case(name: &str, arm9: bool, num: u32) -> Case {
    Case {
        name: name.to_string(),
        arm9: arm9,
        num: num,
        regs: default_regs(),
        expect_return: true,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// Stream generators (the expected output is known by construction)

fn rng_rand(max: isize) -> isize {
    rng.with(|r| rand(&mut r.borrow_mut(), max))
}

fn random_bytes(n: isize, alphabet: isize) -> Vec<u8> {
    let mut result = Vec::new();
    for _ in 0..n {
        result.push(rng_rand(alphabet - 1) as u8);
    }
    result
}

fn header(kind: isize, size: isize) -> Vec<u8> {
    let v = kind as u32 | ((size as u32) << 8);
    vec![(v & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, ((v >> 16) & 0xFF) as u8, (v >> 24) as u8]
}

/// The first `len` bytes of the expected output, zero-padded.
fn window(d: &[u8], len: isize) -> Vec<u8> {
    let mut result = d[0..(len as usize).min(d.len())].to_vec();
    while (result.len() as isize) < len {
        result.push(0);
    }
    result
}

/// What a 16-bit-write decompressor leaves: an odd last byte stays in its
/// half-built halfword and is never stored.
fn even(d: &[u8]) -> Vec<u8> {
    d[0..(d.len() & !1)].to_vec()
}

fn pad4(s: &mut Vec<u8>) {
    while (s.len() & 3) != 0 {
        s.push(0);
    }
}

/// A random valid LZ77 stream: literals and back-references
/// (distance >= min_disp) over what has been produced so far. The
/// expected output runs to the end of the last token, past `size`, as
/// the console's decompressors write it.
fn lz77_stream(size: isize, min_disp: isize) -> (Vec<u8>, Vec<u8>) {
    let mut data: Vec<u8> = Vec::new();
    let mut s = header(0x10, size);
    while (data.len() as isize) < size {
        let flag_at = s.len();
        s.push(0);
        let mut flags = 0u8;
        for blk in 0..8 {
            if data.len() as isize >= size {
                break;
            }
            let disp = if data.len() > 0 { 1 + rng_rand((data.len() as isize).min(4096) - 1) } else { 0 };
            if disp >= min_disp && rng_rand(1) == 1 {
                let length = 3 + rng_rand(15);
                flags = flags | (0x80u8 >> blk);
                s.push((((length - 3) << 4) | ((disp - 1) >> 8)) as u8);
                s.push(((disp - 1) & 0xFF) as u8);
                for _ in 0..length {
                    data.push(data[data.len() - disp as usize]);
                }
            } else {
                let b = rng_rand(255) as u8;
                s.push(b);
                data.push(b);
            }
        }
        s[flag_at] = flags;
    }
    pad4(&mut s);
    (s, data)
}

fn rl_stream(size: isize) -> (Vec<u8>, Vec<u8>) {
    let mut data: Vec<u8> = Vec::new();
    let mut s = header(0x30, size);
    while (data.len() as isize) < size {
        if rng_rand(1) == 1 {
            let n = 3 + rng_rand(127);
            let b = rng_rand(255) as u8;
            s.push((0x80 | (n - 3)) as u8);
            s.push(b);
            for _ in 0..n {
                data.push(b);
            }
        } else {
            let n = 1 + rng_rand(127);
            s.push((n - 1) as u8);
            for _ in 0..n {
                let b = rng_rand(255) as u8;
                s.push(b);
                data.push(b);
            }
        }
    }
    pad4(&mut s);
    (s, data)
}

/// A complete binary tree in BFS order (node i at table offset i, the
/// size byte being "node 0"), depth 4 for 4-bit data (16 leaves, one per
/// nibble) or depth 5 for 8-bit (32 random symbols), then a random
/// bitstream decoded here for the expected output.
fn huff_stream(size: isize, bits: isize) -> (Vec<u8>, Vec<u8>) {
    let depth: isize = if bits == 4 { 4 } else { 5 };
    let leaves: isize = 1 << depth;
    let mut syms: Vec<u8>;
    if bits == 4 {
        syms = (0u8..=15u8).collect();
        rng.with(|r| shuffle(&mut r.borrow_mut(), &mut syms));
    } else {
        syms = random_bytes(leaves, 256);
    }
    let mut s = header(0x20 | bits, size);
    let mut table = vec![0u8; (2 * leaves) as usize];
    table[0] = (leaves - 1) as u8; // (2 * leaves) / 2 - 1
    for i in 1..leaves {
        let mut node = (i - (i & !1) / 2 - 1) as u8;
        if i >= leaves / 2 {
            node = node | 0xC0; // both children are data
        }
        table[i as usize] = node;
    }
    for k in 0..leaves {
        table[(leaves + k) as usize] = syms[k as usize];
    }
    s.extend_from_slice(&table);
    let mut data: Vec<u8> = Vec::new();
    let mut outw = 0u32;
    let mut outbits: isize = 0;
    let mut produced: isize = 0;
    let mut bitstream: Vec<u32> = Vec::new();
    let mut cur = 0u32;
    let mut nb: isize = 0;
    while produced < size {
        let leaf = rng_rand(leaves - 1);
        for d in (0..=depth - 1).rev() {
            cur = (cur << 1) | ((leaf >> d) & 1) as u32;
            nb += 1;
            if nb == 32 {
                bitstream.push(cur);
                cur = 0;
                nb = 0;
            }
        }
        outw = outw | ((syms[leaf as usize] as u32) << outbits);
        outbits += bits;
        if outbits == 32 {
            for i in 0..=3 {
                data.push(((outw >> (8 * i)) & 0xFF) as u8);
            }
            produced += 4;
            outw = 0;
            outbits = 0;
        }
    }
    if nb > 0 {
        bitstream.push(cur << (32 - nb));
    }
    for w in bitstream {
        for i in 0..=3 {
            s.push(((w >> (8 * i)) & 0xFF) as u8);
        }
    }
    (s, data)
}

// ---------------------------------------------------------------------------
// Guest code the cases install

/// CB+0 open, +8 close (logs its r0 at +20, returns 0), +24 get8,
/// +32 get16, +40 get32, +48 Thumb get8, +52 open failing with -1,
/// +60 close failing with -1, +0x80 open storing its mode, state, I and F
/// bits at +0x94. Tables at INFO+0x100 (ARM), +0x120 (Thumb get8, and an
/// always-null close) and +0x180 (the open at +0x80).
fn install_callbacks(n: &mut Nds) {
    let code = [
        0xE5900000u32,
        0xE12FFF1Eu32, // open: ldr r0,[r0]
        0xE58F0004u32,
        0xE3A00000u32,
        0xE12FFF1Eu32,
        0, // close
        0xE5D00000u32,
        0xE12FFF1Eu32, // get8
        0xE1D000B0u32,
        0xE12FFF1Eu32, // get16
        0xE5900000u32,
        0xE12FFF1Eu32, // get32
        0x47707800u32, // thumb get8
        0xE3E00000u32,
        0xE12FFF1Eu32, // open -> -1
        0xE3E00000u32,
        0xE12FFF1Eu32, // close -> -1
    ];
    for (i, &w) in code.iter().enumerate() {
        w32(n, CB + (i * 4) as u32, w);
    }
    w32(n, CB + 20, 0xDEADBEEFu32);
    for (i, &w) in [CB, CB + 8, CB + 24, CB + 32, CB + 40].iter().enumerate() {
        w32(n, INFO + 0x100 + (i * 4) as u32, w);
    }
    for (i, &w) in [CB, 0u32, CB + 49, CB + 32, CB + 40].iter().enumerate() {
        w32(n, INFO + 0x120 + (i * 4) as u32, w);
    }
    for (i, &w) in [CB + 52, CB + 8, CB + 24, CB + 32, CB + 40].iter().enumerate() {
        w32(n, INFO + 0x140 + (i * 4) as u32, w);
    }
    for (i, &w) in [CB, CB + 60, CB + 24, CB + 32, CB + 40].iter().enumerate() {
        w32(n, INFO + 0x160 + (i * 4) as u32, w);
    }
    for (i, &w) in [
        0xE10FC000u32, // mrs r12, cpsr
        0xE20CC0FFu32, // and r12, r12, #0xFF
        0xE58FC004u32, // str r12, [pc, #4]
        0xE5900000u32, // ldr r0, [r0]
        0xE12FFF1Eu32, // bx lr
        0xFFFFFFFFu32,
    ]
    .iter()
    .enumerate()
    {
        w32(n, CB + 0x80 + (i * 4) as u32, w);
    }
    for (i, &w) in [CB + 0x80, CB + 8, CB + 24, CB + 32, CB + 40].iter().enumerate() {
        w32(n, INFO + 0x180 + (i * 4) as u32, w);
    }
}

fn flags_addr(arm9: bool) -> u32 {
    if arm9 { DTCM_BASE + 0x3FF8 } else { 0x0380FFF8u32 }
}

/// Acknowledge IE & IF, OR them into the BIOS check word, count the call
/// in the word below it.
fn install_irq_handler(n: &mut Nds, arm9: bool) {
    let code = [
        0xE3A0C301u32,
        0xE59C1210u32,
        0xE59C2214u32,
        0xE0011002u32,
        0xE58C1214u32,
        0xE59F0018u32,
        0xE5902000u32,
        0xE1822001u32,
        0xE5802000u32,
        0xE5102004u32,
        0xE2822001u32,
        0xE5002004u32,
        0xE12FFF1Eu32,
        flags_addr(arm9),
    ];
    let base = HANDLER + if arm9 { 0u32 } else { 0x100u32 };
    for (i, &w) in code.iter().enumerate() {
        w32(n, base + (i * 4) as u32, w);
    }
    if arm9 {
        w32(n, DTCM_BASE + 0x3FFC, base);
        w32(n, DTCM_BASE + 0x3FF8, 0);
        w32(n, DTCM_BASE + 0x3FF4, 0);
    } else {
        w32_7(n, 0x0380FFFCu32, base);
        w32_7(n, 0x0380FFF8u32, 0);
        w32_7(n, 0x0380FFF4u32, 0);
    }
}

/// Timer 0 with its IRQ enabled, overflowing every 16 x 1024 system
/// cycles: rarely enough that no second IRQ lands between the SWI's
/// return and the end of the run, whichever BIOS ran it.
fn start_timer0(n: &mut Nds, arm9: bool) {
    if arm9 {
        w32(n, 0x04000210u32, 1u32 << 3);
        w32(n, 0x04000100u32, 0x00C3FFF0u32);
    } else {
        w32_7(n, 0x04000210u32, 1u32 << 3);
        w32_7(n, 0x04000100u32, 0x00C3FFF0u32);
    }
}

fn set_ime(n: &mut Nds, arm9: bool, v: u32) {
    if arm9 { w32(n, 0x04000208u32, v) } else { w32_7(n, 0x04000208u32, v) }
}

/// Check word, handler call count, IME, IF.
fn irq_words(arm9: bool) -> Readback {
    readback(move |n| {
        let f = flags_addr(arm9);
        if arm9 {
            vec![r32(n, f), r32(n, f - 4), r32(n, 0x04000208u32)]
        } else {
            vec![r32_7(n, f), r32_7(n, f - 4), r32_7(n, 0x04000208u32)]
        }
    })
}

// The probing IRQ handler: on its first call it logs what a handler can see,
// then it does install_irq_handler's work. Log words (at `log`):
//   0       calls so far
//   1-13    r0-r12 as the handler was entered
//   14, 15  its cpsr and spsr
//   16      sp_irq as the handler was entered
//   17-22   the six words the BIOS stored there (r0-r3, r12, lr)
//   23, 24  the Supervisor sp and lr
//   25      the System sp
const LOG_COUNT: u32 = 0u32;
const LOG_R0: u32 = 1u32;
const LOG_CPSR: u32 = 14u32;
const LOG_SPSR: u32 = 15u32;
const LOG_SP_IRQ: u32 = 16u32;
const LOG_SAVED: u32 = 17u32;
const LOG_SP_SVC: u32 = 23u32;
const LOG_LR_SVC: u32 = 24u32;
const LOG_SP_SYS: u32 = 25u32;
const LOG_WORDS: isize = 26;

fn log_addr(arm9: bool) -> u32 {
    LOG + if arm9 { 0u32 } else { 0x100u32 }
}

/// `check_word`: the BIOS check word; the handler pointer is the word
/// above it and the call count irq_words reads the word below.
fn install_probe_handler(n: &mut Nds, arm9: bool, check_word: u32) {
    let code = [
        0xE92D5FFFu32,  // stmfd sp!, {r0-r12, lr}
        0xE10F8000u32,  // mrs   r8, cpsr
        0xE14F9000u32,  // mrs   r9, spsr
        0xE59F40B4u32,  // ldr   r4, log
        0xE5945000u32,  // ldr   r5, [r4]
        0xE2856001u32,  // add   r6, r5, #1
        0xE5846000u32,  // str   r6, [r4]           ; calls
        0xE3550000u32,  // cmp   r5, #0
        0x1A00001Au32,  // bne   ack                ; only the first call logs
        0xE5848038u32,  // str   r8, [r4, #56]      ; cpsr
        0xE584903Cu32,  // str   r9, [r4, #60]      ; spsr
        0xE28DA038u32,  // add   r10, sp, #56
        0xE584A040u32,  // str   r10, [r4, #64]     ; sp_irq at entry
        0xE3A05000u32,  // mov   r5, #0
        0xE79D6105u32,  // 1: ldr r6, [sp, r5, lsl #2]
        0xE0847105u32,  // add   r7, r4, r5, lsl #2
        0xE5876004u32,  // str   r6, [r7, #4]       ; r0-r12
        0xE2855001u32,  // add   r5, r5, #1
        0xE355000Du32,  // cmp   r5, #13
        0xBAFFFFF9u32,  // blt   1b
        0xE3A05000u32,  // mov   r5, #0
        0xE79A6105u32,  // 2: ldr r6, [r10, r5, lsl #2]
        0xE0847105u32,  // add   r7, r4, r5, lsl #2
        0xE5876044u32,  // str   r6, [r7, #68]      ; the BIOS's six words
        0xE2855001u32,  // add   r5, r5, #1
        0xE3550006u32,  // cmp   r5, #6
        0xBAFFFFF9u32,  // blt   2b
        0xE3C8601Fu32,  // bic   r6, r8, #0x1F
        0xE3866013u32,  // orr   r6, r6, #0x13
        0xE121F006u32,  // msr   cpsr_c, r6         ; Supervisor
        0xE584D05Cu32,  // str   sp, [r4, #92]
        0xE584E060u32,  // str   lr, [r4, #96]
        0xE386601Fu32,  // orr   r6, r6, #0x1F
        0xE121F006u32,  // msr   cpsr_c, r6         ; System
        0xE584D064u32,  // str   sp, [r4, #100]
        0xE121F008u32,  // msr   cpsr_c, r8         ; back to IRQ
        0xE3A0C301u32,  // ack: mov r12, #0x04000000
        0xE59C1210u32,  // ldr   r1, [r12, #0x210]
        0xE59C2214u32,  // ldr   r2, [r12, #0x214]
        0xE0011002u32,  // and   r1, r1, r2
        0xE58C1214u32,  // str   r1, [r12, #0x214]  ; acknowledge IE & IF
        0xE59F0020u32,  // ldr   r0, check
        0xE5902000u32,  // ldr   r2, [r0]
        0xE1822001u32,  // orr   r2, r2, r1
        0xE5802000u32,  // str   r2, [r0]           ; into the check word
        0xE5102004u32,  // ldr   r2, [r0, #-4]
        0xE2822001u32,  // add   r2, r2, #1
        0xE5002004u32,  // str   r2, [r0, #-4]      ; irq_words' call count
        0xE8BD5FFFu32,  // ldmfd sp!, {r0-r12, lr}
        0xE12FFF1Eu32,  // bx    lr
        log_addr(arm9), // log:
        check_word,     // check:
    ];
    let base = HANDLER + if arm9 { 0x400u32 } else { 0x600u32 };
    for (i, &w) in code.iter().enumerate() {
        w32(n, base + (i * 4) as u32, w);
    }
    for i in 0..LOG_WORDS {
        w32(n, log_addr(arm9) + (i * 4) as u32, 0);
    }
    for (a, v) in [(check_word + 4, base), (check_word, 0u32), (check_word - 4, 0u32)] {
        if arm9 { w32(n, a, v) } else { w32_7(n, a, v) }
    }
}

/// The stacks run_cpu gives a case (svc, irq, sys).
#[derive(Clone, Copy)]
struct StackTops {
    svc: u32,
    irq: u32,
    sys: u32,
}

fn stack_tops(arm9: bool) -> StackTops {
    if arm9 {
        StackTops { svc: DTCM_BASE + 0x3F00, irq: DTCM_BASE + 0x3E00, sys: DTCM_BASE + 0x3D00 }
    } else {
        StackTops { svc: 0x0380FF00u32, irq: 0x0380FE00u32, sys: 0x0380F000u32 }
    }
}

fn fill_stack(n: &mut Nds, arm9: bool, top: u32) {
    for k in 1u32..=16 {
        if arm9 { w32(n, top - 4 * k, SENTINEL) } else { w32_7(n, top - 4 * k, SENTINEL) }
    }
}

fn watch(c: &mut Case, name: &str, a: u32, expect: u32, mask: u32) {
    c.watch.push(Watch { name: name.to_string(), a: a, expect: expect, mask: mask });
}

fn caller_cpsr(c: &Case) -> u32 {
    (CpuMode::Sys as u32)
        | (if c.irqs_on { 0u32 } else { FLAG_I })
        | FLAG_F
        | (if c.thumb { FLAG_T } else { 0u32 })
        | c.flags
}

/// What the SWI dispatcher leaves for a SWI that runs as guest code: four
/// words on the Supervisor stack, two on the caller's, and the caller's
/// r2, r11, r12, sp, lr and status on return. Call once the case's
/// registers, state and setup are final.
fn expect_swi_frame(c: &mut Case) {
    let t = stack_tops(c.arm9);
    let code = if c.arm9 { CODE9 } else { CODE7 };
    let arm9 = c.arm9;
    let prev = c.setup.clone();
    c.setup = Some(Rc::new(move |n: &mut Nds| {
        for top in [t.svc, t.irq, t.sys] {
            fill_stack(n, arm9, top);
        }
        if let Some(prev) = &prev {
            prev(n);
        }
    }));
    let (ret, r12, r11, r2, cc) =
        (code + if c.thumb { 2u32 } else { 4u32 }, c.regs[12], c.regs[11], c.regs[2], caller_cpsr(c));
    watch(c, "SVC stack: return address", t.svc - 4, ret, 0xFFFFFFFFu32);
    watch(c, "SVC stack: caller's r12", t.svc - 8, r12, 0xFFFFFFFFu32);
    watch(c, "SVC stack: caller's r11", t.svc - 12, r11, 0xFFFFFFFFu32);
    watch(c, "SVC stack: caller's status", t.svc - 16, cc, 0xFFFFFFFFu32);
    watch(c, "SVC stack: a fifth word (none)", t.svc - 20, SENTINEL, 0xFFFFFFFFu32);
    watch(c, "caller's stack: lr", t.sys - 4, 0x0E0E0E0Eu32, 0xFFFFFFFFu32);
    watch(c, "caller's stack: r2", t.sys - 8, r2, 0xFFFFFFFFu32);
    c.expect_regs.extend([(2, r2), (11, r11), (12, r12), (13, t.sys), (14, 0x0E0E0E0Eu32), (16, cc)]);
}

/// IntrWait's registers after the return: r0 = 1, r1 the flags waited
/// for, r3 the caller's (ARM7) or the end of the DTCM (ARM9).
fn expect_intr_wait_regs(c: &mut Case, mask: u32) {
    if c.expect_return {
        let r3 = if c.arm9 { DTCM_BASE + 0x4000 } else { c.regs[3] };
        c.expect_regs.extend([(0, 1u32), (1, mask), (3, r3)]);
    }
}

fn setup<F: Fn(&mut Nds) + 'static>(f: F) -> Setup {
    Some(Rc::new(f))
}
fn readback<F: Fn(&mut Nds) -> Vec<u32> + 'static>(f: F) -> Readback {
    Some(Rc::new(f))
}

// ---------------------------------------------------------------------------
// Cases

fn div_cases() {
    let pairs = [
        (1234i32, 10i32),
        (-1234i32, 10i32),
        (1234i32, -10i32),
        (-1234i32, -10i32),
        (0i32, 7i32),
        (7i32, 7i32),
        (1i32, 3i32),
        (i32::MIN, -1i32),
        (i32::MIN, 1i32),
        (i32::MAX, 2i32),
        (100000i32, 3i32),
        (-5i32, 2i32),
        (0x12345678i32, 0x1234i32),
    ];
    for arm9 in [true, false] {
        for &(a, b) in &pairs {
            let mut c = base_case(&format!("Div({}, {})", a, b), arm9, 0x09);
            c.regs[0] = a as u32;
            c.regs[1] = b as u32;
            let q = a as i64 / b as i64;
            c.expect_regs = vec![
                (0, (q & 0xFFFFFFFF) as u32),
                (1, ((a as i64 % b as i64) & 0xFFFFFFFF) as u32),
                (3, (q.abs() & 0xFFFFFFFF) as u32),
            ];
            run(&c);
        }
    }
}

fn div_random_cases() {
    let mut r = init_rand(0xD1D);
    for arm9 in [true, false] {
        for _ in 0..40 {
            let a = ((next(&mut r) & 0xFFFFFFFFu64) as u32 as i32) >> rand(&mut r, 31);
            let mut b = ((next(&mut r) & 0xFFFFFFFFu64) as u32 as i32) >> rand(&mut r, 31);
            if b == 0 {
                b = 3;
            }
            let mut c = base_case(&format!("Div({}, {})", a, b), arm9, 0x09);
            c.regs[0] = a as u32;
            c.regs[1] = b as u32;
            run(&c);
            let x = ((next(&mut r) & 0xFFFFFFFFu64) as u32) >> rand(&mut r, 31);
            let mut d = base_case(&format!("Sqrt({})", h(x)), arm9, 0x0D);
            d.regs[0] = x;
            d.expect_regs = vec![(0, (x as f64).sqrt().floor() as u32)];
            d.ignore = (1 << 1) | (1 << 3); // scratch registers
            run(&d);
        }
        // A zero denominator: the console only comes back for |numerator| <= 1
        for a in [0i32, 1, -1] {
            let mut c = base_case(&format!("Div({}, 0)", a), arm9, 0x09);
            c.regs[0] = a as u32;
            c.regs[1] = 0;
            c.limit = 200_000;
            run(&c);
        }
    }
}

fn sqrt_cases() {
    for arm9 in [true, false] {
        for x in [
            0u32,
            1,
            2,
            3,
            4,
            15,
            16,
            17,
            0xFF,
            0xFFFF,
            0x10000,
            0x12345678,
            0x40000000,
            0x7FFFFFFF,
            0xFFFFFFFFu32,
            0xFFFE0001u32,
        ] {
            let mut c = base_case(&format!("Sqrt({})", h(x)), arm9, 0x0D);
            c.regs[0] = x;
            c.expect_regs = vec![(0, (x as f64).sqrt().floor() as u32)];
            c.ignore = (1 << 1) | (1 << 3); // scratch registers
            run(&c);
        }
    }
}

fn copy_cases() {
    let data = Rc::new(random_bytes(0x400, 256));
    for arm9 in [true, false] {
        for (name, ctrl, fast) in [
            ("CpuSet copy32 x37", 37u32 | (1u32 << 26), false),
            ("CpuSet fill32 x21", 21u32 | (5u32 << 24), false),
            ("CpuSet copy16 x41", 41u32, false),
            ("CpuSet fill16 x13", 13u32 | (1u32 << 24), false),
            ("CpuSet count 0", 1u32 << 26, false),
            ("CpuFastSet copy x45", 45u32, true),
            ("CpuFastSet fill x19", 19u32 | (1u32 << 24), true),
            ("CpuFastSet copy x8", 8u32, true),
        ] {
            let mut c = base_case(name, arm9, if fast { 0x0C } else { 0x0B });
            if !fast {
                c.ignore = 1 << 3; // CpuSet: r3 = a BIOS-internal address
            }
            c.regs[0] = SRC;
            c.regs[1] = DST;
            c.regs[2] = ctrl;
            let d = data.clone();
            c.setup = setup(move |n| put(n, SRC, &d));
            c.windows = vec![(DST, 0x140)];
            let mut exp = vec![0u8; 0x140];
            let count = (ctrl & 0x1FFFFF) as usize;
            let unit = if fast || (ctrl & (1u32 << 26)) != 0 { 4 } else { 2 };
            let fill = (ctrl & (1u32 << 24)) != 0;
            for i in 0..count * unit {
                exp[i] = if fill { data[i % unit] } else { data[i] };
            }
            c.expect_mem = vec![exp];
            run(&c);
        }
    }
    // The ARM7 refuses sources in the BIOS; the ARM9 has nothing to refuse.
    let mut c = base_case("CpuSet from the BIOS area", false, 0x0B);
    c.ignore = 1 << 3;
    c.regs[0] = 0x1000;
    c.regs[1] = DST;
    c.regs[2] = 16u32 | (1u32 << 26);
    c.windows = vec![(DST, 0x40)];
    c.expect_mem = vec![vec![0u8; 0x40]];
    run(&c);
}

fn crc_cases() {
    let data = Rc::new(random_bytes(0x100, 256));
    for arm9 in [true, false] {
        for (init, len) in [(0xFFFFu32, 0x100u32), (0u32, 2u32), (0x1234u32, 0x3Eu32), (0xFFFFu32, 0u32)] {
            let mut c = base_case(&format!("GetCRC16({}, len {})", h(init), len), arm9, 0x0E);
            c.regs[0] = init;
            c.regs[1] = SRC;
            c.regs[2] = len;
            let d = data.clone();
            c.setup = setup(move |n| put(n, SRC, &d));
            let mut crc = init;
            for i in 0..len as usize {
                crc = crc ^ data[i] as u32;
                for _ in 0..=7 {
                    crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u32 } else { crc >> 1 };
                }
            }
            c.expect_regs = vec![(0, crc)];
            run(&c);
        }
    }
}

fn bitunpack_cases() {
    let data = Rc::new(random_bytes(16, 256));
    for arm9 in [true, false] {
        for (sw, dw, offset) in [
            (1isize, 4isize, 0u32),
            (1, 8, 0x80000001u32),
            (2, 8, 3u32),
            (4, 8, 0x10u32),
            (4, 16, 0x80000000u32),
            (8, 32, 0x12345u32),
            (2, 4, 1u32),
            (8, 8, 0u32),
        ] {
            let mut c = base_case(&format!("BitUnPack {}->{} {}", sw, dw, h(offset)), arm9, 0x10);
            c.regs[0] = SRC;
            c.regs[1] = DST;
            c.regs[2] = INFO;
            let src_len = 8isize;
            let d = data.clone();
            c.setup = setup(move |n| {
                put(n, SRC, &d);
                w16(n, INFO, src_len as u16);
                w8(n, INFO + 2, sw as u8);
                w8(n, INFO + 3, dw as u8);
                w32(n, INFO + 4, offset);
            });
            c.windows = vec![(DST, 0x100)];
            let mut exp = vec![0u8; 0x100];
            let mut o = 0usize;
            let mut acc = 0u64;
            let mut nbits: isize = 0;
            for i in 0..src_len as usize {
                let mut b: isize = 0;
                while b < 8 {
                    let v = ((data[i] as u32) >> b) & ((1u32 << sw) - 1);
                    let e = if v != 0 || (offset & 0x80000000u32) != 0 { v + (offset & 0x7FFFFFFF) } else { 0 };
                    let m = if dw == 32 { 0xFFFFFFFFu32 } else { (1u32 << dw) - 1 };
                    acc = acc | (((e & m) as u64) << nbits);
                    nbits += dw;
                    if nbits >= 32 {
                        for k in 0..=3 {
                            exp[o + k] = ((acc >> (8 * k)) & 0xFF) as u8;
                        }
                        o += 4;
                        acc = 0;
                        nbits = 0;
                    }
                    b += sw;
                }
            }
            c.expect_mem = vec![exp];
            run(&c);
        }
    }
}

fn decompress_cases() {
    for arm9 in [true, false] {
        for size in [1isize, 37, 0x200, 0x1000] {
            {
                let (s, d) = lz77_stream(size, 1);
                let mut c = base_case(&format!("LZ77UnCompReadNormalWrite8bit {}", size), arm9, 0x11);
                c.ignore = 1 << 3;
                c.regs[0] = SRC;
                c.regs[1] = DST;
                c.setup = setup(move |n| put(n, SRC, &s));
                c.windows = vec![(DST, size + 0x90)];
                c.expect_mem = vec![window(&d, size + 0x90)];
                run(&c);
            }
            {
                let (s, d) = rl_stream(size);
                let mut c = base_case(&format!("RLUnCompReadNormalWrite8bit {}", size), arm9, 0x14);
                // BIOS-internal values: r3 (ARM9), r0 and r3 (ARM7)
                c.ignore = if arm9 { 1 << 3 } else { (1 << 0) | (1 << 3) };
                c.regs[0] = SRC;
                c.regs[1] = DST;
                c.setup = setup(move |n| put(n, SRC, &s));
                c.windows = vec![(DST, size + 0x90)];
                c.expect_mem = vec![window(&d, size + 0x90)];
                run(&c);
            }
        }
        if arm9 {
            for size in [1isize, 2, 37, 0x100] {
                let d = random_bytes(size, 256);
                let mut s8 = header(0x81, size);
                let mut prev = 0u8;
                for (i, &b) in d.iter().enumerate() {
                    s8.push(if i == 0 { b } else { b - prev });
                    prev = b;
                }
                pad4(&mut s8);
                let mut c = base_case(&format!("Diff8bitUnFilterWrite8bit {}", size), arm9, 0x16);
                c.ignore = 1 << 3;
                c.regs[0] = SRC;
                c.regs[1] = DST;
                c.setup = setup(move |n| put(n, SRC, &s8));
                c.windows = vec![(DST, size + 0x90)];
                c.expect_mem = vec![window(&d, size + 0x90)];
                run(&c);
            }
            for size in [2isize, 4, 38, 0x100] {
                let d = random_bytes(size, 256);
                let mut s16 = header(0x82, size);
                let mut prev = 0u16;
                for i in (0..=(size - 2) as usize).step_by(2) {
                    let v = d[i] as u16 | ((d[i + 1] as u16) << 8);
                    let e = if i == 0 { v } else { v - prev };
                    s16.push((e & 0xFF) as u8);
                    s16.push((e >> 8) as u8);
                    prev = v;
                }
                pad4(&mut s16);
                let mut c = base_case(&format!("Diff16bitUnFilter {}", size), arm9, 0x18);
                c.ignore = 1 << 3;
                c.regs[0] = SRC;
                c.regs[1] = DST;
                c.setup = setup(move |n| put(n, SRC, &s16));
                c.windows = vec![(DST, size + 0x90)];
                c.expect_mem = vec![window(&d, size + 0x90)];
                run(&c);
            }
        }
    }
}

fn callback_cases() {
    for arm9 in [true, false] {
        for thumb_cb in [false, true] {
            let table = INFO + if thumb_cb { 0x120u32 } else { 0x100u32 };
            let suffix = if thumb_cb { " (Thumb get8, no close)" } else { "" };
            for size in [2isize, 38, 0x200, 0x800] {
                {
                    let (s, d) = lz77_stream(size, 2);
                    let mut c =
                        base_case(&format!("LZ77UnCompReadByCallbackWrite16bit {}{}", size, suffix), arm9, 0x12);
                    c.regs[0] = SRC;
                    c.regs[1] = DST;
                    c.regs[2] = 0x12345678;
                    c.regs[3] = table;
                    c.setup = setup(move |n| {
                        put(n, SRC, &s);
                        install_callbacks(n);
                    });
                    c.windows = vec![(DST, size + 0x90)];
                    c.readback = readback(|n| vec![r32(n, CB + 20)]);
                    c.expect_mem = vec![window(&even(&d), size + 0x90)];
                    c.ignore = 1 << 3;
                    c.expect_regs = vec![(0, size as u32)];
                    run(&c);
                }
                {
                    let (s, d) = rl_stream(size);
                    let mut c = base_case(&format!("RLUnCompReadByCallbackWrite16bit {}{}", size, suffix), arm9, 0x15);
                    c.regs[0] = SRC;
                    c.regs[1] = DST;
                    c.regs[2] = 0;
                    c.regs[3] = table;
                    c.setup = setup(move |n| {
                        put(n, SRC, &s);
                        install_callbacks(n);
                    });
                    c.windows = vec![(DST, size + 0x90)];
                    c.readback = readback(|n| vec![r32(n, CB + 20)]);
                    c.expect_mem = vec![window(&even(&d), size + 0x90)];
                    c.ignore = 1 << 3;
                    c.expect_regs = vec![(0, size as u32)];
                    run(&c);
                }
            }
            for (size, bits) in [(4isize, 8isize), (0x40, 4), (0x200, 8), (0x400, 4)] {
                let (s, d) = huff_stream(size, bits);
                let mut c = base_case(&format!("HuffUnCompReadByCallback {}-bit {}{}", bits, size, suffix), arm9, 0x13);
                c.regs[0] = SRC;
                c.regs[1] = DST;
                c.regs[2] = INFO + 0x400;
                c.regs[3] = table;
                c.setup = setup(move |n| {
                    put(n, SRC, &s);
                    install_callbacks(n);
                });
                c.windows = vec![(DST, size + 8), (INFO + 0x400, 0x40)];
                c.readback = readback(|n| vec![r32(n, CB + 20)]);
                let mut e0 = d.clone();
                e0.extend(vec![0u8; 8]);
                c.expect_mem = vec![e0, Vec::new()];
                c.ignore = 1 << 3;
                c.expect_regs = vec![(0, size as u32)];
                run(&c);
            }
        }
        // open / close reporting errors
        for (name, table, num) in [
            ("LZ77 callback, open fails", INFO + 0x140, 0x12u32),
            ("LZ77 callback, close fails", INFO + 0x160, 0x12u32),
            ("RL callback, open fails", INFO + 0x140, 0x15u32),
            ("Huffman callback, close fails", INFO + 0x160, 0x13u32),
        ] {
            let (s, _) = if num == 0x13 {
                huff_stream(8, 8)
            } else if num == 0x12 {
                lz77_stream(16, 2)
            } else {
                rl_stream(16)
            };
            let mut c = base_case(name, arm9, num);
            c.regs[0] = SRC;
            c.regs[1] = DST;
            c.regs[2] = INFO + 0x400;
            c.regs[3] = table;
            c.setup = setup(move |n| {
                put(n, SRC, &s);
                install_callbacks(n);
            });
            c.windows = vec![(DST, 24)];
            c.expect_regs = vec![(0, 0xFFFFFFFFu32)];
            c.ignore = 1 << 3;
            run(&c);
        }
    }
}

/// ARM7 GetSineTable / GetPitchTable / GetVolumeTable: every index.
fn table_cases() {
    for (name, num, count) in
        [("GetSineTable", 0x1Au32, 64isize), ("GetPitchTable", 0x1Bu32, 768), ("GetVolumeTable", 0x1Cu32, 724)]
    {
        let mut hle_vals: Vec<u32> = Vec::new();
        let mut real_vals: Vec<u32> = Vec::new();
        let mut n_h = machine(true);
        let mut n_r = if have_real.get() { Some(machine(false)) } else { None };
        for i in 0..count {
            let mut c = base_case(name, false, num);
            c.regs[0] = i as u32;
            hle_vals.push(run_cpu::<Arm7Bus>(&mut n_h, &c, CODE7).r[0]);
            if have_real.get() {
                real_vals.push(run_cpu::<Arm7Bus>(n_r.as_mut().unwrap(), &c, CODE7).r[0]);
            }
        }
        if have_real.get() {
            let mut bad = 0isize;
            let mut first = String::new();
            for i in 0..count as usize {
                if hle_vals[i] != real_vals[i] {
                    if bad == 0 {
                        first = format!("index {}: real {} hle {}", i, h(real_vals[i]), h(hle_vals[i]));
                    }
                    bad += 1;
                }
            }
            check(
                bad == 0,
                &format!("ARM7 {}: all {} entries match the real BIOS", name, count),
                &format!("{} differ, {}", bad, first),
            );
        } else {
            check(*hle_vals.last().unwrap() != 0, &format!("ARM7 {}: table populated", name), "");
        }
    }
}

fn misc_cases() {
    for arm9 in [true, false] {
        {
            let mut c = base_case("IsDebugger", arm9, 0x0F);
            c.ignore = 1 << 3;
            let scratch = if arm9 { 0x027FFFF8u32 } else { 0x027FFFFAu32 };
            c.setup = setup(move |n| w16(n, scratch, 0x5A5A));
            c.windows = vec![(scratch, 2)];
            c.expect_regs = vec![(0, 0u32)];
            run(&c);
        }
        if arm9 {
            // with the data cache over the probe the BIOS reports 8 MB (GBATEK
            // "IsDebugger": "Fails on ARM9 when cache is enabled")
            let mut c = base_case("IsDebugger, data cache on", arm9, 0x0F);
            c.ignore = (1 << 1) | (1 << 3); // scratch registers: the BIOS leaves r1 = 3 on this path
            c.setup = setup(|n| {
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 6, 0, 0, 0x0400_0033u32); // I/O
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 6, 1, 0, 0x0200_002Fu32); // main RAM and mirrors, 16 MB
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 6, 2, 0, 0xFFFF_001Du32); // BIOS
                for r in 3u32..=7 {
                    <Arm9Bus as ArmBus>::cp15_write(n, 0, 6, r, 0, 0); // the firmware's others off
                }
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 2, 0, 0, 0x02); // D-cachable: main RAM
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 3, 0, 0, 0x02); // write-back
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 5, 0, 2, 0x333);
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 5, 0, 3, 0x333);
                let v = n.cp15.control | 1 | 4;
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 1, 0, 0, v);
            });
            c.expect_regs = vec![(0, 1u32)];
            run(&c);
            // only the mirror below cached (BlocksDS's regions: 4 MB cached at
            // 0x02000000, the 16 MB around it not)
            let mut c2 = c.clone();
            c2.name = String::from("IsDebugger, data cache on the mirror only");
            let c_setup = c.setup.clone();
            c2.setup = setup(move |n| {
                (c_setup.as_ref().unwrap())(n);
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 6, 3, 0, 0x0200_002Bu32); // region 3: 4 MB at 0x02000000
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 2, 0, 0, 0x08); // cached; region 1 (16 MB) not
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 3, 0, 0, 0x08);
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 5, 0, 2, 0x3333);
                <Arm9Bus as ArmBus>::cp15_write(n, 0, 5, 0, 3, 0x3333);
            });
            run(&c2);
        }
        for count in [1u32, 100, 0x1000] {
            let mut c = base_case(&format!("WaitByLoop({})", count), arm9, 0x03);
            c.regs[0] = count;
            c.expect_regs = vec![(0, 0u32)];
            run(&c);
        }
        {
            // Thumb caller: the comment byte comes from the halfword
            let mut c = base_case("Div from Thumb", arm9, 0x09);
            c.thumb = true;
            c.regs[0] = 1000;
            c.regs[1] = 7;
            c.expect_regs = vec![(0, 142u32), (1, 6u32), (3, 142u32)];
            run(&c);
        }
        {
            let mut c = base_case("LZ77 callback from Thumb", arm9, 0x12);
            c.thumb = true;
            let (s, d) = lz77_stream(40, 2);
            c.regs[0] = SRC;
            c.regs[1] = DST;
            c.regs[3] = INFO + 0x100;
            c.setup = setup(move |n| {
                put(n, SRC, &s);
                install_callbacks(n);
            });
            c.windows = vec![(DST, 0x40)];
            c.expect_mem = vec![window(&even(&d), 0x40)];
            c.ignore = 1 << 3;
            run(&c);
        }
    }
    for r0 in [0u32, 1] {
        let mut c = base_case(&format!("SoundBias({})", r0), false, 0x08);
        c.regs[0] = r0;
        c.regs[1] = 1;
        c.setup = setup(|n| <Arm7Bus as ArmBus>::write16(n, 0x04000504u32, 0x100));
        c.readback = readback(|n| vec![<Arm7Bus as ArmBus>::read16(n, 0x04000504u32)]);
        c.limit = 2_000_000;
        run(&c);
    }
    {
        let mut c = base_case("CustomPost(1)", true, 0x1F);
        c.regs[0] = 1;
        c.readback = readback(|n| vec![r32(n, 0x04000300u32) & 0xFF]);
        run(&c);
    }
}

fn irq_cases() {
    // IntrWait runs with IME=1 unless a case says otherwise, as a game's IRQ
    // setup leaves it. The BIOS only forces IME=1 in its flag checks, and the
    // ARM9 with r0 = 0 halts before the first one: with IME=0 that CP15 halt
    // never ends (GBATEK "Halt": the opcode hangs if IME=0).
    for arm9 in [true, false] {
        let f = flags_addr(arm9);
        {
            let mut c = base_case("IntrWait(1, timer 0)", arm9, 0x04);
            c.regs[0] = 1;
            c.regs[1] = 1u32 << 3;
            c.setup = setup(move |n| {
                install_irq_handler(n, arm9);
                set_ime(n, arm9, 1);
                start_timer0(n, arm9);
            });
            c.irqs_on = true;
            c.readback = irq_words(arm9);
            expect_intr_wait_regs(&mut c, 1u32 << 3);
            run(&c);
        }
        {
            // A wanted flag already in the check word: the ARM7 returns at once,
            // the ARM9 (GBATEK: bugged) still waits for an IRQ; with none coming
            // it never returns.
            let mut c = base_case("IntrWait(0, flag already set, no IRQ source)", arm9, 0x04);
            c.regs[0] = 0;
            c.regs[1] = 1u32 << 3;
            c.setup = setup(move |n| {
                install_irq_handler(n, arm9);
                set_ime(n, arm9, 1);
                if arm9 { w32(n, f, 1u32 << 3) } else { w32_7(n, f, 1u32 << 3) }
            });
            c.irqs_on = true;
            c.limit = 400_000;
            c.readback = irq_words(arm9);
            c.expect_return = !arm9;
            expect_intr_wait_regs(&mut c, 1u32 << 3);
            run(&c);
        }
        {
            let mut c = base_case("IntrWait(0, flag already set, timer running)", arm9, 0x04);
            c.regs[0] = 0;
            c.regs[1] = 1u32 << 3;
            c.setup = setup(move |n| {
                install_irq_handler(n, arm9);
                set_ime(n, arm9, 1);
                if arm9 {
                    w32(n, f, 1u32 << 3)
                } else {
                    w32_7(n, f, 1u32 << 3)
                }
                start_timer0(n, arm9);
            });
            c.irqs_on = true;
            c.readback = irq_words(arm9);
            expect_intr_wait_regs(&mut c, 1u32 << 3);
            run(&c);
        }
        {
            let mut c = base_case("IntrWait(1, flag already set, timer running)", arm9, 0x04);
            c.regs[0] = 1;
            c.regs[1] = 1u32 << 3;
            c.setup = setup(move |n| {
                install_irq_handler(n, arm9);
                set_ime(n, arm9, 1);
                if arm9 {
                    w32(n, f, 1u32 << 3)
                } else {
                    w32_7(n, f, 1u32 << 3)
                }
                start_timer0(n, arm9);
            });
            c.irqs_on = true;
            c.readback = irq_words(arm9);
            expect_intr_wait_regs(&mut c, 1u32 << 3);
            run(&c);
        }
        {
            let mut c = base_case("IntrWait(0, other flag set, timer running)", arm9, 0x04);
            c.regs[0] = 0;
            c.regs[1] = 1u32 << 3;
            c.setup = setup(move |n| {
                install_irq_handler(n, arm9);
                set_ime(n, arm9, 1);
                if arm9 {
                    w32(n, f, 1u32 << 4)
                } else {
                    w32_7(n, f, 1u32 << 4)
                }
                start_timer0(n, arm9);
            });
            c.irqs_on = true;
            c.readback = irq_words(arm9);
            expect_intr_wait_regs(&mut c, 1u32 << 3);
            run(&c);
        }
        // The check word's starting state against r0 and IME: which flags count,
        // (ARM9, r0 = 0) GBATEK's "doesn't work" path, and (ARM9, r0 = 0,
        // IME=0) the halt that never ends.
        for ime in [1u32, 0] {
            for pre in [0u32, 0x10, 0x18, 0x08, 0x80000008u32] {
                for r0 in [0u32, 1] {
                    let mut c = base_case(
                        &format!("IntrWait({}, timer 0), IME={}, check word {}", r0, ime, h(pre)),
                        arm9,
                        0x04,
                    );
                    c.regs[0] = r0;
                    c.regs[1] = 1u32 << 3;
                    c.setup = setup(move |n| {
                        install_irq_handler(n, arm9);
                        set_ime(n, arm9, ime);
                        if arm9 {
                            w32(n, f, pre)
                        } else {
                            w32_7(n, f, pre)
                        }
                        start_timer0(n, arm9);
                    });
                    c.irqs_on = true;
                    c.readback = irq_words(arm9);
                    c.expect_return = !(arm9 && r0 == 0 && ime == 0);
                    if !c.expect_return {
                        c.limit = 400_000;
                    }
                    expect_intr_wait_regs(&mut c, 1u32 << 3);
                    run(&c);
                }
            }
        }
        {
            let mut c = base_case("VBlankIntrWait", arm9, 0x05);
            c.setup = setup(move |n| {
                install_irq_handler(n, arm9);
                if arm9 {
                    w32(n, 0x04000210u32, 1);
                    w16(n, 0x04000004u32, 1u16 << 3);
                } else {
                    w32_7(n, 0x04000210u32, 1);
                    <Arm7Bus as ArmBus>::write16(n, 0x04000004u32, 1u16 << 3);
                }
            });
            c.irqs_on = true;
            c.limit = 3_000_000;
            c.readback = irq_words(arm9);
            expect_intr_wait_regs(&mut c, 1);
            run(&c);
        }
        {
            let mut c = base_case("Halt, woken by timer 0", arm9, 0x06);
            c.setup = setup(move |n| {
                install_irq_handler(n, arm9);
                start_timer0(n, arm9);
                if arm9 { w32(n, 0x04000208u32, 1) } else { w32_7(n, 0x04000208u32, 1) }
            });
            c.irqs_on = true;
            c.readback = irq_words(arm9);
            run(&c);
        }
        {
            let mut c = base_case("Halt with IRQs masked in CPSR", arm9, 0x06);
            c.setup = setup(move |n| {
                install_irq_handler(n, arm9);
                start_timer0(n, arm9);
                if arm9 { w32(n, 0x04000208u32, 1) } else { w32_7(n, 0x04000208u32, 1) }
            });
            c.readback = readback(move |n| {
                let f = flags_addr(arm9);
                if arm9 { vec![r32(n, f - 4)] } else { vec![r32_7(n, f - 4)] }
            });
            run(&c);
        }
    }
}

/// Nim's `banked` template: SVC and IRQ sp, lr, spsr, the mode restored.
fn banked(cpu: &mut ArmCpu) -> Vec<u32> {
    let mut s: Vec<u32> = Vec::new();
    let saved = cpu.cpsr;
    for m in [CpuMode::Svc, CpuMode::Irq] {
        cpu.set_cpsr((m as u32) | FLAG_I | FLAG_F);
        s.push(cpu.r[13]);
        s.push(cpu.r[14]);
        s.push(cpu.spsr);
    }
    cpu.set_cpsr(saved);
    s
}

fn softreset_cases() {
    for arm9 in [true, false] {
        let mut c = base_case("SoftReset", arm9, 0x00);
        let ret = 0x02120000u32 + if arm9 { 0u32 } else { 0x100u32 };
        c.setup = setup(move |n| {
            w32(n, if arm9 { 0x027FFE24u32 } else { 0x027FFE34u32 }, ret);
            w32(n, ret, 0xEAFFFFFEu32);
            if arm9 { w32(n, DTCM_BASE + 0x3FF0, 0x11111111u32) } else { w32_7(n, 0x0380FFF0u32, 0x11111111u32) }
        });
        c.readback = readback(move |n| {
            if arm9 { vec![r32(n, DTCM_BASE + 0x3FF0), n.cp15.control] } else { vec![r32_7(n, 0x0380FFF0u32)] }
        });
        c.expect_return = false; // it never comes back to the caller
        c.limit = 20_000;
        let mut n_h = machine(true);
        if let Some(s) = &c.setup {
            s(&mut n_h);
        }
        let hle = if arm9 { run_cpu::<Arm9Bus>(&mut n_h, &c, CODE9) } else { run_cpu::<Arm7Bus>(&mut n_h, &c, CODE7) };
        let tag = String::from(if arm9 { "ARM9 " } else { "ARM7 " }) + "SoftReset";
        check(hle.r[15] == ret, &format!("{}: HLE jumps to the return address", tag), &h(hle.r[15]));
        if have_real.get() {
            let mut n_r = machine(false);
            (c.setup.as_ref().unwrap())(&mut n_r);
            let real =
                if arm9 { run_cpu::<Arm9Bus>(&mut n_r, &c, CODE9) } else { run_cpu::<Arm7Bus>(&mut n_r, &c, CODE7) };
            for i in 0..=15 {
                check(
                    real.r[i] == hle.r[i],
                    &format!("{}: r{} matches the real BIOS", tag, i),
                    &format!("real {} hle {}", h(real.r[i]), h(hle.r[i])),
                );
            }
            check(
                (real.cpsr & 0xFF) == (hle.cpsr & 0xFF),
                &format!("{}: cpsr mode/T/I/F match the real BIOS", tag),
                &format!("real {} hle {}", h(real.cpsr), h(hle.cpsr)),
            );
            let rw = (c.readback.as_ref().unwrap())(&mut n_r);
            let hw = (c.readback.as_ref().unwrap())(&mut n_h);
            check(
                rw == hw,
                &format!("{}: cleared RAM / CP15 match the real BIOS", tag),
                &format!("{} vs {}", seq_str(&rw), seq_str(&hw)),
            );
            // Banked registers
            let rb = if arm9 { banked(&mut n_r.arm9) } else { banked(&mut n_r.arm7) };
            let hb = if arm9 { banked(&mut n_h.arm9) } else { banked(&mut n_h.arm7) };
            check(
                rb == hb,
                &format!("{}: SVC/IRQ sp, lr, spsr match the real BIOS", tag),
                &format!("{} vs {}", seq_str(&rb), seq_str(&hb)),
            );
        }
    }
}

/// The BIOS IRQ dispatcher on its own: a timer IRQ taken from a busy loop
/// reaches the handler (ARM9: also a Thumb handler) and returns.
fn irq_vector_cases() {
    for arm9 in [true, false] {
        for thumb_handler in if arm9 { vec![false, true] } else { vec![false] } {
            let tag = String::from(if arm9 { "ARM9 " } else { "ARM7 " })
                + "IRQ dispatch"
                + if thumb_handler { " (Thumb handler)" } else { "" };
            let go = |hle: bool| -> (u32, u32, u32, u32) {
                let mut n = machine(hle);
                install_irq_handler(&mut n, arm9);
                if thumb_handler {
                    // The BIOS calls a Thumb stub that tail-calls the ARM handler
                    let stub = HANDLER + 0x200;
                    w16(&mut n, stub, 0x4B00u16); // ldr r3, [pc, #0]
                    w16(&mut n, stub + 2, 0x4718u16); // bx r3
                    w32(&mut n, stub + 4, HANDLER);
                    w32(&mut n, DTCM_BASE + 0x3FFC, stub | 1);
                }
                start_timer0(&mut n, arm9);
                if arm9 {
                    w32(&mut n, 0x04000208u32, 1)
                } else {
                    w32_7(&mut n, 0x04000208u32, 1)
                }
                let mut c = base_case("", arm9, 0);
                c.irqs_on = true;
                let code = if arm9 { CODE9 } else { CODE7 };
                if arm9 {
                    w32(&mut n, code, 0xEAFFFFFEu32);
                    n.arm9.set_cpsr(CpuMode::Sys as u32);
                    n.arm9.set_mode_sp(CpuMode::Irq, DTCM_BASE + 0x3E00);
                    n.arm9.r[5] = 0x55555555u32;
                    n.arm9.next_pc = code;
                } else {
                    w32(&mut n, code, 0xEAFFFFFEu32);
                    n.arm7.set_cpsr(CpuMode::Sys as u32);
                    n.arm7.r[5] = 0x55555555u32;
                    n.arm7.next_pc = code;
                }
                let t = n.sched.now + 40_000;
                n.run_until(t);
                let f = flags_addr(arm9);
                if arm9 {
                    (r32(&mut n, f - 4), n.arm9.next_pc, n.arm9.r[5], n.arm9.cpsr)
                } else {
                    (r32_7(&mut n, f - 4), n.arm7.next_pc, n.arm7.r[5], n.arm7.cpsr)
                }
            };
            let hle = go(true);
            check(hle.0 == 1, &format!("{}: HLE handler runs", tag), &format!("{}", hle.0));
            check(
                hle.1 == (if arm9 { CODE9 } else { CODE7 }) && hle.2 == 0x55555555u32,
                &format!("{}: HLE returns to the interrupted loop", tag),
                &h(hle.1),
            );
            if have_real.get() {
                let real = go(false);
                check(
                    real == hle,
                    &format!("{}: same as the real BIOS", tag),
                    &format!(
                        "({}, {}, {}, {}) vs ({}, {}, {}, {})",
                        real.0, real.1, real.2, real.3, hle.0, hle.1, hle.2, hle.3
                    ),
                );
            }
        }
    }
}

/// The dispatcher's frame and the caller's registers, for the SWIs that
/// run as guest code (IntrWait: intr_wait_frame_cases).
fn swi_frame_cases() {
    for arm9 in [true, false] {
        for thumb in [false, true] {
            let mut c = base_case(
                &(String::from("SWI frame: WaitByLoop") + if thumb { " from Thumb" } else { "" }),
                arm9,
                0x03,
            );
            c.thumb = thumb;
            c.regs[0] = 5;
            c.flags = 0x90000000u32; // N, V: the loop leaves others
            c.expect_regs = vec![(0, 0u32)];
            expect_swi_frame(&mut c);
            run(&c);
        }
        // The decompressors' callbacks run in System mode with the caller's IRQ
        // disable bit and, though the caller has FIQs disabled, FIQs enabled
        // (the open callback at CB+0x80 stores its status).
        for irqs_on in [false, true] {
            for (name, num) in [("LZ77", 0x12u32), ("Huffman", 0x13u32), ("RL", 0x15u32)] {
                let (s, _) = if num == 0x13 {
                    huff_stream(0x40, 4)
                } else if num == 0x12 {
                    lz77_stream(38, 2)
                } else {
                    rl_stream(38)
                };
                let mut c = base_case(
                    &format!("SWI frame: {} callback, caller's IRQs {}", name, if irqs_on { "on" } else { "off" }),
                    arm9,
                    num,
                );
                c.regs[0] = SRC;
                c.regs[1] = DST;
                c.regs[2] = INFO + 0x400;
                c.regs[3] = INFO + 0x180;
                c.irqs_on = irqs_on;
                c.flags = 0x30000000u32;
                c.ignore = 1 << 3;
                c.setup = setup(move |n| {
                    put(n, SRC, &s);
                    install_callbacks(n);
                });
                expect_swi_frame(&mut c);
                watch(
                    &mut c,
                    "open callback's mode, state, I and F",
                    CB + 0x94,
                    (CpuMode::Sys as u32) | if irqs_on { 0u32 } else { FLAG_I },
                    0xFFFFFFFFu32,
                );
                run(&c);
            }
        }
    }
}

/// IntrWait as a handler and the caller see it: the registers after the
/// return, the caller's stack, the System and Supervisor sp during the
/// wait, and the registers the IRQ entry saved from the waiting routine.
/// (r0, flags, check word before); timer 0 is the interrupt.
fn intr_wait_frame_cases() {
    for arm9 in [true, false] {
        let f = flags_addr(arm9);
        let t = stack_tops(arm9);
        let log = log_addr(arm9);
        let code = if arm9 { CODE9 } else { CODE7 };
        let frame = |c: &mut Case, r0: u32, mask: u32, served: bool| {
            c.irqs_on = true;
            c.flags = 0x60000000u32;
            c.readback = irq_words(arm9);
            expect_swi_frame(c);
            expect_intr_wait_regs(c, mask);
            c.expect_regs.push((4, c.regs[4]));
            // below the dispatcher's two words: the routine's lr, and on the ARM9 r4
            if arm9 {
                let r4 = c.regs[4];
                watch(c, "caller's stack: r4", t.sys - 16, r4, 0xFFFFFFFFu32);
            } else {
                watch(c, "caller's stack: sp - 16 (not written)", t.sys - 16, SENTINEL, 0xFFFFFFFFu32);
            }
            watch(c, "handler calls", log + 4 * LOG_COUNT, if served { 1 } else { 0 }, 0xFFFFFFFFu32);
            if !served {
                return;
            }
            // the ARM9 with r0 = 0 halts first, on the caller's registers
            let first = arm9 && r0 == 0;
            watch(c, "r0 saved by the IRQ entry", log + 4 * LOG_SAVED, if first { 0 } else { 1 }, 0xFFFFFFFFu32);
            watch(c, "r1 saved by the IRQ entry", log + 4 * (LOG_SAVED + 1), mask, 0xFFFFFFFFu32);
            let r2 = if first { c.regs[2] } else { 0 };
            watch(c, "r2 saved by the IRQ entry", log + 4 * (LOG_SAVED + 2), r2, 0xFFFFFFFFu32);
            let r3 = if arm9 && !first { DTCM_BASE + 0x4000 } else { c.regs[3] };
            watch(c, "r3 saved by the IRQ entry", log + 4 * (LOG_SAVED + 3), r3, 0xFFFFFFFFu32);
            if !first {
                watch(c, "r12 saved by the IRQ entry", log + 4 * (LOG_SAVED + 4), 0x04000000u32, 0xFFFFFFFFu32);
            }
            watch(
                c,
                "System sp at the handler",
                log + 4 * LOG_SP_SYS,
                t.sys - if arm9 { 16u32 } else { 12u32 },
                0xFFFFFFFFu32,
            );
            watch(c, "Supervisor sp at the handler", log + 4 * LOG_SP_SVC, t.svc - 16, 0xFFFFFFFFu32);
            watch(c, "Supervisor lr at the handler", log + 4 * LOG_LR_SVC, code + 4, 0xFFFFFFFFu32);
            // the routine runs with FIQs enabled though the caller (run_cpu) has
            // them disabled: System mode, I and F clear, in the status the IRQ
            // entry saved, so IRQ mode, I set, F clear at the handler
            watch(c, "mode, state, I and F saved by the IRQ entry", log + 4 * LOG_SPSR, CpuMode::Sys as u32, 0xFF);
            watch(c, "handler's mode, state, I and F", log + 4 * LOG_CPSR, (CpuMode::Irq as u32) | FLAG_I, 0xFF);
        };
        for (r0, mask, pre) in [
            (1u32, 8u32, 0u32),
            (0u32, 8u32, 0u32),
            (0u32, 8u32, 8u32),
            (1u32, 8u32, 8u32),
            (1u32, 9u32, 0u32),
            (0u32, 9u32, 1u32),
            (1u32, 0x28u32, 0u32),
        ] {
            let mut c = base_case(&format!("IntrWait frame ({}, {}), check word {}", r0, h(mask), h(pre)), arm9, 0x04);
            c.regs[0] = r0;
            c.regs[1] = mask;
            c.setup = setup(move |n| {
                install_probe_handler(n, arm9, f);
                set_ime(n, arm9, 1);
                if arm9 {
                    w32(n, f, pre)
                } else {
                    w32_7(n, f, pre)
                }
                start_timer0(n, arm9);
            });
            // the ARM7 with r0 = 0 and a wanted flag there returns with no IRQ served
            frame(&mut c, r0, mask, arm9 || r0 != 0 || (pre & mask) == 0);
            run(&c);
        }
        {
            let mut c = base_case("VBlankIntrWait frame", arm9, 0x05);
            c.setup = setup(move |n| {
                install_probe_handler(n, arm9, f);
                if arm9 {
                    w32(n, 0x04000210u32, 1);
                    w16(n, 0x04000004u32, 1u16 << 3);
                } else {
                    w32_7(n, 0x04000210u32, 1);
                    <Arm7Bus as ArmBus>::write16(n, 0x04000004u32, 1u16 << 3);
                }
            });
            c.limit = 3_000_000;
            frame(&mut c, 1, 1, true);
            run(&c);
        }
    }
}

/// The BIOS IRQ entry as the handler sees it: a timer IRQ taken from a busy
/// loop with known registers and flags. The ARM9's handler pointer and r0
/// follow the DTCM, so once more with the DTCM moved.
fn irq_entry_cases() {
    const names: [&str; 39] = [
        "handler calls",
        "r0 at the handler",
        "r1",
        "r2",
        "r3",
        "r4",
        "r5",
        "r6",
        "r7",
        "r8",
        "r9",
        "r10",
        "r11",
        "r12",
        "cpsr at the handler (but F)",
        "spsr at the handler",
        "sp_irq at the handler",
        "stored r0",
        "stored r1",
        "stored r2",
        "stored r3",
        "stored r12",
        "stored lr",
        "pc after",
        "r0 after",
        "r1 after",
        "r2 after",
        "r3 after",
        "r4 after",
        "r5 after",
        "r6 after",
        "r7 after",
        "r8 after",
        "r9 after",
        "r10 after",
        "r11 after",
        "r12 after",
        "cpsr after",
        "sp_irq after",
    ];
    const status: u32 = (CpuMode::Sys as u32) | 0xA0000000u32; // N, C; IRQs on
    for (arm9, dtcm) in [(true, DTCM_BASE), (true, 0x00A00000u32), (false, 0u32)] {
        let tag = String::from(if arm9 { "ARM9 " } else { "ARM7 " })
            + "IRQ entry"
            + &(if arm9 && dtcm != DTCM_BASE { format!(", DTCM at {}", h(dtcm)) } else { String::new() });
        let code = if arm9 { CODE9 } else { CODE7 };
        let f = if arm9 { dtcm + 0x3FF8 } else { 0x0380FFF8u32 };
        let irq_top = if arm9 { dtcm + 0x3E00 } else { 0x0380FE00u32 };
        let go = |hle: bool| -> Vec<u32> {
            let mut result: Vec<u32> = Vec::new();
            let mut n = machine(hle);
            if arm9 && dtcm != DTCM_BASE {
                <Arm9Bus as ArmBus>::cp15_write(&mut n, 0, 9, 1, 0, dtcm | 0x0A); // 16 KB at dtcm
            }
            fill_stack(&mut n, arm9, irq_top);
            install_probe_handler(&mut n, arm9, f);
            start_timer0(&mut n, arm9);
            set_ime(&mut n, arm9, 1);
            w32(&mut n, code, 0xEAFFFFFEu32);
            let prepare = |cpu: &mut ArmCpu| {
                cpu.set_mode_sp(CpuMode::Irq, irq_top);
                cpu.set_cpsr(status);
                for i in 0..=12 {
                    cpu.r[i] = 0xB0B0B000u32 + i as u32;
                }
                cpu.next_pc = code;
                cpu.halted = false;
            };
            let collect = |cpu: &mut ArmCpu, result: &mut Vec<u32>| {
                result.push(cpu.next_pc);
                for i in 0..=12 {
                    result.push(cpu.r[i]);
                }
                result.push(cpu.cpsr);
                cpu.set_cpsr((CpuMode::Irq as u32) | FLAG_I | FLAG_F);
                result.push(cpu.r[13]);
            };
            if arm9 {
                prepare(&mut n.arm9)
            } else {
                prepare(&mut n.arm7)
            }
            let t = n.sched.now + 40_000;
            n.run_until(t);
            for i in 0u32..=LOG_SAVED + 5 {
                let mut w = r32(&mut n, log_addr(arm9) + 4 * i);
                if i == LOG_CPSR {
                    w = w & !FLAG_F;
                }
                result.push(w);
            }
            if arm9 {
                collect(&mut n.arm9, &mut result)
            } else {
                collect(&mut n.arm7, &mut result)
            }
            result
        };
        let mut expect = vec![1u32, if arm9 { dtcm + 0x4000 } else { 0x04000000u32 }];
        for i in 1u32..=12 {
            expect.push(0xB0B0B000u32 + i);
        }
        // IRQ mode, ARM state, IRQs off, the interrupted code's flags
        expect.extend([0xA0000000u32 | (CpuMode::Irq as u32) | FLAG_I, status, irq_top - 24]);
        for i in [0u32, 1, 2, 3, 12] {
            expect.push(0xB0B0B000u32 + i);
        }
        expect.push(code + 4);
        expect.push(code);
        for i in 0u32..=12 {
            expect.push(0xB0B0B000u32 + i);
        }
        expect.extend([status, irq_top]);
        let hle = go(true);
        for (i, name) in names.iter().enumerate() {
            check(
                hle[i] == expect[i],
                &format!("{}: HLE {} = {}", tag, name, h(expect[i])),
                &format!("got {}", h(hle[i])),
            );
        }
        if have_real.get() {
            let real = go(false);
            for (i, name) in names.iter().enumerate() {
                check(
                    real[i] == hle[i],
                    &format!("{}: {} matches the real BIOS", tag, name),
                    &format!("real {} hle {}", h(real[i]), h(hle[i])),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------

fn main() {
    let mut bios_dir = std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default();
    if bios_dir.len() == 0 {
        // PORT: Nim's getHomeDir() is $HOME.
        bios_dir = Path::new(&std::env::var("HOME").unwrap_or_default())
            .join("Documents/emu/nds/NDS Bios & Firmware")
            .to_string_lossy()
            .into_owned();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bios" => {
                bios_dir = args[i + 1].clone();
                i += 1;
            }
            "-v" => verbose.set(true),
            _ => {}
        }
        i += 1;
    }
    let dir = Path::new(&bios_dir);
    if dir.join("bios9.bin").is_file() && dir.join("bios7.bin").is_file() {
        // PORT: Nim's readFile raises on failure; read errors abort here.
        bios9.with(|b| *b.borrow_mut() = std::fs::read(dir.join("bios9.bin")).expect("bios9.bin"));
        bios7.with(|b| *b.borrow_mut() = std::fs::read(dir.join("bios7.bin")).expect("bios7.bin"));
        have_real.set(true);
        println!("comparing against the real BIOS in {}", bios_dir);
    } else {
        println!("no BIOS dumps: HLE against computed expectations only");
    }
    div_cases();
    div_random_cases();
    sqrt_cases();
    copy_cases();
    crc_cases();
    bitunpack_cases();
    decompress_cases();
    callback_cases();
    table_cases();
    misc_cases();
    irq_cases();
    irq_vector_cases();
    irq_entry_cases();
    swi_frame_cases();
    intr_wait_frame_cases();
    softreset_cases();
    println!("{} passed, {} failed", passes.get(), failures.get());
    if failures.get() > 0 {
        std::process::exit(1);
    }
}
