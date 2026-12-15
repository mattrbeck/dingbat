//! Equivalence tests for the SWAR 4bpp BG tile-row unpacker
//! (`unpack_bg4_span`) against its scalar fallback (`unpack_bg4_span_scalar`),
//! and the whole text-BG renderer three ways.
//!
//! Part 1 enumerates the unpacker's inputs (row word, bank, flip, x_in_tile,
//! span) against the scalar fallback; only the whole-word fuzz is sampled.
//! Part 2 renders scanlines with render_reg_bg, render_reg_bg_scalar and an
//! independent model written from the register layout, covering what the
//! unpacker leaves to the renderer (tile_base >= 0x10000, 8bpp, mosaic,
//! wraparound, screen_size). Part 3 is the opt-in full 2^32 sweep.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use std::cell::{Cell, RefCell};

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static rng: Cell<u64> = const { Cell::new(0x243F6A8885A308D3u64) };
    // buf_fast / buf_ref.
    static bufs: RefCell<([u8; 16], [u8; 16])> = const { RefCell::new(([0; 16], [0; 16])) };
}

fn check(cond: bool, name: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", name);
    } else {
        println!("  [FAIL] {}{}", name, if detail.len() > 0 { format!("  {}", detail) } else { String::new() });
        failures.with(|f| f.set(f.get() + 1));
    }
}

// --- deterministic RNG --------------------------------------------------------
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
fn reseed(s: u64) {
    rng.with(|r| r.set(s));
}

// =============================================================================
// PART 1 — the span unpacker, against its own scalar fallback
// =============================================================================

const SENTINEL: u8 = 0xCCu8;

// Both buffers are 16 bytes with the span at offset 4, so a store outside
// [4, 4+span) disturbs the sentinel. The SWAR path always stores 8 bytes and
// is gated on span == 8 because layer_palettes rows are adjacent 240-byte rows.
const OFS: isize = 4;

fn compare_span(row: u32, x_in_tile: isize, span: isize, flip: isize, bank: u8) -> bool {
    bufs.with(|b| {
        let (buf_fast, buf_ref) = &mut *b.borrow_mut();
        for i in 0..16 {
            buf_fast[i] = SENTINEL;
            buf_ref[i] = SENTINEL;
        }
        let at = OFS as usize..(OFS + span) as usize;
        unpack_bg4_span(&mut buf_fast[at.clone()], row, x_in_tile as usize, flip as usize, bank);
        unpack_bg4_span_scalar(&mut buf_ref[at], row, x_in_tile as usize, flip as usize, bank);
        buf_fast == buf_ref
    })
}

fn describe(row: u32, x_in_tile: isize, span: isize, flip: isize, bank: u8) -> String {
    bufs.with(|b| {
        let (buf_fast, buf_ref) = &*b.borrow();
        format!(
            "row={:08X} x={} span={} flip={} bank={:02X}\n    fast={:?}\n    ref ={:?}",
            row, x_in_tile, span, flip, bank, buf_fast, buf_ref
        )
    })
}

// 1.1 every reachable (x_in_tile, span) shape, exhaustive over shapes, bank
// and flip; rows are a fixed adversarial set plus PRNG.
fn test_shapes() {
    println!("every reachable (x_in_tile, span) shape, both flips, all 16 banks");
    reseed(0x9E3779B97F4A7C15u64);
    let mut rows: Vec<u32> = vec![
        0x00000000u32,
        0xFFFFFFFFu32,
        0x0F0F0F0Fu32,
        0xF0F0F0F0u32,
        0x01234567u32,
        0x89ABCDEFu32,
        0x11111111u32,
        0x88888888u32,
    ];
    for _ in 0..120 {
        rows.push(nxt());
    }
    let mut bad = String::new();
    let mut shapes = 0;
    for x_in_tile in 0..=7isize {
        for span in 1..=(8 - x_in_tile) {
            shapes += 1;
            for flip in [0isize, 7] {
                for b in 0u8..=15u8 {
                    for &row in rows.iter() {
                        if !compare_span(row, x_in_tile, span, flip, b << 4) {
                            if bad.len() == 0 {
                                bad = describe(row, x_in_tile, span, flip, b << 4);
                            }
                        }
                    }
                }
            }
        }
    }
    check(shapes == 36, "36 reachable shapes enumerated", &format!("got {}", shapes));
    check(bad.len() == 0, "all shapes agree with the scalar fallback", &bad);
}

// The "context" is what the OTHER nibbles hold while one is swept.
const CONTEXTS: [u32; 6] = [0x00000000u32, 0xFFFFFFFFu32, 0x0F0F0F0Fu32, 0xF0F0F0F0u32, 0x88888888u32, 0x11111111u32];

fn nib_mask(i: isize) -> u32 {
    0xFu32 << (4 * i)
}

// 1.2 single-nibble sweep: every (position, value, bank, flip) against 14
// contexts. Pins the transparency rule: palette index 0 must NOT take the
// bank offset, so a SWAR path that ORs the bank in unconditionally fails.
fn test_single_nibble() {
    println!("every nibble value at every position, all banks, both flips");
    reseed(0xBB67AE8584CAA73Bu64);
    let mut ctxs: Vec<u32> = Vec::new();
    for c in CONTEXTS {
        ctxs.push(c);
    }
    for _ in 0..8 {
        ctxs.push(nxt());
    }
    let mut bad = String::new();
    let mut cases = 0;
    for i in 0..=7isize {
        for n in 0u32..=15u32 {
            for &ctx in ctxs.iter() {
                let row = (ctx & !nib_mask(i)) | (n << (4 * i));
                for flip in [0isize, 7] {
                    for b in 0u8..=15u8 {
                        cases += 1;
                        if !compare_span(row, 0, 8, flip, b << 4) {
                            if bad.len() == 0 {
                                bad = describe(row, 0, 8, flip, b << 4);
                            }
                        }
                    }
                }
            }
        }
    }
    check(bad.len() == 0, &format!("all {} single-nibble cases agree", cases), &bad);
}

// 1.3 adjacent-pair sweep: every (adjacency, pair value, bank, flip) against
// 6 contexts (carry propagation between byte lanes).
fn test_adjacent_pairs() {
    println!("every adjacent nibble pair, all banks, both flips (carry propagation)");
    let mut bad = String::new();
    let mut cases = 0;
    for i in 0..=6isize {
        for pair in 0u32..=255u32 {
            let m = nib_mask(i) | nib_mask(i + 1);
            let v = pair << (4 * i);
            for ctx in CONTEXTS {
                let row = (ctx & !m) | v;
                for flip in [0isize, 7] {
                    for b in 0u8..=15u8 {
                        cases += 1;
                        if !compare_span(row, 0, 8, flip, b << 4) {
                            if bad.len() == 0 {
                                bad = describe(row, 0, 8, flip, b << 4);
                            }
                        }
                    }
                }
            }
        }
    }
    check(bad.len() == 0, &format!("all {} adjacent-pair cases agree", cases), &bad);
}

// 1.4 half-word sweep: all 65536 values of each 16-bit half x bank x flip
// with the other half at three contexts.
fn test_halfword_sweep() {
    println!("all 65536 values of each 16-bit half, all banks, both flips");
    let mut bad = String::new();
    let mut cases = 0;
    for high_half in [false, true] {
        for other in [0x0000u32, 0xFFFFu32, 0xA5A5u32] {
            for h in 0u32..=0xFFFFu32 {
                let row = if high_half { (h << 16) | other } else { h | (other << 16) };
                for flip in [0isize, 7] {
                    for b in 0u8..=15u8 {
                        cases += 1;
                        if !compare_span(row, 0, 8, flip, b << 4) {
                            if bad.len() == 0 {
                                bad = describe(row, 0, 8, flip, b << 4);
                            }
                        }
                    }
                }
            }
        }
    }
    check(bad.len() == 0, &format!("all {} half-word cases agree", cases), &bad);
}

// --- 1.5 whole-word fuzz — SAMPLED, not exhaustive ---------------------------
fn test_fuzz(iters: isize) {
    println!("randomized whole-word differential fuzz (SAMPLED)");
    reseed(0x3C6EF372FE94F82Bu64);
    let mut bad = String::new();
    for _ in 0..iters {
        let row = nxt();
        let bank = ((nxt() & 0xF) << 4) as u8;
        let flip = if (nxt() & 1) == 0 { 0 } else { 7 };
        let x = (nxt() & 7) as isize;
        let span = 1 + (nxt() % ((8 - x) as u32)) as isize;
        if !compare_span(row, x, span, flip, bank) {
            if bad.len() == 0 {
                bad = describe(row, x, span, flip, bank);
            }
        }
        // and the same row through the fast path proper
        if !compare_span(row, 0, 8, flip, bank) {
            if bad.len() == 0 {
                bad = describe(row, 0, 8, flip, bank);
            }
        }
    }
    check(bad.len() == 0, &format!("{} random (row, bank, flip, shape) draws agree", iters), &bad);
}

// =============================================================================
// PART 2 — the whole renderer: SWAR vs scalar vs an independent model
// =============================================================================

/// Independent per-pixel model. Deliberately written the naive way — one
/// pixel at a time, no spans, no hoisting — from GBATEK's text-BG layout.
fn model_render_reg_bg(gba: &Gba, bg: isize, dst: &mut [u8; 240]) {
    let bgcnt = gba.ppu.bgcnt[bg as usize];
    let (bg_width, bg_height): (isize, isize) = match bgcnt.screen_size() {
        0b00 => (0x0FF, 0x0FF),
        0b01 => (0x1FF, 0x0FF),
        0b10 => (0x0FF, 0x1FF),
        _ => (0x1FF, 0x1FF),
    };
    let screen_base = 0x800 * bgcnt.screen_base_block() as isize;
    let character_base = 0x4000 * bgcnt.character_base_block() as isize;
    let mut vc = gba.ppu.vcount as isize;
    if bgcnt.mosaic() {
        vc -= vc % (gba.ppu.mosaic.bg_mosiac_v_size() as isize + 1);
    }
    let row_y = (vc + gba.ppu.bgvofs[bg as usize].offset() as isize) & bg_height;
    for col in 0..=239isize {
        let ec = (col + gba.ppu.bghofs[bg as usize].offset() as isize) & bg_width;
        let tx = ec >> 3;
        let ty = row_y >> 3;
        let mut se = tx + ty * 32;
        if tx >= 32 {
            se += 0x03E0;
        }
        if ty >= 32 && bgcnt.screen_size() == 0b11 {
            se += 0x0400;
        }
        let a = (screen_base + se * 2) as usize;
        let entry = gba.ppu.vram[a] as u16 | ((gba.ppu.vram[a + 1] as u16) << 8);
        let tile_id = (entry & 0x3FF) as isize;
        let px = (ec & 7) ^ (if (entry & 0x0400) != 0 { 7 } else { 0 });
        let py = (row_y & 7) ^ (if (entry & 0x0800) != 0 { 7 } else { 0 });
        if bgcnt.color_mode_8bpp() {
            let base = character_base + tile_id * 0x40 + py * 8;
            // The renderer tests the ROW base, not the byte address, so the model
            // must too or it would disagree on a row that straddles 0x10000.
            dst[col as usize] = if base >= 0x10000 { 0u8 } else { gba.ppu.vram[(base + px) as usize] };
        } else {
            let base = character_base + tile_id * 0x20 + py * 4;
            if base >= 0x10000 {
                dst[col as usize] = 0;
            } else {
                let byt = gba.ppu.vram[(base + (px >> 1)) as usize];
                let p = if (px & 1) == 1 { byt >> 4 } else { byt & 0x0F };
                dst[col as usize] = if p != 0 { p | ((((entry >> 12) as isize) << 4) as u8) } else { 0u8 };
            }
        }
    }
    if bgcnt.mosaic() {
        let h = gba.ppu.mosaic.bg_mosiac_h_size() as isize + 1;
        if h > 1 {
            for col in 0..=239isize {
                dst[col as usize] = dst[(col - col % h) as usize];
            }
        }
    }
}

fn make_emu() -> Box<Gba> {
    let rom_path = std::env::temp_dir().join("dingbat_ppubgunpack_synthetic.gba");
    if !rom_path.exists() {
        let mut rom = vec![0u8; 0x8000];
        for i in 0..rom.len() {
            rom[i] = ((i * 7 + 13) & 0xFF) as u8;
        }
        std::fs::write(&rom_path, &rom).unwrap();
    }
    let mut result = new_gba("", rom_path.to_str().unwrap(), false, true, false).unwrap();
    result.post_init().unwrap();
    result
}

// Coverage counters: what part 2 exercised is measured, not assumed.
// banks_seen / screen_sizes_seen are bit masks.
#[derive(Default)]
struct Coverage {
    spans_whole: isize,
    spans_partial: isize,
    flipped_tiles: isize,
    transparent_tiles: isize,
    banks_seen: u16,
    screen_sizes_seen: u8,
    wrapped_lines: isize,
}

fn tally(gba: &Gba, bg: isize, cov: &mut Coverage) {
    let bgcnt = gba.ppu.bgcnt[bg as usize];
    cov.screen_sizes_seen |= 1u8 << bgcnt.screen_size();
    let bg_width: isize = if [0b01u16, 0b11u16].contains(&bgcnt.screen_size()) { 0x1FF } else { 0x0FF };
    let screen_base = 0x800 * bgcnt.screen_base_block() as isize;
    let character_base = 0x4000 * bgcnt.character_base_block() as isize;
    let mut vc = gba.ppu.vcount as isize;
    if bgcnt.mosaic() {
        vc -= vc % (gba.ppu.mosaic.bg_mosiac_v_size() as isize + 1);
    }
    let bg_height: isize = if [0b10u16, 0b11u16].contains(&bgcnt.screen_size()) { 0x1FF } else { 0x0FF };
    let row_y = (vc + gba.ppu.bgvofs[bg as usize].offset() as isize) & bg_height;
    let mut col: isize = 0;
    let mut wrapped = false;
    let mut prev: isize = -1;
    while col < 240 {
        let ec = (col + gba.ppu.bghofs[bg as usize].offset() as isize) & bg_width;
        if prev >= 0 && ec < prev {
            wrapped = true;
        }
        prev = ec;
        let x_in_tile = ec & 7;
        let span = core::cmp::min(8 - x_in_tile, 240 - col);
        if span == 8 {
            cov.spans_whole += 1;
        } else {
            cov.spans_partial += 1;
        }
        let tx = ec >> 3;
        let ty = row_y >> 3;
        let mut se = tx + ty * 32;
        if tx >= 32 {
            se += 0x03E0;
        }
        if ty >= 32 && bgcnt.screen_size() == 0b11 {
            se += 0x0400;
        }
        let a = (screen_base + se * 2) as usize;
        let entry = gba.ppu.vram[a] as u16 | ((gba.ppu.vram[a + 1] as u16) << 8);
        if (entry & 0x0400) != 0 {
            cov.flipped_tiles += 1;
        }
        cov.banks_seen |= 1u16 << (entry >> 12);
        let py = (row_y & 7) ^ (if (entry & 0x0800) != 0 { 7 } else { 0 });
        let stride = if bgcnt.color_mode_8bpp() { 0x40 } else { 0x20 };
        let rowsz = if bgcnt.color_mode_8bpp() { 8 } else { 4 };
        if character_base + (entry & 0x3FF) as isize * stride + py * rowsz >= 0x10000 {
            cov.transparent_tiles += 1;
        }
        col += span;
    }
    if wrapped {
        cov.wrapped_lines += 1;
    }
}

fn render_three_ways(
    emu: &mut Gba,
    bg: isize,
    cov: &mut Coverage,
    mismatch_fast: &mut String,
    mismatch_model: &mut String,
) {
    let mut model = [0u8; 240];
    model_render_reg_bg(emu, bg, &mut model);
    tally(emu, bg, cov);
    // Canary in the NEXT bg's line buffer: layer_palettes rows are adjacent, so a
    // whole-tile store that ran one span too far would land here.
    const CANARY: u8 = 0x5Au8;
    let b = bg as usize;
    if bg < 3 {
        for i in 0..16 {
            emu.ppu.layer_palettes[b + 1][i] = CANARY;
        }
    }
    // scanline() derives the drawn enables; the renderers are called directly
    emu.ppu.line_bg_enables = (emu.ppu.dispcnt.0 >> 8) & 0xF;
    for i in 0..240 {
        emu.ppu.layer_palettes[b][i] = 0xE7;
    }
    emu.render_reg_bg(bg as usize);
    let fast = emu.ppu.layer_palettes[b];
    let mut canary_ok = true;
    if bg < 3 {
        for i in 0..16 {
            if emu.ppu.layer_palettes[b + 1][i] != CANARY {
                canary_ok = false;
            }
        }
    }
    for i in 0..240 {
        emu.ppu.layer_palettes[b][i] = 0xE7;
    }
    emu.render_reg_bg_scalar(bg as usize);
    let slow = emu.ppu.layer_palettes[b];

    let ctx = |gba: &Gba| -> String {
        let bc = gba.ppu.bgcnt[b];
        format!(
            " bg={} size={} 8bpp={} cbb={} sbb={} mosaic={} hofs={} vofs={} vcount={}",
            bg,
            bc.screen_size(),
            bc.color_mode_8bpp(),
            bc.character_base_block(),
            bc.screen_base_block(),
            bc.mosaic(),
            gba.ppu.bghofs[b].offset(),
            gba.ppu.bgvofs[b].offset(),
            gba.ppu.vcount
        )
    };

    if fast != slow && mismatch_fast.len() == 0 {
        for i in 0..240 {
            if fast[i] != slow[i] {
                *mismatch_fast = format!("{} col={} fast={:02X} scalar={:02X}", ctx(emu), i, fast[i], slow[i]);
                break;
            }
        }
    }
    if !canary_ok && mismatch_fast.len() == 0 {
        *mismatch_fast = format!("{} — the SWAR store overran into the next BG's buffer", ctx(emu));
    }
    if slow != model && mismatch_model.len() == 0 {
        for i in 0..240 {
            if slow[i] != model[i] {
                *mismatch_model = format!("{} col={} renderer={:02X} model={:02X}", ctx(emu), i, slow[i], model[i]);
                break;
            }
        }
    }
}

fn seed_vram(gba: &mut Gba) {
    for i in 0..gba.ppu.vram.len() {
        gba.ppu.vram[i] = nxt() as u8;
    }
}

fn test_renderer(emu: &mut Gba) {
    println!("render_reg_bg (SWAR) == render_reg_bg_scalar == independent model");
    emu.ppu_write(0x000, 0); // mode 0
    emu.ppu_write(0x001, 0x0F); // BG0-3 enabled
    let mut cov = Coverage::default();
    let mut bad_fast = String::new();
    let mut bad_model = String::new();
    reseed(0x510E527FADE682D1u64);
    seed_vram(emu);

    // Exhaustive over screen_size x depth x character_base_block x every BGHOFS
    // 0..511.
    for size in 0u16..=3u16 {
        for eight in [false, true] {
            for cbb in 0u16..=3u16 {
                for hofs in 0u16..=511u16 {
                    let bg = (nxt() & 3) as isize;
                    let mut b = BGCNT::default();
                    b.set_screen_size(size);
                    b.set_color_mode_8bpp(eight);
                    b.set_character_base_block(cbb);
                    b.set_screen_base_block((nxt() % 16) as u16);
                    b.set_mosaic(false);
                    emu.ppu.bgcnt[bg as usize] = b;
                    emu.ppu.bghofs[bg as usize] = BGOFS(hofs);
                    emu.ppu.bgvofs[bg as usize] = BGOFS((nxt() & 0x1FF) as u16);
                    emu.ppu.vcount = (nxt() % 160) as u16;
                    render_three_ways(emu, bg, &mut cov, &mut bad_fast, &mut bad_model);
                }
            }
        }
    }

    // Mosaic: all 16 x 16 MOSAIC BG sizes, both depths.
    for h in 0u16..=15u16 {
        for v in 0u16..=15u16 {
            for eight in [false, true] {
                let bg = (nxt() & 3) as isize;
                let mut b = BGCNT::default();
                b.set_screen_size((nxt() & 3) as u16);
                b.set_color_mode_8bpp(eight);
                b.set_character_base_block((nxt() & 3) as u16);
                b.set_screen_base_block((nxt() % 16) as u16);
                b.set_mosaic(true);
                emu.ppu.bgcnt[bg as usize] = b;
                let mut m = MOSAIC::default();
                m.set_bg_mosiac_h_size(h);
                m.set_bg_mosiac_v_size(v);
                emu.ppu.mosaic = m;
                emu.ppu.bghofs[bg as usize] = BGOFS((nxt() & 0x1FF) as u16);
                emu.ppu.bgvofs[bg as usize] = BGOFS((nxt() & 0x1FF) as u16);
                emu.ppu.vcount = (nxt() % 160) as u16;
                render_three_ways(emu, bg, &mut cov, &mut bad_fast, &mut bad_model);
            }
        }
    }
    emu.ppu.mosaic = MOSAIC::default();

    // And a broad random sweep on top, re-seeding VRAM. SAMPLED.
    for iter in 0..3000 {
        if (iter % 250) == 0 {
            seed_vram(emu);
        }
        let bg = (nxt() & 3) as isize;
        let mut b = BGCNT(nxt() as u16);
        b.set_character_base_block((nxt() & 3) as u16);
        b.set_screen_base_block((nxt() % 16) as u16);
        emu.ppu.bgcnt[bg as usize] = b;
        let mut m = MOSAIC::default();
        m.set_bg_mosiac_h_size((nxt() & 0xF) as u16);
        m.set_bg_mosiac_v_size((nxt() & 0xF) as u16);
        emu.ppu.mosaic = m;
        emu.ppu.bghofs[bg as usize] = BGOFS((nxt() & 0x1FF) as u16);
        emu.ppu.bgvofs[bg as usize] = BGOFS((nxt() & 0x1FF) as u16);
        emu.ppu.vcount = (nxt() % 160) as u16;
        render_three_ways(emu, bg, &mut cov, &mut bad_fast, &mut bad_model);
    }
    emu.ppu.mosaic = MOSAIC::default();

    check(bad_fast.len() == 0, "SWAR renderer == scalar renderer, every line", &bad_fast);
    check(bad_model.len() == 0, "renderer == independent per-pixel model", &bad_model);

    // A sweep that never hit a flipped tile or never took the transparent path
    // would pass vacuously, so assert it did not.
    println!(
        "  coverage: whole spans={} partial spans={} flipped tiles={} transparent tiles={} wrapped lines={} banks={}/16 sizes={}/4",
        cov.spans_whole,
        cov.spans_partial,
        cov.flipped_tiles,
        cov.transparent_tiles,
        cov.wrapped_lines,
        cov.banks_seen.count_ones(),
        cov.screen_sizes_seen.count_ones()
    );
    check(cov.spans_whole > 0 && cov.spans_partial > 0, "both whole and partial spans were exercised", "");
    check(cov.flipped_tiles > 0, "horizontally flipped tiles were exercised", "");
    check(cov.transparent_tiles > 0, "the tile_base >= 0x10000 transparent path was exercised", "");
    check(cov.wrapped_lines > 0, "lines that wrap at the 256/512 BG boundary were exercised", "");
    check(cov.banks_seen.count_ones() == 16, "all 16 palette banks were exercised", "");
    check(cov.screen_sizes_seen.count_ones() == 4, "all four screen_size values were exercised", "");
}

// The 8bpp branch is shared by both instantiations, so SWAR-vs-scalar is
// vacuous for it; 8bpp against the independent model is asserted separately.
fn test_8bpp_unchanged(emu: &mut Gba) {
    println!("8bpp output is unchanged (checked against the independent model)");
    emu.ppu_write(0x000, 0);
    emu.ppu_write(0x001, 0x0F);
    reseed(0x1F83D9ABFB41BD6Bu64);
    seed_vram(emu);
    let mut cov = Coverage::default();
    let mut bad_fast = String::new();
    let mut bad_model = String::new();
    let mut lines = 0;
    for size in 0u16..=3u16 {
        for cbb in 0u16..=3u16 {
            for hofs in 0u16..=511u16 {
                let bg = (nxt() & 3) as isize;
                let mut b = BGCNT::default();
                b.set_screen_size(size);
                b.set_color_mode_8bpp(true);
                b.set_character_base_block(cbb);
                b.set_screen_base_block((nxt() % 16) as u16);
                emu.ppu.bgcnt[bg as usize] = b;
                emu.ppu.bghofs[bg as usize] = BGOFS(hofs);
                emu.ppu.bgvofs[bg as usize] = BGOFS((nxt() & 0x1FF) as u16);
                emu.ppu.vcount = (nxt() % 160) as u16;
                render_three_ways(emu, bg, &mut cov, &mut bad_fast, &mut bad_model);
                lines += 1;
            }
        }
    }
    check(bad_fast.len() == 0, "8bpp: SWAR build == scalar build", &bad_fast);
    check(bad_model.len() == 0, &format!("8bpp: renderer == independent model over {} lines", lines), &bad_model);
    check(cov.transparent_tiles > 0, "8bpp: the transparent path was exercised", "");
}

// =============================================================================
// PART 3 — the full 2^32 sweep, opt-in
// =============================================================================
// DINGBAT_BG4_EXHAUSTIVE=1: every 32-bit row x every bank x both flips.
// DINGBAT_BG4_SHARDS=n / DINGBAT_BG4_SHARD=i split the row space.
fn test_exhaustive() {
    let shards: isize = std::env::var("DINGBAT_BG4_SHARDS").unwrap_or_else(|_| "1".to_string()).parse().unwrap();
    let shard: isize = std::env::var("DINGBAT_BG4_SHARD").unwrap_or_else(|_| "0".to_string()).parse().unwrap();
    let total = 0x1_0000_0000u64;
    let lo = total * shard as u64 / shards as u64;
    let hi = total * (shard + 1) as u64 / shards as u64;
    println!("EXHAUSTIVE 2^32 x 16 banks x 2 flips, shard {}/{} rows [{:09X}, {:09X})", shard, shards, lo, hi);
    let mut bad = String::new();
    let mut r = lo;
    while r < hi {
        let row = r as u32;
        for flip in [0isize, 7] {
            for b in 0u8..=15u8 {
                if !compare_span(row, 0, 8, flip, b << 4) {
                    if bad.len() == 0 {
                        bad = describe(row, 0, 8, flip, b << 4);
                        println!("  MISMATCH: {}", bad);
                        failures.with(|f| f.set(f.get() + 1));
                        return;
                    }
                }
            }
        }
        if (r & 0x0FFFFFFFu64) == 0 {
            println!("    ... {:09X}", r);
        }
        r += 1;
    }
    check(bad.len() == 0, "every 32-bit tile row x every bank x both flips agrees", "");
}

fn main() {
    if std::env::var("DINGBAT_BG4_EXHAUSTIVE").unwrap_or_default() == "1" {
        test_exhaustive();
    } else {
        test_shapes();
        test_single_nibble();
        test_adjacent_pairs();
        test_halfword_sweep();
        let fuzz = std::env::var("DINGBAT_BG4_FUZZ").unwrap_or_default();
        test_fuzz(if fuzz.len() > 0 { fuzz.parse().unwrap() } else { 20_000_000 });
        let mut emu = make_emu();
        test_renderer(&mut emu);
        test_8bpp_unchanged(&mut emu);
    }
    let _ = std::fs::remove_file(std::env::temp_dir().join("dingbat_ppubgunpack_synthetic.gba"));
    println!();
    let n = failures.with(|f| f.get());
    if n == 0 {
        println!("ppubgunpack: all checks passed");
    } else {
        println!("ppubgunpack: {} check(s) FAILED", n);
        std::process::exit(1);
    }
}
