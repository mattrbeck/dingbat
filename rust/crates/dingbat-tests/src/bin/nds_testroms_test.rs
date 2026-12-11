//! Port of tests/nds_testroms_test.nim: fixes from the hardware test-ROM hunt
//! (docs/nds/test-roms.md), each pinned on the whole machine: register/memory
//! checks on a tiny synthesized cart (HLE BIOS), plus the test ROMs
//! themselves where they are in the ROM cache (`$DINGBAT_NDS_ROMS`, default
//! ~/.cache/dingbat-nds/roms; a missing ROM is skipped, not failed).
//! Expected values cite GBATEK, the test ROM's own pass/fail, or the
//! reference runs recorded in docs/dev/oracles.md.
//!
//! PORT: Nim's bus objects `Arm9Bus(nds: n)` / `Arm7Bus(nds: n)` (`b`, `b7`,
//! `c`) are the `b_*` / `b7_*` helpers below, taking the machine.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::nds::cpu::{ABORT_PREFETCH, FLAG_I};
use dingbat_core::nds::nds::new_nds;
use dingbat_core::nds::types::*;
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

fn hex32(v: u32) -> String {
    format!("{:08X}", v)
}

// The ARM9 bus (Nim `b`).
fn b_read8(n: &mut Nds, a: u32) -> u32 {
    <Arm9Bus as ArmBus>::read8(n, a)
}
fn b_read16(n: &mut Nds, a: u32) -> u32 {
    <Arm9Bus as ArmBus>::read16(n, a)
}
fn b_read32(n: &mut Nds, a: u32) -> u32 {
    <Arm9Bus as ArmBus>::read32(n, a)
}
fn b_write8(n: &mut Nds, a: u32, v: u8) {
    <Arm9Bus as ArmBus>::write8(n, a, v)
}
fn b_write16(n: &mut Nds, a: u32, v: u16) {
    <Arm9Bus as ArmBus>::write16(n, a, v)
}
fn b_write32(n: &mut Nds, a: u32, v: u32) {
    <Arm9Bus as ArmBus>::write32(n, a, v)
}
fn b_fetch16(n: &mut Nds, a: u32) -> u32 {
    <Arm9Bus as ArmBus>::fetch16(n, a)
}
fn b_fetch32(n: &mut Nds, a: u32) -> u32 {
    <Arm9Bus as ArmBus>::fetch32(n, a)
}
fn b_cp15_write(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32, v: u32) {
    <Arm9Bus as ArmBus>::cp15_write(n, op1, cn, cm, op2, v)
}
// The ARM7 bus (Nim `b7`).
fn b7_read32(n: &mut Nds, a: u32) -> u32 {
    <Arm7Bus as ArmBus>::read32(n, a)
}
fn b7_write32(n: &mut Nds, a: u32, v: u32) {
    <Arm7Bus as ArmBus>::write32(n, a, v)
}
fn b7_fetch16(n: &mut Nds, a: u32) -> u32 {
    <Arm7Bus as ArmBus>::fetch16(n, a)
}
fn b7_fetch32(n: &mut Nds, a: u32) -> u32 {
    <Arm7Bus as ArmBus>::fetch32(n, a)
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

/// DINGBAT_RASTER_THREADS: the 3D rasteriser's threads (the results must
/// not change).
fn threaded(mut n: Box<Nds>) -> Box<Nds> {
    n.gpu3d.set_raster_threads(std::env::var("DINGBAT_RASTER_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(1));
    n
}

fn machine() -> Box<Nds> {
    threaded(new_nds(tiny_rom(), Vec::new(), Vec::new(), Vec::new(), false, NdsBoot::Direct))
}

fn roms_dir() -> String {
    std::env::var("DINGBAT_NDS_ROMS")
        .unwrap_or_else(|_| format!("{}/{}", std::env::var("HOME").unwrap_or_default(), ".cache/dingbat-nds/roms"))
}

/// PORT: Nim returns nil and sets `ok`; here None.
fn load_rom(rel: &str) -> Option<Box<Nds>> {
    let path = format!("{}/{}", roms_dir(), rel);
    let ok = Path::new(&path).is_file();
    if !ok {
        println!("  [SKIP] {} not in the ROM cache (tests/nds/README.md, Building)", rel);
        return None;
    }
    Some(threaded(new_nds(std::fs::read(&path).unwrap(), Vec::new(), Vec::new(), Vec::new(), false, NdsBoot::Direct)))
}

const T3D_CHARS: &[u8] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ.:-!_/,()+=><";

/// Nim `strip(leading = false)`.
fn strip_trailing(s: &str) -> String {
    s.trim_end_matches(|c: char| c == ' ' || c == '\t' || c == '\x0B' || c == '\r' || c == '\n' || c == '\x0C')
        .to_string()
}

/// Nim `strip`.
fn strip(s: &str) -> String {
    s.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\x0B' || c == '\r' || c == '\n' || c == '\x0C').to_string()
}

/// The bottom-screen text of a tests/nds/src/3d_common ROM: tile index =
/// position in t3d.c's GLYPH_CHARS, map at 0x06207800 (engine B, bank H).
fn t3d_text(n: &mut Nds) -> Vec<String> {
    let mut result = Vec::new();
    for y in 0..24 {
        let mut s = String::new();
        for x in 0..32 {
            let t = (b_read16(n, 0x0620_7800u32 + ((y * 32 + x) as u32) * 2) & 0x3FF) as usize;
            s.push(if t < T3D_CHARS.len() { T3D_CHARS[t] as char } else { '?' });
        }
        result.push(strip_trailing(&s));
    }
    result
}

// ---------------------------------------------------------------------------
// POWCNT1 gating (GBATEK "DS Power Control": a disabled unit's ports are
// read-only and its palette reads zero; OAM and the kept contents from the
// reference runs of disp_powcnt, docs/dev/oracles.md)

fn powcnt_gating() {
    println!("POWCNT1 gating");
    let mut nb = machine();
    let n = &mut *nb;
    check(
        n.gpu.powcnt1 == 0x820F,
        "direct boot leaves POWCNT1 = 0x820F (as the firmware does)",
        &format!("{:04X}", n.gpu.powcnt1),
    );
    for (name, base, bit) in [
        ("engine A palette", 0x0500_0010u32, 2u32),
        ("engine A OAM", 0x0700_0010u32, 2u32),
        ("engine B palette", 0x0500_0410u32, 0x200u32),
        ("engine B OAM", 0x0700_0410u32, 0x200u32),
    ] {
        b_write32(n, base, 0x1111_2222u32);
        b_write32(n, 0x0400_0304u32, 0x820Fu32 & !bit);
        let off = b_read32(n, base);
        b_write32(n, base, 0x3333_4444u32);
        b_write32(n, 0x0400_0304u32, 0x820F);
        check(
            off == 0 && b_read32(n, base) == 0x1111_2222u32,
            &format!("{}: reads zero while off, ignores writes, keeps its contents", name),
            "",
        );
    }
    b_write32(n, 0x0500_0400u32, 0x5555_6666u32);
    b_write32(n, 0x0400_0304u32, 0x820Fu32 & !2u32);
    check(b_read32(n, 0x0500_0400u32) == 0x5555_6666u32, "engine B palette stays reachable with engine A off", "");
    b_write32(n, 0x0400_0304u32, 0x820F);
    for (name, reg, bit) in [("BG1CNT A", 0x0400_000Au32, 2u32), ("BG1CNT B", 0x0400_100Au32, 0x200u32)] {
        b_write16(n, reg, 0x1234);
        b_write32(n, 0x0400_0304u32, 0x820Fu32 & !bit);
        b_write16(n, reg, 0x0567);
        let off = b_read16(n, reg);
        b_write32(n, 0x0400_0304u32, 0x820F);
        check(off == 0x1234 && b_read16(n, reg) == 0x1234, &format!("{}: read-only while its engine is off", name), "");
    }
    // geometry off: commands are dropped (CLIPMTX_RESULT keeps the identity)
    b_write32(n, 0x0400_0440u32, 0); // MTX_MODE projection
    b_write32(n, 0x0400_0454u32, 0); // MTX_IDENTITY
    b_write32(n, 0x0400_0440u32, 1);
    b_write32(n, 0x0400_0454u32, 0);
    b_write32(n, 0x0400_0304u32, 0x820Fu32 & !8u32);
    for i in 0..=2 {
        b_write32(n, 0x0400_046Cu32, 0x2000); // MTX_SCALE 2.0
    }
    b_write32(n, 0x0400_0304u32, 0x820F);
    check(b_read32(n, 0x0400_0640u32) == 0x1000, "geometry engine off: MTX_SCALE is dropped", "");
}

fn disp_powcnt_rom() {
    println!("disp_powcnt (tests/nds/src/disp_powcnt)");
    if let Some(mut nb) = load_rom("3d/disp_powcnt.nds") {
        let n = &mut *nb;
        for f in 0..40 {
            n.run_frame();
        }
        let t = t3d_text(n);
        // the reference's rows (docs/dev/oracles.md); RDR's RDLINES_COUNT is timing
        let want = [
            "PALA 11112222 00000000 00000000",
            "     11112222",
            "OAMA 11112222 00000000 00000000",
            "     11112222",
            "IOA  00001234 00001234 00001234",
            "     00001234 00010108",
            "XB   00007FFF",
            "PALB 11112222 00000000 00000000",
            "     11112222",
            "OAMB 11112222 00000000 00000000",
            "     11112222",
            "IOB  00001234 00001234 00001234",
            "     00001234 00010100",
            "GEO  00001000 00001000 00001000",
            "     00001000",
        ];
        for (i, w) in want.iter().enumerate() {
            check(t[1 + i] == *w, &format!("row {}: {}", 1 + i, w), &t[1 + i]);
        }
        check(t[17] == "PWR  0000820F", "POWCNT1 at the entry point", &t[17]);
    }
}

// ---------------------------------------------------------------------------
// ARM9 data cache contents (GBATEK "ARM CP15 Protection Unit" C3 write-back /
// write-through, "Cache Control" C7; the BlocksDS SDK test
// cache/data_cache_ops, whose source lists the hardware's screen)

/// Region 0: I/O 64 MB; region 1: main RAM 0x02000000 4 MB, data-cached;
/// region 2: its mirror 0x02400000, uncached. AP 3 everywhere.
fn cache_on(n: &mut Nds, write_back: bool) {
    b_cp15_write(n, 0, 6, 0, 0, 0x0400_0033u32);
    b_cp15_write(n, 0, 6, 1, 0, 0x0200_002Bu32);
    b_cp15_write(n, 0, 6, 2, 0, 0x0240_002Bu32);
    for r in 3u32..=7 {
        b_cp15_write(n, 0, 6, r, 0, 0); // the firmware's others off
    }
    b_cp15_write(n, 0, 2, 0, 0, 0x02); // D-cachable: region 1
    b_cp15_write(n, 0, 3, 0, 0, if write_back { 0x02u32 } else { 0u32 });
    b_cp15_write(n, 0, 5, 0, 2, 0x333); // data AP 3, regions 0-2
    b_cp15_write(n, 0, 5, 0, 3, 0x333);
    let c = n.cp15.control | 1 | 4;
    b_cp15_write(n, 0, 1, 0, 0, c); // PU + data cache on
}

fn data_cache_contents() {
    println!("ARM9 data cache contents");
    let mut nb = machine();
    let n = &mut *nb;
    cache_on(n, true);
    const A: u32 = 0x0210_0000u32;
    b7_write32(n, A, 0);
    let _ = b_read32(n, A); // line filled
    b_write32(n, A, 0x1111_1111u32);
    check(
        b_read32(n, A) == 0x1111_1111u32 && b7_read32(n, A) == 0,
        "write-back: the CPU sees its store, memory (ARM7) does not",
        "",
    );
    check(b_read32(n, A + 0x40_0000) == 0, "the uncached mirror reads memory", "");
    b_cp15_write(n, 0, 7, 10, 1, A); // clean line
    check(b7_read32(n, A) == 0x1111_1111u32, "clean writes the line back", "");
    b7_write32(n, A, 0x2222_2222u32);
    check(b_read32(n, A) == 0x1111_1111u32, "a store behind the cache leaves the CPU's copy stale", "");
    b_cp15_write(n, 0, 7, 6, 1, A); // invalidate line
    check(b_read32(n, A) == 0x2222_2222u32, "after invalidate the CPU reads memory", "");
    b_write32(n, A, 0x3333_3333u32);
    b_cp15_write(n, 0, 7, 6, 1, A);
    check(
        b_read32(n, A) == 0x2222_2222u32 && b7_read32(n, A) == 0x2222_2222u32,
        "invalidating a dirty line loses the store",
        "",
    );
    b_write32(n, A + 4, 0x4444_4444u32);
    for way in 0u32..=3 {
        // DC_FlushAll's loop
        for set in 0u32..=31 {
            b_cp15_write(n, 0, 7, 14, 2, (way << 30) | (set << 5));
        }
    }
    check(b7_read32(n, A + 4) == 0x4444_4444u32, "clean and invalidate by set/index writes back", "");
    // eviction: 5 lines in one set (4 ways), the first written back
    let _ = b_read32(n, A + 0x2000);
    b_write32(n, A + 0x2000, 0x5555_5555u32);
    for k in 1u32..=4 {
        let _ = b_read32(n, A + 0x2000 + k * 0x400);
    }
    check(b7_read32(n, A + 0x2000) == 0x5555_5555u32, "an evicted dirty line is written back", "");
    let mut n2b = machine();
    let n2 = &mut *n2b;
    cache_on(n2, false);
    let _ = b_read32(n2, A);
    b_write32(n2, A, 0x6666_6666u32);
    check(b7_read32(n2, A) == 0x6666_6666u32, "write-through updates memory too", "");
}

// ---------------------------------------------------------------------------
// ARM9 instruction cache contents (GBATEK "ARM CP15 Cache Control": C7,C5,0 /
// C7,C5,1 invalidate, C7,C13,1 prefetch; "DS Memory Control - Cache and
// TCM": 4-way, 32-byte lines; tests/nds/src/icache_stale)

fn instruction_cache_contents() {
    println!("ARM9 instruction cache contents");
    let mut nb = machine();
    let n = &mut *nb;
    n.arm9.wl_on = false; // fetches outside a run
    cache_on(n, true);
    b_cp15_write(n, 0, 2, 0, 1, 0x02); // I-cachable: region 1
    let c = n.cp15.control | (1u32 << 12);
    b_cp15_write(n, 0, 1, 0, 0, c);
    const A: u32 = 0x0210_0000u32;
    b7_write32(n, A, 0x1111_1111u32);
    check(b_fetch32(n, A) == 0x1111_1111u32, "a miss fills from memory", "");
    b7_write32(n, A, 0x2222_2222u32);
    check(b_fetch32(n, A) == 0x1111_1111u32, "code the ARM7 changed behind the cache runs stale", "");
    b_write32(n, A + 0x40_0000, 0x2323_2323u32); // the uncached mirror
    check(b_fetch32(n, A) == 0x1111_1111u32, "so does code changed through the uncached mirror", "");
    b_cp15_write(n, 0, 7, 5, 1, A);
    check(b_fetch32(n, A) == 0x2323_2323u32, "C7,C5,1 drops the line: the next fetch reads memory", "");
    // through the write-back data cache: the I-cache fills from memory, not
    // from the CPU's dirty copy
    let _ = b_read32(n, A); // D-cache line filled
    b_write32(n, A, 0x3333_3333u32);
    b_cp15_write(n, 0, 7, 5, 1, A);
    check(b_fetch32(n, A) == 0x2323_2323u32, "a dirty data-cache line is not code until cleaned", "");
    b_cp15_write(n, 0, 7, 10, 1, A); // clean: memory 0x3333...
    check(b_fetch32(n, A) == 0x2323_2323u32, "cleaning reaches memory, not the instruction line", "");
    b_cp15_write(n, 0, 7, 5, 0, 0);
    check(b_fetch32(n, A) == 0x3333_3333u32, "C7,C5,0 drops every line", "");
    // off and on again: the lines stay
    b7_write32(n, A, 0x4444_4444u32);
    let ctl = n.cp15.control;
    b_cp15_write(n, 0, 1, 0, 0, ctl & !(1u32 << 12));
    check(b_fetch32(n, A) == 0x4444_4444u32, "with the cache off fetches read memory", "");
    b_cp15_write(n, 0, 1, 0, 0, ctl);
    check(b_fetch32(n, A) == 0x3333_3333u32, "on again, the line still holds what it was filled with", "");
    // eviction: four more lines of the set (2 KB apart) replace it
    for k in 1u32..=3 {
        let _ = b_fetch32(n, A + k * 0x800);
    }
    check(b_fetch32(n, A) == 0x3333_3333u32, "three other lines of the set: still held", "");
    let _ = b_fetch32(n, A + 4 * 0x800);
    check(b_fetch32(n, A) == 0x4444_4444u32, "a fourth evicts it (4 ways, round robin)", "");
    // Thumb halves of a kept word, and a save state holding a kept line
    b7_write32(n, A + 0x20, 0x2001_2002u32);
    let _ = b_fetch16(n, A + 0x20);
    b7_write32(n, A + 0x20, 0x2003_2004u32);
    check(
        b_fetch16(n, A + 0x20) == 0x2002 && b_fetch16(n, A + 0x22) == 0x2001,
        "Thumb fetches read the kept halves",
        "",
    );
    let mut n2b = machine();
    let n2 = &mut *n2b;
    n2.arm9.wl_on = false;
    let s = n.state_bytes(false);
    check(n2.load_state_bytes(&s), "state with a kept line loads", "");
    check(
        b_fetch16(n2, A + 0x20) == 0x2002 && b7_read32(n2, A + 0x20) == 0x2003_2004u32,
        "the loaded state runs the kept line, memory holds the new code",
        "",
    );
    b_cp15_write(n2, 0, 7, 5, 1, A + 0x20);
    check(b_fetch16(n2, A + 0x20) == 0x2004, "and invalidating it there reads memory", "");
    // prefetch (C7,C13,1) fills without running
    b7_write32(n, A + 0x40, 0x5555_5555u32);
    b_cp15_write(n, 0, 7, 13, 1, A + 0x40);
    b7_write32(n, A + 0x40, 0x6666_6666u32);
    check(b_fetch32(n, A + 0x40) == 0x5555_5555u32, "a prefetched line runs what it was filled with", "");
}

fn fetch_fast_paths() {
    // bus9.nim fetch_line9 / bus7.nim fetch_page7: sequential fetches inside
    // a line (ARM9) or page (ARM7) read memory directly; each change that
    // makes that wrong must turn the shortcut off mid-run
    println!("sequential fetch fast paths");
    let mut nb = machine();
    let n = &mut *nb;
    n.arm9.wl_on = false;
    n.arm7.wl_on = false;
    cache_on(n, true);
    b_cp15_write(n, 0, 2, 0, 1, 0x02); // I-cachable: region 1
    let c = n.cp15.control | (1u32 << 12);
    b_cp15_write(n, 0, 1, 0, 0, c);
    const A: u32 = 0x0220_0000u32;
    for k in 0u32..8 {
        b7_write32(n, A + 4 * k, 0x1000_0000u32 + k);
    }
    check(
        b_fetch32(n, A) == 0x1000_0000u32 && b_fetch32(n, A + 4) == 0x1000_0001u32,
        "ARM9: a cached line, then a sequential fetch in it",
        "",
    );
    b7_write32(n, A + 8, 0x2222_2222u32); // memory changes under the line
    check(b_fetch32(n, A + 8) == 0x1000_0002u32, "ARM9: the next sequential fetch runs the line as filled", "");
    b_cp15_write(n, 0, 7, 5, 0, 0);
    check(
        b_fetch32(n, A + 12) == 0x1000_0003u32 && b_fetch32(n, A + 16) == 0x1000_0004u32,
        "ARM9: sequential after a C7 invalidate refills from memory",
        "",
    );
    b7_write32(n, A + 20, 0x3333_3333u32);
    check(b_fetch32(n, A + 20) == 0x1000_0005u32, "ARM9: ...and keeps the refilled line", "");
    // into the next line: not cached yet (a fill from memory), then cached
    // and changed behind the cache (the line as filled)
    b7_write32(n, A + 32, 0x1000_0008u32);
    let _ = b_fetch32(n, A + 24);
    check(
        b_fetch32(n, A + 28) == 0x1000_0007u32 && b_fetch32(n, A + 32) == 0x1000_0008u32,
        "ARM9: sequential into a line not cached fills it",
        "",
    );
    let _ = b_fetch32(n, A); // a branch back
    for k in 1u32..=7 {
        let _ = b_fetch32(n, A + 4 * k);
    }
    b7_write32(n, A + 32, 0x4444_4444u32);
    check(b_fetch32(n, A + 32) == 0x1000_0008u32, "ARM9: sequential into a cached line runs it as filled", "");
    // code in a page with a dirty data-cache line: clean lines run straight
    // from memory, the dirty line itself from memory's side (not the CPU's)
    const C: u32 = 0x0228_0000u32;
    for k in 0u32..16 {
        b7_write32(n, C + 4 * k, 0x5000_0000u32 + k);
    }
    let _ = b_read32(n, C + 32); // D-cache line C+32 filled...
    b_write32(n, C + 36, 0x6666_6666u32); // ...and dirtied: the page is apart
    check(
        b_fetch32(n, C) == 0x5000_0000u32
            && b_fetch32(n, C + 4) == 0x5000_0001u32
            && b_fetch32(n, C + 8) == 0x5000_0002u32,
        "ARM9: sequential in a clean line of a page apart",
        "",
    );
    let _ = b_fetch32(n, C + 28);
    check(
        b_fetch32(n, C + 32) == 0x5000_0008u32 && b_fetch32(n, C + 36) == 0x5000_0009u32,
        "ARM9: sequential into the dirty line runs memory's side",
        "",
    );
    // ARM7 in main RAM while the ARM9's write-back data cache dirties a line
    // of the same page: the ARM7 reads memory's side
    const B: u32 = 0x0230_0000u32;
    for k in 0u32..8 {
        b7_write32(n, B + 4 * k, 0x4000_0000u32 + k);
    }
    check(
        b7_fetch32(n, B) == 0x4000_0000u32 && b7_fetch32(n, B + 4) == 0x4000_0001u32,
        "ARM7: sequential fetches in main RAM",
        "",
    );
    let _ = b_read32(n, B + 8); // ARM9 D-cache line filled
    b_write32(n, B + 8, 0x5555_5555u32); // dirty: memory keeps its side
    check(b7_fetch32(n, B + 8) == 0x4000_0002u32, "ARM7: a dirty ARM9 data-cache line is not what it runs", "");
    // ARM7 in shared WRAM while WRAMCNT takes it away
    b_write8(n, 0x0400_0247u32, 3); // all 32 KB to the ARM7
    for k in 0u32..8 {
        b7_write32(n, 0x0300_0000u32 + 4 * k, 0x6000_0000u32 + k);
        b7_write32(n, 0x0380_0000u32 + 4 * k, 0x7000_0000u32 + k);
    }
    check(
        b7_fetch32(n, 0x0300_0000u32) == 0x6000_0000u32 && b7_fetch32(n, 0x0300_0004u32) == 0x6000_0001u32,
        "ARM7: sequential fetches in shared WRAM",
        "",
    );
    b_write8(n, 0x0400_0247u32, 0); // all to the ARM9: the ARM7 sees its own WRAM
    check(b7_fetch32(n, 0x0300_0008u32) == 0x7000_0002u32, "ARM7: WRAMCNT moves the next sequential fetch", "");
}

fn data_tlb() {
    // bus9.nim dtlb_fill9 / read32 .. write32: DTCM pages and cached main RAM
    // pages take a short path (main RAM only on a tag hit, stores only into a
    // dirty line); every change that makes the short path wrong must drop it
    println!("ARM9 data TLB");
    let mut nb = machine();
    let n = &mut *nb;
    cache_on(n, true);
    const A: u32 = 0x0210_0000u32;
    b7_write32(n, A, 0x1111_1111u32);
    let _ = b_read32(n, A); // line filled, page entered
    b_write32(n, A, 0x2222_2222u32); // a clean line: dirtied the long way
    b_write32(n, A, 0x3333_3333u32); // a dirty line: the short way
    check(
        b_read32(n, A) == 0x3333_3333u32 && b7_read32(n, A) == 0x1111_1111u32,
        "stores into a dirty line: the CPU sees them, memory keeps its side",
        "",
    );
    let ctl = n.cp15.control;
    b_cp15_write(n, 0, 1, 0, 0, ctl & !4u32); // data cache off
    check(b_read32(n, A) == 0x1111_1111u32, "data cache switched off: loads read memory", "");
    b_cp15_write(n, 0, 1, 0, 0, ctl);
    check(b_read32(n, A) == 0x3333_3333u32, "on again: the dirty line", "");
    b_cp15_write(n, 0, 2, 0, 0, 0); // region 1 no longer cachable
    check(b_read32(n, A) == 0x1111_1111u32, "page made uncachable: loads read memory", "");
    b_cp15_write(n, 0, 2, 0, 0, 0x02);
    // a clean line hit in a page the TLB holds for stores: memory keeps its side
    b7_write32(n, A + 0x40, 0x4444_4444u32);
    let _ = b_read32(n, A + 0x40);
    b_write32(n, A + 0x80, 0); // (a miss: enters the page for stores)
    b_write32(n, A + 0x40, 0x5555_5555u32);
    check(b7_read32(n, A + 0x40) == 0x4444_4444u32, "a store into a clean line dirties it", "");
    // a dropped line: the next load misses and refills
    b_cp15_write(n, 0, 7, 6, 1, A);
    check(
        b_read32(n, A) == 0x1111_1111u32 && n.tm.dcache.find_slot(A).is_some(),
        "a load after C7 invalidate misses and fills the line again",
        "",
    );
    // the uncached mirror (region 2): pages with nothing apart are read as
    // memory is; one going apart (a dirty line through the cached mirror) must
    // be read the long way, memory's side
    const U: u32 = A + 0x40_0000;
    b7_write32(n, A + 0x5400, 0x1212_1212u32); // (a page with nothing apart)
    let _ = b_read32(n, A + 0x5400); // cached through the other mirror
    check(b_read32(n, U + 0x5400) == 0x1212_1212u32, "uncached mirror", "");
    b7_write32(n, A + 0x5400, 0x1313_1313u32); // behind the cache: the page is apart
    check(
        b_read32(n, U + 0x5400) == 0x1313_1313u32 && b_read32(n, A + 0x5400) == 0x1212_1212u32,
        "uncached load of a line the cache keeps apart reads memory",
        "",
    );
    // an uncached store to a line the cache holds reaches memory only
    b_write32(n, U + 0x800, 0); // (enters the page for stores)
    b7_write32(n, A + 0x420, 0x1414_1414u32);
    let _ = b_read32(n, A + 0x420); // clean, cached
    b_write32(n, U + 0x420, 0x1515_1515u32);
    check(
        b_read32(n, A + 0x420) == 0x1414_1414u32 && b7_read32(n, A + 0x420) == 0x1515_1515u32,
        "uncached store to a cached line: memory changes, the CPU's copy does not",
        "",
    );
    // data cache off, a cachable page is loaded uncached; switched on, it fills
    let c = n.cp15.control & !4u32;
    b_cp15_write(n, 0, 1, 0, 0, c);
    let _ = b_read32(n, A + 0x3800); // a page with nothing apart
    let c = n.cp15.control | 4;
    b_cp15_write(n, 0, 1, 0, 0, c);
    let _ = b_read32(n, A + 0x3800);
    check(
        n.tm.dcache.find_slot(A + 0x3800).is_some(),
        "a page loaded uncached while the cache was off is cached when it is on",
        "",
    );
    // DTCM over main RAM: moved away, the window's old pages are main RAM again
    const D: u32 = 0x0230_0000u32;
    b7_write32(n, D + 0x10, 0x6666_6666u32);
    b7_write32(n, D + 0x20, 0x6767_6767u32);
    b_cp15_write(n, 0, 9, 1, 0, D | 0x0A); // DTCM 16 KB at D
    b_write32(n, D + 0x10, 0x7777_7777u32);
    b_write32(n, D + 0x20, 0x7878_7878u32);
    check(b_read32(n, D + 0x10) == 0x7777_7777u32, "DTCM over main RAM", "");
    let c = n.cp15.control | (1u32 << 17);
    b_cp15_write(n, 0, 1, 0, 0, c); // DTCM load mode
    check(b_read32(n, D + 0x20) == 0x6767_6767u32, "DTCM load mode: loads read main RAM", "");
    let c = n.cp15.control & !(1u32 << 17);
    b_cp15_write(n, 0, 1, 0, 0, c);
    check(b_read32(n, D + 0x20) == 0x7878_7878u32, "load mode off: DTCM", "");
    // DMA does not see the TCMs (GBATEK "DS Memory Control - Cache and TCM")
    b_write32(n, 0x0400_00B0u32, D + 0x20); // DMA0 SAD
    b_write32(n, 0x0400_00B4u32, 0x0231_0000u32); // DMA0 DAD
    b_write32(n, 0x0400_00B8u32, 0x8400_0001u32); // immediate, 32-bit, 1 unit
    check(b7_read32(n, 0x0231_0000u32) == 0x6767_6767u32, "DMA reads main RAM behind DTCM", "");
    let saved = n.state_bytes(false);
    b_write32(n, D + 0x14, 0x7979_7979u32); // D entered as DTCM for stores...
    check(b_read32(n, D + 0x10) == 0x7777_7777u32, "DTCM again", ""); // ...and loads
    b_cp15_write(n, 0, 9, 1, 0, 0x0080_000Au32); // DTCM back where direct boot put it
    check(
        b_read32(n, D + 0x10) == 0x6666_6666u32 && b_read32(n, 0x0080_0010u32) == 0x7777_7777u32,
        "DTCM moved away: its old pages are main RAM again",
        "",
    );
    b_write32(n, D + 0x30, 0x6868_6868u32);
    let mut n2b = machine();
    let n2 = &mut *n2b;
    b_cp15_write(n2, 0, 9, 1, 0, D | 0x0A);
    let _ = b_read32(n2, D + 0x30); // n2 enters D as DTCM...
    let s = n.state_bytes(false);
    check(n2.load_state_bytes(&s), "state loads", "");
    check(b_read32(n2, D + 0x30) == 0x6868_6868u32, "...and a loaded state with DTCM elsewhere reads main RAM", "");
    check(
        n2.load_state_bytes(&saved) && b_read32(n2, D + 0x10) == 0x7777_7777u32,
        "a loaded state with DTCM at D reads DTCM",
        "",
    );
}

fn rnd(r: &mut u32, m: u32) -> u32 {
    *r = *r * 1103515245u32 + 12345u32;
    (*r >> 8) % m
}

fn fetch_jumps() {
    // bus9.nim fetch_jump9 / bus7.nim fetch_jump7: a jump inside the page the
    // fast path holds skips fetch_cost9 / fetch_cost7. Random jumps and runs
    // over ITCM, BIOS and main RAM pages (lines cached, kept, apart; another
    // CPU writing behind) on two machines, one of them taking the long way
    // every time (fetch_paths_off before each fetch): every opcode, the
    // charged cycles and the trackers must agree.
    println!("fetch jumps match the long way");
    let mut ms: Vec<Box<Nds>> = Vec::new();
    for k in 0..=1 {
        let mut nb = machine();
        let n = &mut *nb;
        n.arm9.wl_on = false;
        n.arm7.wl_on = false;
        cache_on(n, true);
        b_cp15_write(n, 0, 6, 3, 0, 0x0000_0031u32); // region 3: 0-32 MB (ITCM)
        b_cp15_write(n, 0, 6, 4, 0, 0xFFFF_001Fu32); // region 4: the BIOS, 64 KB
        b_cp15_write(n, 0, 5, 0, 2, 0x33333); // AP 3, regions 0-4
        b_cp15_write(n, 0, 5, 0, 3, 0x33333);
        b_cp15_write(n, 0, 2, 0, 1, 0x12); // I-cachable: regions 1, 4
        b_cp15_write(n, 0, 9, 1, 1, 0x0C); // ITCM 32 KB at 0
        let c = n.cp15.control | (1u32 << 12) | (1u32 << 18);
        b_cp15_write(n, 0, 1, 0, 0, c);
        for i in 0u32..0x8000 {
            n.main_ram[0x24_0000 + i as usize] = (i * 7 + 3) as u8;
        }
        for i in 0u32..0x2000 {
            n.itcm[i as usize] = (i * 5 + 1) as u8;
        }
        for i in 0u32..0x2000 {
            n.arm7_wram[i as usize] = (i * 3 + 2) as u8;
        }
        ms.push(nb);
    }
    let mut r = 0x1234_5678u32;
    let mut same9 = true;
    let mut same7 = true;
    let mut where_ = String::new();
    const BASES9: [u32; 4] = [0x0224_0000u32, 0x0224_1000, 0x0000_1000, 0xFFFF_0000u32];
    const BASES7: [u32; 4] = [0x0380_0000u32, 0x0380_1000, 0x0224_2000, 0x0000_0000];
    let mut pc9 = BASES9[0];
    let mut pc7 = BASES7[0];
    for step in 0..20000isize {
        let op = rnd(&mut r, 100);
        if op < 12 {
            // a jump: in the line, the page or elsewhere
            let kind = rnd(&mut r, 3);
            if kind == 0 {
                pc9 = (pc9 & !31u32) | (rnd(&mut r, 8) * 4);
            } else if kind == 1 {
                pc9 = (pc9 & !0xFFFu32) | (rnd(&mut r, 1024) * 4);
            } else {
                pc9 = BASES9[rnd(&mut r, 4) as usize] + rnd(&mut r, 1024) * 4;
            }
        } else if op < 24 {
            let kind = rnd(&mut r, 3);
            if kind == 0 {
                pc7 = (pc7 & !31u32) | (rnd(&mut r, 8) * 4);
            } else if kind == 1 {
                pc7 = (pc7 & !0xFFFu32) | (rnd(&mut r, 1024) * 4);
            } else {
                pc7 = BASES7[rnd(&mut r, 4) as usize] + rnd(&mut r, 1024) * 4;
            }
        } else if op < 26 {
            // memory behind the code: the ARM7 writes a line, the ARM9 dirties one
            let a = 0x0224_0000u32 + rnd(&mut r, 0x2000) * 4;
            let v = rnd(&mut r, 0xFFFF);
            for n in ms.iter_mut() {
                b7_write32(n, a, v);
            }
        } else if op < 28 {
            let a = 0x0224_0000u32 + rnd(&mut r, 0x2000) * 4;
            for n in ms.iter_mut() {
                let _ = b_read32(n, a);
                b_write32(n, a, 0x5A5A_0000u32 + step as u32);
            }
        } else if op < 29 && (step & 64) == 0 && (pc9 & 3) == 0 {
            // drop a code line (an MCR: ARM code, the next fetch is a new word)
            for n in ms.iter_mut() {
                b_cp15_write(n, 0, 7, 5, 1, pc9);
            }
        }
        let mut v9 = [0u32; 2];
        let mut v7 = [0u32; 2];
        let thumb = (step & 64) != 0;
        if !thumb {
            pc9 = pc9 & !3u32;
            pc7 = pc7 & !3u32;
        }
        for k in 0..=1 {
            let n = &mut *ms[k];
            if k == 1 {
                n.fetch_paths_off();
            }
            v9[k] = if thumb { b_fetch16(n, pc9) } else { b_fetch32(n, pc9) };
            if k == 1 {
                n.fetch_paths_off();
            }
            v7[k] = if thumb { b7_fetch16(n, pc7) } else { b7_fetch32(n, pc7) };
        }
        let a = &*ms[0];
        let c = &*ms[1];
        if same9
            && (v9[0] != v9[1]
                || a.wait9 != c.wait9
                || a.last_pc9 != c.last_pc9
                || a.last_fetch9 != c.last_fetch9
                || a.last_data9 != c.last_data9
                || a.tm.icache.last != c.tm.icache.last
                || a.pu_ok != c.pu_ok)
        {
            same9 = false;
            where_.push_str(&format!(" arm9@{}", step));
            println!(
                "  first difference: pc9={} thumb={} op={} v={}/{} wait={}/{} lastpc={}/{} lf={}/{} ld={}/{} ic={}/{} pu={}/{}",
                hex32(pc9),
                thumb,
                op,
                hex32(v9[0]),
                hex32(v9[1]),
                a.wait9,
                c.wait9,
                hex32(a.last_pc9),
                hex32(c.last_pc9),
                hex32(a.last_fetch9),
                hex32(c.last_fetch9),
                hex32(a.last_data9),
                hex32(c.last_data9),
                hex32(a.tm.icache.last),
                hex32(c.tm.icache.last),
                hex32(a.pu_ok[0]),
                hex32(c.pu_ok[0])
            );
        }
        if same7
            && (v7[0] != v7[1] || a.wait7 != c.wait7 || a.last_fetch7 != c.last_fetch7 || a.last_data7 != c.last_data7)
        {
            same7 = false;
            where_.push_str(&format!(" arm7@{}", step));
        }
        pc9 += if thumb { 2 } else { 4 };
        pc7 += if thumb { 2 } else { 4 };
    }
    check(same9 && same7, "ARM9 and ARM7: every fetch as the long way gives it", &where_);
    // a jump in the fast line from User mode: the protection unit is asked
    // again (its remembered page is per privilege)
    let mut nb = machine();
    let n = &mut *nb;
    n.arm9.wl_on = false;
    cache_on(n, true);
    b_cp15_write(n, 0, 2, 0, 1, 0x02);
    b_cp15_write(n, 0, 5, 0, 3, 0x313); // code AP: region 1 privileged only
    let c = n.cp15.control | (1u32 << 12);
    b_cp15_write(n, 0, 1, 0, 0, c);
    const P: u32 = 0x0225_0000u32;
    let _ = b_fetch32(n, P);
    let _ = b_fetch32(n, P + 4);
    n.arm9.set_cpsr(0x10); // User mode
    n.arm9.abort = 0;
    let _ = b_fetch32(n, P + 12); // a jump inside the line
    check(
        n.arm9.abort == ABORT_PREFETCH,
        "a User-mode jump into privileged code aborts",
        &format!("abort {}", n.arm9.abort),
    );
}

/// PORT: Nim compares the objects with `!=`; the types have no PartialEq here.
fn dcline_eq(x: &DcLine, y: &DcLine) -> bool {
    x.line1 == y.line1 && x.tag1 == y.tag1 && x.dirty == y.dirty && x.shadowed == y.shadowed && x.ram == y.ram
}

/// PORT: as dcline_eq.
fn cp15_eq(x: &Cp15, y: &Cp15) -> bool {
    x.control == y.control
        && x.dtcm_reg == y.dtcm_reg
        && x.itcm_reg == y.itcm_reg
        && x.dtcm_base == y.dtcm_base
        && x.dtcm_size == y.dtcm_size
        && x.itcm_size == y.itcm_size
        && x.dtcm_enabled == y.dtcm_enabled
        && x.itcm_enabled == y.itcm_enabled
        && x.dtcm_load_mode == y.dtcm_load_mode
        && x.itcm_load_mode == y.itcm_load_mode
        && x.prot_regions == y.prot_regions
        && x.dcache_cfg == y.dcache_cfg
        && x.icache_cfg == y.icache_cfg
        && x.wbuf_cfg == y.wbuf_cfg
        && x.data_perm == y.data_perm
        && x.code_perm == y.code_perm
        && x.dcache_lock == y.dcache_lock
        && x.icache_lock == y.icache_lock
        && x.trace_pid == y.trace_pid
        && x.halt_request == y.halt_request
}

fn data_tlb_random() {
    // The data TLB against the general path: random loads and stores (8, 16,
    // 32 bits) over DTCM, cached main RAM and its uncached mirror, mixed with
    // what changes the answer under them -- C7 clean / invalidate, the ARM7
    // and DMA writing behind the cache, the cache, its regions and the write
    // buffer switched, DTCM moved -- on two machines, one dropping its TLB
    // before every access: every value, charge, tracker and epoch must agree,
    // and the whole state every 500 steps.
    println!("data accesses match the long way");
    let mut ms: Vec<Box<Nds>> = Vec::new();
    for k in 0..=1 {
        let mut nb = machine();
        let n = &mut *nb;
        n.arm9.wl_on = false;
        n.arm7.wl_on = false;
        cache_on(n, true);
        for i in 0..0x4000usize {
            n.main_ram[0x26_0000 + i] = (i * 13 + 5) as u8;
        }
        ms.push(nb);
    }
    let mut r = 0x2468_ACE0u32;
    const AREAS: [u32; 4] = [0x0226_0000u32, 0x0266_0000, 0x0080_0000, 0x0226_2000]; // cached, uncached, DTCM
    let mut same = true;
    let mut where_ = String::new();
    for step in 0..30000isize {
        let op = rnd(&mut r, 1000);
        let a = AREAS[rnd(&mut r, 4) as usize] + rnd(&mut r, 0x800) * 4;
        let v = rnd(&mut r, 0x7FFF_FFFF);
        if op < 6 {
            let line = 0x0226_0000u32 + rnd(&mut r, 0x400) * 32;
            let cm = [6u32, 10, 14][rnd(&mut r, 3) as usize];
            for n in ms.iter_mut() {
                b_cp15_write(n, 0, 7, cm, 1, line);
            }
        } else if op < 12 {
            let behind = 0x0226_0000u32 + rnd(&mut r, 0x1000) * 4;
            for n in ms.iter_mut() {
                b7_write32(n, behind, v);
            }
        } else if op < 14 {
            let src = 0x0226_0000u32 + rnd(&mut r, 0x800) * 4;
            let dst = 0x0226_0000u32 + rnd(&mut r, 0x800) * 4;
            for n in ms.iter_mut() {
                b_write32(n, 0x0400_00B0u32, src);
                b_write32(n, 0x0400_00B4u32, dst);
                b_write32(n, 0x0400_00B8u32, 0x8400_0008u32); // immediate, 8 words
            }
        } else if op < 15 {
            let bit = [4u32, 1, 1u32 << 16, 1u32 << 17][rnd(&mut r, 4) as usize]; // D-cache, PU, DTCM, load mode
            for n in ms.iter_mut() {
                let c = n.cp15.control ^ bit;
                b_cp15_write(n, 0, 1, 0, 0, c);
            }
        } else if op < 16 {
            let dc = [0x02u32, 0x00, 0x06][rnd(&mut r, 3) as usize];
            let wb = [0x02u32, 0x00, 0x06][rnd(&mut r, 3) as usize];
            for n in ms.iter_mut() {
                b_cp15_write(n, 0, 2, 0, 0, dc); // cachable regions
                b_cp15_write(n, 0, 3, 0, 0, wb); // write-buffered regions
            }
        } else if op < 17 {
            let base = [0x0080_0000u32, 0x0226_2000][rnd(&mut r, 2) as usize];
            for n in ms.iter_mut() {
                b_cp15_write(n, 0, 9, 1, 0, base | 0x0A);
            }
        }
        let mut got = [0u32; 2];
        let width = [8, 16, 32][rnd(&mut r, 3) as usize];
        let store = rnd(&mut r, 2) == 0;
        for k in 0..=1 {
            let n = &mut *ms[k];
            if k == 1 {
                n.dtlb_off();
            }
            if store {
                match width {
                    8 => b_write8(n, a, v as u8),
                    16 => b_write16(n, a, v as u16),
                    _ => b_write32(n, a, v),
                }
            } else {
                got[k] = match width {
                    8 => b_read8(n, a),
                    16 => b_read16(n, a),
                    _ => b_read32(n, a),
                };
            }
        }
        let (m0, m1) = ms.split_at_mut(1);
        let x = &mut *m0[0];
        let y = &mut *m1[0];
        if same
            && (got[0] != got[1]
                || x.wait9 != y.wait9
                || x.last_data9 != y.last_data9
                || x.tm.dcache.last != y.tm.dcache.last
                || x.idle_epoch != y.idle_epoch
                || x.idle_epoch9 != y.idle_epoch9
                || (step % 500 == 499 && x.state_payload(false) != y.state_payload(false)))
        {
            same = false;
            where_.push_str(&format!(" step {} {}{}{}", step, hex32(a), if store { " store" } else { " load" }, width));
            for i in 0..x.main_ram.len() {
                if x.main_ram[i] != y.main_ram[i] {
                    println!("  main_ram differs at {:016X}: {} / {}", i, x.main_ram[i], y.main_ram[i]);
                    break;
                }
            }
            for i in 0..x.dtcm.len() {
                if x.dtcm[i] != y.dtcm[i] {
                    println!("  dtcm differs at {:016X}", i);
                    break;
                }
            }
            for i in 0..128 {
                if !dcline_eq(&x.tm.dline[i], &y.tm.dline[i]) {
                    println!(
                        "  dline {} differs: {}/{} dirty {}/{} sh {}/{}",
                        i,
                        x.tm.dline[i].line1,
                        y.tm.dline[i].line1,
                        x.tm.dline[i].dirty,
                        y.tm.dline[i].dirty,
                        x.tm.dline[i].shadowed,
                        y.tm.dline[i].shadowed
                    );
                }
            }
            if x.tm.slot_of != y.tm.slot_of {
                println!("  slot_of differs");
            }
            if x.tm.page_apart != y.tm.page_apart {
                println!("  page_apart differs");
            }
            if x.pu_ok != y.pu_ok {
                println!("  pu_ok differs {:?} {:?}", x.pu_ok, y.pu_ok);
            }
            if !cp15_eq(&x.cp15, &y.cp15) {
                println!("  cp15 differs");
            }
            if x.tm.icache.last != y.tm.icache.last {
                println!("  icache last differs");
            }
        }
    }
    check(same, "every load and store as the general path gives it", &where_);
}

fn irq_at_next_opcode() {
    // arm/cpu.nim run checks halt and the IRQ line only when `attn` says they
    // may have changed: an IRQ made takeable by the CPU's own store (IME
    // here; IE and IF alike) or CPSR write is taken before the next opcode.
    // The HLE BIOS's IRQ vector calls the handler at [DTCM+3FFCh] /
    // [0380FFFCh] with r3 untouched; the handler copies r3 (the opcodes run
    // after the store) to r4.
    println!("interrupts taken at the opcode after the write that allows them");
    const BY_IME: [u32; 9] = [
        0xE3A0_44FFu32, // MOV r4, #0xFF000000
        0xE3A0_0301u32, // MOV r0, #0x04000000
        0xE280_0F82u32, // ADD r0, r0, #0x208 (IME)
        0xE3A0_1001u32, // MOV r1, #1
        0xE3A0_3000u32, // MOV r3, #0
        0xE580_1000u32, // STR r1, [r0]: IME = 1
        0xE283_3001u32, // ADD r3, r3, #1
        0xE283_3001u32, // ADD r3, r3, #1
        0xEAFF_FFFEu32, // B .
    ];
    const BY_CPSR: [u32; 6] = [
        0xE3A0_44FFu32, // MOV r4, #0xFF000000
        0xE3A0_3000u32, // MOV r3, #0
        0xE321_F01Fu32, // MSR CPSR_c, #0x1F: system mode, I clear
        0xE283_3001u32, // ADD r3, r3, #1
        0xE283_3001u32, // ADD r3, r3, #1
        0xEAFF_FFFEu32, // B .
    ];
    const HANDLER: [u32; 2] = [
        0xE1A0_4003u32, // MOV r4, r3
        0xEAFF_FFFEu32, // B .
    ];
    for arm9 in [true, false] {
        for by_ime in [true, false] {
            let mut nb = machine();
            let n = &mut *nb;
            n.arm9.wl_on = false;
            n.arm7.wl_on = false;
            let code = if arm9 { 0x0210_0000u32 } else { 0x0380_1000u32 };
            let hand = code + 0x100;
            let main: Vec<u32> = if by_ime { BY_IME.to_vec() } else { BY_CPSR.to_vec() };
            for (i, &w) in main.iter().enumerate() {
                b7_write32(n, code + (4 * i) as u32, w);
            }
            for (i, &w) in HANDLER.iter().enumerate() {
                b7_write32(n, hand + (4 * i) as u32, w);
            }
            {
                let (me, other) = if arm9 { (&mut n.irq9, &mut n.irq7) } else { (&mut n.irq7, &mut n.irq9) };
                me.ie = 1;
                me.iff = 1; // V-blank pending
                me.ime = if by_ime { 0u32 } else { 1u32 };
                other.ie = 0;
            }
            let cpsr = (CpuMode::Sys as u32) | (if by_ime { 0u32 } else { FLAG_I });
            if arm9 {
                b_write32(n, 0x0080_3FFCu32, hand); // DTCM + 3FFCh (direct boot's DTCM)
                n.arm9.set_cpsr(cpsr);
                n.arm9.next_pc = code;
                n.arm7.halted = true;
            } else {
                b7_write32(n, 0x0380_FFFCu32, hand);
                n.arm7.set_cpsr(cpsr);
                n.arm7.next_pc = code;
                n.arm9.halted = true;
            }
            let t = n.sched.now + 4000;
            n.run_until(t);
            let r4 = if arm9 { n.arm9.r[4] } else { n.arm7.r[4] };
            check(
                r4 == 0,
                &format!(
                    "{}: the IRQ comes before the opcode after {}",
                    if arm9 { "ARM9" } else { "ARM7" },
                    if by_ime { "STR IME" } else { "MSR clearing CPSR.I" }
                ),
                &format!("r4 = {}", hex32(r4)),
            );
        }
    }
}

fn icache_stale_rom() {
    println!("icache_stale (tests/nds/src/icache_stale)");
    if let Some(mut nb) = load_rom("3d/icache_stale.nds") {
        let n = &mut *nb;
        for f in 0..20 {
            n.run_frame();
        }
        let t = t3d_text(n);
        // GBATEK's semantics (the file's header); the reference runs model no
        // cache contents (docs/dev/oracles.md)
        let want = [
            "STR   1 1 2",
            "MIR   1 1 2",
            "DMA   1 1 2",
            "THM   1 1 2",
            "OFF   1 2 1 2",
            "PRE   1 2",
            "WB    1 1 2",
            "EVI   1 2",
        ];
        for (i, w) in want.iter().enumerate() {
            check(t[2 + i] == *w, &format!("row {}: {}", 2 + i, w), &t[2 + i]);
        }
        check(t[11] == "DONE", "every row ran", &t[11]);
    }
}

/// The BlocksDS console: engine B BG0, tile = character - 32.
fn blocksds_console(n: &mut Nds) -> Vec<String> {
    let mut result = Vec::new();
    let base = 0x0620_0000u32 + ((b_read16(n, 0x0400_1008u32) >> 8) & 0x1F) * 0x800;
    for y in 0..24 {
        let mut r = String::new();
        for x in 0..32 {
            let t = (b_read16(n, base + ((y * 32 + x) as u32) * 2) & 0x3FF) as isize + 32;
            r.push(if (32..=126).contains(&t) { t as u8 as char } else { ' ' });
        }
        result.push(strip_trailing(&r));
    }
    result
}

fn data_cache_mirrors() {
    println!("ARM9 data cache: mirrors are separate lines");
    let mut nb = machine();
    let n = &mut *nb;
    cache_on(n, true);
    b_cp15_write(n, 0, 6, 1, 0, 0x0200_002Fu32); // main RAM and its mirrors, 16 MB
    const A: u32 = 0x0210_0000u32;
    b_write32(n, A, 0x1111_1111u32); // write miss: memory
    let _ = b_read32(n, A); // line filled under A
    b_write32(n, A + 0x40_0000, 0x7777_7777u32); // the mirror misses: memory
    check(b_read32(n, A) == 0x1111_1111u32, "a store through a mirror leaves the line under A stale", "");
    check(b7_read32(n, A) == 0x7777_7777u32, "memory holds the mirror's store", "");
}

fn swi_calls_rom() {
    println!("BlocksDS system/swi_calls (HLE BIOS)");
    if let Some(mut nb) = load_rom("blocksds/tests/system__swi_calls.nds") {
        let n = &mut *nb;
        for f in 0..60 {
            n.run_frame();
        }
        let rows = blocksds_console(n);
        check(
            rows.iter().any(|s| s == "swiIsDebugger(): 1"),
            "swiIsDebugger() with the data cache on: 1 (GBATEK: \"always returns 8MB state\")",
            "",
        );
        check(
            rows.iter().any(|s| s == "swiDivide(2000, 7): 285") && rows.iter().any(|s| s == "swiSqrt(3000): 54"),
            "Divide, Sqrt",
            "",
        );
    }
}

fn data_cache_ops_rom() {
    println!("BlocksDS cache/data_cache_ops");
    if let Some(mut nb) = load_rom("blocksds/tests/cache__data_cache_ops.nds") {
        let n = &mut *nb;
        for f in 0..120 {
            n.run_frame();
        }
        let rows = blocksds_console(n);
        // the source's comment: the hardware's results
        let want = [
            (1usize, "Ones:    256    0    0"),
            (2, "Twoes:   256    0    0"),
            (5, "Ones:    128  128    0"),
            (6, "Twoes:   128    0  128"),
            (9, "Ones:    128  128    0"),
            (10, "Twoes:   128    0  128"),
            (13, "Ones:      0  256    0"),
            (14, "Twoes:     0    0  256"),
            (17, "Ones:    256    0    0"),
            (18, "Twoes:   256    0    0"),
        ];
        for (row, w) in want {
            check(strip(&rows[row]) == w, &format!("row {}: {}", row, w), &rows[row]);
        }
    }
}

/// The libnds demo console: engine B BG0, tile = character.
fn libnds_console(n: &mut Nds) -> String {
    let mut result = String::new();
    let base = 0x0620_0000u32 + ((b_read16(n, 0x0400_1008u32) >> 8) & 0x1F) * 0x800;
    for i in 0..32 * 24 {
        let t = (b_read16(n, base + (i as u32) * 2) & 0x3FF) as isize;
        result.push(if (32..=126).contains(&t) { t as u8 as char } else { ' ' });
    }
    result
}

fn number_after(s: &str, key: &str) -> isize {
    let mut result: isize = 0;
    let k = match s.find(key) {
        Some(k) => k,
        None => return -1,
    };
    let b = s.as_bytes();
    let mut j = k + key.len();
    while j < b.len() && b[j].is_ascii_digit() {
        result = result * 10 + (b[j] - b'0') as isize;
        j += 1;
    }
    result
}

fn polyrastertest_rom() {
    // 77 one-polygon scenes compared span by span (and some colour by
    // colour) with data recorded on hardware (docs/nds/3d-edges.md). Manual
    // mode (SELECT held at boot) stops at every scene; A moves on.
    println!("polyrastertest v1.0.2-b (hardware-recorded spans)");
    if let Some(mut nb) = load_rom("polyrastertest/polyrastertest.nds") {
        let n = &mut *nb;
        n.set_button(nbSelect, true);
        let mut seen: isize = 0;
        let mut passed: isize = 0;
        let mut fails: Vec<isize> = Vec::new();
        let mut press = 0;
        let mut release = 0;
        for f in 1..=3000 {
            n.run_frame();
            if f == 20 {
                n.set_button(nbSelect, false);
            }
            if f == press {
                n.set_button(nbA, true);
            }
            if f == release {
                n.set_button(nbA, false);
            }
            // a scene's result: the ROM shows VRAM_A (display mode 2)
            if f < release + 2 || ((b_read32(n, 0x0400_0000u32) >> 16) & 3) != 2 {
                continue;
            }
            let text = libnds_console(n);
            let t = number_after(&text, "Viewing Test ");
            if t <= seen {
                continue;
            }
            let p = number_after(&text, "Tests Passed: ");
            if p == passed {
                fails.push(t);
            }
            seen = t;
            passed = p;
            if seen == 77 {
                break;
            }
            press = f + 1;
            release = f + 4;
        }
        check(seen == 77, "all 77 scenes ran", &format!("{}", seen));
        // 50 before the edge rules of docs/nds/3d-edges.md ("Chains, facing
        // and swapped rows"), 73 before "Overlapping edges with edge marking"
        // and the swapped x-major coverage; the hardware passes 77
        check(passed == 77, "77 of 77 pass", &format!("{}", passed));
        check(fails.len() == 0, "none failing", &fails.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
    }
}

fn main() {
    powcnt_gating();
    disp_powcnt_rom();
    data_cache_contents();
    instruction_cache_contents();
    fetch_fast_paths();
    data_tlb();
    fetch_jumps();
    data_tlb_random();
    irq_at_next_opcode();
    icache_stale_rom();
    data_cache_mirrors();
    swi_calls_rom();
    data_cache_ops_rom();
    polyrastertest_rom();

    println!("{} failure(s)", failures.get());
    if failures.get() > 0 {
        std::process::exit(1);
    }
}
