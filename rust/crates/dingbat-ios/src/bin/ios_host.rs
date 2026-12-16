//! The iOS API on the Mac: drives `api.rs` as the app's C calls do (load,
//! frames with rewind on, the audio ring drained as the render thread
//! does, hold-to-rewind, the scrubber, a save-state round trip, going back
//! from a fault) and digests everything that comes out, to show the
//! threads change nothing and to time the emulation thread.
//!
//!   ios_host compare <rom> [frames]   the same run with the rewind worker
//!                                     off and on, and with the 3D drawn on
//!                                     1 and 2..4 threads (DS: 1x and HD);
//!                                     exits 1 when any digest differs
//!   ios_host play <rom>... [-f N]     the app's default settings, for
//!                                     recording a profile (ios-pgo.sh)
//!   ios_host time <rom> [frames]      per-frame cost of the emulation
//!                                     thread, worker off vs on
//!   ios_host raster <rom> [frames]    a DS game's frames with the CPU's 3D
//!                                     at 1x, 2x, 3x, 4x on 1 to 4 threads
//!
//! Built from the same crate and features as the app's library, so a
//! profile recorded here fits the iOS build. Works on a copy of the ROM in
//! a temporary directory (a run writes its battery file there).
#![forbid(unsafe_code)]

use dingbat_ios::api::*;
use dingbat_ios::audio;
use dingbat_core::common::clip::CLIP_SNAP_INTERVAL;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn fnv(h: u64, bytes: &[u8]) -> u64 {
    let mut h = h;
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    h
}

const FNV0: u64 = 14695981039346656037;

fn hash16(v: &[u16]) -> u64 {
    let mut h = FNV0;
    for &x in v {
        h = fnv(h, &x.to_le_bytes());
    }
    h
}

#[derive(Clone, Copy, Debug)]
struct Cfg {
    worker: bool,
    raster: i32, // 0: the policy
    hd: i32,
    gpu: bool, // the app's default for a DS game: the scene exported, the CPU's 3D skipped
}

#[derive(Default)]
struct Out {
    digests: Vec<(String, u64)>,
    frame_ms: Vec<f64>,   // dingbat_run_frame, every frame
    capture_ms: Vec<f64>, // the frames that took a rewind snapshot
    anchor_ms: Vec<f64>,  // the frames that took a clip anchor (GB/GBA, once a second)
}

impl Out {
    fn note(&mut self, what: &str, h: u64) {
        self.digests.push((what.to_string(), h));
    }
}

/// A buttons pattern that moves most games along: menus confirmed, walking.
fn buttons(frame: usize) -> u16 {
    let phase = (frame / 45) % 8;
    let mut m: u16 = match phase {
        0 => 1 << 7,            // START
        1 | 5 => 1 << 4,        // A
        2 => 1 << 3,            // RIGHT
        3 => (1 << 1) | 1 << 4, // DOWN + A
        4 => 1 << 2,            // LEFT
        6 => 1 << 0,            // UP
        _ => 1 << 5,            // B
    };
    if frame % 45 > 30 {
        m = 0; // released, so the next press is a new one
    }
    m
}

fn set_buttons(st: &mut State, m: u16) {
    for i in 0..10 {
        dingbat_set_input(st, i, ((m >> i) & 1) as i32);
    }
}

fn drain_audio(scratch: &mut [f32]) {
    while audio::dingbat_audio_read(scratch, 2048) > 0 {}
}

fn picture(st: &mut State) -> u64 {
    let mut h = hash16(&game_fb_vec(st));
    if !st.nds_hd_composite.is_empty() && dingbat_nds_hd_scale(st) > 1 {
        h = fnv(h, &hash16(&st.nds_hd_composite).to_le_bytes());
    }
    h
}

fn state_hash(st: &mut State) -> u64 {
    let n = dingbat_state_size(st);
    if n <= 0 { 0 } else { fnv(FNV0, &st.state_image[..n as usize]) }
}

fn ring_digest(st: &mut State) -> u64 {
    let Some(rw) = st.rewind_history.as_deref() else { return 0 };
    let mut h = fnv(FNV0, &(rw.len() as u64).to_le_bytes());
    h = fnv(h, &(rw.mem_used() as u64).to_le_bytes());
    h = fnv(h, &(rw.oldest_id() as u64).to_le_bytes());
    h = fnv(h, &(rw.newest_id() as u64).to_le_bytes());
    for s in rw.snapshots_newest_first() {
        h = fnv(h, &s.unwrap_or_default());
    }
    for i in 0..rw.thumb_count() {
        let t = rw.thumb_at(i);
        h = fnv(h, &(rw.thumb_id(i) as u64).to_le_bytes());
        h = fnv(h, &t.pixels);
    }
    h
}

fn stage(rom: &Path, tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ios_host_{}_{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let to = dir.join(rom.file_name().unwrap());
    std::fs::copy(rom, &to).expect("copy the ROM");
    let sav = rom.with_extension("sav");
    if sav.is_file() {
        std::fs::copy(&sav, to.with_extension("sav")).expect("copy the save");
    }
    to
}

fn boot(st: &mut State, rom: &Path, cfg: Cfg, tag: &str) -> PathBuf {
    st.perf_cores = dingbat_ios::host_perf_cores();
    dingbat_init(st);
    dingbat_unload(st, 0);
    st.rewind_worker = cfg.worker;
    dingbat_set_rewind(st, 1, 0);
    dingbat_nds_set_gpu(st, cfg.gpu as i32);
    dingbat_nds_set_gpu_skip(st, cfg.gpu as i32);
    dingbat_nds_set_gpu_handback(st, (cfg.gpu && cfg.hd <= 1) as i32);
    dingbat_nds_set_hd(st, cfg.hd);
    dingbat_nds_set_raster_threads(st, cfg.raster);
    let path = stage(rom, tag);
    let r = dingbat_load_rom(st, &path.to_string_lossy(), None);
    assert!(r == 0, "{}: load_rom gave {}", rom.display(), r);
    path
}

/// Frames as the app runs them: buttons, the frame (timed), the sound
/// drained, the picture hashed.
fn play(st: &mut State, out: &mut Out, from: usize, frames: usize, scratch: &mut [f32], hash: bool) -> u64 {
    let mut h = FNV0;
    for f in from..from + frames {
        set_buttons(st, buttons(f));
        let before = st.rewind_history.as_deref().map_or(-1, |r| r.newest_id());
        let anchor = dingbat_is_nds(st) == 0 && st.clip.frame_index % CLIP_SNAP_INTERVAL == 0;
        let t = Instant::now();
        dingbat_run_frame(st);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let after = st.rewind_history.as_deref().map_or(-1, |r| r.newest_id());
        out.frame_ms.push(ms);
        if after != before {
            out.capture_ms.push(ms);
        }
        if anchor {
            out.anchor_ms.push(ms);
        }
        drain_audio(scratch);
        if hash {
            h = fnv(h, &picture(st).to_le_bytes());
        }
    }
    h
}

fn run(rom: &Path, cfg: Cfg, frames: usize, tag: &str) -> Out {
    let mut out = Out::default();
    let mut scratch = vec![0f32; 2 * 2048];
    with_state(|st| {
        let path = boot(st, rom, cfg, tag);
        let ds = dingbat_is_nds(st) != 0;
        let h = play(st, &mut out, 0, frames, &mut scratch, true);
        out.note("frames", h);
        let h = ring_digest(st);
        out.note("ring", h);

        // A save state, frames on, the state back, the same frames again.
        let n = dingbat_state_size(st);
        let image = st.state_image[..n.max(0) as usize].to_vec();
        out.note("state", fnv(FNV0, &image));
        let mut sink = Out::default();
        set_buttons(st, 0);
        let a = play(st, &mut sink, frames, 30, &mut scratch, true);
        let a1 = (hash16(&game_fb_vec(st)), state_hash(st));
        dingbat_load_state(st, Some(&image), 1);
        let b = play(st, &mut sink, frames, 30, &mut scratch, true);
        let b1 = (hash16(&game_fb_vec(st)), state_hash(st));
        out.note("state round trip", a ^ b.rotate_left(1));
        out.note("state round trip equal", (a == b) as u64);
        // the machine and its 1x picture alone (the HD picture is display only)
        out.note("state round trip machine equal", (a1 == b1) as u64);

        // Hold-to-rewind: a snapshot a step.
        let mut h = FNV0;
        for _ in 0..30 {
            let ok = dingbat_rewind_pop(st);
            h = fnv(h, &[ok as u8]);
            h = fnv(h, &picture(st).to_le_bytes());
            h = fnv(h, &state_hash(st).to_le_bytes());
        }
        out.note("hold-to-rewind", h);
        let h = play(st, &mut sink, frames + 30, 40, &mut scratch, true);
        out.note("after the hold", h);
        let h = ring_digest(st);
        out.note("ring after the hold", h);

        // The scrubber: its strip, then a commit halfway back.
        let k = dingbat_rewind_scrub_generate(st, 48);
        let mut h = fnv(FNV0, &(k as u64).to_le_bytes());
        h = fnv(h, &st.scrub.thumbs);
        for i in 0..k {
            h = fnv(h, &dingbat_rewind_scrub_seconds_ago(st, i).to_le_bytes());
        }
        let size = dingbat_rewind_scrub_state_size(st, k / 2);
        h = fnv(h, &st.state_image[..size.max(0) as usize]);
        out.note("scrub strip", h);
        let ok = dingbat_rewind_commit(st, k / 2);
        let h = fnv(fnv(FNV0, &[ok as u8]), &picture(st).to_le_bytes());
        out.note("scrub commit", fnv(h, &state_hash(st).to_le_bytes()));
        let h = play(st, &mut sink, frames + 70, 40, &mut scratch, true);
        out.note("after the commit", h);
        let h = ring_digest(st);
        out.note("ring after the commit", h);

        // A fault, then going back from it (GB/GBA: the clip ring and the
        // rewind ring's frame record).
        if !ds {
            dingbat_debug_fault_after(st, 25);
            let h = play(st, &mut sink, frames + 110, 30, &mut scratch, true);
            out.note("into the fault", h ^ dingbat_fault(st) as u64);
            let back = dingbat_fault_go_back(st, 2);
            let h = fnv(fnv(FNV0, &back.to_le_bytes()), &picture(st).to_le_bytes());
            out.note("fault go back", fnv(h, &state_hash(st).to_le_bytes()));
            let h = ring_digest(st);
            out.note("ring after going back", h);
            let h = play(st, &mut sink, frames + 140, 30, &mut scratch, true);
            out.note("after going back", h);
        }
        dingbat_unload(st, 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    });
    out
}

fn stats(v: &[f64]) -> String {
    if v.is_empty() {
        return "-".to_string();
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = s.iter().sum::<f64>() / s.len() as f64;
    let q = |p: f64| s[((s.len() - 1) as f64 * p) as usize];
    format!("mean {:.3} p50 {:.3} p99 {:.3} max {:.3} ms (n {})", mean, q(0.5), q(0.99), s[s.len() - 1], s.len())
}

fn compare(rom: &Path, frames: usize) -> bool {
    let ds = rom.extension().is_some_and(|e| e.eq_ignore_ascii_case("nds"));
    let base = Cfg { worker: false, raster: 1, hd: 1, gpu: false };
    let mut cfgs = vec![Cfg { worker: true, ..base }];
    let mut bases = vec![base];
    if ds {
        // The CPU's 3D every frame: where its threads matter.
        for hd in [1, 2, 4] {
            let b = Cfg { hd, ..base };
            for t in [2, 4] {
                bases.push(b);
                cfgs.push(Cfg { raster: t, worker: true, ..b });
            }
        }
        // The app's own default: the scene to the GPU, the CPU's 3D skipped.
        let g = Cfg { gpu: true, ..base };
        bases.push(g);
        cfgs.push(Cfg { worker: true, raster: 0, ..g });
    }
    let mut ok = true;
    let mut cache: Vec<(String, Out)> = Vec::new();
    for (i, (b, c)) in bases.iter().zip(cfgs.iter()).enumerate() {
        let key = format!("{:?}", b);
        if !cache.iter().any(|(k, _)| *k == key) {
            let o = run(rom, *b, frames, &format!("b{}", i));
            cache.push((key.clone(), o));
        }
        let oc = run(rom, *c, frames, &format!("c{}", i));
        let ob = &cache.iter().find(|(k, _)| *k == key).unwrap().1;
        let same = ob.digests == oc.digests;
        let bad: Vec<&str> =
            ob.digests.iter().zip(oc.digests.iter()).filter(|(x, y)| x != y).map(|(x, _)| x.0.as_str()).collect();
        let rt = oc.digests.iter().find(|d| d.0 == "state round trip equal").map_or(0, |d| d.1);
        let rtm = oc.digests.iter().find(|d| d.0 == "state round trip machine equal").map_or(0, |d| d.1);
        println!(
            "{} {:?} vs {:?}: {} ({} digests{}){}",
            rom.file_name().unwrap().to_string_lossy(),
            b,
            c,
            if same { "identical" } else { "DIFFERENT" },
            oc.digests.len(),
            if bad.is_empty() { String::new() } else { format!("; differ: {}", bad.join(", ")) },
            if rt == 1 {
                ""
            } else if rtm == 1 {
                " [after a state load the HD picture differs; the machine and 1x picture do not]"
            } else {
                " [state round trip not deterministic]"
            }
        );
        println!("    first:  frame {}", stats(&ob.frame_ms));
        println!("            rewind capture {}", stats(&ob.capture_ms));
        println!("    second: frame {}", stats(&oc.frame_ms));
        println!("            rewind capture {}", stats(&oc.capture_ms));
        // (a picture after a state load that differs from the one before it
        // is noted, not counted: it comes out the same with or without threads)
        ok &= same;
    }
    ok
}

/// Best of five, in ms.
fn best(mut f: impl FnMut()) -> f64 {
    let mut b = f64::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        f();
        b = b.min(t.elapsed().as_secs_f64() * 1e3);
    }
    b
}

fn time(rom: &Path, frames: usize) {
    for worker in [false, true] {
        let mut out = Out::default();
        let mut scratch = vec![0f32; 2 * 2048];
        let cfg = Cfg { worker, raster: 0, hd: 1, gpu: true };
        let mut other = String::new();
        with_state(|st| {
            let path = boot(st, rom, cfg, "time");
            play(st, &mut out, 0, frames, &mut scratch, false);
            if worker {
                // What else holds the emulation (main) thread up, and how long.
                let state = best(|| {
                    dingbat_state_size(st);
                });
                let save = best(|| dingbat_flush_save(st));
                let rgba = best(|| {
                    dingbat_framebuffer_rgba(st);
                });
                other = format!(
                    "    save state (serialise + pack, {} KB) {:.3} ms; battery write {:.3} ms; RGBA picture {:.3} ms",
                    st.state_image.len() / 1024,
                    state,
                    save,
                    rgba
                );
            }
            dingbat_unload(st, 0);
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        });
        println!(
            "{} worker {}: frame {}\n    rewind capture {}\n    clip anchor {}",
            rom.file_name().unwrap().to_string_lossy(),
            if worker { "on " } else { "off" },
            stats(&out.frame_ms),
            stats(&out.capture_ms),
            stats(&out.anchor_ms)
        );
        if !other.is_empty() {
            println!("{}", other);
        }
    }
}

fn raster(rom: &Path, frames: usize) {
    for hd in 1..=4 {
        let mut line = format!("{} hd {}:", rom.file_name().unwrap().to_string_lossy(), hd);
        for threads in 1..=4 {
            // Best of three: the fastest run is the one least disturbed.
            let mut best = f64::MAX;
            for _ in 0..3 {
                let mut out = Out::default();
                let mut scratch = vec![0f32; 2 * 2048];
                let cfg = Cfg { worker: true, raster: threads, hd, gpu: false };
                with_state(|st| {
                    let path = boot(st, rom, cfg, "raster");
                    assert_eq!(st.cores.nds().unwrap().gpu3d.raster.threads as i32, threads, "the threads asked for");
                    play(st, &mut out, 0, frames, &mut scratch, false);
                    dingbat_unload(st, 0);
                    let _ = std::fs::remove_dir_all(path.parent().unwrap());
                });
                best = best.min(out.frame_ms.iter().sum::<f64>() / frames as f64);
            }
            line += &format!("  {}t {:.2} ms", threads, best);
        }
        println!("{}", line);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let usage = || {
        eprintln!("usage: ios_host compare <rom> [frames] | play <rom>... [-f N] | time <rom> [frames]");
        std::process::exit(2)
    };
    if args.len() < 3 {
        usage();
    }
    let num = |i: usize, d: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    // The carts' clocks read the host's: pinned, so two runs are the same run.
    dingbat_core::common::host::set_unix_now_override(Some(1_700_000_000));
    match args[1].as_str() {
        "compare" => {
            if !compare(Path::new(&args[2]), num(3, 600)) {
                std::process::exit(1);
            }
        }
        "time" => time(Path::new(&args[2]), num(3, 1200)),
        "raster" => raster(Path::new(&args[2]), num(3, 300)),
        "play" => {
            let mut frames = 0usize;
            let mut roms = Vec::new();
            let mut i = 2;
            while i < args.len() {
                if args[i] == "-f" {
                    frames = num(i + 1, 0);
                    i += 2;
                } else {
                    roms.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            for rom in roms {
                let ds = rom.extension().is_some_and(|e| e.eq_ignore_ascii_case("nds"));
                let n = if frames > 0 {
                    frames
                } else if ds {
                    900
                } else {
                    2400
                };
                let cfg = Cfg { worker: true, raster: 0, hd: 1, gpu: true };
                let t = Instant::now();
                let o = run(&rom, cfg, n, "play");
                println!(
                    "{}: {} frames in {:.1} s, frame {}",
                    rom.file_name().unwrap().to_string_lossy(),
                    n,
                    t.elapsed().as_secs_f64(),
                    stats(&o.frame_ms)
                );
            }
        }
        _ => usage(),
    }
}
