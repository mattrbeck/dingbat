//! MP2K probe harness: boot a (usually patched, tools/mp2kprobe) ROM headless
//! with the shadow HLE armed and record, per mixer pass, the driver's own
//! mixed output straight from its pcmBuffer ring in RAM (ground truth at the
//! engine's sample rate, before the FIFO/DAC) next to the HLE render and the
//! per-channel SoundChannel state the driver computed that pass.
//!
//! Build: cargo build --profile testrel --target-dir target/probes
//!          -p dingbat-tests --bin mp2k_probe --features mp2kwav
//! Usage: mp2k_probe <rom> <out_prefix> [frames=600]
//! Env:   DINGBAT_NOHLE=1            HLE disarmed (engine ground truth only)
//!        DINGBAT_PROBE_DRIVE=1      mash A/START (menu-gated titles)
//!        DINGBAT_MP2K_RESAMPLE=0|1|2  cubic / linear (the driver's) / hold
//!        DINGBAT_MP2K_QUALITY=0     quality tier off: the driver's own arithmetic
//!        DINGBAT_GBA_AUDIO_DUMP_FINE=1  with DINGBAT_GBA_AUDIO_DUMP: dump the
//!                                 emitted value (DAC sum x32 + quality remainder)
//!        DINGBAT_PROBE_ZOH=1        hold-mode FIFO playback (real.wav = buffer verbatim)
//!        DINGBAT_PROBE_SCRIPT=path  drive the driver directly: a JSON list of
//!                                 writes applied at the END of the named frame
//!                                 (so the next pass sees them):
//!                                   {"f": 100, "ch": 0, "set": {"status": 128,
//!                                    "type": 0, "vr": 127, "vl": 127, "atk": 255,
//!                                    "dec": 0, "sus": 255, "rel": 0, "echo_vol": 0,
//!                                    "echo_len": 0, "wave": 150995456, "freq": 13379,
//!                                    "ct": 0}}
//!                                   {"f": 120, "ch": 0, "or": {"status": 64}}
//!                                   {"f": 100, "si": {"reverb": 64, "master": 15}}
//!                                   {"f": 100, "addr": 50331648, "u8": 5}
//!                                 Pair it with a host whose songs are all silent
//!                                 (tools/mp2kprobe/rig.py) so the sequencer never
//!                                 touches the channels.
//!
//! Outputs (<out_prefix>.*):
//!   engA.s8 / engB.s8  the driver's mixed frames, concatenated in mixer order,
//!                      s8 at SoundInfo.pcmFreq, one per FIFO half of pcmBuffer
//!                      (mono vintages feed one half; the other is zeros)
//!   hle.wav / real.wav 32768 Hz s16 stereo; hle = the HLE render as emitted
//!                      (from its frame FIFO), real = the FIFO stream as the
//!                      APU reconstructs it. Both span-matched (gba/apu.rs).
//!   frames.jsonl       one line per emulated frame: pass count, pcmDmaCounter
//!                      at the hook, the slot the driver filled, engine rate /
//!                      spv / period / reverb / masterVolume, and every
//!                      channel with CH_ON: status, type, vol L/R, env vols,
//!                      freq, ct, wave pointer and WaveData header fields.
//!
//! How the filled slot is found: from pcmDmaCounter read AT THE HOOK (the
//! HLE's derivation: period - (cnt - 1), or 0 when cnt <= 1), which holds on
//! every vintage whether the V-blank handler decrements the counter before
//! the mixer (Minish Cap) or after it (Emerald). A frame without a hook (the
//! engine skipped a pass) emits no slot. The slot whose bytes changed since
//! the previous frame's snapshot is recorded next to it as a cross-check.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/json_lite.rs"]
mod json_lite;

use dingbat_core::common::input::Input::*;
use dingbat_core::gba::*;
use json_lite::*;
use std::io::Write;

const SI_MAGIC: u32 = 0x00;
const SI_DMA_COUNTER: u32 = 0x04;
const SI_REVERB: u32 = 0x05;
const SI_MAX_CHANS: u32 = 0x06;
const SI_MASTER_VOL: u32 = 0x07;
const SI_DMA_PERIOD: u32 = 0x0B;
const SI_SPV: u32 = 0x10;
const SI_PCM_RATE: u32 = 0x14;
const SI_CHANNELS: u32 = 0x50;
const SC_SIZE: u32 = 64;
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

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

fn chan_field(k: &str) -> u32 {
    match k {
        "status" => 0,
        "type" => 1,
        "vr" => 2,
        "vl" => 3,
        "atk" => 4,
        "dec" => 5,
        "sus" => 6,
        "rel" => 7,
        "ev" => 9,
        "evr" => 10,
        "evl" => 11,
        "echo_vol" => 12,
        "echo_len" => 13,
        "ct" => 24,
        "freq" => 32,
        "wave" => 36,
        _ => panic!("key not found: {}", k),
    }
}

fn si_field(k: &str) -> u32 {
    match k {
        "reverb" => 5,
        "maxchans" => 6,
        "master" => 7,
        _ => panic!("key not found: {}", k),
    }
}

fn apply_script(emu: &mut Gba, script: &[JsonNode], f: isize) {
    let sip = emu.read_word_internal(0x03007FF0u32);
    for n in script {
        if n.get("f").get_int() != f {
            continue;
        }
        if n.has_key("addr") {
            emu.write_byte_internal(n.get("addr").get_int() as u32, n.get("u8").get_int() as u8);
            continue;
        }
        if n.has_key("si") {
            for (k, v) in n.get("si").pairs() {
                emu.write_byte_internal(sip + si_field(k), v.get_int() as u8);
            }
            continue;
        }
        let base = sip + SI_CHANNELS + (n.get("ch").get_int() as u32) * SC_SIZE;
        if n.has_key("set") {
            for (k, v) in n.get("set").pairs() {
                let off = chan_field(k);
                if off >= 24u32 {
                    emu.write_word_internal(base + off, v.get_int() as u32);
                } else {
                    emu.write_byte_internal(base + off, v.get_int() as u8);
                }
            }
        }
        if n.has_key("or") {
            for (k, v) in n.get("or").pairs() {
                let off = chan_field(k);
                let cur = emu.read_byte_internal(base + off);
                emu.write_byte_internal(base + off, cur | (v.get_int() as u8));
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rom_path = &args[1];
    let prefix = &args[2];
    let frames: isize = if args.len() - 1 >= 3 { args[3].parse().expect("parseInt") } else { 600 };
    let mut emu = new_gba("", rom_path, false, true, false).expect("new_gba");
    emu.test_output = Some(Box::new(TestOutput::default()));
    emu.post_init().expect("post_init");
    emu.mp2k_hle = env("DINGBAT_NOHLE") != "1";
    // post_init emits a sample with the HLE still off, which the real-stream
    // capture keeps: without this the two captures sit one sample apart.
    REAL_DMA_CAPTURE.with(|c| c.borrow_mut().clear());
    MP2K_WAV_CAPTURE.with(|c| c.borrow_mut().clear());
    if emu.mp2k.is_some() {
        let rs = env("DINGBAT_MP2K_RESAMPLE");
        if rs.len() > 0 {
            emu.mp2k().resample_mode = rs.parse().expect("parseInt");
        }
        // DINGBAT_MP2K_QUALITY=0: the driver's own arithmetic (parity checks)
        if env("DINGBAT_MP2K_QUALITY") == "0" {
            emu.mp2k().quality = false;
        }
    }
    let drive = env("DINGBAT_PROBE_DRIVE") == "1";
    // DINGBAT_PROBE_ZOH=1: zero-order-hold FIFO playback (real.wav = the
    // engine buffer verbatim)
    if env("DINGBAT_PROBE_ZOH") == "1" {
        emu.set_fifo_interp(false);
    }

    // Script (see the header): writes keyed by frame
    let mut script: Vec<JsonNode> = Vec::new();
    let script_path = env("DINGBAT_PROBE_SCRIPT");
    if script_path.len() > 0 {
        for n in parse_file(&script_path).expect("parseJson").items() {
            script.push(n.clone());
        }
    }
    let mut fj = std::io::BufWriter::new(std::fs::File::create(format!("{}.frames.jsonl", prefix)).unwrap());
    // DINGBAT_PROBE_RING=1: the whole A half of pcmBuffer after every frame
    let mut ring_dump: Option<std::io::BufWriter<std::fs::File>> = None;
    let mut ring_hook: Option<std::io::BufWriter<std::fs::File>> = None;
    if env("DINGBAT_PROBE_RING") == "1" {
        ring_dump = Some(std::io::BufWriter::new(std::fs::File::create(format!("{}.ring.s8", prefix)).unwrap()));
        ring_hook = Some(std::io::BufWriter::new(std::fs::File::create(format!("{}.ringh.s8", prefix)).unwrap()));
    }
    let mut engA: Vec<u8> = Vec::new();
    let mut engB: Vec<u8> = Vec::new();
    let mut prevA: Vec<u8> = Vec::new();
    let mut prevB: Vec<u8> = Vec::new();
    let mut passes: isize = 0;
    let mut hle_fires_prev: isize = 0;
    let mut cnt_max: isize = 0;
    for f in 0..frames {
        if drive {
            let phase = (f / 8) % 4;
            let btn = if (f / 32) % 2 == 0 { A } else { START };
            emu.handle_input_keypad(btn, phase < 2);
        }
        emu.step_frame();
        let sip = emu.read_word_internal(0x03007FF0u32);
        if (sip >> 24) != 0x02u32 && (sip >> 24) != 0x03u32 {
            continue;
        }
        if script.len() > 0 {
            apply_script(&mut emu, &script, f);
        }
        let ident = emu.read_word_internal(sip + SI_MAGIC);
        if ident != IDENT_IDLE && ident != IDENT_LOCK {
            continue;
        }
        let spv = emu.read_half_internal(sip + SI_SPV) as isize;
        let period0 = emu.read_byte_internal(sip + SI_DMA_PERIOD) as isize;
        let rate = emu.read_word_internal(sip + SI_PCM_RATE) as isize;
        let cnt = emu.read_byte_internal(sip + SI_DMA_COUNTER) as isize;
        if spv <= 0 || spv > 2048 || period0 <= 0 || period0 > 16 {
            continue;
        }
        // The ring's real length is what the counter cycles through
        let cnt_hook = DBG_HOOK_CNT.with(|v| v.borrow().last().copied()).unwrap_or(cnt);
        if cnt_hook > cnt_max && cnt_hook <= 16 {
            cnt_max = cnt_hook;
        }
        let period = period0.max(cnt_max);
        // pcmBuffer halves from the sound DMAs
        let mut baseA = 0u32;
        let mut baseB = 0u32;
        for c in 1..=2usize {
            if emu.dma.dmacnt_h[c].enable() && emu.dma.dmacnt_h[c].start_timing() == 3 {
                if emu.dma.dmadad[c] == 0x040000A0u32 {
                    baseA = emu.dma.dmasad[c];
                } else if emu.dma.dmadad[c] == 0x040000A4u32 {
                    baseB = emu.dma.dmasad[c];
                }
            }
        }
        if baseA == 0 && baseB == 0 {
            continue;
        }
        // The half is PCM_DMA_BUF_SIZE bytes (the distance between the two DMA
        // sources when both run), not necessarily period*spv
        let mut half = spv * period0;
        if baseB > baseA && baseB - baseA <= 8192u32 {
            half = (baseB - baseA) as isize;
        }
        // A mono vintage feeds one FIFO; the other half is still read
        let mut unfed_b = false;
        if baseB == 0 && baseA != 0 {
            baseB = baseA + half as u32;
            unfed_b = true;
        }
        let mut curA = vec![0u8; half as usize];
        let mut curB = vec![0u8; half as usize];
        if baseA != 0 {
            for i in 0..half {
                curA[i as usize] = emu.read_byte_internal(baseA + i as u32);
            }
        }
        if baseB != 0 {
            for i in 0..half {
                curB[i as usize] = emu.read_byte_internal(baseB + i as u32);
            }
        }
        // Cross-check: the slot whose bytes changed since the previous frame
        let mut changed: isize = 0;
        let mut chslot: isize = -1;
        if prevA.len() as isize == half {
            let sbc = if spv * period > half { half / period } else { spv };
            for s in 0..half / sbc {
                let mut diff = false;
                for i in (s * sbc) as usize..((s + 1) * sbc) as usize {
                    if curA[i] != prevA[i] || curB[i] != prevB[i] {
                        diff = true;
                        break;
                    }
                }
                if diff {
                    changed += 1;
                    if chslot < 0 {
                        chslot = s;
                    }
                }
            }
        }
        prevA = curA.clone();
        prevB = curB.clone();
        if let Some(rd) = ring_dump.as_mut() {
            rd.write_all(&curA[..half as usize]).unwrap();
            // the same half as the hook saw it (zero-filled when no hook fired)
            let mut hr = vec![0u8; half as usize];
            DBG_HOOK_RING.with(|r| {
                let r = r.borrow();
                for i in 0..(half as usize).min(r.len()) {
                    hr[i] = r[i];
                }
            });
            ring_hook.as_mut().unwrap().write_all(&hr).unwrap();
        }
        let fires_now = if emu.mp2k.is_some() { emu.mp2k_ref().dbg_hook_fires } else { 0 };
        // The slot the pass filled, from pcmDmaCounter at the hook
        let mut slot: isize = if hle_fires_prev == fires_now {
            -1
        } else if cnt_hook <= 1 {
            0
        } else {
            period - (cnt_hook - 1)
        };
        // ring slot size: spv, or the half split by the period when
        // spv*period does not fit it
        let sb = if spv * period > half { half / period } else { spv };
        if slot >= 0 && (slot + 1) * sb > half {
            slot = -1;
        }
        hle_fires_prev = fires_now;
        let hle_slot = if emu.mp2k.is_some() { emu.mp2k_ref().rev_slot } else { -1 };
        let hle_fires = fires_now;
        if slot >= 0 {
            passes += 1;
            for i in (slot * sb) as usize..((slot + 1) * sb) as usize {
                engA.push(curA[i]);
                engB.push(curB[i]);
            }
        }
        let mut chans = JsonNode::Arr(Vec::new());
        let maxc = (emu.read_byte_internal(sip + SI_MAX_CHANS) as isize).min(12);
        for i in 0..maxc {
            let b = sip + SI_CHANNELS + (i as u32) * SC_SIZE;
            let st = emu.read_byte_internal(b);
            // Off channels are listed too when they still carry envelope bytes
            if (st & 0xC7u8) == 0 && emu.read_half_internal(b + 0x0A) == 0 {
                continue;
            }
            let wave = emu.read_word_internal(b + 0x24);
            let mut wj = JsonNode::Null;
            if (wave >> 24) >= 0x08u32 && (wave >> 24) <= 0x0Du32 {
                wj = jobj(vec![
                    ("type", jint(emu.read_half_internal(wave))),
                    ("flags", jint(emu.read_half_internal(wave + 2))),
                    ("freq", jint(emu.read_word_internal(wave + 4))),
                    ("loop", jint(emu.read_word_internal(wave + 8))),
                    ("size", jint(emu.read_word_internal(wave + 12))),
                ]);
            }
            chans.add(jobj(vec![
                ("i", jint(i)),
                ("st", jint(st)),
                ("ty", jint(emu.read_byte_internal(b + 1))),
                ("vr", jint(emu.read_byte_internal(b + 2))),
                ("vl", jint(emu.read_byte_internal(b + 3))),
                ("atk", jint(emu.read_byte_internal(b + 4))),
                ("dec", jint(emu.read_byte_internal(b + 5))),
                ("sus", jint(emu.read_byte_internal(b + 6))),
                ("rel", jint(emu.read_byte_internal(b + 7))),
                ("ev", jint(emu.read_byte_internal(b + 9))),
                ("evr", jint(emu.read_byte_internal(b + 0x0A))),
                ("evl", jint(emu.read_byte_internal(b + 0x0B))),
                ("ct", jint(emu.read_word_internal(b + 0x18))),
                ("freq", jint(emu.read_word_internal(b + 0x20))),
                ("wave", jstr(&hexn(wave as u64, 8))),
                ("wd", wj),
            ]));
        }
        let hook_at = DBG_HOOK_CAP_IDX.with(|v| v.borrow().last().copied()).unwrap_or(-1);
        // DMA1's source cursor at the hook, as a byte offset into the A half
        let dma_at = DBG_HOOK_DMA_SRC.with(|v| match v.borrow().last() {
            Some(&s) if baseA != 0 => s as isize - baseA as isize,
            _ => -1,
        });
        let last_hex = |v: &std::cell::RefCell<Vec<u32>>| match v.borrow().last() {
            Some(&s) => hexn(s as u64, 8),
            None => String::new(),
        };
        let src1 = DBG_HOOK_DMA_SRC.with(last_hex);
        let src2 = DBG_HOOK_DMA_SRC2.with(last_hex);
        let sad1 = DBG_HOOK_SAD.with(last_hex);
        let sad2 = DBG_HOOK_SAD2.with(last_hex);
        let some = emu.mp2k.is_some();
        let (
            fifo_level,
            predict,
            pred_ok,
            pred_bad,
            seq_late,
            fifo_target,
            lat_avg,
            slot_off,
            slot_locked,
            lat_count,
            engaged,
        ) = if some {
            let m = emu.mp2k_ref();
            (
                m.fifo_w - m.fifo_r,
                m.predict,
                m.pred_ok,
                m.pred_bad,
                m.seq_late,
                m.fifo_target,
                m.lat_avg as isize,
                m.slot_off,
                m.slot_locked,
                m.lat_count,
                m.engaged,
            )
        } else {
            (0, false, 0, 0, 0, 0, 0, 0, false, 0, false)
        };
        let cap_n = MP2K_WAV_CAPTURE.with(|c| c.borrow().len() as isize) / 2;
        let reverb = emu.read_byte_internal(sip + SI_REVERB);
        let master = emu.read_byte_internal(sip + SI_MASTER_VOL);
        let sndh = emu.read_half_internal(0x04000082u32);
        let line = jobj(vec![
            ("f", jint(f)),
            ("pass", jint(passes)),
            ("cnt", jint(cnt)),
            ("slot", jint(slot)),
            ("chslot", jint(chslot)),
            ("changed", jint(changed)),
            ("hle_slot", jint(hle_slot)),
            ("hle_fires", jint(hle_fires)),
            ("hook_at", jint(hook_at)),
            ("dma_at", jint(dma_at)),
            ("half", jint(half)),
            ("cnt_hook", jint(cnt_hook)),
            ("slot_bytes", jint(sb)),
            ("src1", jstr(&src1)),
            ("src2", jstr(&src2)),
            ("sad1", jstr(&sad1)),
            ("sad2", jstr(&sad2)),
            ("dad1", jstr(&hexn(emu.dma.dmadad[1] as u64, 8))),
            ("dad2", jstr(&hexn(emu.dma.dmadad[2] as u64, 8))),
            ("en1", jbool(emu.dma.dmacnt_h[1].enable())),
            ("en2", jbool(emu.dma.dmacnt_h[2].enable())),
            ("fifo_level", jint(fifo_level)),
            ("predict", jbool(predict)),
            ("pred_ok", jint(pred_ok)),
            ("pred_bad", jint(pred_bad)),
            ("seq_late", jint(seq_late)),
            ("fifo_target", jint(fifo_target)),
            ("lat_avg", jint(lat_avg)),
            ("slot_off", jint(slot_off)),
            ("slot_locked", jbool(slot_locked)),
            ("lat_count", jint(lat_count)),
            ("cap_n", jint(cap_n)),
            ("engaged", jbool(engaged)),
            ("rate", jint(rate)),
            ("spv", jint(spv)),
            ("period", jint(period)),
            ("reverb", jint(reverb)),
            ("master", jint(master)),
            ("baseA", jstr(&hexn(baseA as u64, 8))),
            ("baseB", jstr(&hexn(baseB as u64, 8))),
            ("unfed_b", jbool(unfed_b)),
            ("sndh", jstr(&hexn(sndh as u64, 4))),
            ("tm0", jint(emu.timer.tmd[0])),
            ("tm1", jint(emu.timer.tmd[1])),
            ("dma1_cnt", jint(emu.dma.dmacnt_l[1])),
            ("dma2_cnt", jint(emu.dma.dmacnt_l[2])),
            ("ch", chans),
        ]);
        writeln!(fj, "{}", line).unwrap();
    }
    fj.flush().unwrap();
    drop(fj);
    drop(ring_dump);
    drop(ring_hook);
    std::fs::write(format!("{}.engA.s8", prefix), &engA).unwrap();
    std::fs::write(format!("{}.engB.s8", prefix), &engB).unwrap();
    let hle = MP2K_WAV_CAPTURE.with(|c| c.borrow().clone());
    let real = REAL_DMA_CAPTURE.with(|c| c.borrow().clone());
    write_wav(&format!("{}.hle.wav", prefix), &hle);
    write_wav(&format!("{}.real.wav", prefix), &real);
    let (engaged, seq_late) =
        if emu.mp2k.is_some() { (emu.mp2k_ref().engaged, emu.mp2k_ref().seq_late) } else { (false, 0) };
    println!(
        "{}",
        jobj(vec![
            ("frames", jint(frames)),
            ("passes", jint(passes)),
            ("eng_samples", jint(engA.len())),
            ("hle_n", jint(hle.len() / 2)),
            ("real_n", jint(real.len() / 2)),
            ("engaged", jbool(engaged)),
            ("seq_late", jint(seq_late)),
        ])
    );
}
