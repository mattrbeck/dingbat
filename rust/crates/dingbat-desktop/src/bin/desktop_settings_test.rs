//! Unit tests for the desktop app's settings (config.rs). Whatever the
//! Settings window can store must come back from the file unchanged (guards a
//! keypad key binding dropped on the next start); a save must keep what a
//! second dingbat window saved, never overwrite a file it could not read, and
//! never raise; the command line's BIOS options must hold for one run only,
//! and a BIOS mode that needs a file must fall back to HLE when there is none.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::collections::HashMap;
use std::fs;

use dingbat_core::common::input::Input;
use dingbat_desktop::config::*;
use dingbat_desktop::window_restore::*;

fn check(failures: &mut isize, cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}", msg);
        *failures += 1;
    }
}

fn create_temp_dir(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let p = std::env::temp_dir().join(format!("{}{}_{}", prefix, std::process::id(), nanos));
    fs::create_dir_all(&p).unwrap();
    p.to_string_lossy().into_owned()
}

/// `a` joined with `b`.
fn j(a: &str, b: &str) -> String {
    if a.ends_with('/') { format!("{}{}", a, b) } else { format!("{}/{}", a, b) }
}

fn read_file(path: &str) -> String {
    fs::read_to_string(path).unwrap()
}

fn file_exists_(path: &str) -> bool {
    file_exists(path)
}

const KP_8: i32 = 0x40000060; // SDLK_KP_8: no config-file name
const E_ACUTE: i32 = 233; // a French keyboard's e-acute key

/// Every field the file carries.
fn same_settings(a: &Config, b: &Config) -> bool {
    a.explorer_dir == b.explorer_dir
        && a.keybindings == b.keybindings
        && a.controller_bindings == b.controller_bindings
        && a.recents == b.recents
        && a.run_bios == b.run_bios
        && a.bios_path == b.bios_path
        && a.gb_bootrom_path == b.gb_bootrom_path
        && a.gb_rumble == b.gb_rumble
        && a.use_hle == b.use_hle
        && a.hle_after_bios == b.hle_after_bios
        && a.volume == b.volume
        && a.mute == b.mute
        && a.color_correction == b.color_correction
        && a.video_filter == b.video_filter
        && a.lcd_response == b.lcd_response
        && a.preserve_aspect == b.preserve_aspect
        && a.sgb_enable == b.sgb_enable
        && a.sgb_border == b.sgb_border
        && a.rewind == b.rewind
        && a.pitch_correct_ff == b.pitch_correct_ff
        && a.audio_lowpass == b.audio_lowpass
        && a.fifo_interp == b.fifo_interp
        && a.mp2k_hle == b.mp2k_hle
        && a.frame_size == b.frame_size
        && a.fullscreen == b.fullscreen
}

fn get_or(t: &HashMap<i32, Input>, k: i32, d: Input) -> Input {
    *t.get(&k).unwrap_or(&d)
}

fn main() {
    let mut failures: isize = 0;
    let f = &mut failures;
    let dir = create_temp_dir("dingbat_settings_");

    println!("Key bindings survive a restart");
    {
        let path = j(&dir, "roundtrip.json");
        let mut cfg = Config::with_defaults();
        // The widget unbinds the key an input had when it takes a new one
        cfg.keybindings = HashMap::new();
        for (k, v) in default_keybindings() {
            if v != Input::UP && v != Input::A {
                cfg.keybindings.insert(k, v);
            }
        }
        cfg.keybindings.insert(KP_8, Input::UP);
        cfg.keybindings.insert(E_ACUTE, Input::A);
        cfg.save_config_file(&path);
        let back = load_config_file(&path);
        check(f, get_or(&back.keybindings, KP_8, Input::R) == Input::UP, "keypad 8 still bound to UP");
        check(f, get_or(&back.keybindings, E_ACUTE, Input::R) == Input::A, "e-acute still bound to A");
        check(f, back.keybindings == cfg.keybindings, "every binding comes back");
        cfg.keybindings = HashMap::new();
        cfg.controller_bindings = HashMap::new();
        cfg.save_config_file(&path);
        let back = load_config_file(&path);
        check(f, back.keybindings.is_empty() && back.controller_bindings.is_empty(), "every key unbound stays unbound");
    }

    println!("Every stored setting round-trips");
    {
        let path = j(&dir, "fields.json");
        let mut cfg = Config::with_defaults();
        cfg.explorer_dir = j(&dir, "roms: \"odd\" #name");
        cfg.recents = vec![j(&dir, "a b.gba"), j(&dir, "c-d.gb")];
        cfg.run_bios = true;
        cfg.bios_path = j(&dir, "gba_bios.bin");
        cfg.gb_bootrom_path = j(&dir, "cgb_boot.bin");
        cfg.gb_rumble = false;
        cfg.use_hle = false;
        cfg.hle_after_bios = true;
        cfg.volume = 37;
        cfg.mute = true;
        cfg.color_correction = false;
        cfg.video_filter = VideoFilter::Xbr;
        cfg.lcd_response = true;
        cfg.preserve_aspect = false;
        cfg.sgb_enable = true;
        cfg.sgb_border = false;
        cfg.rewind = false;
        cfg.pitch_correct_ff = true;
        cfg.audio_lowpass = true;
        cfg.fifo_interp = false;
        cfg.mp2k_hle = true;
        cfg.fullscreen = true;
        cfg.keybindings = homerow_keybindings();
        cfg.keybindings.insert(KP_8, Input::SELECT);
        cfg.controller_bindings = HashMap::from([(0i32, Input::B), (1i32, Input::A)]);
        cfg.save_config_file(&path);
        check(f, same_settings(&load_config_file(&path), &cfg), "load(save(cfg)) = cfg");
        Config::with_defaults().save_config_file(&path);
        check(f, same_settings(&load_config_file(&path), &Config::with_defaults()), "defaults round-trip too");
    }

    println!("Two windows: each save keeps the other window's changes");
    {
        // Two dingbat processes read the file at start; a save must not write its
        // whole, stale copy over the other's changes.
        let path = j(&dir, "two.json");
        Config::with_defaults().save_config_file(&path);
        let mut a = load_config_file(&path);
        let mut b = load_config_file(&path);
        a.volume = 40;
        a.save_config_file(&path);
        b.keybindings.insert(KP_8, Input::START);
        b.save_config_file(&path);
        let mut back = load_config_file(&path);
        check(f, back.volume == 40, "A's volume survives B's save");
        check(f, get_or(&back.keybindings, KP_8, Input::R) == Input::START, "B's binding is saved");
        // A saves again (its recents change): B's binding stays, A still has no
        // copy of it in memory.
        a.recents = vec!["/roms/x.gba".to_string()];
        a.save_config_file(&path);
        back = load_config_file(&path);
        check(f, get_or(&back.keybindings, KP_8, Input::R) == Input::START, "B's binding survives A's next save");
        check(f, back.recents == vec!["/roms/x.gba".to_string()] && back.volume == 40, "A's own changes are there");
        // A key both changed: the later save wins, as with one window.
        b.volume = 70;
        b.save_config_file(&path);
        check(f, load_config_file(&path).volume == 70, "the later change to one key wins");
    }

    println!("A damaged file is moved aside, never overwritten");
    {
        let path = j(&dir, "bad.json");
        const GARBAGE: &str = "keybindings: [unclosed\n  volume: {\n";
        fs::write(&path, GARBAGE).unwrap();
        let mut cfg = load_config_file(&path);
        check(f, cfg.volume == 100 && cfg.notice.len() > 0, "defaults, and a notice for the user");
        check(f, !file_exists_(&path), "the damaged file is gone from the settings path");
        check(
            f,
            file_exists_(&format!("{}.bad", path)) && read_file(&format!("{}.bad", path)) == GARBAGE,
            "kept byte for byte as .bad",
        );
        cfg.volume = 55;
        cfg.save_config_file(&path);
        check(f, load_config_file(&path).volume == 55, "the next save writes a good file");
        check(f, read_file(&format!("{}.bad", path)) == GARBAGE, "and leaves the old one alone");
        // Damaged while running: the save moves it aside too, and a second damaged
        // file does not replace the first.
        fs::write(&path, format!("{}#2", GARBAGE)).unwrap();
        cfg.notice = String::new();
        cfg.save_config_file(&path);
        check(f, load_config_file(&path).volume == 55 && cfg.notice.len() > 0, "a save over a damaged file says so");
        check(
            f,
            read_file(&format!("{}.bad2", path)) == format!("{}#2", GARBAGE)
                && read_file(&format!("{}.bad", path)) == GARBAGE,
            "each damaged file keeps its own name",
        );
    }

    println!("A settings folder that cannot be written");
    {
        // The parent is a plain file, so no folder can be created there (this
        // holds for any user, root included).
        let blocker = j(&dir, "not_a_dir");
        fs::write(&blocker, "").unwrap();
        let path = j(&blocker, "dingbat.json");
        let mut cfg = Config::with_defaults();
        // save_config_file returns nothing and cannot fail; a panic would
        // abort the test.
        let raised = false;
        cfg.save_config_file(&path);
        check(f, !raised, "save_config does not raise");
        check(f, cfg.save_error.len() > 0 && cfg.notice.len() > 0, "the failure is kept and reported");
        cfg.notice = String::new();
        cfg.save_config_file(&path);
        check(f, !raised && cfg.notice.len() == 0, "reported once, not on every save");
        cfg.save_config_file(&j(&dir, "writable.json"));
        check(f, cfg.save_error.len() == 0, "a later good write clears it");
        cfg.save_config_file(&path);
        check(f, cfg.notice.len() > 0, "and a new failure is reported again");
    }

    println!("A value of the wrong type falls back; the rest of the file holds");
    {
        let path = j(&dir, "types.json");
        let text = r#"{"volume": "loud", "mute": 3, "color_correction": null, "frame_size": 2.5,
            "rewind": false, "keybindings": {"up": "up", "nokey": "a", "z": "jump", "x": 1},
            "controller_bindings": [1], "recents": ["/a.gba", 7], "gba": 5, "gb": {"rumble": "no"},
            "nds": {"hd": "3", "beta": 1, "bios9": "/b/bios9.bin"}, "volume_db": -3}"#;
        fs::write(&path, text).unwrap();
        let cfg = load_config_file(&path);
        let d = Config::with_defaults();
        check(f, cfg.notice.is_empty() && !cfg.rewind, "the file is read");
        check(f, cfg.volume == 100 && cfg.frame_size == 3, "a number that is not a whole one: the default");
        check(f, !cfg.mute && cfg.color_correction, "a switch that is not true or false: as it was read before");
        check(
            f,
            cfg.keybindings == HashMap::from([(0x40000052, Input::UP)]),
            "only the bindings that name a key and an input",
        );
        check(f, cfg.controller_bindings == d.controller_bindings, "a table that is not one: the defaults");
        check(f, cfg.recents == vec!["/a.gba".to_string()], "only the recents that are paths");
        check(f, cfg.use_hle && cfg.gb_rumble, "a section that is not one, and a setting in one: defaults");
        check(f, cfg.nds_hd == 1 && !cfg.ds_beta && cfg.nds_bios9_path == "/b/bios9.bin", "the DS's too");
        fs::write(&path, format!("\u{FEFF}{}", r#"{"volume": 9}"#)).unwrap();
        check(f, load_config_file(&path).volume == 9, "a byte-order mark is read past");
    }

    println!("A hostile file is refused, not a crash");
    {
        let deep = |n: usize| format!(r#"{{"x": {}{}}}"#, "[".repeat(n), "]".repeat(n));
        check(f, parse_config_text(&deep(100)).is_some(), "100 deep is read");
        check(f, parse_config_text(&deep(1_000_000)).is_none(), "a million deep is not read");
        check(f, parse_config_text(&r#"{"a":"#.repeat(1_000_000)).is_none(), "nor a million open objects");
        check(
            f,
            parse_config_text("[1]").is_none() && parse_config_text("").is_none(),
            "nor a file that is not an object",
        );
        let path = j(&dir, "deep.json");
        fs::write(&path, deep(1_000_000)).unwrap();
        let cfg = load_config_file(&path);
        check(f, cfg.notice.len() > 0 && file_exists_(&format!("{}.bad", path)), "it is moved aside, with a notice");
    }

    println!("Command-line BIOS options hold for one run");
    {
        let path = j(&dir, "cli.json");
        let bios = j(&dir, "gba_bios.bin");
        fs::write(&bios, vec![0u8; 0x4000]).unwrap();
        let mut chosen = Config::with_defaults();
        chosen.bios_path = bios.clone();
        chosen.use_hle = false; // Settings: real BIOS, with the intro
        chosen.run_bios = true;
        chosen.save_config_file(&path);
        // `dingbat --hle game.gba`, and that run loads a ROM (which saves)
        let mut cfg = load_config_file(&path);
        let boot = cfg.boot_settings(&BootOverrides { use_hle: true, ..Default::default() });
        check(f, boot.use_hle && !boot.run_bios, "--hle boots HLE without the intro");
        cfg.save_config_file(&path);
        let next = load_config_file(&path);
        check(
            f,
            !next.use_hle && next.run_bios && next.bios_path == bios,
            "the next start still has the real BIOS the user chose",
        );
        let skip = next.boot_settings(&BootOverrides { run_bios: Some(false), ..Default::default() });
        check(f, !skip.run_bios && !skip.use_hle, "--skip-bios skips a saved intro");
        check(
            f,
            Config::with_defaults()
                .boot_settings(&BootOverrides { run_bios: Some(true), bios_path: bios.clone(), ..Default::default() })
                .run_bios,
            "--run-bios with a BIOS argument runs the intro",
        );
        let arg =
            Config::with_defaults().boot_settings(&BootOverrides { bios_path: bios.clone(), ..Default::default() });
        check(f, arg.bios_path == bios && !arg.use_hle, "a BIOS argument means the real BIOS");
        check(
            f,
            (&BootOverrides { use_hle: true, run_bios: Some(false), ..Default::default() }).describe()
                == "--hle, --skip-bios",
            "the Settings window names the overrides",
        );
    }

    println!("Real BIOS or the intro without a BIOS file falls back to HLE");
    {
        let mut cfg = Config::with_defaults();
        cfg.use_hle = false; // "Real BIOS", no file set
        let mut boot = cfg.boot_settings(&BootOverrides::default());
        check(f, boot.use_hle && !boot.run_bios && boot.note.len() > 0, "real BIOS, no file: HLE, and says why");
        cfg.use_hle = true;
        cfg.run_bios = true; // "Run BIOS intro", no file set
        boot = cfg.boot_settings(&BootOverrides::default());
        check(f, boot.use_hle && !boot.run_bios && boot.note.len() > 0, "intro, no file: skipped, and says why");
        check(f, boot.gb_run_bios, "the GB boot ROM setting is left alone");
        cfg.run_bios = false;
        cfg.use_hle = false;
        cfg.hle_after_bios = true; // "Real BIOS init, HLE SWI calls"
        cfg.bios_path = j(&dir, "moved_away.bin");
        boot = cfg.boot_settings(&BootOverrides::default());
        check(f, boot.use_hle && boot.note.len() > 0, "BIOS init + HLE, file missing: HLE");
        cfg.bios_path = j(&dir, "gba_bios.bin");
        boot = cfg.boot_settings(&BootOverrides::default());
        check(f, !boot.use_hle && boot.hle_after_bios && boot.note.len() == 0, "with the file: as configured");
        check(
            f,
            Config::with_defaults().boot_settings(&BootOverrides::default()).note.len() == 0,
            "HLE with no file needs no note",
        );
    }

    println!("Reset to Defaults resets every setting and keeps the user's data");
    {
        let mut cfg = Config::with_defaults();
        cfg.explorer_dir = j(&dir, "roms");
        cfg.recents = vec![j(&dir, "a.gba")];
        cfg.bios_path = j(&dir, "gba_bios.bin");
        cfg.gb_bootrom_path = j(&dir, "dmg_boot.bin");
        cfg.keybindings = homerow_keybindings();
        cfg.controller_bindings = HashMap::from([(0i32, Input::B)]);
        cfg.run_bios = true;
        cfg.use_hle = false;
        cfg.hle_after_bios = true;
        cfg.gb_rumble = false;
        cfg.volume = 12;
        cfg.mute = true;
        cfg.color_correction = false;
        cfg.video_filter = VideoFilter::Grid;
        cfg.lcd_response = true;
        cfg.preserve_aspect = false;
        cfg.sgb_enable = true;
        cfg.sgb_border = false;
        cfg.rewind = false;
        cfg.pitch_correct_ff = true;
        cfg.audio_lowpass = true;
        cfg.fifo_interp = false;
        cfg.mp2k_hle = true;
        cfg.frame_size = 5;
        cfg.fullscreen = true;
        cfg.reset_to_defaults();
        let mut want = Config::with_defaults();
        want.fullscreen = true; // where the window is, not a setting
        want.explorer_dir = j(&dir, "roms");
        want.recents = vec![j(&dir, "a.gba")];
        want.bios_path = j(&dir, "gba_bios.bin");
        want.gb_bootrom_path = j(&dir, "dmg_boot.bin");
        check(f, cfg.fifo_interp, "Audio interpolation back on");
        check(
            f,
            same_settings(&cfg, &want) && cfg.frame_size == want.frame_size,
            "every other setting is the default; paths and recents kept",
        );
    }

    println!("Frame size is saved");
    {
        let path = j(&dir, "frame.json");
        let mut cfg = Config::with_defaults();
        cfg.frame_size = 6;
        cfg.save_config_file(&path);
        check(f, load_config_file(&path).frame_size == 6, "6x comes back");
        fs::write(&path, r#"{"frame_size": 99}"#).unwrap();
        check(f, load_config_file(&path).frame_size == 8, "a hand-edited size is clamped");
    }

    println!("A key this build no longer knows is ignored and dropped on the next save");
    {
        let path = j(&dir, "retired.json");
        fs::write(&path, r#"{"speed_mode": true, "rewind": false}"#).unwrap();
        let mut cfg = load_config_file(&path);
        check(f, cfg.notice.len() == 0 && !cfg.rewind, "the file loads; its other keys hold");
        cfg.volume = 50;
        cfg.save_config_file(&path);
        check(f, !read_file(&path).contains("speed_mode"), "the retired key is gone after a save");
        check(f, read_file(&path).contains("\n  \"volume\": 50,\n"), "one setting a line, to edit by hand");
        check(f, !load_config_file(&path).rewind, "the kept keys survive the save");
    }

    println!("The Settings window's X asks only when Apply would change the file");
    {
        // has_unapplied_edits applies the widgets to a copy of cfg and compares
        // what save_config would write.
        let mut cfg = load_config_file(&j(&dir, "none.json"));
        cfg.keybindings.insert(KP_8, Input::SELECT);
        let mut pending = cfg.clone();
        check(f, pending.same_file(&cfg), "an untouched copy: nothing to ask about");
        pending.keybindings.insert(E_ACUTE, Input::A);
        pending.controller_bindings.insert(3, Input::START);
        check(
            f,
            !cfg.keybindings.contains_key(&E_ACUTE) && cfg.controller_bindings[&3] == Input::B,
            "the copy's edits never reach the live settings",
        );
        check(f, !pending.same_file(&cfg), "a new binding is an edit");
        // The widget rebuilds its tables on Apply: order must not count
        pending = cfg.clone();
        pending.keybindings = HashMap::new();
        let mut pairs: Vec<(i32, Input)> = vec![];
        for (k, v) in cfg.keybindings.iter() {
            pairs.push((*k, *v));
        }
        for i in (0..=pairs.len() as isize - 1).rev() {
            pending.keybindings.insert(pairs[i as usize].0, pairs[i as usize].1);
        }
        check(f, pending.same_file(&cfg), "the same bindings made in another order: no edit");
        // Every field a Settings tab writes
        let edited = |change: &dyn Fn(&mut Config)| -> bool {
            let mut p = cfg.clone();
            change(&mut p);
            !p.same_file(&cfg)
        };
        check(f, edited(&|c| c.bios_path = "/x/gba_bios.bin".to_string()), "BIOS file");
        check(f, edited(&|c| c.run_bios = true), "Run BIOS intro");
        check(f, edited(&|c| c.use_hle = false), "SWI handling: real BIOS");
        check(f, edited(&|c| c.hle_after_bios = true), "SWI handling: BIOS init + HLE");
        check(f, edited(&|c| c.video_filter = VideoFilter::Hq4x), "Filter");
        check(f, edited(&|c| c.lcd_response = true), "LCD response");
        check(f, edited(&|c| c.preserve_aspect = false), "Preserve aspect ratio");
        check(f, edited(&|c| c.sgb_enable = true), "Super Game Boy mode");
        check(f, edited(&|c| c.sgb_border = false), "Show SGB border");
        check(f, edited(&|c| c.gb_rumble = false), "Rumble");
        check(
            f,
            edited(&|c| {
                c.keybindings.remove(&KP_8);
            }),
            "an unbound key",
        );
        check(
            f,
            edited(&|c| {
                c.controller_bindings.insert(0, Input::R);
            }),
            "a pad button",
        );
    }

    println!("Fullscreen at start follows the platform");
    {
        let path = j(&dir, "fs.json");
        let mut cfg = Config::with_defaults();
        check(f, !cfg.fullscreen, "a fresh install starts in a window");
        cfg.fullscreen = true;
        cfg.save_config_file(&path);
        check(f, load_config_file(&path).fullscreen, "quitting fullscreen is remembered");
        check(f, start_fullscreen(true, true), "quit fullscreen, windows restored: fullscreen");
        check(f, !start_fullscreen(true, false), "quit fullscreen, windows closed at quit: a window");
        check(f, !start_fullscreen(false, true) && !start_fullscreen(false, false), "quit in a window: a window");
        // macOS "Close windows when quitting an application": the key is its inverse
        check(f, restores_windows(true, true), "NSQuitAlwaysKeepsWindows = 1 (switch off): restore");
        check(f, !restores_windows(false, true), "NSQuitAlwaysKeepsWindows = 0 (switch on): do not");
        check(f, !restores_windows(true, false), "never set: do not");
        #[cfg(target_os = "macos")]
        {
            // The CoreFoundation read agrees with what `defaults` says for this user
            // Through the shell, with stderr folded into the output.
            let (text, code) = match std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg("defaults read -g NSQuitAlwaysKeepsWindows 2>&1")
                .output()
            {
                Ok(o) => (String::from_utf8_lossy(&o.stdout).into_owned(), o.status.code().unwrap_or(-1)),
                Err(_) => (String::new(), -1),
            };
            let want = code == 0 && text.trim() == "1";
            check(
                f,
                system_restores_windows() == want,
                &format!("system_restores_windows() = {} as `defaults read -g` gives", want),
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            check(f, system_restores_windows(), "Windows and Linux restore");
        }
    }

    println!("Fullscreen the OS entered or left is taken up; the window fits the game after");
    {
        // The app's side of track_fullscreen (app_load.rs), one reading per window
        // resize. `believed` is app.fullscreen (the checkmark, the saved flag).
        let mut believed = false;
        let mut t = FullscreenTrack::default();
        fn reading(t: &mut FullscreenTrack, believed: &mut bool, real: bool) -> FullscreenChange {
            let result = observe(t, real, *believed);
            if result != fcNone {
                *believed = real; // remember_fullscreen
            }
            result
        }
        // macOS's green button, both ways
        check(f, reading(&mut t, &mut believed, false) == fcNone, "a resize in a window: nothing");
        check(f, reading(&mut t, &mut believed, true) == fcEntered && believed, "green button in: fullscreen, checked");
        check(f, reading(&mut t, &mut believed, true) == fcNone, "a resize while fullscreen: nothing");
        check(f, reading(&mut t, &mut believed, false) == fcLeft && !believed, "green button out: a window, unchecked");
        // The menu's own toggle lands late: a resize read before the Space is up
        // must not turn it back off
        believed = true; // set_fullscreen(true)
        check(
            f,
            reading(&mut t, &mut believed, false) == fcNone && believed,
            "the menu's fullscreen survives a stale resize",
        );
        check(f, reading(&mut t, &mut believed, true) == fcNone && believed, "and stays when the Space is up");
        // A Game Boy game loaded while fullscreen (resize_to_output defers), then
        // the menu leaves: the window is sized when it is a window again
        t.refit = true;
        believed = false; // set_fullscreen(false)
        check(f, !take_refit(&mut t, true), "not sized while still fullscreen");
        check(
            f,
            reading(&mut t, &mut believed, false) == fcNone && take_refit(&mut t, false),
            "sized once it is a window",
        );
        check(f, !take_refit(&mut t, false), "sized once");
        // ...and when the green button leaves
        check(f, reading(&mut t, &mut believed, true) == fcEntered, "green button in again");
        t.refit = true;
        check(
            f,
            reading(&mut t, &mut believed, false) == fcLeft && take_refit(&mut t, false),
            "green button out after a GB load: sized to the GB picture",
        );
        // Started fullscreen: the window is created windowed and animates in
        let mut t2 = FullscreenTrack::default();
        check(
            f,
            observe(&mut t2, false, true) == fcNone && observe(&mut t2, true, true) == fcNone,
            "starting fullscreen is not undone by the first resize",
        );
    }

    {
        // Defaults rev 2 turned pitch_correct_ff and audio_lowpass on. A file from
        // before it wrote `false` for both with every save, so it takes the new
        // defaults; once rewritten at rev 2, a `false` is the user's and stays.
        let path = j(&dir, "rev.json");
        fs::write(&path, r#"{"volume": 40, "pitch_correct_ff": false, "audio_lowpass": false}"#).unwrap();
        let mut old = load_config_file(&path);
        check(
            f,
            old.pitch_correct_ff && old.audio_lowpass && old.volume == 40,
            "a rev-1 file takes the new audio defaults and keeps the rest",
        );
        old.volume = 41;
        old.save_config_file(&path);
        let text = read_file(&path);
        check(
            f,
            text.contains("\"defaults_rev\": 2")
                && text.contains("\"pitch_correct_ff\": true")
                && text.contains("\"audio_lowpass\": true"),
            "the next save writes them at rev 2",
        );
        let mut again = load_config_file(&path);
        again.pitch_correct_ff = false;
        again.audio_lowpass = false;
        again.save_config_file(&path);
        let back = load_config_file(&path);
        check(f, !back.pitch_correct_ff && !back.audio_lowpass, "turned off at rev 2, they stay off");
        check(
            f,
            Config::with_defaults().pitch_correct_ff && Config::with_defaults().audio_lowpass,
            "a fresh install starts with both on",
        );
    }

    let _ = fs::remove_dir_all(&dir);

    if failures > 0 {
        println!("{} check(s) failed", failures);
        std::process::exit(1);
    }
    println!("ok");
}
