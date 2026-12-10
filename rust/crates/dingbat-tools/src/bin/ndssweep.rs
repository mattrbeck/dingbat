//! Port of tools/ndssweep.nim: DS compatibility sweep. Runs many ROMs
//! headless here and in a reference core (tools/ndsref) with the same
//! scripted inputs and reports per ROM whether it runs, how it differs and
//! what looks broken. Options, files and the table as the Nim header says:
//!
//!   ./ndssweep ROM_OR_DIR.. [--out DIR] [--frames 600] [--shots 30,115,240,360,600]
//!       [--press SPEC] [--core NAME | --no-ref] [--ndsref PATH]
//!       [--jobs N] [--timeout SECS] [--bios DIR] [--only NAME,..] [--report]
//!   ./ndssweep --one ROM --out DIR ...   (our side for one ROM)
//!
//! PORT: zippy -> miniz_oxide: the PNGs hold the same pixels in other
//! deflate bytes. `ms_per_frame` is wall time (Nim: process CPU time, which
//! std cannot read). A job's stdout+stderr go straight into its .err file
//! (Nim pipes them and writes the file when the job ends); a job killed at
//! the timeout still gets `<err>.timeout`.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../../../dingbat-tests/src/support/json_lite.rs"]
mod json_lite;

use dingbat_core::nds::nds::{
    asleep, bgr555_to_rgba, load_nds, powered_off, run_frame, run_until, set_button, set_touch,
};
use dingbat_core::nds::sched::{FRAME_CYCLES, LINE_CYCLES};
use dingbat_core::nds::*;
use dingbat_tools::nimstd::*;
use json_lite::*;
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

// ---------------------------------------------------------------------------
// PNG in/out (8-bit RGB / RGBA, non-interlaced: what ndsref and we write)

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for i in 0u32..=255 {
        let mut c = i;
        for _ in 0..=7 {
            c = if (c & 1) != 0 { 0xEDB88320u32 ^ (c >> 1) } else { c >> 1 };
        }
        table[i as usize] = c;
    }
    let mut result = 0xFFFFFFFFu32;
    for &b in data {
        result = table[((result ^ b as u32) & 0xFF) as usize] ^ (result >> 8);
    }
    !result
}

fn be32(s: &mut Vec<u8>, v: u32) {
    s.push((v >> 24) as u8);
    s.push((v >> 16) as u8);
    s.push((v >> 8) as u8);
    s.push(v as u8);
}

/// `rgb`: 0x00BBGGRR per pixel.
fn write_png(path: &str, w: isize, h: isize, rgb: &[u32]) {
    let mut raw: Vec<u8> = Vec::new();
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let p = rgb[(y * w + x) as usize];
            raw.push(p as u8);
            raw.push((p >> 8) as u8);
            raw.push((p >> 16) as u8);
        }
    }
    let mut png: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    fn chunk(png: &mut Vec<u8>, kind: &str, data: &[u8]) {
        be32(png, data.len() as u32);
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(kind.as_bytes());
        body.extend_from_slice(data);
        png.extend_from_slice(&body);
        be32(png, crc32(&body));
    }
    let mut ihdr: Vec<u8> = Vec::new();
    be32(&mut ihdr, w as u32);
    be32(&mut ihdr, h as u32);
    ihdr.extend_from_slice(&[8u8, 2, 0, 0, 0]);
    chunk(&mut png, "IHDR", &ihdr);
    chunk(&mut png, "IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(&mut png, "IEND", &[]);
    write_file(path, &png);
}

/// 0x00BBGGRR per pixel; empty on any error.
fn read_png(path: &str, w: &mut isize, h: &mut isize) -> Vec<u32> {
    let mut result: Vec<u32> = Vec::new();
    if !std::path::Path::new(path).is_file() {
        return result;
    }
    let d = read_file(path);
    if d.len() < 8 {
        return result;
    }
    let mut pos: usize = 8;
    let mut idat: Vec<u8> = Vec::new();
    let mut ctype = 0;
    let u32_ = |d: &[u8], i: usize| -> isize {
        ((d[i] as isize) << 24) | ((d[i + 1] as isize) << 16) | ((d[i + 2] as isize) << 8) | d[i + 3] as isize
    };
    while pos + 8 <= d.len() {
        let ln = u32_(&d, pos) as usize;
        let kind = &d[pos + 4..pos + 8];
        let body = pos + 8;
        if kind == b"IHDR" {
            *w = u32_(&d, body);
            *h = u32_(&d, body + 4);
            if d[body + 8] != 8 || d[body + 12] != 0 {
                return result;
            }
            ctype = d[body + 9] as isize;
        } else if kind == b"IDAT" {
            idat.extend_from_slice(&d[body..body + ln]);
        } else if kind == b"IEND" {
            break;
        }
        pos = body + ln + 4;
    }
    let bpp: usize = match ctype {
        2 => 3,
        6 => 4,
        _ => return result,
    };
    // PORT: zippy's uncompress raises on a bad stream (uncaught in Nim)
    let raw = match miniz_oxide::inflate::decompress_to_vec_zlib(&idat) {
        Ok(r) => r,
        Err(_) => unhandled("invalid zlib stream", "ZippyError"),
    };
    let (w_, h_) = (*w as usize, *h as usize);
    let stride = w_ * bpp;
    let mut prev = vec![0u8; stride];
    let mut cur = vec![0u8; stride];
    result = vec![0u32; w_ * h_];
    let mut p: usize = 0;
    for y in 0..h_ {
        let f = raw[p];
        p += 1;
        for i in 0..stride {
            let x = raw[p + i];
            let a = if i >= bpp { cur[i - bpp] as isize } else { 0 };
            let b = prev[i] as isize;
            let c = if i >= bpp { prev[i - bpp] as isize } else { 0 };
            cur[i] = match f {
                0 => x,
                1 => ((x as isize + a) & 0xFF) as u8,
                2 => ((x as isize + b) & 0xFF) as u8,
                3 => ((x as isize + (a + b) / 2) & 0xFF) as u8,
                _ => {
                    let pp = a + b - c;
                    let pa = (pp - a).abs();
                    let pb = (pp - b).abs();
                    let pc = (pp - c).abs();
                    let pr = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    };
                    ((x as isize + pr) & 0xFF) as u8
                }
            };
        }
        p += stride;
        for x in 0..w_ {
            result[y * w_ + x] =
                (cur[x * bpp] as u32) | ((cur[x * bpp + 1] as u32) << 8) | ((cur[x * bpp + 2] as u32) << 16);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    result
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

#[derive(Clone, Copy, Default)]
struct Press {
    button: Option<NdsButton>,
    touch: bool,
    x: isize,
    y: isize,
    first: isize,
    last: isize,
}

fn at<'a>(v: &'a [&'a str], i: usize) -> &'a str {
    if i >= v.len() {
        unhandled(&format!("index {} not in 0 .. {}", i, v.len() as isize - 1), "IndexDefect");
    }
    v[i]
}

/// ndsrun's syntax: KEY@F[+D|-L], TOUCH:x:y@F..
fn parse_presses(spec: &str) -> Vec<Press> {
    let mut result = Vec::new();
    for item in spec.split(',') {
        if item.len() == 0 {
            continue;
        }
        let at_: Vec<&str> = item.split('@').collect();
        let mut p = Press::default();
        let when = at(&at_, 1);
        if when.contains('+') {
            let fd: Vec<&str> = when.split('+').collect();
            p.first = parse_int(fd[0]);
            p.last = p.first + parse_int(at(&fd, 1));
        } else {
            let fl: Vec<&str> = when.split('-').collect();
            p.first = parse_int(fl[0]);
            p.last = if fl.len() > 1 { parse_int(fl[1]) } else { p.first + 2 };
        }
        let what = at_[0].to_ascii_uppercase();
        if what.starts_with("TOUCH:") {
            let xy: Vec<&str> = what.split(':').collect();
            p.touch = true;
            p.x = parse_int(at(&xy, 1));
            p.y = parse_int(at(&xy, 2));
        } else {
            p.button = Some(match what.as_str() {
                "A" => nbA,
                "B" => nbB,
                "SELECT" => nbSelect,
                "START" => nbStart,
                "RIGHT" => nbRight,
                "LEFT" => nbLeft,
                "UP" => nbUp,
                "DOWN" => nbDown,
                "R" => nbR,
                "L" => nbL,
                "X" => nbX,
                "Y" => nbY,
                _ => quit_msg(&format!("unknown button {}", what)),
            });
        }
        result.push(p);
    }
    result
}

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
    let mut n = load_nds(rom, bios, nbDirect);
    let mut audio: Vec<f32> = Vec::new();
    let mut prev_hash = (0u64, 0u64);
    let mut changed: isize = 0;
    let mut last_change: isize = 0;
    let mut halted9_at: isize = -1; // last frame the ARM9 was seen halted
    let mut pcs: Vec<u32> = Vec::new();
    let (mut blank_top, mut blank_bottom) = (true, true);
    let mut shot_info = JsonNode::Arr(Vec::new());
    let mut halts = 0;
    for f in 0..frames {
        for p in &presses {
            if f == p.first || f == p.last {
                if p.touch {
                    set_touch(&mut n, p.x, p.y, f == p.first);
                } else {
                    set_button(&mut n, p.button.unwrap(), f == p.first);
                }
            }
        }
        // sample the ARM9 a few times per frame for the hang check
        n.frame_done = false;
        let limit = n.sched.now + 2 * FRAME_CYCLES as i64;
        let mut k = 0;
        if asleep(&mut n) {
            // asleep or powered off the master clock stands still: a frame
            // of sleep as run_frame spends it
            run_frame(&mut n);
        }
        while !n.frame_done && n.sched.now < limit && !asleep(&mut n) {
            let t = limit.min(n.sched.now + LINE_CYCLES as i64);
            run_until(&mut n, t);
            if asleep(&mut n) {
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
        audio.extend_from_slice(&spu::take_samples(&mut n.spu));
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
            shot_info.add(jobj(vec![("frame", jint(f + 1)), ("blank_top", jbool(bt)), ("blank_bottom", jbool(bb))]));
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    let (peak, rms) = ac_stats(&audio);
    let mut hang = false;
    if halted9_at < frames - HANG_WINDOW && pcs.len() > 0 && last_change < frames - HANG_WINDOW {
        hang = pcs.iter().max().unwrap() - pcs.iter().min().unwrap() < 256;
    }
    let power_off = powered_off(&mut n);
    let j = jobj(vec![
        ("rom", jstr(rom)),
        ("frames", jint(frames)),
        ("ms_per_frame", jfloat(secs * 1000.0 / frames as f64)),
        ("exc9", jint(n.arm9.exc_count)),
        ("exc9_pc", jstr(&to_hex(n.arm9.exc_pc as u64, 8))),
        ("exc7", jint(n.arm7.exc_count)),
        ("exc7_pc", jstr(&to_hex(n.arm7.exc_pc as u64, 8))),
        ("mode9", jstr(&to_hex((n.arm9.cpsr & 0x1F) as u64, 2))),
        ("mode7", jstr(&to_hex((n.arm7.cpsr & 0x1F) as u64, 2))),
        ("pc9", jstr(&to_hex(n.arm9.next_pc as u64, 8))),
        ("pc7", jstr(&to_hex(n.arm7.next_pc as u64, 8))),
        ("instrs9", jint(n.arm9.instr_count as i64)),
        ("instrs7", jint(n.arm7.instr_count as i64)),
        ("unmapped", jint(n.unmapped_count)),
        ("hang", jbool(hang)),
        ("power_off", jbool(power_off)),
        ("hang_pc", jstr(&if pcs.len() > 0 { to_hex(*pcs.last().unwrap() as u64, 8) } else { String::new() })),
        ("frames_changed", jint(changed)),
        ("last_change", jint(last_change)),
        ("blank_top", jbool(blank_top)),
        ("blank_bottom", jbool(blank_bottom)),
        ("audio_peak", jfloat(peak)),
        ("audio_rms", jfloat(rms)),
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
            // PORT: poStdErrToStdOut into a pipe read at the end -> both
            // straight into the .err file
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
                        format!("killed after {} s\n", nim_float_str(timeout)).as_bytes(),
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

fn j_float(j: &JsonNode, key: &str) -> f64 {
    match jidx(j, key) {
        JsonNode::Float(f) => *f,
        JsonNode::Int(i) => *i as f64,
        _ => 0.0,
    }
}

fn j_bool(j: &JsonNode, key: &str) -> bool {
    matches!(jidx(j, key), JsonNode::Bool(true))
}

fn j_int(j: &JsonNode, key: &str) -> isize {
    jidx(j, key).get_int()
}

/// `node[key]`: KeyError when missing (uncaught).
fn jidx<'a>(n: &'a JsonNode, key: &str) -> &'a JsonNode {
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
                    // PORT: execCmd through a shell -> the command run directly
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
        let j: Option<JsonNode> = parse_file(&join_path(&d, "ours.json")).ok();
        let mut status = String::new();
        let mut diffs: Vec<String> = Vec::new();
        let mut dmax = 0.0f64;
        let mut amax = 0.0f64; // worst shot after the best phase offset
        let mut offsets: Vec<isize> = Vec::new();
        let mut ref_blank_all = true;
        let mut ref_loaded = false;
        let mut ours_blank_all = true;
        for &f in shots {
            let (mut w, mut h, mut w2, mut h2) = (0isize, 0isize, 0isize, 0isize);
            let a = read_png(&join_path(&d, &format!("ours_{}.png", f)), &mut w, &mut h);
            let b = read_png(&join_path(&d, &format!("ref_{}.png", f)), &mut w2, &mut h2);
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
                    let (mut w3, mut h3) = (0isize, 0isize);
                    let c = read_png(&join_path(&d, &format!("ref_{}.png", f + k)), &mut w3, &mut h3);
                    let (t2, m2) = diff_pct(&a, &c);
                    if t2 >= 0.0 && t2 + m2 < best {
                        best = t2 + m2;
                        bestk = k;
                    }
                }
                if bestk != 0 {
                    let (mut w3, mut h3) = (0isize, 0isize);
                    let (t2, m2) =
                        diff_pct(&a, &read_png(&join_path(&d, &format!("ref_{}.png", f + bestk)), &mut w3, &mut h3));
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

/// Nim's `currentSourcePath().parentDir`: the repository's tools/.
fn tools_dir() -> String {
    format!("{}/../../../tools", env!("CARGO_MANIFEST_DIR"))
}

/// os `walkDirRec` (files only; symlinks neither yielded nor followed).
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
    dingbat_tools::nimstd::install_local_zone_offset();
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
    // std/parseopt with longNoVal = ["no-ref", "report"]: `--key=val`,
    // `--key:val`, or `--key val` for every other long option.
    let long_no_val = ["no-ref", "report"];
    let params = command_line_params();
    let mut idx = 0;
    while idx < params.len() {
        let cmd = &params[idx];
        if cmd.starts_with('-') && cmd.len() > 1 {
            let long = cmd.starts_with("--");
            let body = if long { &cmd[2..] } else { &cmd[1..] };
            let (key, mut val, has_sep) = match body.find([':', '=']) {
                Some(k) => (body[..k].to_string(), body[k + 1..].to_string(), true),
                None => (body.to_string(), String::new(), false),
            };
            idx += 1;
            if long && !has_sep && !long_no_val.contains(&key.as_str()) && idx < params.len() {
                val = params[idx].clone();
                idx += 1;
            }
            match key.as_str() {
                "one" => one = val,
                "out" => outdir = val,
                "frames" => frames = parse_int(&val),
                "shots" => shots_s = val,
                "press" => press = val,
                "core" => core = val,
                "no-ref" => no_ref = true,
                "ndsref" => ndsref = val,
                "bios" => bios = val,
                "jobs" => width = parse_int(&val),
                "timeout" => timeout = parse_float(&val),
                "only" => only = val.split(',').map(|s| s.to_string()).collect(),
                "report" => report_only = true,
                _ => quit_msg(&format!("unknown option --{}", key)),
            }
        } else {
            roms.push(cmd.clone());
            idx += 1;
        }
    }
    let shots: Vec<isize> = shots_s.split(',').map(|it| parse_int(it)).collect();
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
