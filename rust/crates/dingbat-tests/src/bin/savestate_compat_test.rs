//! Save-state format compatibility guards. Port of
//! tests/savestate_compat_test.nim; see there for the rules (never delete a
//! corpus entry; bump only the changed core's payload revision).
//!
//! `tests/states/*.state` are REAL images written by builds checked out at
//! the commit that shipped each format, so they prove the migration paths
//! against what those builds wrote.
//!
//! Run from the repo root: the ROM and corpus paths are relative to it.
//! Regenerate the current-version corpus: <this binary> --write-corpus
//! [gba|gb] [suffix].
//!
//! PORT: Nim catches CatchableError around step_frame; in Rust step_frame
//! cannot fail, so those `ok = false` branches are gone. A Nim raise that
//! the test does not catch (unpack_state, an unguarded apply) is an
//! `expect` here: both end the run.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dingbat_core::common::input::*;
use dingbat_core::common::scheduler::*;
use dingbat_core::common::serialize::*;
use dingbat_core::gb;
use dingbat_core::gba;
use dingbat_core::gb::Gb;
use dingbat_core::gba::Gba;

thread_local! {
    static FAILURES: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, name: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", name);
    } else {
        println!("  [FAIL] {}{}", name, if detail.len() > 0 { format!("  {}", detail) } else { String::new() });
        FAILURES.with(|f| f.set(f.get() + 1));
    }
}

/// Nim's `defer: removeFile(p)`: the files go when the scope ends.
struct RemoveOnDrop(Vec<PathBuf>);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// `path[0 ..< path.rfind('.')] & ".sav"`
fn sav_of(path: &Path) -> PathBuf {
    path.with_extension("sav")
}

// 1. EventType ordinals are the save-state format: scheduler.save_to writes
// `ord(kind)` and load_from reads it back, so inserting a kind mid-enum
// silently reinterprets every pending event in every existing state. This
// block is compile-time, so a reorder fails the BUILD; appending a kind only
// needs a new line here.
const _: () = {
    const pinned: [(EventType, isize); 19] = [
        (etAPUFrameSeq, 0),
        (etAPUSample, 1),
        (etAPUChannel1, 2),
        (etAPUChannel2, 3),
        (etAPUChannel3, 4),
        (etAPUChannel4, 5),
        (etHandleInput, 6),
        (etIME, 7),
        (etRtcSecond, 8),
        (etSaves, 9),
        (etInterrupts, 10),
        (etPPUStartLine, 11),
        (etPPUStartHBlank, 12),
        (etPPUSetHBlankFlag, 13),
        (etPPUEndHBlank, 14),
        (etTimer0, 15),
        (etTimer1, 16),
        (etTimer2, 17),
        (etTimer3, 18),
    ];
    let mut i = 0;
    while i < pinned.len() {
        // PORT: a const assert cannot format the kind and ordinals into the message.
        assert!(
            pinned[i].0 as isize == pinned[i].1,
            "EventType ordinals are save-state format: a kind moved.  Append new kinds at the END of the enum."
        );
        i += 1;
    }
    // Kinds appended after the block above. Appending is safe for OLD states;
    // a NEW state carrying a kind an OLD build rejects is a downgrade, out of
    // scope.
    assert!(etSerial as isize == 19);
    assert!(etDMA as isize == 20);
    assert!(etCameraDone as isize == 21);
    assert!(etGbLycEdge as isize == 22);
    assert!(etHDMARequest as isize == 23);
    assert!(etVDMARequest as isize == 24);
    assert!(etLdmGlitch as isize == 25);
    assert!(etFifoARequest as isize == 26);
    assert!(etFifoBRequest as isize == 27);
    assert!(etUndefMode as isize == 28);
    assert!(etIrqWindowOpen as isize == 29);
    assert!(etIrqWindowClose as isize == 30);
    assert!(etFifoWindow as isize == 31);
    assert!(etKeypadIrq as isize == 32);
    assert!(
        EventType::ALL[EventType::COUNT - 1] as isize == 32,
        "an EventType was appended without pinning its ordinal here"
    );

    // Every other enum whose ordinal (or `set` bit position) reaches a state
    // file. Append only.
    assert!(
        gba::stEEPROM as isize == 0
            && gba::stSRAM as isize == 1
            && gba::stFLASH as isize == 2
            && gba::stFLASH512 as isize == 3
            && gba::stFLASH1M as isize == 4,
        "StorageType ordinals are save-state format (flash_type, storage tags)"
    );
    // stNone (chipless cart) is never a flash_type; its storage tag is 3
    assert!(gba::stNone as isize == 5);
    assert!(
        gba::StorageType::ALL[gba::StorageType::COUNT - 1] as isize == 5,
        "a StorageType was appended without pinning it here"
    );

    assert!(
        gba::fsReady as isize == 0
            && gba::fsCmd1 as isize == 1
            && gba::fsCmd2 as isize == 2
            && gba::fsIdentification as isize == 3
            && gba::fsPrepareWrite as isize == 4
            && gba::fsPrepareErase as isize == 5
            && gba::fsSetBank as isize == 6,
        "FlashStateFlag bit positions are save-state format (set[FlashStateFlag] is cast to a u8)"
    );
    assert!(
        gba::FlashStateFlag::ALL[gba::FlashStateFlag::COUNT - 1] as isize == 6,
        "a FlashStateFlag was appended without pinning it here"
    );

    assert!(
        gba::esReady as isize == 0
            && gba::esRead as isize == 1
            && gba::esReadIgnore as isize == 2
            && gba::esWrite as isize == 3
            && gba::esAddress as isize == 4
            && gba::esWriteFinalBit as isize == 5
            && gba::esLockAddress as isize == 6,
        "EepromStateFlag bit positions are save-state format (set[...] cast to u16)"
    );
    assert!(
        gba::EepromStateFlag::ALL[gba::EepromStateFlag::COUNT - 1] as isize == 12,
        "an EepromStateFlag was appended without pinning it here"
    );

    assert!(
        gba::eeprom4k as isize == 0 && gba::eeprom64k as isize == 1,
        "EepromSize ordinals are save-state format"
    );

    assert!(
        gba::rtcWaiting as isize == 0
            && gba::rtcCommand as isize == 1
            && gba::rtcReading as isize == 2
            && gba::rtcWriting as isize == 3
            && gba::rtcDone as isize == 4,
        "RtcState ordinals are save-state format"
    );
    assert!(
        gba::RtcState::ALL[gba::RtcState::COUNT - 1] as isize == 4,
        "an RtcState was appended without pinning it here"
    );

    // The scheduler refuses a state carrying more pending events than it can
    // hold, so this constant is a compatibility floor and not just a capacity.
    assert!(MAX_EVENTS >= 64, "MAX_EVENTS is a save-state floor: lowering it refuses existing states");

    // The event-deadline guard (scheduler.load_from) is the same kind of floor:
    // lowering either constant refuses states that already exist.
    assert!(
        MAX_EVENT_HORIZON >= (1u32 << 27) as CycleCount,
        "MAX_EVENT_HORIZON is a save-state floor: the longest thing this emulator books is a GBA timer at prescaler 1024 over a full 16-bit period, 67.1M cycles, and the guard must stay above it"
    );
    assert!(
        MAX_EVENT_OVERDUE >= (1u32 << 20) as CycleCount,
        "MAX_EVENT_OVERDUE is a save-state floor: call_current drains due events lazily, so a state may carry one slightly in the past"
    );
};

const fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

// 2. Header layout constants. Changing one breaks the DETECTION of old
// states: parse_state_payload would report "not a dingbat save state".
const _: () = {
    assert!(bytes_eq(STATE_MAGIC, b"DGBSTATE"));
    assert!(STATE_HEADER_SIZE == 32);
    assert!(STATE_FLAG_THUMBNAIL == 0x0001u16);
    // The whole-ROM trailer: bit and length are what every build since reads.
    assert!(STATE_FLAG_WHOLE_ROM == 0x0002u16);
    assert!(WHOLE_ROM_TRAILER_LEN == 8);
    assert!(ckGBA as isize == 0 && ckGB as isize == 1);
};

/// The legacy container -> payload revision table is derived from history and
/// can never change; pinning it makes an edit to legacy_payload_version fail.
// PORT: Nim checks this at compile time (`static:`); legacy_payload_version is
// not a const fn here, so main checks it first and a change fails the run.
fn check_legacy_table() {
    const legacy: [(u32, u32, u32); 6] = [
        //  container, GBA rev, GB rev
        (1, 1, 1),
        (2, 2, 1),
        (3, 3, 1),
        (4, 3, 2),
        (5, 4, 2),
        (6, 4, 3),
    ];
    for (container, gba_rev, gb_rev) in legacy {
        assert!(legacy_payload_version(ckGBA, container) == gba_rev);
        assert!(legacy_payload_version(ckGB, container) == gb_rev);
    }
}

// ---------------------------------------------------------------------------
// 3. The corpus.
// ---------------------------------------------------------------------------

const ROM_DIR: &str = "tests/roms";
const CORPUS_DIR: &str = "tests/states";
// Corpus ROMs and the frames to run first (far enough in that the
// subsystems have state worth serializing).
const GBA_ROMS: [(&str, isize); 2] = [("inputrec.gba", 30), ("linktest.gba", 30)];
const GB_ROMS: [(&str, isize); 2] = [("gbhdmatest.gbc", 30), ("gblinktest.gb", 30)];

fn rom_path(rom: &str) -> String {
    Path::new(ROM_DIR).join(rom).to_string_lossy().into_owned()
}

fn corpus_name(rom: &str, version: u32) -> String {
    format!("{}.v{}.state", rom, version)
}

fn new_gba_for(rom: &str) -> Box<Gba> {
    let mut result = gba::new_gba("", &rom_path(rom), false, true, false).expect("new_gba");
    gba::post_init(&mut result).expect("post_init");
    result
}

fn new_gb_for(rom: &str) -> Box<Gb> {
    let mut result = gb::new_gb("", &rom_path(rom), true, false, false, false).expect("new_gb");
    gb::post_init(&mut result);
    result
}

/// Regenerate the reference states at the CURRENT format version. Only ever
/// run deliberately, and never as a way to make a red test go green — read
/// the header of tests/savestate_compat_test.nim first. `only` = "gba" /
/// "gb" limits it to one core; `suffix` names a later shape within the
/// container (`-<suffix>`), so existing entries are never overwritten.
fn write_corpus(only: &str, suffix: &str) {
    std::fs::create_dir_all(CORPUS_DIR).unwrap();
    let name_of = |rom: &str| -> String {
        if suffix.len() == 0 {
            corpus_name(rom, STATE_VERSION)
        } else {
            format!("{}.v{}-{}.state", rom, STATE_VERSION, suffix)
        }
    };
    if only == "" || only == "gba" {
        for (rom, frames) in GBA_ROMS {
            let mut emu = new_gba_for(rom);
            for _ in 0..frames {
                gba::step_frame(&mut emu);
            }
            let path = Path::new(CORPUS_DIR).join(name_of(rom));
            std::fs::write(&path, pack_state(&gba::state_bytes(&mut emu, true))).unwrap();
            println!("wrote {}", path.display());
        }
    }
    if only == "" || only == "gb" {
        for (rom, frames) in GB_ROMS {
            let mut emu = new_gb_for(rom);
            for _ in 0..frames {
                gb::step_frame(&mut emu);
            }
            let path = Path::new(CORPUS_DIR).join(name_of(rom));
            std::fs::write(&path, pack_state(&gb::state_bytes(&mut emu, true))).unwrap();
            println!("wrote {}", path.display());
        }
    }
}

fn file_version(data: &[u8]) -> u32 {
    let mut r = Reader { buf: data.to_vec(), pos: STATE_MAGIC.len() as isize };
    r.read_u32().expect("read_u32")
}

fn file_core(data: &[u8]) -> u8 {
    data[12]
}

/// The rom_checksum / rom_size pair a state image carries (header offsets
/// 16 and 20).
fn rom_identity(data: &[u8]) -> (u32, u32) {
    let mut r = Reader { buf: data.to_vec(), pos: 16 };
    let checksum = r.read_u32().expect("read_u32");
    let size = r.read_u32().expect("read_u32");
    (checksum, size)
}

/// Nim's `$` of a `set[uint8]`.
fn set_str(s: &BTreeSet<u8>) -> String {
    let parts: Vec<String> = s.iter().map(|x| x.to_string()).collect();
    format!("{{{}}}", parts.join(", "))
}

fn run_corpus() {
    println!("corpus: reference states from older builds still load");
    if !Path::new(CORPUS_DIR).is_dir() {
        check(false, "corpus directory exists", &format!("{} is missing", CORPUS_DIR));
        return;
    }
    let mut entries: Vec<String> = Vec::new();
    for ent in std::fs::read_dir(CORPUS_DIR).unwrap().flatten() {
        let path = Path::new(CORPUS_DIR).join(ent.file_name()).to_string_lossy().into_owned();
        if ent.file_type().map(|t| t.is_file()).unwrap_or(false) && path.ends_with(".state") {
            entries.push(path);
        }
    }
    entries.sort();
    if entries.len() == 0 {
        check(
            false,
            "corpus is non-empty",
            &format!("no .state files in {} — regenerate with --write-corpus", CORPUS_DIR),
        );
        return;
    }
    let mut revs_seen: [BTreeSet<u8>; 3] = Default::default();
    let mut whole_rom_seen = 0;
    let mut regreyed = 0;
    for path in &entries {
        // <rom-with-extension>.v<N>[-<what>].state, N = the CONTAINER version in
        // the header; `-<what>` names a later shape within one container
        // (`-wholerom`: the whole-ROM trailer)
        let base = Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
        let parts: Vec<&str> = base.split('.').collect();
        if parts.len() < 3 {
            check(false, "corpus filename is <rom>.v<N>.state", &base);
            continue;
        }
        let rom = parts[0..parts.len() - 2].join(".");
        let data = std::fs::read(path).unwrap();
        let ver = file_version(&data);
        let core = if file_core(&data) == ckGBA as u8 { ckGBA } else { ckGB };
        let want_rev = if ver >= 7 { data[13] as u32 } else { legacy_payload_version(core, ver) };
        let label = format!(
            "{} (container v{}, {} rev {})",
            base,
            ver,
            if core == ckGBA { "GBA" } else { "GB" },
            want_rev
        );
        if !Path::new(&rom_path(&rom)).is_file() {
            check(false, &label, &format!("ROM {} is missing from {}", rom, ROM_DIR));
            continue;
        }
        revs_seen[core as usize].insert(want_rev as u8);
        if parse_state_whole_rom(&data).kind == wrPresent {
            whole_rom_seen += 1;
        }
        // The revision the reader derives is the whole basis for the migration it
        // then applies, so assert it rather than only that the load worked.
        let mut got_rev = 0u32;
        let mut ok = false;
        if core == ckGBA {
            let mut emu = new_gba_for(&rom);
            // parse_state_image is the door load_state_bytes goes through, so the
            // test sees the same legacy identities a real load accepts.
            match gba::parse_state_image(&mut emu, &data, &base) {
                Ok(p) => got_rev = p.rev,
                Err(_) => {} // reported by the load below
            }
            ok = gba::load_state_bytes(&mut emu, &data);
            // Loading is not enough: a migration that leaves the machine wedged still
            // "loads". Run real frames through the restored state.
            if ok {
                for _ in 0..60 {
                    gba::step_frame(&mut emu);
                }
            }
        } else {
            let mut emu = new_gb_for(&rom);
            match gb::parse_state_image(&mut emu, &data, &base) {
                Ok(p) => got_rev = p.rev,
                Err(_) => {}
            }
            ok = gb::load_state_bytes(&mut emu, &data);
            // The DMG shades were amber before they were greys (gb.nim DMG_COLORS):
            // an old black-and-white state comes back in the greys, palette RAM and
            // the picture it was taken on alike.
            if ok && !emu.cgb_enabled {
                let mut words: Vec<u16> = Vec::new();
                for bank in [&emu.ppu.pram, &emu.ppu.obj_pram] {
                    for i in 0..bank.len() / 2 {
                        words.push((bank[2 * i] as u16) | ((bank[2 * i + 1] as u16) << 8));
                    }
                }
                check(
                    words.iter().all(|&it| gb::dmg_shade(it) >= 0)
                        && emu.ppu.framebuffer.iter().all(|&it| gb::dmg_shade(it) >= 0),
                    &format!("{} in the grey DMG shades", label),
                    "palette RAM or the picture still holds a colour outside DMG_COLORS",
                );
                regreyed += 1;
            }
            if ok {
                for _ in 0..60 {
                    gb::step_frame(&mut emu);
                }
            }
        }
        check(
            ok,
            &label,
            if ok {
                ""
            } else {
                "this state no longer loads (or wedges after loading). If the format change was deliberate, see the header of tests/savestate_compat_test.nim before touching this file."
            },
        );
        if got_rev != 0 {
            check(
                got_rev == want_rev,
                &format!("{} revision derivation", label),
                &format!("reader said rev {}, history says {}", got_rev, want_rev),
            );
        }
    }
    // A corpus that has quietly lost its old entries passes vacuously, so state
    // the coverage the migrations are supposed to have.
    let gba_seen = &revs_seen[ckGBA as usize];
    let gb_seen = &revs_seen[ckGB as usize];
    check(
        BTreeSet::from([3u8, 4]).is_subset(gba_seen),
        "corpus covers GBA payload revisions 3 and 4",
        &format!("GBA revisions present: {}", set_str(gba_seen)),
    );
    check(
        BTreeSet::from([8u8, 9]).is_subset(gba_seen),
        "corpus covers GBA payload revisions 8 and 9 (the in-flight section)",
        &format!("GBA revisions present: {}", set_str(gba_seen)),
    );
    check(
        BTreeSet::from([1u8, 2, 3, 5, 6]).is_subset(gb_seen),
        "corpus covers GB payload revisions 1, 2, 3, 5 and 6",
        &format!("GB revisions present: {}", set_str(gb_seen)),
    );
    check(whole_rom_seen > 0, "corpus has a state with the whole-ROM trailer", "");
    check(regreyed > 0, "corpus has a black-and-white GB state for the grey shades", "");
}

/// A state taken by THIS build must load in THIS build; separates "the
/// format moved" from "the serializer is broken".
fn run_roundtrip() {
    println!("round-trip: this build reads its own states");
    for (rom, frames) in GBA_ROMS {
        let mut emu = new_gba_for(rom);
        for _ in 0..frames {
            gba::step_frame(&mut emu);
        }
        let bytes = gba::state_bytes(&mut emu, true);
        check(gba::load_state_bytes(&mut emu, &bytes), &format!("GBA {}", rom), "");
        let t = parse_state_thumbnail(&bytes);
        let (tw, th, px) = (t.w, t.h, t.pixels);
        check(
            tw > 0 && th > 0 && px.len() as isize == tw * th * 2,
            &format!("GBA {} thumbnail trailer", rom),
            "",
        );
        // The loader refuses a GBA state with no pending PPU event (step_frame's
        // `while ppu.frame == 0` would never end), and one with two links of the
        // chain or an H-blank flag without its end of H-blank; assert every
        // writer makes exactly one chain.
        let mut links = 0;
        let mut flags = 0;
        let mut ends = 0;
        for ev in emu.scheduler.events() {
            match ev.kind {
                etPPUStartLine | etPPUStartHBlank => links += 1,
                etPPUEndHBlank => {
                    links += 1;
                    ends += 1;
                }
                etPPUSetHBlankFlag => flags += 1,
                _ => {}
            }
        }
        check(
            links == 1 && flags <= ends,
            &format!("GBA {} carries one PPU event chain at a frame boundary", rom),
            &format!("got {} links, {} flag events", links, flags),
        );
    }
    for (rom, frames) in GB_ROMS {
        let mut emu = new_gb_for(rom);
        for _ in 0..frames {
            gb::step_frame(&mut emu);
        }
        let bytes = gb::state_bytes(&mut emu, true);
        check(gb::load_state_bytes(&mut emu, &bytes), &format!("GB {}", rom), "");
        let t = parse_state_thumbnail(&bytes);
        let (tw, th, px) = (t.w, t.h, t.pixels);
        check(
            tw > 0 && th > 0 && px.len() as isize == tw * th * 2,
            &format!("GB {} thumbnail trailer", rom),
            "",
        );
        // The GB rev 2 -> 3 migration defaults dots_since_frame to 0, legitimate
        // only because the counter resets at every frame push and states are
        // written at frame boundaries. Assert the premise.
        check(
            emu.ppu.dots_since_frame >= 0 && emu.ppu.dots_since_frame < 456,
            &format!("GB {} dots_since_frame is ~0 at a frame boundary", rom),
            &format!("got {}", emu.ppu.dots_since_frame),
        );
        // The loader REFUSES a state whose PPU is in mode 2 or 3 (the per-line
        // render scratch is not in the format; see load_ppu_state). Legitimate
        // only while no writer produces one, so assert the premise.
        check(
            (emu.ppu.lcd_status & 3) < 2,
            &format!("GB {} is in mode 0/1 at a frame boundary (the loader refuses 2 and 3)", rom),
            &format!("got mode {} at ly {}", emu.ppu.lcd_status & 3, emu.ppu.ly),
        );
        // The other pair the loader refuses: a vblank LINE in a non-vblank MODE.
        // With the LCD on a boundary is LY 144 mode 1; with it off, LY 0 mode 0.
        check(
            (emu.ppu.ly as isize) < 144 || (emu.ppu.lcd_status & 3) == 1,
            &format!("GB {} is in mode 1 on a vblank line at a frame boundary", rom),
            &format!("got mode {} at ly {}", emu.ppu.lcd_status & 3, emu.ppu.ly),
        );
    }
}

// 3b. ROM identity is a property of the ROM FILE, not of the buffer (see the
// Nim file for the history: 2dfd27e re-identified every cart under 1 MB).

/// A copy of a state image with the header's rom_checksum (offset 16)
/// replaced. Nothing else in the header covers it — payload_hash is over the
/// payload — so this is exactly the image an older build would have written.
fn with_checksum(img: &[u8], v: u32) -> Vec<u8> {
    let mut result = img.to_vec();
    for i in 0..=3 {
        result[16 + i] = (v >> (8 * i)) as u8;
    }
    result
}

fn run_rom_identity() {
    println!("ROM identity: the ROM file, not the buffer we allocate for it");
    const rom: &str = GBA_ROMS[0].0; // inputrec.gba, 56 bytes
    let file = std::fs::read(rom_path(rom)).unwrap();
    let n = file.len();
    check(
        n > 0 && (n & (n - 1)) != 0,
        &format!("fixture {} has a non-power-of-two length", rom),
        &format!("got {} bytes — pick a ROM that is padded when it is loaded", n),
    );

    let mut emu = new_gba_for(rom);
    for _ in 0..30 {
        gba::step_frame(&mut emu);
    }
    check(
        emu.cartridge.rom.len() > n && emu.cartridge.rom_size == n as isize,
        "fixture is loaded into a padded buffer",
        &format!("buffer {}, file {}", emu.cartridge.rom.len(), n),
    );

    // (a) the identity is the hash of the file's own bytes, capped at 1 MB.
    let (sum, size) = rom_identity(&gba::state_bytes(&mut emu, false));
    check(sum == fnv1a(&file[0..n.min(0x100000)]), "identity is fnv1a over the ROM file (first 1 MB)", "");
    check(size == 0x02000000u32, "rom_size field is still the fixed tag", "");

    // (b) no byte of the padding may reach the identity: scribbling on the pad
    // stands in for the next change to how the buffer is sized or filled.
    let taken_before = gba::state_bytes(&mut emu, false);
    for i in n..emu.cartridge.rom.len() {
        emu.cartridge.rom[i] = 0xA5u8;
    }
    check(
        rom_identity(&gba::state_bytes(&mut emu, false)).0 == sum,
        "buffer padding is not part of the identity",
        "",
    );
    check(
        gba::load_state_bytes(&mut emu, &taken_before),
        "a state survives a change to the buffer's size/padding",
        "",
    );

    // (c) the two identities older builds computed for this cart, written as
    // the historical expressions rather than fetched from the code under test.
    let mut fresh = new_gba_for(rom);
    for _ in 0..30 {
        gba::step_frame(&mut fresh);
    }
    let img = gba::state_bytes(&mut fresh, false);
    // 2dfd27e .. today: the whole next_pow2 buffer, zero past the file, 32 KB
    // floor. Spelled out rather than read off cartridge.rom.len, because the
    // allocation rule is what may move underneath this test.
    let mut legacy_pad = 0x8000usize;
    while legacy_pad < n {
        legacy_pad = legacy_pad << 1;
    }
    let mut legacy_buf = vec![0u8; legacy_pad.min(0x100000)];
    for i in 0..n.min(legacy_buf.len()) {
        legacy_buf[i] = file[i];
    }
    let legacy_pow2 = fnv1a(&legacy_buf);
    // Pinned literals: the reconstruction above and the code under test could
    // still be "corrected" together in one edit; a hand-computed constant
    // cannot move with them (historical rule: 0x8000 floor, zero-filled).
    const pinned: [(&str, u32); 9] = [
        ("inputrec.gba", 0x0E29A8EBu32),
        ("rumbletest.gba", 0xA80EEEA7u32),
        ("attachtest.gba", 0x1F8CDD74u32),
        ("linktest.gba", 0x1F7AB09Fu32),
        ("linkskew.gba", 0xCE5B56E1u32),
        ("normlinktest.gba", 0xDA35CE65u32),
        ("norm32linktest.gba", 0xC7241AF7u32),
        ("speclinkbench.gba", 0xC2EC95B1u32),
        ("speclinkdep.gba", 0xC0DB6CBDu32),
    ];
    let base = Path::new(rom).file_name().unwrap().to_string_lossy().into_owned();
    if let Some(&(_, want)) = pinned.iter().find(|(k, _)| *k == base) {
        check(
            legacy_pow2 == want,
            &format!("legacy identity for {} matches its pinned value", base),
            &format!("got 0x{:08X}, pinned 0x{:08X}", legacy_pow2, want),
        );
    }
    // before 2dfd27e: 32 MB pre-filled with the open-bus address pattern, the
    // file over the front, [file, next_pow2) re-zeroed (only when the file was
    // not already a power of two).
    let mut old_buf = vec![0u8; 0x100000];
    for a in 0..old_buf.len() {
        let oob = 0xFFFFu32 & ((a as u32) >> 1);
        old_buf[a] = (oob >> (8 * (a & 1))) as u8;
    }
    for i in 0..n {
        old_buf[i] = file[i];
    }
    let mut pw = 1usize;
    while pw < n {
        pw = pw << 1;
    }
    if pw != n {
        for i in n..pw {
            old_buf[i] = 0u8;
        }
    }
    let legacy_openbus = fnv1a(&old_buf);

    check(
        legacy_pow2 != sum && legacy_openbus != sum && legacy_pow2 != legacy_openbus,
        "the three identities really are three different values",
        &format!("current {}, pow2 {}, open-bus {}", sum, legacy_pow2, legacy_openbus),
    );
    check(
        gba::load_state_bytes(&mut fresh, &with_checksum(&img, legacy_pow2)),
        "a state written between 2dfd27e and this fix still loads",
        "",
    );
    check(
        gba::load_state_bytes(&mut fresh, &with_checksum(&img, legacy_openbus)),
        "a state written before 2dfd27e still loads",
        "",
    );
    check(
        !gba::load_state_bytes(&mut fresh, &with_checksum(&img, legacy_pow2 ^ 0x5A5A5A5Au32)),
        "an identity belonging to no revision of this cart is still refused",
        "",
    );

    // (d) >= 1 MB: the cap means the hashed window is all file either way, so
    // these carts never moved. 1 MB exactly is the interesting one — it is the
    // Classic NES size, where the buffer is four mirrored copies.
    let big_path = std::env::temp_dir().join("dingbat_identity_1mb.gba");
    let mut big = vec![0u8; 0x100000];
    for i in 0..big.len() {
        big[i] = ((i * 31 + (i >> 7) * 17 + 3) & 0xFF) as u8;
    }
    for i in 0..n {
        big[i] = file[i]; // keep a plausible cart header
    }
    std::fs::write(&big_path, &big).unwrap();
    let _rm = RemoveOnDrop(vec![big_path.clone()]);
    let mut bigemu = gba::new_gba("", &big_path.to_string_lossy(), false, true, false).expect("new_gba");
    gba::post_init(&mut bigemu).expect("post_init");
    check(
        bigemu.cartridge.rom.len() == 0x400000 && bigemu.cartridge.rom_size == 0x100000,
        "1 MB cart is loaded 4x mirrored into a 4 MB buffer",
        &format!("buffer {}", bigemu.cartridge.rom.len()),
    );
    let big_sum = rom_identity(&gba::state_bytes(&mut bigemu, false)).0;
    check(
        big_sum == fnv1a(&bigemu.cartridge.rom[0..0x100000]),
        "1 MB cart's identity is unchanged by this fix (old expression agrees)",
        "",
    );
    check(big_sum == fnv1a(&big[0..0x100000]), "1 MB cart's identity is the file", "");
}

// 3c. A cart is its WHOLE file. Every GBA state this build writes also
// carries a whole-ROM trailer (STATE_FLAG_WHOLE_ROM), enforced when present;
// a state without the trailer is judged by the header alone, as before.

/// The image as a build before the trailer wrote it: the trailer (always
/// last) gone and its flag clear.
fn whole_rom_less(img: &[u8]) -> Vec<u8> {
    let t = parse_state_whole_rom(img);
    assert!(t.kind == wrPresent);
    let mut result = img[0..img.len() - 4 - WHOLE_ROM_TRAILER_LEN as usize].to_vec();
    result[14] = result[14] & !(STATE_FLAG_WHOLE_ROM as u8);
    result
}

/// A `size`-byte cart: inputrec.gba's code at the front, a fixed pattern
/// after it, and byte `poke` (if any) flipped. (Nim default: poke = -1.)
fn big_gba_rom(name: &str, size: usize, poke: isize) -> PathBuf {
    let code = std::fs::read(rom_path(GBA_ROMS[0].0)).unwrap();
    let mut rom = vec![0u8; size];
    for i in 0..size {
        rom[i] = ((i * 31 + (i >> 7) * 17 + 3) & 0xFF) as u8;
    }
    for i in 0..code.len() {
        rom[i] = code[i];
    }
    if poke >= 0 {
        rom[poke as usize] = rom[poke as usize] ^ 0x5Au8;
    }
    let result = std::env::temp_dir().join(format!("dingbat_wholerom_{}.gba", name));
    std::fs::write(&result, &rom).unwrap();
    result
}

fn run_whole_rom() {
    println!("whole-ROM identity: a cart that differs only past 1 MB is another cart");
    const MB: usize = 0x100000;
    let path_a = big_gba_rom("a", 2 * MB, -1);
    let path_a2 = big_gba_rom("a2", 2 * MB, (MB + 0x1234) as isize); // a hack
    let path_a3 = big_gba_rom("a3", MB + MB / 2, -1); // a's prefix
    let _rm = RemoveOnDrop(vec![path_a.clone(), path_a2.clone(), path_a3.clone()]);
    let boot = |p: &Path| -> Box<Gba> {
        let mut result = gba::new_gba("", &p.to_string_lossy(), false, true, false).expect("new_gba");
        gba::post_init(&mut result).expect("post_init");
        for _ in 0..30 {
            gba::step_frame(&mut result);
        }
        result
    };
    let mut a = boot(&path_a);
    let mut a2 = boot(&path_a2);
    let mut a3 = boot(&path_a3);

    // The identities, cached at load, are the file's bytes.
    let file_a = std::fs::read(&path_a).unwrap();
    check(
        a.cartridge.rom_identity == fnv1a(&file_a[0..MB]) && a.cartridge.rom_identity_whole == fnv1a(&file_a),
        "the 1 MB and whole-file identities are hashes of the file",
        "",
    );
    check(
        a.cartridge.rom_identity_whole != a2.cartridge.rom_identity_whole
            && a.cartridge.rom_identity == a2.cartridge.rom_identity,
        "the hack has its own whole-ROM identity and the same 1 MB one",
        "",
    );

    let plain = gba::state_bytes(&mut a, false);
    let thumbed = gba::state_bytes(&mut a, true);
    // The premise: the header cannot tell the two carts apart.
    check(
        rom_identity(&plain) == rom_identity(&gba::state_bytes(&mut a2, false)),
        "the header's ROM identity is the same for both carts",
        "",
    );
    check(
        parse_state_whole_rom(&plain).kind == wrPresent && parse_state_whole_rom(&thumbed).kind == wrPresent,
        "every GBA state carries the whole-ROM trailer",
        "",
    );
    let t = parse_state_thumbnail(&thumbed);
    let (tw, th, px) = (t.w, t.h, t.pixels);
    check(
        tw > 0 && th > 0 && px.len() as isize == tw * th * 2,
        "the thumbnail trailer still comes first, where older readers look",
        "",
    );

    check(
        gba::load_state_bytes(&mut a, &plain) && gba::load_state_bytes(&mut a, &thumbed),
        "the cart loads its own states",
        "",
    );
    // PORT: state_is_for returns Result (Nim raises on a malformed image); an
    // Err is unreachable for these images and counts as not claimed.
    check(gba::state_is_for(&mut a, &plain).unwrap_or(false), "and claims them", "");
    for (img, what) in [(&plain, "state"), (&thumbed, "thumbnail state")] {
        for (emu, who) in [(&mut a2, "the hack"), (&mut a3, "a cart with a's first 1 MB, shorter")] {
            let before = gba::state_payload(emu);
            let ok = gba::load_state_bytes(emu, img);
            check(
                !ok && last_state_reject_kind() == srkWrongRom,
                &format!("{} refuses a's {} as another game's", who, what),
                &format!("loaded {}, kind {:?}", ok, last_state_reject_kind()),
            );
            check(gba::state_payload(emu) == before, &format!("{} is untouched", who), "");
            check(
                !gba::state_is_for(emu, img).unwrap_or(false),
                &format!("{} does not claim a's {}", who, what),
                "",
            );
        }
    }

    // A state from before the trailer: the header decides, as it always did.
    let old_plain = whole_rom_less(&plain);
    let old_thumbed = whole_rom_less(&thumbed);
    check(
        gba::load_state_bytes(&mut a, &old_plain) && gba::load_state_bytes(&mut a, &old_thumbed),
        "an older build's state (no trailer) loads",
        "",
    );
    check(
        gba::load_state_bytes(&mut a2, &old_plain),
        "and, having only the 1 MB identity, loads in the hack too (as before)",
        "",
    );
    check(
        parse_state_thumbnail(&old_thumbed).pixels == px,
        "the thumbnail reads the same without the whole-ROM trailer",
        "",
    );

    // What a reader that knows no whole-ROM trailer (every build before this
    // one) does with the new image: the same header checks, the flags ignored,
    // bytes past the payload ignored. It gets the same payload out.
    for img in [&plain, &thumbed] {
        let mut got: Vec<u8> = Vec::new();
        match parse_state_payload(img, ckGBA, a.cartridge.rom_identity, 0x02000000u32, "state data", &[], WholeRom::default()) {
            Ok(p) => got = p.payload,
            Err(_) => {}
        }
        let old = parse_state_payload(
            &whole_rom_less(img),
            ckGBA,
            a.cartridge.rom_identity,
            0x02000000u32,
            "state data",
            &[],
            WholeRom::default(),
        )
        .expect("parse_state_payload")
        .payload;
        check(got.len() > 0 && got == old, "a reader without the trailer takes the new image's payload", "");
    }

    // A flagged trailer that is cut off is a short file, not an anonymous state.
    check(
        !gba::load_state_bytes(&mut a, &plain[0..plain.len() - 4]) && last_state_reject_kind() == srkTruncated,
        "a state whose whole-ROM trailer is cut off is refused as truncated",
        "",
    );
    // Wild lengths (a stranger's file) are a short file too, never a crash.
    let mut wild = plain.clone();
    for i in 0..=3 {
        wild[plain.len() - 12 + i] = 0xFF;
    }
    let mut wild_thumb = thumbed.clone();
    let thumb_len_at = STATE_HEADER_SIZE as usize
        + {
            let mut r = Reader { buf: thumbed.clone(), pos: 24 };
            r.read_u32().expect("read_u32") as usize
        }
        + 4;
    for i in 0..=3 {
        wild_thumb[thumb_len_at + i] = 0xF0;
    }
    for (img, what) in [(&wild, "whole-ROM"), (&wild_thumb, "thumbnail")] {
        check(
            !gba::load_state_bytes(&mut a, img) && last_state_reject_kind() == srkTruncated,
            &format!("a {} trailer length past the end is refused as truncated", what),
            "",
        );
        check(gba::state_is_for(&mut a, img).unwrap_or(false), "and the header still names the cart", "");
    }
    // A later build may lengthen the trailer: the first 8 bytes still decide.
    let mut longer = plain[0..plain.len() - 12].to_vec();
    let mut w = Writer::default();
    w.write_u32(12);
    w.write_u32(a.cartridge.rom_identity_whole);
    w.write_u32(a.cartridge.rom_size as u32);
    w.write_u32(0xDEADBEEFu32);
    longer.extend_from_slice(&w.buf);
    check(
        gba::load_state_bytes(&mut a, &longer) && !gba::load_state_bytes(&mut a2, &longer),
        "a longer trailer from a later build is read by its first 8 bytes",
        "",
    );

    // A cheat patches the ROM buffer; the identities were taken at load.
    a.cartridge.rom[MB + 0x1234] = a.cartridge.rom[MB + 0x1234] ^ 0xFFu8;
    let patched_hash = parse_state_whole_rom(&gba::state_bytes(&mut a, false)).rom.hash;
    check(
        patched_hash == a.cartridge.rom_identity_whole && gba::load_state_bytes(&mut a, &plain),
        "a patched ROM buffer does not re-identify the cart",
        "",
    );

    // A cart of 1 MB or less: both identities are the same hash.
    let small = new_gba_for(GBA_ROMS[0].0);
    check(
        small.cartridge.rom_identity_whole == small.cartridge.rom_identity,
        "under 1 MB the whole-ROM identity is the header's",
        "",
    );

    // GB never had the limit: its header hashes the whole file and carries
    // its real length, so it writes no trailer.
    let mut gb_rom = vec![0u8; 2 * MB];
    for i in 0..gb_rom.len() {
        gb_rom[i] = ((i * 37 + 11) & 0xFF) as u8;
    }
    gb_rom[0x0147] = 0x19; // MBC5
    gb_rom[0x0148] = 0x06; // 2 MB
    gb_rom[0x0149] = 0;
    let gb_a = std::env::temp_dir().join("dingbat_wholerom_a.gb");
    let gb_a2 = std::env::temp_dir().join("dingbat_wholerom_a2.gb");
    std::fs::write(&gb_a, &gb_rom).unwrap();
    gb_rom[MB + 0x1234] = gb_rom[MB + 0x1234] ^ 0x5Au8;
    std::fs::write(&gb_a2, &gb_rom).unwrap();
    let _rm_gb = RemoveOnDrop(vec![gb_a.clone(), gb_a2.clone()]);
    let mut g = gb::new_gb("", &gb_a.to_string_lossy(), true, false, false, false).expect("new_gb");
    gb::post_init(&mut g);
    for _ in 0..30 {
        gb::step_frame(&mut g);
    }
    let mut g2 = gb::new_gb("", &gb_a2.to_string_lossy(), true, false, false, false).expect("new_gb");
    gb::post_init(&mut g2);
    let gimg = gb::state_bytes(&mut g, true);
    check(parse_state_whole_rom(&gimg).kind == wrAbsent, "a GB state has no trailer", "");
    check(
        gb::load_state_bytes(&mut g, &gimg)
            && !gb::load_state_bytes(&mut g2, &gimg)
            && last_state_reject_kind() == srkWrongRom,
        "a GB cart differing past 1 MB already refuses by the header",
        "",
    );
}

/// storage_kind_tag is private, so the tests read the object's shape.
fn storage_shape(emu: &Gba) -> &'static str {
    if emu.storage.is_eeprom() {
        "eeprom"
    } else if emu.storage.is_flash() {
        "flash"
    } else if emu.storage.is_pending() {
        "pending"
    } else if emu.storage.is_no_backup() {
        "none"
    } else {
        "sram"
    }
}

/// Nim's `$` of a StorageType.
fn storage_type_str(t: gba::StorageType) -> String {
    format!("{:?}", t)
}

/// Every corpus state comes from a cart with no backup chip and, on the GB
/// side, a plain 32 KB ROM with no mapper, so the Flash/EEPROM and mapper
/// save/load branches would otherwise never run in CI: synthesise each
/// shape, take a state, put it back.
fn run_cart_shapes() {
    println!("cart shapes: every storage kind and mapper round-trips a state");
    let tmp = std::env::temp_dir();

    // --- GBA: one ROM per backup type -----------------------------------------
    // find_storage_type scans the file for a marker string, so appending exactly
    // one marker selects the chip. Markers are checked in StorageType order, so
    // each ROM carries only its own.
    let base = std::fs::read(rom_path(GBA_ROMS[0].0)).unwrap();
    for (marker, want) in [
        ("SRAM_V", gba::stSRAM),
        ("EEPROM_V", gba::stEEPROM),
        ("FLASH_V", gba::stFLASH),
        ("FLASH512_V", gba::stFLASH512),
        ("FLASH1M_V", gba::stFLASH1M),
        // SRAM + one flash library: the game wants flash
        ("SRAM_V\0FLASH512_V", gba::stFLASH512),
        ("SRAM_V\0FLASH_V", gba::stFLASH),
        // EEPROM beside another library: the game's accesses choose
        // (storage/pending.nim); nothing here touches save memory, so it
        // stays undecided
        ("EEPROM_V\0SRAM_V", gba::stNone),
    ] {
        let path = tmp.join(format!("dingbat_shape_{}.gba", marker.replace('\0', "_")));
        let mut img = base.clone();
        img.extend_from_slice(marker.as_bytes());
        img.push(0);
        std::fs::write(&path, &img).unwrap();
        let _rm = RemoveOnDrop(vec![path.clone()]);
        let mut emu = gba::new_gba("", &path.to_string_lossy(), false, true, false).expect("new_gba");
        gba::post_init(&mut emu).expect("post_init");
        // storage_kind_tag is private, so assert on the object shape it encodes:
        // EEPROM and Flash are distinct ref types, SRAM is the plain base.
        let shape = storage_shape(&emu);
        let want_shape = match want {
            gba::stEEPROM => "eeprom",
            gba::stFLASH | gba::stFLASH512 | gba::stFLASH1M => "flash",
            gba::stNone => "pending",
            _ => "sram",
        };
        check(
            shape == want_shape,
            &format!("GBA {} is detected as {}", marker, want_shape),
            &format!("got {}", shape),
        );
        for _ in 0..30 {
            gba::step_frame(&mut emu);
        }
        let img = gba::state_bytes(&mut emu, false);
        check(
            gba::load_state_bytes(&mut emu, &img),
            &format!("GBA {} state round-trips", storage_type_str(want)),
            "",
        );
    }

    // --- GBA: the chip an undecided cart settles on, and states across that --
    // (storage/pending.nim). Each access goes through the storage object, as
    // the bus would send it.
    for (marker, act, want_shape) in [
        ("EEPROM_V\0SRAM_V", "eeprom-window", "eeprom"),
        ("EEPROM_V\0SRAM_V", "probe-write", "pending"),
        ("EEPROM_V\0SRAM_V", "load-then-write", "sram"),
        ("", "eeprom-window", "eeprom"),
        ("", "sram-read", "sram"),
        ("", "flash-command", "flash"),
    ] {
        let tag = if marker.len() == 0 { "none".to_string() } else { marker.replace('\0', "_") };
        let path = tmp.join(format!("dingbat_pending_{}_{}.gba", tag, act));
        let mut img = base.clone();
        img.extend_from_slice(marker.as_bytes());
        img.push(0);
        std::fs::write(&path, &img).unwrap();
        let _rm = RemoveOnDrop(vec![path.clone(), sav_of(&path)]);
        let mut emu = gba::new_gba("", &path.to_string_lossy(), false, true, false).expect("new_gba");
        gba::post_init(&mut emu).expect("post_init");
        if !emu.storage.is_pending() {
            check(false, &format!("GBA {} starts undecided", tag), &format!("got {}", storage_shape(&emu)));
            continue;
        }
        for _ in 0..5 {
            gba::step_frame(&mut emu);
        }
        let before = gba::state_bytes(&mut emu, false);
        match act {
            "eeprom-window" => {
                let _ = gba::storage_read(&mut emu, 0x0D000000u32);
            }
            "probe-write" => gba::storage_write(&mut emu, 0x0E000000u32, 0x5Au8),
            "load-then-write" => {
                for i in 0..300 {
                    let _ = gba::storage_read(&mut emu, 0x0E000000u32 + i as u32);
                }
                gba::storage_write(&mut emu, 0x0E000010u32, 0x5Au8);
            }
            "sram-read" => {
                let _ = gba::storage_read(&mut emu, 0x0E000000u32);
            }
            "flash-command" => gba::storage_write(&mut emu, 0x0E005555u32, 0xAAu8),
            _ => {}
        }
        check(
            storage_shape(&emu) == want_shape,
            &format!("GBA {}: {} settles {}", tag, act, want_shape),
            &format!("got {}", storage_shape(&emu)),
        );
        if act == "load-then-write" {
            check(
                gba::storage_read(&mut emu, 0x0E000010u32) == 0x5Au8,
                &format!("GBA {}: the write that settles SRAM lands", tag),
                "",
            );
        }
        // a state from before the choice puts the cart back undecided, and one
        // from after it settles the chip again
        let after = gba::state_bytes(&mut emu, false);
        let ok = gba::load_state_bytes(&mut emu, &before);
        check(
            ok && storage_shape(&emu) == "pending",
            &format!("GBA {}: {}: an undecided state loads after the choice", tag, act),
            &format!("got {}", storage_shape(&emu)),
        );
        let ok = gba::load_state_bytes(&mut emu, &after);
        check(
            ok && storage_shape(&emu) == want_shape,
            &format!("GBA {}: {}: the settled state loads into an undecided cart", tag, act),
            &format!("got {}", storage_shape(&emu)),
        );
    }

    // GB: one minimal 32 KB image per mapper; the header's cart type picks the
    // mapper and the RAM size byte gives it cart RAM to serialize. Nothing
    // executes.
    for (ctype, ramsz, name) in [
        (0x03u8, 0x02u8, "MBC1+RAM+BAT"),
        (0x06u8, 0x00u8, "MBC2+BAT"),
        (0x10u8, 0x02u8, "MBC3+TIMER+RAM+BAT"),
        (0x1Bu8, 0x03u8, "MBC5+RAM+BAT"),
        (0x22u8, 0x02u8, "MBC7"),
        (0xFEu8, 0x02u8, "HuC3"),
    ] {
        let path = tmp.join(format!("dingbat_shape_gb_{}.gb", name));
        let mut rom = vec![0u8; 0x8000];
        for i in 0..rom.len() {
            rom[i] = ((i * 37 + 11) & 0xFF) as u8;
        }
        rom[0x0147] = ctype;
        rom[0x0148] = 0; // 32 KB
        rom[0x0149] = ramsz;
        std::fs::write(&path, &rom).unwrap();
        let _rm = RemoveOnDrop(vec![path.clone(), sav_of(&path)]);
        let mut emu = gb::new_gb("", &path.to_string_lossy(), true, false, false, false).expect("new_gb");
        gb::post_init(&mut emu);
        for _ in 0..30 {
            gb::step_frame(&mut emu);
        }
        let img = gb::state_bytes(&mut emu, false);
        check(gb::load_state_bytes(&mut emu, &img), &format!("GB {} state round-trips", name), "");
    }
}

/// The rejection path must stay a clean refusal, never a partial apply: a
/// user who loads a state from the wrong ROM keeps playing, they do not get
/// a half-restored machine.
fn run_rejections() {
    println!("rejection: bad images are refused without disturbing the emulator");
    let mut emu = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut emu);
    }
    let good = gba::state_bytes(&mut emu, false);
    let before = gba::state_payload(&mut emu);

    let mut wrong_version = good.clone();
    wrong_version[8] = (STATE_VERSION as u8) + 1;
    check(!gba::load_state_bytes(&mut emu, &wrong_version), "future version refused", "");
    check(gba::state_payload(&mut emu) == before, "emulator untouched after version refusal", "");

    let mut wrong_rom = good.clone();
    wrong_rom[16] = good[16] ^ 0xFFu8; // rom_checksum byte 0
    check(!gba::load_state_bytes(&mut emu, &wrong_rom), "other ROM refused", "");
    check(gba::state_payload(&mut emu) == before, "emulator untouched after ROM refusal", "");

    let mut wrong_core = good.clone();
    wrong_core[12] = ckGB as u8;
    check(!gba::load_state_bytes(&mut emu, &wrong_core), "other core refused", "");

    check(!gba::load_state_bytes(&mut emu, &good[0..good.len() / 2]), "truncated refused", "");
    check(!gba::load_state_bytes(&mut emu, b"not a state at all"), "garbage refused", "");
    check(gba::state_payload(&mut emu) == before, "emulator untouched after every refusal", "");
}

/// A file is outside input: every field the core later uses as an index, a
/// shift or a divisor is refused at load, never handed on. Each value is
/// written by the real saver from a machine holding it, then offered to
/// another one, which has to refuse it and stay as it was.
fn run_hostile_fields() {
    println!("hostile fields: a state's indexes, shifts and divisors are range-checked");
    let tmp = std::env::temp_dir();
    let base_rom = std::fs::read(rom_path(GBA_ROMS[0].0)).unwrap();
    let cart = |marker: &str| -> String {
        if marker.len() == 0 {
            return rom_path(GBA_ROMS[0].0);
        }
        let result = tmp.join(format!("dingbat_hostile_{}.gba", marker));
        let mut img = base_rom.clone();
        img.extend_from_slice(marker.as_bytes());
        img.push(0);
        std::fs::write(&result, &img).unwrap();
        result.to_string_lossy().into_owned()
    };
    let offer = |marker: &str, what: &str, poke: &dyn Fn(&mut Gba)| {
        let path = cart(marker);
        let mut src = gba::new_gba("", &path, false, true, false).expect("new_gba");
        gba::post_init(&mut src).expect("post_init");
        for _ in 0..30 {
            gba::step_frame(&mut src);
        }
        poke(&mut src);
        let img = gba::state_bytes(&mut src, false);
        let mut dst = gba::new_gba("", &path, false, true, false).expect("new_gba");
        gba::post_init(&mut dst).expect("post_init");
        for _ in 0..30 {
            gba::step_frame(&mut dst);
        }
        let before = gba::state_payload(&mut dst);
        let refused = !gba::load_state_bytes(&mut dst, &img);
        check(refused && gba::state_payload(&mut dst) == before, &format!("{} is refused, emulator untouched", what), "");
    };
    offer("", "a FIFO read position past the FIFO", &|e| e.apu.dma_channels.positions[0] = 0x10000006);
    offer("", "a negative FIFO fill", &|e| e.apu.dma_channels.sizes[1] = -5);
    offer("", "a pipeline position past its two words", &|e| e.cpu.pipeline.pos = 5);
    offer("", "a square duty past PSG_DUTY", &|e| e.apu.channel2.duty = 9);
    offer("", "a sweep shift of 40", &|e| e.apu.channel1.shift = 40);
    offer("", "a frequency of 0x800 (a zero period)", &|e| e.apu.channel3.frequency = 0x800);
    offer("", "a wave bank past the wave RAM", &|e| e.apu.channel3.wave_ram_bank = 2);
    offer("", "a noise clock shift of 30", &|e| e.apu.channel4.clock_shift = 30);
    offer("", "an RTC read with no bits", &|e| {
        e.bus.gpio.rtc.state = gba::rtcReading;
        e.bus.gpio.rtc.buffer.size = 0;
    });
    offer("", "an RTC bias of 2^62 seconds", &|e| e.bus.gpio.rtc.bias = 1i64 << 62);
    offer("", "an affine reference point that overflows", &|e| e.ppu.bgref_int[0][1] = i32::MAX);
    offer("", "a second PPU event chain", &|e| e.scheduler.schedule(100, etPPUStartLine));
    offer("FLASH_V", "a second bank on a one-bank flash", &|e| e.storage.flash().bank = 1);
    offer("FLASH_V", "a bank-set pending on a one-bank flash", &|e| {
        e.storage.flash().state |= 1u32 << (gba::fsSetBank as u32)
    });
    offer("FLASH_V", "a 1 Mbit flash type over 64 KB", &|e| e.storage.flash().flash_type = gba::stFLASH1M);
    offer("EEPROM_V", "a 64 Kbit EEPROM over a 512-byte buffer", &|e| {
        e.storage.eeprom().eeprom_size = Some(gba::eeprom64k);
        e.storage.memory.resize(0x200, 0);
    });
    offer("EEPROM_V", "an EEPROM read at bit 64", &|e| e.storage.eeprom().read_bits = 64);
    for m in ["FLASH_V", "EEPROM_V"] {
        let _ = std::fs::remove_file(tmp.join(format!("dingbat_hostile_{}.gba", m)));
        let _ = std::fs::remove_file(tmp.join(format!("dingbat_hostile_{}.sav", m)));
    }

    // The scheduler drops an event rather than write past its buffer (only a
    // corrupt state could fill it)
    let mut s = new_scheduler();
    for i in 0..MAX_EVENTS as isize + 8 {
        s.schedule(1000 + i, etPPUStartLine);
    }
    check(
        s.events().count() == MAX_EVENTS,
        "a full scheduler drops an event instead of overrunning its buffer",
        "",
    );
}

/// pack_state is how every stored state is written (.state files, the
/// web's IndexedDB and Drive, iOS): header readable as is, body deflated.
fn run_packed() {
    println!("packed: stored states are deflated, and read back the same");
    let mut emu = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut emu);
    }
    let plain = gba::state_bytes(&mut emu, true);
    let packed = pack_state(&plain);
    check(is_packed_state(&packed) && !is_packed_state(&plain), "flag marks the packed image", "");
    check(
        packed.len() * 4 < plain.len(),
        "a GBA state packs to under a quarter",
        &format!("{} -> {}", plain.len(), packed.len()),
    );
    check(
        packed[0..14] == plain[0..14] && packed[16..32] == plain[16..32],
        "magic, version, core, revision, ROM identity and payload length stay readable in the header",
        "",
    );
    check(unpack_state(&packed).expect("unpack_state") == plain, "unpack gives the plain image back", "");
    check(pack_state(&packed) == packed, "packing twice is packing once", "");
    check(unpack_state(&plain).expect("unpack_state") == plain, "an older, plain state passes through", "");
    let before = gba::state_payload(&mut emu);
    check(
        gba::load_state_bytes(&mut emu, &packed) && gba::state_payload(&mut emu) == before,
        "a packed state loads",
        "",
    );
    check(
        gba::state_is_for(&mut emu, &packed).unwrap_or(false),
        "a packed state names its cart (whole-ROM trailer inside)",
        "",
    );
    check(
        parse_state_thumbnail(&packed) == parse_state_thumbnail(&plain) && parse_state_thumbnail(&packed).w > 0,
        "its thumbnail reads",
        "",
    );
    check(
        parse_state_whole_rom(&packed) == parse_state_whole_rom(&plain),
        "its whole-ROM trailer reads",
        "",
    );
    let mut damaged = packed.clone();
    let k = STATE_HEADER_SIZE as usize + 40;
    damaged[k] = damaged[k] ^ 0x55u8;
    check(
        !gba::load_state_bytes(&mut emu, &damaged)
            && last_state_reject_kind() == srkCorrupt
            && gba::state_payload(&mut emu) == before,
        "a damaged body is refused, emulator untouched",
        "",
    );
    check(
        !gba::load_state_bytes(&mut emu, &packed[0..packed.len() / 2]) && gba::state_payload(&mut emu) == before,
        "a cut-off packed state is refused",
        "",
    );
    let mut newer = packed.clone();
    newer[8] = (STATE_VERSION as u8) + 1;
    check(
        !gba::load_state_bytes(&mut emu, &newer) && last_state_reject_kind() == srkTooNew,
        "a newer container is still refused as newer",
        "",
    );
    let mut g = new_gb_for(GB_ROMS[0].0);
    for _ in 0..30 {
        gb::step_frame(&mut g);
    }
    let gplain = gb::state_bytes(&mut g, true);
    let gpacked = pack_state(&gplain);
    check(
        gpacked.len() < gplain.len()
            && gb::load_state_bytes(&mut g, &gpacked)
            && gb::state_is_for(&mut g, &gpacked).unwrap_or(false),
        "a GB state packs and loads",
        &format!("{} -> {}", gplain.len(), gpacked.len()),
    );
    let dir = std::env::temp_dir().join("dingbat_packed_test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("slot.state").to_string_lossy().into_owned();
    check(
        gba::save_state(&mut emu, &path, true)
            && is_packed_state(&std::fs::read(&path).unwrap_or_default())
            && gba::load_state(&mut emu, &path),
        "save_state writes a packed file, load_state reads it",
        "",
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// 4. The GBA rev 3 -> 4 IntrWait migration, the only one that rewrites guest
// memory (see the Nim file for the two shapes). Converting a rev-4 shape DOWN
// to rev 3 and migrating back must reproduce the rev-4 payload byte for byte.

// Offset of halt_resume_pop, the last byte of the CPU section — the one byte
// that separates a rev-4 payload from a rev-3 one.
const CPU_SEC_LEN: usize = 1 + // section tag
    16 * 4 + // r0..r15
    4 + 4 + // cpsr, spsr
    6 * 7 * 4 + // reg_banks
    6 * 4 + // spsr_banks
    4 + 4 + // pipeline buffer
    1 + 1 + // pipeline pos, size
    1 + 1 + // halted, stopped
    1 + 2 + 4 + // intr_wait active/mask/resume_addr
    1 + 4 + 4 + // halt_wake, halt_resume_charge, halt_resume_addr
    1; // halt_resume_pop
const HALT_RESUME_POP_OFFSET: usize = CPU_SEC_LEN - 1;

// The DMA section (tag GBA_SEC_DMA, four channels) gained a u16 `count` per
// channel at rev 5. Located by its tag and confirmed by GBA_SEC_GPIO landing
// one section-length later.
const DMA_TAG: u8 = 0xC9;
const GPIO_TAG: u8 = 0xCA;
const DMA_CH_LEN: usize = 4 + 4 + 4 + 4 + 2 + 2 + 4 + 2; // sad dad src dst cnt_l cnt_h latch count
const DMA_SEC_LEN: usize = 1 + 4 * DMA_CH_LEN; // up to rev 10
const DMA_COUNT_AT: usize = DMA_CH_LEN - 2; // `count` is last in a channel
// Rev 11 ends the section with the two sound channels' FIFO hand-back
// bytes (DMA.fifo_chain)
const DMA_FIFO_LEN: usize = 2;

// The PPU section (tag GBA_SEC_PPU) gained its line-start latches at rev 6.
const PPU_TAG: u8 = 0xCB;
const APU_TAG: u8 = 0xCC;
const PPU_PRE_LEN: usize =
    1 + 6 + 4 * 6 + 2 * (4 * 2 + 2 * 12) + 10 * 2 + 0x400 + 0x18000 + 0x400 + 4 + 0x9600 * 2;
const PPU_LATCH_LEN: usize = 2 + 1 + 1 + 0x400 + 1;

// The GPIO section (tag GBA_SEC_GPIO) at rev 7: the RTC's irq + m24 bools
// became one status byte, and bias (u64), bias_set, wday_bias (u8), bias_host
// follow the epoch.
const GPIO_SEC_LEN_V7: usize = 1 + 3 + 3 + 1 + 4 + 4 + 8 + 1 + 1 + 8 + 8 + 1 + 1 + 1;
const GPIO_STATUS_AT: usize = 1 + 3 + 3 + 1 + 4 + 4 + 8;
const GPIO_CLOCK_AT_V6: usize = GPIO_STATUS_AT + 2 + 1 + 8; // after irq, m24, det, epoch

// The bus section (tag GBA_SEC_BUS) gained the prefetch pause/run state at
// rev 8: pf_paused, pf_running (bools) and pf_count (u8), last before
// GBA_SEC_SCHED.
const BUS_TAG: u8 = 0xC2;
const SCHED_TAG: u8 = 0xC3;
const BUS_PRE_LEN: usize = 1 + 4 + 4 + 0x40000 + 0x8000 + 4 + 4 + 8 + 1 + 1;
const BUS_PF_LEN: usize = 1 + 1 + 1;

// Rev 9 added the in-flight section (GBA_SEC_INFLIGHT), last before the END
// tag. Fixed length, pinned here.
const PIPE2_LEN: usize = 2 + 2 + 8; // pipe2_raised, pipe2_new, pipe2_at
const INFLIGHT_TAG: u8 = 0xCE;
const END_TAG: u8 = 0xCF;
const INFLIGHT_SEC_LEN: usize = 1 + // tag
    1 + 8 + 1 + 4 + 3 * 4 + // cpu: irq_line(+at), refill, CpuSet cont
    4 + 1 + 1 + 1 + 1 + 1 + // bus: fetch page/key/costs, sync bits, closing
    8 + 4 + 8 + 1 + 4 + 4 + //   DMA end/held/request/has_run, open bus, IWRAM
    1 + 8 + 8 + 8 + 1 + 1 + 8 + //   deferral, access window, idle_until
    8 + 1 + 1 + 8 + 4 + //   immediate DMA, IRQ_LAST_WAITS record
    8 + 2 + 2 + 2 + 1 + 8 + 8 + 8 + 8 + 1 + // interrupts: gate, pipe, stall
    4 * (2 + 2 + 8) + // timers: tm_pre, tmd_prev, write cycle
    1 + 4 * 8 + // DMA: video latch, immediate due
    4 + 1 + // MMIO: memory control, POSTFLG
    4 * 4 + // APU: PSG arm delays
    4 + // PPU: frames owed to step_frame
    PIPE2_LEN; // rev 12: the synchroniser's second raise

// Rev 10 added the PSG section (GBA_SEC_PSG) after it, last before END.
const PSG_TAG: u8 = 0xD0;
const PSG_SEC_LEN: usize = 1 + // tag
    1 + 1 + 1 + (1 + 4) + // ch1 shift-0 check: slow, anchor, armed, stop
    (1 + 4) + // master-on stamp
    1 + 1 + // ch1 / ch2 latched duty output
    3 + // ch1 / ch2 / ch4 envelope extra tick
    2 + (1 + 4) + // ch4 divisor stage: counter, next increment
    1; // ch3 bank playing

/// Rewrite a payload this build wrote into the pre-rev-10 layout. The
/// shift-0 check's spare bits in the APU section are left clear, which a
/// rev-9 reader takes as a disarmed check.
fn strip_psg(payload: &mut Vec<u8>) -> bool {
    let at = payload.len() as isize - 1 - PSG_SEC_LEN as isize;
    if at < 0 || payload[at as usize] != PSG_TAG || payload[payload.len() - 1] != END_TAG {
        return false;
    }
    let end = payload.len() - 1;
    payload.drain(at as usize..end);
    true
}

/// Rewrite a payload this build wrote into the pre-rev-9 layout.
fn strip_inflight(payload: &mut Vec<u8>) -> bool {
    if !strip_psg(payload) {
        return false;
    }
    let at = payload.len() as isize - 1 - INFLIGHT_SEC_LEN as isize;
    if at < 0 || payload[at as usize] != INFLIGHT_TAG || payload[payload.len() - 1] != END_TAG {
        return false;
    }
    let end = payload.len() - 1;
    payload.drain(at as usize..end);
    true
}

/// Rewrite a payload this build wrote into the pre-rev-8 bus layout.
fn strip_bus_prefetch(payload: &mut Vec<u8>) -> bool {
    let mut found: isize = -1;
    for i in 0..=(payload.len() as isize - BUS_PRE_LEN as isize - BUS_PF_LEN as isize - 1) {
        let i = i as usize;
        if payload[i] == BUS_TAG && payload[i + BUS_PRE_LEN + BUS_PF_LEN] == SCHED_TAG {
            if found >= 0 {
                return false; // ambiguous
            }
            found = i as isize;
        }
    }
    if found < 0 {
        return false;
    }
    let at = found as usize + BUS_PRE_LEN;
    payload.drain(at..at + BUS_PF_LEN);
    true
}

/// Rewrite a payload this build wrote into the pre-rev-7 GPIO layout.
fn strip_rtc_clock(payload: &mut Vec<u8>) -> bool {
    let mut found: isize = -1;
    for i in 0..=(payload.len() as isize - GPIO_SEC_LEN_V7 as isize - 1) {
        let i = i as usize;
        if payload[i] == GPIO_TAG && payload[i + GPIO_SEC_LEN_V7] == PPU_TAG {
            if found >= 0 {
                return false; // ambiguous
            }
            found = i as isize;
        }
    }
    if found < 0 {
        return false;
    }
    let found = found as usize;
    let status = payload[found + GPIO_STATUS_AT];
    let irq = if (status & 0x08) != 0 { 1u8 } else { 0u8 };
    let m24 = if (status & 0x40) != 0 { 1u8 } else { 0u8 };
    payload[found + GPIO_STATUS_AT] = irq;
    payload.insert(found + GPIO_STATUS_AT + 1, m24);
    let at = found + GPIO_CLOCK_AT_V6;
    payload.drain(at..at + 8 + 1 + 1 + 1);
    true
}

/// Rewrite a payload this build wrote into the pre-rev-6 PPU layout.
fn strip_ppu_latches(payload: &mut Vec<u8>) -> bool {
    let mut found: isize = -1;
    for i in 0..=(payload.len() as isize - PPU_PRE_LEN as isize - PPU_LATCH_LEN as isize - 1) {
        let i = i as usize;
        if payload[i] == PPU_TAG && payload[i + PPU_PRE_LEN + PPU_LATCH_LEN] == APU_TAG {
            if found >= 0 {
                return false; // ambiguous
            }
            found = i as isize;
        }
    }
    if found < 0 {
        return false;
    }
    let at = found as usize + PPU_PRE_LEN;
    payload.drain(at..at + PPU_LATCH_LEN);
    true
}

/// Rewrite a payload this build wrote into the pre-rev-12 in-flight layout
/// by dropping the synchroniser's second raise at the section's end (with
/// the PSG section after it, or already stripped).
fn strip_pipe2(payload: &mut Vec<u8>) -> bool {
    for tail in [PSG_SEC_LEN, 0] {
        let at = payload.len() as isize - 1 - tail as isize - INFLIGHT_SEC_LEN as isize;
        if at >= 0 && payload[at as usize] == INFLIGHT_TAG && payload[payload.len() - 1] == END_TAG {
            let stop = at as usize + INFLIGHT_SEC_LEN;
            payload.drain(stop - PIPE2_LEN..stop);
            return true;
        }
    }
    false
}

/// Rewrite a payload this build wrote into the pre-rev-11 DMA layout by
/// dropping the FIFO hand-back bytes at the end of the section.
fn strip_dma_fifo(payload: &mut Vec<u8>) -> bool {
    let mut found: isize = -1;
    for i in 0..=(payload.len() as isize - DMA_SEC_LEN as isize - DMA_FIFO_LEN as isize - 1) {
        let i = i as usize;
        if payload[i] == DMA_TAG && payload[i + DMA_SEC_LEN + DMA_FIFO_LEN] == GPIO_TAG {
            if found >= 0 {
                return false; // ambiguous
            }
            found = i as isize;
        }
    }
    if found < 0 {
        return false;
    }
    let found = found as usize;
    payload.drain(found + DMA_SEC_LEN..found + DMA_SEC_LEN + DMA_FIFO_LEN);
    true
}

/// Rewrite a payload this build wrote into the pre-rev-5 DMA layout by
/// dropping each channel's `count`. Returns false if the section could not
/// be located unambiguously.
fn strip_dma_count(payload: &mut Vec<u8>) -> bool {
    let mut found: isize = -1;
    for i in 0..=(payload.len() as isize - DMA_SEC_LEN as isize - 1) {
        let i = i as usize;
        if payload[i] == DMA_TAG && payload[i + DMA_SEC_LEN] == GPIO_TAG {
            if found >= 0 {
                return false; // ambiguous
            }
            found = i as isize;
        }
    }
    if found < 0 {
        return false;
    }
    // Delete from the last channel backwards so earlier offsets stay valid.
    for ch in (0..=3usize).rev() {
        let at = found as usize + 1 + ch * DMA_CH_LEN + DMA_COUNT_AT;
        payload.drain(at..=at + 1);
    }
    true
}

/// The shape an HLE IntrWait leaves the machine in, current (`shifted`) or
/// pre-32dd8bb; copied from hle_intr_wait, not from the migration.
fn park_in_intr_wait(emu: &mut Gba, shifted: bool) {
    emu.cpu.cpsr.set_mode(0x1F); // System: sys_sp is plain r13
    emu.cpu.r[13] = 0x03007F00u32; // somewhere sane in IWRAM
    emu.cpu.r[2] = 0xCAFEBABEu32; // the caller's r2 ...
    emu.cpu.r[4] = 0x12345678u32; // ... r4 ...
    emu.cpu.r[14] = 0x08001234u32; // ... and lr
    gba::set_intr_wait_active(&mut emu.cpu, true);
    emu.cpu.intr_wait_mask = 1;
    emu.cpu.intr_wait_resume_addr = 0x08000100u32;
    gba::set_halted(&mut emu.cpu, true);
    if shifted {
        let usp = emu.cpu.r[13];
        let v = emu.cpu.r[14];
        gba::write_word_internal(emu, usp - 4, v);
        let v = emu.cpu.r[2];
        gba::write_word_internal(emu, usp - 8, v);
        gba::write_word_internal(emu, usp - 12, 0x170u32);
        let v = emu.cpu.r[4];
        gba::write_word_internal(emu, usp - 16, v);
        emu.cpu.r[13] = usp - 16;
        emu.cpu.r[4] = 1;
        emu.cpu.r[2] = (emu.bus.wram_chip[0x7FF8] as u32) | ((emu.bus.wram_chip[0x7FF9] as u32) << 8);
        emu.cpu.r[14] = 0x34Cu32;
    }
}

fn run_intr_wait_migration() {
    println!("GBA rev 3 -> 4: the IntrWait frame retrofit is the exact inverse");
    // (a) the shape this build produces
    let mut a = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut a);
    }
    park_in_intr_wait(&mut a, true);
    // Pre-rev-7 builds read RTC status as 42h (bit 1 forced); a fresh cart now
    // reads 40h. Start from 42h so the migrated status is exactly this one.
    a.bus.gpio.rtc.status = 0x42;
    let rev4 = gba::state_payload(&mut a);

    // (b) the shape the old build produced for the same wait
    let mut b = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut b);
    }
    park_in_intr_wait(&mut b, false);
    b.bus.gpio.rtc.status = 0x42;
    let mut rev3 = gba::state_payload(&mut b);
    // A rev-3 payload has no halt_resume_pop byte (rev 4) and no per-channel
    // DMA `count` (rev 5), PPU line-start latches (rev 6), RTC clock (rev 7),
    // bus prefetch state (rev 8) nor in-flight section (rev 9); every later
    // field addition belongs here too.
    check(rev3.len() == rev4.len(), "the two parked payloads differ only by the flag", "");
    rev3.remove(HALT_RESUME_POP_OFFSET);
    check(strip_inflight(&mut rev3), "rev-9 in-flight section located and removed", "");
    check(strip_dma_fifo(&mut rev3), "rev-11 DMA FIFO hand-back bytes located and removed", "");
    check(strip_dma_count(&mut rev3), "rev-5 DMA count fields located and removed", "");
    check(strip_ppu_latches(&mut rev3), "rev-6 PPU latch fields located and removed", "");
    check(strip_rtc_clock(&mut rev3), "rev-7 RTC status/clock fields located and removed", "");
    check(strip_bus_prefetch(&mut rev3), "rev-8 bus prefetch fields located and removed", "");

    // (c) read the rev-3 payload as rev 3 and compare against (a)
    let mut c = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut c);
    }
    let mut migrated = false;
    match gba::apply_state_payload_rev(&mut c, &rev3, 3) {
        Ok(()) => migrated = true,
        Err(e) => check(false, "rev-3 IntrWait state applies", &e.msg),
    }
    if migrated {
        // Up to the rev-9 and rev-10 sections, which a rev-3 state never had: its
        // load gives them a fresh machine's values, where (a) has its own run's.
        let keep = rev4.len() - 1 - PSG_SEC_LEN - INFLIGHT_SEC_LEN;
        check(
            gba::state_payload(&mut c)[0..keep] == rev4[0..keep],
            "migrated rev-3 payload is byte-identical to the rev-4 one",
            "",
        );
        check(c.cpu.r[13] == 0x03007F00u32 - 16, "System sp lowered by the frame", "");
        check(
            gba::read_word_internal(&mut c, 0x03007F00u32 - 8) == 0xCAFEBABEu32,
            "caller's r2 is where the resume pops it from",
            "",
        );
        check(
            gba::read_word_internal(&mut c, 0x03007F00u32 - 16) == 0x12345678u32,
            "caller's r4 is where the resume pops it from",
            "",
        );
        check(
            gba::read_word_internal(&mut c, 0x03007F00u32 - 4) == 0x08001234u32,
            "caller's lr is where the resume pops it from",
            "",
        );
    }

    // (d) not reconstructible, so must be refused: intr_wait_active with the
    // CPU running means the user IRQ handler owns the System stack.
    let mut d = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut d);
    }
    park_in_intr_wait(&mut d, false);
    gba::set_halted(&mut d.cpu, false);
    let mut rev3_running = gba::state_payload(&mut d);
    rev3_running.remove(HALT_RESUME_POP_OFFSET);
    check(strip_inflight(&mut rev3_running), "rev-9 in-flight section located and removed (running)", "");
    check(strip_dma_fifo(&mut rev3_running), "rev-11 DMA FIFO hand-back bytes located and removed (running)", "");
    check(strip_dma_count(&mut rev3_running), "rev-5 DMA count fields located and removed (running)", "");
    check(strip_ppu_latches(&mut rev3_running), "rev-6 PPU latch fields located and removed (running)", "");
    check(strip_rtc_clock(&mut rev3_running), "rev-7 RTC status/clock fields located and removed (running)", "");
    let mut e = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut e);
    }
    let untouched = gba::state_payload(&mut e);
    let refused = gba::apply_state_payload_rev(&mut e, &rev3_running, 3).is_err();
    check(refused, "rev-3 IntrWait state with the handler running is refused", "");

    // Refusing must leave the caller able to recover (load_state_bytes's
    // backup/restore).
    gba::apply_state_payload(&mut e, &untouched).expect("apply_state_payload");
    check(gba::state_payload(&mut e) == untouched, "the pre-load state restores cleanly", "");
}

/// Rev 9's section: what a frame boundary can leave in flight is carried,
/// a rev-8 state still loads with the old build's handling of it, and the
/// section's fields are bounded like every other field of a stranger's file.
fn run_gba_inflight() {
    println!("GBA rev 9: the in-flight section");
    let mut a = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut a);
    }
    let now = a.scheduler.cycles;
    // The soak's case: an interrupt line already up with another check still in
    // flight, which rev 8 loaded as low.
    a.interrupts.reg_ie = gba::InterruptReg(1u16);
    a.interrupts.reg_if = gba::InterruptReg(1u16);
    a.interrupts.ime = true;
    gba::set_irq_line(&mut a.cpu, true);
    a.cpu.irq_line_at = now - 2;
    a.scheduler.schedule(3, etInterrupts);
    // A timer raise in the synchroniser, the span a burst stalled it, the gate
    a.interrupts.pipe_raised = 0x08;
    a.interrupts.pipe_new = 0x08;
    a.interrupts.pipe_at = now - 1;
    a.interrupts.pipe_due = now + 2;
    a.interrupts.stall_from = now - 40;
    a.interrupts.stall_to = now + 5;
    a.interrupts.stall_pushed = true;
    a.interrupts.gate_open_at = now + 7;
    // A PPU-timed DMA's window open, the capture latch, memory control
    a.bus.sync_bits = a.bus.sync_bits | 2;
    a.bus.window_closing = true;
    a.bus.dma_request_at = now - 9;
    a.bus.dma_has_run = true;
    a.bus.dma_open_bus = 0xDEADBEEFu32;
    a.bus.iwram_latch = 0x12345678u32;
    a.dma.video_active = true;
    a.mmio.memctrl = 0x0E000020u32;
    let w = a.mmio.waitcnt;
    gba::update_waitcnt(&mut a, w);
    a.timer.tmd_prev[1] = 0x1234;
    a.timer.tmd_write_cycle[1] = now;
    // A sound-FIFO word read in a hand-back cycle, held for DMA1's next refill
    a.dma.fifo_chain[0] = 2;
    let p = gba::state_payload(&mut a);

    let mut b = new_gba_for(GBA_ROMS[0].0);
    gba::apply_state_payload(&mut b, &p).expect("apply_state_payload");
    check(
        gba::state_payload(&mut b) == p,
        "a rev-9 payload loads into a new core and re-serializes identically",
        "",
    );
    check(
        gba::irq_line(&b.cpu) && b.cpu.irq_line_at == now - 2,
        "the interrupt line stays up with a check in flight",
        "",
    );
    check(
        b.interrupts.pipe_raised == 0x08
            && b.interrupts.pipe_due == now + 2
            && b.interrupts.stall_to == now + 5
            && b.interrupts.gate_open_at == now + 7,
        "the synchroniser, the stall span and the gate are carried",
        "",
    );
    check(
        (b.bus.sync_bits & 2) != 0 && b.bus.window_closing && b.bus.dma_open_bus == 0xDEADBEEFu32 && b.dma.video_active,
        "the DMA window, open-bus word and capture latch are carried",
        "",
    );
    check(
        b.mmio.memctrl == 0x0E000020u32 && b.bus.wait16_n[2] == 2,
        "memory control is carried and sets the EWRAM waits",
        "",
    );
    check(
        b.bus.fetch_page == a.bus.fetch_page && b.bus.fetch_page != 0xFFFFFFFFu32,
        "the page the CPU fetches from is carried",
        &format!("a {}, b {}", a.bus.fetch_page, b.bus.fetch_page),
    );
    check(
        b.dma.fifo_chain[0] == 2 && b.dma.fifo_chain[1] == 0,
        "the sound FIFO's held hand-back word is carried (rev 11)",
        "",
    );
    // PORT: Nim catches CatchableError and Defect here; nothing to catch.
    let ran = true;
    for _ in 0..30 {
        gba::step_frame(&mut b);
    }
    check(ran, "and the loaded core runs", "");

    // Rev 10: the same payload without the FIFO bytes loads with nothing held.
    let mut p10 = p.clone();
    check(strip_pipe2(&mut p10), "rev-12 synchroniser bytes located and removed", "");
    check(strip_dma_fifo(&mut p10), "rev-11 DMA FIFO hand-back bytes located and removed", "");
    let mut g = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut g);
    }
    let loaded10 = gba::apply_state_payload_rev(&mut g, &p10, 10).is_ok();
    check(loaded10, "a rev-10 payload still loads", "");
    if loaded10 {
        check(
            g.dma.fifo_chain[0] == 0 && g.dma.fifo_chain[1] == 0,
            "rev 10: no sound-FIFO word is held",
            "",
        );
    }

    // Rev 8: the same payload without the section loads as that build did.
    let mut p8 = p.clone();
    check(strip_inflight(&mut p8), "rev-9 in-flight section located and removed", "");
    check(strip_dma_fifo(&mut p8), "rev-11 DMA FIFO hand-back bytes located and removed", "");
    let mut c = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut c);
    }
    let c_memctrl = c.mmio.memctrl;
    let loaded = gba::apply_state_payload_rev(&mut c, &p8, 8).is_ok();
    check(loaded, "a rev-8 payload still loads", "");
    if loaded {
        check(!gba::irq_line(&c.cpu), "rev 8: the line is taken as low with a check pending, as before", "");
        check(
            c.interrupts.pipe_raised == 0
                && c.interrupts.stall_to == 0
                && c.interrupts.gate_open_at == 0
                && (c.bus.sync_bits & 7) == 0
                && !c.dma.video_active
                && c.bus.fetch_page == 0xFFFFFFFFu32,
            "rev 8: the rest starts as a new machine has it",
            "",
        );
        check(
            c.mmio.memctrl == c_memctrl,
            "rev 8: memory control keeps the running game's value, as before",
            "",
        );
    }

    // Rev 9: the same payload without the PSG section loads as that build did.
    let mut p9 = p.clone();
    check(strip_pipe2(&mut p9), "rev-12 synchroniser bytes located and removed", "");
    check(strip_psg(&mut p9), "rev-10 PSG section located and removed", "");
    check(strip_dma_fifo(&mut p9), "rev-11 DMA FIFO hand-back bytes located and removed", "");
    let mut e = new_gba_for(GBA_ROMS[0].0);
    for _ in 0..30 {
        gba::step_frame(&mut e);
    }
    let loaded9 = gba::apply_state_payload_rev(&mut e, &p9, 9).is_ok();
    check(loaded9, "a rev-9 payload still loads", "");
    if loaded9 {
        check(
            e.apu.power_on_at == gba::GBA_NO_STEP,
            "rev 9: no master-on window (the stamp was never carried)",
            "",
        );
        check(
            e.apu.channel1.kill_at == gba::GBA_NO_STEP && !e.apu.channel1.sweep_armed,
            "rev 9: clear spare bits read as a disarmed shift-0 check",
            "",
        );
    }

    // Every field of the section is bounded.
    let at = p.len() - 1 - PSG_SEC_LEN - INFLIGHT_SEC_LEN;
    let refuses = |q: &[u8]| -> bool {
        let mut d = new_gba_for(GBA_ROMS[0].0);
        gba::apply_state_payload(&mut d, q).is_err()
    };
    let mut wild_page = p.clone();
    wild_page[at + 1 + 26] = 0x05; // fetch_page = 5 (MMIO: never cached)
    for i in 1..=3 {
        wild_page[at + 1 + 26 + i] = 0;
    }
    check(refuses(&wild_page), "a fetch page the cache never holds is refused", "");
    let mut wild_bits = p.clone();
    wild_bits[at + 1 + 26 + 7] = 0x40; // sync_bits bit 6 (bits 4, 5: FIFO_DMA_WINDOW)
    check(refuses(&wild_bits), "an undefined sync bit is refused", "");
    let mut wild_stamp = p.clone();
    for i in 0..=7 {
        wild_stamp[at + 1 + 1 + i] = 0xFF; // irq_line_at
    }
    check(refuses(&wild_stamp), "a cycle stamp far past the clock is refused", "");

    // The next revision is refused as a newer build's, not as another game's.
    let mut future = gba::state_bytes(&mut a, false);
    future[13] = (GBA_PAYLOAD_VERSION as u8) + 1;
    check(
        !gba::load_state_bytes(&mut a, &future) && last_state_reject_kind() == srkTooNew,
        "a state from the next GBA revision is refused as made by a newer dingbat",
        &format!("kind {:?}", last_state_reject_kind()),
    );
}

/// The rewind ring, rollback snapshots and clip history are padded to a
/// fixed length (PAD_RATIONALE in common/scheduler.nim); anything that can
/// reach a FILE is not. Getting the boundary wrong writes bytes no other
/// build can read.
fn run_in_process_boundary() {
    println!();
    println!("--- in-process vs file payload boundary ---");

    for (romName, isGba) in [(GBA_ROMS[0].0, true), (GB_ROMS[0].0, false)] {
        let tag = format!("{}: ", if isGba { "GBA" } else { "GB" });
        let inproc: Vec<u8>;
        let fileImg: Vec<u8>;
        let reInproc: Vec<u8>;
        if isGba {
            let mut e = new_gba_for(romName);
            for _ in 0..40 {
                gba::step_frame(&mut e);
            }
            inproc = gba::state_payload(&mut e);
            fileImg = gba::state_bytes(&mut e, false);
            // in-process round trip
            for _ in 0..5 {
                gba::step_frame(&mut e);
            }
            gba::apply_state_payload(&mut e, &inproc).expect("apply_state_payload");
            reInproc = gba::state_payload(&mut e);
            // file round trip, through the real file reader
            check(gba::load_state_bytes(&mut e, &fileImg), &format!("{}file image loads", tag), "");
            check(
                gba::state_bytes(&mut e, false) == fileImg,
                &format!("{}file image re-serializes identically", tag),
                "",
            );
        } else {
            let mut g = new_gb_for(romName);
            for _ in 0..40 {
                gb::step_frame(&mut g);
            }
            inproc = gb::state_payload(&mut g);
            fileImg = gb::state_bytes(&mut g, false);
            for _ in 0..5 {
                gb::step_frame(&mut g);
            }
            gb::apply_state_payload(&mut g, &inproc).expect("apply_state_payload");
            reInproc = gb::state_payload(&mut g);
            check(gb::load_state_bytes(&mut g, &fileImg), &format!("{}file image loads", tag), "");
            check(
                gb::state_bytes(&mut g, false) == fileImg,
                &format!("{}file image re-serializes identically", tag),
                "",
            );
        }

        check(reInproc == inproc, &format!("{}in-process payload round-trips byte-exactly", tag), "");
        // The file image carries a header and is still smaller than the bare
        // in-process payload: that is the padding.
        check(
            fileImg.len() < inproc.len(),
            &format!("{}file image is smaller than the padded in-process payload", tag),
            &format!("file {} vs in-process {}", fileImg.len(), inproc.len()),
        );
    }

    // Padding sits immediately before a section tag, so a writer/reader that
    // disagree about it cannot pass silently.
    {
        let s0 = new_scheduler();
        let mut w = Writer::default();
        s0.save_to(&mut w, true);
        w.write_tag(0x5Au8);
        let mut r = Reader { buf: w.buf.clone(), pos: 0 };
        let mut s1 = new_scheduler();
        let caught = (|| -> Result<(), StateError> {
            s1.load_from(&mut r, false)?; // deliberately mismatched
            r.expect_tag(0x5Au8)?;
            Ok(())
        })()
        .is_err();
        check(caught, "a pad-flag mismatch is caught at the next section tag", "");
    }
}

// 5. GB payload revision 6: the states a frame boundary can be taken in
// besides V-blank (the LCD-on frame, a speed-switch stall, STOP mode). Each
// state must load into a NEW core and run on bit for bit with the machine
// that wrote it.

/// A 32 KB ROM-only cart: RETI at the vectors, `code` at $0150.
fn gb_test_rom(name: &str, cgb: bool, code: &[isize]) -> PathBuf {
    let mut rom = vec![0u8; 0x8000];
    for v in [0x40, 0x48, 0x50, 0x58, 0x60] {
        rom[v] = 0xD9;
    }
    for (i, b) in [0x00u8, 0xC3, 0x50, 0x01].iter().enumerate() {
        rom[0x100 + i] = *b;
    }
    rom[0x143] = if cgb { 0x80 } else { 0x00 };
    for (i, &b) in code.iter().enumerate() {
        rom[0x150 + i] = (b & 0xFF) as u8;
    }
    let mut sum: isize = 0;
    for a in 0x134..=0x14C {
        sum = sum - (rom[a] as isize) - 1;
    }
    rom[0x14D] = (sum & 0xFF) as u8;
    let result = std::env::temp_dir().join(format!("dingbat_gbrev6_{}.gb", name));
    std::fs::write(&result, &rom).unwrap();
    result
}

fn new_gb_at(path: &Path) -> Box<Gb> {
    let mut result = gb::new_gb("", &path.to_string_lossy(), true, false, false, false).expect("new_gb");
    gb::post_init(&mut result);
    result
}

/// Load `emu`'s state image into a new core and run both `frames` frames;
/// true when every payload agrees. Advances `emu`.
fn replays_in_new_core(emu: &mut Gb, path: &Path, frames: isize) -> bool {
    let mut twin = new_gb_at(path);
    let img = gb::state_bytes(emu, false);
    if !gb::load_state_bytes(&mut twin, &img) {
        return false;
    }
    for _ in 0..frames {
        gb::step_frame(emu);
        gb::step_frame(&mut twin);
        if gb::state_payload(&mut twin) != gb::state_payload(emu) {
            return false;
        }
    }
    true
}

/// Nim's `==` on GbQuirks (an object: every field).
// PORT: GbQuirks has no PartialEq in the core; compared field by field here.
fn quirks_eq(a: &gb::GbQuirks, b: &gb::GbQuirks) -> bool {
    let gb::GbQuirks {
        length_clock_any_nrx4,
        mixer_write_immediate,
        wx_write_late,
        scy_fetch_latch,
        pcm_read_edge_zero,
        cgb_c_or_older,
        square_reload_halftick,
        lyc_compare_hold,
        oam_read_open_late,
        spsw_apu_rephase_2mhz,
        env_clock_ds_late,
        spsw_irq_leaf_hold_short,
        spsw_div_mid_taps_slow,
        m1_end_no_mode0,
        ly_read_edge_late,
        unusable_region,
    } = a;
    *length_clock_any_nrx4 == b.length_clock_any_nrx4
        && *mixer_write_immediate == b.mixer_write_immediate
        && *wx_write_late == b.wx_write_late
        && *scy_fetch_latch == b.scy_fetch_latch
        && *pcm_read_edge_zero == b.pcm_read_edge_zero
        && *cgb_c_or_older == b.cgb_c_or_older
        && *square_reload_halftick == b.square_reload_halftick
        && *lyc_compare_hold == b.lyc_compare_hold
        && *oam_read_open_late == b.oam_read_open_late
        && *spsw_apu_rephase_2mhz == b.spsw_apu_rephase_2mhz
        && *env_clock_ds_late == b.env_clock_ds_late
        && *spsw_irq_leaf_hold_short == b.spsw_irq_leaf_hold_short
        && *spsw_div_mid_taps_slow == b.spsw_div_mid_taps_slow
        && *m1_end_no_mode0 == b.m1_end_no_mode0
        && *ly_read_edge_late == b.ly_read_edge_late
        && *unusable_region == b.unusable_region
}

fn run_gb_rev6() {
    println!("GB rev 6: LCD-on frame, speed-switch stall, STOP mode, revision");
    // LCD off, ~1.6 frames of delay loop, LCD on, ~2.4 frames, repeat.
    let lcdon = gb_test_rom(
        "lcdon",
        false,
        &[
            0xF3, // di
            0x3E, 0x00, 0xE0, 0x40, // LCDC = $00
            0x01, 0x00, 0x10, // ld bc,$1000
            0x0B, 0x78, 0xB1, 0x20, 0xFB, // dec bc; ld a,b; or c; jr nz
            0x3E, 0x91, 0xE0, 0x40, // LCDC = $91
            0x01, 0x00, 0x18, // ld bc,$1800
            0x0B, 0x78, 0xB1, 0x20, 0xFB, //
            0xC3, 0x51, 0x01, // jp $0151
        ],
    );
    // KEY1 = 1; STOP, forever: every stall spans most of a frame.
    let spsw = gb_test_rom("spsw", true, &[0xF3, 0x3E, 0x01, 0xE0, 0x4D, 0x10, 0x00, 0xC3, 0x51, 0x01]);
    // LCD off, both P1 groups selected, STOP (no button held: STOP mode).
    let stop = gb_test_rom("stop", false, &[0xF3, 0x3E, 0x00, 0xE0, 0x40, 0xE0, 0x00, 0x10, 0x00, 0x18, 0xFE]);
    let _rm = RemoveOnDrop(vec![
        lcdon.clone(),
        sav_of(&lcdon),
        spsw.clone(),
        sav_of(&spsw),
        stop.clone(),
        sav_of(&stop),
    ]);

    {
        let mut emu = new_gb_at(&lcdon);
        let mut seen = 0;
        for f in 0..40 {
            gb::step_frame(&mut emu);
            if gb::lcd_enabled(&emu.ppu) && emu.ppu.ly == 0 && (emu.ppu.lcd_status & 3) == 2 {
                seen += 1;
                if seen <= 3 {
                    check(
                        replays_in_new_core(&mut emu, &lcdon, 12),
                        "GB LCD-on frame state (LY 0, mode 2) loads and replays",
                        &format!("frame {}", f),
                    );
                }
            }
        }
        // A build with LCD_ON_FRAME_DOTS = 0 pushes no frame at the LCD-on
        // write, so the LCD-on frame state is only reachable with it set.
        if gb::LCD_ON_FRAME_DOTS != 0 {
            check(seen > 0, "the LCD-on test ROM ends frames on the LCD-on write", "");
        }
    }

    {
        let mut emu = new_gb_at(&spsw);
        let mut mode3 = 0;
        let mut mid = 0;
        let mut replay_ok = true;
        for f in 0..40 {
            gb::step_frame(&mut emu);
            if gb::lcd_enabled(&emu.ppu) && (emu.ppu.lcd_status & 3) == 3 {
                mode3 += 1;
            }
            if (emu.ppu.ly as isize) < 144 {
                mid += 1;
            }
            if f < 20 && !replays_in_new_core(&mut emu, &spsw, 2) {
                replay_ok = false;
            }
        }
        check(mid > 0, "speed switches end frames mid-screen (the test reaches the case)", "");
        check(mode3 == 0, "no frame boundary is left in mode 3", &format!("{} of 40 were", mode3));
        check(replay_ok, "every state across speed-switch stalls loads and replays", "");
    }

    {
        let mut emu = new_gb_at(&stop);
        for _ in 0..3 {
            gb::step_frame(&mut emu);
        }
        check(emu.cpu.stopped, "the STOP test ROM is in STOP mode", "");
        let mut twin = new_gb_at(&stop);
        let img = gb::state_bytes(&mut emu, false);
        check(
            gb::load_state_bytes(&mut twin, &img) && twin.cpu.stopped,
            "a state taken in STOP mode loads in STOP mode",
            "",
        );
        let mut same = true;
        for i in 0..6 {
            if i == 2 {
                gb::handle_input(&mut emu, Input::A, true);
                gb::handle_input(&mut twin, Input::A, true);
            }
            gb::step_frame(&mut emu);
            gb::step_frame(&mut twin);
            if gb::state_payload(&mut twin) != gb::state_payload(&mut emu) {
                same = false;
            }
        }
        check(
            same && !twin.cpu.stopped,
            "the loaded STOP wakes on a button, in step with the original",
            "",
        );
    }

    {
        let mut emu = new_gb_for(GB_ROMS[1].0);
        gb::gb_set_revision(&mut emu, gb::grDmg0);
        for _ in 0..5 {
            gb::step_frame(&mut emu);
        }
        let mut twin = new_gb_for(GB_ROMS[1].0);
        let img = gb::state_bytes(&mut emu, false);
        check(
            gb::load_state_bytes(&mut twin, &img) && twin.revision == gb::grDmg0 && quirks_eq(&twin.quirks, &emu.quirks),
            "the silicon revision (and its quirks) travel with the state",
            "",
        );
    }

    // SVBK reads back the stored bits (SVBK_READS_WRITTEN): $F8 at hand-off and
    // after a stored 0, both with bank 1 mapped; the stored 0 travels with the
    // state.
    {
        for (val, want) in [(-1isize, 0xF8isize), (0, 0xF8), (1, 0xF9), (3, 0xFB), (0xFF, 0xFF)] {
            let code: Vec<isize> = if val < 0 {
                vec![0x18, 0xFE] // jr -2
            } else {
                vec![0x3E, val, 0xE0, 0x70, 0x18, 0xFE] // SVBK = val
            };
            let path = gb_test_rom("svbk", true, &code);
            let mut emu = new_gb_at(&path);
            for _ in 0..2 {
                gb::step_frame(&mut emu);
            }
            let mut twin = new_gb_at(&path);
            let img = gb::state_bytes(&mut emu, false);
            let loaded = gb::load_state_bytes(&mut twin, &img);
            let bank = if val <= 0 { 1 } else { val & 7 };
            check(
                gb::read_byte(&mut emu, 0xFF70) as isize == want && emu.memory.wram_bank as isize == bank,
                "GB SVBK reads back what was stored",
                &format!("stored {}", val),
            );
            check(
                loaded && gb::read_byte(&mut twin, 0xFF70) as isize == want && twin.memory.wram_bank == emu.memory.wram_bank,
                "GB SVBK readback travels with the state",
                &format!("stored {}", val),
            );
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(sav_of(&path));
        }
    }

    // Line-relative state must not outlive its line. Both were found live at
    // frame boundaries by the state soak, long past the line that set them.
    let idle = gb_test_rom("idle", true, &[0x18, 0xFE]); // jr -2
    // Copy an OAM-DMA routine to HRAM, then run it every frame as LY hits 50
    // (early in that line's mode 2).
    let mut dmacode: Vec<isize> = vec![0xF3];
    for (i, b) in [0xE0, 0x46, 0x3E, 0x28, 0x3D, 0x20, 0xFD, 0xC9].iter().enumerate() {
        dmacode.extend_from_slice(&[0x3E, *b, 0xE0, 0x80 + i as isize]);
    }
    let loop_at = 0x150 + dmacode.len() as isize;
    dmacode.extend_from_slice(&[
        0xF0, 0x44, 0xFE, 50, 0x20, 0xFA, // wait LY == 50
        0x3E, 0xC0, 0xCD, 0x80, 0xFF, // OAM DMA from $C000
        0xF0, 0x44, 0xFE, 50, 0x28, 0xFA, // wait LY != 50
        0xC3, loop_at & 0xFF, loop_at >> 8,
    ]);
    let oamdma = gb_test_rom("oamdma", false, &dmacode);
    let _rm2 = RemoveOnDrop(vec![idle.clone(), sav_of(&idle), oamdma.clone(), sav_of(&oamdma)]);
    {
        let mut emu = new_gb_at(&idle);
        for _ in 0..3 {
            gb::step_frame(&mut emu);
        }
        macro_rules! tick_until {
            ($cond:expr) => {{
                let mut guard = 0;
                while !($cond) && guard < 200_000 {
                    gb::tick(&mut emu);
                    guard += 1;
                }
            }};
        }
        // A STAT write on a CGB arms a drop CGB_STAT_ENABLE_LATENCY dots out, to
        // land at the next source change past that dot.
        tick_until!(emu.ppu.ly == 9 && (emu.ppu.lcd_status & 3) == 2 && emu.ppu.cycle_counter >= 60);
        gb::write_byte(&mut emu, 0xFF41, 0x00);
        gb::mem_flush_deferred(&mut emu);
        let armed = emu.ppu.stat_drop_pending;
        tick_until!(emu.ppu.ly == 11);
        check(
            armed && !emu.ppu.stat_drop_pending,
            "a STAT write's pending line drop is settled within its line",
            &format!(
                "armed {}, still pending at LY 11 dot {} (drop dot {})",
                armed, emu.ppu.cycle_counter, emu.ppu.stat_drop_dot
            ),
        );
    }
    {
        let mut emu = new_gb_at(&oamdma);
        let mut stale = 0;
        for _ in 0..20 {
            gb::step_frame(&mut emu);
            if emu.ppu.scan_line != -1 {
                stale += 1;
            }
        }
        check(
            stale == 0,
            "an OAM scan an OAM DMA interrupted does not claim the same LY a frame later",
            &format!("{} of 20 boundaries still held its line", stale),
        );
    }

    // Channel 4's last restart edge (rev 11) travels while a retrigger can
    // still read it.
    {
        let mut emu = new_gb_for(GB_ROMS[0].0);
        for _ in 0..5 {
            gb::step_frame(&mut emu);
        }
        let edge = emu.scheduler.cycles + gb::gb_apu_tick(&mut emu);
        emu.apu.channel4.restart_edge = edge;
        let mut twin = new_gb_for(GB_ROMS[0].0);
        let img = gb::state_bytes(&mut emu, false);
        check(
            gb::load_state_bytes(&mut twin, &img) && twin.apu.channel4.restart_edge == edge,
            "GB channel 4's restart edge travels with the state",
            "",
        );
    }

    // Channel 1's last sweep arrival (rev 12) travels the same way.
    {
        let mut emu = new_gb_for(GB_ROMS[0].0);
        for _ in 0..5 {
            gb::step_frame(&mut emu);
        }
        let at = emu.scheduler.cycles;
        emu.apu.channel1.sweep_arrived_at = at;
        let mut twin = new_gb_for(GB_ROMS[0].0);
        let img = gb::state_bytes(&mut emu, false);
        check(
            gb::load_state_bytes(&mut twin, &img) && twin.apu.channel1.sweep_arrived_at == at,
            "GB channel 1's last sweep arrival travels with the state",
            "",
        );
    }

    // Refusals: what stays impossible, and a newer payload revision.
    {
        let mut emu = new_gb_for(GB_ROMS[1].0);
        for _ in 0..30 {
            gb::step_frame(&mut emu);
        }
        let before = gb::state_payload(&mut emu);
        let good = gb::state_bytes(&mut emu, false);
        let shaped = |mode: u8, cc: i32| -> Vec<u8> {
            let mut e = new_gb_for(GB_ROMS[1].0);
            let _ = gb::load_state_bytes(&mut e, &good);
            e.ppu.lcd_status = (e.ppu.lcd_status & !3u8) | mode;
            e.ppu.ly = 10;
            e.ppu.cycle_counter = cc;
            gb::state_bytes(&mut e, false)
        };
        let img = shaped(3, 100);
        check(
            !gb::load_state_bytes(&mut emu, &img)
                && last_state_reject_kind() == srkCorrupt
                && last_state_error().contains("mode 3"),
            "a mode-3 state is refused (its renderer scratch is not in the format)",
            "",
        );
        let img = shaped(2, 81);
        check(
            !gb::load_state_bytes(&mut emu, &img) && last_state_error().contains("past the end of mode 2"),
            "a mode-2 state past mode 2's stop dot is refused",
            "",
        );
        let img = shaped(2, 40);
        check(gb::load_state_bytes(&mut emu, &img), "a mode-2 state before its stop dot loads", "");
        let _ = gb::load_state_bytes(&mut emu, &good);
        let mut newer = good.clone();
        newer[13] = (GB_PAYLOAD_VERSION as u8) + 1;
        check(
            !gb::load_state_bytes(&mut emu, &newer) && last_state_reject_kind() == srkTooNew,
            "a GB state from a newer payload revision is refused as too new (the frontends say to update), not as another game's",
            "",
        );
        check(gb::state_payload(&mut emu) == before, "emulator untouched after those refusals", "");
    }
}

// 6. The GBA rev 12 -> 13 migration: a state an older build saved with a
// stub-BIOS call in progress (savestate.nim migrate_old_bios_call). The
// states are that build's own, of tests/roms/oldstate.s. The first four
// must run on exactly as the build that wrote them did: each .frames file is
// its 600 frames after the load, one line a frame (index, pixel 0 and an
// FNV-1a 64 of the frame buffer, low byte of each pixel first). The last is
// refused by name.
const OLD_BIOS_CALLS: [(&str, &str, bool); 5] = [
    ("intrwait-asleep", "oldstate-0.gba", true),
    ("intrwait-handler", "oldstate-0.gba", true),
    ("halt-asleep", "oldstate-1.gba", true),
    ("halt-handler", "oldstate-1.gba", true),
    ("lz77-mid", "oldstate-2.gba", false),
];

fn frame_line(emu: &Gba, index: isize) -> String {
    let mut h = 0xCBF29CE484222325u64;
    for &px in &emu.ppu.framebuffer {
        h = (h ^ ((px & 0xFF) as u64)) * 0x100000001B3u64;
        h = (h ^ ((px >> 8) as u64)) * 0x100000001B3u64;
    }
    format!("{} {:04X} {:016X}", index, emu.ppu.framebuffer[0], h)
}

/// Nim's `splitLines`: on \n, \r\n or \r.
fn split_lines(s: &str) -> Vec<String> {
    s.replace("\r\n", "\n").replace('\r', "\n").split('\n').map(|x| x.to_string()).collect()
}

fn run_old_bios_calls() {
    println!("old stub BIOS: a call an older build left in progress");
    for (name, rom, resumes) in OLD_BIOS_CALLS {
        let base = format!("{}/oldstate-{}", ROM_DIR, name);
        let mut emu = new_gba_for(rom);
        let before = gba::state_payload(&mut emu);
        let ok = gba::load_state_bytes(&mut emu, &std::fs::read(format!("{}.state", base)).unwrap());
        if !resumes {
            check(
                !ok && last_state_reject_kind() == srkIncompatible
                    && last_state_error().contains("saved inside a BIOS call by an older build"),
                &format!("{} is refused by name", name),
                &last_state_error(),
            );
            check(gba::state_payload(&mut emu) == before, &format!("{}: emulator untouched", name), "");
            continue;
        }
        check(ok, &format!("{} loads", name), &last_state_error());
        if !ok {
            continue;
        }
        let want = split_lines(&std::fs::read_to_string(format!("{}.frames", base)).unwrap());
        let mut first_bad = String::new();
        for i in 0..600 {
            gba::step_frame(&mut emu);
            let got = frame_line(&emu, i);
            if got != want[i as usize] {
                first_bad = format!("frame {}: {}, the old build {}", i, got, want[i as usize]);
                break;
            }
        }
        check(
            first_bad.len() == 0,
            &format!("{} runs on as the old build did (600 frames)", name),
            &first_bad,
        );
    }
}

fn main() {
    check_legacy_table();
    // Run from the repo root: the ROM and corpus paths are relative to it.
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 && args[1] == "--write-corpus" {
        write_corpus(
            if args.len() >= 3 { &args[2] } else { "" },
            if args.len() >= 4 { &args[3] } else { "" },
        );
        std::process::exit(0);
    }
    run_roundtrip();
    run_rom_identity();
    run_whole_rom();
    run_cart_shapes();
    run_rejections();
    run_hostile_fields();
    run_packed();
    run_intr_wait_migration();
    run_gba_inflight();
    run_corpus();
    run_in_process_boundary();
    run_gb_rev6();
    run_old_bios_calls();
    println!();
    let failures = FAILURES.with(|f| f.get());
    if failures > 0 {
        println!("{} save-state compatibility check(s) FAILED", failures);
        std::process::exit(1);
    }
    println!("all save-state compatibility checks passed");
}
