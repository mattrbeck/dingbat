//! Port of tests/desktop_lifecycle_test.nim.
//!
//! The desktop's game lifecycle (src/dingbat/frontend/game_load.nim, called by
//! load_rom in src/dingbat.nim; tools/formal/DesktopState/GameLifecycle.lean):
//! a file that is not a ROM is refused before anything of the running game is
//! touched, and a .gb shorter than a cartridge plays, padded with $FF, in the
//! core the web shares; a GBA game's battery is written when its core is
//! dropped or the app quits, including one a state load restored while
//! paused, and a write that fails is reported, not raised;
//! a zip extracts to one cache folder however its path is written; a ROM path
//! with no extension keeps its battery file beside it, not `<parent>.sav`.
//!
//! Build: cargo build --profile testrel -p dingbat-desktop --no-default-features
//! --features test_harness --bin desktop_lifecycle_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, unused)]

#[path = "support/zip_writer.rs"]
mod zip_writer;

use dingbat_core::common::linkproto::crc32;
use dingbat_core::common::serialize::fnv1a;
use dingbat_core::gb::{self, Gb};
use dingbat_core::gba::{self, Gba};
use dingbat_desktop::game_load::*;
use dingbat_desktop::game_load::nimos::*;

/// Nim's `doAssert`: an unhandled AssertionDefect, exit code 1.
macro_rules! do_assert {
    ($c:expr) => {
        if !$c {
            eprintln!("Error: unhandled exception: line {} `{}`  [AssertionDefect]", line!(), stringify!($c));
            std::process::exit(1);
        }
    };
    ($c:expr, $($m:tt)+) => {
        if !$c {
            eprintln!("Error: unhandled exception: line {} `{}` {}  [AssertionDefect]", line!(), stringify!($c), format!($($m)+));
            std::process::exit(1);
        }
    };
}

fn create_temp_dir(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let p = join_path(
        &std::env::temp_dir().to_string_lossy(),
        &format!("{}{}_{:08x}", prefix, std::process::id(), nanos),
    );
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn write_file(path: &str, data: &[u8]) {
    std::fs::write(path, data).unwrap();
}

fn read_file(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

fn opts() -> CoreOptions {
    CoreOptions { headless: true, use_hle: true, ..Default::default() }
}

/// The first `n` bytes of a 32 KiB cart that jumps to $0150 and runs NOPs
/// to the end of the file and on into whatever lies past it, with marks at
/// the bank edges. Past the file the core sees $FF: RST $38 over and over,
/// whose pushes walk the stack through the whole address space, cartridge
/// registers and RAM included, every eight frames or so.
fn short_gb(n: usize, cart_type: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000]; // $00 = NOP
    rom[0x101] = 0xC3; // jp $0150
    rom[0x102] = 0x50;
    rom[0x103] = 0x01;
    rom[0x147] = cart_type;
    rom[0x1FFF] = 0xA1;
    rom[0x3FFF] = 0xB2;
    rom[0x4000] = 0xC3;
    rom.truncate(core::cmp::min(n, rom.len()));
    if n > 0x8000 {
        rom.extend(vec![0u8; n - 0x8000]);
    }
    rom
}

/// A GBA ROM the storage scan reads as a 32 KiB SRAM cart.
fn sram_rom(dir: &str, name: &str) -> String {
    let mut rom = vec![0u8; 0x400];
    let tag = b"SRAM_V113";
    for (i, &c) in tag.iter().enumerate() {
        rom[0x200 + i] = c;
    }
    let result = join_path(dir, name);
    write_file(&result, &rom);
    result
}

fn le(v: u32, n: usize) -> Vec<u8> {
    let mut result = Vec::new();
    for i in 0..n {
        result.push(((v >> (8 * i)) & 0xFF) as u8);
    }
    result
}

/// One deflated entry, classic (no zip64) layout, saying it unpacks to `claim`.
fn zip_of(name: &str, data: &[u8], claim: u32) -> Vec<u8> {
    let comp = zip_writer::compress(data, 9);
    let crc = crc32(data);
    let local: Vec<u8> = [
        b"PK\x03\x04".to_vec(),
        le(20, 2),
        le(0, 2),
        le(8, 2),
        le(0, 4),
        le(crc, 4),
        le(comp.len() as u32, 4),
        le(claim, 4),
        le(name.len() as u32, 2),
        le(0, 2),
        name.as_bytes().to_vec(),
        comp.clone(),
    ]
    .concat();
    let cd: Vec<u8> = [
        b"PK\x01\x02".to_vec(),
        le(20, 2),
        le(20, 2),
        le(0, 2),
        le(8, 2),
        le(0, 4),
        le(crc, 4),
        le(comp.len() as u32, 4),
        le(claim, 4),
        le(name.len() as u32, 2),
        le(0, 2),
        le(0, 2),
        le(0, 2),
        le(0, 2),
        le(0, 4),
        le(0, 4),
        name.as_bytes().to_vec(),
    ]
    .concat();
    [
        local.clone(),
        cd.clone(),
        b"PK\x05\x06".to_vec(),
        le(0, 4),
        le(1, 2),
        le(1, 2),
        le(cd.len() as u32, 4),
        le(local.len() as u32, 4),
        le(0, 2),
    ]
    .concat()
}

fn main() {
    let dir = create_temp_dir("dingbat_lifecycle_");

    // short_gb_files_run
    {
        // The GB core as the web builds it (no size check in front): a file shorter
        // than a cart, or not a whole number of 16 KiB banks, is padded with $FF to
        // a power of two, at least 32 KiB, and plays (guards an IndexDefect in the
        // constructor or at the first frame).
        for (n, kind) in [
            (0usize, 0x00u8),
            (0x100, 0x00),
            (0x150, 0x00),
            (0x2000, 0x00),
            (0x4000, 0x00),
            (0x4001, 0x00),
            (0x4001, 0x01),
            (0x8001, 0x01),
            (0xC000, 0x01),
        ] {
            let p = join_path(&dir, "short.gb");
            let file = short_gb(n, kind);
            write_file(&p, &file);
            let mut g = gb::new_gb("", &p, true, false, false, false).unwrap();
            gb::post_init(&mut g);
            for _ in 0..30 {
                gb::run_until_frame(&mut g);
            }
            let rom = g.cartridge.rom.clone();
            let mut want = 0x8000usize;
            while want < n {
                want = want << 1;
            }
            do_assert!(rom.len() == want, "{:#x}: {:#x}", n, rom.len());
            for i in 0..n {
                do_assert!(rom[i] == file[i], "{:#x} @{:#x}", n, i);
            }
            for i in n..rom.len() {
                do_assert!(rom[i] == 0xFF, "{:#x} @{:#x}", n, i);
            }
            // Every bank a mapper can select stays inside the image.
            for bank in [0u8, 1, 2, 3, 5, 0x1F] {
                gb::mbc_write(&mut g, 0x2000, bank);
                let _ = gb::mbc_read(&mut g.cartridge, 0x4000);
                let _ = gb::mbc_read(&mut g.cartridge, 0x7FFF);
            }
            // Save states name the file as it is on disk.
            let st = gb::state_bytes(&mut g, false);
            do_assert!(gb::state_is_for(&mut g, &st).unwrap());
            do_assert!(gb::state_rom_identity(&mut g) == fnv1a(&file), "{:#x}", n);
            do_assert!(gb::load_state_bytes(&mut g, &st));
        }
    }

    // short_roms_are_refused
    {
        // A .gb too short to hold a cartridge header is not a ROM; one that holds
        // the header builds (the core pads it, above).
        for n in [0usize, 0x14F] {
            let p = join_path(&dir, "short.gb");
            write_file(&p, &vec![0u8; n]);
            let b = build_core(&p, &opts());
            do_assert!(b.error.len() > 0 && b.gb.is_none() && b.gba.is_none(), "{}", n);
        }
        for n in [0x150usize, 0x4000] {
            let p = join_path(&dir, "short.gb");
            write_file(&p, &short_gb(n, 0x00));
            let mut b = build_core(&p, &opts());
            do_assert!(b.error == "" && b.gb.is_some(), "{}", n);
            for _ in 0..30 {
                gb::run_until_frame(b.gb.as_mut().unwrap());
            }
        }
        // A .gba is refused only when empty: its core reads open bus past any file,
        // and this repo's own test ROMs include a 56-byte one.
        {
            let p = join_path(&dir, "short.gba");
            write_file(&p, b"");
            let b = build_core(&p, &opts());
            do_assert!(b.error.len() > 0 && b.gb.is_none() && b.gba.is_none());
        }
        for n in [1usize, 0xBF] {
            let p = join_path(&dir, "short.gba");
            write_file(&p, &vec![0u8; n]);
            let mut b = build_core(&p, &opts());
            do_assert!(b.error == "" && b.gba.is_some(), "{}", n);
            for _ in 0..5 {
                gba::run_until_frame(b.gba.as_mut().unwrap());
            }
        }
        let inputrec = join_path(&dir, "inputrec.gba"); // a copy: nothing written in tests/
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/roms/inputrec.gba"), &inputrec).unwrap();
        do_assert!(get_file_size(&inputrec).unwrap() == 56);
        let mut b = build_core(&inputrec, &opts());
        do_assert!(b.error == "" && b.gba.is_some());
        for _ in 0..5 {
            gba::run_until_frame(b.gba.as_mut().unwrap());
        }
    }

    // missing_file_is_refused
    {
        let b = build_core(&join_path(&dir, "gone.gba"), &opts());
        do_assert!(b.error.len() > 0 && b.gba.is_none());
    }

    // good_roms_build
    {
        let gbp = join_path(&dir, "ok.gb");
        write_file(&gbp, &vec![0u8; 0x8000]);
        let mut g = build_core(&gbp, &opts());
        do_assert!(g.error == "" && g.gb.is_some() && g.gba.is_none());
        gb::run_until_frame(g.gb.as_mut().unwrap());
        let gbap = join_path(&dir, "ok.gba");
        write_file(&gbap, &vec![0u8; 0x400]);
        let a = build_core(&gbap, &opts());
        do_assert!(a.error == "" && a.gba.is_some() && a.gb.is_none());
    }

    // gb_extensions_pick_the_gb_core
    {
        // `.cgb` and `.sgb` are Game Boy carts too (guards: sent to the GBA core,
        // hidden by the file dialog, ignored on a drop).
        // `.dmg` stays out: on macOS it is a disk image.
        for name in ["color.cgb", "super.sgb", "LOUD.CGB", "plain.gbc"] {
            let p = join_path(&dir, name);
            write_file(&p, &short_gb(0x8000, 0x00));
            do_assert!(is_gb_rom(&p) && is_rom_file(&p), "{}", name);
            let mut b = build_core(&p, &opts());
            do_assert!(b.error == "" && b.gb.is_some() && b.gba.is_none(), "{}", name);
            gb::run_until_frame(b.gb.as_mut().unwrap());
            let ext = split_file(name).2.to_ascii_lowercase();
            do_assert!(ROM_DIALOG_EXTS.contains(&&ext[1..]), "{}", name);
        }
        do_assert!(!is_gb_rom(&join_path(&dir, "a.gba")) && is_rom_file(&join_path(&dir, "a.gba")));
        do_assert!(is_rom_file(&join_path(&dir, "a.ZIP")) && !is_gb_rom(&join_path(&dir, "a.zip")));
        do_assert!(!is_rom_file(&join_path(&dir, "installer.dmg")) && !is_rom_file(&join_path(&dir, "a.txt")));
        do_assert!(ROM_DIALOG_EXTS.contains(&"gba") && ROM_DIALOG_EXTS.contains(&"zip"));
        // The first ROM in a zip, whichever of the names it has.
        let color = short_gb(0x8000, 0x00);
        let entries: [(&str, &[u8]); 2] = [("readme.txt", b"hi"), ("Color.cgb", &color)];
        write_file(&join_path(&dir, "color.zip"), &zip_writer::create_zip_archive(&entries));
        let rom = extract_zip_rom(&join_path(&dir, "cgbcache"), &join_path(&dir, "color.zip"), &ROM_EXTS);
        do_assert!(extract_filename(&rom) == "Color.cgb", "{}", rom);
        do_assert!(build_core(&rom, &opts()).gb.is_some());
    }

    // gba_battery_flushed
    {
        // The per-frame write never sees the last frame's change, nor a battery a
        // state load restored while paused; the flush on a switch and at quit does.
        let b = build_core(&sram_rom(&dir, "flush.gba"), &opts());
        let mut g = b.gba.unwrap();
        do_assert!(g.storage.save_path == join_path(&dir, "flush.sav"));
        g.storage.memory[0] = 1;
        g.storage.dirty = true;
        do_assert!(flush_batteries(Some(&mut g), None) == "");
        do_assert!(!g.storage.dirty && read_file(&join_path(&dir, "flush.sav"))[0] == 1);
        let st = join_path(&dir, "flush.state");
        do_assert!(gba::save_state(&mut g, &st, false));
        g.storage.memory[0] = 2;
        g.storage.dirty = true;
        do_assert!(flush_batteries(Some(&mut g), None) == "");
        do_assert!(read_file(&join_path(&dir, "flush.sav"))[0] == 2);
        do_assert!(gba::load_state(&mut g, &st)); // paused Quick Load: no frame runs after
        do_assert!(flush_batteries(Some(&mut g), None) == "");
        do_assert!(read_file(&join_path(&dir, "flush.sav"))[0] == 1);
    }

    // gba_battery_write_failure_is_reported
    {
        // A folder dingbat cannot write: the error comes back, the RAM stays dirty
        // for the next try, and nothing is raised out of the caller.
        let mut g = build_core(&sram_rom(&dir, "ro.gba"), &opts()).gba.unwrap();
        g.storage.save_path = join_path(&join_path(&dir, "no-such-folder"), "ro.sav");
        g.storage.memory[0] = 7;
        g.storage.dirty = true;
        do_assert!(flush_batteries(Some(&mut g), None).len() > 0);
        do_assert!(g.storage.dirty);
    }

    // gb_battery_flushed
    {
        let mut rom = vec![0u8; 0x8000];
        rom[0x147] = 0x03; // MBC1 + RAM + battery
        rom[0x149] = 0x02; // 8 KiB
        write_file(&join_path(&dir, "gbflush.gb"), &rom);
        let mut g = build_core(&join_path(&dir, "gbflush.gb"), &opts()).gb.unwrap();
        g.cartridge.ram[0] = 9;
        g.cartridge.ram_dirty = true;
        do_assert!(flush_batteries(None, Some(&mut g)) == "");
        do_assert!(read_file(&join_path(&dir, "gbflush.sav"))[0] == 9);
    }

    // zip_one_identity
    {
        // `dingbat z.zip` from a terminal and dragging the same zip in must extract
        // to one folder, not two each with its own .sav.
        let zdir = join_path(&dir, "zips");
        std::fs::create_dir_all(&zdir).unwrap();
        let z = vec![0u8; 0x400];
        let entries: [(&str, &[u8]); 1] = [("Z.gba", &z)];
        write_file(&join_path(&zdir, "z.zip"), &zip_writer::create_zip_archive(&entries));
        let cache = join_path(&dir, "cache");
        let absolute = extract_zip_rom(&cache, &join_path(&zdir, "z.zip"), &ROM_EXTS);
        let here = get_current_dir();
        std::env::set_current_dir(&zdir).unwrap();
        let relative = extract_zip_rom(&cache, "z.zip", &ROM_EXTS);
        std::env::set_current_dir(&here).unwrap();
        do_assert!(absolute.len() > 0 && extract_filename(&absolute) == "Z.gba");
        do_assert!(relative == absolute, "{} vs {}", relative, absolute);
    }

    // zip_adopts_earlier_folder
    {
        // The folder an earlier build made (keyed by `hash` of the path as given)
        // holds the zip's save; the new key takes it over rather than orphan it.
        let zip = join_path(&join_path(&dir, "zips"), "z.zip");
        let cache = join_path(&dir, "cache2");
        let old = join_path(&cache, &format!("z-{:08x}", hash(&zip) as u32));
        std::fs::create_dir_all(&old).unwrap();
        write_file(&join_path(&old, "Z.sav"), b"progress");
        let rom = extract_zip_rom(&cache, &zip, &ROM_EXTS);
        do_assert!(rom.len() > 0 && read_file(&join_path(&parent_dir(&rom), "Z.sav")) == b"progress");
        do_assert!(!dir_exists(&old));
    }

    // zip_larger_than_it_says
    {
        // A zip gives each entry's unpacked size, and deflate can make a megabyte
        // a gigabyte: the ROM comes out at the size given, or not at all.
        let big = vec![0u8; 8 * 1024 * 1024];
        let honest_zip = zip_of("Big.gba", &big, big.len() as u32);
        do_assert!(honest_zip.len() < 64 * 1024, "8 MiB of zeros packs small");
        write_file(&join_path(&dir, "honest.zip"), &honest_zip);
        let honest = extract_zip_rom(&join_path(&dir, "bigcache"), &join_path(&dir, "honest.zip"), &ROM_EXTS);
        do_assert!(honest.len() > 0 && get_file_size(&honest).unwrap() == big.len() as i64);
        write_file(&join_path(&dir, "liar.zip"), &zip_of("Big.gba", &big, 1024));
        do_assert!(
            extract_zip_rom(&join_path(&dir, "liarcache"), &join_path(&dir, "liar.zip"), &ROM_EXTS) == "",
            "an entry that unpacks past the size it gives is refused"
        );
        write_file(&join_path(&dir, "huge.zip"), &zip_of("Big.gba", &big, 600u32 * 1024 * 1024));
        do_assert!(
            extract_zip_rom(&join_path(&dir, "hugecache"), &join_path(&dir, "huge.zip"), &ROM_EXTS) == "",
            "an entry that says it is larger than any cartridge is refused"
        );
        let mut bad = honest_zip.clone();
        bad[40] = bad[40] ^ 0x55; // inside the deflate stream
        write_file(&join_path(&dir, "bad.zip"), &bad);
        do_assert!(
            extract_zip_rom(&join_path(&dir, "badcache"), &join_path(&dir, "bad.zip"), &ROM_EXTS) == "",
            "a damaged entry is refused"
        );
    }

    // extensionless_paths
    {
        // The command line takes any path; with no extension, "up to the last dot"
        // cut into the folder name ("<dir>/d.sav") or left ".sav" in the cwd.
        let sub = join_path(&dir, "d.x");
        std::fs::create_dir_all(&sub).unwrap();
        let mut rom = vec![0u8; 0x400];
        for (i, &c) in b"SRAM_V113".iter().enumerate() {
            rom[0x200 + i] = c;
        }
        write_file(&join_path(&sub, "game"), &rom);
        let a = build_core(&join_path(&sub, "game"), &opts()).gba;
        do_assert!(
            a.is_some() && a.as_ref().unwrap().storage.save_path == join_path(&sub, "game.sav"),
            "{}",
            a.as_ref().map(|a| a.storage.save_path.clone()).unwrap_or_default()
        );
        let mut gbrom = vec![0u8; 0x8000];
        gbrom[0x147] = 0x03;
        gbrom[0x149] = 0x02;
        write_file(&join_path(&sub, "gbgame"), &gbrom);
        let g = gb::new_gb("", &join_path(&sub, "gbgame"), true, false, false, false).unwrap();
        do_assert!(g.cartridge.sav_path == join_path(&sub, "gbgame.sav"), "{}", g.cartridge.sav_path);
    }

    std::fs::remove_dir_all(&dir).unwrap();
    println!("ok");
}
