//! Serialize-while-running soak for both cores.
//!   ./state_soak_test [filter]   (DINGBAT_SOAK_STRICT=1 fails on known issues)
//!
//! Drives each core as the rewind ring does, but every frame: a payload is
//! pushed into a real Rewind ring (interval 1) after each frame, with an
//! occasional rewind (pop, apply) and replay of the undone frames. Checked:
//! a payload the core wrote loads again; apply(p) then state_payload() gives
//! back p; the replayed frames reproduce the live run's payloads byte for
//! byte; a new core loaded with the rewound payload replays the same.
//!
//! Inputs: every ROM committed under tests/roms, and a seeded random program
//! per core (support/state_soak.rs) that writes random values to the APU /
//! timer / DMA / PPU / interrupt registers at random points in the frame, with
//! pokes at the frame boundary itself, where the rebase has just run.
//! Everything is a pure function of the seed: a failure prints the case and
//! seed, and `./state_soak_test <case>` reruns just that case.
//!
//! Build: `DINGBAT_GBA_QUIRKY=false cargo build --profile testrel
//! --target-dir target/quirky-off -p dingbat-tests --bin state_soak_test`
//!
//! An index out of bounds panics and the process aborts (the failure is still
//! loud); integer overflow wraps. Only StateError and the ring's errors are
//! caught and reported.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/state_soak.rs"]
mod state_soak;
use state_soak::*;

use dingbat_core::common::rewind::*;
use dingbat_core::gb;
use dingbat_core::gba;

/// Run `frames` frames with a payload pushed into a Rewind ring after each
/// one, rewinding and replaying now and then; each rewind's payload is also
/// loaded into a core built for it (a state loaded after a restart, or on
/// another device), which must replay as the rewound core does. `make`
/// builds and post-inits a core. Stops at the first failure.
fn soak<T: SoakCore, F: Fn() -> Box<T>>(
    label: &str,
    make: F,
    frames: isize,
    seed: u64,
    poke: Poke<T>,
    replay_known: &str,
) {
    let mut emu = make();
    let mut r = Rng { s: seed ^ 0x5EEDu64 };
    let mut ring = new_rewind(REWIND_CAP_BYTES, 1, REWIND_KEY_EVERY);
    let mut live = vec![0u64; frames as usize];
    let mut recent: Vec<Vec<u8>> = vec![Vec::new(); (RewindMaxDepth + 2) as usize]; // live payloads, for notes
    let mut f: isize = 0;
    let mut next_rewind = RewindMin + r.below(RewindSpan);
    let mut stage = "step_frame";
    let mut rewinds = 0;
    let mut replayed = 0;
    let mut diverged = false;
    let mut twin_diverged = false;
    let mut distinct_seen: Vec<u64> = Vec::new();
    macro_rules! run_frame {
        ($g:expr) => {{
            let g: isize = $g;
            if let Some(poke) = poke {
                poke(&mut emu, seed, g);
            }
            stage = "step_frame";
            emu.step_frame();
            stage = "state_payload";
            let result = emu.state_payload();
            stage = "rewind push";
            ring.push(result.clone(), None);
            let n = recent.len() as isize;
            recent[(g % n) as usize] = result.clone();
            result
        }};
    }
    // Each fallible call reports `{name} in {stage} at frame {f}` and returns.
    macro_rules! attempt {
        ($e:expr, $name:expr) => {
            match $e {
                Ok(v) => v,
                Err(msg) => {
                    fail(&format!("{} seed {}: {} in {} at frame {}: {}", label, seed, $name, stage, f, msg));
                    return;
                }
            }
        };
    }
    let t0 = epoch_time();
    while f < frames {
        let p = run_frame!(f);
        live[f as usize] = fnv1a64(&p);
        if distinct_seen.len() < 64 && !distinct_seen.contains(&live[f as usize]) {
            distinct_seen.push(live[f as usize]);
        }
        f += 1;
        if f < next_rewind || ring.len() <= 2 {
            continue;
        }
        next_rewind = f + RewindMin + r.below(RewindSpan);
        // The desktop's rewind: the first pop is the current state, each
        // further one a frame older.
        let depth = 1 + r.below(RewindMaxDepth.min(ring.len() - 2));
        stage = "rewind pop";
        let mut snap: Vec<u8> = Vec::new();
        for _ in 0..=depth {
            // A corrupt pack errs.
            snap = attempt!(ring.pop(), "CatchableError");
        }
        stage = "apply_state_payload";
        // A StateError here is a failure, caught below.
        attempt!(emu.apply_state_payload(&snap).map_err(|e| e.msg), "StateError");
        stage = "state_payload after apply";
        let again = emu.state_payload();
        if again != snap {
            fail(&format!(
                "{} seed {}: apply then state_payload is not the applied payload (rewound to after frame {}): {}",
                label,
                seed,
                f - 1 - depth,
                diff_note(&snap, &again)
            ));
            return;
        }
        stage = "apply_state_payload (new core)";
        let mut twin = make();
        attempt!(twin.apply_state_payload(&snap).map_err(|e| e.msg), "StateError");
        let mut twin_ok = true;
        for g in f - depth..f {
            let before = recent[(g % recent.len() as isize) as usize].clone();
            let q = run_frame!(g);
            replayed += 1;
            stage = "step_frame (new core)";
            if let Some(poke) = poke {
                poke(&mut twin, seed, g);
            }
            twin.step_frame();
            let tq = twin.state_payload();
            if twin_ok && tq != q {
                twin_ok = false;
                let what = format!(
                    "the payload loaded into a new core diverged from the rewound core at frame {}: {}",
                    g,
                    diff_note(&q, &tq)
                );
                if replay_known.len() == 0 {
                    fail(&format!("{} seed {}: {}", label, seed, what));
                    return;
                }
                if !twin_diverged {
                    twin_diverged = true;
                    known(label, &format!("{} ({})", what, replay_known));
                    if strict() {
                        return;
                    }
                }
            }
            if fnv1a64(&q) != live[g as usize] {
                let what =
                    format!("replay after a rewind of {} diverged at frame {}: {}", depth, g, diff_note(&before, &q));
                if replay_known.len() == 0 {
                    fail(&format!("{} seed {}: {}", label, seed, what));
                    return;
                }
                if !diverged {
                    diverged = true;
                    known(label, &format!("{} ({})", what, replay_known));
                    if strict() {
                        return;
                    }
                }
                live[g as usize] = fnv1a64(&q); // the run goes on from the replayed history
            }
        }
        rewinds += 1;
    }
    if distinct_seen.len() < 8 {
        fail(&format!(
            "{}: only {} distinct states in {} frames; the soak is not exercising anything",
            label,
            distinct_seen.len(),
            frames
        ));
        return;
    }
    println!(
        "  [PASS] {}: {} frames, {} rewinds, {} replayed ({:.1}s)",
        label,
        frames,
        rewinds,
        replayed,
        epoch_time() - t0
    );
}

// ---- cases -----------------------------------------------------------------

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 {
        set_only(&args[1]);
    }

    let tmp = std::env::temp_dir().join(format!("dingbat_state_soak_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let t_start = epoch_time();

    // (a) committed ROMs
    for (i, (path, rel)) in committed_roms().iter().enumerate() {
        // one seed per ROM on every OS
        let label = format!("rom {}", rel);
        if !wanted(&label) {
            continue;
        }
        // A copy per ROM: the cores load and write <rom>.sav beside the file.
        let copy = tmp.join(format!("{}_{}", i, file_name(path)));
        std::fs::copy(path, &copy).unwrap();
        let copy = copy.to_string_lossy().into_owned();
        let seed = fnv1a64(rel.as_bytes());
        if ext_lower(path) == ".gba" {
            soak(&label, gba_maker(&copy), RomFrames, seed, None, known_replay(rel));
        } else {
            soak(&label, gb_maker(&copy), RomFrames, seed, None, known_replay(rel));
        }
    }

    // (b) random programs
    const gb_seeds: [u64; 3] = [0x6B01u64, 0x6B02, 0x6B03];
    for seed in gb_seeds {
        for cgb in [false, true] {
            let label = format!("random gb {} {:#x}", if cgb { "cgb" } else { "dmg" }, seed);
            if !wanted(&label) {
                continue;
            }
            let path = tmp.join(format!("random_{:x}_{}.gb", seed, cgb as isize));
            std::fs::write(&path, gb_program(seed, cgb)).unwrap();
            let path = path.to_string_lossy().into_owned();
            soak(&label, gb_maker(&path), RandomFrames, seed, Some(gb_harness_poke), "");
        }
    }

    for seed in [0xA901u64, 0xA902, 0xA903] {
        let label = format!("random gba {:#x}", seed);
        if !wanted(&label) {
            continue;
        }
        let path = tmp.join(format!("random_{:x}.gba", seed));
        std::fs::write(&path, gba_program(seed)).unwrap();
        let path = path.to_string_lossy().into_owned();
        soak(&label, gba_maker(&path), RandomFrames, seed, Some(gba_harness_poke), "");
    }

    {
        // H-blank bursts longer than a line, each raising its interrupt: guards
        // against the event queue overflowing (schedule_raise_check); see
        // gba_long_hblank_program.
        let label = "gba hblank dma over a line";
        if wanted(label) {
            let path = tmp.join("long_hblank.gba");
            std::fs::write(&path, gba_long_hblank_program(440)).unwrap();
            let path = path.to_string_lossy().into_owned();
            soak(label, gba_maker(&path), RomFrames, 0x1B1Au64, None, "");
        }
    }

    let _ = std::fs::remove_dir_all(&tmp);

    println!("state soak: {:.1}s", epoch_time() - t_start);
    if failures() == 0 {
        println!("ALL STATE SOAK CHECKS PASS");
    } else {
        println!("{} FAILURE(S)", failures());
        std::process::exit(1);
    }
}
