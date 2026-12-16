//! DS 2D engines, driven register by register: each scene pokes VRAMCNT,
//! palettes, OAM and engine registers directly, renders one frame through Gpu
//! (both engines, capture, screen routing) and checks pixels whose value
//! follows from GBATEK. Every scene
//! also writes a PNG of both screens (top above bottom) for eyeballing:
//! $NDS_2D_OUT, default the system temp dir.
//!
//! The gpu.rs functions take the machine, so each Gpu lives in a machine
//! object (zeroed, nothing booted) holding a new Gpu (`fresh`): no 3D layer,
//! no main-memory DMA. Those scenes never show or capture BG0 as 3D, so the
//! machine's Gpu3d is never drawn; the scene that gives the Gpu a Gpu3d puts
//! a new one in `n.gpu3d`, untimed (`gpu3d::SCHED_NIL`). The main-memory
//! request callback is `gpu::MMEM_REQ`; None is the machine's own request,
//! which with no DMA armed runs none.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/ndsrun.rs"]
mod ndsrun;

use dingbat_core::nds::engine2d::COMPOSITE_BY_SEARCH;
use dingbat_core::nds::*;
use ndsrun::write_png;
use std::cell::{Cell, RefCell};

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, name: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", name);
    } else {
        println!("  [FAIL] {}{}", name, if detail.len() > 0 { format!("  {}", detail) } else { String::new() });
        failures.with(|f| f.set(f.get() + 1));
    }
}

fn hex4(v: u16) -> String {
    format!("0x{:04X}", v)
}

fn expect_px(g: &Nds, top: bool, x: isize, y: isize, want: u16, name: &str) {
    let got = if top { g.gpu.top[(y * 256 + x) as usize] } else { g.gpu.bottom[(y * 256 + x) as usize] };
    check(got == want, name, &format!("({},{}) got {} want {}", x, y, hex4(got), hex4(want)));
}

/// A xoroshiro128+ generator: the scenes it draws are fixed by the seed.
struct Xoroshiro {
    a0: u64,
    a1: u64,
}

impl Xoroshiro {
    fn next(&mut self) -> u64 {
        let s0 = self.a0;
        let mut s1 = self.a1;
        let result = s0.wrapping_add(s1);
        s1 = s1 ^ s0;
        self.a0 = s0.rotate_left(55) ^ s1 ^ (s1 << 14);
        self.a1 = s1.rotate_left(36);
        result
    }
    fn init(seed: i64) -> Xoroshiro {
        let seed = if seed != 0 { seed } else { i32::MAX as i64 };
        let mut s = Xoroshiro { a0: (seed >> 16) as u64, a1: (seed & 0xffff) as u64 };
        // the xoroshiro128+ jump
        let helper = [0xbeac0467eba5facbu64, 0xd86b048b86aa9922u64];
        let mut s0 = 0u64;
        let mut s1 = 0u64;
        for i in 0..helper.len() {
            for b in 0..64u64 {
                if (helper[i] & (1u64 << b)) != 0 {
                    s0 = s0 ^ s.a0;
                    s1 = s1 ^ s.a1;
                }
                let _ = s.next();
            }
        }
        s.a0 = s0;
        s.a1 = s1;
        s
    }
    fn rand(&mut self, max: isize) -> isize {
        let max = max as u64;
        if max == 0 {
            return 0;
        }
        if max == u64::MAX {
            return self.next() as isize;
        }
        let rand_max = u64::MAX;
        let mut iters = 0;
        loop {
            let x = self.next();
            if x <= rand_max - (rand_max % max) || iters > 20 {
                return (x % (max + 1)) as isize;
            } else {
                iters += 1;
            }
        }
    }
}

// --- setup helpers ------------------------------------------------------------

fn fresh() -> Box<Nds> {
    let mut n: Box<Nds> = Box::new(Nds::default());
    n.gpu = gpu::new_gpu();
    n.gpu.write_powcnt1(0x8203); // LCDs, A and B on, A on top
    n.gpu.engine_a.write_reg(0, 0x10000, 0xFFFF_FFFFu32);
    n.gpu.engine_b.write_reg(0, 0x10000, 0xFFFF_FFFFu32);
    n
}

fn reg(e: &mut Engine2D, offset: u32, v: u32) {
    e.write_reg(offset & !3u32, v << ((offset & 3) * 8), 0xFFFFu32 << ((offset & 3) * 8));
}
fn reg32(e: &mut Engine2D, offset: u32, v: u32) {
    e.write_reg(offset, v, 0xFFFF_FFFFu32);
}

/// Straight into a bank (ext palettes are not CPU-visible once mapped).
fn bank_w16(g: &mut Nds, b: VramBank, off: isize, v: u16) {
    let p = g.gpu.vram.bank_ptr(b);
    g.gpu.vram.mem[p + off as usize] = v as u8;
    g.gpu.vram.mem[p + off as usize + 1] = (v >> 8) as u8;
}

fn bank_w8(g: &mut Nds, b: VramBank, off: isize, v: u8) {
    let p = g.gpu.vram.bank_ptr(b);
    g.gpu.vram.mem[p + off as usize] = v;
}

fn frame(g: &mut Nds) {
    for v in 0..263isize {
        g.gpu.vcount = v as usize;
        g.start_line();
        if v < 192 {
            g.render_line(v as usize);
        }
    }
}

fn save(g: &Nds, name: &str) {
    let dir = std::env::var("NDS_2D_OUT").unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
    let mut rgba = vec![0u32; 256 * 384];
    for i in 0..256 * 192 {
        rgba[i] = nds::bgr555_to_rgba(g.gpu.top[i]);
        rgba[256 * 192 + i] = nds::bgr555_to_rgba(g.gpu.bottom[i]);
    }
    let path = std::path::Path::new(&dir).join(format!("nds2d_{}.png", name));
    write_png(&path.to_string_lossy(), 256, 384, &rgba);
}

fn rgb(r: isize, g: isize, b: isize) -> u16 {
    (r | (g << 5) | (b << 10)) as u16
}

// A 3x5 font, each glyph drawn 2x wide into rows 1-5 of an 8x8 tile
const FONT_CHARS: &str = " 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const FONT: [&str; 37] = [
    // rows top-down, space-separated
    "... ... ... ... ...",
    "### #.# #.# #.# ###",
    ".#. ##. .#. .#. ###",
    "### ..# ### #.. ###",
    "### ..# ### ..# ###",
    "#.# #.# ### ..# ..#",
    "### #.. ### ..# ###",
    "### #.. ### #.# ###",
    "### ..# ..# ..# ..#",
    "### #.# ### #.# ###",
    "### #.# ### ..# ###",
    "### #.# ### #.# #.#",
    "##. #.# ##. #.# ##.",
    "### #.. #.. #.. ###",
    "##. #.# #.# #.# ##.",
    "### #.. ### #.. ###",
    "### #.. ### #.. #..",
    "### #.. #.# #.# ###",
    "#.# #.# ### #.# #.#",
    "### .#. .#. .#. ###",
    "..# ..# ..# #.# ###",
    "#.# #.# ##. #.# #.#",
    "#.. #.. #.. #.. ###",
    "#.# ### ### #.# #.#",
    "##. #.# #.# #.# #.#",
    "### #.# #.# #.# ###",
    "### #.# ### #.. #..",
    "### #.# #.# ### ..#",
    "### #.# ##. #.# #.#",
    "### #.. ### ..# ###",
    "### .#. .#. .#. .#.",
    "#.# #.# #.# #.# ###",
    "#.# #.# #.# #.# .#.",
    "#.# #.# ### ### #.#",
    "#.# #.# .#. #.# #.#",
    "#.# #.# .#. .#. .#.",
    "### ..# .#. #.. ###",
];

/// `ch`'s index in FONT_CHARS, -1 if absent.
fn font_find(ch: u8) -> isize {
    match FONT_CHARS.bytes().position(|c| c == ch) {
        Some(i) => i as isize,
        None => -1,
    }
}

/// The 6-pixel row bits (bit 0 = leftmost) of `ch`, rows 1..5 of the tile.
fn glyph_row(ch: u8, row: isize) -> isize {
    let mut result: isize = 0;
    let gi = font_find(ch);
    if gi < 0 || row < 1 || row > 5 {
        return 0;
    }
    let s = FONT[gi as usize].as_bytes();
    for c in 0..=2isize {
        if s[((row - 1) * 4 + c) as usize] == b'#' {
            result = result | (3 << (c * 2 + 1));
        }
    }
    result
}

/// 4bpp glyph tiles at base (tile n = FONT_CHARS[n]), colour index `ink`.
fn put_font4(g: &mut Nds, r: VramRegion, base: isize, ink: isize) {
    for (t, ch) in FONT_CHARS.bytes().enumerate() {
        let t = t as isize;
        for row in 0..=7isize {
            let bits = glyph_row(ch, row);
            let mut word = 0u32;
            for x in 0..=7isize {
                if (bits & (1 << x)) != 0 {
                    word = word | ((ink as u32) << (x * 4));
                }
            }
            g.gpu.vram.write16(r, (base + t * 32 + row * 4) as usize, word as u16);
            g.gpu.vram.write16(r, (base + t * 32 + row * 4 + 2) as usize, (word >> 16) as u16);
        }
    }
}

fn put_font8(g: &mut Nds, r: VramRegion, base: isize, ink: isize) {
    for (t, ch) in FONT_CHARS.bytes().enumerate() {
        let t = t as isize;
        for row in 0..=7isize {
            let bits = glyph_row(ch, row);
            for x in (0..=7isize).step_by(2) {
                let lo = if (bits & (1 << x)) != 0 { ink } else { 0 };
                let hi = if (bits & (1 << (x + 1))) != 0 { ink } else { 0 };
                g.gpu.vram.write16(r, (base + t * 64 + row * 8 + x) as usize, (lo | (hi << 8)) as u16);
            }
        }
    }
}

fn put_text(g: &mut Nds, r: VramRegion, map: isize, tx: isize, ty: isize, s: &str, attr: u16) {
    for (i, ch) in s.bytes().enumerate() {
        let t = core::cmp::max(0, font_find(ch));
        g.gpu.vram.write16(r, (map + ((ty * 32) + tx + i as isize) * 2) as usize, (t as u16) | attr);
    }
}

// --- scenes -------------------------------------------------------------------

fn scene_text() {
    println!("text BGs: 4bpp/8bpp, DISPCNT char/screen offsets, flips, scroll, engine B");
    let mut g = fresh();
    g.gpu.vram.write_cnt(VramBank::A, 0x81); // A BG 0x06000000
    g.gpu.vram.write_cnt(VramBank::C, 0x84); // B BG 0x06200000
    // A: DISPCNT char base +64K, screen base +64K; BG0CNT char 1 (16K), screen 2
    reg32(&mut g.gpu.engine_a, 0, 0x0901_0000u32 | 0x0100);
    reg(&mut g.gpu.engine_a, 0x08, (1 << 2) | (2 << 8));
    put_font4(&mut g, VramRegion::ABg, 0x10000 + 0x4000, 1);
    let map = 0x10000 + 2 * 0x800;
    put_text(&mut g, VramRegion::ABg, map, 1, 1, "HELLO DS 2D", 0);
    put_text(&mut g, VramRegion::ABg, map, 1, 3, "PAL2", 0x2000);
    put_text(&mut g, VramRegion::ABg, map, 1, 5, "HFLIP", 0x0400);
    put_text(&mut g, VramRegion::ABg, map, 1, 7, "VFLIP", 0x0800);
    g.gpu.palette[0] = rgb(0, 0, 8);
    g.gpu.palette[1] = rgb(31, 31, 31);
    g.gpu.palette[0x21] = rgb(31, 16, 0);
    // B: BG1 8bpp, priority 0, scrolled by (-4, -4)
    reg32(&mut g.gpu.engine_b, 0, 0x0001_0200);
    reg(&mut g.gpu.engine_b, 0x0A, 0x80 | (1 << 2) | (16 << 8));
    reg(&mut g.gpu.engine_b, 0x14, 0x1FC);
    reg(&mut g.gpu.engine_b, 0x16, 0x1FC);
    put_font8(&mut g, VramRegion::BBg, 0x4000, 7);
    put_text(&mut g, VramRegion::BBg, 16 * 0x800, 0, 0, "ENGINE B 8BPP", 0);
    g.gpu.palette[512] = rgb(0, 8, 0);
    g.gpu.palette[512 + 7] = rgb(31, 31, 0);
    frame(&mut g);
    save(&g, "text");
    // 'H' at tile (1,1): its left stroke is columns 1-2, rows 1-5 of the tile
    expect_px(&g, true, 8 + 1, 8 + 1, rgb(31, 31, 31), "A 4bpp glyph pixel");
    expect_px(&g, true, 8 + 3, 8 + 1, rgb(0, 0, 8), "A 4bpp transparent -> backdrop");
    expect_px(&g, true, 8 + 1, 24 + 1, rgb(31, 16, 0), "palette bank 2");
    // 'F' (tile 2 of "HFLIP") row 5 is "#..": columns 1-2, flipped 5-6
    expect_px(&g, true, 16 + 6, 40 + 5, rgb(31, 31, 31), "H flip moves the stroke right");
    expect_px(&g, true, 16 + 1, 40 + 5, rgb(0, 0, 8), "H flip clears the left side");
    // 'F' of "VFLIP": row 1 shows tile row 6 (empty)
    expect_px(&g, true, 16 + 5, 56 + 1, rgb(0, 0, 8), "V flip: row 1 is the old row 6");
    expect_px(&g, true, 16 + 5, 56 + 6, rgb(31, 31, 31), "V flip: row 6 is the old row 1");
    expect_px(&g, false, 4 + 1, 4 + 1, rgb(31, 31, 0), "B 8bpp + scroll");
}

fn scene_extpal() {
    println!("8bpp ext palettes (BG text slot select, OBJ ext palette)");
    let mut g = fresh();
    g.gpu.vram.write_cnt(VramBank::A, 0x81); // A BG
    g.gpu.vram.write_cnt(VramBank::B, 0x82); // A OBJ
    g.gpu.vram.write_cnt(VramBank::E, 0x84); // A BG ext palettes
    g.gpu.vram.write_cnt(VramBank::F, 0x85); // A OBJ ext palette
    // BG0 8bpp text, ext palette slot 2 (BG0CNT.13); BG1 slot 1
    reg32(&mut g.gpu.engine_a, 0, 0xC001_1310u32); // ext BG+OBJ, BG0, BG1, OBJ, 1D
    reg(&mut g.gpu.engine_a, 0x08, 0x80 | (1 << 2) | (2 << 8) | 0x2000 | 1);
    reg(&mut g.gpu.engine_a, 0x0A, 0x80 | (1 << 2) | (3 << 8) | 2);
    put_font8(&mut g, VramRegion::ABg, 0x4000, 5);
    put_text(&mut g, VramRegion::ABg, 2 * 0x800, 1, 1, "SLOT2 PAL3", 0x3000);
    put_text(&mut g, VramRegion::ABg, 3 * 0x800, 1, 3, "SLOT1 PAL0", 0);
    bank_w16(&mut g, VramBank::E, 2 * 0x2000 + (3 * 256 + 5) * 2, rgb(0, 31, 31));
    bank_w16(&mut g, VramBank::E, 1 * 0x2000 + (0 * 256 + 5) * 2, rgb(31, 0, 31));
    g.gpu.palette[5] = rgb(31, 0, 0); // must NOT show
    // one 8bpp 8x8 OBJ, ext palette 4
    for i in 0..32isize {
        g.gpu.vram.write16(VramRegion::AObj, (i * 2) as usize, 0x0909);
    }
    g.gpu.oam[0] = 100 | 0x2000; // y=100, 8bpp
    g.gpu.oam[1] = 20;
    g.gpu.oam[2] = 0 | (4 << 12);
    bank_w16(&mut g, VramBank::F, (4 * 256 + 9) * 2, rgb(31, 31, 0));
    for i in 1..128usize {
        g.gpu.oam[i * 4] = 0x200; // rest disabled
    }
    frame(&mut g);
    save(&g, "extpal");
    expect_px(&g, true, 8 + 1, 8 + 1, rgb(0, 31, 31), "BG0 slot 2 palette 3");
    expect_px(&g, true, 8 + 1, 24 + 1, rgb(31, 0, 31), "BG1 slot 1 palette 0");
    expect_px(&g, true, 23, 103, rgb(31, 31, 0), "OBJ ext palette 4");
}

fn scene_affine_bitmap() {
    println!("affine BG, extended BGs (16-bit tiled, 256-colour, direct), large bitmap");
    let mut g = fresh();
    g.gpu.vram.write_cnt(VramBank::A, 0x81);
    g.gpu.vram.write_cnt(VramBank::B, 0x89); // A BG +128K
    // mode 5: BG2 direct-colour 256x256 at 0x20000 rotated 30 deg;
    // BG3 256-colour 256x256 at 0x00000, priority 1 under BG2
    reg32(&mut g.gpu.engine_a, 0, 0x0001_0C05);
    reg(&mut g.gpu.engine_a, 0x0C, 0x84 | (8 << 8) | (1 << 14)); // BG2: bitmap direct, base 8*16K
    reg(&mut g.gpu.engine_a, 0x0E, 0x80 | (0 << 8) | (1 << 14) | 1);
    for y in 0..256isize {
        for x in 0..256isize {
            let c = if (((x >> 4) ^ (y >> 4)) & 1) == 0 {
                rgb(x >> 3, y >> 3, 31) | 0x8000
            } else {
                0u16 // alpha 0: see BG3 through
            };
            g.gpu.vram.write16(VramRegion::ABg, (0x20000 + (y * 256 + x) * 2) as usize, c);
            g.gpu.vram.write16(
                VramRegion::ABg,
                (y * 256 + (x & !1)) as usize,
                ((1 + (x >> 5)) as u16) | (((1 + (x >> 5)) as u16) << 8),
            );
        }
    }
    for i in 1..=8isize {
        g.gpu.palette[i as usize] = rgb(i * 3, 31 - i * 3, 8);
    }
    // rotation 30 degrees about the origin, scale 1
    let ca = 222i16; // cos 30 * 256
    let sa = 128i16; // sin 30 * 256
    reg(&mut g.gpu.engine_a, 0x20, ca as u16 as u32);
    reg(&mut g.gpu.engine_a, 0x22, (-sa) as u16 as u32);
    reg(&mut g.gpu.engine_a, 0x24, sa as u16 as u32);
    reg(&mut g.gpu.engine_a, 0x26, ca as u16 as u32);
    reg32(&mut g.gpu.engine_a, 0x28, (64 << 8) as u32);
    reg32(&mut g.gpu.engine_a, 0x2C, 0);
    reg(&mut g.gpu.engine_a, 0x30, 0x100);
    reg(&mut g.gpu.engine_a, 0x36, 0x100);
    // B: mode 2 GBA-style affine BG2 (8-bit map), 128x128, wrap, zoom 2x
    g.gpu.vram.write_cnt(VramBank::C, 0x84);
    reg32(&mut g.gpu.engine_b, 0, 0x0001_0402);
    reg(&mut g.gpu.engine_b, 0x0C, 0x2000 | (1 << 2) | (0 << 8));
    for i in 0..256isize {
        g.gpu.vram.write16(VramRegion::BBg, (i * 2) as usize, (((i & 1) + 1) | ((((i + 1) & 1) + 1) << 8)) as u16);
    }
    for t in 1..=2isize {
        for p in 0..32isize {
            g.gpu.vram.write16(
                VramRegion::BBg,
                (0x4000 + t * 64 + p * 2) as usize,
                (t * 0x0101 + (if p % 4 == 0 { 0x0202 } else { 0 })) as u16,
            );
        }
    }
    g.gpu.palette[512 + 1] = rgb(31, 8, 8);
    g.gpu.palette[512 + 2] = rgb(8, 8, 31);
    g.gpu.palette[512 + 3] = rgb(31, 31, 31);
    g.gpu.palette[512 + 4] = rgb(0, 0, 0);
    reg(&mut g.gpu.engine_b, 0x20, 0x80);
    reg(&mut g.gpu.engine_b, 0x26, 0x80);
    frame(&mut g);
    save(&g, "affine_bitmap");
    // pixel (0,0): BG2 samples (64,0): checker cell (4,0) is even -> direct colour
    expect_px(&g, true, 0, 0, rgb(64 >> 3, 0, 31), "direct-colour bitmap with ref point");
    // mode 6 large bitmap on its own
    let mut g2 = fresh();
    for bk in [VramBank::A, VramBank::B, VramBank::C, VramBank::D] {
        g2.gpu.vram.write_cnt(bk, 0x81u8 | ((bk as u8) << 3));
    }
    reg32(&mut g2.gpu.engine_a, 0, 0x0001_0406);
    reg(&mut g2.gpu.engine_a, 0x0C, 0); // 512x1024
    for y in 0..1024isize {
        for x in (0..=511isize).step_by(2) {
            let v = (1 + ((y >> 7) & 7)) as u16;
            g2.gpu.vram.write16(VramRegion::ABg, (y * 512 + x) as usize, v | (v << 8));
        }
    }
    for i in 1..=8isize {
        g2.gpu.palette[i as usize] = rgb(i * 4 - 1, 0, 31 - i * 3);
    }
    reg(&mut g2.gpu.engine_a, 0x20, 0x100);
    reg(&mut g2.gpu.engine_a, 0x26, 0x500); // 5 rows per line: 192 lines span 960
    frame(&mut g2);
    save(&g2, "large_bitmap");
    expect_px(&g2, true, 10, 0, rgb(3, 0, 28), "large bitmap row 0");
    expect_px(&g2, true, 10, 191, rgb(7 * 4 + 3, 0, 31 - 8 * 3), "large bitmap row 955 (third 128K bank)");
}

fn scene_objs() {
    println!("OBJs: 1D/2D tiles, bitmap OBJs, affine double-size, priority, Y wrap");
    let mut g = fresh();
    g.gpu.vram.write_cnt(VramBank::B, 0x82); // A OBJ
    // 1D tile mapping with 64-byte boundary, bitmap OBJ 1D 128-byte
    reg32(&mut g.gpu.engine_a, 0, 0x0011_1050);
    g.gpu.palette[0] = rgb(4, 4, 4);
    for i in 1..=15isize {
        g.gpu.palette[(256 + 16 + i) as usize] = rgb(i * 2, 31 - i * 2, 16);
        g.gpu.palette[(256 + 32 + i) as usize] = rgb(31, i * 2, 0);
    }
    // 4bpp 16x16 sprite, tile 2 (= byte 128): each 8x8 tile a solid colour 1..4
    for t in 0..=3isize {
        for p in 0..16isize {
            g.gpu.vram.write16(VramRegion::AObj, (128 + t * 32 + p * 2) as usize, ((t + 1) * 0x1111) as u16);
        }
    }
    for i in 0..128usize {
        g.gpu.oam[i * 4] = 0x200;
    }
    g.gpu.oam[0] = 10 | (0 << 14);
    g.gpu.oam[1] = 10 | (1 << 14); // 16x16
    g.gpu.oam[2] = 2 | (1 << 12) | (1 << 10); // tile 2, palette 1, prio 1
    // overlapping sprite, higher index but better priority: wins
    g.gpu.oam[4] = 14;
    g.gpu.oam[5] = 14 | (1 << 14);
    g.gpu.oam[6] = 2 | (2 << 12) | (0 << 10);
    // overlapping sprite, higher index, equal priority to OBJ 1: loses
    g.gpu.oam[8] = 18;
    g.gpu.oam[9] = 18 | (1 << 14);
    g.gpu.oam[10] = 3 | (1 << 12) | (0 << 10);
    // bitmap OBJ 1D (128-byte steps), 16x8, alpha 15, tile 8 -> byte 1024
    for y in 0..8isize {
        for x in 0..16isize {
            g.gpu.vram.write16(
                VramRegion::AObj,
                (1024 + (y * 16 + x) * 2) as usize,
                if x < 12 { rgb(31, x * 2, y * 4) | 0x8000 } else { 0 },
            );
        }
    }
    g.gpu.oam[12] = 60 | (3 << 10) | (1 << 14); // bitmap, wide
    g.gpu.oam[13] = 60;
    g.gpu.oam[14] = 8 | (15 << 12);
    // affine double-size 16x16 at (100, 60), rotated 45, using tile 2
    g.gpu.oam[16] = 60 | 0x300;
    g.gpu.oam[17] = 100 | (1 << 14) | (0 << 9);
    g.gpu.oam[18] = 2 | (1 << 12);
    g.gpu.oam[3] = 181;
    g.gpu.oam[7] = (-181i16) as u16;
    g.gpu.oam[11] = 181;
    g.gpu.oam[15] = 181;
    // vertical wrap: y=250, 16 tall -> lines 250..255 and 0..9
    g.gpu.oam[20] = 250;
    g.gpu.oam[21] = 200 | (1 << 14);
    g.gpu.oam[22] = 2 | (1 << 12);
    frame(&mut g);
    save(&g, "objs");
    let pal = g.gpu.palette;
    expect_px(&g, true, 11, 11, pal[256 + 16 + 1], "4bpp 1D sprite tile 0");
    expect_px(&g, true, 11 + 8, 11, pal[256 + 16 + 2], "4bpp 1D sprite tile 1");
    expect_px(&g, true, 15, 15, pal[256 + 32 + 1], "priority 0 OBJ 1 over priority 1 OBJ 0");
    // OBJ 2 (prio 0, colour 3) vs OBJ 1 (prio 0, palette 2): OBJ 1 wins
    expect_px(&g, true, 19, 19, pal[256 + 32 + 1], "equal priority: lower OAM index wins");
    expect_px(&g, true, 60 + 2, 60 + 3, rgb(31, 4, 12), "bitmap OBJ pixel");
    expect_px(&g, true, 60 + 13, 60 + 3, rgb(4, 4, 4), "bitmap OBJ alpha-0 pixel transparent");
    expect_px(&g, true, 207, 2, pal[256 + 16 + 3], "Y wrap: bottom sprite shows at top");
    expect_px(&g, true, 116, 76, pal[256 + 16 + 4], "affine double-size centre");
}

fn scene_windows_blend() {
    println!("windows, OBJ window, alpha / brightness, semi-transparent OBJ, master brightness");
    let mut g = fresh();
    g.gpu.vram.write_cnt(VramBank::A, 0x81);
    g.gpu.vram.write_cnt(VramBank::B, 0x82);
    // BG0 solid colour 1 everywhere (4bpp tile 1), BG1 solid colour 2, priority 1
    for p in 0..16isize {
        g.gpu.vram.write16(VramRegion::ABg, (0x4000 + 32 + p * 2) as usize, 0x1111);
        g.gpu.vram.write16(VramRegion::ABg, (0x4000 + 64 + p * 2) as usize, 0x2222);
    }
    for i in 0..1024isize {
        g.gpu.vram.write16(VramRegion::ABg, (0x0000 + i * 2) as usize, 1);
        g.gpu.vram.write16(VramRegion::ABg, (0x0800 + i * 2) as usize, 2);
    }
    g.gpu.palette[0] = rgb(0, 0, 0);
    g.gpu.palette[1] = rgb(20, 0, 0);
    g.gpu.palette[2] = rgb(0, 0, 20);
    reg(&mut g.gpu.engine_a, 0x08, (1 << 2) | (0 << 8));
    reg(&mut g.gpu.engine_a, 0x0A, (1 << 2) | (1 << 8) | 1);
    // WIN0 = (32..96, 32..96) shows BG1 only; outside shows BG0+BG1+OBJ with
    // effects; OBJ window (a 32x32 OBJ at 160,40) shows BG1 + effects
    reg32(&mut g.gpu.engine_a, 0, 0x0001_B310);
    reg(&mut g.gpu.engine_a, 0x40, (32 << 8) | 96);
    reg(&mut g.gpu.engine_a, 0x44, (32 << 8) | 96);
    reg(&mut g.gpu.engine_a, 0x48, 0x02);
    reg(&mut g.gpu.engine_a, 0x4A, 0x33 | (0x22 << 8));
    // BLDCNT: alpha, 1st BG0, 2nd BG1; EVA 8, EVB 8
    reg(&mut g.gpu.engine_a, 0x50, 0x01 | (1 << 6) | (0x02 << 8));
    reg(&mut g.gpu.engine_a, 0x52, 8 | (8 << 8));
    for p in 0..128isize {
        g.gpu.vram.write16(VramRegion::AObj, (p * 2) as usize, 0x3333);
    }
    g.gpu.palette[256 + 3] = rgb(31, 31, 31);
    for i in 0..128usize {
        g.gpu.oam[i * 4] = 0x200;
    }
    g.gpu.oam[0] = 40 | (2 << 10); // OBJ window
    g.gpu.oam[1] = 160 | (2 << 14); // 32x32
    g.gpu.oam[2] = 0;
    // semi-transparent OBJ at (20,150) 8x8, priority 0, over BG0 (not 2nd
    // target): a semi OBJ is forced alpha only when the layer below is 2nd target
    g.gpu.oam[4] = 150 | (1 << 10);
    g.gpu.oam[5] = 20;
    g.gpu.oam[6] = 0;
    frame(&mut g);
    save(&g, "windows_blend");
    // outside: BG0 over BG1 alpha 8/8: (20*8 + 0)>>4 = 10 red, (0+20*8)>>4 = 10 blue
    expect_px(&g, true, 4, 4, rgb(10, 0, 10), "alpha blend outside windows");
    expect_px(&g, true, 50, 50, rgb(0, 0, 20), "WIN0 shows BG1 only, no effect");
    expect_px(&g, true, 170, 50, rgb(0, 0, 20), "OBJ window shows BG1");
    // semi OBJ over BG0 (BG0 is not a 2nd target): opaque white
    expect_px(&g, true, 22, 152, rgb(31, 31, 31), "semi OBJ over non-2nd target stays opaque");
    // now make BG0 2nd target too: the semi OBJ blends with BG0
    reg(&mut g.gpu.engine_a, 0x50, 0x01 | (1 << 6) | (0x03 << 8));
    frame(&mut g);
    expect_px(&g, true, 22, 152, rgb((31 * 8 + 20 * 8) >> 4, 15, 15), "semi OBJ forced alpha");
    // brightness up 8 on BG0 outside the windows, master brightness down 16 on B
    reg(&mut g.gpu.engine_a, 0x50, 0x01 | (2 << 6));
    reg(&mut g.gpu.engine_a, 0x54, 8);
    reg32(&mut g.gpu.engine_b, 0, 0x0001_0000);
    g.gpu.palette[512] = rgb(31, 31, 31);
    reg(&mut g.gpu.engine_b, 0x6C, (2 << 14) | 8);
    frame(&mut g);
    save(&g, "brightness");
    // 6-bit channels (2D colours enter as 2c): I + ((63-I)*8 + 8)>>4, then the
    // top five bits; master brightness truncates: 62*(16-8)/16 = 31 -> 15
    // (disp_bright against the reference runs, docs/dev/oracles.md)
    expect_px(
        &g,
        true,
        4,
        4,
        rgb((40 + (((63 - 40) * 8 + 8) >> 4)) >> 1, (((63 * 8) + 8) >> 4) >> 1, (((63 * 8) + 8) >> 4) >> 1),
        "brightness up",
    );
    expect_px(&g, false, 4, 4, rgb(15, 15, 15), "master brightness down 8/16");
}

fn scene_window_wrap() {
    println!("window edges: X1>X2 wraps, X2=0 runs to 256, Y1 in 0..6 is open at line 0");
    let mut g = fresh();
    g.gpu.palette[0] = rgb(0, 0, 31);
    reg32(&mut g.gpu.engine_a, 0, 0x0001_2000); // WIN0 only, no layers
    reg(&mut g.gpu.engine_a, 0x40, (200 << 8) | 40); // wraps: 200..255 + 0..39
    reg(&mut g.gpu.engine_a, 0x44, (2 << 8) | 100); // Y 2..99 (open since line 258)
    reg(&mut g.gpu.engine_a, 0x48, 0x20); // inside: effects
    reg(&mut g.gpu.engine_a, 0x4A, 0x00);
    reg(&mut g.gpu.engine_a, 0x50, 0x20 | (3 << 6)); // darken the backdrop
    reg(&mut g.gpu.engine_a, 0x54, 16);
    frame(&mut g); // first frame primes the latch
    frame(&mut g);
    save(&g, "window_wrap");
    expect_px(&g, true, 10, 0, 0, "inside (wrapped part), line 0");
    expect_px(&g, true, 100, 0, rgb(0, 0, 31), "outside");
    expect_px(&g, true, 220, 50, 0, "inside (right part)");
    expect_px(&g, true, 10, 120, rgb(0, 0, 31), "below Y2");
}

thread_local! {
    static mmem_src: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static mmem_pos: Cell<isize> = const { Cell::new(0) };
}

/// A DMA mode 4 stand-in: 4 words per request from mmem_src.
/// It feeds engine A.
fn mmem_feed(n: &mut Nds) -> bool {
    let len = mmem_src.with(|s| s.borrow().len()) as isize;
    if mmem_pos.with(|p| p.get()) >= len {
        return false;
    }
    for i in 0..=3 {
        let pos = mmem_pos.with(|p| p.get());
        let v = mmem_src.with(|s| s.borrow()[pos as usize]);
        n.gpu.engine_a.write_reg(0x68, v, 0xFFFF_FFFFu32);
        mmem_pos.with(|p| p.set(pos + 1));
    }
    true
}

fn scene_3d_capture() {
    println!("BG0 as 3D (alpha blend over 2nd target), display capture");
    let mut g = fresh();
    // untimed (no scheduler)
    g.gpu3d = gpu3d::new_gpu3d();
    gpu3d::SCHED_NIL.with(|c| c.set(true));
    g.gpu.vram.write_cnt(VramBank::A, 0x81);
    // BG1 solid blue under the 3D layer
    for p in 0..16isize {
        g.gpu.vram.write16(VramRegion::ABg, (0x4000 + 32 + p * 2) as usize, 0x1111);
    }
    for i in 0..1024isize {
        g.gpu.vram.write16(VramRegion::ABg, (0x0800 + i * 2) as usize, 1);
    }
    g.gpu.palette[1] = rgb(0, 0, 30);
    reg(&mut g.gpu.engine_a, 0x0A, (1 << 2) | (1 << 8) | 1);
    reg32(&mut g.gpu.engine_a, 0, 0x0001_0308); // BG0=3D, BG1
    reg(&mut g.gpu.engine_a, 0x50, 0x02 << 8); // BG1 2nd target, no effect mode
    // the stub fills transparent; poke the line by hand after each render via
    // a gpu3d line that is constant: red 6-bit 62, alpha 15 on the left half
    // (render_line clears it, so render through a frame with a patched line)
    g.gpu.vram.write_cnt(VramBank::D, 0x80); // D in LCDC: capture target
    reg32(&mut g.gpu.engine_a, 0x64, 0x8000_0000u32 | (3 << 16) | (3 << 20)); // A->D, 256x192
    for v in 0..263isize {
        g.gpu.vcount = v as usize;
        g.start_line();
        if v < 192 {
            // emulate a 3D renderer: render_line is the stub; pre-fill after it
            g.gpu.engine_a.line3d = Line3d::Gpu3d;
            g.render_line(v as usize);
        }
    }
    // The stub cleared the line, so 3D is transparent: BG1 shows, capture holds it
    expect_px(&g, true, 10, 10, rgb(0, 0, 30), "3D transparent -> BG1");
    let d = g.gpu.vram.bank_ptr(VramBank::D);
    let m = &g.gpu.vram.mem;
    let cap = (m[d + (10 * 256 + 10) * 2] as u16) | ((m[d + (10 * 256 + 10) * 2 + 1] as u16) << 8);
    check(cap == (rgb(0, 0, 30) | 0x8000), "capture wrote the composite with alpha", &hex4(cap));
    check((g.gpu.engine_a.dispcapcnt & 0x8000_0000u32) == 0, "capture busy bit cleared at the end", "");
    // direct check of the 3D compositing seam (no stub in the way)
    for x in 0..256usize {
        g.gpu3d.line[x] = if x < 128 { 62u32 | (15u32 << 24) } else { 0u32 };
    }
    g.gpu.engine_a.line3d = Line3d::Gpu3d;
    g.gpu.engine_a.render_line(&mut g.gpu.vram, &g.gpu.palette[..512], &mut g.gpu.oam[..512], &g.gpu3d.line, 5, false);
    let want = ((((62 * 16 + 0 * 2 * 16) >> 5) >> 1) | ((((0 * 16 + 60 * 16) >> 5) >> 1) << 10)) as u16;
    check(
        g.gpu.engine_a.line[10] == want,
        "3D alpha over 2nd target",
        &format!("{} want {}", hex4(g.gpu.engine_a.line[10]), hex4(want)),
    );
    check(g.gpu.engine_a.line[200] == rgb(0, 0, 30), "3D transparent half", "");
    // VRAM display mode 2 shows the captured bank
    reg32(&mut g.gpu.engine_a, 0, 0x000E_0000); // display mode 2, bank D
    frame(&mut g);
    expect_px(&g, true, 10, 10, rgb(0, 0, 30), "VRAM display of the captured bank");
    // capture blend: source A (composite, BG1 blue) 8/16 + source B (bank D,
    // now holding blue too, via the VRAM display bank) 8/16, written to C
    reg32(&mut g.gpu.engine_a, 0, 0x000D_0300 | 0x0001_0000); // mode 1 display, VRAM src B = D
    for i in 0..256 * 192isize {
        bank_w16(&mut g, VramBank::D, i * 2, rgb(30, 0, 0) | 0x8000);
    }
    g.gpu.vram.write_cnt(VramBank::C, 0x80);
    reg32(&mut g.gpu.engine_a, 0x64, 0x8000_0000u32 | (2u32 << 29) | (2 << 16) | (3 << 20) | 8 | (8 << 8));
    frame(&mut g);
    let c = g.gpu.vram.bank_ptr(VramBank::C);
    let m = &g.gpu.vram.mem;
    let blended = (m[c + (5 * 256 + 5) * 2] as u16) | ((m[c + (5 * 256 + 5) * 2 + 1] as u16) << 8);
    check(blended == (rgb(15, 0, 15) | 0x8000), "capture blend A 8/16 + B 8/16", &hex4(blended));
    // main-memory display (mode 3): a frame of words through 0x4000068, fed
    // 4 words per FIFO request as DMA mode 4 would
    reg32(&mut g.gpu.engine_a, 0, 0x0003_0000);
    mmem_src.with(|s| {
        let mut s = s.borrow_mut();
        *s = vec![0u32; 256 * 192 / 2];
        for i in 0..s.len() {
            s[i] = (rgb(0, ((i * 2) / 256 / 8) as isize, 0) as u32) * 0x10001u32;
        }
    });
    mmem_pos.with(|p| p.set(0));
    gpu::MMEM_REQ.with(|c| c.set(Some(mmem_feed)));
    // (g.mmem_ctx = engine A: the feed writes the machine's engine A)
    frame(&mut g);
    expect_px(&g, true, 7, 100, rgb(0, 100 / 8, 0), "main-memory display through the FIFO");
    let pos = mmem_pos.with(|p| p.get());
    check(pos == 256 * 192 / 2, "the FIFO asked for exactly one frame", &pos.to_string());
    // with the feed gone the FIFO runs dry and the last pixel repeats
    gpu::MMEM_REQ.with(|c| c.set(None));
    frame(&mut g);
    expect_px(&g, true, 7, 100, rgb(0, 191 / 8, 0), "dry FIFO repeats the last pixel");
    // a CPU write overflowing the 16-word FIFO is dropped
    for i in 0..20isize {
        reg32(&mut g.gpu.engine_a, 0x68, (rgb(i, 0, 0) as u32) * 0x10001u32);
    }
    frame(&mut g);
    expect_px(&g, true, 31, 0, rgb(15, 0, 0), "16 words kept: pixel 31 is word 15");
    expect_px(&g, true, 32, 0, rgb(15, 0, 0), "then the last pixel repeats");
    // capture busy stays set to line 192 whatever the size (GBATEK)
    reg32(&mut g.gpu.engine_a, 0, 0x0001_0000);
    reg32(&mut g.gpu.engine_a, 0x64, 0x8000_0000u32 | (2 << 16) | (1 << 20)); // 256x64 into C
    for v in 0..192isize {
        g.gpu.vcount = v as usize;
        g.start_line();
        g.render_line(v as usize);
    }
    check((g.gpu.engine_a.dispcapcnt & 0x8000_0000u32) != 0, "256x64 capture still busy on line 191", "");
    g.gpu.vcount = 192;
    g.start_line();
    check((g.gpu.engine_a.dispcapcnt & 0x8000_0000u32) == 0, "capture busy cleared at line 192", "");
    // the hooks are per thread; the next scene's Gpu has neither
    gpu3d::SCHED_NIL.with(|c| c.set(false));
}

/// A frame of main-memory display from DMA1 in mode 4, `count` words a block:
/// 4 words per FIFO request whatever the count, so the picture is the bitmap
/// and the ARM9 stalls for the frame's words and no more.
fn scene_mmem_dma() {
    println!("main-memory display from DMA mode 4");
    for count in [4u32, 128, 256 * 192 / 2] {
        let mut g = fresh();
        g.dma9 = dma::new_dma(true);
        for i in 0..256 * 192 / 2u32 {
            let c = rgb((i % 128 / 4) as isize, (i / 128 / 8) as isize, 31) as u32;
            <Dma9Bus as DmaBus>::write32(&mut g, 0x0200_0000 + i * 4, c * 0x10001);
        }
        reg32(&mut g.gpu.engine_a, 0, 0x0003_0000); // display mode 3
        for (o, v) in [(0xBC, 0x0200_0000), (0xC0, 0x0400_0068), (0xC4, 0xA640_0000 | count)] {
            g.write_reg::<Dma9Bus>(o, v, 0xFFFF_FFFF); // on, mode 4, 32-bit, repeat, fixed dest
        }
        g.mmem_armed[1] = true; // as line 0 does
        g.arm9.cycles = 0;
        frame(&mut g);
        for (x, y) in [(0, 0), (131, 0), (255, 0), (8, 1), (77, 100), (255, 191)] {
            expect_px(&g, true, x, y, rgb((x / 8) as isize, (y / 8) as isize, 31), &format!("count {count}"));
        }
        // per request: 2 bus cycles and 2 a word, in 67 MHz cycles
        let want = (256 * 192 / 8) * 2 * (2 + 4 * 2);
        check(g.arm9.cycles == want, &format!("count {count}: the ARM9's stall"), &g.arm9.cycles.to_string());
    }
}

/// engine2d.rs `composite` paints the layers over each other; it must
/// give what the per-pixel search in priority order gives
/// (`composite_search`): random VRAM, palettes, OAM, 3D lines, BG modes,
/// priorities, windows, effects and mosaic, every line drawn both ways.
fn scene_composite_fuzz() {
    println!("compositing: painted layers equal the per-pixel search");
    let mut r = Xoroshiro::init(0x2D2D);
    let mut line3d = [0u32; 256];
    let mut lines: isize = 0;
    let mut diffs: isize = 0;
    let mut first = String::new();
    for scene in 0..400isize {
        let mut g = fresh();
        for b in [VramBank::A, VramBank::B, VramBank::C, VramBank::D] {
            let p = g.gpu.vram.bank_ptr(b);
            let dense = r.rand(3); // how many pixels are opaque
            for i in 0..128 * 1024usize {
                g.gpu.vram.mem[p + i] = if r.rand(3) < dense { r.rand(255) as u8 } else { 0u8 };
            }
        }
        g.gpu.vram.write_cnt(VramBank::A, 0x81); // A: engine A BG
        g.gpu.vram.write_cnt(VramBank::B, 0x82); // B: engine A OBJ
        g.gpu.vram.write_cnt(VramBank::C, 0x84); // C: engine B BG
        g.gpu.vram.write_cnt(VramBank::D, 0x84); // D: engine B OBJ
        for i in 0..1024usize {
            g.gpu.palette[i] = r.rand(0xFFFF) as u16;
        }
        for i in 0..512usize {
            g.gpu.oam[i] = r.rand(0xFFFF) as u16;
        }
        for ei in 0..2 {
            let e = if ei == 0 { &mut g.gpu.engine_a } else { &mut g.gpu.engine_b };
            let v = (r.rand(5) as u32)
                | ((r.rand(1) as u32) << 3)
                | ((r.rand(0x3F) as u32) << 8)
                | ((r.rand(7) as u32) << 13)
                | 0x1_0000u32
                | ((r.rand(3) as u32) << 4)
                | ((r.rand(3) as u32) << 20)
                | ((r.rand(1) as u32) << 30)
                | ((r.rand(1) as u32) << 31);
            reg32(e, 0, v);
            for bg in 0..=3u32 {
                let v = r.rand(0xFFFF) as u32;
                reg(e, 0x08 + 2 * bg, v);
                let v = r.rand(0x1FF) as u32;
                reg(e, 0x10 + 4 * bg, v);
                let v = r.rand(0x1FF) as u32;
                reg(e, 0x12 + 4 * bg, v);
            }
            for o in [0x20u32, 0x22, 0x24, 0x26, 0x30, 0x32, 0x34, 0x36] {
                let v = (r.rand(0x200) as u32) - 0x100;
                reg(e, o, v);
            }
            for o in [0x28u32, 0x2C, 0x38, 0x3C] {
                let v = r.rand(0xFFFFF) as u32;
                reg32(e, o, v);
            }
            let v = r.rand(0x7FFF_FFFF) as u32;
            reg32(e, 0x40, v);
            let v = r.rand(0x7FFF_FFFF) as u32;
            reg32(e, 0x44, v);
            let v = r.rand(0x7FFF_FFFF) as u32;
            reg32(e, 0x48, v);
            let v = if r.rand(3) == 0 { r.rand(0xFFFF) as u32 } else { 0u32 };
            reg(e, 0x4C, v);
            let v = r.rand(0x7FFF_FFFF) as u32;
            reg32(e, 0x50, v);
            let v = r.rand(20) as u32;
            reg(e, 0x54, v);
            // master brightness: the one reader of the composite's 6-bit low bits
            let v = ((r.rand(3) as u32) << 14) | (r.rand(20) as u32);
            reg(e, 0x6C, v);
        }
        // engine A's line3d selector says whether the 3D line is used; the line
        // is passed to render_line
        g.gpu.engine_a.line3d = if r.rand(1) == 0 { Line3d::None } else { Line3d::Gpu3d };
        for v in 0..263isize {
            g.gpu.vcount = v as usize;
            g.start_line();
            if v >= 192 {
                continue;
            }
            for x in 0..256usize {
                line3d[x] = if r.rand(2) == 0 { 0u32 } else { (r.rand(0x3F3F3F) as u32) | ((r.rand(31) as u32) << 24) };
            }
            for ei in 0..2 {
                // (engine B has no 3D line: gpu.rs passes it the zero line)
                let (e, palette, oam, l3) = if ei == 0 {
                    (&mut g.gpu.engine_a, &g.gpu.palette[..512], &mut g.gpu.oam[..512], &line3d)
                } else {
                    (&mut g.gpu.engine_b, &g.gpu.palette[512..], &mut g.gpu.oam[512..], &gpu::NONE3D)
                };
                COMPOSITE_BY_SEARCH.with(|c| c.set(false));
                e.render_line(&mut g.gpu.vram, palette, oam, l3, v as usize, false);
                let painted = e.line;
                COMPOSITE_BY_SEARCH.with(|c| c.set(true));
                e.render_line(&mut g.gpu.vram, palette, oam, l3, v as usize, false);
                COMPOSITE_BY_SEARCH.with(|c| c.set(false));
                lines += 1;
                if e.line != painted {
                    diffs += 1;
                    if first.len() == 0 {
                        first = format!("scene {} line {} dispcnt {:08X} bldcnt {:04X}", scene, v, e.dispcnt, e.bldcnt);
                    }
                }
                e.end_line();
            }
        }
    }
    check(
        diffs == 0,
        &format!("every line ({}) the same both ways", lines),
        &format!("{} differ, first {}", diffs, first),
    );
}

fn main() {
    scene_text();
    scene_extpal();
    scene_affine_bitmap();
    scene_objs();
    scene_windows_blend();
    scene_window_wrap();
    scene_3d_capture();
    scene_mmem_dma();
    scene_composite_fuzz();
    let f = failures.with(|f| f.get());
    if f > 0 {
        println!("{} failure(s)", f);
        std::process::exit(1);
    }
    println!("all passed");
}
