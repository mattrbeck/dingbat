//! Fuzz targets for the bytes dingbat takes from outside: a save state (a
//! file, or a link peer's), a packed stream, a zip. One binary; the target
//! is the first argument:
//!
//!   fuzz <gbstate|gbastate|ndsstate|inflate|zip> <file-or-dir>...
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
//! DINGBAT_FUZZ_SEEDS=<dir> writes the genuine images as a seed corpus and
//! exits; DINGBAT_FUZZ_STATS=1 says on stderr how many states loaded.
//!
//! Port of tests/fuzz/fuzz.nim (there one libFuzzer binary per target,
//! chosen with -d:fuzz_target, built by tools/fuzz.sh).
//!
//! To fuzz with cargo-fuzz later (nightly, libfuzzer-sys): a fuzz/ crate
//! with one target per name, each
//!   thread_local!(static F: RefCell<Fuzz> = RefCell::new(Fuzz::new("gbstate")));
//!   fuzz_target!(|data: &[u8]| F.with(|f| { test_one_input(&mut f.borrow_mut(), data); }));
//! with this file's code moved to a module both use; -Cpanic=abort makes a
//! panic the finding there too. Run it from the repo root (tests/roms).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::inflate_bound::{deflate_inflate_capped, zlib_inflate_capped};
use dingbat_core::common::rom_exts::ROM_EXTS;
use dingbat_core::common::serialize::{STATE_HEADER_SIZE, fnv1a, last_state_error, unpack_state};
use dingbat_core::nds::nds::new_nds;
use dingbat_core::nds::savestate as nds_savestate;
use dingbat_core::nds::types::{Nds, NdsBoot};
use dingbat_core::{gb, gba};
use dingbat_desktop::game_load::{ZIP_ENTRY_MAX, zip_first_rom};
use std::path::{Path, PathBuf};

#[path = "../../../dingbat-desktop/src/bin/support/zip_writer.rs"]
mod zip_writer;

const TARGETS: [&str; 5] = ["gbstate", "gbastate", "ndsstate", "inflate", "zip"];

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

// PORT: the Nim's module-level vars; the target's machines sit side by side
// (only the chosen target's are filled).
pub struct Fuzz {
    fuzz_target: String,
    seeds: Vec<Vec<u8>>,
    calls: isize,
    tried: isize,
    loaded: isize, // DINGBAT_FUZZ_STATS=1: how many states loaded, on stderr
    gb_machines: Vec<GbMachine>,
    gba_machines: Vec<GbaMachine>,
    nds_machines: Vec<NdsMachine>,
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
    // PORT: walkFiles("tests/states/<rom>.*.state") is a sorted glob.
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
    // PORT: zippy's compress; miniz_oxide's deflate writes other (equally
    // valid) streams of the same plain bytes.
    for plain in [Vec::new(), b"a".to_vec(), "dingbat ".repeat(500).into_bytes(), vec![0u8; 100_000]] {
        for level in [0u8, 1, 9] {
            f.seeds.push(miniz_oxide::deflate::compress_to_vec_zlib(&plain, level));
            f.seeds.push(miniz_oxide::deflate::compress_to_vec(&plain, level));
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

// ---------------- the runner ----------------

fn setup(f: &mut Fuzz) {
    match f.fuzz_target.as_str() {
        "gbstate" => gb_setup(f),
        "gbastate" => gba_setup(f),
        "ndsstate" => nds_setup(f),
        "inflate" => inflate_setup(f),
        "zip" => zip_setup(f),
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
    // PORT: the Nim sends stdout (where its loaders say why they refuse a
    // state) to /dev/null; the Rust loaders say it on stderr, which stays.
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
        eprintln!("usage: fuzz <gbstate|gbastate|ndsstate|inflate|zip> <file-or-dir>...");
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
