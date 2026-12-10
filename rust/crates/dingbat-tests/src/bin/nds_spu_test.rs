//! Port of tests/nds_spu_test.nim: DS ARM7 sound (nds/io/spu.nim), channels
//! programmed through the registers, the mixer ticked directly, the 10-bit
//! output words checked against GBATEK's integer pipeline; a last check runs
//! the whole machine. `--wav DIR` writes each case's output as a WAV.
//!
//! PORT: Nim ticks the generic `spu.tick[B]` over a flat 64 KB `TestBus`;
//! the Rust SPU is not generic (it reads through `Arm7Bus::spu_read32`), so
//! a TestBus is a machine whose main RAM is the test memory: the ARM7 sees
//! byte `i` of it at `RAM + i`, so every address the test programs (SAD,
//! SNDCAPxDAD) carries `RAM`, and `tick` swaps the test's Spu into the
//! machine for the tick.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::nds::sched::FRAME_CYCLES;
use dingbat_core::nds::spu::*;
use dingbat_core::nds::*;
use std::cell::{Cell, RefCell};

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static wav_dir: RefCell<String> = const { RefCell::new(String::new()) };
}

fn check(cond: bool, msg: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        failures.with(|f| f.set(f.get() + 1));
    }
}

// Nim `$` of the values the details print.
fn pair(p: (isize, isize)) -> String {
    format!("({}, {})", p.0, p.1)
}
fn pairs(s: &[(isize, isize)]) -> String {
    format!("@[{}]", s.iter().map(|&p| pair(p)).collect::<Vec<_>>().join(", "))
}
fn ints(s: &[isize]) -> String {
    format!("@[{}]", s.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", "))
}

// ---------------------------------------------------------------------------
// Test bus: 64 KB of memory at address 0

/// PORT: the test memory is main RAM, seen by the ARM7 at RAM + i.
const RAM: u32 = 0x0200_0000;

struct TestBus {
    n: Box<Nds>,
}

fn new_bus() -> TestBus {
    TestBus { n: nds::new_nds(Vec::new(), Vec::new(), Vec::new(), Vec::new(), false, nbDirect) }
}

impl TestBus {
    fn mem(&self, i: isize) -> u8 {
        self.n.main_ram[i as usize]
    }
    fn set_mem(&mut self, i: isize, v: u8) {
        self.n.main_ram[i as usize] = v;
    }
}

fn put16(b: &mut TestBus, a: isize, v: isize) {
    b.set_mem(a, (v & 0xFF) as u8);
    b.set_mem(a + 1, ((v >> 8) & 0xFF) as u8);
}

fn get16(b: &TestBus, a: isize) -> isize {
    ((b.mem(a) as u16) | ((b.mem(a + 1) as u16) << 8)) as i16 as isize
}

/// Nim `s.tick(bus)`.
fn tick(s: &mut Spu, bus: &mut TestBus) {
    core::mem::swap(s, &mut bus.n.spu);
    spu::tick(&mut bus.n);
    core::mem::swap(s, &mut bus.n.spu);
}

// ---------------------------------------------------------------------------
// Register helpers

const RATE_TICK: isize = 0x10000 - 512; // TMR for exactly one sample per mixer tick
const PCM8: u32 = 0u32;
const PCM16: u32 = 1u32;
const ADPCM: u32 = 2u32;
const PSG: u32 = 3u32;
const LOOP: u32 = 1u32;
const ONESHOT: u32 = 2u32;

fn wr(s: &mut Spu, off: u32, v: u32) {
    spu::write_reg(s, off, v, 0xFFFF_FFFFu32);
}

fn master(s: &mut Spu, vol: u32) {
    wr(s, 0x500, 0x8000u32 | vol);
}

/// `play`'s defaulted parameters.
#[derive(Clone, Copy)]
struct P {
    tmr: isize,
    pnt: isize,
    len: isize,
    vol: u32,
    pan: u32,
    duty: u32,
    divi: u32,
    hold: bool,
}

impl Default for P {
    fn default() -> Self {
        P { tmr: RATE_TICK, pnt: 0, len: 0, vol: 127, pan: 64, duty: 0, divi: 0, hold: false }
    }
}

fn play(s: &mut Spu, ch: isize, fmt: u32, repeat: u32, sad: u32, p: P) {
    let base = 0x400u32 + (ch as u32) * 16;
    wr(s, base + 4, RAM | sad); // PORT: RAM (see the header)
    wr(s, base + 8, (p.tmr as u32) | ((p.pnt as u32) << 16));
    wr(s, base + 12, p.len as u32);
    wr(
        s,
        base,
        p.vol
            | (p.divi << 8)
            | (if p.hold { 0x8000u32 } else { 0 })
            | (p.pan << 16)
            | (p.duty << 24)
            | (repeat << 27)
            | (fmt << 29)
            | 0x8000_0000u32,
    );
}

/// One (L, R) 10-bit pair per mixer tick.
fn run(s: &mut Spu, bus: &mut TestBus, ticks: isize) -> Vec<(isize, isize)> {
    let mut result: Vec<(isize, isize)> = Vec::new();
    for _ in 0..ticks {
        tick(s, bus);
        result.push((s.last_l as isize, s.last_r as isize));
    }
    result
}

/// GBATEK "Channel/Mixer Bit-Widths", one channel, plus default bias.
fn expect_out(data: isize, vol: isize, pan: isize, master: isize, right: bool, divi: isize) -> isize {
    let v = if vol == 127 { 128 } else { vol };
    let p0 = if pan == 127 { 128 } else { pan };
    let p = if right { p0 } else { 128 - p0 };
    let m = if master == 127 { 128 } else { master };
    let ch = (((data << 4) >> [0isize, 1, 2, 4][divi as usize]) * v * p) >> 10;
    (((ch * m) >> 21) + 0x200).clamp(0, 0x3FF)
}

fn write_wav(name: &str, s: Vec<f32>) {
    let dir = wav_dir.with(|d| d.borrow().clone());
    if dir.len() > 0 {
        let path = std::path::Path::new(&dir).join(format!("{}.wav", name));
        std::fs::write(&path, spu::wav_bytes(&s)).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
    }
}

// ---------------------------------------------------------------------------

fn test_pcm8_ramp() {
    println!("PCM8 ramp, one-shot, 3-sample start delay, busy at last sample");
    let mut bus = new_bus();
    for i in 0..64isize {
        bus.set_mem(0x100 + i, (i * 4 - 128) as i8 as u8);
    }
    let mut s = new_spu();
    master(&mut s, 127);
    play(&mut s, 0, PCM8, ONESHOT, 0x100, P { pnt: 0, len: 16, pan: 0, ..P::default() }); // 64 samples
    let o = run(&mut s, &mut bus, 70);
    check(
        o[0].0 == 0x200 && o[1].0 == 0x200,
        "silent during the start delay",
        &format!("{} {}", pair(o[0]), pair(o[1])),
    );
    let mut ok = true;
    let mut bad = String::new();
    for k in 0..64isize {
        let want = expect_out((k * 4 - 128) << 8, 127, 0, 127, false, 0);
        if o[(k + 2) as usize].0 != want {
            ok = false;
            bad = format!("k={} got {} want {}", k, o[(k + 2) as usize].0, want);
        }
    }
    check(ok, "64 ramp samples through the pipeline", &bad);
    check(o[2].1 == 0x200, "pan 0 is silent on the right", "");
    check(o[66].0 == 0x200, "silent after the one-shot ends", &pair(o[66]));
    check((spu::read_reg(&s, 0x400) & 0x8000_0000u32) == 0, "busy clear after the end", "");
    // Busy clears at the start of the last sample.
    let mut s2 = new_spu();
    master(&mut s2, 127);
    play(&mut s2, 0, PCM8, ONESHOT, 0x100, P { len: 16, ..P::default() });
    for _ in 0..65 {
        tick(&mut s2, &mut bus); // sample 62 playing
    }
    let before = (spu::read_reg(&s2, 0x400) & 0x8000_0000u32) != 0;
    tick(&mut s2, &mut bus); // sample 63, the last
    let at_last = (spu::read_reg(&s2, 0x400) & 0x8000_0000u32) != 0;
    check(before && !at_last, "busy drops when the last sample begins", "");
    write_wav("pcm8_ramp", take_samples(&mut s));
    // Hold keeps the last sample out after a one-shot, until Hold is cleared.
    let mut s3 = new_spu();
    master(&mut s3, 127);
    play(&mut s3, 0, PCM8, ONESHOT, 0x100, P { len: 16, pan: 0, hold: true, ..P::default() });
    let h = run(&mut s3, &mut bus, 70);
    let last = expect_out((63 * 4 - 128) << 8, 127, 0, 127, false, 0);
    check(h[66].0 == last && h[69].0 == last, "Hold keeps the last sample", &pair(h[66]));
    let v = spu::read_reg(&s3, 0x400) & !0x8000u32;
    wr(&mut s3, 0x400, v);
    check(run(&mut s3, &mut bus, 1)[0].0 == 0x200, "clearing Hold silences it", "");
}

fn test_pcm16_loop() {
    println!("PCM16 loop, volume divider, panning, half rate");
    let mut bus = new_bus();
    // 4 words: samples 1000, -1000, 2000, -2000, 3000, -3000, 4000, -4000;
    // loop start at word 2 (sample 4).
    let vals = [1000isize, -1000, 2000, -2000, 3000, -3000, 4000, -4000];
    for (i, &v) in vals.iter().enumerate() {
        put16(&mut bus, 0x200 + i as isize * 2, v);
    }
    let mut s = new_spu();
    master(&mut s, 100);
    play(&mut s, 3, PCM16, LOOP, 0x200, P { pnt: 2, len: 2, vol: 90, pan: 100, divi: 2, ..P::default() });
    let o = run(&mut s, &mut bus, 2 + 8 + 8);
    let mut seq_ok = true;
    let order = [0usize, 1, 2, 3, 4, 5, 6, 7, 4, 5, 6, 7, 4, 5, 6, 7];
    for (k, &idx) in order.iter().enumerate() {
        let l = expect_out(vals[idx], 90, 100, 100, false, 2);
        let r = expect_out(vals[idx], 90, 100, 100, true, 2);
        if o[k + 2] != (l, r) {
            seq_ok = false;
        }
    }
    check(seq_ok, "plays 0..7 then loops 4..7 with vol/div/pan/master", &pairs(&o[2..=9]));
    // Half rate: TMR = -1024 steps a sample every second tick.
    let mut s2 = new_spu();
    master(&mut s2, 127);
    play(&mut s2, 0, PCM16, LOOP, 0x200, P { tmr: 0x10000 - 1024, len: 4, ..P::default() });
    let h = run(&mut s2, &mut bus, 12);
    check(h[5] == h[6] && h[7] == h[8] && h[5] != h[7], "TMR -1024 holds each sample two ticks", &pairs(&h));
    write_wav("pcm16_loop", take_samples(&mut s));
}

const ADPCM_TBL: [isize; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];
const ADPCM_IDX: [isize; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// Reference IMA-ADPCM encoder (header + nibbles) using the DS's decode
/// rules, so the decoder's output is predictable exactly.
fn adpcm_encode(pcm: &[isize], start_pcm: isize, start_index: isize) -> Vec<u8> {
    let tbl = &ADPCM_TBL;
    let idx = &ADPCM_IDX;
    let mut result = vec![(start_pcm & 0xFF) as u8, ((start_pcm >> 8) & 0xFF) as u8, start_index as u8, 0u8];
    let mut p = start_pcm;
    let mut x = start_index;
    let mut cur = 0u8;
    for (i, &target) in pcm.iter().enumerate() {
        // Pick the nibble whose decoded value lands closest (exhaustive, 16 tries).
        let mut best: isize = 0;
        let mut best_err = isize::MAX;
        let mut best_p: isize = 0;
        for n in 0..=15isize {
            let t = tbl[x as usize];
            let mut d = t >> 3;
            if (n & 1) != 0 {
                d += t >> 2;
            }
            if (n & 2) != 0 {
                d += t >> 1;
            }
            if (n & 4) != 0 {
                d += t;
            }
            let np = if (n & 8) == 0 { core::cmp::min(p + d, 0x7FFF) } else { core::cmp::max(p - d, -0x7FFF) };
            if (np - target).abs() < best_err {
                best_err = (np - target).abs();
                best = n;
                best_p = np;
            }
        }
        p = best_p;
        x = (x + idx[(best & 7) as usize]).clamp(0, 88);
        if (i & 1) == 0 {
            cur = best as u8;
        } else {
            result.push(cur | ((best << 4) as u8));
        }
    }
    result
}

/// Mirror decode for the expected values.
fn adpcm_decode(data: &[u8], count: isize) -> Vec<isize> {
    let tbl = &ADPCM_TBL;
    let idx = &ADPCM_IDX;
    let mut result: Vec<isize> = Vec::new();
    let mut p = ((data[0] as u16) | ((data[1] as u16) << 8)) as i16 as isize;
    let mut x = data[2] as isize;
    for i in 0..count {
        let b = data[(4 + i / 2) as usize];
        let n = (if (i & 1) == 0 { b & 0xF } else { b >> 4 }) as isize;
        let t = tbl[x as usize];
        let mut d = t >> 3;
        if (n & 1) != 0 {
            d += t >> 2;
        }
        if (n & 2) != 0 {
            d += t >> 1;
        }
        if (n & 4) != 0 {
            d += t;
        }
        p = if (n & 8) == 0 { core::cmp::min(p + d, 0x7FFF) } else { core::cmp::max(p - d, -0x7FFF) };
        x = (x + idx[(n & 7) as usize]).clamp(0, 88);
        result.push(p);
    }
    result
}

fn test_adpcm() {
    println!("IMA-ADPCM: 11-sample delay, decode, loop restores the loop-point state");
    // A 440-ish Hz sine over 8 words of nibbles (64 samples).
    let mut wave: Vec<isize> = Vec::new();
    for i in 0..64 {
        wave.push((12000.0 * (2.0 * std::f64::consts::PI * (i as f64) / 16.0).sin()).round() as isize);
    }
    let enc = adpcm_encode(&wave, 0, 56);
    check(enc.len() == 4 + 32, "encoded block is a header word + 8 data words", "");
    let mut bus = new_bus();
    for (i, &b) in enc.iter().enumerate() {
        bus.set_mem(0x400 + i as isize, b);
    }
    let dec = adpcm_decode(&enc, 64);
    let mut max_err: isize = 0;
    for i in 0..64usize {
        max_err = core::cmp::max(max_err, (dec[i] - wave[i]).abs());
    }
    check(max_err < 3000, "encoder tracks the sine", &format!("max err {}", max_err));
    let mut s = new_spu();
    master(&mut s, 127);
    // PNT = 5 words (header + 4 words: loop at sample 32), LEN = 4 words.
    play(&mut s, 5, ADPCM, LOOP, 0x400, P { pnt: 5, len: 4, pan: 0, ..P::default() });
    let o = run(&mut s, &mut bus, 10 + 64 + 64);
    check(o[9].0 == 0x200, "still silent at the 10th tick (11-sample delay)", "");
    let mut ok = true;
    let mut bad = String::new();
    for k in 0..64usize {
        let want = expect_out(dec[k], 127, 0, 127, false, 0);
        if o[10 + k].0 != want {
            ok = false;
            bad = format!("k={} got {} want {}", k, o[10 + k].0, want);
        }
    }
    check(ok, "64 decoded samples through the pipeline", &bad);
    ok = true;
    for k in 0..64usize {
        let want = expect_out(dec[32 + (k % 32)], 127, 0, 127, false, 0);
        if o[74 + k].0 != want {
            ok = false;
            bad = format!("k={} got {} want {}", k, o[74 + k].0, want);
        }
    }
    check(ok, "two loops replay samples 32..63 exactly (state restored)", &bad);
    // Direct: the channel's decoder state after a loop equals the saved state.
    check(
        s.ch[5].loop_pcm as isize == dec[31] && s.ch[5].loop_index >= 0,
        "loop state is the decoder state arriving at the loop start",
        &format!("{} vs {}", s.ch[5].loop_pcm, dec[31]),
    );
    write_wav("adpcm", take_samples(&mut s));
}

fn test_psg() {
    println!("PSG square duty (ch 8-13), noise LFSR (ch 14-15)");
    let mut bus = new_bus();
    for duty in 0u32..=7 {
        let mut s = new_spu();
        master(&mut s, 127);
        play(&mut s, 8, PSG, 0, 0, P { duty, pan: 127, ..P::default() });
        let o = run(&mut s, &mut bus, 16);
        let hi = expect_out(0x7FFF, 127, 127, 127, true, 0);
        let lo = expect_out(-0x7FFF, 127, 127, 127, true, 0);
        let mut pat = String::new();
        for k in 0..16usize {
            pat.push(if o[k].1 == hi {
                '-'
            } else if o[k].1 == lo {
                '_'
            } else {
                '?'
            });
        }
        let n = duty as isize;
        let mut want = String::new();
        for k in 0..16isize {
            want.push(if n != 7 && (k & 7) >= 7 - n { '-' } else { '_' });
        }
        check(pat == want, &format!("duty {} {}", duty, pat), &format!("want {}", want));
    }
    // PSG on a PCM-only channel is silent.
    let mut s0 = new_spu();
    master(&mut s0, 127);
    play(&mut s0, 2, PSG, 0, 0, P { duty: 3, ..P::default() });
    let z = run(&mut s0, &mut bus, 20);
    check(z[19] == (0x200, 0x200), "PSG mode on channel 2 is silent", "");
    // Square at a musical rate for the WAV: 440 Hz = sample rate 3520 Hz.
    let mut sw = new_spu();
    master(&mut sw, 64);
    play(
        &mut sw,
        9,
        PSG,
        0,
        0,
        P { tmr: 0x10000 - (16_756_991.0f64 / 3520.0).round() as isize, duty: 3, ..P::default() },
    );
    let _ = run(&mut sw, &mut bus, 32768);
    write_wav("psg_square_440", take_samples(&mut sw));
    // Noise: X=7FFFh; X>>=1, carry -> LOW and X^=6000h, else HIGH.
    let mut s = new_spu();
    master(&mut s, 127);
    play(&mut s, 14, PSG, 0, 0, P { pan: 127, ..P::default() });
    let o = run(&mut s, &mut bus, 200);
    let mut x: isize = 0x7FFF;
    let mut ok = true;
    for k in 0..200usize {
        let carry = (x & 1) != 0;
        x = x >> 1;
        let want: isize;
        if carry {
            x = x ^ 0x6000;
            want = expect_out(-0x7FFF, 127, 127, 127, true, 0);
        } else {
            want = expect_out(0x7FFF, 127, 127, 127, true, 0);
        }
        if o[k].1 != want {
            ok = false;
        }
    }
    check(ok, "200 noise samples follow the LFSR", "");
    let mut sn = new_spu();
    master(&mut sn, 64);
    play(&mut sn, 15, PSG, 0, 0, P { tmr: 0x10000 - 1024, ..P::default() });
    let _ = run(&mut sn, &mut bus, 32768);
    write_wav("noise", take_samples(&mut sn));
}

fn test_control() {
    println!("SOUNDCNT: master enable, output selectors, ch1/ch3 to mixer; SOUNDBIAS");
    let mut bus = new_bus();
    for i in 0..32isize {
        put16(&mut bus, 0x300 + i * 2, 0x4000);
    }
    let mut s = new_spu();
    play(&mut s, 0, PCM16, LOOP, 0x300, P { len: 8, pan: 0, ..P::default() });
    play(&mut s, 1, PCM16, LOOP, 0x300, P { len: 8, pan: 0, vol: 64, ..P::default() });
    let mut o = run(&mut s, &mut bus, 6);
    check(o[5] == (0x200, 0x200), "master disabled: bias only", "");
    wr(&mut s, 0x504, 0x180);
    o = run(&mut s, &mut bus, 1);
    check(o[0] == (0x180, 0x180), "SOUNDBIAS applies even when disabled", "");
    wr(&mut s, 0x504, 0x200);
    master(&mut s, 127);
    o = run(&mut s, &mut bus, 5);
    let a = expect_out(0x4000, 127, 0, 127, false, 0) - 0x200;
    let b = expect_out(0x4000, 64, 0, 127, false, 0) - 0x200;
    check(o[4].0 == 0x200 + a + b, "mixer sums ch0 + ch1", &format!("{} want {}", pair(o[4]), 0x200 + a + b));
    wr(&mut s, 0x500, 0x8000u32 | 127 | 0x1000);
    o = run(&mut s, &mut bus, 1);
    check(o[0].0 == 0x200 + a, "bit 12 takes ch1 out of the mixer", &pair(o[0]));
    wr(&mut s, 0x500, 0x8000u32 | 127 | 0x1000 | (1 << 8));
    o = run(&mut s, &mut bus, 1);
    check(o[0].0 == 0x200 + b, "left output from ch1 alone (bit 12 doesn't mute it there)", &pair(o[0]));
    wr(&mut s, 0x500, 0x8000u32 | 127 | (3 << 8));
    o = run(&mut s, &mut bus, 1);
    check(o[0].0 == 0x200 + b, "left = ch1 + ch3 (ch3 idle)", &pair(o[0]));
    // Full scale clips to 0..3FFh: 16 channels at max on one side.
    let mut f = new_spu();
    master(&mut f, 127);
    for i in 0..8isize {
        put16(&mut bus, 0x380 + i * 2, 0x7FFF);
    }
    for c in 0..16isize {
        play(&mut f, c, PCM16, LOOP, 0x380, P { len: 4, pan: 0, ..P::default() });
    }
    o = run(&mut f, &mut bus, 5);
    check(o[4].0 == 0x3FF, "sixteen full-scale channels clip at 3FFh", "");
    // Register readback masks.
    check(spu::read_reg(&f, 0x404) == 0 && spu::read_reg(&f, 0x408) == 0, "SAD/TMR read as zero (write-only)", "");
    wr(&mut f, 0x500, 0xFFFF_FFFFu32);
    check(
        spu::read_reg(&f, 0x500) == 0xBF7F,
        "SOUNDCNT unused bits read zero",
        &format!("{:08X}", spu::read_reg(&f, 0x500)),
    );
    wr(&mut f, 0x400, 0x7FFF_FFFFu32);
    check(
        spu::read_reg(&f, 0x400) == 0x7F7F_837Fu32,
        "SOUNDxCNT unused bits read zero",
        &format!("{:08X}", spu::read_reg(&f, 0x400)),
    );
}

fn test_capture() {
    println!("Capture: mixer to PCM16 / PCM8 memory, one-shot and loop, ch(a) source");
    let mut bus = new_bus();
    for i in 0..16isize {
        put16(&mut bus, 0x500 + i * 2, (i - 8) * 0x800);
    }
    let mut s = new_spu();
    master(&mut s, 127);
    // Channel 0 plays a 16-sample ramp at one sample per tick, panned hard left.
    play(&mut s, 0, PCM16, LOOP, 0x500, P { len: 8, pan: 0, ..P::default() });
    // Capture 0 (left mixer, PCM16, one-shot, 8 words = 16 samples) on ch1's
    // timer, same rate; ch1 itself stays silent.
    wr(&mut s, 0x418, RATE_TICK as u32);
    wr(&mut s, 0x510, RAM | 0x1000); // PORT: RAM (see the header)
    wr(&mut s, 0x514, 8);
    let _ = run(&mut s, &mut bus, 2); // ch0 inside its start delay
    wr(&mut s, 0x508, 0x80 | 0x04);
    let _ = run(&mut s, &mut bus, 20);
    let mut ok = true;
    let mut got: Vec<isize> = Vec::new();
    for k in 0..16isize {
        got.push(get16(&bus, 0x1000 + k * 2));
        if got[k as usize] != ((k - 8) * 0x800 * 128 * 128) >> 14 {
            ok = false;
        }
    }
    check(ok, "PCM16 capture of the left mixer is the ramp", &ints(&got));
    check((spu::read_reg(&s, 0x508) & 0x80) == 0, "one-shot capture clears its busy bit", "");
    check(get16(&bus, 0x1020) == 0, "stops at SNDCAP0LEN", "");
    // PCM8, looping, from channel 2 (capture 1, bit 1), ch3 timer at half rate.
    let mut s2 = new_spu();
    master(&mut s2, 127);
    play(&mut s2, 2, PCM16, LOOP, 0x500, P { len: 8, pan: 64, tmr: 0x10000 - 1024, ..P::default() });
    wr(&mut s2, 0x438, (0x10000 - 1024) as u32);
    wr(&mut s2, 0x518, RAM | 0x2000); // PORT: RAM (see the header)
    wr(&mut s2, 0x51C, 1); // 1 word = 4 PCM8 samples, looped
    let _ = run(&mut s2, &mut bus, 6); // ch2 delay = 6 ticks at half rate
    wr(&mut s2, 0x508, (0x80 | 0x08 | 0x02) << 8);
    let _ = run(&mut s2, &mut bus, 2 * 8);
    let mut b8: Vec<isize> = Vec::new();
    for k in 0..4isize {
        b8.push(bus.mem(0x2000 + k) as i8 as isize);
    }
    // The first capture lands on ch2's next sample (1); eight samples into a
    // one-word loop leave the second word, samples 5..8, in place.
    let want8: Vec<isize> = vec![(5 - 8) * 8, (6 - 8) * 8, (7 - 8) * 8, (8 - 8) * 8];
    check(
        b8 == want8,
        "PCM8 looped capture of channel 2 wraps at SNDCAP1LEN",
        &format!("{} want {}", ints(&b8), ints(&want8)),
    );
    check(bus.mem(0x2004) == 0, "nothing past the loop", "");
}

fn test_fifo() {
    println!("Channel FIFO: sample words are read ahead of playback");
    let mut bus = new_bus();
    for i in 0..64isize {
        put16(&mut bus, 0x600 + i * 2, 0x1000 + i);
    }
    let mut s = new_spu();
    master(&mut s, 127);
    play(&mut s, 0, PCM16, ONESHOT, 0x600, P { len: 32, pan: 0, ..P::default() }); // 64 samples
    let _ = run(&mut s, &mut bus, 3 + 10); // delay, then samples 0..9 played
    // Samples 10..(2 * FIFO_WORDS + 9) are already in the FIFO; later ones not.
    for i in 0..64isize {
        put16(&mut bus, 0x600 + i * 2, -0x1000);
    }
    let o = run(&mut s, &mut bus, 40);
    let old_v = expect_out(0x1000 + 10, 127, 0, 127, false, 0);
    let new_v = expect_out(-0x1000, 127, 0, 127, false, 0);
    check(o[0].0 == old_v, "the next sample comes from the FIFO (old data)", &pair(o[0]));
    let mut first_new: isize = -1;
    for k in 0..40usize {
        if o[k].0 == new_v {
            first_new = k as isize;
            break;
        }
    }
    // Sample 10 was playing (word 5); words 5..12 (samples 10..25) were
    // already read, so o[0] = sample 11 and new data starts at sample 26.
    check(
        first_new == 2 * FIFO_WORDS as isize - 1,
        "new data is heard once the FIFO has moved past it",
        &format!("first new sample at +{}", first_new),
    );
    // Capture loop-back: ch1 replays the buffer capture 0 writes into, both
    // on ch1's timer, so it hears what was captured one loop earlier.
    let mut b2 = new_bus();
    for i in 0..64isize {
        put16(&mut b2, 0x700 + i * 2, if i < 8 { 0x2000 } else { 0 });
    }
    let mut s2 = new_spu();
    master(&mut s2, 127);
    wr(&mut s2, 0x414, RAM | 0x3000); // ch1 SAD = capture buffer (PORT: RAM)
    wr(&mut s2, 0x418, RATE_TICK as u32);
    wr(&mut s2, 0x41C, 32); // 32 words = 64 samples
    wr(&mut s2, 0x510, RAM | 0x3000); // PORT: RAM (see the header)
    wr(&mut s2, 0x514, 32);
    wr(&mut s2, 0x508, 0x80); // capture 0: left mixer, loop, PCM16
    wr(&mut s2, 0x410, 64u32 | (1u32 << 27) | (1u32 << 29) | 0x8000_0000u32); // vol 64, pan 0, loop
    play(&mut s2, 0, PCM16, ONESHOT, 0x700, P { len: 32, pan: 0, ..P::default() }); // 8-sample burst, centre-left
    let e = run(&mut s2, &mut b2, 3 + 64 * 3);
    let mut bursts: Vec<isize> = Vec::new();
    for k in 1..e.len() {
        if e[k].0 != 0x200 && e[k - 1].0 == 0x200 {
            bursts.push(k as isize);
        }
    }
    // Capture stores sample j at tick j + 1, ch1 plays it at tick j + 3 one
    // loop later: buffer + 2 samples (the reference run in docs/dev/oracles.md gives the same 4194 output
    // samples for snd_suite's 4096-sample loop).
    check(
        bursts.len() >= 3 && bursts[1] - bursts[0] == 66 && bursts[2] - bursts[1] == 66,
        "echoes repeat every buffer length + 2 samples",
        &ints(&bursts),
    );
}

fn test_repeat_modes() {
    println!("Repeat modes 0 (manual) and 3 (prohibited)");
    let mut bus = new_bus();
    for i in 0..8isize {
        put16(&mut bus, 0x800 + i * 2, 0x1000);
    }
    for i in 8..32isize {
        put16(&mut bus, 0x800 + i * 2, 0x3000); // past PNT + LEN
    }
    let mut s = new_spu();
    master(&mut s, 127);
    play(&mut s, 0, PCM16, 0, 0x800, P { pnt: 2, len: 2, pan: 0, ..P::default() }); // 8 samples
    let o = run(&mut s, &mut bus, 3 + 8 + 8);
    check(
        o[3 + 8].0 == expect_out(0x3000, 127, 0, 127, false, 0),
        "mode 0 plays on past PNT+LEN into the following memory",
        &pair(o[3 + 8]),
    );
    check((spu::read_reg(&s, 0x400) & 0x8000_0000u32) != 0, "mode 0 stays busy", "");
    let mut s3 = new_spu();
    master(&mut s3, 127);
    play(&mut s3, 0, PCM16, 3, 0x800, P { pnt: 2, len: 2, pan: 0, ..P::default() });
    let p = run(&mut s3, &mut bus, 3 + 8 + 4);
    check(p[3 + 8].0 == expect_out(0x1000, 127, 0, 127, false, 0), "mode 3 loops like mode 1", &pair(p[3 + 8]));
}

fn test_machine() {
    println!("Machine: evSpuSample runs once per 2048 master cycles");
    let dir = std::env::var("DINGBAT_NDS_ROMS")
        .unwrap_or_else(|_| format!("{}/.cache/dingbat-nds/roms", std::env::var("HOME").unwrap_or_default()));
    let path = format!("{}/fb_both.nds", dir);
    // PORT: Nim's readFile raises on a missing ROM; here it panics.
    let rom = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {}", path, e));
    let mut n = nds::new_nds(rom, Vec::new(), Vec::new(), Vec::new(), false, nbDirect);
    nds::run_frame(&mut n);
    clear_samples(&mut n.spu);
    for _ in 0..30 {
        nds::run_frame(&mut n);
    }
    let frames = sample_count(&n.spu);
    let want = 30.0 * (FRAME_CYCLES as f64) / (SPU_TICK_CYCLES as f64);
    check(
        ((frames as f64) - want).abs() <= 2.0,
        "30 frames give 547.06 samples each",
        &format!("{} vs {}", frames, nim_float(want)),
    );
    check(n.spu.samples.len() > 0 && n.spu.samples[0] == 0f32, "idle output is silence", "");
}

/// Nim `$` of a float (shortest round-trip form, ".0" on whole numbers).
fn nim_float(v: f64) -> String {
    let s = format!("{}", v);
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("NaN") { s } else { format!("{}.0", s) }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for (i, a) in args.iter().enumerate() {
        if a == "--wav" && i + 1 < args.len() {
            wav_dir.with(|d| *d.borrow_mut() = args[i + 1].clone());
        }
    }
    test_pcm8_ramp();
    test_pcm16_loop();
    test_adpcm();
    test_psg();
    test_control();
    test_capture();
    test_fifo();
    test_repeat_modes();
    test_machine();
    let f = failures.with(|f| f.get());
    if f > 0 {
        println!("{} failure(s)", f);
        std::process::exit(1);
    }
    println!("all passed");
}
