//! The single-core GBA modes of `tests/dingbat_test.nim` (state round trip,
//! jsmolka, FuzzARM, libgba console text) and the link ROMs' EWRAM contracts.
use super::*;
use dingbat_core::gba::*;

// Save/load-state roundtrip: save after `warmup` frames, run 60 more on the
// original and on a fresh emulator that loaded the state, and compare both
// the framebuffers and the re-saved state files byte for byte.
pub fn state_roundtrip(rom_path: &str, bios_path: &str, warmup: isize) -> i32 {
    const POST_FRAMES: isize = 60;
    let state_path = format!("{rom_path}.roundtrip.state");
    let state_path1 = format!("{rom_path}.roundtrip1.state");
    let state_path2 = format!("{rom_path}.roundtrip2.state");
    // defer: remove the three state files on every return
    struct RemoveOnDrop(Vec<String>);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            for p in &self.0 {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let _cleanup = RemoveOnDrop(vec![state_path.clone(), state_path1.clone(), state_path2.clone()]);
    let ext = split_file_ext(rom_path).to_ascii_lowercase();
    let fb1: Vec<u16>;
    let fb2: Vec<u16>;
    if ext == ".gba" || ext == ".bin" {
        let make_gba = || make_test_gba(bios_path, rom_path);
        let mut emu1 = make_gba();
        for _ in 0..warmup {
            step_frame(&mut emu1);
        }
        if !save_state(&mut emu1, &state_path, false) {
            println!("ROUNDTRIP: save failed");
            return 1;
        }
        let mut emu2 = make_gba();
        if !load_state(&mut emu2, &state_path) {
            println!("ROUNDTRIP: load failed");
            return 1;
        }
        for _ in 0..POST_FRAMES {
            step_frame(&mut emu1);
        }
        for _ in 0..POST_FRAMES {
            step_frame(&mut emu2);
        }
        fb1 = emu1.ppu.framebuffer.clone();
        fb2 = emu2.ppu.framebuffer.clone();
        if !save_state(&mut emu1, &state_path1, false) || !save_state(&mut emu2, &state_path2, false) {
            println!("ROUNDTRIP: re-save failed");
            return 1;
        }
    } else {
        let make_gb = || make_test_gb(rom_path);
        let mut emu1 = make_gb();
        for _ in 0..warmup {
            gbcore::step_frame(&mut emu1);
        }
        if !gbcore::save_state(&mut emu1, &state_path, false) {
            println!("ROUNDTRIP: save failed");
            return 1;
        }
        let mut emu2 = make_gb();
        if !gbcore::load_state(&mut emu2, &state_path) {
            println!("ROUNDTRIP: load failed");
            return 1;
        }
        for _ in 0..POST_FRAMES {
            gbcore::step_frame(&mut emu1);
        }
        for _ in 0..POST_FRAMES {
            gbcore::step_frame(&mut emu2);
        }
        fb1 = emu1.ppu.framebuffer.clone();
        fb2 = emu2.ppu.framebuffer.clone();
        if !gbcore::save_state(&mut emu1, &state_path1, false) || !gbcore::save_state(&mut emu2, &state_path2, false) {
            println!("ROUNDTRIP: re-save failed");
            return 1;
        }
    }
    let h1 = fb_hash(&fb1);
    let h2 = fb_hash(&fb2);
    let fb_ok = fb1 == fb2;
    // PORT: readFile raising IOError (uncaught) -> die.
    let read = |p: &str| match std::fs::read(p) {
        Ok(v) => v,
        Err(e) => die(&format!("cannot open: {p} ({e}) [IOError]")),
    };
    let state_ok = read(&state_path1) == read(&state_path2);
    println!(
        "ROUNDTRIP framebuffer: {} vs {}{}",
        nim_to_hex(h1 as u64, 8),
        nim_to_hex(h2 as u64, 8),
        if fb_ok { " MATCH" } else { " MISMATCH" }
    );
    println!("ROUNDTRIP full state:  {}", if state_ok { "MATCH" } else { "MISMATCH" });
    if fb_ok && state_ok {
        0
    } else {
        1
    }
}

// --- linktest ROM helpers (tests/roms/linktest.s EWRAM contract) ---

pub fn ew16(g: &Gba, offset: isize) -> u16 {
    (g.bus.wram_board[offset as usize] as u16) | ((g.bus.wram_board[offset as usize + 1] as u16) << 8)
}
pub fn ew32(g: &Gba, offset: isize) -> u32 {
    (ew16(g, offset) as u32) | ((ew16(g, offset + 2) as u32) << 16)
}
pub fn linktest_finished(g: &Gba) -> bool {
    ew16(g, 0x800) == 0xCAFEu16
}

pub const LINKTEST_ROUNDS: isize = 16;

// Assert one unit's EWRAM log from the linktest ROM: role bits, both
// receive-latch slots for every round, and the serial IRQ count. Returns the
// number of failed checks (also echoed with the given prefix).
pub fn check_linktest_unit(g: &Gba, unit: isize, prefix: &str) -> isize {
    let mut failures = 0;
    let mut check = |cond: bool, msg: String| {
        if !cond {
            println!("{prefix} FAIL: {msg}");
            failures += 1;
        }
    };
    let who = if unit == 0 { "parent" } else { "child" };
    // Role bits (SIOCNT snapshot, busy bit masked): SI=0/SD=1/ID=0 on the
    // parent; SI=1/SD=1/ID=1 on the child.
    let role = ew16(g, 0x804) & 0x7Cu16;
    let expected_role = if unit == 0 { 0x08u16 } else { 0x1Cu16 };
    check(
        role == expected_role,
        format!(
            "{who} SIOCNT role bits: got 0x{}, expected 0x{}",
            nim_to_hex(role as u64, 2),
            nim_to_hex(expected_role as u64, 2)
        ),
    );
    for k in 0..LINKTEST_ROUNDS {
        let slot0 = ew16(g, k * 2);
        let slot1 = ew16(g, 0x400 + k * 2);
        check(
            slot0 == (0xA000u16 | k as u16),
            format!("{who} round {k} SIOMULTI0: got 0x{}", nim_to_hex(slot0 as u64, 4)),
        );
        check(
            slot1 == (0xB000u16 | k as u16),
            format!("{who} round {k} SIOMULTI1: got 0x{}", nim_to_hex(slot1 as u64, 4)),
        );
    }
    let irqs = ew16(g, 0x808);
    check(
        irqs == LINKTEST_ROUNDS as u16,
        format!("{who} serial IRQ count: got {irqs}, expected {LINKTEST_ROUNDS}"),
    );
    failures
}

// --- normlinktest ROM helpers (tests/roms/normlinktest.s EWRAM contract) ---
// Normal-mode (8-bit) full-duplex link: unit 0 = master (internal clock),
// unit 1 = slave (external clock). Master sends 0xC0|round, slave answers
// 0xD0|round; the swap lands each unit's byte in the other's SIODATA8, so
// every unit logs the PEER's byte per round.

pub const NORMLINK_ROUNDS: isize = 16;

pub fn check_normlink_unit(g: &Gba, unit: isize, prefix: &str) -> isize {
    let mut failures = 0;
    let mut check = |cond: bool, msg: String| {
        if !cond {
            println!("{prefix} FAIL: {msg}");
            failures += 1;
        }
    };
    let who = if unit == 0 { "master" } else { "slave" };
    // Internal-clock bit (SIOCNT bit 0): set on the master, clear on the slave.
    let ictl = ew16(g, 0x804) & 0x0001u16;
    let expected_ictl = if unit == 0 { 0x0001u16 } else { 0x0000u16 };
    check(
        ictl == expected_ictl,
        format!("{who} internal-clock bit: got {ictl}, expected {expected_ictl}"),
    );
    for k in 0..NORMLINK_ROUNDS {
        let got = ew16(g, k * 2);
        let expected = (if unit == 0 { 0xD0u16 } else { 0xC0u16 }) | k as u16;
        check(
            got == expected,
            format!(
                "{who} round {k} received byte: got 0x{}, expected 0x{}",
                nim_to_hex(got as u64, 4),
                nim_to_hex(expected as u64, 4)
            ),
        );
    }
    let irqs = ew16(g, 0x808);
    check(
        irqs == NORMLINK_ROUNDS as u16,
        format!("{who} serial IRQ count: got {irqs}, expected {NORMLINK_ROUNDS}"),
    );
    failures
}

// Normal 32-bit variant: unit 0 master sends 0xA5A50000|round, unit 1 slave
// answers 0x5A5A0000|round; the full-duplex swap of the 32-bit SIODATA32
// register lands each unit's word in the other's, logged at 0x000+4*round.
pub fn check_norm32link_unit(g: &Gba, unit: isize, prefix: &str) -> isize {
    let mut failures = 0;
    let mut check = |cond: bool, msg: String| {
        if !cond {
            println!("{prefix} FAIL: {msg}");
            failures += 1;
        }
    };
    let ew32 = |g: &Gba, off: isize| -> u32 { (ew16(g, off) as u32) | ((ew16(g, off + 2) as u32) << 16) };
    let who = if unit == 0 { "master" } else { "slave" };
    let ictl = ew16(g, 0x804) & 0x0001u16;
    let expected_ictl = if unit == 0 { 0x0001u16 } else { 0x0000u16 };
    check(
        ictl == expected_ictl,
        format!("{who} internal-clock bit: got {ictl}, expected {expected_ictl}"),
    );
    for k in 0..NORMLINK_ROUNDS {
        let got = ew32(g, k * 4);
        let expected = (if unit == 0 { 0x5A5A0000u32 } else { 0xA5A50000u32 }) | k as u32;
        check(
            got == expected,
            format!(
                "{who} round {k} received word: got 0x{}, expected 0x{}",
                nim_to_hex(got as u64, 8),
                nim_to_hex(expected as u64, 8)
            ),
        );
    }
    let irqs = ew16(g, 0x808);
    check(
        irqs == NORMLINK_ROUNDS as u16,
        format!("{who} serial IRQ count: got {irqs}, expected {NORMLINK_ROUNDS}"),
    );
    failures
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinkContract {
    /// linktest.gba: multi-player rounds
    lcMulti,
    /// normlinktest.gba: normal 8-bit full-duplex rounds
    lcNormal,
    /// norm32linktest.gba: normal 32-bit full-duplex rounds
    lcNormal32,
}
pub use LinkContract::*;

pub fn check_link_unit(g: &Gba, unit: isize, prefix: &str, contract: LinkContract) -> isize {
    match contract {
        lcMulti => check_linktest_unit(g, unit, prefix),
        lcNormal => check_normlink_unit(g, unit, prefix),
        lcNormal32 => check_norm32link_unit(g, unit, prefix),
    }
}

pub fn link_rounds(contract: LinkContract) -> isize {
    match contract {
        lcMulti => LINKTEST_ROUNDS,
        lcNormal | lcNormal32 => NORMLINK_ROUNDS,
    }
}

pub fn link_desc(contract: LinkContract) -> &'static str {
    match contract {
        lcMulti => "multi-mode rounds, both directions, IDs and IRQs verified",
        lcNormal => "normal 8-bit full-duplex rounds, master/slave swap and IRQs verified",
        lcNormal32 => "normal 32-bit full-duplex rounds, master/slave swap and IRQs verified",
    }
}

// jsmolka's gba-tests share one protocol (lib/macros.inc): r12 holds the
// verdict, the ROM branches to `eval` on the FIRST failing check with r12 =
// that check's number, then spins in `idle: b idle`; r12 survives the spin
// (0 = all passed). Read r12 rather than the rendered "Failed test NNN": the
// on-screen report goes through SWI 6 and a mode-4 blit, so pixels would
// make the verdict depend on the BIOS and PPU too.
pub fn jsmolka_test(rom_path: &str, bios_path: &str, timeout_frames: isize) -> i32 {
    let mut emu = make_test_gba(bios_path, rom_path);
    // The save/ ROMs check what an untouched backup chip reads back, so detach
    // the .sav: new_storage has applied the power-on fill and write_save is a
    // no-op on an empty path.
    emu.storage.save_path = String::new();

    // The spin is a one-instruction self-branch, so r15 is constant at frame
    // boundaries once reached; two stationary frames is the done signal.
    let mut prev_pc = !0u32;
    let mut stable = 0;
    let mut frames = 0;
    while frames < timeout_frames {
        // PORT: Nim reports an exception out of step_frame ("Emulator
        // exception at frame N", exit 1); the Rust core has none.
        step_frame(&mut emu);
        frames += 1;
        let pc = emu.cpu.r[15];
        if pc == prev_pc {
            stable += 1;
            if stable >= 2 {
                break;
            }
        } else {
            stable = 0;
            prev_pc = pc;
        }
    }

    if stable < 2 {
        println!("TIMEOUT after {frames} frames (never reached the idle spin)");
        return 1;
    }
    let verdict = emu.cpu.r[12];
    if verdict == 0 {
        println!("All tests passed");
        return 0;
    }
    println!("Failed test {verdict}");
    1
}

// ==================== DenSinH/FuzzARM ====================
//
// Five prebuilt ROMs, each 10000 randomly generated ARM/Thumb instruction
// tests. This mode drives the ROM's "press any button to continue" gate and
// reads its 16-word eWRAM dump, so every failing test is reported and the
// verdict never depends on the PPU, the BIOS or a frame hash.
//
// Protocol (asm/run_tests.asm upstream): on a mismatch the ROM writes 16
// words to 0x02000000 and spins in wait_until_keys_up / wait_until_key_down
// reading KEYINPUT; any button other than L/R resumes; after the last test
// it draws "End of testing" and falls into a one-instruction self-branch.
// KEYINPUT is the only input register the ROM touches, so `keyinput_reads`
// moving across a frame means a failure report is on screen.
//
// eWRAM layout, 16 words at 0x02000000 (words 10 and 14 are padding):
//   0      'AAAA' / 'TTTT'   ARM or Thumb state
//   1-3    opcode text, 12 ASCII chars
//   4-6    initial r0, r1, r2      7   initial CPSR
//   8-9    got r3, r4              11  got CPSR
//   12-13  expected r3, r4         15  expected CPSR
// r3 is the shifted operand and r4 the result, so which differs separates a
// barrel-shifter bug from an ALU bug from a flag bug.
#[derive(Clone, Default)]
pub struct FuzzArmFail {
    /// 'A' (ARM) or 'T' (Thumb)
    pub state: u8,
    /// e.g. "tst lsl", "smull", "strh/ldrsh"
    pub opcode: Vec<u8>,
    pub r0: u32,
    pub r1: u32,
    pub r2: u32,
    pub cpsr_in: u32,
    pub got_r3: u32,
    pub got_r4: u32,
    pub got_cpsr: u32,
    pub exp_r3: u32,
    pub exp_r4: u32,
    pub exp_cpsr: u32,
}

pub fn fa_hex(v: u32) -> String {
    nim_to_hex(v as u64, 8)
}

pub fn fa_word(b: &[u8], off: usize) -> u32 {
    (b[off] as u32) | ((b[off + 1] as u32) << 8) | ((b[off + 2] as u32) << 16) | ((b[off + 3] as u32) << 24)
}

/// Address of `mainloop: b mainloop` (0xEAFFFFFE), the self-branch the ROM
/// falls into after "End of testing"; 0 if the word is not unique in the
/// image. Do NOT score "finished" as a PC unchanged across two frame
/// boundaries: this ROM never waits on vblank, so boundaries land mid-loop
/// and repeat, which silently truncated whole runs.
pub fn fuzzarm_done_addr(rom_path: &str) -> u32 {
    let data = match std::fs::read(rom_path) {
        Ok(d) => d,
        Err(_) => return 0,
    };
    let mut found = 0u32;
    let mut hits = 0;
    let mut off = 0usize;
    while off + 4 <= data.len() {
        if data[off] as u32 == 0xFEu32
            && data[off + 1] as u32 == 0xFFu32
            && data[off + 2] as u32 == 0xFFu32
            && data[off + 3] as u32 == 0xEAu32
        {
            hits += 1;
            found = 0x08000000u32 + off as u32;
        }
        off += 4;
    }
    if hits == 1 {
        found
    } else {
        0
    }
}

/// The test count, read out of the image: `run_tests` opens with
/// `stmdb sp!, {r0-r12, lr}` (0xE92D5FFF) then `set_word r11, tests` (four
/// rotated immediates) then `ldmia r11!, {r12}`. 0 if the pattern is gone;
/// only the printed total depends on it.
pub fn fuzzarm_test_count(rom_path: &str) -> isize {
    let data = match std::fs::read(rom_path) {
        Ok(d) => d,
        Err(_) => return 0,
    };
    let word = |off: usize| -> u32 {
        (data[off] as u32) | ((data[off + 1] as u32) << 8) | ((data[off + 2] as u32) << 16) | ((data[off + 3] as u32) << 24)
    };
    let mut off = 0usize;
    while off + 24 <= data.len() {
        if word(off) == 0xE92D5FFFu32 {
            let mut addr_val = 0u32;
            for k in 1..=4 {
                let w = word(off + 4 * k);
                let imm = w & 0xFFu32;
                let rot = (w >> 8) & 0xFu32;
                addr_val = addr_val | (if rot == 0 { imm } else { (imm >> (2 * rot)) | (imm << (32 - 2 * rot)) });
            }
            let rel = addr_val as isize - 0x08000000;
            if rel >= 0 && rel as usize + 4 <= data.len() {
                return word(rel as usize) as isize;
            }
            return 0;
        }
        off += 4;
    }
    0
}

pub fn fuzzarm_test(rom_path: &str, bios_path: &str, timeout_frames: isize, max_fails: isize) -> i32 {
    let mut emu = make_test_gba(bios_path, rom_path);
    emu.storage.save_path = String::new(); // never drop a .sav next to a downloaded ROM

    let total = fuzzarm_test_count(rom_path);
    let done_addr = fuzzarm_done_addr(rom_path);
    if done_addr == 0 {
        stderr_line(
            format!("  warning: no unique `b .` end marker in {rom_path}; falling back to a stalled-PC heuristic")
                .as_bytes(),
        );
    }
    let mut fails: Vec<FuzzArmFail> = Vec::new();
    // Ack state machine. 0 = watching for a failure report; 1 = A is held for
    // this frame so the ROM leaves wait_until_key_down. Two frames per failure:
    // the held frame runs on until the *next* failure parks in wait_until_keys_up,
    // and the frame after (A released) clears that gate and re-reads KEYINPUT.
    let mut acking = false;
    keyinput_reads.with(|c| c.set(0));
    let mut prev_reads: isize = 0;
    let mut prev_pc = !0u32;
    let mut stable = 0;
    let mut frames: isize = 0;
    let mut capped = false;
    let mut finished = false;

    while frames < timeout_frames {
        // PORT: Nim reports an exception out of step_frame to stderr and
        // returns 1; the Rust core has none.
        step_frame(&mut emu);
        frames += 1;
        let reads = keyinput_reads.with(|c| c.get());
        let delta = reads - prev_reads;
        prev_reads = reads;
        if acking {
            handle_input(&mut emu, Input::A, false);
            acking = false;
            continue;
        }
        if delta > 0 {
            let w = &emu.bus.wram_board[..];
            let mut op: Vec<u8> = Vec::new();
            for i in 4..16 {
                op.push(w[i]);
            }
            fails.push(FuzzArmFail {
                state: w[0],
                opcode: nim_strip(&op).to_vec(),
                r0: fa_word(w, 16),
                r1: fa_word(w, 20),
                r2: fa_word(w, 24),
                cpsr_in: fa_word(w, 28),
                got_r3: fa_word(w, 32),
                got_r4: fa_word(w, 36),
                got_cpsr: fa_word(w, 44),
                exp_r3: fa_word(w, 48),
                exp_r4: fa_word(w, 52),
                exp_cpsr: fa_word(w, 60),
            });
            let f = &fails[fails.len() - 1];
            let mut line: Vec<u8> = format!("  fail {}  ", fails.len()).into_bytes();
            line.extend_from_slice(if f.state == b'T' { b"THUMB " } else { b"ARM   " });
            line.extend_from_slice(&f.opcode);
            line.extend_from_slice(
                format!(
                    "  in r0={} r1={} r2={} cpsr={}  got r3={} r4={} cpsr={}  exp r3={} r4={} cpsr={}",
                    fa_hex(f.r0),
                    fa_hex(f.r1),
                    fa_hex(f.r2),
                    fa_hex(f.cpsr_in),
                    fa_hex(f.got_r3),
                    fa_hex(f.got_r4),
                    fa_hex(f.got_cpsr),
                    fa_hex(f.exp_r3),
                    fa_hex(f.exp_r4),
                    fa_hex(f.exp_cpsr)
                )
                .as_bytes(),
            );
            stderr_line(&line);
            if fails.len() as isize >= max_fails {
                capped = true;
                break;
            }
            handle_input(&mut emu, Input::A, true);
            acking = true;
            stable = 0;
            prev_pc = !0u32;
            continue;
        }
        // Nothing waiting on input: either still testing, or parked on the
        // one-instruction self-branch after "End of testing". r15 leads the
        // executing instruction by the pipeline depth, so accept the marker
        // address plus one prefetch's worth.
        let pc = emu.cpu.r[15];
        if done_addr != 0 {
            if pc >= done_addr && pc <= done_addr + 8 {
                finished = true;
                break;
            }
        } else if pc == prev_pc {
            // Fallback only (marker not unique): demand a long stall, because a
            // single repeated frame-boundary PC means nothing in this ROM.
            stable += 1;
            if stable >= 60 {
                finished = true;
                break;
            }
        } else {
            stable = 0;
            prev_pc = pc;
        }
    }

    // Triage rollup by state + opcode + which of r3/r4/CPSR (and which flags)
    // disagreed. Stderr, so the one-line verdict stays the last stdout line.
    if fails.len() > 0 {
        let mut groups: Vec<(Vec<u8>, isize)> = Vec::new();
        for f in &fails {
            let mut tag: Vec<u8> = Vec::new();
            if f.got_r3 != f.exp_r3 {
                tag.extend_from_slice(b" r3");
            }
            if f.got_r4 != f.exp_r4 {
                tag.extend_from_slice(b" r4");
            }
            if f.got_cpsr != f.exp_cpsr {
                tag.extend_from_slice(b" cpsr:");
                let diff = f.got_cpsr ^ f.exp_cpsr;
                for (bit, name) in [(31u32, "N"), (30, "Z"), (29, "C"), (28, "V")] {
                    if (diff & (1u32 << bit)) != 0 {
                        tag.extend_from_slice(name.as_bytes());
                    }
                }
            }
            let mut key: Vec<u8> = (if f.state == b'T' { b"THUMB " } else { b"ARM   " }).to_vec();
            key.extend_from_slice(&f.opcode);
            key.extend_from_slice(b"  [");
            key.extend_from_slice(nim_strip(&tag));
            key.extend_from_slice(b"]");
            let mut found = false;
            for i in 0..groups.len() {
                if groups[i].0 == key {
                    groups[i].1 += 1;
                    found = true;
                    break;
                }
            }
            if !found {
                groups.push((key, 1));
            }
        }
        groups.sort_by(|a, b| b.1.cmp(&a.1));
        stderr_line(
            format!("  --- FuzzARM failure classes ({} failures, {} classes) ---", fails.len(), groups.len()).as_bytes(),
        );
        for (key, n) in &groups {
            let mut line = format!("  {:>6}  ", n).into_bytes();
            line.extend_from_slice(key);
            stderr_line(&line);
        }
    }

    // The verdict line carries a "FUZZARM: " marker so the runner can find it by
    // content. Do NOT let it identify the summary as "the last line" instead:
    // stdout is block-buffered when piped and stderr is not, so the storage
    // layer's early "Backup type could not be identified" can be flushed *after*
    // the whole triage once both streams are merged.
    let total_str = if total > 0 { total.to_string() } else { "?".to_string() };
    let passed_str = if total > 0 { (total - fails.len() as isize).to_string() } else { "?".to_string() };
    if capped {
        println!("FUZZARM: <={passed_str}/{total_str} passed (stopped after {} failures)", fails.len());
        return 1;
    }
    if !finished {
        println!("FUZZARM: timed out after {frames} frames ({} failures so far)", fails.len());
        return 1;
    }
    if fails.len() == 0 {
        println!("FUZZARM: {total_str}/{total_str} passed");
        return 0;
    }
    println!("FUZZARM: {passed_str}/{total_str} passed ({} failed)", fails.len());
    1
}

/// The 30x20 visible cells of libgba's console as text, blank rows left
/// out. consoleDemoInit puts the map at screen base 4, one entry per
/// character, and the tile number is the character's code.
pub fn gba_console_text(emu: &mut Gba) -> Vec<String> {
    const MapBase: isize = 4 * 0x800;
    let mut result: Vec<String> = Vec::new();
    for row in 0..20isize {
        let mut line: Vec<u8> = Vec::new();
        for col in 0..30isize {
            let at = (MapBase + (row * 32 + col) * 2) as usize;
            let tile = ((emu.ppu.vram[at] as isize) | ((emu.ppu.vram[at + 1] as isize) << 8)) & 0x3FF;
            line.push(if (32..=126).contains(&tile) { tile as u8 } else { b'?' });
        }
        let line = nim_strip_trailing(&line);
        if line.len() > 0 {
            result.push(String::from_utf8_lossy(line).into_owned());
        }
    }
    result
}
