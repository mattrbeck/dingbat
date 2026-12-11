//! The single-core GB modes of `tests/dingbat_test.nim`: MagenTests, the
//! batched gambatte / GBMicrotest / DocBoy scorers and ZoomTen's mbc30test.
use super::change_file_ext;
use super::*;
use dingbat_core::gb::*;
use png_reader::{PngImage, read_png};
use std::collections::HashMap;
use std::io::BufRead;

const GB_WIDTH: isize = dingbat_core::gb::GB_WIDTH as isize;
const GB_HEIGHT: isize = dingbat_core::gb::GB_HEIGHT as isize;

// ==================== alloncm/MagenTests ====================
//
// CGB test ROMs whose verdict is the screen colour (src/common.asm: WHITE
// $FFFF, RED $001F, GREEN $03E0, BLUE $7C00; each README entry says what
// they mean). Not a screenshot comparison: the repo ships no 160x144
// reference frame, and a self-generated hash would be a golden with nothing
// behind it.
//   magen-green: "the screen should be all green"; red and blue are the two
//     named failure modes (hblank_vram_dma: red = the HBlank HDMA never ran,
//     blue = it ran while the CPU was halted).
//   magen-nored: bg_oam_priority draws a pattern whose stated result is
//     "... with no red lines", so the machine-checkable part is the absence
//     of red.
pub fn magen_test(rom_path: &str, timeout_frames: isize, require_all_green: bool) -> i32 {
    const MagenWhite: u16 = 0x7FFFu16;
    const MagenRed: u16 = 0x001Fu16;
    const MagenGreen: u16 = 0x03E0u16;
    const MagenBlue: u16 = 0x7C00u16;
    let mut emu = make_test_gb(rom_path);
    for _ in 0..timeout_frames {
        emu.step_frame();
    }
    let (mut white, mut red, mut green, mut blue, mut other) = (0isize, 0isize, 0isize, 0isize, 0isize);
    for &px in &emu.ppu.framebuffer {
        match px & 0x7FFFu16 {
            MagenWhite => white += 1,
            MagenRed => red += 1,
            MagenGreen => green += 1,
            MagenBlue => blue += 1,
            _ => other += 1,
        }
    }
    let total = emu.ppu.framebuffer.len() as isize;
    let good = if require_all_green { green } else { total - red };
    let pct = 100.0 * good as f64 / total as f64;
    let mut why = "";
    if require_all_green && green != total {
        if blue > 0 {
            why = "; blue = the operation ran while the CPU was halted";
        } else if red > 0 {
            why = "; red = the operation did not run at all";
        }
    }
    println!(
        "{:.1}% correct ({good}/{total} pixels; white {white} red {red} green {green} blue {blue} other {other}{why})",
        pct
    );
    if good == total { 0 } else { 1 }
}

// ==================== gambatte suite (batched) ====================
//
// sinamas' gambatte ROMs from the c-sp/game-boy-test-roms bundle; scoring
// rules (15 frames, device token, `_out<hex>` glyphs or a PNG) are in
// tests/README.md. Nearly all ship a CGB header even for the DMG half, so the
// DMG run needs force_dmg. Batched: one process scores a whole list file.

// Hex-digit glyph bitmaps: 8 rows, one byte per row, bit 7 = leftmost,
// 1 = black. Harvested from the ROMs' own rendered output with
// `--mode=gambatte --dump-tiles` over ROMs that name the digit they draw,
// NOT copied from gambatte-core (GPL-2.0; this tree is MIT). Regenerate the
// same way if a bundle changes the font.
pub const GambatteGlyphs: [[u8; 8]; 16] = [
    [0x00u8, 0x7Fu8, 0x41u8, 0x41u8, 0x41u8, 0x41u8, 0x41u8, 0x7Fu8], // 0
    [0x00u8, 0x08u8, 0x08u8, 0x08u8, 0x08u8, 0x08u8, 0x08u8, 0x08u8], // 1
    [0x00u8, 0x7Fu8, 0x01u8, 0x01u8, 0x7Fu8, 0x40u8, 0x40u8, 0x7Fu8], // 2
    [0x00u8, 0x7Fu8, 0x01u8, 0x01u8, 0x3Fu8, 0x01u8, 0x01u8, 0x7Fu8], // 3
    [0x00u8, 0x41u8, 0x41u8, 0x41u8, 0x7Fu8, 0x01u8, 0x01u8, 0x01u8], // 4
    [0x00u8, 0x7Fu8, 0x40u8, 0x40u8, 0x7Eu8, 0x01u8, 0x01u8, 0x7Eu8], // 5
    [0x00u8, 0x7Fu8, 0x40u8, 0x40u8, 0x7Fu8, 0x41u8, 0x41u8, 0x7Fu8], // 6
    [0x00u8, 0x7Fu8, 0x01u8, 0x02u8, 0x04u8, 0x08u8, 0x10u8, 0x10u8], // 7
    [0x00u8, 0x3Eu8, 0x41u8, 0x41u8, 0x3Eu8, 0x41u8, 0x41u8, 0x3Eu8], // 8
    [0x00u8, 0x7Fu8, 0x41u8, 0x41u8, 0x7Fu8, 0x01u8, 0x01u8, 0x7Fu8], // 9
    [0x00u8, 0x08u8, 0x22u8, 0x41u8, 0x7Fu8, 0x41u8, 0x41u8, 0x41u8], // A
    [0x00u8, 0x7Eu8, 0x41u8, 0x41u8, 0x7Eu8, 0x41u8, 0x41u8, 0x7Eu8], // B
    [0x00u8, 0x3Eu8, 0x41u8, 0x40u8, 0x40u8, 0x40u8, 0x41u8, 0x3Eu8], // C
    [0x00u8, 0x7Eu8, 0x41u8, 0x41u8, 0x41u8, 0x41u8, 0x41u8, 0x7Eu8], // D
    [0x00u8, 0x7Fu8, 0x40u8, 0x40u8, 0x7Fu8, 0x40u8, 0x40u8, 0x7Fu8], // E
    [0x00u8, 0x7Fu8, 0x40u8, 0x40u8, 0x7Fu8, 0x40u8, 0x40u8, 0x40u8], // F
];

pub const GambatteFrames: isize = 15;

/// One pixel as the 24-bit RGB the reference PNGs are encoded in, masked
/// to 0xF8F8F8 (top 5 bits per channel). CGB: the bundle's integer
/// conversion of the 5-bit channels, which every CGB reference PNG uses;
/// white lands on 0xF8F8F8 only, so glyph matching stays exact. DMG: plain
/// grey shades, mapped as the mealybug/acid2 screenshot path does.
pub fn gambatte_pixel(c: u16, cgb: bool) -> u32 {
    if cgb {
        let r = (c & 0x1F) as isize;
        let g = ((c >> 5) & 0x1F) as isize;
        let b = ((c >> 10) & 0x1F) as isize;
        let rr = ((r * 13 + g * 2 + b) >> 1) as u32;
        let gg = ((g * 3 + b) << 1) as u32;
        let bb = ((r * 3 + g * 2 + b * 11) >> 1) as u32;
        ((rr << 16) | (gg << 8) | bb) & 0xF8F8F8u32
    } else {
        let s = bgr555_to_grey(c) as u32;
        ((s << 16) | (s << 8) | s) & 0xF8F8F8u32
    }
}

/// The 8x8 tile at glyph column `col` of the screen's top row, as a
/// bit-per-pixel mask (bit 7 = leftmost, 1 = black). A tile holding anything
/// other than pure black and pure white comes back as all-ones, which no
/// glyph can equal (every glyph's row 0 is blank).
pub fn gambatte_tile(fb: &[u16], col: isize, cgb: bool) -> [u8; 8] {
    let mut result = [0u8; 8];
    for y in 0..8isize {
        let mut bits = 0u8;
        for x in 0..8isize {
            let p = gambatte_pixel(fb[(y * GB_WIDTH + col * 8 + x) as usize], cgb);
            if p == 0u32 {
                bits = bits | (0x80u8 >> x);
            } else if p != 0xF8F8F8u32 {
                return [0xFFu8, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
            }
        }
        result[y as usize] = bits;
    }
    result
}

pub fn gambatte_digit(t: [u8; 8]) -> u8 {
    for i in 0..16 {
        if GambatteGlyphs[i] == t {
            return b"0123456789ABCDEF"[i];
        }
    }
    b'?'
}

// gambatte's `_outaudio0/1` verdict: after the run, "audio0" iff every one of
// the final frame's 35,112 samples equals the first, "audio1" otherwise. Its
// sample stream is the raw mix at 2 MHz (one sample per two T-cycles) with no
// output filter, so the probe runs the mixer at that cadence
// (GbApu.probe_period = 2) and compares the pre-DC-blocker mix.
pub const GambatteAudioProbePeriod: isize = 2;

/// A batched row starts on a fresh chip. new_gb has already applied any
/// .sav beside the ROM (cart RAM, RTC, EEPROM), so load the cart again
/// from a copy with none beside it, and detach the battery file. Call it
/// before post_init, which wires the cart in.
pub fn fresh_cart(gb: &mut Gb, rom: &str) -> Result<(), String> {
    if std::path::Path::new(&change_file_ext(rom, ".sav")).is_file() {
        let tmp = std::env::temp_dir().to_string_lossy().into_owned();
        let dir = path_join(&tmp, &format!("dingbat-fresh-cart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{e}"))?;
        let copy = path_join(&dir, &extract_filename(rom));
        std::fs::copy(rom, &copy).map_err(|e| format!("{e}"))?;
        gb.cartridge = load_cartridge(&copy).map_err(|e| format!("{e}"))?;
        let _ = std::fs::remove_dir_all(&dir);
    }
    gb.cartridge.sav_path = String::new();
    Ok(())
}

pub fn gambatte_run(rom: &str, cgb: bool, frames: isize, audio: bool) -> Result<Box<Gb>, String> {
    // PORT: a ROM that cannot be read reports Nim readFile's message.
    let mut result = new_gb("", rom, true, false, cgb, !cgb).map_err(|_| format!("cannot open: {rom}"))?;
    // Read-only fixtures in a shared cache dir: no .sav in, none out.
    fresh_cart(&mut result, rom)?;
    result.test_output = Some(Box::new(TestOutput::default()));
    result.post_init();
    if !audio {
        for _ in 0..frames - 1 {
            result.step_frame();
        }
        // The scored frame's palette transition pixels only (GbRacePx).
        GB_RACE_PX.with_borrow_mut(|v| v.clear());
        GB_RACE_OPEN.set(false);
        GB_RACE_ON.set(true);
        result.step_frame();
        GB_RACE_ON.set(false);
        return Ok(result);
    }
    // Audio rows: the probe cadence is engaged two frames early so the sample
    // event is already on the 2 MHz grid, then the comparison window is one
    // frame of samples starting `shift` T-cycles after the penultimate frame
    // boundary (DINGBAT_GAM_AUDIO_SHIFT, default 0: exactly the final frame).
    // The run continues one frame past the end so a positive shift is covered.
    let mut shift: isize = 0;
    if let Ok(v) = nim_parse_int(&std::env::var("DINGBAT_GAM_AUDIO_SHIFT").unwrap_or_else(|_| "0".to_string())) {
        shift = v;
    }
    const per_frame: isize = 70224 / GambatteAudioProbePeriod;
    for _ in 0..frames - 3 {
        result.step_frame();
    }
    result.apu.probe_period = GambatteAudioProbePeriod as u32;
    result.step_frame();
    result.apu.probe_armed = false;
    result.apu.probe_constant = true;
    result.apu.probe_samples = 0;
    result.apu.probe_skip = per_frame + shift / GambatteAudioProbePeriod;
    result.apu.probe_limit = per_frame;
    result.step_frame();
    result.step_frame();
    if shift > 0 {
        result.step_frame();
    }
    Ok(result)
}

/// `lines(path)`; an unreadable list is an exception nothing catches.
fn read_lines(path: &str) -> Vec<String> {
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => die(&format!("cannot open: {path} ({e}) [IOError]")),
    };
    std::io::BufReader::new(f).lines().map(|l| l.unwrap_or_default()).collect()
}

/// The `--out` file or stdout, one verdict per line.
struct VerdictOut {
    file: Option<std::io::BufWriter<std::fs::File>>,
}

impl VerdictOut {
    fn write_line(&mut self, s: &str) {
        match &mut self.file {
            Some(f) => {
                let _ = writeln!(f, "{s}");
            }
            None => println!("{s}"),
        }
    }
}

/// Scores a list of gambatte tests in one process. Each line is
/// `<dmg|cgb>\t<hex|png|audio>\t<expected>\t<rom path>` (audio: expected is
/// `0` = the final frame's mix is constant, `1` = it is not); one
/// `GAM <index> <PASS|FAIL> <detail>` line comes back per input, in order.
///
/// Verdicts go to `--out=<file>` when given: the runner does not drain shard
/// stdout, so thousands of verdicts into an inherited pipe block forever.
pub fn gambatte_batch(list_path: &str, out_path: &str, frames: isize, dump_tiles: isize) -> i32 {
    let to_file = out_path.len() > 0;
    let mut out = VerdictOut { file: None };
    if to_file {
        match std::fs::File::create(out_path) {
            Ok(f) => out.file = Some(std::io::BufWriter::new(f)),
            Err(_) => {
                println!("GAMBATTE: cannot open --out file {out_path}");
                return 1;
            }
        }
    }

    let mut entries: Vec<(String, String, String, String)> = Vec::new();
    for line in read_lines(list_path) {
        if line.len() == 0 {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 4 {
            println!("GAMBATTE: malformed list line: {line}");
            return 1;
        }
        entries.push((f[0].to_string(), f[1].to_string(), f[2].to_string(), f[3].to_string()));
    }

    let mut png_cache: HashMap<String, PngImage> = HashMap::new();
    let mut passes = 0;
    for (idx, (dev, kind, expected, rom)) in entries.iter().enumerate() {
        let cgb = dev == "cgb";
        let mut ok = false;
        let mut detail = String::new();
        // try: ... except CatchableError
        let r = (|| -> Result<(bool, String), String> {
            let emu = gambatte_run(rom, cgb, frames, kind == "audio")?;
            let fb = &emu.ppu.framebuffer;
            // DINGBAT_GAM_DUMP=<dir> writes each scored frame as a PPM in the
            // comparison's colour space, to see WHERE a png row disagrees.
            let dump_dir = get_env("DINGBAT_GAM_DUMP");
            if dump_dir.len() > 0 {
                let path =
                    path_join(&dump_dir, &format!("{idx}_{dev}_{}.ppm", change_file_ext(&extract_filename(rom), "")));
                let mut f: Vec<u8> = format!("P6\n{GB_WIDTH} {GB_HEIGHT}\n255\n").into_bytes();
                for i in 0..(GB_WIDTH * GB_HEIGHT) as usize {
                    let p = gambatte_pixel(fb[i], cgb);
                    f.push(((p >> 16) & 0xFF) as u8);
                    f.push(((p >> 8) & 0xFF) as u8);
                    f.push((p & 0xFF) as u8);
                }
                std::fs::write(&path, &f).map_err(|_| format!("cannot open: {path}"))?;
            }
            if dump_tiles > 0 {
                let mut rows: Vec<String> = Vec::new();
                for col in 0..dump_tiles {
                    let t = gambatte_tile(fb, col, cgb);
                    let mut s = String::new();
                    for b in t {
                        s.push_str(&nim_to_hex(b as u64, 2));
                    }
                    rows.push(s);
                }
                println!("TILES {idx} {} {}", extract_filename(rom), rows.join(" "));
            }
            let ok;
            let detail;
            match kind.as_str() {
                "hex" => {
                    let mut got = String::new();
                    for col in 0..expected.len() as isize {
                        got.push(gambatte_digit(gambatte_tile(fb, col, cgb)) as char);
                    }
                    ok = got == expected.to_ascii_uppercase();
                    detail = if ok { got } else { format!("got {got}, expected {}", expected.to_ascii_uppercase()) };
                }
                "png" => {
                    if !png_cache.contains_key(expected) {
                        let img = read_png(expected)?;
                        png_cache.insert(expected.clone(), img);
                    }
                    let img = &png_cache[expected];
                    if img.width != GB_WIDTH || img.height != GB_HEIGHT || img.channels != 3 {
                        ok = false;
                        detail = format!("bad reference image {expected}");
                    } else {
                        // A DMG palette write's transition pixel is a race on hardware
                        // (docs/dev/gb-failure-triage.md C7: one DMG photographed shows both
                        // outcomes in one frame), and gambatte's DMG references are its own
                        // framebuffer dumps, which draw a clean edge there. On a DMG row the
                        // reference may hold either clean colour at a pixel dingbat painted
                        // as a transition (GbRacePx); every other pixel is exact.
                        let mut race: HashMap<isize, (u32, u32)> = HashMap::new();
                        if !cgb {
                            GB_RACE_PX.with_borrow(|v| {
                                for r in v {
                                    race.insert(
                                        r.idx as isize,
                                        (gambatte_pixel(r.clean_old, false), gambatte_pixel(r.clean_new, false)),
                                    );
                                }
                            });
                        }
                        let (mut diff, mut raced) = (0isize, 0isize);
                        for i in 0..(GB_WIDTH * GB_HEIGHT) as usize {
                            let want = (((img.pixels[i * 3] as u32) << 16)
                                | ((img.pixels[i * 3 + 1] as u32) << 8)
                                | (img.pixels[i * 3 + 2] as u32))
                                & 0xF8F8F8u32;
                            if gambatte_pixel(fb[i], cgb) != want {
                                let hit = race.get(&(i as isize));
                                if hit.is_some() && (want == hit.unwrap().0 || want == hit.unwrap().1) {
                                    raced += 1;
                                } else {
                                    diff += 1;
                                }
                            }
                        }
                        ok = diff == 0;
                        detail = if !ok {
                            format!("{diff}/{} pixels differ", GB_WIDTH * GB_HEIGHT)
                        } else if raced > 0 {
                            format!("png match ({raced} transition pixels at the clean edge)")
                        } else {
                            "png match".to_string()
                        };
                    }
                }
                "audio" => {
                    let constant = emu.apu.probe_constant;
                    let got = if constant { "0" } else { "1" };
                    ok = got == expected;
                    detail = format!(
                        "audio{got} (mix {} over {} samples){}",
                        if constant { "constant" } else { "varies" },
                        emu.apu.probe_samples,
                        if ok { String::new() } else { format!(", expected audio{expected}") }
                    );
                }
                _ => {
                    ok = false;
                    detail = format!("unknown kind {kind}");
                }
            }
            Ok((ok, detail))
        })();
        match r {
            Ok((o, d)) => {
                ok = o;
                detail = d;
            }
            Err(e) => detail = format!("exception: {e}"),
        }
        if ok {
            passes += 1;
        }
        let verdict = format!("GAM {idx} {} {detail}", if ok { "PASS" } else { "FAIL" });
        out.write_line(&verdict);
    }
    let done = format!("GAMBATTE-DONE {passes}/{}", entries.len());
    out.write_line(&done);
    0
}

// ==================== GBMicrotest (batched) ====================
//
// 513 ROMs of two frames each, so process spawn dominated a process-per-ROM
// run; one process per core over a list instead. Safe for these ROMs: they
// are no_save, write no files, and each gets a fresh GB.

/// One GBMicrotest ROM, built and stepped exactly as the single-ROM path does
/// (`--mode=microtest` with `--nosave`, which is how the runner invokes it).
pub fn microtest_run(rom: &str, frames: isize) -> Result<Box<Gb>, String> {
    let mut result = new_gb("", rom, true, false, false, false).map_err(|_| format!("cannot open: {rom}"))?;
    result.test_output = Some(Box::new(TestOutput::default()));
    result.post_init();
    // `--nosave` in the single-ROM path: blank the RAM mbc_load just filled and
    // detach the battery, so a .sav never lands beside a shared-cache fixture.
    for i in 0..result.cartridge.ram.len() {
        result.cartridge.ram[i] = 0;
    }
    result.cartridge.sav_path = String::new();
    for _ in 0..frames {
        if tout!(result).finished {
            break;
        }
        result.step_frame();
    }
    Ok(result)
}

/// Scores a list of GBMicrotest ROMs in one process. Each line is
/// `<frames>\t<rom path>`; one
/// `MT <index> <PASS|FAIL> actual=0x.. expected=0x.. verdict=0x..` line
/// comes back per input, in order. Only $FF82 is scored; $FF80/$FF81 are
/// reported for triage, since some ROMs leave actual == expected on a
/// failure. `--out` for the same reason gambatte_batch has one.
pub fn microtest_batch(list_path: &str, out_path: &str) -> i32 {
    let to_file = out_path.len() > 0;
    let mut out = VerdictOut { file: None };
    if to_file {
        match std::fs::File::create(out_path) {
            Ok(f) => out.file = Some(std::io::BufWriter::new(f)),
            Err(_) => {
                println!("MICROTEST: cannot open --out file {out_path}");
                return 1;
            }
        }
    }

    let mut entries: Vec<(isize, String)> = Vec::new();
    for line in read_lines(list_path) {
        if line.len() == 0 {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 2 {
            println!("MICROTEST: malformed list line: {line}");
            return 1;
        }
        let frames: isize = match nim_parse_int(f[0]) {
            Ok(v) => v,
            Err(_) => {
                println!("MICROTEST: bad frame count: {line}");
                return 1;
            }
        };
        entries.push((frames, f[1].to_string()));
    }

    for (idx, (frames, rom)) in entries.iter().enumerate() {
        let mut ok = false;
        let detail;
        match microtest_run(rom, *frames) {
            Ok(emu) => {
                let actual = emu.memory.hram[0]; // $FF80
                let expected = emu.memory.hram[1]; // $FF81
                let verdict = emu.memory.hram[2]; // $FF82
                ok = verdict == 0x01u8;
                detail = format!(
                    "actual=0x{} expected=0x{} verdict=0x{}",
                    nim_to_hex(actual as u64, 2),
                    nim_to_hex(expected as u64, 2),
                    nim_to_hex(verdict as u64, 2)
                );
            }
            Err(e) => detail = format!("exception: {e}"),
        }
        let line = format!("MT {idx} {} {detail}", if ok { "PASS" } else { "FAIL" });
        out.write_line(&line);
    }
    0
}

// --- ZoomTen mbc30test (github.com/ZoomTen/mbc30test, WTFPL) ---
//
// The ROM's own verdict is the screen it draws (README: "No X's are to be
// seen"). src/main.s.z80: the ROM screen marks bank $XY at map row 2+X,
// column 3+Y with tile $00 (".", bank $4000 byte == bank number) or tile $01
// ("X"), then overwrites the "ROM TEST" header with "MBC30 ROM OK!" (all 256
// banks right), "MBC3 ROM OK!" (exactly 128) or "UNKNOWN ROM FAIL", and holds
// that screen for 240 frames. The SRAM screen does the same for RAM banks 0-7
// on row 2 ("MBC30 SRAM OK!" / "MBC3 SRAM OK!" / "UNKNOWN SRAM FAIL"), then the
// ROM loops back to the ROM test. The font is ASCII at tile $20 + the two
// state tiles at $00/$01, BG map $9800, SCX = SCY = 0.
//
// Scored from the displayed frame, not from VRAM bytes: each 8x8 cell's lit
// pixels are matched against the ROM's own tiles as it loaded them into VRAM
// (1bpp doubled into both planes, so a pixel is ink iff its colour index is
// non-zero; palette entry 0 is the paper on both DMG BGP %11100100 and the CGB
// palette the ROM writes). The verdict is taken once the header names an
// outcome and the frame has held still for 10 frames (the ROM's own completion
// point: it only writes the header after the last mark).

pub const Mbc30Verdicts: [&str; 6] =
    ["MBC30 ROM OK!", "MBC3 ROM OK!", "UNKNOWN ROM FAIL", "MBC30 SRAM OK!", "MBC3 SRAM OK!", "UNKNOWN SRAM FAIL"];

/// The 20x18 visible cells as characters in the ROM's font: ' ' blank,
/// '.' tile $00, 'X' tile $01, ASCII for $21-$7F, '?' anything else.
pub fn mbc30_screen_text(emu: &mut Gb) -> Vec<Vec<u8>> {
    let mut result: Vec<Vec<u8>> = Vec::new();
    let fb = &emu.ppu.framebuffer;
    // Paper = the frame's most common colour (most of either screen is blank).
    // PORT: CountTable.largest takes the first maximum in hash-slot order; a
    // tie for the most common colour picks the lowest colour value here.
    let mut counts: std::collections::BTreeMap<u16, isize> = std::collections::BTreeMap::new();
    for &px in fb {
        *counts.entry(px).or_insert(0) += 1;
    }
    let mut paper = 0u16;
    let mut best = -1isize;
    for (&k, &v) in &counts {
        if v > best {
            best = v;
            paper = k;
        }
    }
    let mut glyphs: Vec<(u8, [u8; 8])> = Vec::new();
    let tile_mask = |t: usize| -> [u8; 8] {
        let mut result = [0u8; 8];
        for y in 0..8 {
            let lo = emu.ppu.vram[0][t * 16 + y * 2];
            let hi = emu.ppu.vram[0][t * 16 + y * 2 + 1];
            result[y] = lo | hi;
        }
        result
    };
    glyphs.push((b'.', tile_mask(0)));
    glyphs.push((b'X', tile_mask(1)));
    for t in 0x21..=0x7Fusize {
        glyphs.push((t as u8, tile_mask(t)));
    }
    for cy in 0..GB_HEIGHT / 8 {
        let mut line: Vec<u8> = Vec::new();
        for cx in 0..GB_WIDTH / 8 {
            let mut cell = [0u8; 8];
            for y in 0..8isize {
                let mut bits = 0u8;
                for x in 0..8isize {
                    if fb[((cy * 8 + y) * GB_WIDTH + cx * 8 + x) as usize] != paper {
                        bits = bits | (0x80u8 >> x);
                    }
                }
                cell[y as usize] = bits;
            }
            let mut ch = b'?';
            if cell == [0u8; 8] {
                ch = b' ';
            } else {
                for &(c, g) in &glyphs {
                    if g == cell {
                        ch = c;
                        break;
                    }
                }
            }
            line.push(ch);
        }
        result.push(line);
    }
    result
}

/// "01-7F 81" style list of bank numbers.
pub fn mbc30_ranges(banks: &[isize]) -> String {
    let mut result = String::new();
    let mut i = 0;
    while i < banks.len() {
        let mut j = i;
        while j + 1 < banks.len() && banks[j + 1] == banks[j] + 1 {
            j += 1;
        }
        if result.len() > 0 {
            result.push(' ');
        }
        result.push_str(&nim_to_hex(banks[i] as u64, 2));
        if j > i {
            result.push_str(&format!("-{}", nim_to_hex(banks[j] as u64, 2)));
        }
        i = j + 1;
    }
    result
}

/// `screen` = "rom" (256 ROM banks) or "sram" (8 SRAM banks). Prints one
/// `MBC30TEST: ...` line; exit 0 = the ROM drew its full-MBC30 verdict with
/// every bank marked "." and no "X".
pub fn mbc30test_run(rom_path: &str, screen: &str, force_dmg: bool, timeout_frames: isize) -> i32 {
    let want_sram = screen == "sram";
    let mut emu = ok_or_die(new_gb("", rom_path, true, false, false, force_dmg));
    emu.test_output = Some(Box::new(TestOutput::default()));
    emu.post_init();
    // A fresh chip, and no .sav written beside the cached ROM.
    for i in 0..emu.cartridge.ram.len() {
        emu.cartridge.ram[i] = 0;
    }
    emu.cartridge.sav_path = String::new();
    let mut prev: Vec<Vec<u8>> = Vec::new();
    let mut still = 0;
    for frame in 0..timeout_frames {
        emu.step_frame();
        let text = mbc30_screen_text(&mut emu);
        if text == prev {
            still += 1;
        } else {
            still = 0;
        }
        prev = text.clone();
        let header = String::from_utf8_lossy(nim_strip(&text[0])).into_owned();
        let idx: isize = Mbc30Verdicts.iter().position(|v| *v == header).map(|p| p as isize).unwrap_or(-1);
        if idx < 0 || (idx >= 3) != want_sram || still < 10 {
            continue;
        }
        let (mut dots, mut xs) = (0isize, 0isize);
        let mut failed: Vec<isize> = Vec::new();
        let mut unmarked: Vec<isize> = Vec::new();
        let banks: isize = if want_sram { 8 } else { 256 };
        for b in 0..banks {
            match text[(2 + b / 16) as usize][(3 + b % 16) as usize] {
                b'.' => dots += 1,
                b'X' => {
                    xs += 1;
                    failed.push(b);
                }
                _ => unmarked.push(b),
            }
        }
        let mut detail = format!("{header} (frame {frame}): {dots}/{banks} banks '.'");
        if failed.len() > 0 {
            detail.push_str(&format!(", 'X' at {}", mbc30_ranges(&failed)));
        }
        if unmarked.len() > 0 {
            detail.push_str(&format!(", unmarked {}", mbc30_ranges(&unmarked)));
        }
        let ok = (idx == 0 || idx == 3) && dots == banks;
        println!("MBC30TEST: {}{detail}", if ok { "PASS " } else { "FAIL " });
        if !ok {
            for line in &text {
                let mut l = b"  |".to_vec();
                l.extend_from_slice(line);
                l.push(b'|');
                stderr_line(&l);
            }
        }
        return if ok { 0 } else { 1 };
    }
    println!("MBC30TEST: FAIL no {screen} verdict on screen within {timeout_frames} frames (TIMEOUT)");
    for line in &prev {
        let mut l = b"  |".to_vec();
        l.extend_from_slice(line);
        l.push(b'|');
        stderr_line(&l);
    }
    1
}

// ==================== DocBoy (batched) ====================
//
// Docheinstein/docboy's own runner (tests/testutils/testutils/runners.h),
// reproduced. A "tick" there is one 4 MHz clock, the PPU dot clock, in both
// speed modes (Core::cycle runs t0..t3 and adds 4). The run loop is
// `for (tick = 0; tick <= max_ticks; tick += 4)`, max_ticks 100,000,000; after
// each M-cycle `should_check_expectation` decides:
//   - check_at_instruction set (an opcode, `ld b,b` = $40 / `ld c,c` = $49):
//     check once, forced, at the first M-cycle the CPU's current opcode is it;
//     no other check runs.
//   - otherwise every 100,000 ticks (tick > 0, tick % 100000 == 0): memory
//     rows check then; framebuffer rows set a pending flag and check at the
//     next M-cycle the PPU reports mode 1 (VBlank).
// Memory rows pass when every address reads its `value` and stop as failed
// the first time one reads its `fail_value` (all of DocBoy's own: $FFF0, 1
// pass / 2 fail). Framebuffer rows pass on an exact RGB565 match with the
// reference PNG (RGB888 truncated: r>>3, g>>2, b>>3). The manifest's
// `check_at_tick` is parsed but RunnerAdapter never applies it, so it is
// ignored here too. No boot ROM (DocBoy's CI builds without ENABLE_BOOTROM).
//
// Colours, from DocBoy's lcd/colormap.h: DMG shades 0..3 are RGB565 $84A0,
// $4B40, $2AA0, $1200; CGB is BGR555 -> R5<<11 | (G5*2 + G5>>4)<<5 | B5, no
// colour correction.

pub const DocboyCheckInterval: i64 = 100_000i64;
pub const DocboyMaxTicks: i64 = 100_000_000i64;

/// CI only: DINGBAT_DOCBOY_FB_MAX_TICKS caps framebuffer rows below DocBoy's
/// 100,000,000 (a red framebuffer row otherwise runs all ~1,400 frames, and
/// those are ~90% of the suite's CPU). Unset = DocBoy's own limit.
pub fn docboy_fb_max_ticks() -> i64 {
    let mut result = DocboyMaxTicks;
    let v = get_env("DINGBAT_DOCBOY_FB_MAX_TICKS");
    if v.len() > 0 {
        if let Ok(n) = nim_parse_biggest_int(&v) {
            result = DocboyMaxTicks.min(n);
        }
    }
    result
}
pub const DocboyDmgRgb565: [u32; 4] = [0x84A0u32, 0x4B40u32, 0x2AA0u32, 0x1200u32];
/// DocBoy's DMG panel with nothing driven (LCD off, the first frame after
/// LCDC.7 rises, STOP): Pan Docs' "whiter than color #0". dingbat draws that
/// panel in shade 0's grey and marks it GbPpu.panel_blank.
pub const DocboyDmgBlank: u32 = 0xAD00u32;

pub fn docboy_rgb565(gb: &Gb, c: u16) -> u32 {
    if !gb.cgb_enabled && gb.ppu.panel_blank {
        return DocboyDmgBlank;
    }
    if gb.cgb_enabled {
        let r = (c & 0x1F) as u32;
        let g = ((c >> 5) & 0x1F) as u32;
        let b = ((c >> 10) & 0x1F) as u32;
        (r << 11) | ((g * 2 + (g >> 4)) << 5) | b
    } else {
        for i in 0..4 {
            if DMG_COLORS[i] == c {
                return DocboyDmgRgb565[i];
            }
        }
        0x10000u32 | c as u32 // not a DMG shade: matches no reference pixel
    }
}

/// The reference PNG as DocBoy's load_framebuffer_png sees it: RGB888
/// truncated to RGB565. Empty if it is not a 160x144 image.
pub fn docboy_load_ref(path: &str, cache: &mut HashMap<String, Vec<u32>>) -> Result<Vec<u32>, String> {
    if let Some(v) = cache.get(path) {
        return Ok(v.clone());
    }
    let mut result: Vec<u32> = Vec::new();
    let img = read_png(path)?;
    if img.width == GB_WIDTH && img.height == GB_HEIGHT {
        result = vec![0u32; (GB_WIDTH * GB_HEIGHT) as usize];
        for i in 0..result.len() {
            let (r, g, b): (u32, u32, u32);
            if img.channels == 3 {
                r = img.pixels[i * 3] as u32;
                g = img.pixels[i * 3 + 1] as u32;
                b = img.pixels[i * 3 + 2] as u32;
            } else {
                r = img.pixels[i] as u32;
                g = r;
                b = r;
            }
            result[i] = ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3);
        }
    }
    cache.insert(path.to_string(), result.clone());
    Ok(result)
}

pub fn docboy_fb_diff(gb: &Gb, want: &[u32]) -> Result<(isize, String), String> {
    let mut diff: isize = 0;
    let mut first = String::new();
    // DINGBAT_DOCBOY_DUMP=<file>: every check writes the frame as shade digits
    // (0-3, `-` the blank panel, `?` for a non-DMG colour), one line per row,
    // then the reference's, so a red row shows WHERE it disagrees.
    let dump = get_env("DINGBAT_DOCBOY_DUMP");
    if dump.len() > 0 {
        // CGB colours: a letter per distinct reference colour, in order of
        // appearance (`?` = a colour the reference never uses).
        let mut cgb_tbl: Vec<u32> = Vec::new();
        for &c in want {
            if !cgb_tbl.contains(&c) && cgb_tbl.len() < 26 {
                cgb_tbl.push(c);
            }
        }
        let shade = |c: u32| -> u8 {
            for k in 0..4 {
                if DocboyDmgRgb565[k] == c {
                    return b'0' + k as u8;
                }
            }
            if c == DocboyDmgBlank {
                return b'-';
            }
            match cgb_tbl.iter().position(|&x| x == c) {
                Some(i) => b'A' + i as u8,
                None => b'?',
            }
        };
        let mut s: Vec<u8> = Vec::new();
        for y in 0..GB_HEIGHT {
            for x in 0..GB_WIDTH {
                s.push(shade(docboy_rgb565(gb, gb.ppu.framebuffer[(y * GB_WIDTH + x) as usize])));
            }
            s.push(b'\n');
        }
        s.extend_from_slice(b"--\n");
        for y in 0..GB_HEIGHT {
            for x in 0..GB_WIDTH {
                s.push(shade(want[(y * GB_WIDTH + x) as usize]));
            }
            s.push(b'\n');
        }
        std::fs::write(&dump, &s).map_err(|_| format!("cannot open: {dump}"))?;
    }
    for i in 0..(GB_WIDTH * GB_HEIGHT) as usize {
        let got = docboy_rgb565(gb, gb.ppu.framebuffer[i]);
        if got != want[i] {
            if diff == 0 {
                first = format!(
                    "first at row {} col {}: got ${} want ${}",
                    i as isize / GB_WIDTH,
                    i as isize % GB_WIDTH,
                    nim_to_hex((got & 0xFFFFu32) as u64, 4),
                    nim_to_hex(want[i] as u64, 4)
                );
            }
            diff += 1;
        }
    }
    Ok((diff, first))
}

/// DMG rows run on a DMG ABC, every CGB manifest on a CPU CGB E (the
/// maintainer: "I'm supporting only CGB-E", docboy#42); the cart header
/// picks the CGB's operating mode, as DocBoy's CGB build does.
pub fn docboy_new_gb(rom: &str, cgb: bool) -> Result<Box<Gb>, String> {
    let mut result = new_gb("", rom, true, false, cgb, !cgb).map_err(|_| format!("cannot open: {rom}"))?;
    fresh_cart(&mut result, rom)?;
    result.gb_set_revision(if cgb { GbRevision::CgbE } else { GbRevision::DmgAbc });
    result.test_output = Some(Box::new(TestOutput::default()));
    result.post_init();
    Ok(result)
}

/// step_frame's frame-boundary bookkeeping for a loop that steps the CPU
/// itself (the checks are per instruction): finish mode 3, then rebase.
#[inline]
pub fn docboy_end_frame(gb: &mut Gb) {
    if gb.ppu.frame && !((gb.ppu.lcd_status & 3u8) == 3u8 && gb.ppu.lcd_enabled() && !gb.cpu.stopped) {
        gb.ppu.frame = false;
        let _ = gb.gb_rebase();
    }
}

pub fn docboy_opcode_at_pc(gb: &mut Gb) -> isize {
    let pc = gb.cpu.pc as isize;
    if pc < 0x8000 || (0xC000..=0xFDFF).contains(&pc) || (0xFF80..=0xFFFE).contains(&pc) {
        gb.read_byte(pc as u16) as isize
    } else {
        -1
    }
}

pub fn docboy_run_one(
    dev: &str,
    kind: &str,
    instr: isize,
    expected: &str,
    rom: &str,
    inputs: &[TimedInput],
    refs: &mut HashMap<String, Vec<u32>>,
) -> Result<(bool, String), String> {
    let mut gb = docboy_new_gb(rom, dev == "cgb")?;
    // Armed on every row, empty or not: the module holds one machine's events,
    // and a previous row's unapplied ones must not reach this GB. Dot 0 here is
    // tick 0 of the loop below (both start at the hand-off).
    arm_timed_inputs(&mut gb, inputs);
    let mut mem: Vec<(isize, isize, isize)> = Vec::new(); // address, pass value, fail value (-1 none)
    let mut want: Vec<u32> = Vec::new();
    if kind == "mem" {
        for e in expected.split(',') {
            let f: Vec<&str> = e.split(':').collect();
            // PORT: Nim's IndexDefect on a short entry is not caught; here it
            // is reported as the row's exception.
            if f.len() < 3 {
                return Err(format!("index {} not in 0 .. {}", f.len(), f.len() as isize - 1));
            }
            mem.push((nim_parse_int(f[0])?, nim_parse_int(f[1])?, nim_parse_int(f[2])?));
        }
    } else {
        want = docboy_load_ref(expected, refs)?;
        if want.len() == 0 {
            return Ok((false, format!("bad reference image {expected}")));
        }
    }
    let read_mem = |gb: &mut Gb, a: isize| -> isize {
        if (0xFF80..=0xFFFE).contains(&a) {
            gb.memory.hram[(a - 0xFF80) as usize] as isize
        } else {
            gb.read_byte(a as u16) as isize
        }
    };
    let mem_state = |gb: &mut Gb, mem: &[(isize, isize, isize)]| -> String {
        let mut result = String::new();
        for &(a, _, _) in mem {
            result.push_str(&format!("${}=${} ", nim_to_hex(a as u64, 4), nim_to_hex(read_mem(gb, a) as u64, 2)));
        }
        result
    };
    let max_ticks = if kind == "mem" { DocboyMaxTicks } else { docboy_fb_max_ticks() };
    let mut ticks = 0i64;
    let mut next_check = DocboyCheckInterval;
    let mut pending = false;
    let mut checked = false;
    let mut last_diff = String::new();
    while ticks <= max_ticks {
        if instr >= 0 && !gb.cpu.halted && docboy_opcode_at_pc(&mut gb) == instr {
            let (d, first) = docboy_fb_diff(&gb, &want)?;
            if d == 0 {
                return Ok((true, format!("png match at opcode ${} (tick {ticks})", nim_to_hex(instr as u64, 2))));
            }
            return Ok((
                false,
                format!(
                    "{d}/{} pixels differ at opcode ${} (tick {ticks}), {first}",
                    GB_WIDTH * GB_HEIGHT,
                    nim_to_hex(instr as u64, 2)
                ),
            ));
        }
        let before = gb.scheduler.cycles;
        gb.tick();
        let dt = ((gb.scheduler.cycles - before) >> gb.memory.current_speed) as i64;
        // STOP mode freezes the scheduler (mem_tick_stopped), but DocBoy's clock
        // keeps counting: one M-cycle per stopped step, as the panel pacing does.
        ticks += if dt > 0 { dt } else { (4 >> gb.memory.current_speed) as i64 };
        // A frame the panel shows while STOP holds the PPU (stop_panel at the
        // STOP, then mem_tick_stopped's pacing): DocBoy's PPU runs on and reaches
        // VBlank, dingbat's is frozen in whatever mode STOP caught it, so this
        // presentation stands in for that VBlank (the CGB `ppu/visual/stop_*`).
        let stopped_frame = gb.cpu.stopped && gb.ppu.frame;
        docboy_end_frame(&mut gb);
        if instr >= 0 {
            continue;
        }
        let mut crossed = false;
        while ticks >= next_check {
            crossed = true;
            next_check += DocboyCheckInterval;
        }
        if crossed {
            if kind == "mem" {
                checked = true;
                let mut success = true;
                let mut fatal = false;
                for &(a, v, fv) in &mem {
                    let got = read_mem(&mut gb, a);
                    if got != v {
                        success = false;
                    }
                    if fv >= 0 && got == fv {
                        fatal = true;
                    }
                }
                if success {
                    let st = mem_state(&mut gb, &mem);
                    return Ok((true, format!("{} (tick {ticks})", nim_strip_str(&st))));
                }
                if fatal || success {
                    // DINGBAT_DOCBOY_MEMDUMP=<hex addr>:<len> prints those bytes at the
                    // verdict (what a red memory row compared).
                    let md = get_env("DINGBAT_DOCBOY_MEMDUMP");
                    if md.len() > 0 {
                        let p: Vec<&str> = md.split(':').collect();
                        let a0 = nim_parse_hex_int(p[0])?;
                        let mut s = format!("MEM {}:", p[0]);
                        let n = nim_parse_int(p.get(1).copied().unwrap_or(""))?;
                        for k in 0..n {
                            if k % 16 == 0 {
                                s.push_str("\n ");
                            }
                            s.push_str(&format!(" {}", nim_to_hex(read_mem(&mut gb, a0 + k) as u64, 2)));
                        }
                        println!("{s}");
                    }
                }
                if fatal {
                    let st = mem_state(&mut gb, &mem);
                    return Ok((false, format!("{} = fail value (tick {ticks})", nim_strip_str(&st))));
                }
            } else {
                pending = true;
            }
        }
        if pending && (stopped_frame || (gb.ppu.lcd_enabled() && (gb.ppu.lcd_status & 3u8) == 1u8)) {
            pending = false;
            checked = true;
            let (d, first) = docboy_fb_diff(&gb, &want)?;
            if d == 0 {
                return Ok((true, format!("png match (tick {ticks})")));
            }
            last_diff = format!("{d}/{} pixels differ, {first}", GB_WIDTH * GB_HEIGHT);
        }
    }
    if !checked {
        return Ok((false, format!("expectation never checked in {max_ticks} ticks")));
    }
    if kind == "mem" {
        let st = mem_state(&mut gb, &mem);
        Ok((false, format!("timeout: {}", nim_strip_str(&st))))
    } else {
        Ok((false, format!("timeout, last check: {last_diff}")))
    }
}

/// Scores a list of DocBoy rows in one process. Each line is
/// `<dmg|cgb>\t<mem|fb|fb2>\t<opcode or -1>\t<expected>\t<rom>\t<rom2 or ->`
/// `[\t<--input spec or ->]`; expected is `addr:value:fail_value[,...]`
/// (decimal, fail -1 = none) for mem, the reference PNG for fb, `png1|png2`
/// for fb2. The input spec is the manifest's `inputs`, applied through
/// gb_timed_input exactly as `--input` does. One
/// `DOC <index> <PASS|FAIL> <detail>` line per input; `--out` for the same
/// reason gambatte_batch has one.
pub fn docboy_batch(list_path: &str, out_path: &str) -> i32 {
    let to_file = out_path.len() > 0;
    let mut out = VerdictOut { file: None };
    if to_file {
        match std::fs::File::create(out_path) {
            Ok(f) => out.file = Some(std::io::BufWriter::new(f)),
            Err(_) => {
                println!("DOCBOY: cannot open --out file {out_path}");
                return 1;
            }
        }
    }
    let mut refs: HashMap<String, Vec<u32>> = HashMap::new();
    let mut idx = 0;
    for line in read_lines(list_path) {
        if line.len() == 0 {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let mut ok = false;
        let mut detail = String::new();
        if !(6..=7).contains(&f.len()) {
            detail = "malformed list line".to_string();
        } else {
            let r = (|| -> Result<(bool, String), String> {
                let inputs: Vec<TimedInput> =
                    if f.len() == 7 && f[6] != "-" { parse_timed_inputs(f[6])? } else { Vec::new() };
                let (ok, mut detail) = if f[1] == "fb2" {
                    link_modes::docboy_run_pair(f[3], f[4], f[5], &mut refs)?
                } else {
                    let instr = nim_parse_int(f[2])?;
                    docboy_run_one(f[0], f[1], instr, f[3], f[4], &inputs, &mut refs)?
                };
                if inputs.len() > 0 && timed_inputs_left() > 0 {
                    detail.push_str(&format!(" [{} of {} inputs never applied]", timed_inputs_left(), inputs.len()));
                }
                Ok((ok, detail))
            })();
            match r {
                Ok((o, d)) => {
                    ok = o;
                    detail = d;
                }
                Err(e) => detail = format!("exception: {e}"),
            }
        }
        let v = format!("DOC {idx} {} {detail}", if ok { "PASS" } else { "FAIL" });
        out.write_line(&v);
        idx += 1;
    }
    0
}
