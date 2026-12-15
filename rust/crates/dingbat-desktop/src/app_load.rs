//! src/dingbat.nim lines 246-929: ROM Loading, Input log, Save States, Cheats.
use super::*;
use dingbat_core::gba::GbaReg16;
use std::io::Write;

// ──────────────────────────── ROM Loading ────────────────────────────

pub fn flush_saves(app: &mut App) {
    // Call before a core is dropped (switch, Reset) and at quit. A failure is
    // the core's to log and poll_battery_notice's to show.
    let (g, b) = emus!(app);
    let _ = flush_batteries(g, b);
    if app.nds.is_some() {
        let _ = nds_game::flush(app.nds.as_mut().unwrap());
    }
}

pub fn apply_color_correction(app: &mut App) {
    // The correction models the GBA and GBC panels: never on a DS's own.
    app.look.color_correct = app.cfg.color_correction && app.emu_kind != ekNDS;
}

// Black-and-white game palette: Night's, the web and iOS default (web
// GB_DEFAULT_SHADES), lightest first, 0xRRGGBB. The core's greys are codes.
pub const DMG_SHADES: [u32; 4] = [0xF7F3FFu32, 0xC6B0FFu32, 0xA26FCFu32, 0x3A2463u32];

pub fn dmg_shades_on(app: &mut App) -> bool {
    // A black-and-white game, not under SGB colour (whose palettes' white and
    // black are the grey codes too): web gbMonoPanel and !sgbActive.
    app.emu_kind == ekGB
        && gb_emu!(app).is_some()
        && !gb_emu!(app).unwrap().cgb_enabled
        && !(gb_emu!(app).unwrap()).sgb_active()
}

pub fn dmg_shade_rgb(v: u16) -> [u8; 3] {
    // A grey code's palette colour; v must be one of DMG_COLORS (or an old
    // state's OLD_DMG_COLORS).
    let mut s = gb::dmg_shade(v);
    if s < 0 {
        s = match gb::OLD_DMG_COLORS.iter().position(|&x| x == (v & 0x7FFFu16)) {
            Some(i) => i as isize,
            None => -1,
        };
    }
    let c = DMG_SHADES[s as usize];
    [(c >> 16) as u8, ((c >> 8) & 0xFF) as u8, (c & 0xFF) as u8]
}

pub fn sgb_border_active(app: &mut App) -> bool {
    // The last condition keeps the window from resizing for a cart that
    // colours its screen but ships no border art.
    app.emu_kind == ekGB
        && gb_emu!(app).is_some()
        && app.cfg.sgb_enable
        && app.cfg.sgb_border
        && (gb_emu!(app).unwrap()).sgb_has_border()
}

pub fn output_size(app: &mut App) -> (isize, isize) {
    // The picture's native size, which is what the window is sized from and
    // what the aspect is preserved against. 256x224 only while a border is
    // actually on screen.
    match app.emu_kind {
        ekGBA => (GBA_W, GBA_H),
        ekGB => {
            if sgb_border_active(app) {
                (gb::SGB_BORDER_W as isize, gb::SGB_BORDER_H as isize)
            } else {
                (GB_W, GB_H)
            }
        }
        ekNDS => (NDS_W as isize, NDS_H as isize),
        ekNone => (GBA_W, GBA_H),
    }
}

pub fn window_units(window: &Window, s: isize) -> f64 {
    // Window units per native pixel at Frame size s: s times the UI scale,
    // rounded to whole back-buffer pixels so every native pixel is the same
    // size. Windows and X11 size windows in pixels, so the UI scale applies
    // there (3x at 125% is 3.75x, made 4x). A fractional density (Wayland at
    // 125%) is made whole the same way. On macOS, or Windows at 100%, this is s.
    let mut d = get_window_pixel_density(window) as f64;
    if d <= 0.0 {
        d = 1.0;
    }
    f64::max(1.0, (s as f64 * ui_scale() as f64 * d).round()) / d
}

pub fn window_scale(app: &mut App) -> isize {
    // Frame size, except a DS picture takes the largest multiple that fits the
    // screen's usable height, title bar allowed for.
    if app.emu_kind != ekNDS {
        return app.scale;
    }
    let mut r = SDL_Rect::default();
    if !get_display_usable_bounds(get_display_for_window(app.window.as_ref().unwrap()), &mut r) {
        return app.scale;
    }
    let mut result = app.scale;
    while result > 1 && NDS_H as f64 * window_units(app.window.as_ref().unwrap(), result) + 40.0 * ui_scale() as f64 > r.h as f64
    {
        result -= 1;
    }
    result
}

pub fn set_window_to(app: &mut App, w: isize, h: isize, s: isize) {
    // Size the window to s times a native w x h picture (window_units).
    let k = window_units(app.window.as_ref().unwrap(), s);
    let _ = set_window_size(app.window.as_ref().unwrap(), (w as f64 * k).round() as i32, (h as f64 * k).round() as i32);
}

pub fn display_ui_scale(window: &Window) -> f32 {
    // The display's content scale less the pixel density: Windows' 125%/150%,
    // X11's Xft.dpi, and 1 on macOS or Wayland (density is the whole scale).
    // DINGBAT_UI_SCALE=<x> overrides it.
    match parse_float_str(&std::env::var("DINGBAT_UI_SCALE").unwrap_or_else(|_| "0".to_string())) {
        Ok(forced) => {
            if forced > 0.0 {
                return (forced as f32).clamp(0.5, 4.0);
            }
        }
        Err(_) => {}
    }
    let d = get_window_pixel_density(window);
    let s = get_window_display_scale(window);
    if d <= 0.0 || s <= 0.0 { 1.0f32 } else { s / d }
}

/// Nim `parseFloat`: the whole string must be a number (ValueError otherwise).
pub fn parse_float_str(s: &str) -> Result<f64, ()> {
    s.parse::<f64>().map_err(|_| ())
}

/// Nim `parseInt`: the whole string, an optional sign and digits (`_` allowed).
pub fn parse_int_str(s: &str) -> Result<isize, ()> {
    s.replace('_', "").parse::<isize>().map_err(|_| ())
}

pub fn apply_ui_scale(app: &mut App, s: f32) {
    // Scale ImGui's style, font and ui_px sizes by s. Scaled from the 100% style
    // each time, as ScaleAllSizes rounds down. The built-in 13 px pixel font is
    // sized to a whole pixel (16 px at 125%), edges softened a little.
    set_ui_scale(s);
    let mut style = igGetStyle();
    *style = app.ui_base_style;
    ImGuiStyle_ScaleAllSizes(style, s);
    style.FontScaleDpi = (13.0 * s).round() / 13.0;
}

pub fn resize_to_output(app: &mut App) {
    // Size the window to an integer multiple of the native picture. In
    // fullscreen this is deferred to track_fullscreen.
    if app.fullscreen {
        app.fs_track.refit = true;
        return;
    }
    let (w, h) = output_size(app);
    let s = window_scale(app);
    set_window_to(app, w, h, s);
}

pub fn remember_fullscreen(app: &mut App, on: bool) {
    // Saved so the next start comes back this way (window_restore.nim).
    app.fullscreen = on;
    if app.cfg.fullscreen != on {
        app.cfg.fullscreen = on;
        app.cfg.save_config();
    }
}

pub fn set_fullscreen(app: &mut App, on: bool) {
    // Menu and Cmd/Ctrl+F.
    remember_fullscreen(app, on);
    let _ = set_window_fullscreen(app.window.as_ref().unwrap(), on);
}

pub fn window_is_fullscreen(app: &mut App) -> bool {
    // What the window really is, whoever put it there: SDL 3 also flags a
    // macOS fullscreen Space entered from the green button or Ctrl+Cmd+F.
    (get_window_flags(app.window.as_ref().unwrap()) & SDL_WINDOW_FULLSCREEN) != SDL_WindowFlags(0)
}

pub fn track_fullscreen(app: &mut App) {
    // On a window resize: adopt a fullscreen change the OS made, and apply a
    // sizing deferred while fullscreen (a GB game loaded in fullscreen).
    let real = window_is_fullscreen(app);
    match observe(&mut app.fs_track, real, app.fullscreen) {
        fcNone => {}
        fcEntered | fcLeft => {
            remember_fullscreen(app, real);
        }
    }
    if take_refit(&mut app.fs_track, real) {
        resize_to_output(app);
    }
}

pub fn letterbox(app: &mut App, ww: i32, wh: i32) -> (isize, isize, isize, isize) {
    // The letterboxed rect the picture fills in a ww x wh area, in that
    // area's units. An SGB border switches the picture from 10:9 to 8:7
    // mid-session, so one window must fit both.
    let (ow, oh) = output_size(app);
    if !app.cfg.preserve_aspect || ow <= 0 || oh <= 0 {
        return (0, 0, ww as isize, wh as isize);
    }
    let scale = f64::min(ww as f64 / ow as f64, wh as f64 / oh as f64);
    let vw = (ow as f64 * scale) as isize;
    let vh = (oh as f64 * scale) as isize;
    ((ww as isize - vw) / 2, (wh as isize - vh) / 2, vw, vh)
}

pub fn game_viewport(app: &mut App) -> (isize, isize, isize, isize) {
    // The rect the game quad is drawn into, in back-buffer pixels from the
    // bottom left: twice the window's size on a Retina display
    // (WINDOW_HIGH_PIXEL_DENSITY).
    let (mut pw, mut ph) = (0i32, 0i32);
    let _ = get_window_size_in_pixels(app.window.as_ref().unwrap(), &mut pw, &mut ph);
    letterbox(app, pw, ph)
}

pub fn apply_panel_uniforms(app: &mut App) {
    // Depends only on the core kind: run on core (re)load, not per frame.
    let gbc = app.emu_kind == ekGB;
    let ds = app.emu_kind == ekNDS;
    app.look.panel_gbc = gbc;
    app.look.tex_height = if gbc {
        GB_H as f32
    } else if ds {
        NDS_H as f32
    } else {
        GBA_H as f32
    };
    app.look.tex_width = if gbc {
        GB_W as f32
    } else if ds {
        NDS_W as f32
    } else {
        GBA_W as f32
    };
}

pub fn apply_master_volume(app: &mut App) {
    // Nothing audible: the cores skip mixing (APU.silent) and queue zeros
    let silent = app.cfg.mute || app.cfg.volume <= 0;
    let (volume, mute) = (app.cfg.volume, app.cfg.mute);
    if let Some(g) = gba_emu!(app) {
        g.set_master_volume(volume, mute);
        g.set_audio_silent(silent);
    }
    if let Some(b) = gb_emu!(app) {
        b.apu.set_master_volume(volume, mute);
        b.apu.silent = silent;
    }
}

pub fn apply_pitch_correct_ff(app: &mut App) {
    let on = app.cfg.pitch_correct_ff;
    if let Some(g) = gba_emu!(app) {
        g.set_pitch_correct_ff(on);
    }
    if let Some(b) = gb_emu!(app) {
        b.apu.set_pitch_correct_ff(on);
    }
}

pub fn apply_audio_lowpass(app: &mut App) {
    // Models the GBA's cap/speaker smoothing; GBA only (DirectSound imaging).
    let on = app.cfg.audio_lowpass;
    if let Some(g) = gba_emu!(app) {
        g.set_audio_lowpass(on);
    }
}

pub fn apply_mp2k_hle(app: &mut App) {
    // Free to arm: engages only when mp2k.nim detects the engine.
    let on = app.cfg.mp2k_hle;
    if let Some(g) = gba_emu!(app) {
        g.mp2k_hle = on;
    }
}

pub fn apply_fifo_interp(app: &mut App) {
    // DirectSound FIFO interpolation (cubic). Off is bit-true DAC output.
    let on = app.cfg.fifo_interp;
    if let Some(g) = gba_emu!(app) {
        g.set_fifo_interp(on);
    }
}

// ──────────────────────────── Input log ────────────────────────────
// DINGBAT_INPUT_LOG=<path> records a GBA session's keypad as "<frame> <mask>"
// lines (KEYINPUT bit order, set before that frame runs) for tools/playtest to
// replay headless. State loads and rewinds break the timeline; the log says so.
// Every 60 frames a "hash" line holds the playtest framebuffer hash so a replay
// can check it is in step; F9 writes a "mark". The RTC is frozen at the
// playtest epoch while recording.

pub const INPUT_LOG_RTC_EPOCH: i64 = 1136073600i64; // tools/playtest DEFAULT_RTC

/// Nim `writeLine` on the log (an IOError would end the app; ignored here).
fn log_line(app: &mut App, s: &str) {
    if let Some(f) = app.input_log.as_mut() {
        let _ = writeln!(f, "{s}");
    }
}

fn log_flush(app: &mut App) {
    if let Some(f) = app.input_log.as_mut() {
        let _ = f.flush();
    }
}

pub fn input_log_start(app: &mut App, rom_path: &str) {
    let path = std::env::var("DINGBAT_INPUT_LOG").unwrap_or_default();
    if path.len() == 0 {
        return;
    }
    if app.input_log_open {
        app.input_log = None;
    }
    // append: every ROM load (including a reset) starts a new session in the file
    app.input_log = std::fs::OpenOptions::new().append(true).create(true).open(&path).ok();
    app.input_log_open = app.input_log.is_some();
    if !app.input_log_open {
        println!("input log: cannot write {}", path);
        return;
    }
    log_line(app, &("session ".to_string() + &unix_now().to_string()));
    log_line(app, &("rom ".to_string() + rom_path));
    let g = gba_emu!(app).unwrap();
    let line = format!("bios run_bios={} use_hle={} hle_after_bios={}", g.run_bios, g.use_hle, g.hle_after_bios);
    log_line(app, &line);
    (gba_emu!(app).unwrap()).enable_deterministic_rtc(INPUT_LOG_RTC_EPOCH);
    log_line(app, &format!("rtc {}", INPUT_LOG_RTC_EPOCH));
    log_flush(app);
    app.input_log_frame = 0;
    app.input_log_mask = 0;
    println!("input log: recording to {}", path);
}

pub fn input_log_fb_hash(app: &mut App) -> u64 {
    // FNV-1a over the 15-bit pixels, as tools/playtest/drivers hash them
    let mut result = 0xcbf29ce484222325u64;
    for &p in gba_emu!(app).unwrap().ppu.framebuffer.iter() {
        result = (result ^ (p & 0x7FFF) as u64) * 0x100000001b3u64;
    }
    result
}

pub fn input_log_frame_start(app: &mut App) {
    if !app.input_log_open {
        return;
    }
    if app.input_log_frame % 60 == 0 && app.input_log_frame > 0 {
        let h = input_log_fb_hash(app);
        let line = format!("hash {} {:016X}", app.input_log_frame, h);
        log_line(app, &line);
    }
    let mask = (!gba_emu!(app).unwrap().keypad.keyinput.to_u16() & 0x03FFu16) as isize;
    if mask != app.input_log_mask {
        let line = format!("{} {}", app.input_log_frame, mask);
        log_line(app, &line);
        log_flush(app);
        app.input_log_mask = mask;
    }
    app.input_log_frame += 1;
}

pub fn input_log_event(app: &mut App, what: &str) {
    if !app.input_log_open {
        return;
    }
    let line = format!("desync {} {}", app.input_log_frame, what);
    log_line(app, &line);
    log_flush(app);
}

pub fn input_log_mark(app: &mut App) {
    if !app.input_log_open {
        return;
    }
    let line = format!("mark {}", app.input_log_frame);
    log_line(app, &line);
    log_flush(app);
    println!("input log: mark at frame {}", app.input_log_frame);
}

pub fn input_log_close(app: &mut App) {
    if !app.input_log_open {
        return;
    }
    let line = format!("end {}", app.input_log_frame);
    log_line(app, &line);
    app.input_log = None;
    app.input_log_open = false;
}

pub fn load_notice(app: &mut App, text: &str, hint: &str) {
    println!("{}{}", text, if hint.len() > 0 { " (".to_string() + hint + ")" } else { "".to_string() });
    app.load_notice = text.to_string();
    app.load_notice_hint = hint.to_string();
}

pub fn nds_paths(app: &mut App) -> NdsPaths {
    // The DS dumps from Settings > BIOS, and the one firmware flash every DS
    // game shares
    NdsPaths {
        bios9: app.cfg.nds_bios9_path.clone(),
        bios7: app.cfg.nds_bios7_path.clone(),
        firmware: app.cfg.nds_firmware_path.clone(),
        flash: path_join(&path_join(&config_dir(), "nds"), "flash.bin"),
    }
}

/// Nim's default: `keep_ds = false`.
pub fn load_rom(app: &mut App, path: &str, keep_ds: bool) {
    // Every failure leaves the running game (or the home screen) as it was and
    // says why. A DS game loads only with DS beta on (`keep_ds`: a Reset of
    // the DS game running, whatever the setting says now).
    if !file_exists(path) {
        load_notice(app, &format!("{} isn't there any more.", extract_filename(path)), path);
        return;
    }
    let ds_beta = app.cfg.ds_beta || keep_ds;
    // Zips: load the first ROM inside; recents keep the zip path itself
    let mut rom_path = path.to_string();
    if split_file_ext(path).to_lowercase() == ".zip" {
        rom_path = if ds_beta {
            extract_zip_rom(&path_join(&config_dir(), "zip-cache"), path, &ROM_EXTS_DS)
        } else {
            extract_zip_rom(&path_join(&config_dir(), "zip-cache"), path, &ROM_EXTS)
        };
        if rom_path == "" {
            let systems = if ds_beta { "Game Boy, GBA or DS" } else { "Game Boy or GBA" };
            load_notice(app, &format!("No {} ROM could be read from {}.", systems, extract_filename(path)), "");
            return;
        }
    }
    let as_ds = ds_beta && is_nds_file(&rom_path);
    // Before the new core reads the .sav: a Reset reloads the same file
    flush_saves(app);
    // A game another dingbat window has open fails before its .sav is read; a
    // Reset keeps this window's own lock
    let lock_dir = path_join(&config_dir(), "locks");
    let mut claim = GameLock::default();
    if !claim_files(&app.game_lock, &lock_dir, &rom_path, &mut claim) {
        let (text, hint) = refusal_notice(rfFiles, &extract_filename(path), &extract_filename(&rom_path));
        load_notice(app, &text, &hint);
        return;
    }
    // The new core is built and checked before anything of the old one goes
    let mut built = BuiltCore::default();
    let mut built_ds = BuiltNds::default();
    if as_ds {
        built_ds = build_nds(&rom_path, &nds_paths(app));
        if built_ds.error.len() > 0 {
            abandon(&mut claim);
            load_notice(app, &built_ds.error, &built_ds.detail);
            return;
        }
    } else {
        let boot = app.cfg.boot_settings(&app.boot_overrides);
        if boot.note.len() > 0 && !is_gb_rom(&rom_path) {
            println!("{}", boot.note);
        }
        built = build_core(
            &rom_path,
            &CoreOptions {
                gb_bootrom: app.cfg.gb_bootrom_path.clone(),
                headless: app.cfg.headless,
                gb_run_bios: boot.gb_run_bios,
                sgb: app.cfg.sgb_enable,
                bios_path: boot.bios_path.clone(),
                run_bios: boot.run_bios,
                use_hle: boot.use_hle,
                hle_after_bios: boot.hle_after_bios,
            },
        );
        if built.error.len() > 0 {
            abandon(&mut claim);
            load_notice(app, &built.error, &built.detail);
            return;
        }
    }
    // A copy of this game under the same file name shares its save-state slots
    let identity = if as_ds {
        nds_game::state_identity(built_ds.game.as_mut().unwrap())
    } else if built.gb.is_some() {
        built.gb.as_mut().unwrap().state_rom_identity()
    } else {
        built.gba.as_mut().unwrap().state_rom_identity()
    };
    if !claim_states(&app.game_lock, &lock_dir, &rom_path, identity, &mut claim) {
        abandon(&mut claim);
        let (text, hint) = refusal_notice(rfStates, &extract_filename(path), &extract_filename(&rom_path));
        load_notice(app, &text, &hint);
        return;
    }
    // The link (or a pending setup) belongs to the outgoing core: left up, it
    // keeps driving that core unseen, and a late peer binds to whatever is
    // loaded then, a GB game included
    if app.netlink.is_none() && app.link.setup != lsNone {
        app.link.status = "Link ended: another game was loaded.".to_string();
    }
    link_auto_stop(app);
    link_cancel_setup(app);
    teardown_netlink(app, "another game was loaded");
    if app.online.is_some() && online_link::active(app.online.as_mut().unwrap()) {
        online_link::disconnect(app);
        show_toast(app, "Link ended: another game was loaded");
    }
    // A Quick Save pending in this batch of input is the outgoing game's: save
    // it now. With the link gone the core is at a frame boundary (teardown
    // finishes a torn frame).
    if app.pending_save {
        app.pending_save = false;
        if !save_state_slot(app, 0) {
            app.state_notice = QUICK_SAVE_FAILED.to_string();
            app.state_notice_hint = last_state_error();
        }
    }
    // What that finished frame wrote goes too
    flush_saves(app);
    // The old game's files are written out; its locks go to the new game
    commit(&mut app.game_lock, &mut claim);
    let was_ds = app.emu_kind == ekNDS;
    if as_ds {
        app.nds = built_ds.game.take();
        nds_game::set_hd(app.nds.as_mut().unwrap(), app.cfg.nds_hd);
        app.gba_emu = None;
        app.gb_emu = None;
        app.emu_kind = ekNDS;
        app.border_shown = false;
        nds_game::open_audio(app.nds.as_mut().unwrap());
        let s = window_scale(app);
        set_window_to(app, NDS_W as isize, NDS_H as isize, s);
        app.dbg = None;
        app.gb_dbg = None;
        // The cheat window edits GB/GBA codes; a DS game has none to take
        app.cheats.window = false;
    } else if built.gb.is_some() {
        app.nds = None;
        app.gb_emu = built.gb.take();
        app.gba_emu = None;
        app.emu_kind = ekGB;
        app.border_shown = false;
        app.border_gen = 0;
        let s = app.scale;
        set_window_to(app, GB_W, GB_H, s);
        app.dbg = None;
        app.gb_dbg = Some(new_gb_debug());
    } else {
        app.nds = None;
        app.gba_emu = built.gba.take();
        input_log_start(app, &rom_path);
        app.gb_emu = None;
        app.emu_kind = ekGBA;
        app.border_shown = false;
        let s = app.scale;
        set_window_to(app, GBA_W, GBA_H, s);
        app.dbg = Some(new_gba_debug());
        app.gb_dbg = None;
    }
    let platform = if app.emu_kind == ekGBA { CheatPlatform::Gba } else { CheatPlatform::Gb };
    attach(&mut app.cheats, cheat_engine!(app), platform);
    // PORT: `app.cheats.on_change = on_cheats_changed` is App's CheatsHost::on_change.
    load_cheats(app);
    apply_master_volume(app);
    apply_pitch_correct_ff(app);
    apply_audio_lowpass(app);
    apply_fifo_interp(app);
    apply_mp2k_hle(app);
    apply_panel_uniforms(app);
    if was_ds || as_ds {
        apply_color_correction(app);
        app.frame_ticks = if as_ds { app.nds_frame_ticks } else { app.gbx_frame_ticks };
    }
    app.lcd_resp.reset(); // fresh core: don't ghost the previous game's frame
    // A DS payload is ~6 MB: its ring keeps no keyframes (each a 2 MB zlib, a
    // stall every few seconds), as on the web; same 64 MB cap
    if as_ds {
        app.rewind = new_rewind(REWIND_CAP_BYTES, REWIND_INTERVAL, 0);
        app.rewind_ds = true;
    } else if app.rewind_ds {
        app.rewind = new_rewind(REWIND_CAP_BYTES, REWIND_INTERVAL, REWIND_KEY_EVERY);
        app.rewind_ds = false;
    } else {
        app.rewind.clear();
    }
    app.rewinding = false;
    let (tw, th) = if app.emu_kind == ekGBA {
        (GBA_W, GBA_H)
    } else if app.emu_kind == ekNDS {
        (NDS_W as isize, NDS_H as isize)
    } else {
        (GB_W, GB_H)
    };
    pr::game_alloc(tw, th);
    app.nds_tex_scale = 1; // a DS game's HD size is taken at its first present
    app.cur_path = path.to_string();
    let mut recs = app.cfg.recents.clone();
    if let Some(idx) = recs.iter().position(|r| r == path) {
        recs.remove(idx);
    }
    recs.insert(0, path.to_string());
    while recs.len() > 8 {
        recs.truncate(8);
    }
    app.cfg.recents = recs;
    app.cfg.save_config();
    let _ = set_window_position(app.window.as_ref().unwrap(), WINDOW_CENTERED, WINDOW_CENTERED);
    app.paused = false;
    app.pending_save = false;
    app.pending_load = false;
    // An open Save States window re-reads the new game's slots before acting
    // (mark_stale also drops the old game's notice)
    mark_stale(&mut app.save_states);
    new_core_takes_held_input(app);
}

pub fn reset_game(app: &mut App) {
    // Reload the file the running game was loaded from.
    if app.cur_path.len() > 0 {
        let p = app.cur_path.clone();
        let keep_ds = app.emu_kind == ekNDS;
        load_rom(app, &p, keep_ds);
    }
}

// ──────────────────────────── Save States ────────────────────────────

pub fn current_rom_path(app: &mut App) -> String {
    match app.emu_kind {
        ekGBA => match gba_emu!(app) {
            Some(g) => g.rom_path.clone(),
            None => "".to_string(),
        },
        ekGB => match gb_emu!(app) {
            Some(g) => g.rom_path.clone(),
            None => "".to_string(),
        },
        ekNDS => match app.nds.as_ref() {
            Some(n) => n.rom_path.clone(),
            None => "".to_string(),
        },
        ekNone => "".to_string(),
    }
}

// ──────────────────────────── Cheats ────────────────────────────

pub fn cheat_file_path(app: &mut App) -> String {
    // Sidecar cheat list, next to the ROM (mirrors the .sav convention).
    let rp = current_rom_path(app);
    if rp.len() == 0 {
        return "".to_string();
    }
    change_file_ext(&rp, ".cht")
}

pub fn current_cheat_engine(app: &mut App) -> Option<&mut CheatEngine> {
    cheat_engine!(app)
}

pub fn refresh_cheat_rom_patches(app: &mut App) {
    match app.emu_kind {
        ekGBA => {
            if let Some(g) = gba_emu!(app) {
                g.refresh_cheat_rom_patches();
            }
        }
        ekGB => {
            if let Some(g) = gb_emu!(app) {
                g.refresh_cheat_rom_patches();
            }
        }
        ekNDS | ekNone => {}
    }
}

pub fn save_cheats(app: &mut App) {
    let path = cheat_file_path(app);
    let eng = current_cheat_engine(app);
    if eng.is_none() || path.len() == 0 {
        return;
    }
    let eng = eng.unwrap();
    let r: std::io::Result<()> = if eng.cheats.len() == 0 {
        if file_exists(&path) { std::fs::remove_file(&path) } else { Ok(()) }
    } else {
        write_file_atomic(&path, eng.serialize().as_bytes(), false)
    };
    if let Err(e) = r {
        println!("cheats: could not save {}: {}", path, e);
    }
}

pub fn load_cheats(app: &mut App) {
    // Read the sidecar (if any) into the live engine and apply ROM patches.
    let path = cheat_file_path(app);
    let eng = current_cheat_engine(app);
    if eng.is_none() || path.len() == 0 || !file_exists(&path) {
        return;
    }
    match std::fs::read(&path) {
        Ok(data) => {
            // PORT: readFile's bytes as text (a cheat file is ASCII).
            deserialize(eng.unwrap(), &String::from_utf8_lossy(&data));
            refresh_cheat_rom_patches(app);
        }
        Err(e) => println!("cheats: could not load {}: {}", path, e),
    }
}

pub fn on_cheats_changed(app: &mut App) {
    // Called by the widget after any edit: re-apply ROM patches, then persist.
    refresh_cheat_rom_patches(app);
    save_cheats(app);
}

pub fn states_dir() -> String {
    path_join(&config_dir(), "states")
}

pub fn state_identity(app: &mut App) -> u32 {
    match app.emu_kind {
        ekGBA => (gba_emu!(app).unwrap()).state_rom_identity(),
        ekGB => (gb_emu!(app).unwrap()).state_rom_identity(),
        ekNDS => nds_game::state_identity(app.nds.as_mut().unwrap()),
        ekNone => 0u32,
    }
}

pub fn state_prior_identity(app: &mut App) -> u32 {
    // What the previous slot names used (persist.nim state_read_path).
    match app.emu_kind {
        ekGBA => (gba_emu!(app).unwrap()).state_prior_rom_identity(),
        ekGB => (gb_emu!(app).unwrap()).state_prior_rom_identity(),
        ekNDS => nds_game::state_identity(app.nds.as_mut().unwrap()), // no older DS slot names
        ekNone => 0u32,
    }
}

/// PORT: Nim raises on a malformed state (persist.nim's caller catches it
/// as false); the `Err` is that raise.
pub fn state_is_ours(app: &mut App, data: &[u8]) -> Result<bool, StateError> {
    // An older slot file name (ROM name alone, or with the 1 MB identity) is
    // this game's only if the state says so.
    match app.emu_kind {
        ekGBA => (gba_emu!(app).unwrap()).state_is_for(data),
        ekGB => (gb_emu!(app).unwrap()).state_is_for(data),
        ekNDS => Ok(nds_game::state_is_for(app.nds.as_mut().unwrap(), data)),
        ekNone => Ok(false),
    }
}

/// Nim's default: `slot = 0`.
pub fn state_file_path(app: &mut App, slot: isize) -> String {
    // Named by ROM file name and identity (persist.nim), so same-named games
    // keep their own slots. Slot 0 is the Quick slot.
    let rom = current_rom_path(app);
    if rom.len() == 0 {
        return "".to_string();
    }
    let id = state_identity(app);
    path_join(&states_dir(), &state_file_name(&rom, id, slot))
}

/// Nim's default: `slot = 0`.
pub fn state_slot_read_path(app: &mut App, slot: isize) -> String {
    // Where a slot is read from: its own file, else an older build's for this
    // game (read only; the next Save writes the new name).
    let rom = current_rom_path(app);
    if rom.len() == 0 {
        return "".to_string();
    }
    let id = state_identity(app);
    let prior = state_prior_identity(app);
    state_read_path(&states_dir(), &rom, id, slot, &mut |d: &[u8]| state_is_ours(app, d).unwrap_or(false), prior)
}

pub fn save_state_slot(app: &mut App, slot: isize) -> bool {
    // Synchronous save of a numbered slot (with a thumbnail). Callers must be at
    // a frame boundary — true during process_pending_state and render_imgui.
    let path = state_file_path(app, slot);
    if path.len() == 0 {
        return false;
    }
    let result = match app.emu_kind {
        ekGBA => (gba_emu!(app).unwrap()).save_state(&path, true),
        ekGB => (gb_emu!(app).unwrap()).save_state(&path, true),
        ekNDS => nds_game::save_state_file(app.nds.as_mut().unwrap(), &path),
        ekNone => false,
    };
    if result {
        println!("State saved: {}", path);
    }
    result
}

pub fn load_state_slot(app: &mut App, slot: isize) -> bool {
    // Loading into a linked core would desync the two games. Checked here so
    // every caller (menu, hotkey, Save States window) gets it.
    if app.netlink.is_some() || online_on(app) {
        set_last_state_error("");
        return false;
    }
    let path = state_slot_read_path(app, slot);
    if path.len() == 0 {
        return false;
    }
    let result = match app.emu_kind {
        ekGBA => (gba_emu!(app).unwrap()).load_state(&path),
        ekGB => (gb_emu!(app).unwrap()).load_state(&path),
        ekNDS => nds_game::load_state_file(app.nds.as_mut().unwrap(), &path),
        ekNone => false,
    };
    if result {
        println!("State loaded: {}", path);
        input_log_event(app, "state_load");
        // The ring holds the timeline the load replaced (the web drops it too).
        app.rewind.clear();
    }
    result
}

pub fn state_reject_sentence(app: &mut App) -> String {
    // One sentence per StateRejectKind, saying what to do about it; never raw
    // exception text, never two causes on one message.
    if app.netlink.is_some() {
        return "Save states can't be loaded while the link cable is connected. ".to_string() + "Disconnect first.";
    }
    match last_state_reject_kind() {
        StateRejectKind::NotAState => "That file isn't a dingbat save state.".to_string(),
        StateRejectKind::WrongCore => {
            if app.emu_kind == ekNDS {
                "That save state is for another system: only a DS state loads into a DS game.".to_string()
            } else {
                "That save state is for the other system: a Game Boy state can't load ".to_string()
                    + "into a GBA game, or the reverse."
            }
        }
        StateRejectKind::WrongRom => {
            "That save state belongs to a different game. Load the game it was made ".to_string()
                + "in, then try again."
        }
        StateRejectKind::TooNew => {
            "That save state was made by a newer version of dingbat than this one. ".to_string()
                + "Update dingbat and try again."
        }
        StateRejectKind::Truncated => {
            "That save state file is incomplete: the copy or download was cut short.".to_string()
        }
        StateRejectKind::Corrupt => {
            "That save state is damaged and can't be loaded. The game is still ".to_string()
                + "running and nothing was changed."
        }
        StateRejectKind::NoFile => {
            // The common one: Quick Load before any Quick Save. Not "damaged".
            "There's no save state in that slot yet.".to_string()
        }
        StateRejectKind::Incompatible => {
            "That save state was made by another version of dingbat's DS core, or ".to_string()
                + "with a different BIOS, and can't be loaded here."
        }
        StateRejectKind::None => "That save state couldn't be loaded.".to_string(),
    }
}

pub fn delete_state_slot(app: &mut App, slot: isize) {
    let rom = current_rom_path(app);
    if rom.len() == 0 {
        return;
    }
    let id = state_identity(app);
    let prior = state_prior_identity(app);
    let paths = state_delete_paths(
        &states_dir(),
        &rom,
        id,
        slot,
        &mut |d: &[u8]| state_is_ours(app, d).unwrap_or(false),
        prior,
    );
    for path in paths {
        match std::fs::remove_file(&path) {
            Ok(()) => println!("State deleted: {}", path),
            Err(e) => println!("Delete state failed: {}", e),
        }
    }
}

/// Nim `getFileInfo(path).lastWriteTime.local.format("MM-dd  HH:mm")`.
fn slot_time_label(path: &str) -> Result<String, ()> {
    let t = std::fs::metadata(path).and_then(|m| m.modified()).map_err(|_| ())?;
    let secs = match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let (mo, d, h, mi) = local_month_day_hour_min(secs);
    Ok(format!("{:02}-{:02}  {:02}:{:02}", mo, d, h, mi))
}

pub fn refresh_state_slots(app: &mut App) {
    // Decode each slot's thumbnail into a texture for the Save States
    // widget. Called on window open and after a save, never on the hot path.
    app.save_states.have_rom = app.emu_kind != ekNone;
    for i in 0..NUM_SLOTS as isize {
        let path = state_slot_read_path(app, i);
        if path.len() == 0 || !file_exists(&path) {
            set_slot(&mut app.save_states, i, false, "", 0, 0.0, 0.0);
            continue;
        }
        let mut label = "".to_string();
        if let Ok(l) = slot_time_label(&path) {
            label = l;
        }
        let mut data: Vec<u8> = Vec::new();
        if let Ok(d) = std::fs::read(&path) {
            data = d;
        }
        let StateThumbnail { w: tw, h: th, mut pixels } = parse_state_thumbnail(&data);
        // A black-and-white game's slot in its shade palette, as on screen; an
        // old state's trailer holds the amber four, read the same way.
        if pixels.len() > 0 && dmg_shades_on(app) {
            for i in 0..pixels.len() / 2 {
                let px_i = u16::from_ne_bytes([pixels[2 * i], pixels[2 * i + 1]]);
                let v = px_i & 0x7FFFu16;
                if gb::dmg_shade(v) >= 0 || gb::OLD_DMG_COLORS.contains(&v) {
                    let c = dmg_shade_rgb(v);
                    let nv = (px_i & 0x8000u16)
                        | (((c[2] >> 3) as u16) << 10)
                        | (((c[1] >> 3) as u16) << 5)
                        | ((c[0] >> 3) as u16);
                    let b = nv.to_ne_bytes();
                    pixels[2 * i] = b[0];
                    pixels[2 * i + 1] = b[1];
                }
            }
        }
        if pixels.len() > 0 {
            pr::ui_texture(&mut app.state_slot_texs[i as usize], &pixels[..], tw, th, true, true);
            let tex = app.state_slot_texs[i as usize].id();
            set_slot(&mut app.save_states, i, true, &label, tex, tw as f32, th as f32);
        } else {
            // A state without a thumbnail: selectable, no preview.
            set_slot(&mut app.save_states, i, true, &label, 0, 0.0, 0.0);
        }
    }
}

pub fn process_pending_state(app: &mut App) {
    // Runs only between frames (after run_until_frame, or while paused), so
    // the core is at a frame boundary. Quick Save/Load act on slot 0.
    if app.pending_save {
        app.pending_save = false;
        if !save_state_slot(app, 0) {
            // The write goes to a temp file first, so the slot is as it was.
            app.state_notice = QUICK_SAVE_FAILED.to_string();
            app.state_notice_hint = last_state_error();
        }
        // An open Save States window is showing slot 1 stale now — refresh it
        mark_stale(&mut app.save_states);
    }
    if app.pending_load {
        app.pending_load = false;
        if !load_state_slot(app, 0) {
            app.state_notice = state_reject_sentence(app);
            app.state_notice_hint = last_state_error();
        }
    }
}
