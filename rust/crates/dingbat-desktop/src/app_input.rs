//! src/dingbat.nim lines 1596-1925: Controllers, Input, FPS Title.
use super::*;

// ──────────────────────────── Controllers ────────────────────────────

// Left-stick-as-dpad and right-trigger fast-forward thresholds (not rebindable)
pub const STICK_DEADZONE: i16 = 8000i16;
pub const TRIGGER_THRESHOLD: i16 = 8000i16;

/// A `set[Input]` bit mask's members in ordinal order (Nim's `for x in set`).
pub fn set_inputs(mask: u64) -> Vec<Input> {
    Input::ALL.iter().copied().filter(|i| mask & (1u64 << i.ord()) != 0).collect()
}

/// The same for a `set[DsInput]`.
pub fn set_ds_inputs(mask: u64) -> Vec<DsInput> {
    DsInput::ALL.iter().copied().filter(|i| mask & (1u64 << i.ord()) != 0).collect()
}

pub fn emu_pad_input(app: &mut App, inp: Input, pressed: bool) {
    if online_on(app) {
        return;
    }
    match app.emu_kind {
        ekGBA => {
            if let Some(g) = gba_emu!(app) {
                gba::handle_input(g, inp, pressed);
            }
        }
        ekGB => {
            if let Some(g) = gb_emu!(app) {
                gb::handle_input(g, inp, pressed);
            }
        }
        ekNDS => {
            if let Some(n) = app.nds.as_mut() {
                nds_game::press(n, inp, pressed);
            }
        }
        ekNone => {}
    }
}

pub fn push_held_input(app: &mut App) {
    // Tell the core what changed in the merged held state
    let (pressed, released) = take_changes(&mut app.held);
    for inp in set_inputs(released as u64) {
        emu_pad_input(app, inp, false);
    }
    for inp in set_inputs(pressed as u64) {
        emu_pad_input(app, inp, true);
    }
    if app.emu_kind == ekNDS && app.nds.is_some() {
        let (ds_pressed, ds_released) = take_ds_changes(&mut app.held);
        for inp in set_ds_inputs(ds_released as u64) {
            nds_game::press_ds_input(app.nds.as_mut().unwrap(), inp, false);
        }
        for inp in set_ds_inputs(ds_pressed as u64) {
            nds_game::press_ds_input(app.nds.as_mut().unwrap(), inp, true);
        }
    }
}

pub fn apply_trigger(app: &mut App) {
    // The right trigger's fast forward, onto the running core's speed toggles
    macro_rules! onto {
        ($apu:expr, $linked:expr) => {{
            let mut speed = Speed { sync: $apu.sync, turbo: $apu.turbo };
            held_input::apply_trigger(&mut app.held, &mut speed, $linked);
            $apu.sync = speed.sync;
            $apu.turbo = speed.turbo;
        }};
    }
    let linked = app.netlink.is_some() || online_on(app);
    match app.emu_kind {
        ekGBA => {
            if let Some(g) = gba_emu!(app) {
                onto!(g.apu, linked);
            }
        }
        ekGB => {
            if let Some(g) = gb_emu!(app) {
                onto!(g.apu, linked);
            }
        }
        ekNDS => {
            if let Some(n) = app.nds.as_mut() {
                onto!(n, linked);
            }
        }
        ekNone => {}
    }
}

pub fn new_core_takes_held_input(app: &mut App) {
    // A fresh core holds nothing: press what the player still holds, and
    // fast-forward again under a trigger still pulled
    core_replaced(&mut app.held);
    push_held_input(app);
    apply_trigger(app);
}

pub fn update_rumble(app: &mut App) {
    // 80 ms effects re-triggered every 50 ms make a continuous buzz; an
    // explicit stop on the off edge keeps short pulses crisp.
    let was_on = app.rumble_on;
    let motor_on = match app.emu_kind {
        ekGB => match gb_emu!(app) {
            Some(g) => gb::mbc_rumble(&g.cartridge),
            None => false,
        },
        ekGBA => match gba_emu!(app) {
            Some(g) => gba::gpio_rumble(g),
            None => false,
        },
        ekNDS | ekNone => false,
    };
    app.rumble_on = app.cfg.gb_rumble && !app.paused && motor_on;
    if app.rumble_on {
        let now = get_ticks();
        if now - app.rumble_last_pulse >= 50 {
            app.rumble_last_pulse = now;
            for pad in app.controllers.values() {
                // 0.6 strong (low-freq) / 0.4 weak (high-freq), matching the web UI
                let _ = rumble_gamepad(*pad, 0x9999u16, 0x6666u16, 80);
            }
        }
    } else if was_on {
        for pad in app.controllers.values() {
            let _ = rumble_gamepad(*pad, 0, 0, 0);
        }
    }
}

// ──────────────────────────── Input ────────────────────────────

pub fn open_dropped(app: &mut App, path: &str) {
    // A file dropped on the window: a ROM or a zip loads (a DS game too with
    // DS beta on), anything else is ignored
    if is_rom_file(path) || (app.cfg.ds_beta && is_nds_file(path)) {
        load_rom(app, path, false);
    }
}

pub fn nds_view_top_left(app: &mut App) -> (isize, isize, isize, isize) {
    // The picture's rect in window units, top-left origin, for the stylus
    // (game_viewport's is GL's: bottom-up, in pixels).
    let (mut ww, mut wh) = (0i32, 0i32);
    let _ = get_window_size(app.window.unwrap(), &mut ww, &mut wh);
    let (vx, vy, vw, vh) = letterbox(app, ww, wh);
    (vx, wh as isize - vy - vh, vw, vh)
}

fn is_ev(t: SDL_EventType, e: SDL_EventType) -> bool {
    t == e
}

pub fn handle_input(app: &mut App) {
    #[cfg(feature = "gui_driver")]
    {
        // A pushed drop event can't carry its path through SDL's event memory,
        // so the driver hands it over here.
        if gui_driver::dropped().len() > 0 {
            let path = gui_driver::dropped();
            gui_driver::set_dropped("");
            open_dropped(app, &path);
        }
    }
    let mut evt = SDL_Event::default();
    while poll_event(&mut evt) {
        let _ = ImGui_ImplSDL3_ProcessEvent(&evt);

        let t = evt.type_();
        if is_ev(t, SDL_EVENT_KEY_DOWN) || is_ev(t, SDL_EVENT_KEY_UP) {
            let pressed = evt.key().down;
            let kev = *evt.key();
            // The unmodified key: SDL 3's event keycode is shifted (Shift or Caps
            // Lock turn 'z' into 'Z'), which no binding names
            let sym: i32 = if kev.scancode == SDL_SCANCODE_UNKNOWN {
                kev.key.0 as i32
            } else {
                get_key_from_scancode(kev.scancode, SDL_Keymod(0), true).0 as i32
            };
            let mods = kev.r#mod.0 as u32;

            // Releases are applied before any of these filters (held_input.nim)
            let imgui_keyboard = app.io.is_some() && app.io.unwrap().WantCaptureKeyboard;
            let capturing = capturing_keys(&mut app.ce);
            let route = route_key(
                &mut app.held,
                &app.cfg.keybindings,
                sym,
                pressed,
                kev.repeat,
                (mods & MOD_KEY_MASK.0 as u32) != 0,
                imgui_keyboard,
                capturing,
                if app.emu_kind == ekNDS { &app.cfg.nds_keybindings } else { &app.no_ds_keys },
            );
            push_held_input(app);
            match route {
                krNone => {}
                krCapture => {
                    key_released(&mut app.ce.keybindings, sym);
                }
                krShortcut => {
                    if sym == SDLK_R.0 as i32 {
                        reset_game(app);
                    } else if sym == SDLK_P.0 as i32 {
                        app.paused = !app.paused;
                    } else if sym == SDLK_N.0 as i32 {
                        // Frame advance would desync a live link
                        if app.paused && app.emu_kind != ekNone && app.netlink.is_none() && !online_on(app) {
                            app.pending_step = true;
                        }
                    } else if sym == SDLK_S.0 as i32 {
                        if app.emu_kind != ekNone {
                            app.pending_save = true;
                        }
                    } else if sym == SDLK_L.0 as i32 {
                        // Loading a save state mid-link would desync the pair.
                        if app.emu_kind != ekNone && app.netlink.is_none() && !online_on(app) {
                            app.pending_load = true;
                        }
                    } else if sym == SDLK_F.0 as i32 {
                        let on = !app.fullscreen;
                        set_fullscreen(app, on);
                    } else if sym == SDLK_Q.0 as i32 {
                        app.running = false;
                    }
                }
                krMark => {
                    // input log: mark this screen as a checkpoint
                    input_log_mark(app);
                }
                krScreenshot => {
                    save_screenshot(app);
                }
                krRewind => {
                    // Hold-to-rewind (off while linked: it desyncs)
                    app.rewinding = pressed && app.cfg.rewind && app.emu_kind != ekNone && app.netlink.is_none();
                }
                krFastForward => {
                    // Shift+Tab = 2x, Tab = unbounded; mutually exclusive
                    macro_rules! toggle {
                        ($apu:expr) => {{
                            if (mods & SDL_KMOD_SHIFT.0 as u32) != 0 {
                                $apu.turbo = !$apu.turbo;
                                if $apu.turbo {
                                    $apu.sync = true;
                                }
                            } else {
                                $apu.sync = !$apu.sync;
                                if !$apu.sync {
                                    $apu.turbo = false;
                                }
                            }
                        }};
                    }
                    // Off while linked (would run ahead of the peer); online, 2x is the
                    // pair's (service_online tells the friend), unbounded is not
                    if online_on(app) && (mods & SDL_KMOD_SHIFT.0 as u32) == 0 {
                    } else if app.emu_kind == ekGBA && gba_emu!(app).is_some() && app.netlink.is_none() {
                        toggle!(gba_emu!(app).unwrap().apu);
                    } else if app.emu_kind == ekGB && gb_emu!(app).is_some() {
                        toggle!(gb_emu!(app).unwrap().apu);
                    } else if app.emu_kind == ekNDS && app.nds.is_some() {
                        toggle!(app.nds.as_mut().unwrap());
                    }
                }
                krChannel => {
                    // Feedback is visible in the Audio/Video > Channels submenu
                    let ch = (sym as isize - SDLK_1.0 as isize) as usize;
                    if app.emu_kind == ekGBA && gba_emu!(app).is_some() {
                        let g = gba_emu!(app).unwrap();
                        g.apu.channel_mask[ch] = !g.apu.channel_mask[ch];
                    } else if app.emu_kind == ekGB && gb_emu!(app).is_some() && ch < 4 {
                        let g = gb_emu!(app).unwrap();
                        g.apu.channel_mask[ch] = !g.apu.channel_mask[ch];
                    }
                }
            }
        } else if is_ev(t, SDL_EVENT_GAMEPAD_ADDED) {
            let id = evt.gdevice().which;
            if !app.controllers.contains_key(&id) {
                let pad = open_gamepad(id);
                if let Some(pad) = pad {
                    app.controllers.insert(id, pad);
                    pad_added(&mut app.held, id.0 as i32);
                }
            }
        } else if is_ev(t, SDL_EVENT_GAMEPAD_REMOVED) {
            let id = evt.gdevice().which;
            if app.controllers.contains_key(&id) {
                close_gamepad(app.controllers[&id]);
                app.controllers.remove(&id);
            }
            // Unplugged mid-press: let go of what this pad held, and only that
            pad_removed(&mut app.held, id.0 as i32);
            push_held_input(app);
            apply_trigger(app);
        } else if is_ev(t, SDL_EVENT_GAMEPAD_BUTTON_DOWN) || is_ev(t, SDL_EVENT_GAMEPAD_BUTTON_UP) {
            let pressed = evt.gbutton().down;
            let button = evt.gbutton().button as i32;
            let pad = evt.gbutton().which.0 as i32;
            if pressed && app.emu_kind == ekNDS && app.cfg.nds_controller_bindings.contains_key(&button) {
                // A DS game's X or Y, ahead of the button's GB/GBA input
                let ds = app.cfg.nds_controller_bindings[&button];
                pad_ds_button(&mut app.held, pad, button, ds, true);
            } else {
                let bound = app.cfg.controller_bindings.contains_key(&button);
                let inp = if bound { app.cfg.controller_bindings[&button] } else { Input::ALL[0] };
                pad_button(&mut app.held, pad, button, bound, inp, pressed);
                if !pressed {
                    pad_ds_button(&mut app.held, pad, button, DsInput::dsX, false);
                }
            }
            push_held_input(app);
            if !pressed && capturing_buttons(&mut app.ce) {
                button_released(&mut app.ce.controller, button);
            }
        } else if is_ev(t, SDL_EVENT_GAMEPAD_AXIS_MOTION) {
            let ax = *evt.gaxis();
            let pad = ax.which.0 as i32;
            if ax.axis == SDL_GAMEPAD_AXIS_LEFTX.0 as u8 {
                pad_stick(&mut app.held, pad, Input::LEFT, ax.value < -STICK_DEADZONE);
                pad_stick(&mut app.held, pad, Input::RIGHT, ax.value > STICK_DEADZONE);
            } else if ax.axis == SDL_GAMEPAD_AXIS_LEFTY.0 as u8 {
                pad_stick(&mut app.held, pad, Input::UP, ax.value < -STICK_DEADZONE);
                pad_stick(&mut app.held, pad, Input::DOWN, ax.value > STICK_DEADZONE);
            } else if ax.axis == SDL_GAMEPAD_AXIS_RIGHT_TRIGGER.0 as u8 {
                pad_trigger(&mut app.held, pad, ax.value > TRIGGER_THRESHOLD);
            }
            push_held_input(app);
            apply_trigger(app);
        } else if is_ev(t, SDL_EVENT_WINDOW_RESIZED) || is_ev(t, SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED) {
            // Each present takes the back buffer's size afresh (pr.begin): a move
            // between 1x and Retina changes only that. ImGui follows by itself.
            if is_ev(t, SDL_EVENT_WINDOW_RESIZED) {
                track_fullscreen(app);
            }
        } else if is_ev(t, SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED) {
            // SDL keeps a Windows or X11 window's size in pixels, so rescale the
            // menus and resize the window for the new scale. On macOS the UI scale
            // stays 1 and nothing changes.
            let s = display_ui_scale(app.window.unwrap());
            if s != ui_scale() {
                apply_ui_scale(app, s);
                resize_to_output(app);
            }
        } else if is_ev(t, SDL_EVENT_WINDOW_ENTER_FULLSCREEN) || is_ev(t, SDL_EVENT_WINDOW_LEAVE_FULLSCREEN) {
            // Sent once the transition is over (macOS animates Spaces)
            track_fullscreen(app);
        } else if is_ev(t, SDL_EVENT_MOUSE_MOTION) {
            app.last_mouse_tick = get_ticks();
            // The stylus follows the mouse while down, clamped to the bottom screen
            if app.emu_kind == ekNDS && app.nds.is_some() && app.nds.as_ref().unwrap().stylus {
                let view = nds_view_top_left(app);
                let t = touch_point(evt.motion().x as isize, evt.motion().y as isize, view);
                nds_game::set_touch(app.nds.as_mut().unwrap(), t.x, t.y, true);
            }
        } else if is_ev(t, SDL_EVENT_MOUSE_BUTTON_DOWN) {
            // Stylus: a left click on the bottom screen, not on ImGui
            if app.emu_kind == ekNDS
                && app.nds.is_some()
                && evt.button().button as i32 == SDL_BUTTON_LEFT
                && !(app.io.is_some() && app.io.unwrap().WantCaptureMouse)
            {
                let view = nds_view_top_left(app);
                let t = touch_point(evt.button().x as isize, evt.button().y as isize, view);
                if t.bottom {
                    nds_game::set_touch(app.nds.as_mut().unwrap(), t.x, t.y, true);
                }
            }
        } else if is_ev(t, SDL_EVENT_MOUSE_BUTTON_UP) {
            if app.emu_kind == ekNDS
                && app.nds.is_some()
                && app.nds.as_ref().unwrap().stylus
                && evt.button().button as i32 == SDL_BUTTON_LEFT
            {
                nds_game::lift_stylus(app.nds.as_mut().unwrap());
            }
        } else if is_ev(t, SDL_EVENT_DROP_POSITION) {
            app.drag_hover = true;
        } else if is_ev(t, SDL_EVENT_DROP_COMPLETE) {
            // dropped, or dragged back out
            app.drag_hover = false;
        } else if is_ev(t, SDL_EVENT_DROP_FILE) {
            let path = evt.drop_data(); // SDL owns the string
            open_dropped(app, &path);
        } else if is_ev(t, SDL_EVENT_QUIT) {
            app.running = false;
        }
    }
}

// ──────────────────────────── FPS Title ────────────────────────────

pub fn update_fps_title(app: &mut App, emulated: bool) {
    // Count emulated frames only: the loop runs at the display's refresh rate
    if emulated {
        app.fps_frames += 1;
    }
    let now = SystemTime::now();
    app.fps_us += match now.duration_since(app.fps_last_time) {
        Ok(d) => d.as_micros() as i64,
        Err(e) => -(e.duration().as_micros() as i64),
    };
    app.fps_last_time = now;
    let cur_sec = unix_now() % 60;
    if cur_sec != app.fps_second {
        let fps = if app.fps_us > 0 { app.fps_frames as f64 * 1_000_000.0 / app.fps_us as f64 } else { 0.0 };
        app.emu_fps = fps;
        let title = if app.emu_kind == ekNone {
            "dingbat".to_string()
        } else if app.paused {
            "dingbat - PAUSED".to_string()
        } else if app.emu_kind == ekGBA && gba_emu!(app).is_some() && gba_emu!(app).unwrap().cpu.stopped {
            "dingbat - SLEEPING".to_string()
        } else if app.emu_kind == ekNDS && app.nds.is_some() && nds_game::asleep(app.nds.as_mut().unwrap()) {
            "dingbat - SLEEPING".to_string()
        } else {
            format!("dingbat - {:.1} fps", fps)
        };
        // Set after the next present, when the loop has the most time to spare
        // (setting it takes ~2.7 ms on macOS, enough to make a frame miss)
        app.pending_title = title;
        app.fps_frames = 0;
        app.fps_us = 0;
        app.fps_second = cur_sec;
    }
}
