//! Differential fuzz for the GBA per-line OBJ candidate list
//! (`ppu.obj_line_mask`, rebuilt only when OAM changes) against the full
//! 128-entry scan (`render_sprites(force_scan = true)`). Randomized OAM tables
//! are biased onto the boundaries: double-size affine sprites, Y wrap through
//! 256, OBJ-window sprites, the per-line OBJ cycle budget. Per table: (1) all
//! 240 `sprite_pixels` plus the two per-line flags must match on all 160
//! lines; (2) the candidate bitmap must match an independent predicate written
//! from the register layout (the scan re-tests y/x rejects, so an
//! over-inclusive mask is invisible to (1)). Coverage counters FAIL if a
//! hazard class never fired.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use std::cell::Cell;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static rng: Cell<u64> = const { Cell::new(0x9E3779B97F4A7C15u64) };
}

fn check(cond: bool, name: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", name);
    } else {
        println!("  [FAIL] {}{}", name, if detail.len() > 0 { format!("  {}", detail) } else { String::new() });
        failures.with(|f| f.set(f.get() + 1));
    }
}

// --- deterministic RNG, independent of emulator state ------------------------
fn nxt() -> u32 {
    rng.with(|r| {
        let mut v = r.get();
        v = v ^ (v << 13);
        v = v ^ (v >> 7);
        v = v ^ (v << 17);
        r.set(v);
        (v >> 32) as u32
    })
}

fn below(n: isize) -> isize {
    (nxt() % (n as u32)) as isize
}
fn pick<T: Copy>(xs: &[T]) -> T {
    xs[below(xs.len() as isize) as usize]
}
fn reseed(s: u64) {
    rng.with(|r| r.set(s));
}

// The OBJ renderer reads OAM, OBJ VRAM (0x10000 up) and DISPCNT/MOSAIC only,
// all overwritten here; the ROM only gives new_cartridge a file to open.
fn make_emu() -> Box<Gba> {
    let rom_path = std::env::temp_dir().join("dingbat_ppuobjlist_synthetic.gba");
    if !rom_path.exists() {
        let mut rom = vec![0u8; 0x8000];
        for i in 0..rom.len() {
            rom[i] = ((i * 11 + 5) & 0xFF) as u8;
        }
        std::fs::write(&rom_path, &rom).unwrap();
    }
    let mut result = new_gba("", rom_path.to_str().unwrap(), false, true, false).unwrap();
    result.post_init().unwrap();
    result
}

// The independent predicate, from the register layout rather than
// obj_geometry, so a wrong sign extension or a forgotten double-size
// doubling shows up as a disagreement.
fn expected_covers(oam: &[u8], s_idx: isize, line: isize) -> bool {
    let o = (s_idx * 8) as usize;
    let attr0 = oam[o] as u16 | ((oam[o + 1] as u16) << 8);
    let attr1 = oam[o + 2] as u16 | ((oam[o + 3] as u16) << 8);
    let rot_scale = (attr0 & 0x0100u16) != 0;
    let dbl_or_off = (attr0 & 0x0200u16) != 0;
    if (!rot_scale) && dbl_or_off {
        return false; // explicitly disabled
    }
    let shape = (attr0 >> 14) as usize;
    if shape == 3 {
        return false; // prohibited: no footprint
    }
    let size = (attr1 >> 14) as usize;
    const W: [[isize; 4]; 3] = [[8, 16, 32, 64], [16, 32, 32, 64], [8, 8, 16, 32]];
    const H: [[isize; 4]; 3] = [[8, 16, 32, 64], [8, 8, 16, 32], [16, 32, 32, 64]];
    let mut w = W[shape][size];
    let mut h = H[shape][size];
    if rot_scale && dbl_or_off {
        // double-size bounding box
        w *= 2;
        h *= 2;
    }
    let y = (attr0 & 0xFFu16) as isize;
    let mut x = (attr1 & 0x1FFu16) as isize;
    if x > 239 {
        x -= 512; // wraps off the left
    }
    if x + w < 0 {
        return false; // entirely off the left edge
    }
    // Y is 8 bits and the vertical range wraps through 256: a 128-tall OBJ at
    // Y>128 covers its first rows at the bottom and the rest at the top
    (line - y + 256) % 256 < h
}

// Y values on every boundary of the wrap logic (0, last visible line, the
// 159/160 threshold, the region that wraps to the top).
const HOT_Y: [isize; 25] =
    [0, 1, 7, 8, 63, 64, 128, 129, 152, 153, 158, 159, 160, 161, 168, 191, 192, 200, 224, 240, 248, 250, 252, 254, 255];
// X values around 0, the right edge, the 239/240 signed threshold, and the
// far-left wrap where a 64-wide sprite is partly on screen.
const HOT_X: [isize; 20] =
    [0, 1, 8, 232, 239, 240, 241, 248, 256, 320, 383, 384, 448, 456, 480, 496, 504, 505, 508, 511];

fn rand_attr0(class: &str) -> u16 {
    let y = pick(&HOT_Y) as u16;
    let mut a0 = y & 0xFFu16;
    match class {
        "affine-double" => a0 = a0 | 0x0300u16, // rot/scale + double-size
        "affine" => a0 = a0 | 0x0100u16,
        "disabled" => a0 = a0 | 0x0200u16, // rot/scale clear + bit 9 = off
        "objwindow" => {
            a0 = a0 | 0x0800u16; // OBJ mode 2
            if below(2) == 0 {
                a0 = a0 | 0x0100u16;
            }
            if below(4) == 0 {
                a0 = a0 | 0x0200u16;
            }
        }
        "shape3" => a0 = a0 | 0xC000u16,
        _ => a0 = a0 | ((below(4) as u16) << 8), // any rot/scale + bit-9 combo
    }
    if class != "objwindow" {
        a0 = a0 | ((below(3) as u16) << 10); // OBJ mode 0/1/2
    }
    if below(3) == 0 {
        a0 = a0 | 0x1000u16; // mosaic
    }
    if below(2) == 0 {
        a0 = a0 | 0x2000u16; // 8bpp
    }
    if class != "shape3" {
        a0 = a0 | ((below(3) as u16) << 14); // shape 0/1/2
    }
    a0
}

fn rand_attr1() -> u16 {
    let mut a1 = (pick(&HOT_X) as u16) & 0x1FFu16;
    a1 = a1 | ((below(32) as u16) << 9); // affine index / flip bits
    a1 = a1 | ((below(4) as u16) << 14); // size
    a1
}

fn rand_attr2() -> u16 {
    let a = below(1024) as u16;
    let b = (below(4) as u16) << 10;
    let c = (below(16) as u16) << 12;
    a | b | c
}

fn fill_oam(oam: &mut [u8], class: &str) {
    for s in 0..128usize {
        let o = s * 8;
        let a0 = if class == "uniform" { (nxt() & 0xFFFF) as u16 } else { rand_attr0(class) };
        let a1 = if class == "uniform" { (nxt() & 0xFFFF) as u16 } else { rand_attr1() };
        let a2 = if class == "uniform" { (nxt() & 0xFFFF) as u16 } else { rand_attr2() };
        oam[o + 0] = (a0 & 0xFF) as u8;
        oam[o + 1] = (a0 >> 8) as u8;
        oam[o + 2] = (a1 & 0xFF) as u8;
        oam[o + 3] = (a1 >> 8) as u8;
        oam[o + 4] = (a2 & 0xFF) as u8;
        oam[o + 5] = (a2 >> 8) as u8;
        // bytes 6-7 are the affine parameter for this slot; always randomised so
        // affine sprites get real (often degenerate) transforms
        oam[o + 6] = (nxt() & 0xFF) as u8;
        oam[o + 7] = (nxt() & 0xFF) as u8;
    }
}

/// 128 sprites all covering one line, most 64 wide, so the per-line OBJ
/// cycle budget runs out partway down OAM (the Famicom Mini masking-sprite
/// case); the candidate list must reproduce the identical cutoff.
fn fill_oam_crowd(oam: &mut [u8], line: isize) {
    for s in 0..128usize {
        let o = s * 8;
        let mut a0 = (core::cmp::max(0, line - below(8)) as u16) & 0xFFu16;
        if below(4) == 0 {
            a0 = a0 | 0x0300u16; // some affine (2x the charge)
        }
        a0 = a0 | ((below(3) as u16) << 10);
        let a1 = (below(240) as u16) | 0xC000u16; // size 3 => 64 wide
        let a2 = rand_attr2();
        oam[o + 0] = (a0 & 0xFF) as u8;
        oam[o + 1] = (a0 >> 8) as u8;
        oam[o + 2] = (a1 & 0xFF) as u8;
        oam[o + 3] = (a1 >> 8) as u8;
        oam[o + 4] = (a2 & 0xFF) as u8;
        oam[o + 5] = (a2 >> 8) as u8;
        oam[o + 6] = (nxt() & 0xFF) as u8;
        oam[o + 7] = (nxt() & 0xFF) as u8;
    }
}

/// OBJ always enabled (bit 12); mode, 1D/2D mapping, frame select and the
/// H-blank-interval-free bit (which halves the OBJ cycle budget) all vary.
fn rand_dispcnt() -> u16 {
    let mut d = below(6) as u16; // bg_mode 0-5
    d = d | 0x1000u16; // OBJ enable
    if below(2) == 0 {
        d = d | 0x0020u16; // hblank_interval_free
    }
    if below(2) == 0 {
        d = d | 0x0040u16; // obj_mapping_1d
    }
    if below(4) == 0 {
        d = d | 0x0010u16; // display_frame_select
    }
    d
}

// Rendering one line each way and comparing.
#[derive(Clone, Copy)]
struct LineResult {
    pixels: [SpritePixel; 240],
    objwin: bool,
    blend: bool,
}

fn render_line(gba: &mut Gba, line: isize, force_scan: bool) -> LineResult {
    gba.ppu.vcount = line as u16;
    for c in 0..=239usize {
        gba.ppu.sprite_pixels[c] = SPRITE_PIXEL_DEFAULT;
    }
    gba.ppu.line_obj_window = false;
    gba.ppu.line_sprite_blend = false;
    gba.render_sprites(force_scan);
    LineResult { pixels: gba.ppu.sprite_pixels, objwin: gba.ppu.line_obj_window, blend: gba.ppu.line_sprite_blend }
}

/// A SpritePixel as `(priority: .., palette: .., blends: .., window: ..)`.
fn sp_str(p: SpritePixel) -> String {
    format!("(priority: {}, palette: {}, blends: {}, window: {})", p.priority, p.palette, p.blends, p.window)
}

fn diff(a: &LineResult, b: &LineResult) -> String {
    if a.objwin != b.objwin {
        return format!("line_obj_window {} vs {}", a.objwin, b.objwin);
    }
    if a.blend != b.blend {
        return format!("line_sprite_blend {} vs {}", a.blend, b.blend);
    }
    for c in 0..=239usize {
        if a.pixels[c] != b.pixels[c] {
            return format!("col {}: {} vs {}", c, sp_str(a.pixels[c]), sp_str(b.pixels[c]));
        }
    }
    String::new()
}

// Coverage: how many times each interesting situation was actually rendered.
// The counters live in one struct owned by main.
#[derive(Default)]
struct Cov {
    cov_sprite_px: isize,            // a coloured OBJ pixel landed
    cov_window_px: isize,            // an OBJ-window pixel landed
    cov_blend_px: isize,             // a semi-transparent OBJ pixel landed
    cov_budget: isize,               // the OBJ cycle budget cut the list short
    cov_dbl_only: isize,             // a line covered ONLY because of double-size doubling
    cov_wrap_y: isize,               // a line covered by a sprite whose raw Y is > 159
    cov_wrap_128: isize,             // a top line covered by a 128-tall sprite at Y 129-159
    cov_wrap_x: isize,               // an on-line sprite whose raw X is > 239
    cov_candidates: isize,           // total candidate bits set
    cov_lines: isize,                // lines rendered
    cov_mosaic: isize,               // on-line sprites with the OBJ mosaic bit set
    cov_shape3: isize,               // on-line attempts at the prohibited shape 3
    cov_shape_size: [[isize; 4]; 3], // every legal shape x size combo
    cov_map1d: isize,                // tables rendered with 1D OBJ mapping
    cov_map2d: isize,                // ...and with 2D
    cov_8bpp: isize,                 // on-line 256-colour sprites
    cov_hbfree: isize,               // tables with the halved (954) OBJ cycle budget
}

fn note_coverage(cov: &mut Cov, oam: &[u8], line: isize, r: &LineResult) {
    cov.cov_lines += 1;
    for c in 0..=239usize {
        if r.pixels[c].palette != 0 {
            cov.cov_sprite_px += 1;
        }
        if r.pixels[c].window {
            cov.cov_window_px += 1;
        }
        if r.pixels[c].blends {
            cov.cov_blend_px += 1;
        }
    }
    for s in 0..128isize {
        let o = (s * 8) as usize;
        let attr0 = oam[o] as u16 | ((oam[o + 1] as u16) << 8);
        let attr1 = oam[o + 2] as u16 | ((oam[o + 3] as u16) << 8);
        if (attr0 >> 14) as isize == 3 && (attr0 & 0x0300u16) != 0x0200u16 {
            cov.cov_shape3 += 1;
        }
        if !expected_covers(oam, s, line) {
            continue;
        }
        cov.cov_candidates += 1;
        if (attr0 & 0xFFu16) as isize > 159 {
            cov.cov_wrap_y += 1;
        }
        if (129..=159).contains(&((attr0 & 0xFFu16) as isize)) && line < 32 {
            cov.cov_wrap_128 += 1;
        }
        if (attr1 & 0x1FFu16) as isize > 239 {
            cov.cov_wrap_x += 1;
        }
        if (attr0 & 0x1000u16) != 0 {
            cov.cov_mosaic += 1;
        }
        if (attr0 & 0x2000u16) != 0 {
            cov.cov_8bpp += 1;
        }
        cov.cov_shape_size[(attr0 >> 14) as usize][(attr1 >> 14) as usize] += 1;
        if (attr0 & 0x0300u16) == 0x0300u16 {
            // covered now; would the un-doubled box have covered it?
            let shape = (attr0 >> 14) as usize;
            if shape != 3 {
                let size = (attr1 >> 14) as usize;
                const H: [[isize; 4]; 3] = [[8, 16, 32, 64], [8, 8, 16, 32], [16, 32, 32, 64]];
                let h = H[shape][size];
                let y = (attr0 & 0xFFu16) as isize;
                if !((line - y + 256) % 256 < h) {
                    cov.cov_dbl_only += 1;
                }
            }
        }
    }
}

/// Recompute the budget walk to tell whether the cutoff actually fired.
fn obj_budget_exhausted(gba: &Gba, oam: &[u8], line: isize) -> bool {
    let mut budget: isize = if gba.ppu.dispcnt.hblank_interval_free() { 954 } else { 1210 };
    for s in 0..128isize {
        if budget <= 0 {
            return true;
        }
        if !expected_covers(oam, s, line) {
            continue;
        }
        let o = (s * 8) as usize;
        let attr0 = oam[o] as u16 | ((oam[o + 1] as u16) << 8);
        let attr1 = oam[o + 2] as u16 | ((oam[o + 3] as u16) << 8);
        let shape = (attr0 >> 14) as usize;
        let size = (attr1 >> 14) as usize;
        const W: [[isize; 4]; 3] = [[8, 16, 32, 64], [16, 32, 32, 64], [8, 8, 16, 32]];
        let mut w = W[shape][size];
        if (attr0 & 0x0300u16) == 0x0300u16 {
            w *= 2;
        }
        if (attr0 & 0x0100u16) != 0 {
            budget -= 10 + 2 * w;
        } else {
            budget -= w;
        }
    }
    false
}

fn mask_bit(gba: &Gba, line: isize, s: isize) -> bool {
    (gba.ppu.obj_line_mask[line as usize][(s >> 6) as usize] & (1u64 << ((s & 63) as u32))) != 0
}

// 1. The main differential sweep.
fn test_differential(emu: &mut Gba, cov: &mut Cov, tables: isize) {
    println!("Differential: candidate list vs full 128-entry scan");
    const CLASSES: [&str; 7] = ["uniform", "mixed", "affine", "affine-double", "disabled", "objwindow", "shape3"];
    let mut mismatches = 0;
    let mut mask_mismatches = 0;
    let mut first_detail = String::new();
    let mut first_mask_detail = String::new();
    for t in 0..tables {
        let class = CLASSES[(t % CLASSES.len() as isize) as usize];
        fill_oam(&mut emu.ppu.oam[..], class);
        let dc = rand_dispcnt();
        emu.ppu.dispcnt = DISPCNT(dc);
        if (dc & 0x0040u16) != 0 {
            cov.cov_map1d += 1;
        } else {
            cov.cov_map2d += 1;
        }
        if (dc & 0x0020u16) != 0 {
            cov.cov_hbfree += 1;
        }
        emu.ppu.mosaic = MOSAIC((nxt() & 0xFFFF) as u16);
        emu.oam_touched();
        emu.latch_oam();
        emu.ppu.obj_list_rebuilds = 0;
        for line in 0..=159isize {
            let listed = render_line(emu, line, false);
            let scanned = render_line(emu, line, true);
            let d = diff(&listed, &scanned);
            if d.len() > 0 {
                mismatches += 1;
                if first_detail.len() == 0 {
                    first_detail = format!("table {} ({}) line {}: {}", t, class, line, d);
                }
            }
            note_coverage(cov, &emu.ppu.oam[..], line, &scanned);
            if obj_budget_exhausted(emu, &emu.ppu.oam[..], line) {
                cov.cov_budget += 1;
            }
            // (2) the mask itself, against the independent predicate
            for s in 0..128isize {
                let bit_set = mask_bit(emu, line, s);
                if bit_set != expected_covers(&emu.ppu.oam[..], s, line) {
                    mask_mismatches += 1;
                    if first_mask_detail.len() == 0 {
                        first_mask_detail = format!(
                            "table {} ({}) line {} entry {}: mask={} expected={}",
                            t, class, line, s, bit_set, !bit_set
                        );
                    }
                }
            }
        }
    }
    check(
        mismatches == 0,
        &format!("pixel-identical over {} OAM tables x 160 lines", tables),
        &if mismatches > 0 {
            format!("{} mismatching lines; first: {}", mismatches, first_detail)
        } else {
            String::new()
        },
    );
    check(mask_mismatches == 0, "candidate bitmap matches the independent coverage predicate", &first_mask_detail);
}

// 2. The OBJ cycle budget cutoff.
fn test_budget(emu: &mut Gba, tables: isize) {
    println!("OBJ cycle budget: the drop point must be identical");
    let mut mismatches = 0;
    let mut exhausted = 0;
    let mut detail = String::new();
    for t in 0..tables {
        let line = below(160);
        fill_oam_crowd(&mut emu.ppu.oam[..], line);
        emu.ppu.dispcnt = DISPCNT(rand_dispcnt());
        emu.ppu.mosaic = MOSAIC((nxt() & 0xFFFF) as u16);
        emu.oam_touched();
        emu.latch_oam();
        emu.ppu.obj_list_rebuilds = 0;
        for l in core::cmp::max(0, line - 4)..=core::cmp::min(159, line + 4) {
            let listed = render_line(emu, l, false);
            let scanned = render_line(emu, l, true);
            let d = diff(&listed, &scanned);
            if d.len() > 0 {
                mismatches += 1;
                if detail.len() == 0 {
                    detail = format!("table {} line {}: {}", t, l, d);
                }
            }
            if obj_budget_exhausted(emu, &emu.ppu.oam[..], l) {
                exhausted += 1;
            }
        }
    }
    check(mismatches == 0, "128 crowded sprites, budget exhausted: identical", &detail);
    check(
        exhausted > tables / 4,
        &format!("the budget cutoff actually fired ({} lines)", exhausted),
        "the crowding generator is not crowding",
    );
}

// 3. Mid-frame OAM writes through the real bus paths. OAM byte writes are
// discarded by hardware, so halfword and word writes are the only entries
// (DMA and the cheat engine funnel through them); writing through
// write_half_internal/write_word_internal exercises the same hook a game does.
fn test_midframe(emu: &mut Gba, frames: isize) {
    println!("Mid-frame OAM writes: invalidation via the bus write paths");
    let mut mismatches = 0;
    let mut writes = 0;
    let mut detail = String::new();
    for f in 0..frames {
        fill_oam(&mut emu.ppu.oam[..], "mixed");
        emu.ppu.dispcnt = DISPCNT(rand_dispcnt());
        emu.ppu.mosaic = MOSAIC((nxt() & 0xFFFF) as u16);
        emu.oam_touched();
        emu.latch_oam();
        emu.ppu.obj_list_rebuilds = 0;
        for line in 0..=159isize {
            // A burst of OAM traffic before this line renders, the way an H-blank
            // DMA or a sprite-disable-midline routine does it.
            let n = below(4);
            for _ in 0..n {
                let s = below(128);
                let attr = below(3);
                let addr32 = 0x07000000u32 + (s * 8 + attr * 2) as u32;
                if below(2) == 0 {
                    let v = if attr == 0 {
                        rand_attr0("mixed")
                    } else if attr == 1 {
                        rand_attr1()
                    } else {
                        rand_attr2()
                    };
                    emu.write_half_internal(addr32, v);
                } else {
                    let lo = if attr == 0 {
                        rand_attr0("mixed")
                    } else if attr == 1 {
                        rand_attr1()
                    } else {
                        rand_attr2()
                    };
                    let hi = rand_attr2();
                    emu.write_word_internal(addr32 & !3u32, lo as u32 | ((hi as u32) << 16));
                }
                writes += 1;
            }
            emu.latch_oam(); // the line boundary the writes wait for
            // The candidate path runs FIRST so it sees whatever mask state the writes
            // left; force_scan never touches the mask, so it cannot repair a stale one.
            let listed = render_line(emu, line, false);
            let scanned = render_line(emu, line, true);
            let d = diff(&listed, &scanned);
            if d.len() > 0 {
                mismatches += 1;
                if detail.len() == 0 {
                    detail = format!("frame {} line {}: {}", f, line, d);
                }
            }
        }
    }
    check(mismatches == 0, &format!("OAM rewritten between scanlines ({} writes): identical", writes), &detail);
}

// 4. The rebuild-storm fallback: past OBJ_LIST_REBUILD_LIMIT rebuilds in one
// frame the renderer stops trusting the mask and scans. Must be correct AND
// reachable.
fn test_rebuild_guard(emu: &mut Gba) {
    println!("Rebuild-storm fallback");
    let mut mismatches = 0;
    let mut rebuilds_seen = 0;
    let mut detail = String::new();
    for f in 0..8 {
        fill_oam(&mut emu.ppu.oam[..], "mixed");
        emu.ppu.dispcnt = DISPCNT(rand_dispcnt());
        emu.oam_touched();
        emu.latch_oam();
        emu.ppu.obj_list_rebuilds = 0;
        for line in 0..=159isize {
            // Dirty EVERY line, which is the pathological case the guard exists for
            let a = 0x07000000u32 + (below(128) * 8) as u32;
            let v = rand_attr0("mixed");
            emu.write_half_internal(a, v);
            emu.latch_oam();
            let listed = render_line(emu, line, false);
            let scanned = render_line(emu, line, true);
            let d = diff(&listed, &scanned);
            if d.len() > 0 {
                mismatches += 1;
                if detail.len() == 0 {
                    detail = format!("frame {} line {}: {}", f, line, d);
                }
            }
        }
        rebuilds_seen = emu.ppu.obj_list_rebuilds;
    }
    check(mismatches == 0, "OAM dirtied on all 160 lines: identical", &detail);
    check(
        rebuilds_seen == OBJ_LIST_REBUILD_LIMIT,
        &format!("rebuilds capped at OBJ_LIST_REBUILD_LIMIT ({})", rebuilds_seen),
        "guard did not engage",
    );
}

// 4b. OAM writers that are NOT bus writes: the HLE RegisterRamReset SWI's
// OAM clear and save-state load. After the mutation the cached mask must
// either still be marked dirty or agree with a fresh rebuild; a missing hook
// leaves it clean AND stale.
fn mask_is_consistent(gba: &mut Gba) -> bool {
    if gba.ppu.obj_list_dirty {
        return true;
    }
    let cached = gba.ppu.obj_line_mask;
    gba.rebuild_obj_lines();
    cached == gba.ppu.obj_line_mask
}

// 4b. The sprite scan reads OAM as it stood at the last line's end: a write
// reaches sprites only once latch_oam (start_hblank) copies it, so an
// H-blank OAM write moves a sprite from the second line after it (mGBA
// suite Video tests, "OAM Update Delay").
fn test_oam_view_latch(emu: &mut Gba) {
    println!("OAM writes reach the sprite scan at the next latch");
    emu.ppu.dispcnt = DISPCNT(0x1000u16);
    emu.ppu.mosaic = MOSAIC(0u16);
    for i in 0..emu.ppu.oam.len() {
        emu.ppu.oam[i] = 0;
    }
    for i in 0..128usize {
        emu.ppu.oam[i * 8 + 1] = 0x02; // every entry disabled
    }
    emu.oam_touched();
    emu.latch_oam();
    // Entry 0: a 16x16 sprite at (0, 40)
    emu.ppu.oam[0] = 40;
    emu.ppu.oam[1] = 0x00;
    emu.ppu.oam[2] = 0;
    emu.ppu.oam[3] = 0x40;
    emu.oam_touched();
    let before = render_line(emu, 40, false);
    let mut drawn_before = false;
    for c in 0..=239usize {
        if before.pixels[c] != SPRITE_PIXEL_DEFAULT {
            drawn_before = true;
        }
    }
    check(emu.ppu.oam_view_stale && !drawn_before, "an OAM write alone does not reach the scan", "");
    emu.latch_oam();
    let after = render_line(emu, 40, false);
    let mut seen = false;
    for c in 0..=15usize {
        if after.pixels[c].priority != 4 {
            seen = true;
        }
    }
    let c = !emu.ppu.oam_view_stale && seen && mask_is_consistent(emu);
    check(c, "latch_oam hands it to the scan and the candidate list", "");
}

fn test_nonbus_writers(emu: &mut Gba) {
    println!("OAM writers that are not bus writes");
    // --- HLE RegisterRamReset (SWI 0x01) with the OAM bit set ---
    fill_oam(&mut emu.ppu.oam[..], "mixed");
    emu.ppu.dispcnt = DISPCNT(0x1000u16);
    emu.oam_touched();
    emu.latch_oam();
    emu.ppu.obj_list_rebuilds = 0;
    emu.rebuild_obj_lines(); // cache a mask of the pre-reset OAM
    let mut pre_nonempty = false;
    for line in 0..=159usize {
        if emu.ppu.obj_line_mask[line][0] != 0 || emu.ppu.obj_line_mask[line][1] != 0 {
            pre_nonempty = true;
        }
    }
    // RegisterRamReset reads its number from the caller's `swi`: execute a
    // real `swi 0x01` from IWRAM and let the CPU run back out to the `b .`
    // after it
    const at: u32 = 0x03000100u32;
    emu.write_word_internal(at, 0xEF010000u32); // swi 0x01 (ARM)
    emu.write_word_internal(at + 4, 0xEAFFFFFEu32); // b .
    emu.cpu.cpsr.set_thumb(false);
    emu.cpu.r[0] = 0x10u32; // bit 4 = OAM
    let _ = emu.set_reg(15, at);
    let mut returned = false;
    for i in 0..200_000 {
        emu.tick();
        if emu.cpu.r[15] >= at + 4 && emu.cpu.r[15] < at + 16 {
            returned = true;
            break;
        }
    }
    check(returned, "RegisterRamReset(OAM) returned to its caller", "the routine never came back out of the BIOS");
    emu.latch_oam(); // the next line start takes it
    let mut oam_cleared = true;
    for &b in emu.ppu.oam.iter() {
        if b != 0 {
            oam_cleared = false;
        }
    }
    check(
        oam_cleared && pre_nonempty,
        "RegisterRamReset(OAM) cleared OAM behind the bus",
        "the SWI did not run, so the check below is vacuous",
    );
    let c = mask_is_consistent(emu);
    check(c, "RegisterRamReset(OAM) invalidated the candidate list", "stale mask survived an OAM clear");

    // --- save-state load ---
    emu.ppu.obj_list_rebuilds = 0;
    fill_oam(&mut emu.ppu.oam[..], "mixed");
    emu.oam_touched();
    emu.latch_oam();
    emu.rebuild_obj_lines();
    let state_path = std::env::temp_dir().join("dingbat_ppuobjlist.state");
    let saved = emu.save_state(state_path.to_str().unwrap(), false); // a state whose OAM is this table
    check(saved, "save state written", "");
    fill_oam(&mut emu.ppu.oam[..], "affine-double"); // now make the live OAM different
    emu.oam_touched();
    emu.latch_oam();
    emu.rebuild_obj_lines(); // ...and cache a mask matching THAT
    let bytes = std::fs::read(&state_path).unwrap();
    let loaded = emu.load_state_bytes(&bytes);
    check(loaded, "save state loaded", "");
    let c = mask_is_consistent(emu);
    check(c, "save-state load invalidated the candidate list", "stale mask survived a state load");
    let _ = std::fs::remove_file(&state_path);
}

// 4c. Famicom Mini Akumajou Dracula (docs/dev/playtest-bugs.md §97): four
// 128-tall OBJs (64x64 affine, double size) at Y=154, X=239 burn the 954
// cycles of an H-blank-free line on lines 0-25, so the four full-width masks
// after them in OAM (32x32 affine double, Y=218) never draw there.
fn test_y_wrap_budget(emu: &mut Gba) {
    println!("128-tall OBJs at Y=154 wrap to the top and spend the OBJ budget");
    for i in 0..emu.ppu.oam.len() {
        emu.ppu.oam[i] = 0;
    }
    for i in 0..128usize {
        emu.ppu.oam[i * 8 + 1] = 0x02; // every entry disabled
    }
    fn put(oam: &mut [u8], s: usize, a0: u16, a1: u16, a2: u16) {
        let o = s * 8;
        oam[o + 0] = (a0 & 0xFF) as u8;
        oam[o + 1] = (a0 >> 8) as u8;
        oam[o + 2] = (a1 & 0xFF) as u8;
        oam[o + 3] = (a1 >> 8) as u8;
        oam[o + 4] = (a2 & 0xFF) as u8;
        oam[o + 5] = (a2 >> 8) as u8;
    }
    for k in 0..=3usize {
        // burners: square, affine + double size, Y=154; size 3, X=239, group 0
        put(&mut emu.ppu.oam[..], 64 + k, 0x0300u16 | 154, 0xC000u16 | 239, 0);
        // masks: square, affine + double size, Y=218; size 2, X=64k, group 0;
        // tile 512 (OBJ VRAM 0x14000), palette bank 0
        put(&mut emu.ppu.oam[..], 68 + k, 0x0300u16 | 218, 0x8000u16 | (64 * k) as u16, 512);
    }
    // affine group 0 = identity (parameters live in entries 0-3's last word)
    for (j, v) in [0x100u16, 0, 0, 0x100].into_iter().enumerate() {
        emu.ppu.oam[j * 8 + 6] = (v & 0xFF) as u8;
        emu.ppu.oam[j * 8 + 7] = (v >> 8) as u8;
    }
    // the masks' tiles: every 4bpp pixel index 1
    for i in 0x14000..0x14000 + 32 * 32 {
        emu.ppu.vram[i] = 0x11;
    }
    emu.ppu.mosaic = MOSAIC(0u16);
    fn mask_cols(gba: &mut Gba, line: isize, force_scan: bool) -> isize {
        let mut result = 0;
        let r = render_line(gba, line, force_scan);
        for c in 0..=239usize {
            if r.pixels[c].palette == 1 {
                result += 1;
            }
        }
        result
    }
    for hbfree in [true, false] {
        emu.ppu.dispcnt = DISPCNT(if hbfree { 0x1060u16 } else { 0x1040u16 });
        emu.oam_touched();
        emu.latch_oam();
        emu.ppu.obj_list_rebuilds = 0;
        let mut drawn_top = 0;
        let mut listed_vs_scan = true;
        for line in 0..=25isize {
            let n = mask_cols(emu, line, false);
            if n != mask_cols(emu, line, true) {
                listed_vs_scan = false;
            }
            drawn_top += n;
        }
        if hbfree {
            check(
                drawn_top == 0 && listed_vs_scan,
                "H-blank free (954 cycles): the masks never draw on lines 0-25",
                &format!("{} mask pixels drawn", drawn_top),
            );
        } else {
            // 1210 cycles: 4 x 266 = 1064 leaves 146, one 138-cycle mask leaves 8,
            // and the next one starts on that and draws in full (the exhausting
            // sprite is not cut). Identity parameters put each 32x32 texture in
            // the middle of its 64x64 box: rows 16-47 = lines 234-265, so 32
            // pixels on lines 0-9 for each of the two
            check(
                drawn_top == 2 * 32 * 10 && listed_vs_scan,
                "1210 cycles: two masks still start after the burners",
                &format!("{} mask pixels drawn, expected {}", drawn_top, 2 * 32 * 10),
            );
        }
    }
    let mut on_bottom = 0;
    for line in 154..=159isize {
        for s in 64..=67isize {
            if mask_bit(emu, line, s) {
                on_bottom += 1;
            }
        }
    }
    check(
        on_bottom == 6 * 4,
        "their first rows stay on lines 154-159 (the 8-bit Y test)",
        &format!("{} of 24 line bits", on_bottom),
    );
}

// 5. Negative control: corrupt the mask by hand and confirm both detectors
// notice, the pixel diff (a dropped sprite) and the predicate (a wrong bit).
fn test_negative_control(emu: &mut Gba) {
    println!("Negative control: a deliberately broken mask must be caught");
    let mut caught_pixels = false;
    let mut caught_predicate = false;
    for attempt in 0..400 {
        fill_oam(&mut emu.ppu.oam[..], "mixed");
        emu.ppu.dispcnt = DISPCNT(0x1000u16); // mode 0, OBJ on
        emu.ppu.mosaic = MOSAIC(0u16);
        emu.oam_touched();
        emu.latch_oam();
        emu.ppu.obj_list_rebuilds = 0;
        emu.rebuild_obj_lines();
        for line in 0..=159isize {
            // Clear a set bit: "a sprite the list forgot"
            let mut victim: isize = -1;
            for s in 0..128isize {
                if mask_bit(emu, line, s) {
                    victim = s;
                    break;
                }
            }
            if victim < 0 {
                continue;
            }
            let l = line as usize;
            let saved = emu.ppu.obj_line_mask[l];
            emu.ppu.obj_line_mask[l][(victim >> 6) as usize] =
                emu.ppu.obj_line_mask[l][(victim >> 6) as usize] & !(1u64 << ((victim & 63) as u32));
            if expected_covers(&emu.ppu.oam[..], victim, line) {
                caught_predicate = true;
            }
            emu.ppu.obj_list_dirty = false; // stop the renderer repairing it
            let listed = render_line(emu, line, false);
            let scanned = render_line(emu, line, true);
            if diff(&listed, &scanned).len() > 0 {
                caught_pixels = true;
            }
            emu.ppu.obj_line_mask[l] = saved;
            if caught_pixels && caught_predicate {
                break;
            }
        }
        if caught_pixels && caught_predicate {
            break;
        }
    }
    check(caught_pixels, "clearing a candidate bit changes the rendered line", "the pixel comparison is vacuous");
    check(caught_predicate, "clearing a candidate bit disagrees with the predicate", "the mask comparison is vacuous");
}

// 6. Coverage assertions.
fn test_coverage(cov: &Cov) {
    println!("Hazard-class coverage (a fuzz that never hits a case proves nothing)");
    check(cov.cov_candidates > 100000, &format!("candidates rendered: {}", cov.cov_candidates), "");
    check(cov.cov_sprite_px > 10000, &format!("coloured OBJ pixels drawn: {}", cov.cov_sprite_px), "");
    check(cov.cov_window_px > 1000, &format!("OBJ-window pixels drawn: {}", cov.cov_window_px), "");
    check(cov.cov_blend_px > 1000, &format!("semi-transparent OBJ pixels drawn: {}", cov.cov_blend_px), "");
    check(
        cov.cov_dbl_only > 100,
        &format!("lines covered ONLY by the double-size box: {}", cov.cov_dbl_only),
        "double-size bounding box never mattered",
    );
    check(cov.cov_wrap_y > 1000, &format!("on-line sprites with raw Y > 159: {}", cov.cov_wrap_y), "");
    check(
        cov.cov_wrap_128 > 100,
        &format!("top lines covered by a 128-tall sprite at Y 129-159: {}", cov.cov_wrap_128),
        "",
    );
    check(cov.cov_wrap_x > 1000, &format!("on-line sprites with raw X > 239: {}", cov.cov_wrap_x), "");
    check(cov.cov_budget > 100, &format!("lines where the OBJ budget ran out: {}", cov.cov_budget), "");
    check(cov.cov_mosaic > 1000, &format!("on-line mosaic sprites: {}", cov.cov_mosaic), "");
    check(cov.cov_8bpp > 1000, &format!("on-line 256-colour sprites: {}", cov.cov_8bpp), "");
    check(cov.cov_shape3 > 100, &format!("prohibited shape-3 entries seen: {}", cov.cov_shape3), "");
    check(
        cov.cov_map1d > 10 && cov.cov_map2d > 10,
        &format!("both OBJ VRAM mappings used (1D {} / 2D {})", cov.cov_map1d, cov.cov_map2d),
        "",
    );
    check(cov.cov_hbfree > 10, &format!("the halved 954-cycle OBJ budget used on {} tables", cov.cov_hbfree), "");
    let mut missing = String::new();
    for shape in 0..=2usize {
        for size in 0..=3usize {
            if cov.cov_shape_size[shape][size] < 100 {
                missing.push_str(&format!(" {}/{}", shape, size));
            }
        }
    }
    check(
        missing.len() == 0,
        "all 12 shape x size combinations rendered on a line",
        &format!("under-covered:{}", missing),
    );
}

fn main() {
    let heavy = std::env::var("OBJLIST_HEAVY").unwrap_or_default() == "1";
    // 5000 tables x 160 lines is ~3.4 s; OBJLIST_HEAVY=1 raises it to 20000
    // (~14 s), for a change to the geometry or invalidation logic.
    let tables: isize = if heavy { 20000 } else { 5000 };
    let mut emu = make_emu();
    // OBJ VRAM: random, then biased so many 4bpp nibbles are index 0
    // (transparent) and the priority / first-writer-wins logic is exercised.
    reseed(0x243F6A8885A308D3u64);
    for i in 0..emu.ppu.vram.len() {
        emu.ppu.vram[i] = nxt() as u8;
    }
    for i in 0x10000..emu.ppu.vram.len() {
        if (nxt() & 3) == 0 {
            emu.ppu.vram[i] = 0;
        }
    }

    let mut cov = Cov::default();
    reseed(0xB5026F5AA96619E9u64);
    test_differential(&mut emu, &mut cov, tables);
    test_budget(&mut emu, tables / 4);
    test_midframe(&mut emu, core::cmp::max(4, tables / 100));
    test_rebuild_guard(&mut emu);
    test_oam_view_latch(&mut emu);
    test_nonbus_writers(&mut emu);
    test_y_wrap_budget(&mut emu);
    test_negative_control(&mut emu);
    test_coverage(&cov);

    let _ = std::fs::remove_file(std::env::temp_dir().join("dingbat_ppuobjlist_synthetic.gba"));
    println!();
    let n = failures.with(|f| f.get());
    if n == 0 {
        println!("ppuobjlist: all checks passed");
        std::process::exit(0);
    } else {
        println!("ppuobjlist: {} FAILED", n);
        std::process::exit(1);
    }
}
