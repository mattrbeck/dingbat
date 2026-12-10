//! Super Game Boy acceptance test: drives tests/roms/sgbtest.gb (built by
//! tests/roms/sgbtest.py) through the P1 packet receiver, PAL01/PAL23,
//! ATTR_DIV, ATTR_BLK, per-cell colorization and the CHR_TRN + PCT_TRN border.
//! Every expectation is recomputed from the rules the ROM builder used.
//! Run from the repository root (the ROM paths are relative).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::common::serialize::GB_PAYLOAD_VERSION;
use dingbat_core::gb::*;

// PORT: dropped when defined(sgb_png) (DINGBAT_SGB_PNG dump; not asserted).

const ROM: &str = "tests/roms/sgbtest.gb";

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str) {
    if !cond {
        failures.set(failures.get() + 1);
        println!("FAIL: {}", msg);
    }
}

fn rgb555(r: isize, g: isize, b: isize) -> u16 {
    ((r & 0x1F) | ((g & 0x1F) << 5) | ((b & 0x1F) << 10)) as u16
}

// ---- the palettes the ROM sends (mirror of sgbtest.py) ----
const BACKDROP: u16 = 0u16; // colour 0, shared

fn pal_expect() -> [[u16; 4]; 4] {
    [
        [BACKDROP, rgb555(31, 0, 0), rgb555(0, 31, 0), rgb555(0, 0, 31)],
        [BACKDROP, rgb555(31, 31, 0), rgb555(31, 0, 31), rgb555(0, 31, 31)],
        [BACKDROP, rgb555(10, 10, 10), rgb555(20, 20, 20), rgb555(31, 31, 31)],
        [BACKDROP, rgb555(31, 16, 0), rgb555(16, 31, 0), rgb555(0, 16, 31)],
    ]
}

fn border_colors() -> [u16; 16] {
    [
        rgb555(0, 0, 0),
        rgb555(31, 0, 0),
        rgb555(0, 31, 0),
        rgb555(0, 0, 31),
        rgb555(31, 31, 0),
        rgb555(31, 0, 31),
        rgb555(0, 31, 31),
        rgb555(31, 31, 31),
        rgb555(16, 0, 0),
        rgb555(0, 16, 0),
        rgb555(0, 0, 16),
        rgb555(16, 16, 0),
        rgb555(16, 0, 16),
        rgb555(0, 16, 16),
        rgb555(16, 16, 16),
        rgb555(24, 12, 4),
    ]
}

/// ATTR_DIV (horizontal split at row 9: above = 1, line = 3, below = 2)
/// then ATTR_BLK (rect x 4..11, y 2..6, inside + its surrounding line = 0).
fn expected_attr(x: isize, y: isize) -> u8 {
    let mut result = if y < 9 {
        1u8
    } else if y == 9 {
        3u8
    } else {
        2u8
    };
    let on_edge = ((x == 4 || x == 11) && y >= 2 && y <= 6) || ((y == 2 || y == 6) && x >= 4 && x <= 11);
    let inside = x > 4 && x < 11 && y > 2 && y < 6;
    if on_edge || inside {
        result = 0u8;
    }
    result
}

fn expected_border_tile(tx: isize, ty: isize) -> isize {
    if tx >= 6 && tx < 26 && ty >= 5 && ty < 23 { 0 } else { 1 + ((tx + ty) % 15) }
}

/// Nim's `let s = m.sgb` (a ref alias): the adapter of `g`.
fn sg(g: &mut Gb) -> &mut SgbState {
    g.sgb.as_mut().unwrap()
}

/// Nim's `$` on a `seq[uint8]`: `@[15, 14]`.
fn seq_str(s: &[u8]) -> String {
    let parts: Vec<String> = s.iter().map(|v| v.to_string()).collect();
    format!("@[{}]", parts.join(", "))
}

fn new_rom_gb(path: &str) -> Box<Gb> {
    new_gb("", path, true, false, false, false).unwrap()
}

// ---- direct packet-injection tests --------------------------------------

/// Clock a whole command group down P1 the way a cart does.
fn pulse(gb: &mut Gb, group: &[u8]) {
    let packets = group.len() / 16;
    for p in 0..packets {
        joypad_write(gb, 0x00); // reset pulse
        joypad_write(gb, 0x30);
        for i in 0..16 {
            let byt = group[p * 16 + i];
            for b in 0..8 {
                // P15 low = a 1 bit, P14 low = a 0 bit; both high between.
                joypad_write(gb, if ((byt >> b) & 1) != 0 { 0x10 } else { 0x20 });
                joypad_write(gb, 0x30);
            }
        }
        joypad_write(gb, 0x20); // stop bit (0)
        joypad_write(gb, 0x30);
    }
}

fn packet(cmd: isize, total: isize, data: &[u8]) -> Vec<u8> {
    let mut result = vec![0u8; 16];
    result[0] = ((cmd << 3) as u8) | total as u8;
    for i in 0..core::cmp::min(data.len(), 15) {
        result[i + 1] = data[i];
    }
    result
}

fn fnv_frame(g: &Gb) -> u64 {
    let mut h = 0xCBF29CE484222325u64;
    for v in g.ppu.framebuffer.iter() {
        h = (h ^ *v as u64) * 0x100000001B3u64;
    }
    h
}

fn fnv_sgb(g: &Gb) -> u64 {
    let s = g.sgb.as_ref().unwrap();
    let mut b = 0xCBF29CE484222325u64;
    for v in s.border.iter() {
        b = (b ^ *v as u64) * 0x100000001B3u64;
    }
    for v in s.pal.iter() {
        b = (b ^ *v as u64) * 0x100000001B3u64;
    }
    for v in s.attr.iter() {
        b = (b ^ *v as u64) * 0x100000001B3u64;
    }
    b
}

const WARM: isize = 40;

fn runref(n: isize) -> (Vec<u64>, Vec<u64>) {
    let mut result: (Vec<u64>, Vec<u64>) = (Vec::new(), Vec::new());
    let mut r = new_rom_gb(ROM);
    r.sgb_requested = true;
    post_init(&mut r);
    for _ in 0..WARM {
        step_frame(&mut r);
    }
    for i in 0..n {
        step_frame(&mut r);
        result.0.push(fnv_frame(&r));
        result.1.push(fnv_sgb(&r));
    }
    result
}

fn hashes(g: &Gb) -> (u64, u64) {
    (fnv_frame(g), fnv_sgb(g))
}

fn main() {
    let PAL_EXPECT = pal_expect();
    let BORDER_COLORS = border_colors();

    // ---------------------------------------------------------------- run

    if !std::path::Path::new(ROM).is_file() {
        println!("missing {} -- run `python3 tests/roms/sgbtest.py`", ROM);
        std::process::exit(1);
    }

    let mut m = new_rom_gb(ROM);
    // The core defaults to no adapter, so consumers that have not asked for one
    // keep stock Game Boy behaviour.
    m.sgb_requested = true;
    post_init(&mut m);
    for _ in 0..20 {
        step_frame(&mut m);
    }

    check(m.sgb.is_some(), "SGB adapter not attached for an SGB-flagged cart");
    if m.sgb.is_none() {
        std::process::exit(1);
    }
    check(m.boot_model == bmSgb, "boot model should be bmSgb (C = 0x14 detection)");

    // ---- palettes ----
    for p in 0..4 {
        for c in 0..4 {
            let s = sg(&mut m);
            check(
                s.pal[p * 4 + c] == PAL_EXPECT[p][c],
                &format!("palette {} colour {}: got {:04X} want {:04X}", p, c, s.pal[p * 4 + c], PAL_EXPECT[p][c]),
            );
        }
    }

    // ---- attribute map ----
    let mut attr_bad = 0;
    for y in 0..18isize {
        for x in 0..20isize {
            if sg(&mut m).attr[(y * 20 + x) as usize] != expected_attr(x, y) {
                attr_bad += 1;
            }
        }
    }
    check(attr_bad == 0, &format!("{}/360 attribute cells wrong", attr_bad));

    // ---- the colorized Game Boy screen ----
    // The ROM draws vertical stripes: screen column c shows shade (c and 3).
    let mut px_bad = 0;
    let mut first_bad = String::new();
    for y in 0..144isize {
        for x in 0..160isize {
            let shade = ((x / 8) & 3) as usize;
            let pal = expected_attr(x / 8, y / 8) as usize;
            let want = PAL_EXPECT[pal][shade];
            let got = m.ppu.framebuffer[(y * 160 + x) as usize];
            if got != want {
                px_bad += 1;
                if first_bad.len() == 0 {
                    first_bad =
                        format!("({},{}) got {:04X} want {:04X} (pal {} shade {})", x, y, got, want, pal, shade);
                }
            }
        }
    }
    check(px_bad == 0, &format!("{}/23040 screen pixels wrong; first {}", px_bad, first_bad));

    // ---- the border ----
    check(sg(&mut m).border_valid, "border was never rendered (CHR_TRN/PCT_TRN)");
    let mut border_bad = 0;
    let mut border_first = String::new();
    for py in 0..224isize {
        for px in 0..256isize {
            let tile = expected_border_tile(px / 8, py / 8);
            let ci = tile & 15;
            let want = if ci == 0 { 0u16 } else { BORDER_COLORS[ci as usize] | 0x8000u16 };
            let got = sg(&mut m).border[(py * 256 + px) as usize];
            if got != want {
                border_bad += 1;
                if border_first.len() == 0 {
                    border_first = format!("({},{}) got {:04X} want {:04X} tile {}", px, py, got, want, tile);
                }
            }
        }
    }
    check(border_bad == 0, &format!("{}/57344 border pixels wrong; first {}", border_bad, border_first));

    // The 20x18 hole the Game Boy window shows through must be fully transparent.
    let mut hole_opaque = 0;
    for py in 40..184 {
        for px in 48..208 {
            if (sg(&mut m).border[py * 256 + px] & 0x8000u16) != 0 {
                hole_opaque += 1;
            }
        }
    }
    check(hole_opaque == 0, &format!("{} opaque pixels inside the GB window", hole_opaque));

    // ---- a non-SGB cart must be untouched ----
    {
        let mut plain = new_rom_gb("tests/roms/gblinktest.gb");
        plain.sgb_requested = true;
        post_init(&mut plain);
        check(plain.sgb.is_none(), "a cart without the SGB header bits got an adapter");
        check(!plain.ppu.sgb_attr, "renderer SGB hook set on a non-SGB machine");
    }

    // ---- and the adapter is OPT-IN: an SGB cart gets nothing by default ----
    {
        let mut dflt = new_rom_gb(ROM);
        check(!dflt.sgb_requested, "sgb_requested must default to false");
        post_init(&mut dflt);
        for _ in 0..20 {
            step_frame(&mut dflt);
        }
        check(dflt.sgb.is_none(), "an SGB cart got an adapter without being asked");
        check(!dflt.ppu.sgb_attr, "renderer SGB hook set without an adapter");
        check(dflt.boot_model == bmDmgABC, "boot model promoted without an adapter");
    }

    // ---- save state round trip ----
    {
        let payload = state_payload(&mut m);
        let pal_before = sg(&mut m).pal;
        let attr_before = sg(&mut m).attr;
        let chr_before = sg(&mut m).chr.clone();
        for _ in 0..3 {
            step_frame(&mut m);
        }
        // Scribble over the live state, then restore it.
        {
            let s = sg(&mut m);
            for i in 0..s.pal.len() {
                s.pal[i] = 0x1234u16;
            }
            for i in 0..s.attr.len() {
                s.attr[i] = 3u8;
            }
            for i in 0..s.chr.len() {
                s.chr[i] = 0xAAu8;
            }
        }
        apply_state_payload(&mut m, &payload).unwrap();
        let s = sg(&mut m);
        check(s.pal == pal_before, "SGB palettes did not survive a state round trip");
        check(s.attr == attr_before, "SGB attribute map did not survive a state round trip");
        check(s.chr == chr_before, "SGB border tiles did not survive a state round trip");
        // The border image itself is derived, and re-rendered inline by the loader:
        // both frontends size the window from border_valid, so it must be true the
        // instant the load returns, not one frame later.
        check(s.border_valid, "border was not re-rendered by the state loader");
        let mut post_bad = 0;
        for py in 0..224isize {
            for px in 0..256isize {
                let tile = expected_border_tile(px / 8, py / 8);
                let ci = tile & 15;
                let want = if ci == 0 { 0u16 } else { BORDER_COLORS[ci as usize] | 0x8000u16 };
                if s.border[(py * 256 + px) as usize] != want {
                    post_bad += 1;
                }
            }
        }
        check(post_bad == 0, &format!("border image wrong after a state load: {} px", post_bad));
        check(GB_PAYLOAD_VERSION >= 5u32, "the SGB section needs GB payload revision 5 or later");
    }

    // ---- direct packet-injection tests --------------------------------------
    // Command shapes the synthetic ROM cannot reach, driven through the SAME
    // receiver the cart uses (P1 writes, reset pulse, LSB-first bits, stop bit).

    'multi_packet_attr_chr: {
        // ATTR_CHR with 40 data sets, which needs two packets: 4 header/param bytes
        // plus 10 data bytes fit in packet 0, the rest continue in packet 1.
        let mut m2 = new_rom_gb(ROM);
        m2.sgb_requested = true;
        post_init(&mut m2);
        for _ in 0..20 {
            step_frame(&mut m2);
        }
        {
            let s2 = sg(&mut m2);
            for i in 0..s2.attr.len() {
                s2.attr[i] = 0;
            }
        }

        const N: usize = 40;
        let mut grp = vec![0u8; 32];
        grp[0] = ((0x07 << 3) as u8) | 2; // ATTR_CHR, 2 packets
        grp[1] = 0; // start X
        grp[2] = 0; // start Y
        grp[3] = (N & 0xFF) as u8;
        grp[4] = (N >> 8) as u8;
        grp[5] = 0; // left to right
        // Data set i gets palette (i mod 4); four sets per byte, MSB pair first.
        for i in 0..N {
            let o = 6 + (i / 4);
            grp[o] = grp[o] | (((i % 4) as u8) << (6 - (i % 4) * 2));
        }
        pulse(&mut m2, &grp);
        let mut chr_bad = 0;
        for i in 0..N {
            let x = i % 20;
            let y = i / 20;
            if sg(&mut m2).attr[y * 20 + x] != (i % 4) as u8 {
                chr_bad += 1;
            }
        }
        check(chr_bad == 0, &format!("ATTR_CHR across two packets: {}/{} cells wrong", chr_bad, N));
        // Everything past the 40 sets must be untouched.
        check(sg(&mut m2).attr[N] == 0, "ATTR_CHR wrote past its data-set count");

        // ATTR_LIN: one horizontal line (row 5 -> palette 2) and one vertical
        // (column 3 -> palette 1).
        pulse(&mut m2, &packet(0x05, 1, &[2u8, 0x80u8 | (2u8 << 5) | 5u8, (1u8 << 5) | 3u8]));
        let mut lin_bad = 0;
        for x in 0..20 {
            if x != 3 && sg(&mut m2).attr[5 * 20 + x] != 2 {
                lin_bad += 1;
            }
        }
        for y in 0..18 {
            if sg(&mut m2).attr[y * 20 + 3] != 1 {
                lin_bad += 1;
            }
        }
        check(lin_bad == 0, &format!("ATTR_LIN: {} cells wrong", lin_bad));

        // PAL_SET pulls four palettes out of the system palette RAM PAL_TRN fills
        // and can apply an attribute file; seed both directly (the VRAM transfers
        // are covered by the ROM above).
        {
            let s2 = sg(&mut m2);
            for id in 0..512 {
                for c in 0..4 {
                    s2.syspal[id * 4 + c] = ((id * 4 + c) & 0x7FFF) as u16;
                }
            }
            for i in 0..s2.atf.len() {
                s2.atf[i] = 0;
            }
            // ATF 3: every cell palette 2 (bit pairs 10 10 10 10 = 0xAA).
            for i in 0..90 {
                s2.atf[3 * 90 + i] = 0xAA;
            }
        }
        pulse(
            &mut m2,
            &packet(
                0x0A,
                1,
                &[
                    0x07u8,
                    0x00, // palette 0 <- system palette 7
                    0x40u8,
                    0x01, // palette 1 <- system palette 320
                    0x02u8,
                    0x00, // palette 2 <- system palette 2
                    0x09u8,
                    0x00,         // palette 3 <- system palette 9
                    0x80u8 | 3u8, // apply ATF 3
                ],
            ),
        );
        {
            let s2 = sg(&mut m2);
            check(
                s2.pal[1] == (7 * 4 + 1) as u16 && s2.pal[3] == (7 * 4 + 3) as u16,
                "PAL_SET did not copy system palette 7 into palette 0",
            );
            check(s2.pal[4 * 1 + 2] == (320 * 4 + 2) as u16, "PAL_SET did not copy system palette 320 into palette 1");
            // Colour 0 is one shared backdrop, taken from palette 0's.
            check(
                s2.pal[0] == s2.pal[4] && s2.pal[4] == s2.pal[8] && s2.pal[8] == s2.pal[12],
                "PAL_SET left the four colour 0s unshared",
            );
            let mut atf_bad = 0;
            for a in s2.attr.iter() {
                if *a != 2 {
                    atf_bad += 1;
                }
            }
            check(atf_bad == 0, &format!("PAL_SET's Apply-ATF flag: {}/360 cells wrong", atf_bad));

            // ATTR_SET on its own, with the cancel-mask bit.
            for i in 0..90 {
                s2.atf[5 * 90 + i] = 0x55; // every cell palette 1
            }
            s2.mask = 2;
        }
        pulse(&mut m2, &packet(0x16, 1, &[0x40u8 | 5u8]));
        let s2 = sg(&mut m2);
        check(s2.attr[0] == 1 && s2.attr[359] == 1, "ATTR_SET did not apply ATF 5");
        check(s2.mask == 0, "ATTR_SET bit 6 did not cancel the mask");
    }

    'mask_en: {
        let mut m3 = new_rom_gb(ROM);
        m3.sgb_requested = true;
        post_init(&mut m3);
        for _ in 0..30 {
            step_frame(&mut m3);
        }
        let mut live: Vec<u16> = Vec::new();
        for v in m3.ppu.framebuffer.iter() {
            live.push(*v);
        }

        // MASK_EN 1 freezes the picture the SNES last stored.
        pulse(&mut m3, &packet(0x17, 1, &[1u8]));
        for _ in 0..5 {
            step_frame(&mut m3);
        }
        let mut frozen_ok = true;
        for i in 0..live.len() {
            if m3.ppu.framebuffer[i] != live[i] {
                frozen_ok = false;
            }
        }
        check(frozen_ok, "MASK_EN 1 did not freeze the screen");

        // MASK_EN 2 blanks it black.
        pulse(&mut m3, &packet(0x17, 1, &[2u8]));
        step_frame(&mut m3);
        let mut black = true;
        for v in m3.ppu.framebuffer.iter() {
            if *v != 0 {
                black = false;
            }
        }
        check(black, "MASK_EN 2 did not blank the screen to black");

        // MASK_EN 3 blanks it to the backdrop (colour 0).
        pulse(&mut m3, &packet(0x17, 1, &[3u8]));
        step_frame(&mut m3);
        let mut backdrop_ok = true;
        let pal0 = sg(&mut m3).pal[0];
        for v in m3.ppu.framebuffer.iter() {
            if *v != pal0 {
                backdrop_ok = false;
            }
        }
        check(backdrop_ok, "MASK_EN 3 did not blank the screen to the backdrop");

        // MASK_EN 0 hands the screen back.
        pulse(&mut m3, &packet(0x17, 1, &[0u8]));
        for _ in 0..3 {
            step_frame(&mut m3);
        }
        let mut restored = false;
        let pal0 = sg(&mut m3).pal[0];
        for v in m3.ppu.framebuffer.iter() {
            if *v != 0 && *v != pal0 {
                restored = true;
            }
        }
        check(restored, "MASK_EN 0 did not release the screen");
    }

    'mlt_req: {
        let mut m4 = new_rom_gb(ROM);
        m4.sgb_requested = true;
        post_init(&mut m4);
        for _ in 0..20 {
            step_frame(&mut m4);
        }
        check(sg(&mut m4).players == 1, "player count should start at 1");
        // Deselecting both groups reads a joypad ID: 0xF, 0xE, 0xD, 0xC for players
        // 1..4, advancing on each rising edge of P15.
        pulse(&mut m4, &packet(0x11, 1, &[1u8])); // two players
        check(sg(&mut m4).players == 2, "MLT_REQ 1 should select two players");
        joypad_write(&mut m4, 0x30);
        let mut ids: Vec<u8> = Vec::new();
        for _ in 0..4 {
            ids.push(joypad_read(&mut m4) & 0x0F);
            joypad_write(&mut m4, 0x10); // P15 low
            joypad_write(&mut m4, 0x30); // rising edge -> next player
        }
        check(
            ids == vec![0x0Fu8, 0x0Eu8, 0x0Fu8, 0x0Eu8],
            &format!("two-player joypad IDs should alternate 0xF/0xE, got {}", seq_str(&ids)),
        );
        pulse(&mut m4, &packet(0x11, 1, &[0u8])); // back to one player
        check(sg(&mut m4).players == 1, "MLT_REQ 0 should return to one player");
        joypad_write(&mut m4, 0x30);
        joypad_write(&mut m4, 0x10);
        joypad_write(&mut m4, 0x30);
        check((joypad_read(&mut m4) & 0x0F) == 0x0F, "one-player mode must always read joypad ID 0xF");
    }

    // ---- a state written WITH the adapter must load WITHOUT it, and back ----
    'cross_config_state: {
        let mut withsgb = new_rom_gb(ROM);
        withsgb.sgb_requested = true;
        post_init(&mut withsgb);
        for _ in 0..20 {
            step_frame(&mut withsgb);
        }
        check(withsgb.sgb.is_some(), "cross-config: setup machine has no adapter");
        let sgb_payload = state_payload(&mut withsgb);

        // Super Game Boy is a frontend setting, so this is an ordinary thing for a
        // user to do: save with it on, turn it off, load.
        let mut without = new_rom_gb(ROM);
        post_init(&mut without);
        check(without.sgb.is_none(), "cross-config: control machine got an adapter");
        let mut ok_off = true;
        match apply_state_payload(&mut without, &sgb_payload) {
            Ok(()) => {}
            Err(e) => {
                ok_off = false;
                println!("  ({})", e.msg);
            }
        }
        check(ok_off, "an SGB state must load into a machine with SGB turned off");
        if ok_off {
            step_frame(&mut without);
            let mut mono = true;
            for v in without.ppu.framebuffer.iter() {
                if !DMG_COLORS.contains(v) {
                    mono = false;
                }
            }
            check(mono, "after loading an SGB state with SGB off, the screen must be plain DMG shades");
        }

        // And the other way: a state written without the section into a machine
        // that has an adapter.
        let plain_payload = state_payload(&mut without);
        let mut back = new_rom_gb(ROM);
        back.sgb_requested = true;
        post_init(&mut back);
        let mut ok_on = true;
        match apply_state_payload(&mut back, &plain_payload) {
            Ok(()) => {}
            Err(e) => {
                ok_on = false;
                println!("  ({})", e.msg);
            }
        }
        check(ok_on, "a non-SGB state must load into a machine with SGB turned on");
    }

    // ---- the save/restore shapes the emulator actually uses -----------------
    // Save states, rewind (~6x a second) and run-ahead (every frame) all go
    // through the same payload, so a field the SGB section drops shows up as a
    // divergence from an uninterrupted reference run.
    'state_shapes: {
        // The ROM's setup runs with the LCD OFF and states are only written at a
        // frame boundary in vblank (load_ppu_state rejects mode 2 or 3), so warm
        // up past the setup before saving.
        const N: isize = 240;
        let (refFb, refBd) = runref(N);

        // Save + restore on every frame must be invisible.
        {
            let mut g = new_rom_gb(ROM);
            g.sgb_requested = true;
            post_init(&mut g);
            for _ in 0..WARM {
                step_frame(&mut g);
            }
            let mut bad: isize = -1;
            for i in 0..N {
                step_frame(&mut g);
                let p = state_payload(&mut g);
                apply_state_payload(&mut g, &p).unwrap();
                let (h, b) = hashes(&g);
                if h != refFb[i as usize] || b != refBd[i as usize] {
                    bad = i;
                    break;
                }
            }
            check(bad < 0, &format!("save+restore every frame is transparent (broke at {})", bad));
        }

        // Run-ahead: save, run a speculative frame, roll back.
        {
            let mut g = new_rom_gb(ROM);
            g.sgb_requested = true;
            post_init(&mut g);
            for _ in 0..WARM {
                step_frame(&mut g);
            }
            let mut bad: isize = -1;
            for i in 0..N {
                step_frame(&mut g);
                let p = state_payload(&mut g);
                step_frame(&mut g);
                apply_state_payload(&mut g, &p).unwrap();
                let (h, b) = hashes(&g);
                if h != refFb[i as usize] || b != refBd[i as usize] {
                    bad = i;
                    break;
                }
            }
            check(bad < 0, &format!("run-ahead speculate + roll back is transparent (broke at {})", bad));
        }

        // Rewind: jump six frames back and replay forward.
        {
            let mut g = new_rom_gb(ROM);
            g.sgb_requested = true;
            post_init(&mut g);
            for _ in 0..WARM {
                step_frame(&mut g);
            }
            let mut ring: Vec<Vec<u8>> = Vec::new();
            let mut bad: isize = -1;
            for i in 0..N {
                step_frame(&mut g);
                ring.push(state_payload(&mut g));
                if ring.len() > 8 {
                    ring.remove(0);
                }
                if i > 40 && i % 20 == 0 {
                    let before = hashes(&g);
                    let p = ring[ring.len() - 7].clone();
                    apply_state_payload(&mut g, &p).unwrap();
                    for _ in 0..6 {
                        step_frame(&mut g);
                    }
                    if hashes(&g) != before {
                        bad = i;
                        break;
                    }
                }
            }
            check(bad < 0, &format!("rewind six frames and replay is deterministic (broke at {})", bad));
        }
    }

    if failures.get() == 0 {
        println!("sgb_test: all checks passed");
    } else {
        println!("sgb_test: {} failure(s)", failures.get());
        std::process::exit(1);
    }
}
