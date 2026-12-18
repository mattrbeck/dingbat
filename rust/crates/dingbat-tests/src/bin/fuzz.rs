//! Fuzz targets for the bytes dingbat takes from outside: a save state (a
//! file, or a link peer's), a packed stream, a zip, a ROM, a battery save.
//! One binary; the target is the first argument:
//!
//!   fuzz <gbstate|gbastate|ndsstate|inflate|zip|gbrom|gbarom|gbsave|gbasave|ndsrom|link> <file-or-dir>...
//!
//! Every file given is replayed through `test_one_input` (directories are
//! walked, sorted), as the CI step replays tests/fuzz/regress with
//! libFuzzer's own runner. An input that is refused is an `Err` the target
//! drops; a panic is a finding: it aborts the run (exit 134).
//!
//! A state target's input is a machine index and a whole state image. The
//! image's length and hash are set right before it is loaded (a fuzzer cannot
//! guess a hash, and a peer can compute one); every other byte, header
//! included, is the fuzzer's. A state that loads is then run for two frames
//! and saved again: the fields a loader lets through are used.
//!
//! A ROM target's input is the whole ROM file; a save target's is a machine
//! index and the whole battery file. Either boots as a front end boots a game
//! (no BIOS, the boot skipped) and runs a few frames, so code from the image,
//! and the clock and chip the save restores, are used.
//!
//! The link target's input is what a friend sends the desktop's online link,
//! with the player's answers and the clock between (see `link_one`).
//!
//! DINGBAT_FUZZ_SEEDS=<dir> writes the genuine images as a seed corpus and
//! exits; DINGBAT_FUZZ_STATS=1 says on stderr how many states loaded.
//!
//! fuzz_libfuzzer.rs takes this file as a module and puts the same targets
//! under libFuzzer (rust/tools/fuzz.sh). Run either from the repo root
//! (tests/roms).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::host::set_unix_now_override;
use dingbat_core::common::inflate_bound::{deflate_inflate_capped, zlib_inflate_capped};
use dingbat_core::common::rom_exts::ROM_EXTS;
use dingbat_core::common::serialize::{STATE_HEADER_SIZE, fnv1a, last_state_error, unpack_state};
use dingbat_core::common::zippy;
use dingbat_core::nds::nds::new_nds;
use dingbat_core::nds::savestate as nds_savestate;
use dingbat_core::nds::types::{Nds, NdsBoot};
use dingbat_core::{gb, gba};
use dingbat_desktop::game_load::{ZIP_ENTRY_MAX, zip_first_rom};
use dingbat_desktop::online_link::{self as online, OnlineHost, OnlineLink};
use std::path::{Path, PathBuf};

#[path = "../../../dingbat-desktop/src/bin/support/zip_writer.rs"]
mod zip_writer;

pub const TARGETS: [&str; 11] =
    ["gbstate", "gbastate", "ndsstate", "inflate", "zip", "gbrom", "gbarom", "gbsave", "gbasave", "ndsrom", "link"];

struct GbMachine {
    gb: Box<gb::Gb>,
    home: Vec<u8>, // its own state: where every input starts from
}

struct GbaMachine {
    gba: Box<gba::Gba>,
    home: Vec<u8>,
}

struct NdsMachine {
    nds: Box<Nds>,
    home: Vec<u8>,
}

// The fuzzer's state; the targets' machines sit side by side (only the
// chosen target's are filled).
pub struct Fuzz {
    fuzz_target: String,
    seeds: Vec<Vec<u8>>,
    calls: isize,
    tried: isize,
    loaded: isize, // DINGBAT_FUZZ_STATS=1: how many states loaded, on stderr
    gb_machines: Vec<GbMachine>,
    gba_machines: Vec<GbaMachine>,
    nds_machines: Vec<NdsMachine>,
    save_roms: Vec<Vec<u8>>, // the save targets' cartridges
    link_games: Vec<(String, Vec<u8>)>, // the link target's: a ROM file and a state of it
    ready: bool,
    stats: bool,
}

impl Fuzz {
    pub fn new(fuzz_target: &str) -> Fuzz {
        Fuzz {
            fuzz_target: fuzz_target.to_string(),
            seeds: Vec::new(),
            calls: 0,
            tried: 0,
            loaded: 0,
            gb_machines: Vec::new(),
            gba_machines: Vec::new(),
            nds_machines: Vec::new(),
            save_roms: Vec::new(),
            link_games: Vec::new(),
            ready: false,
            stats: false,
        }
    }
}

fn reseal(image: &mut [u8]) {
    let n = image.len() as isize - STATE_HEADER_SIZE;
    for i in 0..4 {
        image[24 + i] = ((n as u32) >> (8 * i)) as u8;
    }
    let h = fnv1a(&image[STATE_HEADER_SIZE as usize..image.len()]);
    for i in 0..4 {
        image[28 + i] = (h >> (8 * i)) as u8;
    }
}

/// The older builds' states of `rom` kept under tests/states, unpacked.
fn fixtures(rom: &str) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    // tests/states/<rom>.*.state, sorted.
    let prefix = format!("{}.", rom);
    let mut paths: Vec<PathBuf> = match std::fs::read_dir("tests/states") {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_file() || t.is_symlink()).unwrap_or(false))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.len() >= prefix.len() + ".state".len() && n.starts_with(&prefix) && n.ends_with(".state"))
            .map(|n| Path::new("tests/states").join(n))
            .collect(),
        Err(_) => Vec::new(),
    };
    paths.sort();
    for path in paths {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(s) = unpack_state(&bytes) {
                result.push(s);
            }
        }
    }
    result
}

fn extract_filename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

// ---------------- gbstate ----------------

fn gb_add_machine(f: &mut Fuzz, path: &str, frames: isize) {
    let mut g = match gb::new_gb("", path, true, false, false, false) {
        Ok(g) => g,
        Err(_) => return,
    };
    g.post_init();
    for _ in 0..frames {
        g.step_frame();
    }
    let home = g.state_bytes(false);
    // Left out, the cartridge would go unfuzzed with every job still green.
    assert!(g.load_state_bytes(&home), "{}: its own state does not load ({})", path, last_state_error());
    f.gb_machines.push(GbMachine { gb: g, home });
    let high = (f.gb_machines.len() - 1) as u8;
    let mut s = vec![high];
    s.extend_from_slice(&f.gb_machines.last().unwrap().home);
    f.seeds.push(s);
    for fx in fixtures(extract_filename(path)) {
        let mut s = vec![high];
        s.extend_from_slice(&fx);
        f.seeds.push(s);
    }
}

fn gb_setup(f: &mut Fuzz) {
    gb_add_machine(f, "tests/roms/gblinktest.gb", 30);
    gb_add_machine(f, "tests/roms/gbhdmatest.gbc", 30);
    // A blank cartridge of each kind with state of its own: the mappers. The
    // regression inputs name these by position: add new ones at the end.
    fn blank(f: &mut Fuzz, kind: u8, entry: &[u8]) {
        let mut rom = vec![0u8; 0x10000];
        for (i, &c) in entry.iter().enumerate() {
            rom[0x100 + i] = c;
        }
        rom[0x147] = kind;
        rom[0x148] = 1;
        rom[0x149] = 3;
        let path = std::env::temp_dir().join(format!("dingbat_fuzz_{:02X}.gb", kind));
        std::fs::write(&path, &rom).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
        gb_add_machine(f, &path.to_string_lossy(), 2);
    }
    for kind in [0x00u8, 0x03, 0x06, 0x0D, 0x13, 0x1B, 0x1E, 0x20, 0x22, 0xFC, 0xFD, 0xFE, 0xFF] {
        blank(f, kind, b"");
    }
    // MBC3 with its clock. The others run their NOPs through the header, and
    // 0x10 there is STOP, taken in mode 3: a state that does not load
    // (docs/known-bugs.md). This one jumps over the header as a game does.
    blank(f, 0x10, b"\x00\xC3\x50\x01");
}

fn gb_one(f: &mut Fuzz, data: &[u8]) {
    if (data.len() as isize) < 1 + STATE_HEADER_SIZE {
        return;
    }
    let idx = data[0] as usize % f.gb_machines.len();
    let m = &mut f.gb_machines[idx];
    assert!(
        m.gb.load_state_bytes(&m.home),
        "machine {} refuses its own state after {} states: {}",
        idx,
        f.tried,
        last_state_error()
    );
    let mut image = data[1..].to_vec();
    reseal(&mut image);
    f.tried += 1;
    if m.gb.load_state_bytes(&image) {
        f.loaded += 1;
        m.gb.step_frame();
        m.gb.step_frame();
        let _ = m.gb.state_bytes(false);
    }
}

// ---------------- gbastate ----------------

fn gba_setup(f: &mut Fuzz) {
    for rom in ["linktest.gba", "inputrec.gba", "gbaedge.gba"] {
        let path = Path::new("tests/roms").join(rom);
        let mut g = match gba::new_gba("", &path.to_string_lossy(), false, true, false) {
            Ok(g) => g,
            Err(_) => continue,
        };
        if g.post_init().is_err() {
            continue;
        }
        for _ in 0..30 {
            g.step_frame();
        }
        let home = g.state_bytes(false);
        assert!(g.load_state_bytes(&home), "{}: its own state does not load ({})", rom, last_state_error());
        f.gba_machines.push(GbaMachine { gba: g, home });
        let high = (f.gba_machines.len() - 1) as u8;
        let mut s = vec![high];
        s.extend_from_slice(&f.gba_machines.last().unwrap().home);
        f.seeds.push(s);
        for fx in fixtures(rom) {
            let mut s = vec![high];
            s.extend_from_slice(&fx);
            f.seeds.push(s);
        }
    }
}

fn gba_one(f: &mut Fuzz, data: &[u8]) {
    if (data.len() as isize) < 1 + STATE_HEADER_SIZE {
        return;
    }
    let idx = data[0] as usize % f.gba_machines.len();
    let m = &mut f.gba_machines[idx];
    assert!(
        m.gba.load_state_bytes(&m.home),
        "machine {} refuses its own state after {} states: {}",
        idx,
        f.tried,
        last_state_error()
    );
    let mut image = data[1..].to_vec();
    reseal(&mut image);
    f.tried += 1;
    if m.gba.load_state_bytes(&image) {
        f.loaded += 1;
        m.gba.step_frame();
        m.gba.step_frame();
        let _ = m.gba.state_bytes(false);
    }
}

// ---------------- ndsstate ----------------
// On a desk only: the DS ROMs are not in the repo (DINGBAT_NDS_ROMS, as
// nds_savestate_test). With no BIOS dumps the HLE BIOS runs.
// A DS state is ~6 MB, past any input libFuzzer mutates well, so the input
// here is a machine index and then byte edits to that machine's own
// state: five bytes each, a little-endian offset (taken modulo the
// image's length, header included) and the byte to put there.

fn nds_setup(f: &mut Fuzz) {
    let dir = std::env::var("DINGBAT_NDS_ROMS").unwrap_or_else(|_| {
        Path::new(&std::env::var("HOME").unwrap_or_default())
            .join(".cache/dingbat-nds/roms")
            .to_string_lossy()
            .into_owned()
    });
    for rom in ["homebrew-ex/dual_screen.nds", "3d/3d_sort.nds", "armwrestler.nds", "homebrew-ex/2Dplus3D.nds"] {
        let path = Path::new(&dir).join(rom);
        if !path.is_file() {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
        let mut n = new_nds(bytes, Vec::new(), Vec::new(), Vec::new(), false, NdsBoot::Direct);
        for _ in 0..30 {
            n.run_frame();
        }
        let home = n.state_bytes(false);
        if !n.load_state_bytes(&home) {
            eprintln!("{}: its own state does not load ({}); left out", rom, last_state_error());
            continue;
        }
        f.nds_machines.push(NdsMachine { nds: n, home });
        f.seeds.push(vec![(f.nds_machines.len() - 1) as u8]);
    }
    assert!(f.nds_machines.len() > 0, "no DS ROM found under {}", dir);
}

fn nds_one(f: &mut Fuzz, data: &[u8]) {
    if data.len() < 1 {
        return;
    }
    let idx = data[0] as usize % f.nds_machines.len();
    let m = &mut f.nds_machines[idx];
    assert!(m.nds.load_state_bytes(&m.home), "a DS machine refuses its own state: {}", last_state_error());
    let mut image = m.home.clone();
    let mut i = 1usize;
    while i + 5 <= data.len() {
        let off = ((data[i] as isize)
            | ((data[i + 1] as isize) << 8)
            | ((data[i + 2] as isize) << 16)
            | ((data[i + 3] as isize) << 24))
            % image.len() as isize;
        image[off as usize] = data[i + 4];
        i += 5;
    }
    reseal(&mut image);
    f.tried += 1;
    if m.nds.load_state_bytes(&image) {
        f.loaded += 1;
        m.nds.run_frame();
        m.nds.run_frame();
        let _ = m.nds.state_bytes(false);
    }
}

// ---------------- inflate ----------------

fn inflate_setup(f: &mut Fuzz) {
    for plain in [Vec::new(), b"a".to_vec(), "dingbat ".repeat(500).into_bytes(), vec![0u8; 100_000]] {
        for level in [0isize, 1, 9] {
            f.seeds.push(zippy::compress(&plain, level, zippy::dfZlib).expect("zippy"));
            f.seeds.push(zippy::compress(&plain, level, zippy::dfDeflate).expect("zippy"));
        }
    }
}

fn inflate_one(f: &mut Fuzz, data: &[u8]) {
    if data.len() == 0 {
        return;
    }
    for limit in [0isize, 1000, 1 << 20] {
        if let Ok(v) = zlib_inflate_capped(data, limit, 0) {
            assert!(v.len() as isize <= limit);
        }
        if let Ok(v) = deflate_inflate_capped(data, limit, 77) {
            assert!(v.len() as isize <= limit);
        }
    }
    // A packed state's way in: the header's own size as the hint.
    let _ = unpack_state(data);
}

// ---------------- zip ----------------

fn zip_setup(f: &mut Fuzz) {
    let dir = std::env::temp_dir().join("dingbat_fuzz_zip");
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {}", dir.display(), e));
    std::fs::write(dir.join("game.gba"), "rom!".repeat(2000)).unwrap_or_else(|e| panic!("game.gba: {}", e));
    std::fs::write(dir.join("notes.txt"), "not a rom").unwrap_or_else(|e| panic!("notes.txt: {}", e));
    let z = dir.join("seed.zip");
    // createZipArchive(dir & "/", z): zippy adds every file in the directory
    // (seed.zip too, when an earlier run left one), in the order the
    // directory lists them, then writes the archive.
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {}", dir.display(), e)) {
        let e = e.unwrap_or_else(|e| panic!("{}: {}", dir.display(), e));
        if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            let contents = std::fs::read(e.path()).unwrap_or_else(|err| panic!("{}: {}", e.path().display(), err));
            entries.push((e.file_name().to_string_lossy().into_owned(), contents));
        }
    }
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, c)| (n.as_str(), c.as_slice())).collect();
    zip_writer::write_zip_archive(&refs, &z.to_string_lossy()).unwrap_or_else(|e| panic!("{}: {}", z.display(), e));
    f.seeds.push(std::fs::read(&z).unwrap_or_else(|e| panic!("{}: {}", z.display(), e)));
}

fn zip_one(f: &mut Fuzz, data: &[u8]) {
    if let Ok((name, rom)) = zip_first_rom(data, &ROM_EXTS) {
        assert!(rom.len() as isize <= ZIP_ENTRY_MAX && (name.len() > 0 || rom.len() == 0));
    }
}

// ---------------- gbrom, gbarom ----------------
// Loaded through the bytes entries (the web's): the same cartridge and
// save-chip parsing as a file, with no battery file read or written, so one
// input cannot leave a save for the next. With the options that read most of
// the image on: SGB (when the header asks for it) and the MP2K HLE.

// Frames per input: enough for the image's code to run, few enough for a
// few hundred GB and tens of GBA inputs a second under the fuzzer (an
// instrumented frame of running code costs a few ms).
const GB_ROM_FRAMES: usize = 2;
const GBA_ROM_FRAMES: usize = 4;
const GB_SAVE_FRAMES: usize = 2;
const GBA_SAVE_FRAMES: usize = 2;

// A cartridge clock reads the host's: pinned, a replay runs as the run did.
const PINNED_NOW: i64 = 1_767_225_600; // 2026-01-01

fn test_rom(name: &str) -> Vec<u8> {
    let path = Path::new("tests/roms").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

/// tests/roms' ROMs with one of `exts`, sorted.
fn test_roms(exts: &[&str]) -> Vec<Vec<u8>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir("tests/roms")
        .unwrap_or_else(|e| panic!("tests/roms: {}", e))
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| exts.iter().any(|e| x == *e)))
        .collect();
    paths.sort();
    paths.iter().map(|p| std::fs::read(p).unwrap_or_else(|e| panic!("{}: {}", p.display(), e))).collect()
}

fn gb_rom_setup(f: &mut Fuzz) {
    set_unix_now_override(Some(PINNED_NOW));
    f.seeds.extend(test_roms(&["gb", "gbc"]));
    // tests/roms' cartridges are all plain ROMs: one again under each kind's header.
    let base = test_rom("gblinktest.gb");
    for kind in [
        0x01u8, 0x03, 0x05, 0x06, 0x09, 0x0B, 0x0D, 0x0F, 0x10, 0x13, 0x19, 0x1B, 0x1C, 0x1E, 0x20, 0x22, 0xFC, 0xFD,
        0xFE, 0xFF,
    ] {
        let mut rom = base.clone();
        rom[0x147] = kind;
        rom[0x149] = 3;
        f.seeds.push(rom);
    }
}

fn gb_rom_one(f: &mut Fuzz, data: &[u8]) {
    let Ok(mut g) = gb::new_gb_from_bytes(data.to_vec(), None, false, false, false, false) else {
        return;
    };
    g.sgb_requested = true;
    g.post_init();
    for _ in 0..GB_ROM_FRAMES {
        g.step_frame();
    }
}

/// `base` with these save-library names in it: the GBA's save-chip header.
fn gba_with_names(base: &[u8], names: &[&str]) -> Vec<u8> {
    let mut rom = base.to_vec();
    for n in names {
        rom.extend_from_slice(n.as_bytes());
        rom.resize(rom.len().next_multiple_of(4), 0);
    }
    rom
}

// The chip choices: one name, several (the battery file's size picks), none
// (the game's first access picks), a clock. Regression inputs name these by
// position: add new ones at the end.
const GBA_SAVE_LIBRARIES: [&[&str]; 12] = [
    &[],
    &["EEPROM_V124"],
    &["SRAM_V113"],
    &["SRAM_F_V100"],
    &["FLASH_V126"],
    &["FLASH512_V131"],
    &["FLASH1M_V103"],
    &["FLASH1M_V103", "SIIRTC_V001"],
    &["EEPROM_V124", "SIIRTC_V001"],
    &["EEPROM_V124", "SRAM_V113", "FLASH1M_V103"],
    &["EEPROM_V124", "FLASH_V126", "FLASH512_V131"],
    &["SRAM_V113", "FLASH512_V131", "FLASH1M_V103"],
];

fn gba_boot(rom: Vec<u8>, save: Option<Vec<u8>>) -> Option<Box<gba::Gba>> {
    let mut g = gba::new_gba_from_bytes(rom, None, save, false, true, false).ok()?;
    g.post_init().ok()?;
    g.mp2k_hle = true;
    g.set_fifo_interp(true);
    Some(g)
}

fn gba_rom_setup(f: &mut Fuzz) {
    set_unix_now_override(Some(PINNED_NOW));
    f.seeds.extend(test_roms(&["gba"]));
    let base = test_rom("linktest.gba");
    for names in &GBA_SAVE_LIBRARIES[1..] {
        f.seeds.push(gba_with_names(&base, names));
    }
}

fn gba_rom_one(f: &mut Fuzz, data: &[u8]) {
    if let Some(mut g) = gba_boot(data.to_vec(), None) {
        for _ in 0..GBA_ROM_FRAMES {
            g.step_frame();
        }
    }
}

// ---------------- gbsave, gbasave ----------------
// A GB battery file is only read from beside the ROM (Mbc::mbc_load), so
// gbsave boots from a file as the apps do: one ROM and its .sav, rewritten
// per input and removed after it. The pid keeps parallel runs apart.

fn gb_save_paths() -> (PathBuf, PathBuf) {
    let stem = std::env::temp_dir().join(format!("dingbat_fuzz_gbsave_{}", std::process::id()));
    (stem.with_extension("gb"), stem.with_extension("sav"))
}

/// A 64 KiB cartridge of `kind` that reads its RAM and clock: RAM on, the
/// MBC3 clock latched, then 32 bytes from each of RAM banks (or clock
/// registers) 0 to 15, round again. Both halves alike: MMM01 boots from the last.
fn gb_save_rom(kind: u8, ram: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x100..0x104].copy_from_slice(b"\x00\xC3\x50\x01");
    rom[0x147] = kind;
    rom[0x148] = 1;
    rom[0x149] = ram;
    #[rustfmt::skip]
    let code: [u8; 36] = [
        0x3E, 0x0A, 0xEA, 0x00, 0x00, // ld a,$0A; ld ($0000),a
        0xAF, 0xEA, 0x00, 0x60,       // start: xor a; ld ($6000),a
        0x3C, 0xEA, 0x00, 0x60,       // inc a; ld ($6000),a
        0x06, 0x00,                   // ld b,0
        0x78, 0xEA, 0x00, 0x40,       // bank: ld a,b; ld ($4000),a
        0x21, 0x00, 0xA0, 0x0E, 0x20, // ld hl,$A000; ld c,32
        0x2A, 0x0D, 0x20, 0xFC,       // read: ld a,(hl+); dec c; jr nz,read
        0x04, 0x78, 0xFE, 0x10,       // inc b; ld a,b; cp 16
        0x20, 0xED, 0x18, 0xE1,       // jr nz,bank; jr start
    ];
    rom[0x150..0x150 + code.len()].copy_from_slice(&code);
    rom.extend_from_slice(&rom.clone());
    rom
}

fn gb_save_setup(f: &mut Fuzz) {
    set_unix_now_override(Some(PINNED_NOW));
    let (rom_path, sav_path) = gb_save_paths();
    // Every kind with a battery, with its header's RAM size. Regression
    // inputs name these by position: add new ones at the end.
    for (kind, ram) in [
        (0x03u8, 3u8), // MBC1
        (0x06, 0),     // MBC2
        (0x09, 2),     // ROM+RAM
        (0x0D, 3),     // MMM01
        (0x0F, 0),     // MBC3, a clock and no RAM
        (0x10, 3),     // MBC3 with its clock
        (0x13, 3),     // MBC3
        (0x1B, 4),     // MBC5
        (0x1E, 3),     // MBC5 with rumble
        (0x20, 0),     // MBC6
        (0x22, 0),     // MBC7
        (0xFC, 4),     // Pocket Camera
        (0xFD, 0),     // TAMA5
        (0xFE, 3),     // HuC3
        (0xFF, 3),     // HuC1
    ] {
        let rom = gb_save_rom(kind, ram);
        std::fs::write(&rom_path, &rom).unwrap_or_else(|e| panic!("{}: {}", rom_path.display(), e));
        let _ = std::fs::remove_file(&sav_path);
        let mut g = gb::new_gb("", &rom_path.to_string_lossy(), false, false, false, false)
            .unwrap_or_else(|e| panic!("{}: {}", rom_path.display(), e));
        g.post_init();
        g.step_frame();
        // The file the core writes for it (RAM, then any clock or flash), and
        // its shorter shapes.
        g.cartridge.ram_dirty = true;
        g.cartridge.mbc_save();
        let ram_len = g.cartridge.ram.len();
        let file = std::fs::read(&sav_path).unwrap_or_default();
        let mut saves = vec![Vec::new(), vec![0u8; ram_len + 48]];
        if file.len() > ram_len {
            saves.push(file[..ram_len].to_vec());
            if file.len() == ram_len + 48 {
                saves.push(file[..ram_len + 44].to_vec());
            }
        }
        saves.push(file);
        saves.sort();
        saves.dedup();
        let high = f.save_roms.len() as u8;
        for s in saves {
            let mut seed = vec![high];
            seed.extend_from_slice(&s);
            f.seeds.push(seed);
        }
        f.save_roms.push(rom);
    }
    let _ = std::fs::remove_file(&rom_path);
    let _ = std::fs::remove_file(&sav_path);
}

fn gb_save_one(f: &mut Fuzz, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    let rom = &f.save_roms[data[0] as usize % f.save_roms.len()];
    let (rom_path, sav_path) = gb_save_paths();
    std::fs::write(&rom_path, rom).unwrap_or_else(|e| panic!("{}: {}", rom_path.display(), e));
    std::fs::write(&sav_path, &data[1..]).unwrap_or_else(|e| panic!("{}: {}", sav_path.display(), e));
    if let Ok(mut g) = gb::new_gb("", &rom_path.to_string_lossy(), false, false, false, false) {
        g.post_init();
        for _ in 0..GB_SAVE_FRAMES {
            g.step_frame();
        }
    }
    let _ = std::fs::remove_file(&rom_path);
    let _ = std::fs::remove_file(&sav_path);
}

// gbasave: the bytes entry takes a battery file as the file entry does
// (Gba::new_storage_from_bytes for both), and keeps it in memory.

fn gba_save_setup(f: &mut Fuzz) {
    set_unix_now_override(Some(PINNED_NOW));
    let base = test_rom("linktest.gba");
    for names in GBA_SAVE_LIBRARIES {
        let rom = gba_with_names(&base, names);
        let high = f.save_roms.len() as u8;
        // Each chip's size and the RTC trailer's, as given and as the core
        // writes them back.
        let mut saves = Vec::new();
        for len in [0usize, 0x200, 0x2000, 0x8000, 0x10000, 0x20000] {
            for trailer in [0usize, 16] {
                let file = vec![0xFFu8; len + trailer];
                if let Some(mut g) = gba_boot(rom.clone(), Some(file.clone())) {
                    g.step_frame();
                    saves.push(g.battery_file_bytes());
                }
                saves.push(file);
            }
        }
        saves.sort();
        saves.dedup();
        for s in saves {
            let mut seed = vec![high];
            seed.extend_from_slice(&s);
            f.seeds.push(seed);
        }
        f.save_roms.push(rom);
    }
}

fn gba_save_one(f: &mut Fuzz, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    let rom = f.save_roms[data[0] as usize % f.save_roms.len()].clone();
    if let Some(mut g) = gba_boot(rom, Some(data[1..].to_vec())) {
        for _ in 0..GBA_SAVE_FRAMES {
            g.step_frame();
        }
        let _ = g.battery_file_bytes();
    }
}

// ---------------- ndsrom ----------------
// A DS ROM boots directly (its header places the binaries) on the HLE BIOS
// and runs a frame.

const NDS_ROM_FRAMES: usize = 1;

fn nds_rom_setup(f: &mut Fuzz) {
    set_unix_now_override(Some(PINNED_NOW));
    // Both binaries an endless loop (`b .`), where a direct boot puts them.
    let mut rom = vec![0u8; 0x8000];
    for (o, v) in [(0x20, 0x4000u32), (0x24, 0x0200_0000), (0x28, 0x0200_0000), (0x2C, 4)] {
        rom[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (o, v) in [(0x30, 0x6000u32), (0x34, 0x037F_8000), (0x38, 0x037F_8000), (0x3C, 4)] {
        rom[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    for o in [0x4000, 0x6000] {
        rom[o..o + 4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    }
    f.seeds.push(rom);
    let dir = std::env::var("DINGBAT_NDS_ROMS").unwrap_or_else(|_| {
        Path::new(&std::env::var("HOME").unwrap_or_default())
            .join(".cache/dingbat-nds/roms")
            .to_string_lossy()
            .into_owned()
    });
    for rom in ["homebrew-ex/dual_screen.nds", "armwrestler.nds"] {
        if let Ok(bytes) = std::fs::read(Path::new(&dir).join(rom)) {
            f.seeds.push(bytes);
        }
    }
}

fn nds_rom_one(f: &mut Fuzz, data: &[u8]) {
    let mut n = new_nds(data.to_vec(), Vec::new(), Vec::new(), Vec::new(), true, NdsBoot::Direct);
    for _ in 0..NDS_ROM_FRAMES {
        n.run_frame();
    }
}

// ---------------- link ----------------
// The desktop's online link (dingbat-desktop online_link.rs) as a friend can
// drive it: anything, in any order, over a channel that has just opened
// (`online::fuzz_open`; the network is the stubs, so nothing leaves). The
// input is a flags byte (bit 0: this side hosts; bit 1: its game is the GB
// one, else the GBA one), then steps, each an opcode byte (mod 4):
//   0  a message from the friend: a u16 length (big-endian), those bytes
//   1  the player answers the different-game question: the next byte's bit 0
//   2  time passes: the next byte times 250 ms, then the link's service runs
//   3  a frame: the next two bytes are the player's buttons
// What the link refuses is its business; a panic is the finding.

struct LinkHost {
    ol: OnlineLink,
    now: i64,
    rom: String,
    state: Vec<u8>,
}

impl OnlineHost for LinkHost {
    fn ol(&mut self) -> &mut OnlineLink {
        &mut self.ol
    }
    fn now_ms(&mut self) -> i64 {
        self.now
    }
    fn capture(&mut self) -> (String, Vec<u8>) {
        (self.rom.clone(), self.state.clone())
    }
    fn make_gba(&mut self, p: &str) -> Result<Option<Box<gba::Gba>>, String> {
        let mut g = gba::new_gba("", p, false, true, false).map_err(|e| e.to_string())?;
        g.post_init().map_err(|e| e.to_string())?;
        Ok(Some(g))
    }
    fn make_gb(&mut self, p: &str, rtc_epoch: i64) -> Result<Option<Box<gb::Gb>>, String> {
        let mut g = gb::new_gb("", p, true, false, false, false).map_err(|e| e.to_string())?;
        g.freeze_rtc(rtc_epoch).map_err(|e| e.to_string())?;
        g.post_init();
        Ok(Some(g))
    }
    fn started(&mut self) {}
    fn ended(&mut self) {}
    fn remote_pause(&mut self, _on: bool) {}
    fn remote_speed(&mut self, _on: bool) {}
    fn paused(&mut self) -> bool {
        false
    }
    fn double(&mut self) -> bool {
        false
    }
    fn away(&mut self) -> bool {
        false
    }
}

fn link_dir() -> PathBuf {
    std::env::temp_dir().join("dingbat_fuzz_link")
}

fn link_host(game: &(String, Vec<u8>), tag: &str) -> LinkHost {
    let d = link_dir();
    let ol = online::new_online_link(
        &d.join(format!("cache-{}", tag)).to_string_lossy(),
        &d.join(format!("live-{}.json", tag)).to_string_lossy(),
        "ws://127.0.0.1:9",
    );
    LinkHost { ol, now: 1_000_000, rom: game.0.clone(), state: game.1.clone() }
}

/// Two links that answer each other: what each receives, as the steps of
/// the input that replays it to one side.
fn link_seed(f: &mut Fuzz, a_game: usize, b_game: usize) {
    let mut sides = [link_host(&f.link_games[a_game], "a"), link_host(&f.link_games[b_game], "b")];
    let mut steps: [Vec<u8>; 2] = [vec![1 | if a_game == 1 { 2 } else { 0 }], vec![if b_game == 1 { 2 } else { 0 }]];
    let mut inbox: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
    for (i, host) in [true, false].into_iter().enumerate() {
        online::fuzz_sent(true);
        online::fuzz_open(&mut sides[i], host);
        inbox[1 - i].extend(online::fuzz_sent(false));
    }
    let different = a_game != b_game;
    for round in 0..40 {
        for i in 0..2 {
            let msgs = std::mem::take(&mut inbox[i]);
            online::fuzz_sent(true);
            for m in msgs {
                if m.len() > 0xFFFF {
                    continue;
                }
                steps[i].push(0);
                steps[i].extend_from_slice(&(m.len() as u16).to_be_bytes());
                steps[i].extend_from_slice(&m);
                online::fuzz_message(&mut sides[i], &m);
            }
            if different && round == 1 {
                steps[i].extend_from_slice(&[1, 1]);
                online::answer_mismatch(&mut sides[i], true);
            }
            sides[i].now += 250;
            steps[i].extend_from_slice(&[2, 1]);
            online::service(&mut sides[i]);
            if online::started(&sides[i].ol) {
                steps[i].extend_from_slice(&[3, 0, (round & 0xFF) as u8]);
                online::tick(&mut sides[i], round as u16);
            }
            inbox[1 - i].extend(online::fuzz_sent(false));
        }
    }
    for (i, side) in sides.iter_mut().enumerate() {
        online::shutdown(side, "fuzz");
        f.seeds.push(std::mem::take(&mut steps[i]));
    }
}

fn link_setup(f: &mut Fuzz) {
    std::fs::create_dir_all(link_dir()).unwrap_or_else(|e| panic!("{}: {}", link_dir().display(), e));
    for path in ["tests/roms/linktest.gba", "tests/roms/gblinktest.gb", "tests/roms/gbaedge.gba"] {
        let state = if path.ends_with(".gb") {
            let mut g = gb::new_gb("", path, true, false, false, false).unwrap_or_else(|e| panic!("{}: {}", path, e));
            g.post_init();
            for _ in 0..30 {
                g.step_frame();
            }
            g.state_bytes(false)
        } else {
            let mut g = gba::new_gba("", path, false, true, false).unwrap_or_else(|e| panic!("{}: {}", path, e));
            g.post_init().unwrap_or_else(|e| panic!("{}: {}", path, e));
            for _ in 0..30 {
                g.step_frame();
            }
            g.state_bytes(false)
        };
        f.link_games.push((path.to_string(), state));
    }
    // Seeds: the same GBA game, the same GB game, two GBA games.
    link_seed(f, 0, 0);
    link_seed(f, 1, 1);
    link_seed(f, 0, 2);
}

fn link_one(f: &mut Fuzz, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    let game = if data[0] & 2 != 0 { 1 } else { 0 };
    let mut h = link_host(&f.link_games[game], "x");
    online::fuzz_open(&mut h, data[0] & 1 != 0);
    let mut i = 1;
    while i < data.len() {
        let op = data[i] % 4;
        i += 1;
        match op {
            0 => {
                if i + 2 > data.len() {
                    break;
                }
                let n = ((data[i] as usize) << 8) | data[i + 1] as usize;
                i += 2;
                let e = (i + n).min(data.len());
                online::fuzz_message(&mut h, &data[i..e]);
                i = e;
            }
            1 => {
                let yes = data.get(i).map_or(false, |b| b & 1 != 0);
                i += 1;
                online::answer_mismatch(&mut h, yes);
            }
            2 => {
                h.now += 250 * *data.get(i).unwrap_or(&1) as i64;
                i += 1;
                online::service(&mut h);
            }
            _ => {
                let bits = ((*data.get(i).unwrap_or(&0) as u16) << 8) | *data.get(i + 1).unwrap_or(&0) as u16;
                i += 2;
                online::tick(&mut h, bits);
            }
        }
        if !online::active(&h.ol) {
            break;
        }
    }
    if f.stats {
        eprintln!("link: {} the session, frame {}", if online::started(&h.ol) { "started" } else { "never started" },
                  online::head(&h.ol));
    }
    online::shutdown(&mut h, "fuzz");
}

// ---------------- the runner ----------------

fn setup(f: &mut Fuzz) {
    match f.fuzz_target.as_str() {
        "gbstate" => gb_setup(f),
        "gbastate" => gba_setup(f),
        "ndsstate" => nds_setup(f),
        "inflate" => inflate_setup(f),
        "zip" => zip_setup(f),
        "gbrom" => gb_rom_setup(f),
        "gbarom" => gba_rom_setup(f),
        "gbsave" => gb_save_setup(f),
        "gbasave" => gba_save_setup(f),
        "ndsrom" => nds_rom_setup(f),
        "link" => link_setup(f),
        _ => unreachable!(),
    }
}

fn one(f: &mut Fuzz, data: &[u8]) {
    match f.fuzz_target.as_str() {
        "gbstate" => gb_one(f, data),
        "gbastate" => gba_one(f, data),
        "ndsstate" => nds_one(f, data),
        "inflate" => inflate_one(f, data),
        "zip" => zip_one(f, data),
        "gbrom" => gb_rom_one(f, data),
        "gbarom" => gba_rom_one(f, data),
        "gbsave" => gb_save_one(f, data),
        "gbasave" => gba_save_one(f, data),
        "ndsrom" => nds_rom_one(f, data),
        "link" => link_one(f, data),
        _ => unreachable!(),
    }
}

fn start(f: &mut Fuzz) {
    setup(f);
    let dir = std::env::var("DINGBAT_FUZZ_SEEDS").unwrap_or_default();
    if dir.len() > 0 {
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {}", dir, e));
        for (i, s) in f.seeds.iter().enumerate() {
            let p = Path::new(&dir).join(format!("seed-{}", i));
            std::fs::write(&p, s).unwrap_or_else(|e| panic!("{}: {}", p.display(), e));
        }
        println!("{}: {} seeds in {}", f.fuzz_target, f.seeds.len(), dir);
        std::process::exit(0);
    }
    // The loaders say why they refuse a state on stderr, which stays.
    f.stats = std::env::var_os("DINGBAT_FUZZ_STATS").is_some();
    f.ready = true;
}

pub fn test_one_input(f: &mut Fuzz, data: &[u8]) -> i32 {
    if !f.ready {
        start(f);
    }
    one(f, data);
    f.calls += 1;
    if (f.calls & 0x3FF) == 0 && f.stats {
        eprintln!("states loaded: {} of {} tried in {} inputs", f.loaded, f.tried, f.calls);
    }
    0
}

/// `path`'s files: itself, or everything under it.
fn walk(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let rd = std::fs::read_dir(path).unwrap_or_else(|e| {
            eprintln!("{}: {}", path.display(), e);
            std::process::exit(1)
        });
        for e in rd.filter_map(|e| e.ok()) {
            walk(&e.path(), out);
        }
    } else {
        out.push(path.to_path_buf());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fuzz_target = args.get(1).cloned().unwrap_or_default();
    if !TARGETS.contains(&fuzz_target.as_str()) {
        eprintln!("usage: fuzz <{}> <file-or-dir>...", TARGETS.join("|"));
        std::process::exit(2);
    }
    // A panic that reaches here is a finding (a check that failed, or an
    // error no loader turned into an Err).
    std::panic::set_hook(Box::new(|info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            String::new()
        };
        eprintln!("uncaught panic: {}", msg);
        if let Some(l) = info.location() {
            eprintln!("  at {}:{}", l.file(), l.line());
        }
        eprintln!("{}", std::backtrace::Backtrace::force_capture());
        std::process::abort();
    }));
    let mut files: Vec<PathBuf> = Vec::new();
    for a in &args[2..] {
        let mut under = Vec::new();
        walk(Path::new(a), &mut under);
        under.sort();
        files.extend(under);
    }
    let mut f = Fuzz::new(&fuzz_target);
    if files.is_empty() {
        // As libFuzzer on an empty corpus: one empty input (which is where
        // DINGBAT_FUZZ_SEEDS writes the seeds and exits).
        test_one_input(&mut f, &[]);
    }
    for path in &files {
        let data = std::fs::read(path).unwrap_or_else(|e| {
            eprintln!("{}: {}", path.display(), e);
            std::process::exit(1)
        });
        eprintln!("Running: {}", path.display());
        test_one_input(&mut f, &data);
    }
    eprintln!("{}: {} inputs replayed", fuzz_target, files.len());
}
