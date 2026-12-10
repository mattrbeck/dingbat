//! Port of tests/desktop_nds_test.nim.
//!
//! The desktop's DS beta (Settings > General > Advanced; docs/nds/desktop.md).
//! Off (the default) the app is what it was: a .nds is no ROM to the file
//! dialog or a drop, a zip holding only one has no ROM in it, the DS's
//! bindings hold nothing, and the settings file is byte for byte the one a
//! build without the setting writes. On, a DS game builds, runs and keeps
//! its battery, firmware settings, states and rewind
//! (src/dingbat/frontend/nds_game.nim), and draws its 3D at the 3D
//! resolution set (HD 3D). The game checks need a homebrew ROM
//! from ~/.cache/dingbat-nds/roms (never in the repo) and are skipped
//! without one (CI).
//!
//! Build: cargo build --profile testrel -p dingbat-desktop --no-default-features
//! --features test_harness --bin desktop_nds_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, unused)]

#[path = "support/zip_writer.rs"]
mod zip_writer;

use dingbat_core::common::config::*;
use dingbat_core::common::input::{DsInput, DsInput::*, Input::*};
use dingbat_core::common::rewind::*;
use dingbat_core::common::serialize::{last_state_reject_kind, srkNoFile, srkNotAState};
use dingbat_core::nds::{Nds, input as ds_input, savestate};
use dingbat_desktop::game_load::nimos::file_exists;
use dingbat_desktop::game_load::nimos::*;
use dingbat_desktop::game_load::*;
use dingbat_desktop::held_input as hi;
use dingbat_desktop::held_input::{HeldInput, ds_input_bit, krNone};
use dingbat_desktop::nds_game::*;
use std::cell::Cell;
use std::collections::HashMap;

thread_local! {
    static FAILURES: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}", msg);
        FAILURES.with(|f| f.set(f.get() + 1));
    }
}

fn create_temp_dir(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let p =
        join_path(&std::env::temp_dir().to_string_lossy(), &format!("{}{}_{:08x}", prefix, std::process::id(), nanos));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn read_file(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

fn read_text(path: &str) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// 512 bytes that pass the DS header check (the logo CRC), and nothing else.
fn header_only_nds() -> Vec<u8> {
    let mut result = vec![0u8; 0x200];
    result[0x15C] = 0x56;
    result[0x15D] = 0xCF;
    result
}

fn zip_of(dir: &str, name: &str, entry: &str, data: &[u8]) -> String {
    let result = join_path(dir, name);
    zip_writer::write_zip_archive(&[(entry, data)], &result).unwrap();
    result
}

/// A copy of test ROM `name` in the temp dir, without a battery file.
fn staged(dir: &str, nds_roms: &str, name: &str) -> String {
    let result = join_path(dir, &extract_filename(name));
    std::fs::copy(join_path(nds_roms, name), &result).unwrap();
    let _ = std::fs::remove_file(change_file_ext(&result, "sav"));
    result
}

fn main() {
    let dir = create_temp_dir("dingbat_nds_desktop_");
    let home = std::env::var("HOME").unwrap_or_default();
    let nds_roms = std::env::var("DINGBAT_NDS_ROMS").unwrap_or(join_path(&home, ".cache/dingbat-nds/roms"));

    println!("Off: .nds files are no ROMs, as before");
    {
        check(
            !is_rom_file("game.nds") && !is_rom_file("/x/GAME.NDS"),
            "a drop or the dialog's own check takes no .nds",
        );
        check(!ROM_DIALOG_EXTS.contains(&"nds"), "the Open ROM dialog lists no .nds");
        check(ROM_DIALOG_EXTS == ["gba", "gb", "gbc", "cgb", "sgb", "zip"], "and lists what it did");
        let z = zip_of(&dir, "only_ds.zip", "game.nds", &header_only_nds());
        check(
            extract_zip_rom(&join_path(&dir, "zip-cache"), &z, &ROM_EXTS) == "",
            "a zip of a DS game has no ROM in it",
        );
        let mixed = join_path(&dir, "mixed.zip");
        let (a, b) = (header_only_nds(), vec![0u8; 0x400]);
        zip_writer::write_zip_archive(&[("a.nds", &a), ("b.gba", &b)], &mixed).unwrap();
        check(
            extract_zip_rom(&join_path(&dir, "zip-cache"), &mixed, &ROM_EXTS).ends_with("b.gba"),
            "a zip with a GBA game beside it opens the GBA game",
        );
    }

    println!("Off: the settings file is the one it was");
    {
        let mut cfg = new_config();
        check(!cfg.ds_beta, "DS beta defaults off");
        let path = join_path(&dir, "off.yml");
        save_config_file(&mut cfg, &path);
        let text = read_text(&path);
        // The key, quoted: a path in the file (the checkout's own) may hold "nds".
        check(!text.contains("\"nds\""), "a default file names nothing of the DS");
        check(text.ends_with("  sgb_border: true\n"), "and ends where it always did");
        // Keys a build without DS beta never wrote are still not written when
        // the DS's own settings are at their defaults
        let back = load_config_file(&path);
        check(
            !back.ds_beta
                && back.nds_keybindings == default_ds_keybindings()
                && back.nds_controller_bindings == default_ds_controller_bindings(),
            "and reads back with the DS's defaults",
        );
    }

    println!("Off: the DS's X and Y keys hold nothing");
    {
        let mut h = HeldInput::default();
        let d = 'd' as i32;
        let none: HashMap<i32, DsInput> = HashMap::new();
        check(
            hi::route_key(&mut h, &default_keybindings(), d, true, false, false, false, false, &none) == krNone,
            "D goes nowhere",
        );
        check(hi::held(&h) == 0 && hi::ds_held(&h) == 0, "nothing is held");
        let _ = hi::route_key(&mut h, &default_keybindings(), d, false, false, false, false, false, &none);
        // With a DS game's bindings (passed only while one runs)
        let _ = hi::route_key(
            &mut h,
            &default_keybindings(),
            d,
            true,
            false,
            false,
            false,
            false,
            &default_ds_keybindings(),
        );
        check(hi::ds_held(&h) == ds_input_bit(dsX) && hi::held(&h) == 0, "a DS game's D is X");
        check(hi::take_ds_changes(&mut h) == (ds_input_bit(dsX), 0), "the core is told X");
        let _ = hi::route_key(&mut h, &default_keybindings(), d, false, false, false, false, false, &none);
        check(
            hi::ds_held(&h) == 0 && hi::take_ds_changes(&mut h) == (0, ds_input_bit(dsX)),
            "its release lets go whatever the bindings are by then",
        );
        // A pad's X is the DS's X in a DS game, and A otherwise
        hi::pad_added(&mut h, 7);
        hi::pad_ds_button(&mut h, 7, 2, dsX, true);
        check(hi::ds_held(&h) == ds_input_bit(dsX) && hi::held(&h) == 0, "pad X holds DS X");
        hi::pad_button(&mut h, 7, 2, false, A, false);
        hi::pad_ds_button(&mut h, 7, 2, dsX, false);
        check(hi::ds_held(&h) == 0 && hi::held(&h) == 0, "and lets go");
    }

    println!("On: the settings come back");
    {
        let mut cfg = new_config();
        cfg.ds_beta = true;
        cfg.nds_bios9_path = "/b/bios9.bin".to_string();
        cfg.nds_bios7_path = "/b/bios7.bin".to_string();
        cfg.nds_firmware_path = "/b/firmware.bin".to_string();
        cfg.nds_keybindings = HashMap::from([('i' as i32, dsX), ('u' as i32, dsY)]);
        cfg.nds_controller_bindings = HashMap::new();
        let path = join_path(&dir, "on.yml");
        save_config_file(&mut cfg, &path);
        let mut back = load_config_file(&path);
        check(back.ds_beta, "DS beta");
        check(
            back.nds_bios9_path == "/b/bios9.bin"
                && back.nds_bios7_path == "/b/bios7.bin"
                && back.nds_firmware_path == "/b/firmware.bin",
            "the dumps",
        );
        check(back.nds_keybindings == cfg.nds_keybindings, "the keys");
        check(back.nds_controller_bindings.len() == 0, "no pad buttons (unbound stays unbound)");
        check(back.nds_hd == 1, "the 3D resolution stays native");
        check(same_file(&back, &cfg), "the same file");
        // Turned off again, the section goes and the file is a default one
        back.ds_beta = false;
        back.nds_bios9_path = String::new();
        back.nds_bios7_path = String::new();
        back.nds_firmware_path = String::new();
        back.nds_keybindings = default_ds_keybindings();
        back.nds_controller_bindings = default_ds_controller_bindings();
        save_config_file(&mut back, &path);
        save_config_file(&mut new_config(), &join_path(&dir, "default.yml"));
        let a_text = read_text(&path);
        let b_text = read_text(&join_path(&dir, "default.yml"));
        let a: Vec<&str> = a_text.lines().collect();
        let b: Vec<&str> = b_text.lines().collect();
        check(!read_text(&path).contains("\"nds\"") && a.len() == b.len(), "off again: no DS section");
        // A second window's DS beta survives this one's save
        let mut other = load_config_file(&path);
        other.ds_beta = true;
        save_config_file(&mut other, &path);
        back.volume = 40;
        save_config_file(&mut back, &path);
        let mut merged = load_config_file(&path);
        check(merged.ds_beta && merged.volume == 40, "another window's DS beta is kept");
        // Reset to Defaults keeps the dumps, as it keeps the GBA BIOS
        merged.nds_bios9_path = "/b/bios9.bin".to_string();
        reset_to_defaults(&mut merged);
        check(
            !merged.ds_beta && merged.nds_bios9_path == "/b/bios9.bin",
            "Reset to Defaults: DS beta off, the dumps kept",
        );
    }

    println!("The DS 3D resolution is in the file only when it is not native");
    {
        let mut cfg = new_config();
        check(cfg.nds_hd == 1, "native by default");
        let path = join_path(&dir, "hd.yml");
        cfg.nds_hd = 3;
        save_config_file(&mut cfg, &path);
        let text = read_text(&path);
        check(text.contains("\nnds:\n  hd: 3\n"), "3x is written under nds: hd");
        check(!text.contains("beta"), "on its own (DS beta is not written with it)");
        let mut back = load_config_file(&path);
        check(back.nds_hd == 3 && same_file(&back, &cfg), "and reads back");
        back.nds_hd = 1;
        save_config_file(&mut back, &path);
        save_config_file(&mut new_config(), &join_path(&dir, "hd_default.yml"));
        check(
            read_text(&path).lines().count() == read_text(&join_path(&dir, "hd_default.yml")).lines().count()
                && !read_text(&path).contains("\"nds\"")
                && !read_text(&path).contains("hd:"),
            "native again: the line goes",
        );
        std::fs::write(&path, read_text(&join_path(&dir, "hd_default.yml")) + "nds:\n  hd: 9\n").unwrap();
        check(load_config_file(&path).nds_hd == 4, "a value past 4x reads as 4x");
        let mut r = load_config_file(&path);
        reset_to_defaults(&mut r);
        check(r.nds_hd == 1, "Reset to Defaults: native");
    }

    println!("On: .nds files open");
    {
        check(ROM_DIALOG_EXTS_DS.contains(&"nds") && ROM_EXTS_DS.contains(&".nds"), "the dialog lists .nds");
        let z = join_path(&dir, "only_ds.zip");
        let got = extract_zip_rom(&join_path(&dir, "zip-cache"), &z, &ROM_EXTS_DS);
        check(got.ends_with("game.nds") && file_exists(&got), "a zip's DS game is extracted");
        check(is_nds_file(&join_path(&dir, "x.nds")), ".nds is a DS game by its name");
        std::fs::write(join_path(&dir, "renamed.bin"), header_only_nds()).unwrap();
        check(is_nds_file(&join_path(&dir, "renamed.bin")), "another name's file by its header");
        std::fs::write(join_path(&dir, "not.bin"), vec![0u8; 0x200]).unwrap();
        check(!is_nds_file(&join_path(&dir, "not.bin")), "a file without the header is not");
        check(!is_nds_file(&join_path(&dir, "zero.gba")), "a GBA name never is");
        std::fs::write(join_path(&dir, "bad.nds"), "not a DS game").unwrap();
        let bad = build_nds(&join_path(&dir, "bad.nds"), &NdsPaths::default());
        check(
            bad.game.is_none() && bad.error.len() > 0,
            &("a .nds that is no DS ROM is refused: ".to_string() + &bad.error),
        );
    }

    println!("On: the touch screen under the mouse");
    {
        // A 768x1152 picture at (16, 8)
        let view = (16, 8, 768, 1152);
        let t = touch_point(16 + 3 * 100, 8 + 3 * (192 + 50), view);
        check(t.bottom && t.x == 100 && t.y == 50, "a point on the bottom screen");
        check(!touch_point(16 + 300, 8 + 3 * 100, view).bottom, "the top screen is not touched");
        let off = touch_point(5000, 8 + 3 * 300, view);
        check(!off.bottom && off.x == 255 && off.y == 108, "off the edge: clamped");
    }

    println!("On: a DS game runs");
    if !file_exists(&join_path(&nds_roms, "homebrew-ex/dual_screen.nds")) {
        println!("  skip (no {})", join_path(&nds_roms, "homebrew-ex/dual_screen.nds"));
    } else {
        let rom = staged(&dir, &nds_roms, "homebrew-ex/dual_screen.nds");
        let flash = join_path(&join_path(&dir, "nds"), "flash.bin");
        let built = build_nds(&rom, &NdsPaths { flash: flash.clone(), ..Default::default() });
        check(built.error == "" && built.game.is_some(), &("builds: ".to_string() + &built.error));
        let mut g = built.game.unwrap();
        for _ in 0..120 {
            run_frame(&mut g, 100, true, true);
        }
        check(g.core.gpu.frame_count >= 120, "frames run");
        let mut pic: Vec<u16> = Vec::new();
        compose(&mut g, &mut pic, false);
        check(pic.len() == 256 * 384, "one 256x384 picture");
        let (mut top, mut bottom) = (0, 0);
        for i in 0..256 * 192 {
            if (pic[i] & 0x7FFF) != 0 {
                top += 1;
            }
            if (pic[256 * 192 + i] & 0x7FFF) != 0 {
                bottom += 1;
            }
        }
        check(top > 0 && bottom > 0, &format!("both screens drew: {} / {}", top, bottom));
        // Buttons, X/Y, the stylus and the lid reach the core
        press(&mut g, A, true);
        check((ds_input::keyinput(&g.core.input) & 1) == 0, "A reaches KEYINPUT");
        press(&mut g, A, false);
        press_ds_input(&mut g, dsY, true);
        check((ds_input::extkeyin(&g.core.input) & 2) == 0, "Y reaches EXTKEYIN");
        press_ds_input(&mut g, dsY, false);
        set_touch(&mut g, 100, 50, true);
        check(g.core.input.touching && g.core.input.touch_x == 100, "the stylus touches");
        set_lid(&mut g, true);
        check(g.core.input.lid_closed && !g.core.input.touching, "the lid closes and the touch lifts");
        set_touch(&mut g, 100, 50, true);
        check(!g.core.input.touching, "no touch on a closed console");
        set_lid(&mut g, false);
        check(!g.core.input.lid_closed, "and opens");
        // Save states in a slot file
        let slot = join_path(&join_path(&dir, "states"), "dual_screen.state");
        check(save_state_file(&mut g, &slot) && read_file(&slot).starts_with(b"DGBSTATE"), "a state is written");
        let stamp = savestate::state_payload(&mut g.core, false);
        for _ in 0..30 {
            run_frame(&mut g, 100, true, true);
        }
        check(
            load_state_file(&mut g, &slot) && savestate::state_payload(&mut g.core, false) == stamp,
            "and loads back",
        );
        check(
            !load_state_file(&mut g, &join_path(&dir, "nothing.state")) && last_state_reject_kind() == srkNoFile,
            "an empty slot says so",
        );
        std::fs::write(join_path(&dir, "junk.state"), "junk").unwrap();
        check(
            !load_state_file(&mut g, &join_path(&dir, "junk.state")) && last_state_reject_kind() == srkNotAState,
            "junk is not a state",
        );
        // Rewind: the aligned payloads go round the ring and back
        let mut ring = new_rewind(REWIND_CAP_BYTES, REWIND_INTERVAL, 0);
        let mut marks: Vec<Vec<u8>> = Vec::new();
        for i in 0..40 {
            run_frame(&mut g, 100, true, true);
            if ring.maybe_push(&mut *g.core, &mut |n: &mut Nds| savestate::state_payload(n, true), None) {
                marks.push(savestate::state_payload(&mut g.core, false));
            }
        }
        check(ring.len() >= 3, &format!("rewind keeps snapshots: {}", ring.len()));
        let _ = ring.pop();
        let back = ring.pop().unwrap();
        check(
            back.len() > 0
                && savestate::load_own_payload(&mut g.core, &back, true)
                && savestate::state_payload(&mut g.core, false) == marks[marks.len() - 2],
            "a popped snapshot is the frame it was",
        );
        // The battery file and the firmware flash
        check(flush(&mut g) == "" && !file_exists(&g.save_path), "nothing written while nothing changed");
        g.core.cart.backup.data = vec![0u8; 512];
        g.core.cart.backup.data[3] = 0x5A;
        g.core.cart.backup.dirty = true;
        g.core.spi.firmware_dirty = true;
        g.core.spi.firmware[0x3FE00 + 6] = 0x41; // the nickname's first letter
        check(
            flush(&mut g) == "" && file_exists(&g.save_path) && file_exists(&flash),
            "the chip and the flash are written",
        );
        check(
            read_file(&g.save_path).len() == 512 && read_file(&g.save_path)[3] == 0x5A,
            "the battery file is the chip",
        );
        let again = build_nds(&rom, &NdsPaths { flash: flash.clone(), ..Default::default() }).game;
        check(
            again.is_some()
                && again.as_ref().unwrap().core.cart.backup.data.len() > 0
                && again.as_ref().unwrap().core.cart.backup.data[3] == 0x5A,
            "the next boot starts from it",
        );
        check(again.as_ref().unwrap().core.spi.firmware[0x3FE00 + 6] == 0x41, "and from the flash the last game wrote");
    }

    println!("On: HD 3D (the 3D resolution)");
    if !file_exists(&join_path(&nds_roms, "built/Simple_Quad.nds")) {
        println!("  skip (no {})", join_path(&nds_roms, "built/Simple_Quad.nds"));
    } else {
        let rom = staged(&dir, &nds_roms, "built/Simple_Quad.nds");
        let plain = build_nds(&rom, &NdsPaths::default()).game;
        let g = build_nds(&rom, &NdsPaths::default()).game;
        check(plain.is_some() && g.is_some(), "builds");
        let (mut plain, mut g) = (plain.unwrap(), g.unwrap());
        check(hd_scale(&mut g) == 1 && screen_size(&mut g) == (256, 384), "native: 256x384");
        check(
            top_screen(&g).as_ptr() == g.core.gpu.top.as_ptr()
                && bottom_screen(&g).as_ptr() == g.core.gpu.bottom.as_ptr(),
            "the presenter uploads the 1x screens",
        );
        for _ in 0..30 {
            run_frame(&mut plain, 100, true, true);
            run_frame(&mut g, 100, true, true);
        }
        set_hd(&mut g, 2);
        check(hd_scale(&mut g) == 2 && screen_size(&mut g) == (512, 768), "2x: a 512x768 picture");
        check(
            g.core.gpu.hd_top.len() == 512 * 384
                && g.core.gpu.hd_bottom.len() == 512 * 384
                && top_screen(&g).as_ptr() == g.core.gpu.hd_top.as_ptr()
                && bottom_screen(&g).as_ptr() == g.core.gpu.hd_bottom.as_ptr(),
            "the presenter uploads the HD screens, 512x384 each",
        );
        let (mut pic, mut hd): (Vec<u16>, Vec<u16>) = (Vec::new(), Vec::new());
        compose(&mut g, &mut pic, false);
        compose(&mut g, &mut hd, true);
        let mut scaled_up = true;
        for y in 0..768 {
            for x in 0..512 {
                if hd[y * 512 + x] != pic[(y / 2) * 256 + x / 2] {
                    scaled_up = false;
                }
            }
        }
        check(
            hd.len() == 512 * 768 && scaled_up,
            "turned on, the HD picture is the 1x one scaled up until a frame draws",
        );
        for _ in 0..30 {
            run_frame(&mut plain, 100, true, true);
            run_frame(&mut g, 100, true, true);
        }
        let mut want: Vec<u16> = Vec::new();
        compose(&mut plain, &mut want, false);
        compose(&mut g, &mut pic, false);
        // (Not the whole state: two boots differ by the wall clock's RTC)
        check(pic == want, "the 1x screens are what they are without HD");
        compose(&mut g, &mut hd, true);
        let (mut sharper, mut lit) = (0, 0);
        for y in 0..768 {
            for x in 0..512 {
                let v = hd[y * 512 + x];
                if (v & 0x7FFF) != 0 {
                    lit += 1;
                }
                if v != pic[(y / 2) * 256 + x / 2] {
                    sharper += 1;
                }
            }
        }
        check(lit > 0 && sharper > 0, &format!("the 3D is drawn at 2x: {} dots finer than 1x", sharper));
        // States, rewind: the scale is kept
        let slot = join_path(&join_path(&dir, "states"), "Simple_Quad.state");
        check(save_state_file(&mut g, &slot), "a state is written");
        for _ in 0..5 {
            run_frame(&mut g, 100, true, true);
        }
        check(
            load_state_file(&mut g, &slot)
                && hd_scale(&mut g) == 2
                && screen_size(&mut g) == (512, 768)
                && g.core.gpu.hd_top.len() == 512 * 384,
            "a state load keeps 2x",
        );
        let snap = rewind_payload(&mut g);
        for _ in 0..5 {
            run_frame(&mut g, 100, true, true);
        }
        check(rewind_apply(&mut g, &snap) && hd_scale(&mut g) == 2, "a rewind keeps 2x");
        run_frame(&mut g, 100, true, true);
        check(g.core.gpu.hd_top.len() == 512 * 384, "and the next frame draws at 2x");
        set_hd(&mut g, 1);
        check(
            hd_scale(&mut g) == 1
                && screen_size(&mut g) == (256, 384)
                && top_screen(&g).as_ptr() == g.core.gpu.top.as_ptr(),
            "back to native: 256x384",
        );
        compose(&mut g, &mut hd, true);
        check(hd.len() == 256 * 384, "and the screenshot is 1x");
        set_hd(&mut g, 7);
        check(hd_scale(&mut g) == 4 && screen_size(&mut g) == (1024, 1536), "past 4x is 4x");
    }

    std::fs::remove_dir_all(&dir).unwrap();
    let failures = FAILURES.with(|f| f.get());
    if failures > 0 {
        println!("{} failure(s)", failures);
        std::process::exit(1);
    }
    println!("all passed");
}
