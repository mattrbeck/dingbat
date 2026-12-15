//! The GBA whole-frame render skip against a twin that renders every line.
//! The skip (ppu.rs `scanline`) reuses the last framebuffer while no write
//! since the frame began changed anything the PPU draws from; a write that
//! stores what was already there (a game's shadow registers, palette or OAM
//! copied in every V-blank) does not count. Every case runs two machines
//! through the same frames, one with `render_dirty` forced on so it never
//! skips, and requires identical framebuffers after every frame:
//!   1. the GBA ROMs under tests/roms, plus any listed in
//!      DINGBAT_RENDER_SKIP_ROMS (files or directories, ':'-separated);
//!   2. a synthetic scene with pokes through the real bus paths: same-value
//!      stores to every PPU register, PRAM, VRAM (halfword and byte) and OAM
//!      must leave the frame skipped; changed ones must redraw it; and a
//!      same-value BG2Y store mid-frame, which still resets the internal
//!      reference point that advanced since V-blank, must redraw the lines
//!      below it.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use std::cell::Cell;
use std::path::{Path, PathBuf};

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

/// The first framebuffer index where the two differ, or -1.
fn first_diff(a: &Gba, b: &Gba) -> isize {
    for i in 0..a.ppu.framebuffer.len() {
        if a.ppu.framebuffer[i] != b.ppu.framebuffer[i] {
            return i as isize;
        }
    }
    -1
}

type Poke<'a> = Option<&'a dyn Fn(&mut Gba)>;

/// step_frame's loop, with `poke` run at the first boundary on `line`.
/// `force` makes this the twin that never skips.
fn frame(g: &mut Gba, force: bool, line: isize, poke: Poke) {
    if force {
        g.ppu.render_dirty = true;
    }
    g.frame_start_cycles = g.scheduler.cycles;
    let mut poked = poke.is_none();
    while g.ppu.frame == 0 {
        if !poked && g.ppu.vcount as isize == line {
            (poke.unwrap())(g);
            poked = true;
        }
        g.tick();
    }
    let _ = g.end_frame();
}

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(name)
}

fn extract_filename(p: &str) -> String {
    Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

// ---- 1. ROMs ----------------------------------------------------------------

fn run_rom(src: &str, frames: isize) {
    // Each machine on its own copy: a save chip writes its .sav beside the ROM
    let mut g: Vec<Box<Gba>> = Vec::new();
    for i in 0..=1 {
        let dir = temp_path("dingbat_render_skip").join(format!("{}", i));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(extract_filename(src));
        std::fs::copy(src, &path).unwrap();
        let _ = std::fs::remove_file(path.with_extension("sav"));
        let mut m = new_gba("", path.to_str().unwrap(), false, true, false).unwrap();
        m.post_init().unwrap();
        g.push(m);
    }
    let (ga, gb) = g.split_at_mut(1);
    let (a, b) = (&mut *ga[0], &mut *gb[0]);
    let path = src;
    let mut static_frames = 0;
    let mut bad: isize = -1;
    for f in 0..frames {
        frame(a, false, -1, None);
        frame(b, true, -1, None);
        if a.ppu.frame_static {
            static_frames += 1;
        }
        if bad < 0 && first_diff(a, b) >= 0 {
            bad = f;
        }
    }
    check(
        bad < 0,
        &format!("{} ({}/{} frames skipped)", extract_filename(path), static_frames, frames),
        &if bad >= 0 { format!("first differs at frame {}", bad) } else { String::new() },
    );
}

// ---- 2. Synthetic scene -------------------------------------------------------

const IO: u32 = 0x04000000u32;

fn make_rom() -> String {
    // ARM `b .` at the entry point: the CPU spins and the PPU draws only what
    // the test puts in memory
    let result = temp_path("dingbat_render_skip_synthetic.gba");
    let mut rom = vec![0u8; 0x8000];
    rom[0] = 0xFE;
    rom[1] = 0xFF;
    rom[2] = 0xFF;
    rom[3] = 0xEA;
    std::fs::write(&result, &rom).unwrap();
    result.to_str().unwrap().to_string()
}

fn setup(g: &mut Gba) {
    // Mode 1: BG0 text (4bpp, char 0, screen 31), BG2 affine (8bpp, char 1,
    // screen 16, 256x256), sprites on, 1D OBJ mapping
    g.write_half_internal(IO + 0x00, 0x1541);
    g.write_half_internal(IO + 0x08, 0x1F00);
    g.write_half_internal(IO + 0x0C, 0x5084);
    g.write_half_internal(IO + 0x20, 0x0100); // BG2PA
    g.write_half_internal(IO + 0x26, 0x0100); // BG2PD
    for i in 1u32..=255 {
        g.write_half_internal(0x05000000u32 + 2 * i, ((i * 37) & 0x7FFF) as u16);
        g.write_half_internal(0x05000200u32 + 2 * i, ((i * 91) & 0x7FFF) as u16);
    }
    // BG0 tile 1, every map entry on it
    for i in 0u32..16 {
        g.write_word_internal(0x06000020u32 + 4 * i, 0x12345678u32 + i * 0x01010101u32);
    }
    for i in 0u32..1024 {
        g.write_half_internal(0x0600F800u32 + 2 * i, 1);
    }
    // BG2: tiles 0-255 at char 1 (0x4000 on) are row-numbered, the 32x32 map
    // at screen 16 (0x8000) names tile = row, so each line of the picture
    // shows which BG row it came from
    for t in 0u32..32 {
        for p in 0u32..16 {
            g.write_word_internal(0x06004000u32 + 64 * t + 4 * p, (t * 8 + p / 2 + 1) * 0x01010101u32);
        }
    }
    for r in 0u32..32 {
        for c in 0u32..16 {
            g.write_half_internal(0x06008000u32 + 32 * r + 2 * c, (r | (r << 8)) as u16);
        }
    }
    // One 16x16 sprite at (60, 40), tile 2 of OBJ VRAM
    for i in 0u32..32 {
        g.write_word_internal(0x06010040u32 + 4 * i, 0x11223344u32 + i);
    }
    g.write_half_internal(0x07000000, 40);
    g.write_half_internal(0x07000002, 0x4000 | 60);
    g.write_half_internal(0x07000004, 2);
    for i in 1u32..128 {
        // the rest hidden
        g.write_half_internal(0x07000000u32 + 8 * i, 0x0200);
    }
}

fn pair() -> (Box<Gba>, Box<Gba>) {
    let rom = make_rom();
    let mut a = new_gba("", &rom, false, true, false).unwrap();
    a.post_init().unwrap();
    let mut b = new_gba("", &rom, false, true, false).unwrap();
    b.post_init().unwrap();
    setup(&mut a);
    setup(&mut b);
    for i in 0..4 {
        // settle, so the next clean frame skips
        frame(&mut a, false, -1, None);
        frame(&mut b, true, -1, None);
    }
    (a, b)
}

/// n frames with `poke` on `line` in each; frames must match, and the
/// skipping machine must skip (or redraw) every one of them.
fn same_frames(a: &mut Gba, b: &mut Gba, n: isize, line: isize, poke: Poke, name: &str, expect_static: bool) {
    let mut bad: isize = -1;
    let mut statics = 0;
    for f in 0..n {
        frame(a, false, line, poke);
        frame(b, true, line, poke);
        if a.ppu.frame_static {
            statics += 1;
        }
        if bad < 0 && first_diff(a, b) >= 0 {
            bad = f;
        }
    }
    check(
        bad < 0,
        &format!("{}: frames match", name),
        &if bad >= 0 { format!("frame {}", bad) } else { String::new() },
    );
    if expect_static {
        check(statics == n, &format!("{}: every frame skipped", name), &format!("{}/{}", statics, n));
    } else {
        check(statics == 0, &format!("{}: every frame redrawn", name), &format!("{}/{}", statics, n));
    }
}

fn synthetic() {
    println!("synthetic scene");
    let (mut a, mut b) = pair();
    same_frames(&mut a, &mut b, 3, -1, None, "no writes", true);

    // Same-value stores to every PPU register but the affine reference points
    // (below) and DISPSTAT, with the values setup and the boot left there
    let same_regs = |g: &mut Gba| {
        g.write_half_internal(IO + 0x00, 0x1541);
        g.write_half_internal(IO + 0x08, 0x1F00);
        g.write_half_internal(IO + 0x0C, 0x5084);
        for r in [
            0x10u32, 0x12, 0x14, 0x16, 0x18, 0x1A, 0x1C, 0x1E, 0x22, 0x24, 0x32, 0x34, 0x40, 0x42, 0x44, 0x46, 0x48,
            0x4A, 0x4C, 0x50, 0x52, 0x54,
        ] {
            g.write_half_internal(IO + r, 0);
        }
        // PA and PD of both affine BGs are 0x100 (the BIOS leaves BG3's so)
        for r in [0x20u32, 0x26, 0x30, 0x36] {
            g.write_half_internal(IO + r, 0x0100);
        }
    };
    same_frames(&mut a, &mut b, 3, 0, Some(&same_regs), "same-value registers at V-blank's end", true);
    same_frames(&mut a, &mut b, 3, 200, Some(&same_regs), "same-value registers in V-blank", true);
    let same_mem = |g: &mut Gba| {
        g.write_half_internal(0x0600F800, 2); // BG0 map entry 0 changed...
        g.write_half_internal(0x0600F800, 1); // ...and put back
    };
    same_frames(&mut a, &mut b, 3, 100, Some(&same_mem), "VRAM changed and restored mid-frame", false);
    let same_mem2 = |g: &mut Gba| {
        g.write_half_internal(0x05000002, 37u16);
        g.write_word_internal(0x05000200, 91u32 << 16);
        g.write_half_internal(0x0600F800, 1);
        g.write_word_internal(0x06008020, 0x01010101u32); // BG2 map row 1
        g.write_byte_internal(0x06004000, 1); // 0x0101: what is there
        g.write_word_internal(0x07000000, 40u32 | ((0x4000u32 | 60) << 16));
        g.write_half_internal(0x07000004, 2);
    };
    // one redrawn frame for the changed-and-restored ones above, then static
    frame(&mut a, false, -1, None);
    frame(&mut b, true, -1, None);
    same_frames(&mut a, &mut b, 3, 100, Some(&same_mem2), "same-value PRAM/VRAM/OAM mid-frame", true);

    // Changed values redraw
    // The closures read `k` / `x` at call time: Cells.
    let k = Cell::new(0u16);
    let pal = |g: &mut Gba| g.write_half_internal(0x05000002, 0x7C00u16 ^ k.get());
    for i in 0..3 {
        k.set((i + 1) as u16);
        same_frames(&mut a, &mut b, 1, 120, Some(&pal), &format!("palette change mid-frame #{}", i), false);
    }
    let x = Cell::new(60u16);
    let obj = |g: &mut Gba| g.write_half_internal(0x07000002, 0x4000u16 | x.get());
    for i in 0..3 {
        x.set((61 + i) as u16);
        same_frames(&mut a, &mut b, 1, 30, Some(&obj), &format!("sprite moved mid-frame #{}", i), false);
    }
    let hofs = |g: &mut Gba| g.write_half_internal(IO + 0x10, k.get());
    for i in 0..3 {
        k.set((i + 5) as u16);
        same_frames(&mut a, &mut b, 1, 70, Some(&hofs), &format!("BG0HOFS change mid-frame #{}", i), false);
    }
    let vram = |g: &mut Gba| g.write_byte_internal(0x06000020, k.get() as u8);
    for i in 0..3 {
        k.set((i + 9) as u16);
        same_frames(&mut a, &mut b, 1, 50, Some(&vram), &format!("VRAM byte change mid-frame #{}", i), false);
    }

    // The affine reference: BG2Y written with the value it already holds,
    // 80 lines into the frame, moves the internal point back to it
    (a, b) = pair();
    for g in [&mut *a, &mut *b] {
        g.write_half_internal(IO + 0x00, 0x1441); // BG2 + OBJ only
    }
    for i in 0..2 {
        frame(&mut a, false, -1, None);
        frame(&mut b, true, -1, None);
    }
    same_frames(&mut a, &mut b, 2, -1, None, "affine scene settles", true);
    let refy = |g: &mut Gba| {
        g.write_half_internal(IO + 0x2C, 0);
        g.write_half_internal(IO + 0x2E, 0);
    };
    same_frames(&mut a, &mut b, 3, 80, Some(&refy), "same-value BG2Y mid-frame", false);
    // The same store in V-blank finds the point already reloaded: no change
    frame(&mut a, false, -1, None);
    frame(&mut b, true, -1, None);
    same_frames(&mut a, &mut b, 3, 200, Some(&refy), "same-value BG2Y in V-blank", true);
}

/// The `*.gba` regular files in `dir`, no dotfiles, sorted.
fn walk_gba_files(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !name.ends_with(".gba") {
                continue;
            }
            let p = e.path();
            if p.is_file() {
                out.push(p.to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

fn main() {
    println!("ROMs");
    let mut roms: Vec<String> = Vec::new();
    // The repo's tests/, reached from this crate.
    let tests_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests");
    for f in walk_gba_files(&tests_dir.join("roms")) {
        roms.push(f);
    }
    for item in std::env::var("DINGBAT_RENDER_SKIP_ROMS").unwrap_or_default().split(':') {
        if item.len() == 0 {
            continue;
        }
        if Path::new(item).is_dir() {
            for f in walk_gba_files(Path::new(item)) {
                roms.push(f);
            }
        } else {
            roms.push(item.to_string());
        }
    }
    let frames: isize =
        std::env::var("DINGBAT_RENDER_SKIP_FRAMES").unwrap_or_else(|_| "300".to_string()).parse().unwrap();
    for r in &roms {
        run_rom(r, frames);
    }
    synthetic();
    let _ = std::fs::remove_dir_all(temp_path("dingbat_render_skip"));
    let _ = std::fs::remove_file(temp_path("dingbat_render_skip_synthetic.gba"));
    let n = failures.with(|f| f.get());
    if n == 0 {
        println!("render_skip: all passed");
        std::process::exit(0);
    } else {
        println!("render_skip: {} FAILED", n);
        std::process::exit(1);
    }
}
