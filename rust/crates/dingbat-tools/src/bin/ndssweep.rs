//! DS compatibility sweep. Runs many ROMs headless here and in a reference
//! core (tools/ndsref) with the same scripted inputs and reports per ROM
//! whether it runs, how it differs and what looks broken. Usage:
//!
//!   ./ndssweep ROM_OR_DIR.. [--out DIR] [--frames 600] [--shots 30,115,240,360,600]
//!       [--press SPEC] [--core NAME | --no-ref] [--ndsref PATH]
//!       [--jobs N] [--timeout SECS] [--bios DIR] [--only NAME,..] [--report]
//!   ./ndssweep --one ROM --out DIR ...   (our side for one ROM)
//!
//! `ms_per_frame` is wall time (std cannot read process CPU time). A job's
//! stdout+stderr go straight into its .err file; a job killed at the
//! timeout still gets `<err>.timeout`.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../../../dingbat-tests/src/support/ndsrun.rs"]
mod ndsrun;

use dingbat_core::nds::nds::{bgr555_to_rgba, load_nds};
use dingbat_core::nds::sched::{FRAME_CYCLES, LINE_CYCLES};
use dingbat_core::nds::*;
use dingbat_tools::cli::*;
use dingbat_util::image;
use dingbat_util::json::{Json, obj};
use dingbat_util::opts::{Arg, Opts};
use ndsrun::{Press, parse_presses};
use std::time::{Duration, Instant};

const DEFAULT_PRESS: &str = "START@120,A@180,A@240,TOUCH:128:96@300+4,START@360,A@420,DOWN@450,A@480,B@540";
const DEFAULT_SHOTS: &str = "30,115,240,360,600";
const HANG_WINDOW: isize = 120;
/// reference frames either side of each shot
const PHASE: isize = 2;
/// AC peak below this: silent
const SILENT: f64 = 2.0 / 32768.0;
/// % of a screen: a crash/hang this far off is ours
const BROKEN_DIFF: f64 = 25.0;

/// `rgb`: 0x00BBGGRR per pixel.
fn write_png(path: &str, w: isize, h: isize, rgb: &[u32]) {
    write_file(path, &image::png_rgb(w as usize, h as usize, rgb));
}

/// 0x00BBGGRR per pixel; empty when missing, unreadable or not in colour.
fn read_png(path: &str) -> Vec<u32> {
    match image::read_png(path) {
        Ok(p) if p.channels == 3 => {
            p.pixels.chunks(3).map(|c| c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16).collect()
        }
        _ => Vec::new(),
    }
}

/// Peak and RMS around the mean (SOUNDBIAS puts a DC level on the output).
fn ac_stats(s: &[f32]) -> (f64, f64) {
    if s.len() == 0 {
        return (0.0, 0.0);
    }
    let mut mean = 0.0f64;
    for &x in s {
        mean += x as f64;
    }
    mean /= s.len() as f64;
    let (mut peak, mut sumsq) = (0.0f64, 0.0f64);
    for &x in s {
        let d = x as f64 - mean;
        peak = peak.max(d.abs());
        sumsq += d * d;
    }
    (peak, (sumsq / s.len() as f64).sqrt())
}

/// (peak, RMS) of a 16-bit WAV as a fraction of full scale, DC removed,
/// and its sample-frame count.
fn wav_stats(path: &str) -> (f64, f64, isize) {
    if !std::path::Path::new(path).is_file() {
        return (-1.0, -1.0, 0);
    }
    let d = read_file(path);
    if d.len() < 44 {
        return (-1.0, -1.0, 0);
    }
    let mut v: Vec<f32> = Vec::new();
    let mut i = 44;
    while i + 1 < d.len() {
        v.push(((d[i] as u16) | ((d[i + 1] as u16) << 8)) as i16 as f32 / 32768.0);
        i += 2;
    }
    let (peak, rms) = ac_stats(&v);
    (peak, rms, v.len() as isize / 2)
}

// ---------------------------------------------------------------------------
// Our side: one ROM

fn frame_rgb(n: &Nds) -> Vec<u32> {
    let mut result = vec![0u32; 256 * 384];
    for i in 0..256 * 192 {
        result[i] = bgr555_to_rgba(n.gpu.top[i]) & 0xFFFFFF;
        result[256 * 192 + i] = bgr555_to_rgba(n.gpu.bottom[i]) & 0xFFFFFF;
    }
    result
}

fn screen_hash(px: &[u16]) -> u64 {
    let mut result = 1469598103934665603u64;
    for &c in px {
        result = (result ^ c as u64).wrapping_mul(1099511628211u64);
    }
    result
}

fn one_colour(px: &[u32], lo: usize, hi: usize) -> bool {
    for i in lo + 1..hi {
        if px[i] != px[lo] {
            return false;
        }
    }
    true
}

fn create_dir(d: &str) {
    if std::fs::create_dir_all(d).is_err() {
        unhandled(&format!("cannot create directory: {}", d), "OSError");
    }
}

fn run_one(rom: &str, outdir: &str, bios: &str, press: &str, frames: isize, shots: &[isize]) {
    create_dir(outdir);
    let presses = parse_presses(press);
    let t0 = Instant::now();
    let mut n = load_nds(rom, bios, NdsBoot::Direct);
    let mut audio: Vec<f32> = Vec::new();
    let mut prev_hash = (0u64, 0u64);
    let mut changed: isize = 0;
    let mut last_change: isize = 0;
    let mut halted9_at: isize = -1; // last frame the ARM9 was seen halted
    let mut pcs: Vec<u32> = Vec::new();
    let (mut blank_top, mut blank_bottom) = (true, true);
    let mut shot_info = Json::Arr(Vec::new());
    let mut halts = 0;
    for f in 0..frames {
        for p in &presses {
            if f == p.first || f == p.last {
                if p.touch {
                    n.set_touch(p.x, p.y, f == p.first);
                } else if p.lid {
                    n.set_lid(f == p.first);
                } else {
                    n.set_button(p.button, f == p.first);
                }
            }
        }
        // sample the ARM9 a few times per frame for the hang check
        n.frame_done = false;
        let limit = n.sched.now + 2 * FRAME_CYCLES as i64;
        let mut k = 0;
        if n.asleep() {
            // asleep or powered off the master clock stands still: a frame
            // of sleep as run_frame spends it
            n.run_frame();
        }
        while !n.frame_done && n.sched.now < limit && !n.asleep() {
            let t = limit.min(n.sched.now + LINE_CYCLES as i64);
            n.run_until(t);
            if n.asleep() {
                break; // powered off or asleep: the clock stands still
            }
            k += 1;
            if (k & 31) == 0 {
                if n.arm9.halted {
                    halted9_at = f;
                    halts += 1;
                } else {
                    pcs.push(n.arm9.next_pc);
                }
            }
        }
        if n.arm9.halted {
            halted9_at = f;
        }
        audio.extend_from_slice(&n.spu.take_samples());
        let h = (screen_hash(&n.gpu.top), screen_hash(&n.gpu.bottom));
        if h != prev_hash {
            if f > 0 {
                changed += 1;
            }
            last_change = f;
            prev_hash = h;
        }
        if frames - f == HANG_WINDOW {
            pcs.truncate(0);
        }
        if shots.contains(&(f + 1)) {
            let px = frame_rgb(&n);
            write_png(&join_path(outdir, &format!("ours_{}.png", f + 1)), 256, 384, &px);
            let bt = one_colour(&px, 0, 256 * 192);
            let bb = one_colour(&px, 256 * 192, 256 * 384);
            blank_top = blank_top && bt;
            blank_bottom = blank_bottom && bb;
            shot_info.push(obj(vec![
                ("frame", Json::from(f + 1)),
                ("blank_top", Json::from(bt)),
                ("blank_bottom", Json::from(bb)),
            ]));
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    let (peak, rms) = ac_stats(&audio);
    let mut hang = false;
    if halted9_at < frames - HANG_WINDOW && pcs.len() > 0 && last_change < frames - HANG_WINDOW {
        hang = pcs.iter().max().unwrap() - pcs.iter().min().unwrap() < 256;
    }
    let power_off = n.powered_off();
    let j = obj(vec![
        ("rom", Json::from(rom)),
        ("frames", Json::from(frames)),
        ("ms_per_frame", Json::from(secs * 1000.0 / frames as f64)),
        ("exc9", Json::from(n.arm9.exc_count)),
        ("exc9_pc", Json::from(&format!("{:08X}", n.arm9.exc_pc as u32))),
        ("exc7", Json::from(n.arm7.exc_count)),
        ("exc7_pc", Json::from(&format!("{:08X}", n.arm7.exc_pc as u32))),
        ("mode9", Json::from(&format!("{:02X}", (n.arm9.cpsr & 0x1F) as u8))),
        ("mode7", Json::from(&format!("{:02X}", (n.arm7.cpsr & 0x1F) as u8))),
        ("pc9", Json::from(&format!("{:08X}", n.arm9.next_pc as u32))),
        ("pc7", Json::from(&format!("{:08X}", n.arm7.next_pc as u32))),
        ("instrs9", Json::from(n.arm9.instr_count as i64)),
        ("instrs7", Json::from(n.arm7.instr_count as i64)),
        ("unmapped", Json::from(n.unmapped_count)),
        ("hang", Json::from(hang)),
        ("power_off", Json::from(power_off)),
        (
            "hang_pc",
            Json::from(&if pcs.len() > 0 {
                format!("{:08X}", (*pcs.last().unwrap() as u64) as u32)
            } else {
                String::new()
            }),
        ),
        ("frames_changed", Json::from(changed)),
        ("last_change", Json::from(last_change)),
        ("blank_top", Json::from(blank_top)),
        ("blank_bottom", Json::from(blank_bottom)),
        ("audio_peak", Json::from(peak)),
        ("audio_rms", Json::from(rms)),
        ("shots", shot_info),
    ]);
    write_file(&join_path(outdir, "ours.json"), j.to_string().as_bytes());
}

// ---------------------------------------------------------------------------
// The sweep

#[derive(Clone)]
struct Job {
    cmd: String,
    args: Vec<String>,
    /// stderr file
    err: String,
    deadline: f64,
}

/// Run the jobs `width` at a time; kill any that outlives `timeout` s.
fn run_pool(jobs: &[Job], width: isize, timeout: f64) {
    let mut running: Vec<(std::process::Child, Job, Instant)> = Vec::new();
    let mut next = 0;
    while next < jobs.len() || running.len() > 0 {
        while (running.len() as isize) < width && next < jobs.len() {
            let jb = jobs[next].clone();
            next += 1;
            // stdout and stderr both straight into the .err file
            let out = match std::fs::File::create(&jb.err) {
                Ok(f) => f,
                Err(_) => unhandled(&format!("cannot open: {}", jb.err), "IOError"),
            };
            let out2 = out.try_clone().unwrap();
            let p = match std::process::Command::new(&jb.cmd)
                .args(&jb.args)
                .stdin(std::process::Stdio::null())
                .stdout(out)
                .stderr(out2)
                .spawn()
            {
                Ok(p) => p,
                Err(e) => unhandled(&format!("{}: {}", jb.cmd, e), "OSError"),
            };
            running.push((p, jb, Instant::now()));
        }
        let mut i = 0;
        let mut any = false;
        while i < running.len() {
            let done = matches!(running[i].0.try_wait(), Ok(Some(_)));
            let late = running[i].2.elapsed().as_millis() as f64 / 1000.0 > timeout;
            if done || late {
                let (mut p, jb, _) = running.remove(i);
                if !done {
                    let _ = p.kill();
                    let _ = p.wait();
                    write_file(
                        &format!("{}.timeout", jb.err),
                        format!("killed after {} s\n", float_str(timeout)).as_bytes(),
                    );
                }
                any = true;
            } else {
                i += 1;
            }
        }
        if !any {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Mismatched pixels per screen, percent.
fn diff_pct(a: &[u32], b: &[u32]) -> (f64, f64) {
    if a.len() != 256 * 384 || b.len() != a.len() {
        return (-1.0, -1.0);
    }
    let (mut t, mut m) = (0isize, 0isize);
    for i in 0..256 * 192 {
        if a[i] != b[i] {
            t += 1;
        }
        if a[256 * 192 + i] != b[256 * 192 + i] {
            m += 1;
        }
    }
    ((t * 100) as f64 / (256 * 192) as f64, (m * 100) as f64 / (256 * 192) as f64)
}

fn fmt1(x: f64) -> String {
    fmt_dec(x, 2)
}

fn j_float(j: &Json, key: &str) -> f64 {
    match jidx(j, key) {
        Json::Float(f) => *f,
        Json::Int(i) => *i as f64,
        _ => 0.0,
    }
}

fn j_bool(j: &Json, key: &str) -> bool {
    matches!(jidx(j, key), Json::Bool(true))
}

fn j_int(j: &Json, key: &str) -> isize {
    jidx(j, key).get_int()
}

/// `node[key]`: KeyError when missing (uncaught).
fn jidx<'a>(n: &'a Json, key: &str) -> &'a Json {
    if !n.has_key(key) {
        unhandled(&format!("key not found: {}", key), "KeyError");
    }
    n.get(key)
}

fn split_name(path: &str) -> String {
    split_file(path).1
}

fn sweep(
    roms: &[String],
    outdir: &str,
    bios: &str,
    press: &str,
    core: &str,
    ndsref: &str,
    frames: isize,
    shots: &[isize],
    width: isize,
    timeout: f64,
    report_only: bool,
) {
    create_dir(outdir);
    let self_ = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let shots_s = shots.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    // the reference also shoots +-PHASE frames around each shot
    let mut ref_shots: Vec<isize> = Vec::new();
    for &f in shots {
        for k in -PHASE..=PHASE {
            if f + k >= 1 && f + k <= frames && !ref_shots.contains(&(f + k)) {
                ref_shots.push(f + k);
            }
        }
    }
    let ref_shots_s = ref_shots.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let mut jobs: Vec<Job> = Vec::new();
    for rom in roms {
        let d = join_path(outdir, &split_name(rom));
        create_dir(&d);
        let mut args: Vec<String> =
            ["--one", rom, "--out", &d, "--frames", &frames.to_string(), "--shots", &shots_s, "--press", press]
                .iter()
                .map(|s| s.to_string())
                .collect();
        if bios.len() > 0 {
            args.extend(["--bios".to_string(), bios.to_string()]);
        }
        jobs.push(Job { cmd: self_.clone(), args, err: join_path(&d, "ours.err"), deadline: 0.0 });
        if core.len() > 0 {
            // a ROM with its ARM9 binary in the cart's secure area is moved
            // for the reference (tools/ndsref/README.md, --relocate)
            let mut r = rom.clone();
            let hdr = read_file(rom);
            if hdr.len() > 0x30 {
                let off = (hdr[0x20] as u32)
                    | ((hdr[0x21] as u32) << 8)
                    | ((hdr[0x22] as u32) << 16)
                    | ((hdr[0x23] as u32) << 24);
                if off >= 0x4000u32 && off < 0x8000u32 {
                    r = join_path(&d, "reloc.nds");
                    let reloc = join_path(&tools_dir(), "ndsref/ndsreloc");
                    // run directly, not through a shell
                    let _ = std::process::Command::new(&reloc).arg(rom).arg(&r).status();
                }
            }
            let mut rargs: Vec<String> = [
                "--core",
                core,
                &r,
                "--frames",
                &frames.to_string(),
                "--shots",
                &ref_shots_s,
                "--press",
                press,
                "--depth5",
                "--no-final",
                "--out",
                &join_path(&d, "ref"),
                "--wav",
                &join_path(&d, "ref.wav"),
            ]
            .iter()
            .map(|s| s.to_string())
            .collect();
            if bios.len() > 0 {
                rargs.extend(["--bios".to_string(), bios.to_string()]);
            }
            jobs.push(Job { cmd: ndsref.to_string(), args: rargs, err: join_path(&d, "ref.err"), deadline: 0.0 });
        }
    }
    if !report_only {
        run_pool(&jobs, width, timeout);
    }

    // --- the table
    let mut tsv =
        "rom\tstatus\tdiff_max\taligned_max\tdiffs\tours\tref\taudio_ours\taudio_ref\tunmapped\texc\tms_frame\tnotes\n"
            .to_string();
    let mut md =
        "| ROM | status | diff % | aligned diff % (offset) | ours | reference | audio RMS ours / ref | ms/frame |\n\
                  |---|---|---|---|---|---|---|---|\n"
            .to_string();
    for rom in roms {
        let name = split_name(rom);
        let d = join_path(outdir, &name);
        let mut notes: Vec<String> = Vec::new();
        let mut ours_flags: Vec<String> = Vec::new();
        let mut ref_flags: Vec<String> = Vec::new();
        let j: Option<Json> = Json::read(&join_path(&d, "ours.json")).ok();
        let mut status = String::new();
        let mut diffs: Vec<String> = Vec::new();
        let mut dmax = 0.0f64;
        let mut amax = 0.0f64; // worst shot after the best phase offset
        let mut offsets: Vec<isize> = Vec::new();
        let mut ref_blank_all = true;
        let mut ref_loaded = false;
        let mut ours_blank_all = true;
        for &f in shots {
            let a = read_png(&join_path(&d, &format!("ours_{}.png", f)));
            let b = read_png(&join_path(&d, &format!("ref_{}.png", f)));
            if b.len() == 256 * 384 {
                ref_loaded = true;
                if !(one_colour(&b, 0, 256 * 192) && one_colour(&b, 256 * 192, 256 * 384)) {
                    ref_blank_all = false;
                }
            }
            if a.len() == 256 * 384 && !(one_colour(&a, 0, 256 * 192) && one_colour(&a, 256 * 192, 256 * 384)) {
                ours_blank_all = false;
            }
            if a.len() == 256 * 384 && b.len() == a.len() {
                // ours | reference, for looking at
                let mut side = vec![0u32; 516 * 384];
                for y in 0..384 {
                    for x in 0..256 {
                        side[y * 516 + x] = a[y * 256 + x];
                        side[y * 516 + 260 + x] = b[y * 256 + x];
                    }
                    for x in 256..260 {
                        side[y * 516 + x] = 0xFF00FF;
                    }
                }
                write_png(&join_path(&d, &format!("side_{}.png", f)), 516, 384, &side);
            }
            let (t, m) = diff_pct(&a, &b);
            if t >= 0.0 {
                diffs.push(format!("{}/{}", fmt1(t), fmt1(m)));
                dmax = dmax.max(t.max(m));
                let mut best = t + m;
                let mut bestk: isize = 0;
                for k in -PHASE..=PHASE {
                    if k == 0 {
                        continue;
                    }
                    let c = read_png(&join_path(&d, &format!("ref_{}.png", f + k)));
                    let (t2, m2) = diff_pct(&a, &c);
                    if t2 >= 0.0 && t2 + m2 < best {
                        best = t2 + m2;
                        bestk = k;
                    }
                }
                if bestk != 0 {
                    let (t2, m2) = diff_pct(&a, &read_png(&join_path(&d, &format!("ref_{}.png", f + bestk))));
                    amax = amax.max(t2.max(m2));
                } else {
                    amax = amax.max(t.max(m));
                }
                offsets.push(bestk);
            } else {
                diffs.push("-".to_string());
            }
        }
        let (rpeak, rrms, _) = wav_stats(&join_path(&d, "ref.wav"));
        let mut arms = -1.0f64;
        let mut unm: isize = 0;
        let mut exc: isize = 0;
        let mut msf = 0.0f64;
        match &j {
            None => {
                ours_flags.push("no-result".to_string());
                if std::path::Path::new(&join_path(&d, "ours.err.timeout")).is_file() {
                    ours_flags.push("timeout".to_string());
                }
            }
            Some(j) => {
                arms = j_float(j, "audio_rms");
                unm = j_int(j, "unmapped");
                exc = j_int(j, "exc9") + j_int(j, "exc7");
                msf = j_float(j, "ms_per_frame");
                if j_int(j, "exc9") > 0 {
                    ours_flags.push(format!("exc9@{}", jidx(j, "exc9_pc").get_str()));
                }
                if j_int(j, "exc7") > 0 {
                    ours_flags.push(format!("exc7@{}", jidx(j, "exc7_pc").get_str()));
                }
                if j_bool(j, "power_off") {
                    ours_flags.push("power-off".to_string());
                } else if j_bool(j, "hang") {
                    ours_flags.push(format!("hang@{}", jidx(j, "hang_pc").get_str()));
                }
                if ours_blank_all {
                    ours_flags.push("blank".to_string());
                } else if j_bool(j, "blank_top") {
                    ours_flags.push("top-blank".to_string());
                } else if j_bool(j, "blank_bottom") {
                    ours_flags.push("bottom-blank".to_string());
                }
                if j_int(j, "frames_changed") == 0 {
                    ours_flags.push("static".to_string());
                }
                if j_float(j, "audio_peak") < SILENT {
                    ours_flags.push("silent".to_string());
                }
                if unm > 0 {
                    ours_flags.push(format!("unmapped:{}", unm));
                }
            }
        }
        if core.len() > 0 {
            if !ref_loaded {
                ref_flags.push("no-result".to_string());
            } else if ref_blank_all {
                ref_flags.push("blank".to_string());
            }
            if rpeak < SILENT {
                ref_flags.push("silent".to_string());
            }
        }
        // a power-off is not a hang; an exception or a hang is "broken" only
        // when the picture is far from the reference's too
        let off = j.as_ref().map(|j| j_bool(j, "power_off")).unwrap_or(false);
        let stuck = exc > 0 || (j.as_ref().map(|j| j_bool(j, "hang")).unwrap_or(false) && !off);
        let ours_broken =
            j.is_none() || (ours_blank_all && !ref_blank_all) || (stuck && (core.len() == 0 || amax >= BROKEN_DIFF));
        let silent_only = j.as_ref().map(|j| j_float(j, "audio_peak") < SILENT).unwrap_or(false) && rpeak > 0.01;
        if core.len() == 0 {
            status = if ours_broken { "broken" } else { "ran" }.to_string();
        } else if off && ref_loaded && dmax == 0.0 && !silent_only {
            status = "ok".to_string();
        } else if !ref_loaded || ref_blank_all {
            status = if ours_broken || ours_blank_all || stuck { "broken-ref-too" } else { "ref-broken" }.to_string();
        } else if ours_broken {
            status = "broken".to_string();
        } else if dmax == 0.0 && !silent_only {
            status = "ok".to_string();
        } else if amax == 0.0 && !silent_only {
            status = "ok-phase".to_string();
        } else {
            status = "differs".to_string();
            if silent_only {
                notes.push("silent in ours".to_string());
            }
        }
        if off {
            notes.push("exits (power-off)".to_string());
        }
        let ours_s = if ours_flags.len() > 0 { ours_flags.join(" ") } else { "-".to_string() };
        let ref_s = if ref_flags.len() > 0 { ref_flags.join(" ") } else { "-".to_string() };
        let mut offs: Vec<isize> = Vec::new();
        for &o in &offsets {
            if !offs.contains(&o) {
                offs.push(o);
            }
        }
        offs.retain(|&x| x != 0);
        let aligned = format!(
            "{}{}",
            fmt1(amax),
            if offs.len() > 0 {
                format!(
                    " ({})",
                    offs.iter()
                        .map(|&it| format!("{}{}", if it > 0 { "+" } else { "" }, it))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            } else {
                String::new()
            }
        );
        tsv.push_str(
            &[
                name.clone(),
                status.clone(),
                fmt1(dmax),
                aligned.clone(),
                diffs.join(" "),
                ours_s.clone(),
                ref_s.clone(),
                fmt_dec(arms, 4),
                fmt_dec(rrms, 4),
                unm.to_string(),
                exc.to_string(),
                fmt_dec(msf, 2),
                notes.join("; "),
            ]
            .join("\t"),
        );
        tsv.push('\n');
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} / {} | {} |\n",
            name,
            status,
            fmt1(dmax),
            aligned,
            ours_s,
            ref_s,
            fmt_dec(arms, 3),
            fmt_dec(rrms, 3),
            fmt_dec(msf, 2)
        ));
    }
    write_file(&join_path(outdir, "results.tsv"), tsv.as_bytes());
    write_file(&join_path(outdir, "table.md"), md.as_bytes());
    print!("{}", md);
}

/// The repository's tools/.
fn tools_dir() -> String {
    format!("{}/../../../tools", env!("CARGO_MANIFEST_DIR"))
}

/// Every file under `dir`, recursively (symlinks neither yielded nor
/// followed).
fn walk_dir_rec(dir: &str, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = join_path(dir, &e.file_name().to_string_lossy());
        match e.file_type() {
            Ok(t) if t.is_file() => out.push(p),
            Ok(t) if t.is_dir() => walk_dir_rec(&p, out),
            _ => {}
        }
    }
}

fn main() {
    dingbat_tools::cli::install_local_zone_offset();
    let mut roms: Vec<String> = Vec::new();
    let mut one = String::new();
    let mut outdir = "ndssweep_out".to_string();
    let mut frames: isize = 600;
    let mut shots_s = DEFAULT_SHOTS.to_string();
    let mut press = DEFAULT_PRESS.to_string();
    let mut core = get_env("NDSSWEEP_CORE"); // the reference core (docs/dev/oracles.md)
    let mut ndsref = String::new();
    let mut bios = String::new();
    let mut width = 1isize.max(std::thread::available_parallelism().map(|n| n.get() as isize).unwrap_or(1) - 1);
    let mut timeout = 300.0f64;
    let mut only: Vec<String> = Vec::new();
    let mut report_only = false;
    let mut no_ref = false;
    // Every option but these takes a value, in the same word or the next.
    let flags = ["no-ref", "report"];
    let mut p = Opts::from_env();
    while let Some(a) = p.next() {
        let (key, val) = match a {
            Arg::Word(w) => {
                roms.push(w);
                continue;
            }
            Arg::Opt(key, val) => (key, val),
        };
        let val = if flags.contains(&key.as_str()) { val } else { p.value(val) };
        match key.as_str() {
            "one" => one = val,
            "out" => outdir = val,
            "frames" => frames = int_arg(&val),
            "shots" => shots_s = val,
            "press" => press = val,
            "core" => core = val,
            "no-ref" => no_ref = true,
            "ndsref" => ndsref = val,
            "bios" => bios = val,
            "jobs" => width = int_arg(&val),
            "timeout" => timeout = float_arg(&val),
            "only" => only = val.split(',').map(|s| s.to_string()).collect(),
            "report" => report_only = true,
            _ => quit_msg(&format!("unknown option --{}", key)),
        }
    }
    let shots: Vec<isize> = shots_s.split(',').map(|it| int_arg(it)).collect();
    if one.len() > 0 {
        run_one(&one, &outdir, &bios, &press, frames, &shots);
        std::process::exit(0);
    }
    let mut files: Vec<String> = Vec::new();
    for r in &roms {
        if std::path::Path::new(r).is_dir() {
            let mut all = Vec::new();
            walk_dir_rec(r, &mut all);
            for f in all {
                if f.to_ascii_lowercase().ends_with(".nds") {
                    files.push(f);
                }
            }
        } else {
            files.push(r.clone());
        }
    }
    if no_ref {
        core = String::new();
    }
    if only.len() > 0 {
        files.retain(|it| only.contains(&split_name(it)));
    }
    files.sort();
    if files.len() == 0 {
        quit_msg("usage: ndssweep ROM_OR_DIR.. [--out DIR] (see the header)");
    }
    if core.len() == 0 && !no_ref && one.len() == 0 {
        quit_msg(
            "pass --core NAME (a tools/ndsref core; docs/dev/oracles.md says which runs current libnds builds) or --no-ref",
        );
    }
    if core.len() > 0 && ndsref.len() == 0 {
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        ndsref = join_path(&split_file(&exe).0, "ndsref");
        if !std::path::Path::new(&ndsref).is_file() {
            ndsref = join_path(&tools_dir(), "ndsref/ndsref");
        }
        if !std::path::Path::new(&ndsref).is_file() {
            quit_msg("ndsref not found: build it (sh tools/ndsref/build.sh) or pass --ndsref");
        }
    }
    sweep(&files, &outdir, &bios, &press, &core, &ndsref, frames, &shots, width, timeout, report_only);
}
