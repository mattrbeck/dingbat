//! The state soak's shared part: tests/state_soak_test.nim built with
//! -d:soak_lib, which state_hygiene_test and silent_audio_test `include`.
//! The soak itself (`soak`, the cases) is in bin/state_soak_test.rs.
//!
//! Every input is a pure function of the seed (see the Nim header).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use dingbat_core::common::serialize::StateError;
use dingbat_core::gb;
use dingbat_core::gba;

pub const RomFrames: isize = 150; // per committed ROM
pub const RandomFrames: isize = 1200; // per random-program case
pub const RewindMin: isize = 25; // frames between rewinds: RewindMin + rand(RewindSpan)
pub const RewindSpan: isize = 60;
pub const RewindMaxDepth: isize = 20; // snapshots undone per rewind: 1 + rand(RewindMaxDepth)

/// Committed ROMs whose replay is known to diverge, and why. Every other
/// committed ROM must replay bit for bit.
pub const KnownReplay: [(&str, &str); 0] = [];

thread_local! {
    static FAILURES: Cell<isize> = const { Cell::new(0) };
    static ONLY: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn failures() -> isize {
    FAILURES.with(|f| f.get())
}

pub fn set_only(s: &str) {
    ONLY.with_borrow_mut(|o| *o = s.to_string());
}

/// Known core issues fail instead of being reported.
pub fn strict() -> bool {
    std::env::var_os("DINGBAT_SOAK_STRICT").is_some()
}

pub fn fail(msg: &str) {
    println!("  [FAIL] {}", msg);
    FAILURES.with(|f| f.set(f.get() + 1));
}

// ---- deterministic PRNG (splitmix64): independent of std/random's version --

#[derive(Clone, Copy, Default)]
pub struct Rng {
    pub s: u64,
}

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.s += 0x9E3779B97F4A7C15u64;
        let mut z = self.s;
        z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9u64;
        z = (z ^ (z >> 27)) * 0x94D049BB133111EBu64;
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: isize) -> isize {
        (self.next() % (n.max(1) as u64)) as isize
    }
    pub fn chance(&mut self, pct: isize) -> bool {
        self.below(100) < pct
    }
    pub fn byte8(&mut self) -> u8 {
        (self.next() & 0xFF) as u8
    }
    pub fn half16(&mut self) -> u16 {
        (self.next() & 0xFFFF) as u16
    }
    pub fn word32(&mut self) -> u32 {
        (self.next() & 0xFFFF_FFFFu64) as u32
    }
}

/// The harness's per-frame poke stream: a function of (seed, frame) only,
/// so a replay after a rewind pokes exactly what the live run poked.
pub fn mix(seed: u64, frame: isize) -> Rng {
    let mut r = Rng { s: seed ^ ((frame as u64) * 0xD1B54A32D192ED03u64) };
    let _ = r.next();
    r
}

/// Where two payloads differ: first offset, bytes differing, lengths.
pub fn diff_note(a: &[u8], b: &[u8]) -> String {
    let mut first: isize = -1;
    let mut n = 0;
    for i in 0..a.len().min(b.len()) {
        if a[i] != b[i] {
            if first < 0 {
                first = i as isize;
            }
            n += 1;
        }
    }
    format!("first difference at byte {} of {} vs {}, {} bytes differ", first, a.len(), b.len(), n)
}

pub fn fnv(s: &[u8]) -> u64 {
    let mut result = 0xcbf29ce484222325u64;
    for &c in s {
        result = (result ^ (c as u64)) * 0x100000001b3u64;
    }
    result
}

// ---- the two cores, as the soak drives them ---------------------------------

// PORT: Nim calls step_frame / state_payload / apply_state_payload on a
// generic T; here a trait the two machines implement.
pub trait SoakCore {
    fn step_frame(&mut self);
    fn state_payload(&mut self) -> Vec<u8>;
    fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError>;
}

impl SoakCore for gb::Gb {
    fn step_frame(&mut self) {
        gb::step_frame(self)
    }
    fn state_payload(&mut self) -> Vec<u8> {
        gb::state_payload(self)
    }
    fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        gb::apply_state_payload(self, payload)
    }
}

impl SoakCore for gba::Gba {
    fn step_frame(&mut self) {
        gba::step_frame(self)
    }
    fn state_payload(&mut self) -> Vec<u8> {
        gba::state_payload(self)
    }
    fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        gba::apply_state_payload(self, payload)
    }
}

pub type Poke<T> = Option<fn(&mut T, u64, isize)>;

// ---- GB: register values ---------------------------------------------------

/// One (FF00+lo, value) store to an APU / timer / PPU register (and, for
/// the program, IE/IF and the CGB banks). Values lean towards "on" so the
/// channels, timer and LCD mostly run.
pub fn gb_reg_write(r: &mut Rng, cgb: bool, harness: bool) -> (u8, u8) {
    let pick = r.below(100);
    if pick < 22 {
        // Channel 4, the fc686286c register set: NR43 rewritten while it runs.
        let lo = (0x20 + r.below(4)) as u8;
        let mut v = r.byte8();
        match lo {
            0x21 => {
                if r.chance(85) {
                    v = v | 0x10; // DAC on
                }
            }
            0x23 => {
                v = v & 0x3F;
                if r.chance(60) {
                    v = v | 0x80; // trigger
                }
                if r.chance(25) {
                    v = v | 0x40; // length enable
                }
            }
            _ => {}
        }
        return (lo, v);
    }
    if pick < 48 {
        const regs: [isize; 14] = [0x10, 0x11, 0x12, 0x13, 0x14, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E];
        let lo = regs[r.below(regs.len() as isize) as usize] as u8;
        let mut v = r.byte8();
        match lo {
            0x12 | 0x17 => {
                if r.chance(85) {
                    v = v | 0x10;
                }
            }
            0x1A => v = if r.chance(80) { 0x80u8 } else { 0u8 },
            0x14 | 0x19 | 0x1E => {
                v = v & 0x47;
                if r.chance(55) {
                    v = v | 0x80;
                }
                if r.chance(25) {
                    v = v | 0x40;
                }
            }
            _ => {}
        }
        return (lo, v);
    }
    if pick < 53 {
        let lo = (0x24 + r.below(3)) as u8;
        let mut v = r.byte8();
        if lo == 0x26 {
            v = if r.chance(92) { 0x80u8 } else { 0u8 };
        }
        return (lo, v);
    }
    if pick < 58 {
        return ((0x30 + r.below(16)) as u8, r.byte8()); // wave RAM
    }
    if pick < 72 {
        let lo = (0x04 + r.below(4)) as u8;
        let mut v = r.byte8();
        if lo == 0x07 {
            if r.chance(70) {
                v = v | 0x04; // TAC enable
            }
        }
        return (lo, v);
    }
    if pick < 93 || harness {
        let mut regs: Vec<isize> = vec![0x40, 0x41, 0x42, 0x43, 0x45, 0x47, 0x48, 0x49, 0x4A, 0x4B];
        if cgb {
            regs.extend_from_slice(&[0x4F, 0x68, 0x69, 0x6A, 0x6B, 0x70]);
        }
        let lo = regs[r.below(regs.len() as isize) as usize] as u8;
        let mut v = r.byte8();
        match lo {
            0x40 => {
                if r.chance(90) {
                    v = v | 0x80;
                }
            }
            0x45 => v = r.below(154) as u8,
            _ => {}
        }
        return (lo, v);
    }
    let lo = if r.chance(50) { 0xFFu8 } else { 0x0Fu8 }; // IE / IF
    (lo, r.byte8() & 0x1F)
}

/// At the frame boundary, straight after gb_rebase: 0-3 register stores,
/// applied as the cheat engine applies its RAM writes.
pub fn gb_harness_poke(gb: &mut gb::Gb, seed: u64, frame: isize) {
    let mut r = mix(seed, frame);
    if r.chance(45) {
        return;
    }
    for _ in 0..1 + r.below(3) {
        let (lo, v) = gb_reg_write(&mut r, gb.cgb_enabled, true);
        gb::write_byte(gb, 0xFF00 + lo as isize, v);
    }
    gb::mem_flush_deferred(gb);
}

// ---- GB: the random program -------------------------------------------------

/// A 32 KB ROM-only cart: vectors hold RETI, the entry copies an OAM-DMA
/// routine into HRAM, then straight-line clusters of register stores, each
/// followed by a delay loop, and a jump back to the first cluster.
pub fn gb_program(seed: u64, cgb: bool) -> Vec<u8> {
    let mut r = Rng { s: seed };
    let mut rom = vec![0u8; 0x8000];
    let mut pc: isize = 0;
    macro_rules! emit {
        ($($b:expr),* $(,)?) => {{
            let bs: &[isize] = &[$(($b) as isize),*];
            for &b in bs {
                rom[pc as usize] = (b & 0xFF) as u8;
                pc += 1;
            }
        }};
    }
    for v in [0x40, 0x48, 0x50, 0x58, 0x60] {
        rom[v] = 0xD9; // reti
    }
    pc = 0x100;
    emit!(0x00, 0xC3, 0x50, 0x01); // nop; jp $0150
    rom[0x143] = if cgb { 0x80 } else { 0x00 };
    pc = 0x150;
    emit!(0xF3, 0x31, 0xFE, 0xFF); // di; ld sp, $FFFE
    // HRAM $FF80: ldh ($46),a; ld a,$28; dec a; jr nz,-3; ret
    const dma: [isize; 8] = [0xE0, 0x46, 0x3E, 0x28, 0x3D, 0x20, 0xFD, 0xC9];
    for (i, &b) in dma.iter().enumerate() {
        emit!(0x3E, b, 0xE0, 0x80 + i as isize);
    }
    let loop_start = pc;
    while pc < 0x7F00 {
        let kind = r.below(100);
        if kind < 4 {
            emit!(0xF3, 0x3E, r.below(0xE0), 0xCD, 0x80, 0xFF); // di; ld a,src; call $FF80
        } else if kind < 9 {
            emit!(if r.chance(60) { 0xFB } else { 0xF3 }); // ei / di
        } else if kind < 11 {
            // Halt until V-blank: IE has bit 0, the LCD is on, IME is set.
            emit!(0x3E, ((r.byte8() & 0x1F) as isize) | 1, 0xE0, 0xFF);
            emit!(0x3E, (r.byte8() as isize) | 0x80, 0xE0, 0x40);
            emit!(0xFB, 0x76, 0x00);
        } else if cgb && kind < 14 {
            // HDMA: source, VRAM destination, then mode/length (bit 7 = H-blank).
            emit!(0x3E, r.below(0xE0), 0xE0, 0x51);
            emit!(0x3E, (r.byte8() & 0xF0) as isize, 0xE0, 0x52);
            emit!(0x3E, r.below(0x20), 0xE0, 0x53);
            emit!(0x3E, (r.byte8() & 0xF0) as isize, 0xE0, 0x54);
            emit!(0x3E, (r.byte8() as isize) & (if r.chance(60) { 0xFF } else { 0x0F }), 0xE0, 0x55);
        } else if cgb && kind < 15 {
            emit!(0x3E, 0x01, 0xE0, 0x4D, 0x10, 0x00); // KEY1 = 1; stop: switch speed
        } else {
            for _ in 0..1 + r.below(6) {
                let (lo, v) = gb_reg_write(&mut r, cgb, false);
                emit!(0x3E, v as isize, 0xE0, lo as isize);
            }
        }
        // Delay: ld bc,n; dec bc; ld a,b; or c; jr nz,-5 (7 M-cycles a pass,
        // ~2500 passes a frame at single speed).
        let n = if r.chance(55) { 1 + r.below(400) } else { 400 + r.below(6000) };
        emit!(0x01, n & 0xFF, n >> 8, 0x0B, 0x78, 0xB1, 0x20, 0xFB);
    }
    emit!(0xC3, loop_start & 0xFF, loop_start >> 8);
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - (rom[a] as isize) - 1;
    }
    rom[0x14D] = (sum & 0xFF) as u8;
    rom
}

// ---- GBA: register values ---------------------------------------------------

#[derive(Clone, Copy, Default)]
pub struct GbaStore {
    pub off: u32, // offset from 0x04000000
    pub val: u32,
    pub width: isize, // 2 or 4
}

/// One store to a sound / timer / PPU register (no DMA, no interrupts: the
/// harness pokes these at the frame boundary too).
pub fn gba_reg_write(r: &mut Rng) -> GbaStore {
    let pick = r.below(100);
    if pick < 45 {
        const regs: [isize; 14] = [0x60, 0x62, 0x64, 0x68, 0x6C, 0x70, 0x72, 0x74, 0x78, 0x7C, 0x80, 0x82, 0x84, 0x88];
        let off = regs[r.below(regs.len() as isize) as usize] as u32;
        let mut v = r.half16() as u32;
        match off {
            0x64 | 0x6C | 0x74 | 0x7C => {
                v = v & 0x47FF;
                if r.chance(55) {
                    v = v | 0x8000; // trigger
                }
            }
            0x84 => v = if r.chance(92) { 0x80u32 } else { 0u32 },
            0x70 => v = v & 0xE0,
            _ => {}
        }
        return GbaStore { off, val: v, width: 2 };
    }
    if pick < 52 {
        return GbaStore { off: 0x90u32 + 2u32 * (r.below(8) as u32), val: r.half16() as u32, width: 2 };
    }
    if pick < 58 {
        return GbaStore { off: 0xA0u32 + 4u32 * (r.below(2) as u32), val: r.word32(), width: 4 };
    }
    if pick < 75 {
        let t = (r.below(4) as u32) * 4;
        if r.chance(40) {
            return GbaStore { off: 0x100 + t, val: r.half16() as u32, width: 2 };
        }
        let mut v = (r.byte8() as u32) & 0xC7;
        if r.chance(75) {
            v = v | 0x80; // enable
        }
        return GbaStore { off: 0x102 + t, val: v, width: 2 };
    }
    const ppu: [isize; 37] = [
        0x00, 0x02, 0x04, 0x08, 0x0A, 0x0C, 0x0E, 0x10, 0x12, 0x14, 0x16, 0x18, 0x1A, 0x1C, 0x1E, 0x20, 0x22, 0x24,
        0x26, 0x28, 0x2C, 0x30, 0x32, 0x34, 0x36, 0x38, 0x3C, 0x40, 0x42, 0x44, 0x46, 0x48, 0x4A, 0x4C, 0x50, 0x52,
        0x54,
    ];
    let off = ppu[r.below(ppu.len() as isize) as usize] as u32;
    let mut v = r.half16() as u32;
    if off == 0x00 && r.chance(90) {
        v = v & !0x80u32; // mostly not forced blank
    }
    if off == 0x04 {
        v = (v & 0xFF38) | (if r.chance(50) { 0x08u32 } else { 0u32 });
    }
    GbaStore { off, val: v, width: 2 }
}

pub fn gba_harness_poke(gba: &mut gba::Gba, seed: u64, frame: isize) {
    let mut r = mix(seed, frame);
    if r.chance(45) {
        return;
    }
    for _ in 0..1 + r.below(3) {
        let s = gba_reg_write(&mut r);
        if s.width == 4 {
            gba::write_word_internal(gba, 0x04000000u32 + s.off, s.val);
        } else {
            gba::write_half_internal(gba, 0x04000000u32 + s.off, s.val as u16);
        }
    }
}

// ---- GBA: the random program (ARM) ------------------------------------------

fn words_le(code: &[u32]) -> Vec<u8> {
    let mut result = vec![0u8; code.len() * 4];
    for (i, &w) in code.iter().enumerate() {
        for b in 0..=3 {
            result[i * 4 + b] = ((w >> (8 * b)) & 0xFF) as u8;
        }
    }
    result
}

fn mov_imm(code: &mut Vec<u32>, rd: isize, imm8: u32, rot: u32) {
    code.push(0xE3A00000u32 | ((rd as u32) << 12) | (rot << 8) | imm8);
}
fn orr_imm(code: &mut Vec<u32>, rd: isize, rn: isize, imm8: u32, rot: u32) {
    code.push(0xE3800000u32 | ((rn as u32) << 16) | ((rd as u32) << 12) | (rot << 8) | imm8);
}
fn add_imm(code: &mut Vec<u32>, rd: isize, rn: isize, imm8: u32, rot: u32) {
    code.push(0xE2800000u32 | ((rn as u32) << 16) | ((rd as u32) << 12) | (rot << 8) | imm8);
}
fn load(code: &mut Vec<u32>, rd: isize, v: u32) {
    mov_imm(code, rd, v & 0xFF, 0);
    if ((v >> 8) & 0xFF) != 0 {
        orr_imm(code, rd, rd, (v >> 8) & 0xFF, 12);
    }
    if ((v >> 16) & 0xFF) != 0 {
        orr_imm(code, rd, rd, (v >> 16) & 0xFF, 8);
    }
    if ((v >> 24) & 0xFF) != 0 {
        orr_imm(code, rd, rd, (v >> 24) & 0xFF, 4);
    }
}
fn strh(code: &mut Vec<u32>, rd: isize, rn: isize, off: u32) {
    code.push(0xE1C000B0u32 | ((rn as u32) << 16) | ((rd as u32) << 12) | ((off >> 4) << 8) | (off & 0xF));
}
fn str_(code: &mut Vec<u32>, rd: isize, rn: isize, off: u32) {
    code.push(0xE5800000u32 | ((rn as u32) << 16) | ((rd as u32) << 12) | off);
}
fn store(code: &mut Vec<u32>, s: GbaStore) {
    // r4/r6/r7 cover offsets 0x000-0x0FF / 0x100-0x1FF / 0x200-0x2FF
    let base = if s.off >= 0x200 {
        7
    } else if s.off >= 0x100 {
        6
    } else {
        4
    };
    let off = s.off & 0xFF;
    load(code, 5, s.val);
    if s.width == 4 {
        str_(code, 5, base, off);
    } else {
        strh(code, 5, base, off);
    }
}

/// ARM code from 0x08000000: an IRQ handler that acknowledges IF and sets
/// the BIOS wait flags, then clusters of register stores (r4 = 0x04000000,
/// r6 = +0x100, r7 = +0x200, value in r5) and DMA programs (address in r9),
/// VBlankIntrWait now and then, delay loops (r8) between clusters.
pub fn gba_program(seed: u64) -> Vec<u8> {
    let mut r = Rng { s: seed };
    let mut code: Vec<u32> = Vec::new();
    let code = &mut code;

    // 0x08000000: b init (the handler sits right after it)
    code.push(0xEA000000u32 | 11); // skip the 12-word handler
    let handler = (code.len() * 4) as u32;
    mov_imm(code, 0, 4, 4); // r0 = 0x04000000
    add_imm(code, 0, 0, 2, 12); // r0 += 0x200
    code.push(0xE5901000u32); // ldr r1, [r0]  (IE | IF << 16)
    code.push(0xE0011821u32); // and r1, r1, r1, lsr #16
    code.push(0xE1C010B2u32); // strh r1, [r0, #2]  (ack IF)
    mov_imm(code, 2, 3, 4); // r2 = 0x03000000
    orr_imm(code, 2, 2, 0x7F, 12); // r2 |= 0x7F00
    orr_imm(code, 2, 2, 0xF8, 0); // r2 |= 0xF8  -> 0x03007FF8
    code.push(0xE1D230B0u32); // ldrh r3, [r2]
    code.push(0xE1833001u32); // orr r3, r3, r1
    code.push(0xE1C230B0u32); // strh r3, [r2]
    code.push(0xE12FFF1Eu32); // bx lr
    assert!(code.len() == 13);
    // init
    mov_imm(code, 4, 4, 4); // r4 = 0x04000000
    add_imm(code, 6, 4, 1, 12); // r6 = r4 + 0x100
    add_imm(code, 7, 4, 2, 12); // r7 = r4 + 0x200
    load(code, 0, 0x08000000u32 + handler);
    load(code, 1, 0x03007FFCu32);
    str_(code, 0, 1, 0); // user IRQ handler
    let loop_start = code.len();
    while code.len() * 4 < 0x30000 {
        let kind = r.below(100);
        if kind < 14 {
            // One DMA channel, enable last. Destinations stay out of IWRAM (the
            // handler pointer and the stacks live there) and away from region ends.
            let ch = r.below(4) as u32;
            let base = 0xB0u32 + 12 * ch;
            let src: u32;
            match r.below(5) {
                0 => src = 0x08000000u32 + ((r.below(0x30000) as u32) & !3u32),
                1 => src = 0x02000000u32 + ((r.below(0x3F000) as u32) & !3u32),
                2 => src = 0x03000000u32 + ((r.below(0x7000) as u32) & !3u32),
                3 => src = 0x06000000u32 + ((r.below(0x17000) as u32) & !3u32),
                _ => src = 0x04000000u32 + ((r.below(0x60) as u32) & !3u32),
            }
            let mut timing = r.below(4) as u32;
            let lim = if r.chance(70) { 0x40 } else { 0x400 };
            let mut count = (1 + r.below(lim)) as u32;
            let dst: u32;
            let mut ctl = (r.half16() as u32) & 0x07E0; // dst/src ctrl, repeat, 32-bit
            if (ctl & 0x0180) == 0x0180 {
                ctl = ctl & !0x0100u32; // src ctrl 3 is prohibited
            }
            if timing == 3 && (ch == 1 || ch == 2) {
                dst = 0x040000A0u32 + 4 * (r.below(2) as u32); // sound FIFO
                ctl = (ctl | 0x0600) & !0x0060u32; // repeat, 32-bit, dest ignored
                count = 4;
            } else {
                if timing == 3 && ch == 0 {
                    timing = r.below(3) as u32;
                }
                match r.below(4) {
                    0 => dst = 0x02010000u32 + ((r.below(0x20000) as u32) & !3u32),
                    1 => dst = 0x06004000u32 + ((r.below(0x10000) as u32) & !3u32),
                    2 => {
                        dst = 0x05000100u32 + ((r.below(0x200) as u32) & !3u32);
                        count = count.min(0x40);
                    }
                    _ => {
                        dst = 0x07000100u32 + ((r.below(0x200) as u32) & !3u32);
                        count = count.min(0x40);
                    }
                }
            }
            ctl = ctl | (timing << 12);
            if r.chance(30) {
                ctl = ctl | 0x4000; // IRQ at the end
            }
            if r.chance(85) {
                ctl = ctl | 0x8000; // enable
            }
            load(code, 9, 0x04000000u32 + base);
            load(code, 5, src);
            str_(code, 5, 9, 0);
            load(code, 5, dst);
            str_(code, 5, 9, 4);
            load(code, 5, count);
            strh(code, 5, 9, 8);
            load(code, 5, ctl);
            strh(code, 5, 9, 10);
        } else if kind < 20 {
            // Interrupt enables and IME; IF write-1-to-clear
            store(code, GbaStore { off: 0x200, val: (r.half16() as u32) & 0x3FFF, width: 2 });
            if r.chance(50) {
                store(code, GbaStore { off: 0x208, val: r.below(2) as u32, width: 2 });
            }
            if r.chance(30) {
                store(code, GbaStore { off: 0x202, val: r.half16() as u32, width: 2 });
            }
        } else if kind < 22 {
            store(code, GbaStore { off: 0x204, val: (r.half16() as u32) & 0x5FFF, width: 2 }); // WAITCNT
        } else if kind < 25 {
            // VBlankIntrWait: IE has V-blank, DISPSTAT asks for it
            store(code, GbaStore { off: 0x200, val: ((r.half16() as u32) & 0x3FFF) | 1, width: 2 });
            store(code, GbaStore { off: 0x04, val: ((r.half16() as u32) & 0xFF38) | 8, width: 2 });
            code.push(0xEF050000u32); // swi 0x05
        } else {
            for _ in 0..1 + r.below(6) {
                let s = gba_reg_write(&mut r);
                store(code, s);
            }
        }
        // Delay: r8 = n; subs r8, r8, #1; bne -1
        let n = if r.chance(55) { (1 + r.below(1500)) as u32 } else { (1500 + r.below(40000)) as u32 };
        load(code, 8, n);
        code.push(0xE2588001u32); // subs r8, r8, #1
        code.push(0x1AFFFFFDu32); // bne (back one)
    }
    let back = (loop_start as i32) - (code.len() as i32) - 2;
    code.push(0xEA000000u32 | ((back as u32) & 0xFFFFFF));
    words_le(code)
}

/// The short `load` the long-H-blank and shift-0 programs use: one MOV and
/// an ORR per non-zero upper byte.
pub fn load_short(code: &mut Vec<u32>, rd: isize, v: u32) {
    code.push(0xE3A00000u32 | ((rd as u32) << 12) | (v & 0xFF));
    for (sh, rot) in [(8u32, 12u32), (16u32, 8u32), (24u32, 4u32)] {
        if ((v >> sh) & 0xFF) != 0 {
            code.push(0xE3800000u32 | ((rd as u32) << 16) | ((rd as u32) << 12) | (rot << 8) | ((v >> sh) & 0xFF));
        }
    }
}

/// ARM from 0x08000000: DMA1 on H-blank, repeating, interrupt at the end,
/// `units` halfwords EWRAM -> VRAM (4 cycles a halfword; the destination
/// reloads), then a counting loop (a waitloop would be skipped rather than
/// stalled). At 440 a burst is ~1.4 lines; the request on a line where a
/// burst is still running is lost (HDMA_DROP_BUSY).
pub fn gba_long_hblank_program(units: isize) -> Vec<u8> {
    let mut code: Vec<u32> = Vec::new();
    load_short(&mut code, 9, 0x040000BCu32); // DMA1SAD
    load_short(&mut code, 5, 0x02000000u32);
    code.push(0xE5895000u32); // str r5, [r9]
    load_short(&mut code, 5, 0x06000000u32);
    code.push(0xE5895004u32); // str r5, [r9, #4]
    load_short(&mut code, 5, units as u32);
    code.push(0xE1C950B8u32); // strh r5, [r9, #8]
    load_short(&mut code, 5, 0xE260u32);
    code.push(0xE1C950BAu32); // strh r5, [r9, #10]
    code.push(0xE2800001u32); // loop: add r0, r0, #1
    code.push(0xEAFFFFFDu32); // b loop
    words_le(&code)
}

// ---- shared case plumbing ----------------------------------------------------

/// A known core issue (see the Nim header): reported, and a failure only
/// under DINGBAT_SOAK_STRICT=1.
pub fn known(label: &str, what: &str) {
    if strict() {
        fail(&format!("{}: {}", label, what));
    } else {
        println!("  [KNOWN] {}: {}", label, what);
    }
}

pub fn wanted(label: &str) -> bool {
    ONLY.with_borrow(|only| only.len() == 0 || label.contains(only.as_str()))
}

pub fn gb_maker(path: &str) -> impl Fn() -> Box<gb::Gb> {
    let path = path.to_string();
    move || {
        let mut result = gb::new_gb("", &path, true, false, false, false).expect("new_gb");
        gb::post_init(&mut result);
        result
    }
}

pub fn gba_maker(path: &str) -> impl Fn() -> Box<gba::Gba> {
    let path = path.to_string();
    move || {
        let mut result = gba::new_gba("", &path, false, true, false).expect("new_gba");
        gba::post_init(&mut result).expect("post_init");
        result
    }
}

/// Why a committed ROM's replay is known to diverge; "" = it must match.
pub fn known_replay(rel: &str) -> &'static str {
    for (name, why) in KnownReplay {
        if rel == name {
            return why;
        }
    }
    ""
}

/// tests/roms beside the Nim sources (Nim: currentSourcePath().parentDir / "roms").
pub fn roms_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/roms")
}

/// Nim's walkDirRec (files only, symlinks neither yielded nor followed):
/// each directory's files in read order, then its subdirectories, last
/// found first.
pub fn walk_dir_rec(dir: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut stack: Vec<PathBuf> = vec![PathBuf::new()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(dir.join(&d)) else { continue };
        for ent in rd.flatten() {
            let Ok(ft) = ent.file_type() else { continue };
            let rel = d.join(ent.file_name());
            if ft.is_file() {
                result.push(dir.join(&rel));
            } else if ft.is_dir() {
                stack.push(rel);
            }
        }
    }
    result
}

/// Every committed ROM (.gb, .gbc, .gba) under tests/roms, as
/// (path, path relative to tests/roms with '/' separators).
pub fn committed_roms() -> Vec<(PathBuf, String)> {
    let roms_dir = roms_dir();
    let mut roms = Vec::new();
    for path in walk_dir_rec(&roms_dir) {
        let ext = ext_lower(&path);
        if ext == ".gb" || ext == ".gbc" || ext == ".gba" {
            let rel = path.strip_prefix(&roms_dir).unwrap().to_string_lossy().replace('\\', "/");
            roms.push((path, rel));
        }
    }
    assert!(roms.len() > 0, "no ROMs under {}", roms_dir.display());
    roms
}

/// `path.splitFile().ext.toLowerAscii()`
pub fn ext_lower(path: &Path) -> String {
    match path.extension() {
        Some(e) => format!(".{}", e.to_string_lossy().to_ascii_lowercase()),
        None => String::new(),
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Nim's `epochTime()`.
pub fn epoch_time() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
