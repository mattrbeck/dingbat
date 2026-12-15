//! dingbat.nim lines 1194-1595: the menu bar's visibility, the notices,
//! and render_imgui (the menu bar, the overlay, the widgets' windows and
//! the drop / paused badges).
use super::*;

pub fn show_menu_bar(app: &mut App) -> bool {
    if app.emu_kind == ekNone {
        return true;
    }
    #[allow(unused_mut)]
    let mut focused = app.window.as_ref().is_some_and(has_mouse_focus);
    #[cfg(feature = "gui_driver")]
    {
        focused = focused || gui_driver::mouse_in();
    }
    let mouse_idle = get_ticks().wrapping_sub(app.last_mouse_tick) > 3000u64;
    let result = focused && !mouse_idle;
    let _ = if result { show_cursor() } else { hide_cursor() };
    result
}

/// Once per loop: feed the core's battery-write failures to `app.battery`.
pub fn poll_battery_notice(app: &mut App) {
    let mut none = false;
    match app.emu_kind {
        ekGBA => {
            if let Some(g) = gba_emu!(app) {
                let st = &mut g.storage;
                persist::poll(&mut app.battery, &st.save_path, &st.save_error, &mut st.save_error_new);
            }
        }
        ekGB => {
            if let Some(b) = gb_emu!(app) {
                let cart = &mut b.cartridge;
                persist::poll(&mut app.battery, &cart.sav_path, &cart.save_error, &mut cart.save_error_new);
            }
        }
        ekNDS => {
            if let Some(n) = app.nds.as_mut() {
                persist::poll(&mut app.battery, &n.save_path, &n.save_error, &mut n.save_error_new);
            }
        }
        ekNone => persist::poll(&mut app.battery, "", "", &mut none),
    }
}

/// A save state failed. Modal: it always follows a user action.
pub fn render_state_notice(app: &mut App) {
    if app.fault_text.len() > 0 {
        return;
    }
    render_notice("State##notice", &mut app.state_notice, &mut app.state_notice_hint);
}

/// A ROM that could not be loaded. After the other notices, never over one:
/// two modals opened at the same level replace each other every frame.
pub fn render_load_notice(app: &mut App) {
    if app.fault_text.len() > 0 || app.state_notice.len() > 0 || app.cfg.notice.len() > 0 {
        return;
    }
    render_notice("Open ROM##notice", &mut app.load_notice, &mut app.load_notice_hint);
}

/// The settings file was moved aside or could not be written (config.nim).
/// Never over the state notice.
pub fn render_config_notice(app: &mut App) {
    if app.fault_text.len() > 0 || app.state_notice.len() > 0 {
        return;
    }
    let mut no_hint = String::new();
    render_notice("Settings##notice", &mut app.cfg.notice, &mut no_hint);
}

/// The battery save can't be written (persist.nim BatteryNotice). Unbidden,
/// so it waits for the other notices.
pub fn render_battery_notice(app: &mut App) {
    if app.fault_text.len() > 0 || app.state_notice.len() > 0 || app.cfg.notice.len() > 0 || app.load_notice.len() > 0 {
        return;
    }
    render_notice("Save file##battery", &mut app.battery.text, &mut app.battery.hint);
}

const NO_POS: ImVec2 = ImVec2 { x: 0.0, y: 0.0 };

fn badge_flags() -> i32 {
    ImGuiWindowFlags_NoDecoration as i32
        | ImGuiWindowFlags_NoMove as i32
        | ImGuiWindowFlags_NoInputs as i32
        | ImGuiWindowFlags_NoSavedSettings as i32
}

pub fn render_imgui(app: &mut App) {
    // Skip the ImGui pass when no UI is visible: uncapped, the empty
    // NewFrame/Render pair costs real throughput. The home screen always renders.
    let menu_visible = show_menu_bar(app);
    if app.emu_kind != ekNone
        && !app.paused
        && !app.rewinding
        && !menu_visible
        && !app.enable_overlay
        && !app.fe.open
        && !app.ce.open
        && (app.dbg.is_none() || {
            let d = app.dbg.as_ref().unwrap();
            !(d.video_window || d.sched_window || d.exp_window)
        })
        && (app.gb_dbg.is_none() || !any_window_open(app.gb_dbg.as_ref().unwrap()))
        && !app.link_window
        && !app.cheats.window
        && !app.save_states.window
        && !app.drag_hover
        // A notice must still draw with the menu bar idle-hidden (Quick Load key)
        && app.state_notice.len() == 0
        && app.cfg.notice.len() == 0
        && app.load_notice.len() == 0
        && app.battery.text.len() == 0
        && online_badge_text(app).len() == 0
    {
        // Only igNewFrame drains ImGui's input queue, a few events a frame, so a
        // long keyboard-only session would leave a backlog the menu waits behind.
        // Drop it, and clear held keys (a release may be among what is dropped).
        if let Some(io) = app.io {
            if !app.imgui_skipped {
                ImGuiIO_ClearInputKeys(io);
                ImGuiIO_ClearInputMouse(io);
            }
            ImGuiIO_ClearEventsQueue(io);
        }
        app.imgui_skipped = true;
        return;
    }
    app.imgui_skipped = false;

    pr::imgui_new_frame();
    ImGui_ImplSDL3_NewFrame();
    igNewFrame();

    let mut overlay_h: f32 = ui_px(10.0);
    let mut open_rom = false;

    if menu_visible {
        if igBeginMainMenuBar() {
            if igBeginMenu("File", true) {
                if igMenuItem_Bool("Open ROM", None, false, true) {
                    open_rom = true;
                }
                if igBeginMenu("Recent", app.cfg.recents.len() > 0) {
                    // PORT: Nim's `for recent in app.cfg.recents` reads the seq
                    // by index up to its starting length while load_rom
                    // reorders it.
                    let n = app.cfg.recents.len();
                    let mut i = 0;
                    while i < n && i < app.cfg.recents.len() {
                        let recent = app.cfg.recents[i].clone();
                        if igMenuItem_Bool(&recent, None, false, true) {
                            load_rom(app, &recent, false);
                        }
                        i += 1;
                    }
                    igSeparator();
                    if igMenuItem_Bool("Clear", None, false, true) {
                        app.cfg.recents.clear();
                        app.cfg.save_config();
                    }
                    igEndMenu();
                }
                igSeparator();
                let game_loaded = app.emu_kind != ekNone;
                if igMenuItem_Bool(&("Quick Save  ".to_string() + MOD_KEY_STR + "+S"), None, false, game_loaded) {
                    app.pending_save = true;
                }
                let load_ok = game_loaded && app.netlink.is_none() && !online_on(app);
                if igMenuItem_Bool(&("Quick Load  ".to_string() + MOD_KEY_STR + "+L"), None, false, load_ok) {
                    app.pending_load = true;
                }
                if igMenuItem_Bool("Save States...", None, false, game_loaded) {
                    app.save_states.window = true;
                }
                if igMenuItem_Bool("Screenshot  F12", None, false, game_loaded) {
                    save_screenshot(app);
                }
                igSeparator();
                if igMenuItem_Bool("Settings", None, false, true) {
                    app.ce.open = true;
                }
                igSeparator();
                if igMenuItem_Bool(&("Exit  ".to_string() + MOD_KEY_STR + "+Q"), None, false, true) {
                    app.running = false;
                }
                igEndMenu();
            }

            if igBeginMenu("Emulation", true) {
                let mut should_reset = false;
                let _ =
                    igMenuItem_BoolPtr(&("Reset  ".to_string() + MOD_KEY_STR + "+R"), None, &mut should_reset, true);
                let _ = igMenuItem_BoolPtr(&("Pause  ".to_string() + MOD_KEY_STR + "+P"), None, &mut app.paused, true);
                // Off while linked: the link paces both sides.
                let no_netlink = app.netlink.is_none();
                let unlinked = no_netlink && !online_on(app);
                if igMenuItem_Bool(
                    &("Frame Advance  ".to_string() + MOD_KEY_STR + "+N"),
                    None,
                    false,
                    app.paused && app.emu_kind != ekNone && unlinked,
                ) {
                    app.pending_step = true;
                }
                if igMenuItem_BoolPtr("Rewind (hold `)", None, &mut app.cfg.rewind, true) {
                    if !app.cfg.rewind {
                        app.rewind.clear(); // free the history when disabled
                    }
                    app.cfg.save_config();
                }
                // 2x Speed stays audio-paced; Fast Forward == not sync (uncapped).
                // Enabling either clears the other (fast forward would dominate 2x).
                let kind = app.emu_kind;
                if kind == ekGBA && gba_emu!(app).is_some() {
                    let g = gba_emu!(app).unwrap();
                    if igMenuItem_BoolPtr("2x Speed", Some("Shift+Tab"), &mut g.apu.turbo, no_netlink) {
                        if g.apu.turbo {
                            g.apu.sync = true;
                        }
                    }
                    let mut fast_forward = !g.apu.sync;
                    if igMenuItem_BoolPtr("Fast Forward", Some("Tab"), &mut fast_forward, unlinked) {
                        g.apu.sync = !fast_forward;
                        if fast_forward {
                            g.apu.turbo = false;
                        }
                    }
                } else if kind == ekGB && gb_emu!(app).is_some() {
                    let b = gb_emu!(app).unwrap();
                    if igMenuItem_BoolPtr("2x Speed", Some("Shift+Tab"), &mut b.apu.turbo, true) {
                        if b.apu.turbo {
                            b.apu.sync = true;
                        }
                    }
                    let mut fast_forward = !b.apu.sync;
                    if igMenuItem_BoolPtr("Fast Forward", Some("Tab"), &mut fast_forward, unlinked) {
                        b.apu.sync = !fast_forward;
                        if fast_forward {
                            b.apu.turbo = false;
                        }
                    }
                } else if kind == ekNDS && app.nds.is_some() {
                    let n = app.nds.as_mut().unwrap();
                    if igMenuItem_BoolPtr("2x Speed", Some("Shift+Tab"), &mut n.turbo, true) {
                        if n.turbo {
                            n.sync = true;
                        }
                    }
                    let mut fast_forward = !n.sync;
                    if igMenuItem_BoolPtr("Fast Forward", Some("Tab"), &mut fast_forward, true) {
                        n.sync = !fast_forward;
                        if fast_forward {
                            n.turbo = false;
                        }
                    }
                    igSeparator();
                    // The hinge: closed, a game typically sleeps until it opens
                    if igMenuItem_Bool("Close Lid", None, n.lid_closed, true) {
                        let closed = !n.lid_closed;
                        nds_game::set_lid(n, closed);
                    }
                }
                if should_reset {
                    reset_game(app);
                }
                igSeparator();
                // Cheats on one side would desync an online link
                let gbx = matches!(app.emu_kind, ekGBA | ekGB);
                let cheats_ok = gbx && !online_on(app);
                let _ = igMenuItem_BoolPtr("Cheats", None, &mut app.cheats.window, cheats_ok);
                if igMenuItem_Bool("Link Cable...", None, app.link_window, gbx) {
                    app.link_window = !app.link_window;
                }
                igEndMenu();
            }

            if igBeginMenu("Audio/Video", true) {
                let mut vol = app.cfg.volume as i32;
                igSetNextItemWidth(ui_px(120.0));
                if igSliderInt("Volume", &mut vol, 0, 100, "%d%%", 0) {
                    app.cfg.volume = vol as isize;
                    apply_master_volume(app);
                }
                // Persist only when the slider edit completes, not every frame
                if igIsItemDeactivatedAfterEdit() {
                    app.cfg.save_config();
                }
                if igMenuItem_BoolPtr("Mute", None, &mut app.cfg.mute, true) {
                    apply_master_volume(app);
                    app.cfg.save_config();
                }
                // WSOLA time-stretch keeps 2x audio at normal pitch.
                if igMenuItem_BoolPtr("Pitch-correct fast-forward", None, &mut app.cfg.pitch_correct_ff, true) {
                    apply_pitch_correct_ff(app);
                    app.cfg.save_config();
                }
                // ON: reconstructs the waveform between FIFO samples. OFF: bit-true
                // GBA DAC output, grit included.
                let is_gba = app.emu_kind == ekGBA;
                if igMenuItem_BoolPtr("Audio interpolation", None, &mut app.cfg.fifo_interp, is_gba) {
                    apply_fifo_interp(app);
                    app.cfg.save_config();
                }
                // Pair with interpolation off for the closest real-hardware sound.
                if igMenuItem_BoolPtr("Analog filter", None, &mut app.cfg.audio_lowpass, is_gba) {
                    apply_audio_lowpass(app);
                    app.cfg.save_config();
                }
                // When engaged (per-game detection), supersedes interpolation for the
                // music stream.
                if igMenuItem_BoolPtr("Enhanced music synthesis (HLE)", None, &mut app.cfg.mp2k_hle, true) {
                    apply_mp2k_hle(app);
                    app.cfg.save_config();
                }
                igSeparator();
                let not_ds = app.emu_kind != ekNDS;
                if igMenuItem_BoolPtr("LCD Color Correction", None, &mut app.cfg.color_correction, not_ds) {
                    apply_color_correction(app);
                    app.cfg.save_config();
                }
                let have_gba_ch = app.emu_kind == ekGBA && gba_emu!(app).is_some();
                let have_gb_ch = app.emu_kind == ekGB && gb_emu!(app).is_some();
                if igBeginMenu("Channels", have_gba_ch || have_gb_ch) {
                    if have_gba_ch {
                        const CH_NAMES: [&str; 6] = ["PSG1", "PSG2", "PSG3", "PSG4", "DMA-A", "DMA-B"];
                        let g = gba_emu!(app).unwrap();
                        for ch in 0..=5 {
                            let _ = igMenuItem_BoolPtr(
                                CH_NAMES[ch],
                                Some(&(ch + 1).to_string()),
                                &mut g.apu.channel_mask[ch],
                                true,
                            );
                        }
                    } else if have_gb_ch {
                        const CH_NAMES: [&str; 4] = ["Pulse 1", "Pulse 2", "Wave", "Noise"];
                        let b = gb_emu!(app).unwrap();
                        for ch in 0..=3 {
                            let _ = igMenuItem_BoolPtr(
                                CH_NAMES[ch],
                                Some(&(ch + 1).to_string()),
                                &mut b.apu.channel_mask[ch],
                                true,
                            );
                        }
                    }
                    igEndMenu();
                }
                igSeparator();
                if igBeginMenu("Frame size", true) {
                    for s in 1..=8isize {
                        if igMenuItem_Bool(&(s.to_string() + "x"), None, s == app.scale, true) {
                            app.scale = s;
                            app.cfg.frame_size = s;
                            if app.emu_kind != ekNone {
                                resize_to_output(app);
                            }
                            app.cfg.save_config();
                        }
                    }
                    igSeparator();
                    if igMenuItem_Bool(&("Fullscreen  ".to_string() + MOD_KEY_STR + "+F"), None, app.fullscreen, true) {
                        let on = !app.fullscreen;
                        set_fullscreen(app, on);
                    }
                    igEndMenu();
                }
                igEndMenu();
            }

            if igBeginMenu("Debug", true) {
                let _ = igMenuItem_BoolPtr("Overlay", None, &mut app.enable_overlay, true);
                igSeparator();
                if let Some(d) = app.dbg.as_mut() {
                    gba_debug::render_menu_items(d);
                }
                if let Some(d) = app.gb_dbg.as_mut() {
                    gb_debug::render_menu_items(d);
                }
                igEndMenu();
            }

            let win_size = igGetWindowSize();
            overlay_h += win_size.y;
            igEndMainMenuBar();
        }
    }

    // PORT: the Nim's handler loads the ROM from inside the explorer; here
    // the explorer borrows app.fe and app.cfg, so the path it picks is
    // loaded as soon as it returns (after it closes its popup).
    let mut picked: Option<String> = None;
    let exts: &[&str] = if app.cfg.ds_beta { &ROM_DIALOG_EXTS_DS } else { &ROM_DIALOG_EXTS };
    render_file_explorer(&mut app.fe, &mut app.cfg, "ROM", open_rom, exts, &mut |path: &str| {
        picked = Some(path.to_string());
    });
    if let Some(path) = picked {
        load_rom(app, &path, false);
    }

    render_fault_notice(app);
    render_state_notice(app);
    render_config_notice(app);
    render_load_notice(app);
    render_battery_notice(app);

    render_config_editor(app);

    if app.enable_overlay {
        igSetNextWindowPos(ImVec2 { x: ui_px(10.0), y: overlay_h }, ImGuiCond_Always as i32, NO_POS);
        igSetNextWindowBgAlpha(0.5f32);
        let ov_flags = ImGuiWindowFlags_NoDecoration as i32
            | ImGuiWindowFlags_NoMove as i32
            | ImGuiWindowFlags_NoSavedSettings as i32;
        if igBegin("##overlay", Some(&mut app.enable_overlay), ov_flags) {
            let fps: f32 = app.io.unwrap().Framerate;
            igText(&format!("UI FPS:     {:.1}", fps as f64));
            igText(&format!("Frame time: {:.3} ms", (1000.0f32 / fps) as f64));
            igText(&format!("Emulation:  {:.1} fps", app.emu_fps as f32 as f64));
            if app.emu_kind == ekGBA {
                if let Some(g) = gba_emu!(app) {
                    // GB's APU has no queued-bytes getter, so this is GBA-only
                    // PORT: the getter does not exist under test_harness (as in
                    // the Nim, which cannot build this file so); 0 there.
                    #[cfg(not(feature = "test_harness"))]
                    let queued = g.audio_queued_bytes();
                    #[cfg(feature = "test_harness")]
                    let queued = {
                        let _ = g;
                        0u32
                    };
                    igText(&format!("Audio queue: {} bytes", queued));
                }
            }
            if app.cfg.rewind && app.emu_kind != ekNone {
                igText(&format!(
                    "Rewind: {} snapshots, {:.1} MB",
                    app.rewind.len() as i32,
                    app.rewind.mem_used() as f64 / (1024.0 * 1024.0)
                ));
            }
            igSeparator();
            for line in pr::info() {
                igTextUnformatted(&line);
            }
        }
        igEnd();
    }

    if let Some(d) = app.dbg.as_mut() {
        // PORT: the Nim's GbaDebug holds the core; here it is passed in.
        if let Some(g) = gba_emu!(app) {
            gba_debug::render_windows(d, g);
        }
    }
    if let Some(d) = app.gb_dbg.as_mut() {
        if let Some(b) = gb_emu!(app) {
            gb_debug::render_windows(d, b);
        }
    }
    render_cheats_widget(app);
    // load_state_slot fails while linked; the window says so up front.
    app.save_states.load_blocked = if app.netlink.is_some() || online_on(app) {
        "Loading is paused while linked.".to_string()
    } else {
        "".to_string()
    };
    render_save_states_widget(app);

    render_link_window(app);
    render_online_badge(app);

    let rom_types = if app.cfg.ds_beta { ".gba, .gb, .gbc, .nds, .zip" } else { ".gba, .gb, .gbc, .zip" };
    // A file dragged over the window: say what letting go does. SDL reports
    // the hover on macOS, X11 and Wayland; Windows only reports the drop.
    if app.drag_hover {
        if let Some(vp) = igGetMainViewport() {
            igSetNextWindowPos(vp.Pos, ImGuiCond_Always as i32, NO_POS);
            igSetNextWindowSize(vp.Size, ImGuiCond_Always as i32);
            igSetNextWindowBgAlpha(0.85f32);
            if igBegin("##drop_target", None, badge_flags()) {
                // A drop zone's outline, inset from the window's edges
                let inset = ui_px(16.0);
                let (p0, p1) = (
                    ImVec2 { x: vp.Pos.x + inset, y: vp.Pos.y + inset },
                    ImVec2 { x: vp.Pos.x + vp.Size.x - inset, y: vp.Pos.y + vp.Size.y - inset },
                );
                let dl = igGetWindowDrawList();
                let (rounding, thick) = (ui_px(12.0), ui_px(3.0));
                ImDrawList_AddRect(dl, p0, p1, 0x99FFFFFFu32, rounding, 0, thick);
                let title = "Release to load";
                // Twice the font's size before the UI scale (PushFont takes that one)
                let big = igGetStyle().FontSizeBase * 2.0;
                igPushFont(None, big);
                let t_size = calc_text_size(title);
                let t_h = igGetTextLineHeightWithSpacing();
                igPopFont();
                let d_size = calc_text_size(rom_types);
                let top = (vp.Size.y - t_h - d_size.y) * 0.5f32;
                igSetCursorPos(ImVec2 { x: (vp.Size.x - t_size.x) * 0.5f32, y: top });
                igPushFont(None, big);
                igTextUnformatted(title);
                igPopFont();
                igSetCursorPos(ImVec2 { x: (vp.Size.x - d_size.x) * 0.5f32, y: top + t_h });
                igTextDisabled(rom_types);
            }
            igEnd();
        }
    }

    // Home screen: point out that ROMs can be dragged onto the window
    if app.emu_kind == ekNone && !app.drag_hover {
        if let Some(vp) = igGetMainViewport() {
            let (vpos, vsize) = (vp.Pos, vp.Size);
            igSetNextWindowPos(
                ImVec2 { x: vpos.x + vsize.x * 0.5f32, y: vpos.y + vsize.y - ui_px(16.0) },
                ImGuiCond_Always as i32,
                ImVec2 { x: 0.5, y: 1.0 },
            );
            igSetNextWindowBgAlpha(0.0f32);
            if igBegin("##drop_hint", None, badge_flags()) {
                igTextDisabled(&("Drop a ROM here to play (".to_string() + rom_types + ")"));
            }
            igEnd();
        }
    }

    // Without it a paused game with the menu bar hidden looks frozen
    if (app.paused || app.rewinding) && app.emu_kind != ekNone {
        if let Some(vp) = igGetMainViewport() {
            let (vpos, vsize) = (vp.Pos, vp.Size);
            igSetNextWindowPos(
                ImVec2 { x: vpos.x + vsize.x - ui_px(10.0), y: vpos.y + overlay_h + ui_px(4.0) },
                ImGuiCond_Always as i32,
                ImVec2 { x: 1.0, y: 0.0 },
            );
            igSetNextWindowBgAlpha(0.5f32);
            if igBegin("##paused_badge", None, badge_flags()) {
                igText(if app.rewinding { "<< Rewinding" } else { "Paused" });
            }
            igEnd();
        }
    }

    igRender();
    pr::imgui_render(igGetDrawData());
}
