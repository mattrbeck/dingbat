//! Fast paths against the slow ones they stand for; a difference is a bug in
//! the fast path.
//!
//! - GBA idle-loop skipping: every GBA ROM in tests/roms runs on two
//!   machines, one detecting and skipping wait loops and one not; the
//!   pictures every frame and the whole state every 20 frames must agree.
//! - GB flat ROM mapping: after each of many random writes to an MBC's
//!   registers, ROM reads through the mapped fast path must equal the MBC's
//!   own read, for every mapper that maps (MBC6 and TAMA5 do not).
//!
//! Run from the repository root.
#![forbid(unsafe_code)]

use dingbat_core::gb::{self, Gb};
use dingbat_core::gba::{self, Gba};
use std::cell::Cell;

thread_local! {
    static FAILURES: Cell<usize> = const { Cell::new(0) };
}

fn check(ok: bool, what: &str) {
    println!("  [{}] {}", if ok { "PASS" } else { "FAIL" }, what);
    if !ok {
        FAILURES.set(FAILURES.get() + 1);
    }
}

const FRAMES: usize = 240;

fn gba_boot(rom: &str, skip: bool) -> Box<Gba> {
    let mut g = gba::new_gba("", rom, false, true, false).expect("new_gba");
    g.cpu.attempt_waitloop_detection = skip;
    g.post_init().expect("post_init");
    g.storage.save_path = String::new();
    g
}

fn waitloops() {
    println!("GBA: idle-loop skipping changes nothing ({FRAMES} frames per ROM)");
    let mut roms: Vec<String> = std::fs::read_dir("tests/roms")
        .expect("tests/roms")
        .filter_map(|e| e.ok().map(|e| e.path().to_string_lossy().into_owned()))
        .filter(|p| p.ends_with(".gba"))
        .collect();
    roms.sort();
    let tmp = std::env::temp_dir().join(format!("dingbat_fastpath_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let mut skipped_somewhere = 0;
    for rom in &roms {
        // a copy alone in a directory: no save beside it is read or written
        let local = tmp.join("rom.gba");
        std::fs::copy(rom, &local).unwrap();
        let local = local.to_string_lossy().into_owned();
        let mut a = gba_boot(&local, true);
        let mut b = gba_boot(&local, false);
        let mut first: Option<String> = None;
        for f in 0..FRAMES {
            a.step_frame();
            b.step_frame();
            if a.ppu.framebuffer[..] != b.ppu.framebuffer[..] {
                first = Some(format!("picture, frame {f}"));
            } else if f % 20 == 19 && a.state_payload() != b.state_payload() {
                first = Some(format!("state, by frame {f}"));
            }
            if first.is_some() {
                break;
            }
        }
        let found = a.cpu.identified_waitloops.len();
        if found > 0 {
            skipped_somewhere += 1;
        }
        let name = rom.rsplit('/').next().unwrap();
        check(first.is_none(), &format!("{name} ({found} wait loops){}", match &first {
            Some(w) => format!(": differs in the {w}"),
            None => String::new(),
        }));
    }
    let _ = std::fs::remove_dir_all(&tmp);
    check(skipped_somewhere > 0, &format!("the skipping ran ({skipped_somewhere} ROMs had wait loops)"));
}

/// A ROM of `banks` 16 KiB banks whose every byte says where it is, with
/// the cartridge type `kind`.
fn mbc_rom(kind: u8, banks: usize) -> Vec<u8> {
    let mut img: Vec<u8> = (0..banks * 0x4000).map(|i| ((i >> 14) as u8).wrapping_mul(37) ^ (i as u8)).collect();
    img[0x147] = kind;
    img[0x148] = (banks / 2).trailing_zeros() as u8;
    img[0x149] = 0x03;
    img
}

fn mapping() {
    println!("GB: the flat ROM map reads what the MBC reads");
    let kinds: &[(u8, &str, usize)] = &[
        (0x00, "ROM", 2),
        (0x01, "MBC1", 64),
        (0x05, "MBC2", 16),
        (0x13, "MBC3", 128),
        (0x1B, "MBC5", 512),
        (0x1E, "MBC5+rumble", 512),
        (0x22, "MBC7", 128),
        (0xFF, "HuC1", 64),
        (0xFE, "HuC3", 128),
        (0xFC, "Pocket Camera", 64),
    ];
    let tmp = std::env::temp_dir().join(format!("dingbat_fastpath_mbc_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let mut seed: u32 = 0x2545_F491;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for &(kind, name, banks) in kinds {
        let path = tmp.join("cart.gb");
        std::fs::write(&path, mbc_rom(kind, banks)).unwrap();
        let mut g = gb::new_gb("", &path.to_string_lossy(), true, false, false, false).expect("new_gb");
        g.post_init();
        g.cartridge.sav_path = String::new();
        let (mut reads, mut flat, mut bad) = (0, 0, None);
        'writes: for w in 0..4000 {
            // register writes, mostly bank numbers
            let addr = (rnd() & 0x7FFF) as u16;
            let val = if rnd() & 3 == 0 { rnd() as u8 } else { (rnd() & 0x1F) as u8 };
            // as the bus's ROM-area write does
            g.mbc_write(addr, val);
            g.cartridge.mbc_sync_rom_map();
            if g.cartridge.flat_rom {
                flat += 1;
            }
            for _ in 0..8 {
                let idx = (rnd() & 0x7FFF) as u16;
                let fast =
                    if idx < 0x4000 { g.cartridge.mbc_read_rom_lo(idx) } else { g.cartridge.mbc_read_rom_hi(idx) };
                let slow = g.cartridge.mbc_read(idx);
                reads += 1;
                if fast != slow {
                    bad = Some(format!("after write {w} (0x{val:02X} to 0x{addr:04X}): [0x{idx:04X}] mapped 0x{fast:02X}, MBC 0x{slow:02X}"));
                    break 'writes;
                }
            }
        }
        check(bad.is_none() && flat > 0, &format!("{name}: {reads} reads, {flat} writes left it mapped{}", match &bad {
            Some(b) => format!(": {b}"),
            None if flat == 0 => ": never mapped".to_string(),
            None => String::new(),
        }));
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

fn main() {
    waitloops();
    mapping();
    let n = FAILURES.get();
    if n > 0 {
        println!("{n} check(s) FAILED");
        std::process::exit(1);
    }
    println!("all passed");
}
