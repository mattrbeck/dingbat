//! MP2K HLE archive-sweep probe: boot one ROM headless for N frames with the
//! shadow HLE armed and emit one JSON line describing how the detection and
//! shadow mixer behaved (driven in bulk by tools/mp2k_sweep.py over a ROM
//! archive).
//!
//! Build: cargo build --profile testrel --target-dir target/probes
//!          -p dingbat-tests --bin mp2k_sweep --features mp2kwav
//! Usage: mp2k_sweep <rom> [frames=900]
//! Env:   DINGBAT_NOHLE=1          boot with the HLE disarmed (isolation runs)
//!        DINGBAT_SWEEP_TIMEOUT=s  wall-clock budget before bailing (default 120)
//!        DINGBAT_SWEEP_DRIVE=1    mash A/START (menu-gated titles: health
//!                                 screens, title menus, e.g. Mother 3's
//!                                 press-any-button intro gate)
//!        DINGBAT_SWEEP_WAV=prefix write <prefix>.hle.wav / <prefix>.real.wav
//!                                 (32768 Hz s16 stereo, same span) for
//!                                 waveform-level A/B of the HLE render vs
//!                                 the game's own FIFO stream
//!        DINGBAT_PASSDUMP=file    one line per rendered pass: where the HLE
//!                                 placed the frame and where its slot's first
//!                                 byte left the FIFO (tools/mp2ksweep/README.md)
//! Tooling: tools/mp2ksweep (build any commit, sweep, capture, reports).
//!
//! Reported fields (all from THIS run):
//!   rom            basename
//!   frames_run     frames actually stepped (== frames unless timeout)
//!   timeout        wall budget exhausted
//!   rom_magic      m4a ID_NUMBER literal present in the ROM image (ground truth:
//!                  every m4a build embeds 0x68736D53 in a literal pool)
//!   m4a_seen/_frame  SOUND_INFO_PTR pointed at a live ident (ID_NUMBER or +1)
//!   ident_last     last ident value seen through a valid SOUND_INFO_PTR (hex)
//!   engaged/_frame/_ever  shadow mixer state (final / first frame / ever)
//!   hook_fires     mixer passes detected (lock write, then the first ring store)
//!   seq_late       channels first seen ON without START
//!   retrig         sampler (re)trigger count over the run
//!   mono           FIFO topology (0 stereo, 1 mono A, 2 mono B)
//!   reverb/pcm_rate  last SoundInfo values seen by the hook
//!   hle_rms/real_rms/ratio  span-matched A/B RMS (DC-free per 125 ms block) of
//!                  the HLE render vs the game's own FIFO stream (both only
//!                  accumulate while engaged)
//!   env_corr       Pearson of the two ~100 ms RMS envelopes (shape/tempo)
//!   xcorr0         sample-level normalised correlation at lag 0 (waveform)
//!   lag            HLE-vs-real lag in APU samples from the RMS envelopes
//!                  (64-sample resolution; the waveform aliases on periodic music)
//!   start_honoured/_ignored/_unclear  note-ons carrying a non-zero count: did
//!                  the engine start the sample there or at 0 (gba/mp2k.rs)
//!   wall_s         wall time of the frame loop (perf outlier screen)
//!
//! A core panic is reported as a crash line with crash_kind "Panic".
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/json_lite.rs"]
mod json_lite;

use dingbat_core::common::input::Input::*;
use dingbat_core::gba::*;
use json_lite::*;
use std::io::Write;
use std::time::Instant;

const IDENT_IDLE: u32 = 0x68736D53;
const IDENT_LOCK: u32 = 0x68736D54;

/// The low n hex digits of x, upper case.
fn hexn(v: u64, n: usize) -> String {
    let s = format!("{:016X}", v);
    s[16 - n..].to_string()
}

fn write_wav(path: &str, samples: &[i16]) {
    let n = samples.len();
    let mut f: Vec<u8> = Vec::new();
    f.extend_from_slice(b"RIFF");
    f.extend_from_slice(&((36 + n * 2) as u32).to_le_bytes());
    f.extend_from_slice(b"WAVE");
    f.extend_from_slice(b"fmt ");
    f.extend_from_slice(&16u32.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&2u16.to_le_bytes());
    f.extend_from_slice(&32768u32.to_le_bytes());
    f.extend_from_slice(&(32768u32 * 4).to_le_bytes());
    f.extend_from_slice(&4u16.to_le_bytes());
    f.extend_from_slice(&16u16.to_le_bytes());
    f.extend_from_slice(b"data");
    f.extend_from_slice(&((n * 2) as u32).to_le_bytes());
    for v in samples {
        f.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, f).unwrap();
}

fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    if n < 2 {
        return 0.0;
    }
    let mut ma = 0.0f64;
    let mut mb = 0.0f64;
    for i in 0..n {
        ma += a[i];
        mb += b[i];
    }
    ma /= n as f64;
    mb /= n as f64;
    let mut sab = 0.0f64;
    let mut saa = 0.0f64;
    let mut sbb = 0.0f64;
    for i in 0..n {
        let da = a[i] - ma;
        let db = b[i] - mb;
        sab += da * db;
        saa += da * da;
        sbb += db * db;
    }
    if saa <= 0.0 || sbb <= 0.0 {
        return 0.0;
    }
    sab / (saa * sbb).sqrt()
}

/// Pearson correlation of the per-~100 ms RMS envelopes (shape/tempo gate).
fn env_corr(a: &[i16], b: &[i16]) -> f64 {
    let blk = 6554usize;
    let n = a.len().min(b.len());
    let mut ea: Vec<f64> = Vec::new();
    let mut eb: Vec<f64> = Vec::new();
    let mut i = 0usize;
    while i + blk <= n {
        let mut sa = 0.0f64;
        let mut sb = 0.0f64;
        for j in i..i + blk {
            sa += (a[j] as f64) * (a[j] as f64);
            sb += (b[j] as f64) * (b[j] as f64);
        }
        ea.push((sa / blk as f64).sqrt());
        eb.push((sb / blk as f64).sqrt());
        i += blk;
    }
    pearson(&ea, &eb)
}

/// Normalised sample-level correlation at lag 0.
fn xcorr0(a: &[i16], b: &[i16]) -> f64 {
    let n = a.len().min(b.len());
    let mut sab = 0.0f64;
    let mut saa = 0.0f64;
    let mut sbb = 0.0f64;
    for i in 0..n {
        let x = a[i] as f64;
        let y = b[i] as f64;
        sab += x * y;
        saa += x * x;
        sbb += y * y;
    }
    if saa <= 0.0 || sbb <= 0.0 {
        return 0.0;
    }
    sab / (saa * sbb).sqrt()
}

/// Lag (APU samples, positive = HLE later) of the HLE capture against the
/// real stream, from their RMS envelopes in 64-sample blocks.
fn best_lag(a: &[i16], b: &[i16]) -> isize {
    let blk = 64usize;
    let span = 40isize;
    let n = a.len().min(b.len()) / 2;
    let m = n / blk;
    if (m as isize) < 4 * span {
        return 0;
    }
    let mut da = vec![0.0f64; m];
    let mut db = vec![0.0f64; m];
    let mut ma = 0.0f64;
    let mut mb = 0.0f64;
    for i in 0..m {
        let mut sa = 0.0f64;
        let mut sb = 0.0f64;
        for j in 0..blk {
            let k = (i * blk + j) * 2;
            let va = (a[k] as f64) + (a[k + 1] as f64);
            let vb = (b[k] as f64) + (b[k + 1] as f64);
            sa += va * va;
            sb += vb * vb;
        }
        da[i] = (sa / blk as f64).sqrt();
        db[i] = (sb / blk as f64).sqrt();
        ma += da[i];
        mb += db[i];
    }
    ma /= m as f64;
    mb /= m as f64;
    for i in 0..m {
        da[i] -= ma;
        db[i] -= mb;
    }
    let mut best = 0isize;
    let mut bestv = -1e300f64;
    for lag in -span..=span {
        let mut acc = 0.0f64;
        for i in span..m as isize - span {
            acc += da[(i + lag) as usize] * db[i as usize];
        }
        if acc > bestv {
            bestv = acc;
            best = lag;
        }
    }
    best * blk as isize
}

/// RMS with each ~125 ms block's mean removed.
fn rms(s: &[i16]) -> f64 {
    let blk = 8192usize;
    if s.len() == 0 {
        return 0.0;
    }
    let mut a = 0.0f64;
    let mut i = 0usize;
    while i < s.len() {
        let e = (i + blk).min(s.len());
        let mut m = 0.0f64;
        for j in i..e {
            m += s[j] as f64;
        }
        m /= (e - i) as f64;
        for j in i..e {
            let d = (s[j] as f64) - m;
            a += d * d;
        }
        i = e;
    }
    (a / s.len() as f64).sqrt()
}

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

fn wall_since(t0: Instant) -> f64 {
    (t0.elapsed().as_millis() as i64) as f64 / 1000.0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rom_path = args[1].clone();
    let frames: isize = if args.len() - 1 >= 2 { args[2].parse().expect("parseInt") } else { 900 };
    let budget: f64 = std::env::var("DINGBAT_SWEEP_TIMEOUT")
        .unwrap_or_else(|_| "120".to_string())
        .trim()
        .parse()
        .expect("parseFloat");
    let rom_name = rom_path.rsplit('/').next().unwrap_or("").to_string();

    let mut emu = new_gba("", &rom_path, false, true, false).expect("new_gba");
    emu.test_output = Some(Box::new(TestOutput::default()));
    emu.post_init().expect("post_init");
    emu.mp2k_hle = env("DINGBAT_NOHLE") != "1";
    // post_init emits a sample with the HLE still off, which the real-stream
    // capture keeps: without this the two captures sit one sample apart.
    REAL_DMA_CAPTURE.with(|c| c.borrow_mut().clear());
    MP2K_WAV_CAPTURE.with(|c| c.borrow_mut().clear());

    // Every m4a/MP2K build embeds ID_NUMBER 0x68736D53 in a literal pool
    let mut rom_magic = false;
    {
        let rom = &emu.cartridge.rom;
        let n = rom.len();
        let mut i = 0usize;
        while i + 4 <= n {
            if rom[i] == 0x53u8 && rom[i + 1] == 0x6Du8 && rom[i + 2] == 0x73u8 && rom[i + 3] == 0x68u8 {
                rom_magic = true;
                break;
            }
            i += 1;
        }
    }

    let mut engage_frame: isize = -1;
    let mut engaged_ever = false;
    let mut m4a_frame: isize = -1;
    let mut ident_last = 0u32;
    let mut frames_run: isize = 0;
    let mut timed_out = false;
    let drive = env("DINGBAT_SWEEP_DRIVE") == "1";
    let t0 = Instant::now();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for f in 0..frames {
            if drive {
                let phase = (f / 8) % 4;
                let btn = if (f / 32) % 2 == 0 { A } else { START };
                emu.handle_input_keypad(btn, phase < 2);
            }
            emu.step_frame();
            frames_run += 1;
            if emu.mp2k_ref().engaged {
                engaged_ever = true;
                if engage_frame < 0 {
                    engage_frame = f;
                }
            }
            // m4a runtime ground truth, independent of the HLE's own state machine.
            let sip = emu.read_word_internal(0x03007FF0u32);
            if (sip >> 24) == 0x02u32 || (sip >> 24) == 0x03u32 {
                let ident = emu.read_word_internal(sip);
                if ident != 0u32 {
                    ident_last = ident;
                }
                if ident == IDENT_IDLE || ident == IDENT_LOCK {
                    if m4a_frame < 0 {
                        m4a_frame = f;
                    }
                }
            }
            if (f & 31) == 31 {
                if wall_since(t0) > budget {
                    timed_out = true;
                    break;
                }
            }
        }
    }));
    if let Err(e) = res {
        let wall = wall_since(t0);
        let msg = if let Some(s) = e.downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = e.downcast_ref::<String>() {
            s.clone()
        } else {
            String::new()
        };
        println!(
            "{}",
            jobj(vec![
                ("rom", jstr(&rom_name)),
                ("crash", jstr(&msg)),
                ("crash_kind", jstr("Panic")),
                ("frames_run", jint(frames_run)),
                ("wall_s", jfloat(wall)),
            ])
        );
        std::process::exit(3);
    }
    let wall = wall_since(t0);

    let hle = MP2K_WAV_CAPTURE.with(|c| c.borrow().clone());
    let real = REAL_DMA_CAPTURE.with(|c| c.borrow().clone());
    let hr = rms(&hle);
    let rr = rms(&real);
    let wav = env("DINGBAT_SWEEP_WAV");
    if wav.len() > 0 {
        write_wav(&format!("{}.hle.wav", wav), &hle);
        write_wav(&format!("{}.real.wav", wav), &real);
    }
    let pd = env("DINGBAT_PASSDUMP");
    if pd.len() > 0 {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&pd).unwrap());
        let placed = DBG_PASS_PLACED.with(|v| v.borrow().clone());
        let realp = DBG_PASS_REAL.with(|v| v.borrow().clone());
        let info = DBG_PASS_INFO.with(|v| v.borrow().clone());
        for i in 0..placed.len() {
            writeln!(f, "{} {} {} {} {}", i, placed[i], realp[i][0], realp[i][1], info[i]).unwrap();
        }
        f.flush().unwrap();
    }
    let m = emu.mp2k_ref();
    let rec = jobj(vec![
        ("rom", jstr(&rom_name)),
        ("frames_run", jint(frames_run)),
        ("timeout", jbool(timed_out)),
        ("rom_magic", jbool(rom_magic)),
        ("m4a_seen", jbool(m4a_frame >= 0)),
        ("m4a_frame", jint(m4a_frame)),
        ("ident_last", jstr(&hexn(ident_last as u64, 8))),
        ("engaged", jbool(m.engaged)),
        ("engaged_ever", jbool(engaged_ever)),
        ("engage_frame", jint(engage_frame)),
        ("hook_fires", jint(m.dbg_hook_fires)),
        ("replaced", jint(m.dbg_replaced)),
        ("place_steps", jint(m.dbg_steps)),
        ("seq_late", jint(m.seq_late)),
        ("retrig", jint(DBG_RETRIG_COUNT.get())),
        ("mono", jint(m.mono_mode as isize)),
        ("foreign", jbool(m.fifo_foreign)),
        ("reverb", jint(m.dbg_reverb)),
        ("pcm_rate", jint(m.dbg_pcm_rate)),
        ("hle_rms", jfloat(hr)),
        ("real_rms", jfloat(rr)),
        ("ratio", jfloat(if rr > 0.0 { hr / rr } else { 0.0 })),
        ("env_corr", jfloat(env_corr(&hle, &real))),
        ("xcorr0", jfloat(xcorr0(&hle, &real))),
        ("lag", jint(best_lag(&hle, &real))),
        ("predict", jbool(m.predict)),
        ("pred_ok", jint(m.pred_ok)),
        ("pred_bad", jint(m.pred_bad)),
        ("lat_avg", jint(m.lat_avg as isize)),
        ("fifo_err", jfloat(m.fifo_err_avg as f64)),
        ("fifo_target", jint(m.fifo_target)),
        ("start_honoured", jint(DBG_START_HONOURED.get())),
        ("start_ignored", jint(DBG_START_IGNORED.get())),
        ("start_unclear", jint(DBG_START_UNCLEAR.get())),
        ("hle_n", jint(hle.len())),
        ("real_n", jint(real.len())),
        ("overlay_trig", jint(m.dbg_overlay_triggers)),
        ("overlay_passes", jint(m.dbg_overlay_passes)),
        ("unlatches", jint(m.dbg_unlatches)),
        ("wall_s", jfloat(wall)),
    ]);
    println!("{}", rec);
}
