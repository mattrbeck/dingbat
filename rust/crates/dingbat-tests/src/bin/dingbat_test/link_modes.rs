//! The modes of `tests/dingbat_test.nim` that need the in-process link
//! (`gba/link.rs`, `gb/link.rs`) or the rewind ring (`common/rewind.rs`):
//! two-core link acceptance, mid-run attach, the input-rollback model, the
//! rewind chain and DocBoy's two-player rows. The networked / speculative /
//! RollbackSession modes are in `link_net_modes.rs`.
use super::*;
use dingbat_core::common::rewind::{REWIND_CAP_BYTES, REWIND_INTERVAL, REWIND_KEY_EVERY, new_rewind};
use dingbat_core::gba::{
    Gba, Link, capture_state, handle_input, new_link, restore_state, state_checksum, step_frame_link,
};
use std::collections::HashMap;

pub use super::link_net_modes::{netlink_test, rollback_net_test, rollback_sync_test, spec_link_bench, spec_link_test};

// Two-core lockstep link acceptance (tests/roms/linktest.s): the multi-mode
// parent sends 0xA000|round, the child answers 0xB000|round, and each unit
// logs its receive latches, SIOCNT role bits and serial-IRQ count to EWRAM.
pub fn link_test(rom1: &str, rom2: &str, bios_path: &str, timeout: isize, contract: LinkContract) -> i32 {
    let make_gba = |rom: &str| make_test_gba(bios_path, rom);
    let cores = vec![make_gba(rom1), make_gba(rom2)];
    let mut lnk = new_link(cores);

    let mut frames = 0;
    while frames < timeout && !(linktest_finished(&lnk.cores[0]) && linktest_finished(&lnk.cores[1])) {
        step_frame_link(&mut lnk);
        frames += 1;
    }

    let mut failures = 0;
    for (i, g) in lnk.cores.iter().enumerate() {
        let who = if i == 0 { "unit 0" } else { "unit 1" };
        if !linktest_finished(g) {
            println!("LINKTEST FAIL: {who} never finished (done flag missing after {frames} frames)");
            failures += 1;
        }
    }
    if failures == 0 {
        for (i, g) in lnk.cores.iter().enumerate() {
            failures += check_link_unit(g, i as isize, "LINKTEST", contract);
        }
    }
    println!(
        "LINKTEST unit 0: {}, unit 1: {} ({frames} frames)",
        if linktest_finished(&lnk.cores[0]) { "complete" } else { "incomplete" },
        if linktest_finished(&lnk.cores[1]) { "complete" } else { "incomplete" }
    );
    if failures == 0 {
        println!("LINKTEST: PASS ({} {})", link_rounds(contract), link_desc(contract));
        0
    } else {
        println!("LINKTEST: FAIL ({failures} failed checks)");
        1
    }
}

// GB two-core lockstep link acceptance (tests/roms/gblinktest.py): the
// harness pokes each unit's role into WRAM 0xC7FF (0 = master, 1 = slave),
// then the units exchange 16 full-duplex bytes — master sends 0xC0|round,
// slave answers 0xD0|round — logging the peer's byte at 0xC000+round, the
// serial-IF count at 0xC808, and 0xCAFE at 0xC800 when done.
pub fn gb_link_test(rom1: &str, rom2: &str, timeout: isize) -> i32 {
    let make_gb = |rom: &str, role: u8| -> Box<gbcore::Gb> {
        let mut result = make_test_gb(rom);
        result.memory.wram[0][0x7FF] = role;
        result
    };
    let cores = vec![make_gb(rom1, 0), make_gb(rom2, 1)];
    // The ROM only INCREMENTS its serial-IF counter at 0xC808 and WRAM does not
    // power up zeroed, so read it as a delta from the power-on byte. Not fixed
    // in the ROM: its fnv1a is the save-state identity of fixtures pinned in
    // tests/savestate_compat_test.nim.
    let irq_base = vec![cores[0].memory.wram[0][0x808], cores[1].memory.wram[0][0x808]];
    let mut lnk = gbcore::new_gb_link(cores);

    let done = |g: &gbcore::Gb| -> bool { g.memory.wram[0][0x800] == 0xFEu8 && g.memory.wram[0][0x801] == 0xCAu8 };

    let mut frames = 0;
    while frames < timeout && !(done(&lnk.cores[0]) && done(&lnk.cores[1])) {
        gbcore::step_frame_link(&mut lnk);
        frames += 1;
    }

    let mut failures = 0;
    macro_rules! check {
        ($cond:expr, $msg:expr $(,)?) => {
            if !$cond {
                println!("GBLINKTEST FAIL: {}", $msg);
                failures += 1;
            }
        };
    }
    for (i, g) in lnk.cores.iter().enumerate() {
        let who = if i == 0 { "master" } else { "slave" };
        check!(done(g), format!("{who} never finished ({frames} frames)"));
    }
    if failures == 0 {
        for (i, g) in lnk.cores.iter().enumerate() {
            let who = if i == 0 { "master" } else { "slave" };
            for r in 0..16usize {
                let got = g.memory.wram[0][r];
                let expected = (if i == 0 { 0xD0u8 } else { 0xC0u8 }) | r as u8;
                check!(
                    got == expected,
                    format!(
                        "{who} round {r} received byte: got 0x{}, expected 0x{}",
                        nim_to_hex(got as u64, 2),
                        nim_to_hex(expected as u64, 2)
                    ),
                );
            }
            let irqs = g.memory.wram[0][0x808] as isize - irq_base[i] as isize;
            check!(irqs == 16, format!("{who} serial-IF count: got {irqs}, expected 16"));
        }
    }
    println!(
        "GBLINKTEST: master {}, slave {} ({frames} frames, {} transfers)",
        if done(&lnk.cores[0]) { "complete" } else { "incomplete" },
        if done(&lnk.cores[1]) { "complete" } else { "incomplete" },
        lnk.transfers
    );
    if failures == 0 {
        println!("GBLINKTEST: PASS (16 full-duplex rounds, both directions and IF counts verified)");
        0
    } else {
        println!("GBLINKTEST: FAIL ({failures} failed checks)");
        1
    }
}

// Mid-game attach acceptance (tests/roms/attachtest.s): boot two cores with
// no link, then plug the lockstep link in mid-run (the analogue of the
// browser's netlink_attach). The ROM re-reads SI every pass, so it picks up
// the cable; the linktest ROM latches its role at boot and cannot.
pub fn attach_test(rom: &str, bios_path: &str, timeout: isize, attach_after: isize) -> i32 {
    let make_gba = || make_test_gba(bios_path, rom);
    let mut cores = vec![make_gba(), make_gba()];
    // Cable-less: the ROM sits in its negotiate loop, both units reading SI=1.
    for _ in 0..attach_after {
        for g in cores.iter_mut() {
            gbacore::step_frame(g);
        }
    }
    // new_link rebinds each core's SIO driver without touching CPU/memory state.
    let mut lnk = new_link(cores);
    let mut frames = 0;
    while frames < timeout && !(linktest_finished(&lnk.cores[0]) && linktest_finished(&lnk.cores[1])) {
        step_frame_link(&mut lnk);
        frames += 1;
    }

    let mut failures = 0;
    for (i, g) in lnk.cores.iter().enumerate() {
        let who = if i == 0 { "unit 0" } else { "unit 1" };
        if !linktest_finished(g) {
            println!(
                "ATTACHTEST FAIL: {who} never finished (done flag missing {attach_after} cable-less + {frames} linked frames)"
            );
            failures += 1;
        }
    }
    if failures == 0 {
        for (i, g) in lnk.cores.iter().enumerate() {
            failures += check_link_unit(g, i as isize, "ATTACHTEST", lcMulti);
        }
    }
    println!("ATTACHTEST: attached after {attach_after} cable-less frames, finished in {frames} linked frames");
    if failures == 0 {
        println!(
            "ATTACHTEST: PASS (mid-run attach, {LINKTEST_ROUNDS} multi-mode rounds after the cable was plugged in)"
        );
        0
    } else {
        println!("ATTACHTEST: FAIL ({failures} failed checks)");
        1
    }
}

// Rewind verification: snapshot while running forward as the frontend does,
// then pop backward and require byte-exact payloads through the XOR-delta
// chain (a few steps back and all the way to the oldest) and a resumable
// emulator.
pub fn rewind_test(rom_path: &str, bios_path: &str) -> i32 {
    const TOTAL_FRAMES: isize = 300;
    let ext = split_file_ext(rom_path).to_ascii_lowercase();
    let mut rw = new_rewind(REWIND_CAP_BYTES, REWIND_INTERVAL, REWIND_KEY_EVERY);
    let mut ref_first: Vec<u8> = Vec::new(); // payload of the very first snapshot
    let mut ref_mid: Vec<u8> = Vec::new(); // payload of snapshot 20
    let mut snapshots = 0;

    macro_rules! drive {
        ($emu:expr, $core:ident) => {{
            let emu = &mut *$emu;
            for f in 1..=TOTAL_FRAMES {
                $core::step_frame(emu);
                if rw.maybe_push(emu, &mut |g| $core::state_payload(g), None) {
                    snapshots += 1;
                    if snapshots == 1 {
                        ref_first = $core::state_payload(emu);
                    }
                    if snapshots == 20 {
                        ref_mid = $core::state_payload(emu);
                    }
                }
            }
            println!(
                "REWIND history:    {} snapshots in {} bytes ({} bytes/full snapshot)",
                rw.len(),
                rw.mem_used(),
                ref_mid.len()
            );
            let mut popped: Vec<u8> = Vec::new();
            for _ in 1..=(snapshots - 19) {
                popped = rw.pop().unwrap_or_else(|e| die(&e));
            }
            let mid_ok = popped == ref_mid;
            println!("REWIND mid-chain:  {}", if mid_ok { "MATCH" } else { "MISMATCH" });
            if let Err(e) = $core::apply_state_payload(emu, &popped) {
                die(&e.to_string());
            }
            let apply_ok = $core::state_payload(emu) == ref_mid;
            for _ in 1..=10 {
                $core::step_frame(emu);
            }
            println!("REWIND apply:      {}", if apply_ok { "MATCH" } else { "MISMATCH" });
            let mut last: Vec<u8> = Vec::new();
            loop {
                let s = rw.pop().unwrap_or_else(|e| die(&e));
                if s.len() == 0 {
                    break;
                }
                last = s;
            }
            let full_ok = last == ref_first;
            println!("REWIND full chain: {}", if full_ok { "MATCH" } else { "MISMATCH" });
            if mid_ok && apply_ok && full_ok {
                return 0;
            } else {
                return 1;
            }
        }};
    }

    if ext == ".gba" || ext == ".bin" {
        let is_hle = bios_path == "hle" || bios_path == "";
        let actual_bios = if is_hle { "" } else { bios_path };
        let mut emu = ok_or_die(gbacore::new_gba(actual_bios, rom_path, false, is_hle, false));
        emu.test_output = Some(Box::new(new_test_output()));
        ok_or_die(gbacore::post_init(&mut emu));
        drive!(emu, gbacore)
    } else {
        let mut emu = ok_or_die(gbcore::new_gb("", rom_path, true, false, false, false));
        emu.test_output = Some(Box::new(new_test_output()));
        gbcore::post_init(&mut emu);
        drive!(emu, gbcore)
    }
}

pub fn rollback_test(rom: &str, bios_path: &str) -> i32 {
    // Input-rollback netplay model: run BOTH cores locally, network only the
    // two players' inputs, predict the remote input and roll back when a late
    // input mispredicts; the SIO cable is resolved locally. Uses inputrec.gba,
    // whose accumulator depends on the exact input timeline. Also checks the
    // primitives: determinism, capture/restore, chained restore, frame(-1)
    // capture, and restore-older-onto-newer-then-replay.
    const FRAMES: usize = 90;
    const DELAY: isize = 3; // remote input lands this many frames late (predict meanwhile)
    let make_link = || -> Link {
        let mk = || make_test_gba(bios_path, rom);
        new_link(vec![mk(), mk()])
    };

    // Deterministic per-frame held-buttons for each player. Player 1 changes often
    // so the "repeat last" predictor misses a lot → the rollback path is exercised.
    // PORT: set[Input] -> a u32 bit mask, bit = ordinal.
    let incl = |s: &mut u32, i: Input| *s |= 1u32 << i.ord();
    let mut script = [[0u32; 2]; FRAMES];
    for f in 0..FRAMES {
        let (mut s0, mut s1) = (0u32, 0u32);
        if f % 2 == 0 {
            incl(&mut s0, Input::A);
        }
        if f % 5 == 0 {
            incl(&mut s0, Input::RIGHT);
        }
        if f % 3 == 0 {
            incl(&mut s0, Input::START);
        }
        if f % 3 == 0 {
            incl(&mut s1, Input::B);
        }
        if f % 4 == 0 {
            incl(&mut s1, Input::LEFT);
        }
        if f % 7 == 0 {
            incl(&mut s1, Input::UP);
        }
        if f % 11 == 0 {
            incl(&mut s1, Input::A);
        }
        script[f] = [s0, s1];
    }

    let apply = |link: &mut Link, s0: u32, s1: u32| {
        for &inp in Input::ALL {
            handle_input(&mut link.cores[0], inp, (s0 >> inp.ord()) & 1 != 0);
            handle_input(&mut link.cores[1], inp, (s1 >> inp.ord()) & 1 != 0);
        }
    };
    let restore = |link: &mut Link, s: &dingbat_core::gba::LinkSnapshot| {
        if let Err(e) = restore_state(link, s) {
            die(&e.to_string());
        }
    };

    let mut truth = make_link();
    for f in 0..FRAMES {
        apply(&mut truth, script[f][0], script[f][1]);
        step_frame_link(&mut truth);
    }
    let want_sum = state_checksum(&mut truth);

    // Foundation checks: the rollback machinery primitives.
    let mut foundation = true;
    let mut note = |name: &str, ok: bool| {
        println!("ROLLBACK {} {name}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            foundation = false;
        }
    };
    {
        // (1) determinism: a second identical run must match.
        let mut t2 = make_link();
        for f in 0..FRAMES {
            apply(&mut t2, script[f][0], script[f][1]);
            step_frame_link(&mut t2);
        }
        note("determinism", state_checksum(&mut t2) == want_sum);
    }
    {
        // (2) capture/restore round-trip (older snapshot onto newer state).
        let mut l = make_link();
        for f in 0..20 {
            apply(&mut l, script[f][0], script[f][1]);
            step_frame_link(&mut l);
        }
        let snap = capture_state(&mut l);
        for f in 20..40 {
            apply(&mut l, script[f][0], script[f][1]);
            step_frame_link(&mut l);
        }
        let sumA = state_checksum(&mut l);
        restore(&mut l, &snap);
        for f in 20..40 {
            apply(&mut l, script[f][0], script[f][1]);
            step_frame_link(&mut l);
        }
        note("restore round-trip", state_checksum(&mut l) == sumA);
    }
    {
        // (3) chained restore: continuous vs snapshot-restore-snapshot-restore.
        let mut cont = make_link();
        for f in 0..20 {
            apply(&mut cont, script[f][0], script[f][1]);
            step_frame_link(&mut cont);
        }
        let sumCont = state_checksum(&mut cont);
        let mut l = make_link();
        for f in 0..10 {
            apply(&mut l, script[f][0], script[f][1]);
            step_frame_link(&mut l);
        }
        let s = capture_state(&mut l);
        restore(&mut l, &s);
        for f in 10..15 {
            apply(&mut l, script[f][0], script[f][1]);
            step_frame_link(&mut l);
        }
        let s = capture_state(&mut l);
        restore(&mut l, &s);
        for f in 15..20 {
            apply(&mut l, script[f][0], script[f][1]);
            step_frame_link(&mut l);
        }
        note("chained restore", state_checksum(&mut l) == sumCont);
    }
    {
        // (4) capture on a never-stepped core (frame -1), restore, replay.
        let mut a = make_link();
        for f in 0..5 {
            apply(&mut a, script[f][0], script[f][1]);
            step_frame_link(&mut a);
        }
        let mut b = make_link();
        let s = capture_state(&mut b);
        restore(&mut b, &s);
        for f in 0..5 {
            apply(&mut b, script[f][0], script[f][1]);
            step_frame_link(&mut b);
        }
        note("frame(-1) capture", state_checksum(&mut a) == state_checksum(&mut b));
    }
    {
        // (5) THE failing pattern: restore an OLDER snapshot onto a link that was
        //      advanced with DIFFERENT (predicted) inputs, then replay with real input.
        let mut l = make_link();
        for f in 0..10 {
            apply(&mut l, script[f][0], script[f][1]);
            step_frame_link(&mut l);
        }
        let snap10 = capture_state(&mut l);
        for f in 10..14 {
            apply(&mut l, script[f][0], 0);
            step_frame_link(&mut l); // predict empty p1
        }
        restore(&mut l, &snap10); // older onto newer
        apply(&mut l, script[10][0], script[10][1]);
        step_frame_link(&mut l); // replay frame 10 real
        let sumR = state_checksum(&mut l);
        let mut c = make_link();
        for f in 0..10 {
            apply(&mut c, script[f][0], script[f][1]);
            step_frame_link(&mut c);
        }
        apply(&mut c, script[10][0], script[10][1]);
        step_frame_link(&mut c);
        note("restore-older-onto-newer + replay", sumR == state_checksum(&mut c));
    }
    {
        // (6) SIOMULTI0-3 receive latches survive capture/restore: they are
        //      NOT in state_payload, and a rollback that skipped them replays stale
        //      link words. inputrec.gba never drives SIO, so set them directly.
        let mut l = make_link();
        l.cores[0].serial.multi_recv = [0x1111u16, 0x2222, 0x3333, 0x4444];
        l.cores[1].serial.multi_recv = [0xAAAAu16, 0xBBBB, 0xCCCC, 0xDDDD];
        let snap = capture_state(&mut l);
        l.cores[0].serial.multi_recv = [0u16, 0, 0, 0]; // a live round clobbers
        l.cores[1].serial.multi_recv = [0xFFFFu16, 0xFFFF, 0xFFFF, 0xFFFF];
        restore(&mut l, &snap);
        note(
            "multi_recv restored",
            l.cores[0].serial.multi_recv == [0x1111u16, 0x2222, 0x3333, 0x4444]
                && l.cores[1].serial.multi_recv == [0xAAAAu16, 0xBBBB, 0xCCCC, 0xDDDD],
        );
    }

    // Rollback run: player 0 local; player 1 remote, arriving DELAY frames
    // late, predicted as "repeat last confirmed" until it does. Invariant:
    // `confCkpt` is the state at the confirmed frontier and contains ONLY real
    // inputs; predictions live ahead of it, and a rollback restores confCkpt
    // and replays (never a prediction-tainted checkpoint).
    let mut link = make_link();
    let mut used1 = [0u32; FRAMES]; // p1 input actually applied per frame
    let mut confirmed: isize = -1; // highest frame with REAL p1 applied
    let mut confCkpt = capture_state(&mut link); // state AT `confirmed` (pure real)
    let mut present: isize = -1; // highest frame simulated
    let mut rollbacks = 0;

    let predictP1 = |k: isize, confirmed: isize| -> u32 {
        if k <= confirmed {
            script[k as usize][1] // real
        } else if confirmed >= 0 {
            script[confirmed as usize][1] // predict: repeat last real
        } else {
            0
        }
    };

    macro_rules! stepFrame {
        ($k:expr) => {{
            let k: isize = $k;
            used1[k as usize] = predictP1(k, confirmed);
            apply(&mut link, script[k as usize][0], used1[k as usize]);
            step_frame_link(&mut link);
        }};
    }

    for f in 0..FRAMES as isize {
        stepFrame!(f); // advance presentation with prediction
        present = f;
        let g = f - DELAY; // remote input for frame g is now known
        if g >= 0 && g > confirmed {
            let mut wrong = false;
            for k in (confirmed + 1)..=g {
                if used1[k as usize] != script[k as usize][1] {
                    wrong = true;
                    break;
                }
            }
            if wrong {
                rollbacks += 1;
            }
            // Advance the confirmed frontier: restore the pure confCkpt, replay the
            // now-real frames confirmed+1..g, re-snapshot the (still pure) frontier at
            // g, then replay g+1..present with prediction to restore the presentation.
            restore(&mut link, &confCkpt);
            for k in (confirmed + 1)..=g {
                apply(&mut link, script[k as usize][0], script[k as usize][1]);
                step_frame_link(&mut link);
                used1[k as usize] = script[k as usize][1];
            }
            confirmed = g;
            confCkpt = capture_state(&mut link);
            for k in (g + 1)..=present {
                stepFrame!(k);
            }
        }
    }

    // Drain: every remote input is known; replay the tail from the frontier.
    if confirmed < FRAMES as isize - 1 {
        restore(&mut link, &confCkpt);
        for k in (confirmed + 1)..FRAMES as isize {
            apply(&mut link, script[k as usize][0], script[k as usize][1]);
            step_frame_link(&mut link);
        }
        confirmed = FRAMES as isize - 1;
    }
    let got_sum = state_checksum(&mut link);
    let loopMatches = rollbacks > 0
        && got_sum == want_sum
        && ew32(&truth.cores[0], 0) == ew32(&link.cores[0], 0)
        && ew32(&truth.cores[1], 0) == ew32(&link.cores[1], 0);
    println!(
        "ROLLBACK {} full input-rollback loop ({FRAMES} frames, delay {DELAY}, {rollbacks} rollbacks; prediction+rollback bit-identical to inputs-known-upfront)",
        if loopMatches { "ok  " } else { "FAIL" }
    );
    if foundation && loopMatches {
        println!("ROLLBACK: PASS");
        return 0;
    }
    println!("ROLLBACK: FAIL");
    1
}

/// TwoPlayersFramebufferRunner: two DMGs on one cable, both screens checked
/// at the master's VBlank after each 100,000-tick mark. Frame-granular here
/// (the link steps whole frames), which is the same VBlank for a reference
/// that, like DocBoy's two, is a static picture.
pub fn docboy_run_pair(
    expected: &str,
    rom: &str,
    rom2: &str,
    refs: &mut HashMap<String, Vec<u32>>,
) -> Result<(bool, String), String> {
    let pngs: Vec<&str> = expected.split('|').collect();
    let want1 = docboy_load_ref(pngs[0], refs)?;
    // PORT: Nim's IndexDefect on a single PNG is not caught; here it is the
    // row's exception.
    let want2 = docboy_load_ref(pngs.get(1).copied().ok_or_else(|| "index 1 not in 0 .. 0".to_string())?, refs)?;
    if want1.len() == 0 || want2.len() == 0 {
        return Ok((false, format!("bad reference image {expected}")));
    }
    let mut cores = vec![docboy_new_gb(rom, false)?, docboy_new_gb(rom2, false)?];
    arm_timed_inputs(&mut cores[0], &[]); // clear any previous row's events
    let mut lnk = gbcore::new_gb_link(cores);
    let max_ticks = docboy_fb_max_ticks();
    let mut ticks = 0i64;
    let mut next_check = DocboyCheckInterval;
    let mut last = String::new();
    while ticks <= max_ticks {
        gbcore::step_frame_link(&mut lnk);
        ticks += 70224;
        if ticks >= next_check {
            while ticks >= next_check {
                next_check += DocboyCheckInterval;
            }
            let (d1, f1) = docboy_fb_diff(&lnk.cores[0], &want1)?;
            let (d2, f2) = docboy_fb_diff(&lnk.cores[1], &want2)?;
            if d1 == 0 && d2 == 0 {
                return Ok((true, format!("both png match (tick {ticks})")));
            }
            last = format!("master {d1} px ({f1}), slave {d2} px ({f2})");
        }
    }
    Ok((false, format!("timeout, last check: {last}")))
}
