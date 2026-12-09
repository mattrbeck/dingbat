//! Regression tests for the GBA PPU compositor (window spans with three inner
//! loops: opaque / alpha / brighten-darken). Port of
//! tests/ppucomposite_test.nim; see there for the reasoning behind each case.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, non_camel_case_types, unused)]

use dingbat_core::common::util::*;
use dingbat_core::gba::*;
use std::cell::Cell;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static rng: Cell<u64> = const { Cell::new(0x243F6A8885A308D3u64) };
}

fn check(cond: bool, name: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", name);
    } else {
        println!(
            "  [FAIL] {}{}",
            name,
            if detail.len() > 0 { format!("  {}", detail) } else { String::new() }
        );
        failures.with(|f| f.set(f.get() + 1));
    }
}

/// Nim's toHex on a uint64 / uint16.
fn hex64(v: u64) -> String {
    format!("{:016X}", v)
}
fn hex16(v: u16) -> String {
    format!("{:04X}", v)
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

fn reseed(s: u64) {
    rng.with(|r| r.set(s));
}

// PORT: `ppu.sprites_ptr()` (a ptr UncheckedArray[Sprite] over oam_view) has
// no Rust counterpart; these read and write one attribute of entry i in place.
fn spr_get(gba: &Gba, i: usize, attr: usize) -> u16 {
    let o = i * 8 + attr * 2;
    gba.ppu.oam_view[o] as u16 | ((gba.ppu.oam_view[o + 1] as u16) << 8)
}
fn spr_set(gba: &mut Gba, i: usize, attr: usize, v: u16) {
    let o = i * 8 + attr * 2;
    gba.ppu.oam_view[o] = (v & 0xFF) as u8;
    gba.ppu.oam_view[o + 1] = (v >> 8) as u8;
}

// 1. bgr16_pack masks each lane to 5 bits instead of saturating, which is
// only legal because every evy_coefficient read is clamped to 16.
fn test_pack_domain() {
    println!("bgr16_pack vs bgr16_pack_sat over the reachable domain");
    let mut mismatches = 0;
    let mut max_lane = 0u64;
    let mut min_lane = 0xFFFFu64;
    for c in 0u32..=0xFFFFu32 {
        let s = bgr16_spread(c as u16);
        for evy in 0u64..=16u64 {
            // brighten: s + ((0x7FFF - s) * evy) / 16
            let d = (((bgr16_spread(0x7FFFu16) - s) * evy) >> 4) & BGR_LANE_MASK;
            let up = s + d;
            // darken: s * (16 - evy) / 16
            let dn = ((s * (16u64 - evy)) >> 4) & BGR_LANE_MASK;
            for v in [up, dn] {
                for lane in 0..=2 {
                    let x = (v >> (16 * lane)) & 0xFFFFu64;
                    if x > max_lane {
                        max_lane = x;
                    }
                    if x < min_lane {
                        min_lane = x;
                    }
                    if x > 0x1Fu64 {
                        mismatches += 1;
                    }
                }
                if bgr16_pack(v) != bgr16_pack_sat(v) {
                    mismatches += 1;
                }
            }
        }
    }
    check(
        mismatches == 0,
        "no lane leaves [0, 0x1F] and pack == pack_sat",
        &format!("mismatches={}", mismatches),
    );
    // The bound must be tight: brighten must reach exactly 31 and darken exactly 0.
    check(
        max_lane == 0x1F && min_lane == 0,
        "the bound is tight (max lane 31, min lane 0)",
        &format!("max={} min={}", max_lane, min_lane),
    );
    // EVY = 17 must break it, or the clamp is not load-bearing.
    let mut overflow_at_17 = false;
    for c in 0u32..=0xFFFFu32 {
        let s = bgr16_spread(c as u16);
        let d = (((bgr16_spread(0x7FFFu16) - s) * 17u64) >> 4) & BGR_LANE_MASK;
        let v = s + d;
        for lane in 0..=2 {
            if ((v >> (16 * lane)) & 0xFFFFu64) > 0x1Fu64 {
                overflow_at_17 = true;
            }
        }
    }
    check(overflow_at_17, "EVY = 17 really does overflow (so the clamp matters)", "");
}

// A GBA with a synthetic cartridge: the compositor reads only VRAM/PRAM/OAM
// and registers, all overwritten here, so the ROM only gives new_cartridge a
// file to open.
fn make_emu() -> Box<Gba> {
    let rom_path = std::env::temp_dir().join("dingbat_ppucomposite_synthetic.gba");
    if !rom_path.exists() {
        let mut rom = vec![0u8; 0x8000];
        for i in 0..rom.len() {
            rom[i] = ((i * 7 + 13) & 0xFF) as u8;
        }
        std::fs::write(&rom_path, &rom).unwrap();
    }
    // Built without -d:test_harness; nothing here runs the CPU.
    let mut result = new_gba("", rom_path.to_str().unwrap(), false, true, false).unwrap();
    post_init(&mut result).unwrap();
    result
}

fn seed_memory(gba: &mut Gba, transparent_bias: bool) {
    for i in 0..gba.ppu.vram.len() {
        gba.ppu.vram[i] = nxt() as u8;
    }
    for i in 0..gba.ppu.pram.len() {
        gba.ppu.pram[i] = nxt() as u8;
    }
    for i in 0..gba.ppu.oam.len() {
        gba.ppu.oam[i] = nxt() as u8;
    }
    // render_sprites rebuilds its per-line candidate list when OAM is reported
    // dirty; poking the seq directly skips that report.
    oam_touched(gba);
    latch_oam(gba);
    if transparent_bias {
        // Push a lot of tile data to palette index 0 so the layer walk falls
        // through to lower layers, the backdrop, and the blend-bottom search.
        for i in 0..gba.ppu.vram.len() {
            if (nxt() & 3) != 0 {
                gba.ppu.vram[i] = 0;
            }
        }
    }
}

/// 160 visible scanlines, hashed; vcount is driven directly so no CPU runs.
/// `mask`: see the Nim's note on bit 15.
fn render(gba: &mut Gba, mask: u16) -> u64 {
    let mut result = 0xCBF29CE484222325u64;
    for row in 0u16..=159u16 {
        gba.ppu.vcount = row;
        gba.ppu.render_dirty = true;
        gba.ppu.skip_render = false;
        scanline(gba);
    }
    for &v in gba.ppu.framebuffer.iter() {
        result = (result ^ (v & mask) as u64) * 0x100000001B3u64;
    }
    result
}

// 2. EVA/EVB/EVY are 5-bit fields; hardware treats 17..31 as 16.
fn test_coefficient_clamping(emu: &mut Gba) {
    println!("EVA/EVB/EVY clamp at 16");
    fn hash_with(emu: &mut Gba, mode: u8, coeff_reg: u32, value: u8) -> u64 {
        reseed(0x9E3779B97F4A7C15u64);
        seed_memory(emu, true);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, 0);
        }
        ppu_write(emu, 0x000, 0); // mode 0, no forced blank
        ppu_write(emu, 0x001, 0x1F); // all BGs + OBJ enabled
        emu.ppu.debug_layer_mask = 0x1F;
        ppu_write(emu, 0x050, 0x0F | (mode << 6)); // BG0-3 as 1st target, blend mode
        ppu_write(emu, 0x051, 0x3F); // everything a 2nd target
        ppu_write(emu, coeff_reg, value);
        if coeff_reg == 0x052 {
            ppu_write(emu, 0x053, 8); // a fixed EVB so EVA is the variable
        }
        render(emu, 0xFFFF)
    }

    for (name, mode, reg) in [
        ("EVY brighten", 2u8, 0x054u32),
        ("EVY darken", 3u8, 0x054u32),
        ("EVA alpha", 1u8, 0x052u32),
        ("EVB alpha", 1u8, 0x053u32),
    ] {
        let at16 = hash_with(emu, mode, reg, 16);
        let at17 = hash_with(emu, mode, reg, 17);
        let at31 = hash_with(emu, mode, reg, 31);
        check(
            at16 == at17 && at16 == at31,
            &format!("{} = 16, 17 and 31 agree", name),
            &format!("{} / {} / {}", hex64(at16), hex64(at17), hex64(at31)),
        );
    }
}

// 2b. The effects' rounding, pinned to a GBA SP photographed running
// tests/roms/blendprobe.gba (tests/roms/expected/blendprobe-agb-sp-1.txt).
// Each row is (mode, EVA or EVY, EVB, top grey, bottom grey, hardware output).
fn test_blend_hardware_values(emu: &mut Gba) {
    println!("colour effects round as photographed on hardware");
    const rows: [(isize, isize, isize, isize, isize, isize); 30] = [
        // alpha: (t*EVA + b*EVB) >> 4
        (1, 7, 9, 2, 28, 16), (1, 7, 9, 0, 28, 15), (1, 7, 9, 1, 28, 16),
        (1, 5, 6, 18, 29, 16), (1, 5, 6, 13, 31, 15), (1, 5, 6, 14, 31, 16),
        (1, 11, 9, 7, 21, 16), (1, 11, 9, 0, 28, 15), (1, 11, 9, 1, 28, 16),
        (1, 20, 0, 11, 0, 11), (1, 20, 0, 3, 0, 3), (1, 20, 0, 10, 0, 10),
        // darken: t*(16-EVY) >> 4
        (3, 7, 0, 24, 0, 13), (3, 7, 0, 27, 0, 15), (3, 7, 0, 28, 0, 15),
        (3, 3, 0, 24, 0, 19), (3, 3, 0, 19, 0, 15), (3, 3, 0, 18, 0, 14),
        (3, 11, 0, 24, 0, 7), (3, 11, 0, 29, 0, 9), (3, 11, 0, 31, 0, 9),
        // brighten: t + ((31-t)*EVY >> 4)
        (2, 7, 0, 4, 0, 15), (2, 7, 0, 6, 0, 16), (2, 7, 0, 2, 0, 14),
        (2, 3, 0, 12, 0, 15), (2, 3, 0, 11, 0, 14), (2, 3, 0, 10, 0, 13),
        (2, 11, 0, 1, 0, 21), (2, 11, 0, 2, 0, 21), (2, 11, 0, 4, 0, 22),
    ];
    let mut bad: Vec<String> = Vec::new();
    for (mode, e1, e2, t, b, want) in rows {
        for a in 0x050u32..=0x055u32 {
            ppu_write(emu, a, 0);
        }
        if mode == 1 {
            ppu_write(emu, 0x052, e1 as u8);
            ppu_write(emu, 0x053, e2 as u8);
        } else {
            ppu_write(emu, 0x054, e1 as u8);
        }
        let grey = |v: isize| -> u16 { (v | (v << 5) | (v << 10)) as u16 };
        let got = blend_colors(emu, grey(t), grey(b), mode);
        if got != grey(want) {
            bad.push(format!(
                "({}, {}, {}, {}, {}) -> {} want {}",
                mode,
                e1,
                e2,
                t,
                b,
                got as isize & 0x1F,
                want
            ));
        }
    }
    check(bad.len() == 0, &format!("all {} photographed rows", rows.len()), &bad.join("; "));
}

// 3. composite() takes a cheap path when no window is active and no colour
// math can apply, and a per-span path otherwise; a full-screen no-op window
// must agree with it.
fn test_fast_slow_agree(emu: &mut Gba) {
    println!("the windowed slow path agrees with the unwindowed fast path");
    fn setup(emu: &mut Gba, bg_mode: u8) {
        reseed(0xBB67AE8584CAA73Bu64);
        seed_memory(emu, true);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, 0);
        }
        ppu_write(emu, 0x000, bg_mode);
        ppu_write(emu, 0x001, 0x1F);
        emu.ppu.debug_layer_mask = 0x1F;
        // blend mode 0 and no semi-transparent sprites, so no colour math anywhere
        ppu_write(emu, 0x050, 0);
        ppu_write(emu, 0x051, 0);
        for i in 0..128usize {
            let v = spr_get(emu, i, 0) & !(0b11u16 << 10); // OBJ mode 0
            spr_set(emu, i, 0, v);
        }
    }

    for bg_mode in [0u8, 1u8, 2u8, 3u8, 4u8, 5u8] {
        setup(emu, bg_mode);
        let fast = render(emu, 0xFFFF);
        setup(emu, bg_mode);
        // WIN0 over the entire screen; every layer enabled inside and out, colour
        // special effect (bit 5) clear in both.
        ppu_write(emu, 0x040, 240);
        ppu_write(emu, 0x041, 0); // WIN0H: x2 = 240, x1 = 0
        ppu_write(emu, 0x044, 160);
        ppu_write(emu, 0x045, 0); // WIN0V: y2 = 160, y1 = 0
        ppu_write(emu, 0x048, 0x1F); // WININ  win0: BG0-3 + OBJ, no effect
        ppu_write(emu, 0x04A, 0x1F); // WINOUT outside: same
        let v = ppu_read(emu, 0x001) | 0x20; // enable WIN0
        ppu_write(emu, 0x001, v);
        let slow = render(emu, 0xFFFF);
        check(
            fast == slow,
            &format!("mode {}: fast path == full-screen window", bg_mode),
            &format!("{} vs {}", hex64(fast), hex64(slow)),
        );
    }
}

// 4. Disabled BGs' line buffers are never read. Poison them each scanline:
// the output must not change, AND the poison must still be intact afterwards.
fn test_disabled_bg_buffers_unread(emu: &mut Gba) {
    println!("disabled BGs' line buffers are never read");
    let mut poison_survived = false;
    fn run(emu: &mut Gba, poison_survived: &mut bool, poison_disabled: bool, poison_enabled: bool) -> u64 {
        reseed(0x3C6EF372FE94F82Bu64);
        seed_memory(emu, true);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, nxt() as u8);
        }
        let v = ppu_read(emu, 0x000) & 0xF8u8;
        ppu_write(emu, 0x000, v);
        emu.ppu.debug_layer_mask = 0x1F;
        let mut result = 0xCBF29CE484222325u64;
        for row in 0u16..=159u16 {
            emu.ppu.vcount = row;
            emu.ppu.render_dirty = true;
            emu.ppu.skip_render = false;
            // Churn the enable bits AND the bg mode per line
            ppu_write(emu, 0x001, nxt() as u8);
            let v = (ppu_read(emu, 0x000) & 0xF8u8) | (nxt() % 6) as u8;
            ppu_write(emu, 0x000, v);
            // PORT: set[0..3] -> a bit mask
            let mut poisoned_bgs: u8 = 0;
            for bg in 0..=3usize {
                let enabled = ((emu.ppu.dispcnt.0 >> (8 + bg) as u16) & 1) != 0;
                if (enabled && poison_enabled) || ((!enabled) && poison_disabled) {
                    for c in 0..=239usize {
                        emu.ppu.layer_palettes[bg][c] = 0xA5;
                    }
                    if !enabled {
                        poisoned_bgs |= 1 << bg;
                    }
                }
            }
            scanline(emu);
            // Still disabled and still 0xA5 => it was live throughout compositing.
            for bg in 0..=3usize {
                if poisoned_bgs & (1 << bg) == 0 {
                    continue;
                }
                if ((emu.ppu.dispcnt.0 >> (8 + bg) as u16) & 1) == 0
                    && emu.ppu.layer_palettes[bg][0] == 0xA5
                    && emu.ppu.layer_palettes[bg][239] == 0xA5
                {
                    *poison_survived = true;
                }
            }
        }
        for &v in emu.ppu.framebuffer.iter() {
            result = (result ^ v as u64) * 0x100000001B3u64;
        }
        result
    }

    let clean = run(emu, &mut poison_survived, false, false);
    let poisoned_off = run(emu, &mut poison_survived, true, false);
    let poisoned_on = run(emu, &mut poison_survived, false, true);
    check(
        clean == poisoned_off,
        "poisoning disabled BGs' buffers changes nothing",
        &format!("{} vs {}", hex64(clean), hex64(poisoned_off)),
    );
    check(
        poison_survived,
        "the poison was still intact when compositing ran (so the above is meaningful)",
        "no disabled BG kept its 0xA5 - the poison never reached the compositor",
    );
    // Enabled BGs must be unaffected too, because scanline() clears them on
    // entry; this is what fails if that clear is ever skipped.
    check(
        clean == poisoned_on,
        "poisoning ENABLED BGs' buffers changes nothing (they are cleared)",
        &format!("{} vs {}", hex64(clean), hex64(poisoned_on)),
    );
}

// 5. Determinism; every comparison above depends on it.
fn test_determinism(emu: &mut Gba) {
    println!("rendering the same configuration twice gives the same output");
    fn once(emu: &mut Gba) -> u64 {
        reseed(0xA54FF53A5F1D36F1u64);
        seed_memory(emu, false);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, nxt() as u8);
        }
        let v = ppu_read(emu, 0x000) & 0x7Fu8;
        ppu_write(emu, 0x000, v);
        emu.ppu.debug_layer_mask = 0x1F;
        render(emu, 0xFFFF)
    }
    let a = once(emu);
    let b = once(emu);
    check(a == b, "two identical renders agree", &format!("{} vs {}", hex64(a), hex64(b)));
}

// 6. Route one visual result through different loops where the colour math
// is an identity and require agreement with blend mode 0 (the opaque loop).
fn test_loops_agree_on_identities(emu: &mut Gba) {
    println!("the opaque, shade and alpha loops agree where colour math is identity");
    fn hash_blend(emu: &mut Gba, bldcnt_lo: u8, bldcnt_hi: u8, eva: u8, evb: u8, evy: u8, bg_mode: u8) -> u64 {
        reseed(0x510E527FADE682D1u64);
        seed_memory(emu, true);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, 0);
        }
        ppu_write(emu, 0x000, bg_mode);
        ppu_write(emu, 0x001, 0x1F);
        emu.ppu.debug_layer_mask = 0x1F;
        // OBJ mode 0 everywhere: a semi-transparent sprite would force alpha and
        // break the "mode 0 takes the opaque loop" premise.
        for i in 0..128usize {
            let v = spr_get(emu, i, 0) & !(0b11u16 << 10);
            spr_set(emu, i, 0, v);
        }
        ppu_write(emu, 0x050, bldcnt_lo);
        ppu_write(emu, 0x051, bldcnt_hi);
        ppu_write(emu, 0x052, eva);
        ppu_write(emu, 0x053, evb);
        ppu_write(emu, 0x054, evy);
        // Compare the 15 colour bits only — see `render`'s note on bit 15.
        render(emu, 0x7FFF)
    }

    for bg_mode in [0u8, 1u8, 3u8, 4u8] {
        // every layer a 1st and 2nd target, so the effect applies as widely as possible
        let plain = hash_blend(emu, 0x00, 0x00, 0, 0, 0, bg_mode); // opaque loop
        let brighten = hash_blend(emu, 0x9F, 0x3F, 0, 0, 0, bg_mode); // shade, EVY=0
        let darken = hash_blend(emu, 0xDF, 0x3F, 0, 0, 0, bg_mode); // shade, EVY=0
        let alpha = hash_blend(emu, 0x5F, 0x3F, 16, 0, 0, bg_mode); // alpha, 16/0
        check(
            plain == brighten,
            &format!("mode {}: brighten EVY=0 == no effect", bg_mode),
            &format!("{} vs {}", hex64(plain), hex64(brighten)),
        );
        check(
            plain == darken,
            &format!("mode {}: darken EVY=0 == no effect", bg_mode),
            &format!("{} vs {}", hex64(plain), hex64(darken)),
        );
        check(
            plain == alpha,
            &format!("mode {}: alpha EVA=16 EVB=0 == no effect", bg_mode),
            &format!("{} vs {}", hex64(plain), hex64(alpha)),
        );
    }
}

// 7. The blend BOTTOM search selects the right layer: OBJ in front of an
// equal-priority BG is the bottom, so the pixel blends.
fn test_blend_bottom_selection(emu: &mut Gba) {
    println!("the blend-bottom search picks OBJ over an equal-priority BG");
    fn setup(emu: &mut Gba, second_target_obj: bool) -> u64 {
        reseed(0x1F83D9ABFB41BD6Bu64);
        seed_memory(emu, false);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, 0);
        }
        ppu_write(emu, 0x000, 0); // mode 0
        ppu_write(emu, 0x001, 0x13); // BG0 + BG1 + OBJ
        emu.ppu.debug_layer_mask = 0x1F;
        ppu_write(emu, 0x008, 0x00); // BG0CNT priority 0
        ppu_write(emu, 0x00A, 0x02); // BG1CNT priority 2
        // BG0 is the 1st target; the 2nd-target set is the variable under test.
        ppu_write(emu, 0x050, 0x01 | (1u8 << 6)); // BG0 1st target, alpha
        ppu_write(emu, 0x051, if second_target_obj { 0x10 } else { 0x00 }); // OBJ only, or nothing
        ppu_write(emu, 0x052, 0); // EVA = 0
        ppu_write(emu, 0x053, 16); // EVB = 16 -> result is the bottom
        // Big opaque sprites at priority 2, tiled so many columns have an OBJ pixel
        // competing with BG1.
        for i in 0..128usize {
            if i < 16 {
                // y, OBJ mode 0 (opaque), square
                spr_set(emu, i, 0, ((i / 4) * 40) as u16 | (0b00u16 << 10) | (0b00u16 << 14));
                spr_set(emu, i, 1, ((i % 4) * 64) as u16 | (0b11u16 << 14)); // x, 64x64
                spr_set(emu, i, 2, 1u16 | (2u16 << 10)); // tile 1, priority 2
            } else {
                spr_set(emu, i, 0, 0);
                spr_set(emu, i, 1, 0);
                spr_set(emu, i, 2, 0);
            }
        }
        render(emu, 0x7FFF)
    }

    let blended = setup(emu, true); // OBJ is a valid 2nd target -> blending happens
    let no_blend = setup(emu, false); // nothing is a 2nd target  -> top passes through
    check(
        blended != no_blend,
        "OBJ is selected as the blend bottom (blending is observable)",
        &format!("both {} - the bottom search never reached OBJ", hex64(blended)),
    );
}

// 8. The line really is split into spans on the colour-effect flag.
fn test_effect_spans(emu: &mut Gba) {
    println!("spans split on the per-column colour-effect flag");
    const SPLIT: usize = 120;
    fn setup(emu: &mut Gba, effects_on: bool) {
        reseed(0x9B05688C2B3E6C1Fu64);
        seed_memory(emu, false);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, 0);
        }
        ppu_write(emu, 0x000, 0); // mode 0
        ppu_write(emu, 0x001, 0x1F);
        emu.ppu.debug_layer_mask = 0x1F;
        for i in 0..128usize {
            let v = spr_get(emu, i, 0) & !(0b11u16 << 10); // OBJ mode 0
            spr_set(emu, i, 0, v);
        }
        // brighten at full strength when enabled, so the two references differ
        // everywhere a pixel is a 1st target
        ppu_write(emu, 0x050, if effects_on { 0x1Fu8 | (2u8 << 6) } else { 0u8 });
        ppu_write(emu, 0x051, 0x3F);
        ppu_write(emu, 0x054, 16); // EVY = 16
    }

    setup(emu, true);
    let _ = render(emu, 0xFFFF);
    let bright = emu.ppu.framebuffer.clone();
    setup(emu, false);
    let _ = render(emu, 0xFFFF);
    let plain = emu.ppu.framebuffer.clone();

    // Now the split line: effects inside WIN0 (left half), none outside.
    setup(emu, true);
    ppu_write(emu, 0x040, SPLIT as u8);
    ppu_write(emu, 0x041, 0); // WIN0H: x2 = 120, x1 = 0
    ppu_write(emu, 0x044, 160);
    ppu_write(emu, 0x045, 0); // WIN0V: whole screen
    emu.ppu.win0_inside = true; // ...latched open (no line starts run)
    ppu_write(emu, 0x048, 0x1F | 0x20); // WININ:  layers + effects
    ppu_write(emu, 0x04A, 0x1F); // WINOUT: layers, NO effects
    let v = ppu_read(emu, 0x001) | 0x20; // enable WIN0
    ppu_write(emu, 0x001, v);
    let _ = render(emu, 0xFFFF);

    let mut left_ok = true;
    let mut right_ok = true;
    let mut halves_differ = false;
    for row in 0..160usize {
        for col in 0..240usize {
            let i = row * 240 + col;
            if col < SPLIT {
                if emu.ppu.framebuffer[i] != bright[i] {
                    left_ok = false;
                }
            } else {
                if emu.ppu.framebuffer[i] != plain[i] {
                    right_ok = false;
                }
            }
            if bright[i] != plain[i] {
                halves_differ = true;
            }
        }
    }
    check(halves_differ, "the two references actually differ (so the comparison has content)", "");
    check(left_ok, "inside WIN0 (effects on) matches the brightened reference", "");
    check(right_ok, "outside WIN0 (effects off) matches the plain reference", "");
}

// 9. The uniform-window fast path: soundness tests (whenever the fast path
// claims uniformity, the general path must agree).

// Registers are built as raw halfwords and cast, the same way savestate.nim
// reads them back.
fn winh(x1: isize, x2: isize) -> WINH {
    WINH((((x1 & 0xFF) << 8) as u16) | ((x2 & 0xFF) as u16))
}
fn winv(y1: isize, y2: isize) -> WINV {
    WINV((((y1 & 0xFF) << 8) as u16) | ((y2 & 0xFF) as u16))
}
fn winin_of(b0: isize, e0: bool, b1: isize, e1: bool) -> WININ {
    WININ(
        ((b0 & 0x1F) as u16)
            | (if e0 { 0x20u16 } else { 0u16 })
            | (((b1 & 0x1F) as u16) << 8)
            | (if e1 { 0x2000u16 } else { 0u16 }),
    )
}
fn winout_of(bo: isize, eo: bool, bw: isize, ew: bool) -> WINOUT {
    WINOUT(
        ((bo & 0x1F) as u16)
            | (if eo { 0x20u16 } else { 0u16 })
            | (((bw & 0x1F) as u16) << 8)
            | (if ew { 0x2000u16 } else { 0u16 }),
    )
}

fn set_dispcnt_windows(gba: &mut Gba, w0: bool, w1: bool, ow: bool) {
    let mut d = gba.ppu.dispcnt.0;
    d = d & 0x1FFFu16;
    if w0 {
        d = d | 0x2000u16;
    }
    if w1 {
        d = d | 0x4000u16;
    }
    if ow {
        d = d | 0x8000u16;
    }
    gba.ppu.dispcnt = DISPCNT(d);
}

// 9a. window_cover(x1, x2) -> {empty, partial, full}, exhaustively.
fn test_window_cover_exhaustive(emu: &mut Gba) {
    println!("window_cover agrees with fill_window_cols over all 65536 (x1, x2)");
    emu.ppu.debug_layer_mask = 0x1F;
    emu.ppu.vcount = 80;
    set_dispcnt_windows(emu, true, false, false);
    emu.ppu.win0_inside = true;
    emu.ppu.winin = winin_of(0x1F, true, 0, false); // inside: all layers, effects
    emu.ppu.winout = winout_of(0x00, false, 0, false); // outside: nothing, no effects
    for c in 0..240usize {
        emu.ppu.sprite_pixels[c].window = false;
    }
    let mut bad = 0;
    let mut n_full = 0;
    let mut n_empty = 0;
    let mut n_partial = 0;
    let mut first_bad = String::new();
    for x1 in 0..=255isize {
        for x2 in 0..=255isize {
            emu.ppu.win0h = winh(x1, x2);
            compute_line_enables(emu);
            let mut covered = 0;
            for c in 0..240usize {
                if emu.ppu.line_enables[c] == 0x1F && emu.ppu.line_effects[c] {
                    covered += 1;
                } else if emu.ppu.line_enables[c] != 0 || emu.ppu.line_effects[c] {
                    bad += 1;
                    if first_bad.len() == 0 {
                        first_bad = format!("mixed state at x1={} x2={}", x1, x2);
                    }
                }
            }
            let cov = window_cover(emu.ppu.win0h);
            let want = if covered == 0 {
                wcEmpty
            } else if covered == 240 {
                wcFull
            } else {
                wcPartial
            };
            match want {
                wcEmpty => n_empty += 1,
                wcFull => n_full += 1,
                wcPartial => n_partial += 1,
            }
            if cov != want {
                bad += 1;
                if first_bad.len() == 0 {
                    first_bad = format!(
                        "x1={} x2={}: window_cover={:?} but {} columns written",
                        x1, x2, cov, covered
                    );
                }
            }
        }
    }
    check(bad == 0, "all 65536 (x1, x2) classified correctly", &first_bad);
    // All three classes must occur.
    check(
        n_full > 0 && n_empty > 0 && n_partial > 0,
        "all three classes are actually reachable",
        &format!("full={} empty={} partial={}", n_full, n_empty, n_partial),
    );
}

// 9b. WIN0V/WIN1V are latches, not comparators.
fn test_vertical_ranges(emu: &mut Gba) {
    println!("WIN0V/WIN1V vertical latches, every (y1, y2) x every line start");
    set_dispcnt_windows(emu, true, true, false);
    fn want(y1: isize, y2: isize, row: isize) -> bool {
        if y1 >= 228 {
            false // never opens
        } else if y2 >= 228 {
            true // opened on frame 1, never closes
        } else if y1 == y2 {
            false // the close wins the tie
        } else if y1 < y2 {
            row >= y1 && row < y2
        } else {
            row >= y1 || row < y2 // wraps through VBlank
        }
    }
    let mut bad = 0;
    let mut n_in = 0;
    let mut first_bad = String::new();
    for y1 in 0..=255isize {
        for y2 in 0..=255isize {
            emu.ppu.win0v = winv(y1, y2);
            emu.ppu.win1v = winv(y2, y1); // the mirror image, so both orders are hit
            emu.ppu.win0_inside = false;
            emu.ppu.win1_inside = false;
            emu.ppu.vcount = 227;
            for frame in 0..=1 {
                for row in 0..=227isize {
                    emu.ppu.vcount = row as u16;
                    latch_line_start(emu);
                    if frame == 1 {
                        let f = line_window_flags(emu);
                        if f.win0 != want(y1, y2, row) || f.win1 != want(y2, y1, row) {
                            bad += 1;
                            if first_bad.len() == 0 {
                                first_bad = format!("y1={} y2={} row={}", y1, y2, row);
                            }
                        }
                        if f.win0 {
                            n_in += 1;
                        }
                    }
                }
            }
        }
    }
    check(bad == 0, "29.9M (y1, y2, line start) decisions match the latch", &first_bad);
    check(n_in > 0, "the window is inside on at least some lines", "");
    // The suite's two configurations, by name
    for (reg, row, inside, name) in [
        (0x50E3, 0, false, "Y1=80 Y2=227: closed at line 0"),
        (0x50E3, 100, true, "Y1=80 Y2=227: open at line 100"),
        (0x50E4, 0, true, "Y1=80 Y2=228: still open at line 0"),
        (0x0000, 0, false, "Y1=Y2=0: never open"),
    ] {
        emu.ppu.win0v = WINV(reg as u16);
        emu.ppu.win0_inside = false;
        for frame in 0..=1 {
            for r in 0..=227isize {
                emu.ppu.vcount = r as u16;
                latch_line_start(emu);
                if frame == 1 && r == row {
                    let w0 = line_window_flags(emu).win0;
                    check(w0 == inside, name, "");
                }
            }
        }
    }
}

// 9b'. The BG enable delay: a BG draws while DISPCNT enables it now and at
// the sample two lines back, so an enable shows on the third line and a
// disable at once.
fn test_bg_enable_delay(emu: &mut Gba) {
    println!("BG enable delay");
    fn line_start(emu: &mut Gba, row: isize) {
        emu.ppu.vcount = row as u16;
        latch_line_start(emu);
    }
    fn drawn(emu: &Gba) -> u16 {
        (emu.ppu.dispcnt.0 >> 8) & (emu.ppu.bg_enable_hist >> 8) & 0xF
    }
    fn write_late(emu: &mut Gba, v: u8) {
        // after this line's sample
        emu.ppu.line_start_cycle = emu.scheduler.cycles as i64 - 1000;
        ppu_write(emu, 0x001, v);
    }
    fn write_early(emu: &mut Gba, v: u8) {
        // ahead of this line's sample
        emu.ppu.line_start_cycle = emu.scheduler.cycles as i64;
        ppu_write(emu, 0x001, v);
    }
    ppu_write(emu, 0x000, 0);
    write_late(emu, 0);
    for r in 0..=2 {
        line_start(emu, r);
    }
    write_late(emu, 0x01);
    check(drawn(emu) == 0, "late enable: not on the line of the write", "");
    line_start(emu, 3);
    check(drawn(emu) == 0, "late enable: not on the next line", "");
    line_start(emu, 4);
    check(drawn(emu) == 0, "late enable: not on the line after (its sample was line 2's)", "");
    line_start(emu, 5);
    check(drawn(emu) == 1, "late enable: shown from the third line", "");
    write_late(emu, 0x00);
    check(drawn(emu) == 0, "a disable is immediate", "");
    write_late(emu, 0x01);
    line_start(emu, 6);
    check(drawn(emu) == 1, "a disable between two samples leaves no delay behind", "");
    write_early(emu, 0x00);
    line_start(emu, 7);
    write_late(emu, 0x01);
    line_start(emu, 8);
    check(drawn(emu) == 0, "an early disable hides the line two samples on (line 8)", "");
    line_start(emu, 9);
    check(drawn(emu) == 0, "...and line 9, whose sample was line 7's", "");
    line_start(emu, 10);
    check(drawn(emu) == 1, "...and line 10 shows again", "");
    write_early(emu, 0x00);
    line_start(emu, 11);
    line_start(emu, 12);
    write_early(emu, 0x01);
    line_start(emu, 13);
    check(drawn(emu) == 0, "early enable: hidden on the next line", "");
    line_start(emu, 14);
    check(drawn(emu) == 1, "early enable: shown two line starts after its sample", "");
    // Leave every BG settled for the tests that follow
    emu.ppu.bg_enable_hist = 0xFFF;
}

// 9c. Differential fuzz over the whole window register space. SOUNDNESS is
// a hard failure; COMPLETENESS (uniform lines the fast path missed) is
// reported only.
fn test_uniform_window_fuzz(emu: &mut Gba) {
    println!("uniform-window fast path vs compute_line_enables (differential fuzz)");
    reseed(0xA54FF53A5F1D36F1u64);
    // A pool of coordinates that clusters on every boundary the code branches on.
    const EDGES: [isize; 15] = [0, 1, 2, 119, 120, 121, 159, 160, 161, 238, 239, 240, 241, 254, 255];
    fn coord() -> isize {
        if (nxt() & 1) == 0 {
            EDGES[(nxt() as isize % EDGES.len() as isize) as usize]
        } else {
            (nxt() & 0xFF) as isize
        }
    }

    let mut unsound = 0;
    let mut missed = 0;
    let mut missed_objwin = 0;
    let mut fired = 0;
    let mut truly_uniform = 0;
    let mut total = 0;
    let mut first_bad = String::new();
    // Coverage counters: the run must exercise what it claims to.
    let mut seen_objwin_partial = 0;
    let mut seen_both_windows = 0;
    let mut seen_wrapped_h = 0;
    let mut seen_nonuniform = 0;

    const ITERS: isize = 200_000;
    for iter in 0..ITERS {
        let w0 = (nxt() & 1) == 0;
        let w1 = (nxt() & 1) == 0;
        let ow = (nxt() & 1) == 0;
        set_dispcnt_windows(emu, w0, w1, ow);
        emu.ppu.win0h = winh(coord(), coord());
        emu.ppu.win1h = winh(coord(), coord());
        emu.ppu.win0v = winv(coord(), coord());
        emu.ppu.win1v = winv(coord(), coord());
        emu.ppu.win0_inside = (nxt() & 1) == 0;
        emu.ppu.win1_inside = (nxt() & 1) == 0;
        emu.ppu.vcount = (nxt() as isize % 160) as u16;
        // Masks: half the time from a tiny set so different sources collide,
        // half the time fully random.
        fn mask() -> isize {
            if (nxt() & 1) == 0 {
                [0isize, 0x1F, 0x07][(nxt() as isize % 3) as usize]
            } else {
                (nxt() & 0x1F) as isize
            }
        }
        fn flag() -> bool {
            (nxt() & 1) == 0
        }
        emu.ppu.winin = winin_of(mask(), flag(), mask(), flag());
        emu.ppu.winout = winout_of(mask(), flag(), mask(), flag());
        emu.ppu.debug_layer_mask = if (nxt() & 7) == 0 { (nxt() & 0x1F) as u16 } else { 0x1Fu16 };
        // OBJ window: none, all, a contiguous block, or a scatter.
        let objkind = (nxt() & 3) as isize;
        let mut any_obj = false;
        let mut all_obj = true;
        match objkind {
            0 => {
                for c in 0..240usize {
                    emu.ppu.sprite_pixels[c].window = false;
                }
                all_obj = false;
            }
            1 => {
                for c in 0..240usize {
                    emu.ppu.sprite_pixels[c].window = true;
                }
                any_obj = true;
            }
            2 => {
                let lo = nxt() as isize % 241;
                let hi = nxt() as isize % 241;
                for c in 0..240isize {
                    let v = c >= core::cmp::min(lo, hi) && c < core::cmp::max(lo, hi);
                    emu.ppu.sprite_pixels[c as usize].window = v;
                    if v {
                        any_obj = true;
                    } else {
                        all_obj = false;
                    }
                }
            }
            _ => {
                for c in 0..240usize {
                    let v = (nxt() & 1) == 0;
                    emu.ppu.sprite_pixels[c].window = v;
                    if v {
                        any_obj = true;
                    } else {
                        all_obj = false;
                    }
                }
            }
        }
        emu.ppu.line_obj_window = any_obj;
        if any_obj && !all_obj && ow {
            seen_objwin_partial += 1;
        }

        let f = line_window_flags(emu);
        if !(f.win0 || f.win1 || f.objwin) {
            continue; // the pre-existing path
        }
        total += 1;
        if f.win0 && f.win1 {
            seen_both_windows += 1;
        }
        if (f.win0 && emu.ppu.win0h.x1() as isize > emu.ppu.win0h.x2() as isize)
            || (f.win1 && emu.ppu.win1h.x1() as isize > emu.ppu.win1h.x2() as isize)
        {
            seen_wrapped_h += 1;
        }

        let mut ubits: u16 = 0;
        let mut ueff: bool = false;
        let fast = uniform_window_state(emu, f.win0, f.win1, f.objwin, &mut ubits, &mut ueff);

        compute_line_enables(emu);
        let mut uniform = true;
        for c in 1..240usize {
            if emu.ppu.line_enables[c] != emu.ppu.line_enables[0]
                || emu.ppu.line_effects[c] != emu.ppu.line_effects[0]
            {
                uniform = false;
                break;
            }
        }
        if uniform {
            truly_uniform += 1;
        } else {
            seen_nonuniform += 1;
        }

        if fast {
            fired += 1;
            let mut ok = true;
            for c in 0..240usize {
                if emu.ppu.line_enables[c] != ubits || emu.ppu.line_effects[c] != ueff {
                    ok = false;
                    break;
                }
            }
            if !ok {
                unsound += 1;
                if first_bad.len() == 0 {
                    first_bad = format!(
                        "iter {}: fast said ({}, {}) but general path has ({}, {}) .. uniform={}",
                        iter,
                        hex16(ubits),
                        ueff,
                        hex16(emu.ppu.line_enables[0]),
                        emu.ppu.line_effects[0],
                        uniform
                    );
                }
            }
        } else if uniform {
            missed += 1;
            if f.objwin {
                missed_objwin += 1;
            }
        }
    }

    check(
        unsound == 0,
        &format!(
            "no windowed line was composited as uniform when it is not ({} windowed cases, {} took the fast path)",
            total, fired
        ),
        &first_bad,
    );
    // Both kinds of line must be present in quantity, or the check above is vacuous.
    check(
        fired > total / 20 && seen_nonuniform > total / 20,
        "the fuzz produced both kinds of line in quantity",
        &format!(
            "fast={} truly_uniform={} nonuniform={} of {}",
            fired, truly_uniform, seen_nonuniform, total
        ),
    );
    check(
        seen_both_windows > 100 && seen_wrapped_h > 100 && seen_objwin_partial > 100,
        "the fuzz reached both-windows, wrapped-x and partial-OBJ-window cases",
        &format!(
            "both={} wrapped={} objwin={}",
            seen_both_windows, seen_wrapped_h, seen_objwin_partial
        ),
    );
    // Conservative misses are printed, not asserted.
    println!(
        "    conservative misses (uniform but not detected): {} of {} uniform lines ({} of them with a live OBJ window)",
        missed, truly_uniform, missed_objwin
    );
}

// 9d. Frame-level A/B with the fast path on and off, over real renders with
// real sprites, real blending and every BG mode; the second half rewrites
// window registers per scanline.
fn test_uniform_window_frames(emu: &mut Gba) {
    println!("framebuffers are byte-identical with the fast path on and off");

    fn setup(emu: &mut Gba, seed: u64, bg_mode: u8, objwin: bool) {
        reseed(seed);
        seed_memory(emu, true);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, 0);
        }
        ppu_write(emu, 0x000, bg_mode);
        ppu_write(emu, 0x001, 0x1F);
        emu.ppu.debug_layer_mask = 0x1F;
        ppu_write(emu, 0x050, (nxt() & 0xFF) as u8); // BLDCNT: random targets and mode
        ppu_write(emu, 0x051, (nxt() & 0x3F) as u8);
        ppu_write(emu, 0x052, (nxt() & 0x1F) as u8); // EVA
        ppu_write(emu, 0x053, (nxt() & 0x1F) as u8); // EVB
        ppu_write(emu, 0x054, (nxt() & 0x1F) as u8); // EVY
        for i in 0..128usize {
            // Keep the sprites on-screen, and give some of them OBJ-window mode so
            // line_obj_window is driven.
            let v = (spr_get(emu, i, 0) & !0x0300u16) & 0xFCFFu16;
            spr_set(emu, i, 0, v);
            let v = spr_get(emu, i, 0) | ((nxt() % 160) & 0xFF) as u16;
            spr_set(emu, i, 0, v);
            if objwin && (i & 3) == 0 {
                let v = spr_get(emu, i, 0) | (0b10u16 << 10);
                spr_set(emu, i, 0, v);
            }
        }
        emu.ppu.win0h = winh((nxt() & 0xFF) as isize, (nxt() & 0xFF) as isize);
        emu.ppu.win1h = winh((nxt() & 0xFF) as isize, (nxt() & 0xFF) as isize);
        emu.ppu.win0v = winv((nxt() & 0xFF) as isize, (nxt() & 0xFF) as isize);
        emu.ppu.win1v = winv((nxt() & 0xFF) as isize, (nxt() & 0xFF) as isize);
        emu.ppu.win0_inside = (nxt() & 1) == 0;
        emu.ppu.win1_inside = (nxt() & 1) == 0;
        emu.ppu.winin = WININ((nxt() & 0xFFFF) as u16);
        emu.ppu.winout = WINOUT((nxt() & 0xFFFF) as u16);
        let a = (nxt() & 1) == 0;
        let b = (nxt() & 1) == 0;
        set_dispcnt_windows(emu, a, b, objwin);
    }

    fn run(emu: &mut Gba, seed: u64, bg_mode: u8, objwin: bool, midframe: bool, disable: bool) -> u64 {
        setup(emu, seed, bg_mode, objwin);
        emu.ppu.disable_uniform_window = disable;
        // The register rewrites must be identical in both runs, so they come from
        // a private counter rather than the shared RNG.
        let mut lfsr = seed | 1u64;
        let mut result = 0xCBF29CE484222325u64;
        for row in 0u16..=159u16 {
            if midframe {
                lfsr = lfsr * 6364136223846793005u64 + 1442695040888963407u64;
                let r = (lfsr >> 33) as u32;
                match r & 7 {
                    0 => emu.ppu.win0h = winh(((r >> 3) & 0xFF) as isize, ((r >> 11) & 0xFF) as isize),
                    1 => emu.ppu.win1h = winh(((r >> 3) & 0xFF) as isize, ((r >> 11) & 0xFF) as isize),
                    2 => emu.ppu.win0_inside = (r & 8) != 0,
                    3 => emu.ppu.win1_inside = (r & 8) != 0,
                    4 => emu.ppu.winin = WININ(((r >> 3) & 0xFFFF) as u16),
                    5 => emu.ppu.winout = WINOUT(((r >> 3) & 0xFFFF) as u16),
                    6 => set_dispcnt_windows(emu, (r & 8) != 0, (r & 16) != 0, objwin && (r & 32) != 0),
                    _ => {}
                }
            }
            emu.ppu.vcount = row;
            emu.ppu.render_dirty = true;
            emu.ppu.skip_render = false;
            scanline(emu);
        }
        for &v in emu.ppu.framebuffer.iter() {
            result = (result ^ v as u64) * 0x100000001B3u64;
        }
        emu.ppu.disable_uniform_window = false;
        result
    }

    let mut mismatches = 0;
    let mut first_bad = String::new();
    let mut cases = 0;
    for bg_mode in [0u8, 1u8, 2u8, 3u8, 4u8, 5u8] {
        for objwin in [false, true] {
            for midframe in [false, true] {
                for trial in 0..6 {
                    let seed = 0x9E3779B97F4A7C15u64 * (trial + 1) as u64
                        + bg_mode as u64 * 0x1000003
                        + (if objwin { 7 } else { 0 })
                        + (if midframe { 13 } else { 0 });
                    cases += 1;
                    let a = run(emu, seed, bg_mode, objwin, midframe, false);
                    let b = run(emu, seed, bg_mode, objwin, midframe, true);
                    if a != b {
                        mismatches += 1;
                        if first_bad.len() == 0 {
                            first_bad = format!(
                                "mode {} objwin={} midframe={} trial={}: {} vs {}",
                                bg_mode,
                                objwin,
                                midframe,
                                trial,
                                hex64(a),
                                hex64(b)
                            );
                        }
                    }
                }
            }
        }
    }
    check(
        mismatches == 0,
        &format!("{} randomized frames identical with and without the fast path", cases),
        &first_bad,
    );

    // Control: the toggle must change which code runs.
    fn count_fast(emu: &mut Gba, x1: isize, x2: isize, in_bits: isize, out_bits: isize) -> isize {
        let mut result = 0;
        set_dispcnt_windows(emu, true, false, false);
        emu.ppu.win0h = winh(x1, x2);
        emu.ppu.win0_inside = true;
        emu.ppu.winin = winin_of(in_bits, false, 0, false);
        emu.ppu.winout = winout_of(out_bits, false, 0, false);
        emu.ppu.debug_layer_mask = 0x1F;
        emu.ppu.line_obj_window = false;
        for c in 0..240usize {
            emu.ppu.sprite_pixels[c].window = false;
        }
        for row in 0..=159 {
            emu.ppu.vcount = row as u16;
            let f = line_window_flags(emu);
            let mut ub: u16 = 0;
            let mut ue: bool = false;
            if uniform_window_state(emu, f.win0, f.win1, f.objwin, &mut ub, &mut ue) {
                result += 1;
            }
        }
        result
    }
    let n = count_fast(emu, 0, 240, 0x1F, 0x00);
    check(n == 160, "full-width WIN0 takes the fast path on all 160 lines", "");
    let n = count_fast(emu, 0, 120, 0x1F, 0x00);
    check(n == 0, "half-width WIN0 with differing bits takes it on none", "");
}

// 10. A per-pixel reference model: window by priority, layers sorted by
// priority with OBJ in front of an equal-priority BG, then GBATEK's colour
// effects plus the semi-transparent-OBJ rule.
fn in_winh(h: WINH, col: isize) -> bool {
    let x1 = h.x1() as isize;
    let x2 = h.x2() as isize;
    if x1 <= x2 {
        col >= x1 && col < x2
    } else {
        col < x2 || col >= x1
    }
}

struct RefWindow {
    bits: u16,
    eff: bool,
}

fn ref_window(gba: &Gba, col: isize) -> RefWindow {
    let dbg = gba.ppu.debug_layer_mask;
    let d = gba.ppu.dispcnt;
    if !(d.window_0_display() || d.window_1_display() || d.obj_window_display()) {
        return RefWindow { bits: d.default_enable_bits() & dbg, eff: true };
    }
    if d.window_0_display() && gba.ppu.win0_inside && in_winh(gba.ppu.win0h, col) {
        return RefWindow {
            bits: gba.ppu.winin.window_0_enable_bits() & dbg,
            eff: gba.ppu.winin.window_0_color_special_effect(),
        };
    }
    if d.window_1_display() && gba.ppu.win1_inside && in_winh(gba.ppu.win1h, col) {
        return RefWindow {
            bits: gba.ppu.winin.window_1_enable_bits() & dbg,
            eff: gba.ppu.winin.window_1_color_special_effect(),
        };
    }
    if d.obj_window_display() && gba.ppu.sprite_pixels[col as usize].window {
        return RefWindow {
            bits: gba.ppu.winout.obj_window_enable_bits() & dbg,
            eff: gba.ppu.winout.obj_window_color_special_effect(),
        };
    }
    RefWindow {
        bits: gba.ppu.winout.outside_enable_bits() & dbg,
        eff: gba.ppu.winout.outside_color_special_effect(),
    }
}

#[derive(Clone, Copy, Default)]
struct RefLayer {
    key: isize, // sort key: priority * 8, then OBJ (0) before BG n (1 + n)
    color: u16,
    target: isize, // BLDCNT bit: BG n = n, OBJ = 4, backdrop = 5
    semi: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
enum RefPath {
    #[default]
    rpPlain,
    rpSemiAlpha,
    rpAlpha,
    rpShade,
}
use RefPath::*;

fn ref_pixel(gba: &mut Gba, col: isize, path: &mut RefPath) -> u16 {
    // PORT: `pram` as a ptr UncheckedArray[uint16] -> halfword i of ppu.pram.
    fn pram(gba: &Gba, i: isize) -> u16 {
        let o = (i * 2) as usize;
        gba.ppu.pram[o] as u16 | ((gba.ppu.pram[o + 1] as u16) << 8)
    }
    let RefWindow { bits, eff } = ref_window(gba, col);
    let c = col as usize;
    let mut ls: Vec<RefLayer> = Vec::new();
    for bg in 0..=3isize {
        if !(bit(gba.ppu.line_bg_enables, bg) && bit(bits, bg)) {
            continue;
        }
        let k = gba.ppu.bgcnt[bg as usize].priority() as isize * 8 + 1 + bg;
        if gba.ppu.bitmap_direct && bg == 2 {
            if gba.ppu.bg2_direct_opaque[c] {
                ls.push(RefLayer { key: k, color: gba.ppu.bg2_direct[c], target: bg, ..Default::default() });
            }
        } else if gba.ppu.layer_palettes[bg as usize][c] != 0 {
            ls.push(RefLayer {
                key: k,
                color: pram(gba, gba.ppu.layer_palettes[bg as usize][c] as isize),
                target: bg,
                ..Default::default()
            });
        }
    }
    let sp = gba.ppu.sprite_pixels[c];
    if bit(bits, 4) && sp.palette != 0 {
        ls.push(RefLayer {
            key: sp.priority as isize * 8,
            color: pram(gba, 0x100 + sp.palette as isize),
            target: 4,
            semi: sp.blends,
        });
    }
    // The backdrop closes the list, twice: the layer under a backdrop top is
    // the backdrop again, so a backdrop that is both a 1st and a 2nd target
    // alpha-blends with itself
    ls.push(RefLayer { key: 1000, color: pram(gba, 0), target: 5, ..Default::default() });
    ls.push(RefLayer { key: 1001, color: pram(gba, 0), target: 5, ..Default::default() });
    // insertion sort: at most six entries, keys distinct
    for i in 1..ls.len() {
        let mut j = i;
        while j > 0 && ls[j - 1].key > ls[j].key {
            ls.swap(j - 1, j);
            j -= 1;
        }
    }
    let top = ls[0];
    let bld = gba.ppu.bldcnt.0;
    let bot_second = bit(bld, ls[1].target + 8);
    let top_first = bit(bld, top.target);
    let mode = gba.ppu.bldcnt.blend_mode() as isize;
    *path = rpPlain;
    if top.semi && bot_second {
        *path = rpSemiAlpha;
        return blend_colors(gba, top.color, ls[1].color, 1);
    }
    if eff && top_first {
        if mode == 1 && bot_second {
            *path = rpAlpha;
            return blend_colors(gba, top.color, ls[1].color, 1);
        }
        if mode == 2 || mode == 3 {
            *path = rpShade;
            return blend_colors(gba, top.color, 0, mode);
        }
    }
    top.color
}

fn test_reference_model(emu: &mut Gba) {
    println!("every pixel matches the per-pixel reference model");
    // `directed`: every window's effect bit clear, OBJ enabled everywhere,
    // semi-transparent sprites and 2nd targets guaranteed (the fog case);
    // otherwise windows, effect bits, BLDCNT and OBJ modes are all random.
    fn setup(emu: &mut Gba, seed: u64, bg_mode: u8, directed: bool) {
        reseed(seed);
        seed_memory(emu, true);
        for a in 0x000u32..=0x055u32 {
            ppu_write(emu, a, 0);
        }
        ppu_write(emu, 0x000, bg_mode);
        ppu_write(emu, 0x001, 0x1F);
        emu.ppu.debug_layer_mask = if (nxt() & 7) == 0 { (nxt() & 0x1F) as u16 } else { 0x1F };
        for bg in 0u32..=3u32 {
            let v = (nxt() & 0x03) as u8 | (nxt() & 0x0C) as u8;
            ppu_write(emu, 0x008 + 2 * bg, v);
        }
        ppu_write(emu, 0x050, (nxt() & 0xFF) as u8); // BLDCNT: random targets and mode
        ppu_write(emu, 0x051, (nxt() & 0x3F) as u8);
        ppu_write(emu, 0x052, (nxt() & 0x1F) as u8); // EVA
        ppu_write(emu, 0x053, (nxt() & 0x1F) as u8); // EVB
        ppu_write(emu, 0x054, (nxt() & 0x1F) as u8); // EVY
        if directed {
            let v = ppu_read(emu, 0x051) | 0x0F; // BG0-3 2nd targets
            ppu_write(emu, 0x051, v);
        }
        for i in 0..128usize {
            let v = (spr_get(emu, i, 0) & !0x0300u16) & 0xFCFFu16;
            spr_set(emu, i, 0, v);
            let v = spr_get(emu, i, 0) | ((nxt() % 160) & 0xFF) as u16;
            spr_set(emu, i, 0, v);
            if directed && (i & 1) == 0 {
                // half the sprites semi-transparent
                let v = (spr_get(emu, i, 0) & !(0b11u16 << 10)) | (0b01u16 << 10);
                spr_set(emu, i, 0, v);
            } else if (i & 7) == 0 {
                let v = (spr_get(emu, i, 0) & !(0b11u16 << 10)) | (0b10u16 << 10);
                spr_set(emu, i, 0, v);
            }
        }
        emu.ppu.win0h = winh((nxt() & 0xFF) as isize, (nxt() & 0xFF) as isize);
        emu.ppu.win1h = winh((nxt() & 0xFF) as isize, (nxt() & 0xFF) as isize);
        emu.ppu.win0_inside = (nxt() & 1) == 0;
        emu.ppu.win1_inside = (nxt() & 1) == 0;
        emu.ppu.winin = WININ((nxt() & 0xFFFF) as u16);
        emu.ppu.winout = WINOUT((nxt() & 0xFFFF) as u16);
        if directed {
            emu.ppu.winin = WININ((emu.ppu.winin.0 & 0x1F1Fu16) | 0x1010u16);
            emu.ppu.winout = WINOUT((emu.ppu.winout.0 & 0x1F1Fu16) | 0x1010u16);
        }
        let a = (nxt() & 1) == 0;
        let b = (nxt() & 1) == 0;
        let c = directed || (nxt() & 1) == 0;
        set_dispcnt_windows(emu, a, b, c);
    }

    let mut cases = 0;
    let mut bad = 0;
    let mut first_bad = String::new();
    let mut hits = [0isize; 4];
    let mut semi_off_hits = 0; // semi-transparent alpha where the effect bit is clear
    for directed in [false, true] {
        for bg_mode in [0u8, 1u8, 2u8, 3u8, 4u8, 5u8] {
            for trial in 0..8 {
                let seed = 0xD1B54A32D192ED03u64 * (trial + 1) as u64
                    + bg_mode as u64 * 0x2545F491
                    + (if directed { 0x9E37 } else { 0 });
                setup(emu, seed, bg_mode, directed);
                cases += 1;
                for row in 0u16..=159u16 {
                    emu.ppu.vcount = row;
                    emu.ppu.render_dirty = true;
                    emu.ppu.skip_render = false;
                    scanline(emu);
                    for col in 0..240isize {
                        let mut path = rpPlain;
                        let want = ref_pixel(emu, col, &mut path);
                        hits[path as usize] += 1;
                        if path == rpSemiAlpha && !ref_window(emu, col).eff {
                            semi_off_hits += 1;
                        }
                        let got = emu.ppu.framebuffer[row as usize * 240 + col as usize];
                        if (got & 0x7FFF) != (want & 0x7FFF) {
                            bad += 1;
                            if first_bad.len() == 0 {
                                first_bad = format!(
                                    "mode {} directed={} trial={} row {} col {}: got {} want {} ({:?})",
                                    bg_mode,
                                    directed,
                                    trial,
                                    row,
                                    col,
                                    hex16(got & 0x7FFF),
                                    hex16(want & 0x7FFF),
                                    path
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    check(
        bad == 0,
        &format!("{} randomized frames match the model pixel for pixel", cases),
        &format!("{} pixels differ; first: {}", bad, first_bad),
    );
    println!(
        "    paths: plain {}, semi alpha {} ({} with the effect bit clear), alpha {}, shade {}",
        hits[rpPlain as usize],
        hits[rpSemiAlpha as usize],
        semi_off_hits,
        hits[rpAlpha as usize],
        hits[rpShade as usize]
    );
    check(
        semi_off_hits > 1000 && hits[rpAlpha as usize] > 1000 && hits[rpShade as usize] > 1000,
        "the fuzz reaches every colour-effect path, including a semi-transparent OBJ blending where the window's effect bit is clear",
        "",
    );
}

fn main() {
    test_pack_domain();
    let mut emu = make_emu();
    test_coefficient_clamping(&mut emu);
    test_blend_hardware_values(&mut emu);
    test_fast_slow_agree(&mut emu);
    test_loops_agree_on_identities(&mut emu);
    test_blend_bottom_selection(&mut emu);
    test_effect_spans(&mut emu);
    test_disabled_bg_buffers_unread(&mut emu);
    test_determinism(&mut emu);
    test_window_cover_exhaustive(&mut emu);
    test_vertical_ranges(&mut emu);
    test_bg_enable_delay(&mut emu);
    test_uniform_window_fuzz(&mut emu);
    test_uniform_window_frames(&mut emu);
    test_reference_model(&mut emu);
    // PORT: the synthetic ROM is removed (the Nim keeps it for the next run).
    let _ = std::fs::remove_file(std::env::temp_dir().join("dingbat_ppucomposite_synthetic.gba"));
    println!();
    let n = failures.with(|f| f.get());
    if n == 0 {
        println!("ppucomposite: all checks passed");
    } else {
        println!("ppucomposite: {} check(s) FAILED", n);
        std::process::exit(1);
    }
}
