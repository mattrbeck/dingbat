//! Online link.
//!
//! The online link's hooks are App's `OnlineHost` methods, at the end of this
//! file.
use super::*;

// ──────────────────────────── Online link ────────────────────────────

pub fn online_ready(app: &mut App) -> bool {
    (app.emu_kind == ekGBA || app.emu_kind == ekGB) && (gba_emu!(app).is_some() || gb_emu!(app).is_some())
}

pub fn online_bits(app: &mut App) -> u16 {
    // What the player holds, as the rollback's input word (bit i = Input(i),
    // the web's and iOS's layout).
    let mut result = 0u16;
    for inp in set_inputs(held(&app.held) as u64) {
        result = result | (1u16 << inp.ord());
    }
    result
}

pub fn online_turbo_now(app: &mut App) -> bool {
    if let Some(g) = gba_emu!(app) {
        g.apu.turbo
    } else if let Some(g) = gb_emu!(app) {
        g.apu.turbo
    } else {
        false
    }
}

pub fn set_online_turbo(app: &mut App, on: bool) {
    macro_rules! apply {
        ($apu:expr) => {{
            $apu.turbo = on;
            if on {
                $apu.sync = true;
            }
        }};
    }
    if gba_emu!(app).is_some() {
        apply!(gba_emu!(app).unwrap().apu);
    } else if gb_emu!(app).is_some() {
        apply!(gb_emu!(app).unwrap().apu);
    }
}

pub fn online_session_cores_live(app: &mut App) {
    // The session's local core is the one the picture, audio and menus serve.
    // The session owns it (gba_emu!/gb_emu! find it there); the solo core is
    // dropped here.
    let g = online_link::local_gba(app.online.as_mut().unwrap()).is_some();
    let b = online_link::local_gb(app.online.as_mut().unwrap()).is_some();
    if g {
        app.gba_emu = None;
        app.gb_emu = None;
        app.emu_kind = ekGBA;
        app.dbg = Some(new_gba_debug());
        app.gb_dbg = None;
    } else if b {
        app.gb_emu = None;
        app.gba_emu = None;
        app.emu_kind = ekGB;
        app.gb_dbg = Some(new_gb_debug());
        app.dbg = None;
    }
    apply_master_volume(app);
    apply_pitch_correct_ff(app);
    apply_audio_lowpass(app);
    app.lcd_resp.reset();
}

/// init_online's `options()`.
pub fn online_core_options(app: &mut App) -> CoreOptions {
    let boot = app.cfg.boot_settings(&app.boot_overrides);
    // No Super Game Boy: the web's and iOS's link cores have none.
    CoreOptions {
        gb_bootrom: app.cfg.gb_bootrom_path.clone(),
        headless: app.cfg.headless,
        gb_run_bios: boot.gb_run_bios,
        sgb: false,
        bios_path: boot.bios_path.clone(),
        run_bios: boot.run_bios,
        use_hle: boot.use_hle,
        hle_after_bios: boot.hle_after_bios,
        gb_rtc_frozen_at: None,
    }
}

pub fn init_online(app: &mut App, signal_url: &str) {
    let _ = net_init();
    // The hooks are App's OnlineHost methods (below).
    app.online = Some(new_online_link(
        &path_join(&config_dir(), "link-cache"),
        &path_join(&config_dir(), "link-live.json"),
        signal_url,
    ));
    online_link::bye_on_relaunch(app);
}

pub fn online_step(app: &mut App) -> bool {
    // One session frame; false while stalled on the friend.
    #[cfg(feature = "gui_driver")]
    {
        if app.link_stop_at > 0 && online_link::head(app.online.as_mut().unwrap()) >= app.link_stop_at {
            if !app.link_stop_said && online_link::confirmed(app.online.as_mut().unwrap()) >= app.link_stop_at - 1 {
                app.link_stop_said = true;
                println!(
                    "ONLINE CHECKSUM {} {:016X}",
                    app.link_stop_at,
                    online_link::checksum(app.online.as_mut().unwrap())
                );
            }
            return false;
        }
    }
    let bits = online_bits(app);
    if online_link::tick(app, bits) < 0 {
        return false;
    }
    app.online_moved_at = get_ticks();
    if gba_emu!(app).is_some() {
        note_gba_frame(app);
    }
    true
}

pub fn service_online(app: &mut App) {
    // Per iteration: the network, then this side's pause and 2x to the
    // friend (both run both games, so a one-sided change would just stall).
    if app.online.is_none() {
        return;
    }
    online_link::service(app);
    let toasts = app.online.as_mut().unwrap().toasts.clone();
    for t in toasts.iter() {
        show_toast(app, t);
    }
    app.online.as_mut().unwrap().toasts.truncate(0);
    if app.online_froze {
        if !online_link::active(app.online.as_mut().unwrap()) {
            app.online_froze = false;
            app.paused = app.online_was_paused;
        } else {
            app.paused = true; // play now would be thrown away at the start
        }
    }
    if online_on(app) {
        if app.paused != app.online_paused {
            app.online_paused = app.paused;
            let p = app.paused;
            online_link::send_pause(app.online.as_mut().unwrap(), p);
        }
        let turbo = online_turbo_now(app);
        if turbo != app.online_turbo {
            app.online_turbo = turbo;
            online_link::send_speed(app.online.as_mut().unwrap(), turbo);
        }
    }
}

/// The text of a C char buffer, up to its first NUL.
pub fn buf_text(buf: &[u8]) -> String {
    let mut code = String::new();
    for &c in buf {
        if c == 0 {
            break;
        }
        code.push(c as char);
    }
    code
}

pub fn render_online_section(app: &mut App) {
    // The Link Cable window's Online tab: link with anyone, anywhere.
    if app.online.is_none() {
        return;
    }
    if started(app.online.as_mut().unwrap()) {
        igText("Linked with your friend.");
        if reconnecting(app.online.as_mut().unwrap()) {
            igText("Reconnecting...");
        } else if app.online.as_ref().unwrap().peer_away_shown {
            igText("Your friend switched away.");
        }
        igTextWrapped("Rewind, fast forward, cheats and state loading are off while linked.");
        if igButton("Disconnect##online", ImVec2 { x: 0.0, y: 0.0 }) {
            online_link::disconnect(app);
        }
        return;
    }
    if let Some(title) = app.online.as_ref().unwrap().mismatch_question.clone() {
        igTextWrapped(&if title.is_empty() {
            "Your friend is playing a different game.".to_string()
        } else {
            format!("Your friend is playing \u{201c}{}\u{201d}.", title)
        });
        igTextWrapped("To link different games, you'll each send the other a temporary copy of your game.");
        if igButton("Cancel##online_mismatch", ImVec2 { x: 0.0, y: 0.0 }) {
            online_link::answer_mismatch(app, false);
        }
        igSameLine(0.0, -1.0);
        if igButton("Connect##online_mismatch", ImVec2 { x: 0.0, y: 0.0 }) {
            online_link::answer_mismatch(app, true);
        }
        return;
    }
    if !online_ready(app) {
        igTextWrapped("Load a Game Boy or GBA game to link online.");
        return;
    }
    igTextWrapped(
        &("Link with a friend anywhere: on dingbat.gg, the iPhone app ".to_string()
            + "or another dingbat. You both type the same code."),
    );
    igSetNextItemWidth(ui_px(180.0));
    let typed = igInputTextWithHint(
        "##online_code",
        "Code (e.g. PIKACHU)",
        &mut app.online_code,
        ImGuiInputTextFlags_EnterReturnsTrue as i32 | ImGuiInputTextFlags_CharsUppercase as i32
    );
    igSameLine(0.0, -1.0);
    let code = buf_text(&app.online_code);
    if online_link::active(app.online.as_mut().unwrap()) {
        if igButton("Cancel##online", ImVec2 { x: 0.0, y: 0.0 }) {
            online_link::disconnect(app);
        }
    } else if igButton("Connect##online", ImVec2 { x: 0.0, y: 0.0 }) || typed {
        // One cable at a time: the same-machine pairing stops.
        link_auto_stop(app);
        link_cancel_setup(app);
        online_link::connect(app, &code);
    }
    let ol = app.online.as_ref().unwrap();
    if ol.status.len() > 0 {
        if ol.status_error {
            igTextColored(ImVec4 { x: 1.0, y: 0.45, z: 0.4, w: 1.0 }, &ol.status);
        } else {
            igTextWrapped(&ol.status);
        }
    }
}

pub fn render_online_badge(app: &mut App) {
    let text = online_badge_text(app);
    if text.len() == 0 {
        return;
    }
    let vp = igGetMainViewport();
    if vp.is_none() {
        return;
    }
    let vp = vp.unwrap();
    let (vpos, vsize) = (vp.Pos, vp.Size);
    igSetNextWindowPos(
        ImVec2 { x: vpos.x + vsize.x * 0.5f32, y: vpos.y + vsize.y - ui_px(12.0) },
        ImGuiCond_Always as i32,
        ImVec2 { x: 0.5, y: 1.0 },
    );
    igSetNextWindowBgAlpha(0.7f32);
    let flags = ImGuiWindowFlags_NoDecoration as i32
        | ImGuiWindowFlags_NoMove as i32
        | ImGuiWindowFlags_NoInputs as i32
        | ImGuiWindowFlags_NoSavedSettings as i32
        | ImGuiWindowFlags_AlwaysAutoResize as i32;
    if igBegin("##online_badge", None, flags) {
        igTextUnformatted(&text);
    }
    igEnd();
}

// ---- init_online's hooks ----

impl OnlineHost for App {
    fn ol(&mut self) -> &mut OnlineLink {
        self.online.as_mut().unwrap()
    }

    fn now_ms(&mut self) -> i64 {
        get_ticks() as i64
    }

    fn has_log(&self) -> bool {
        true
    }

    fn log(&mut self, m: &str) {
        println!("{}", m);
    }

    fn capture(&mut self) -> (String, Vec<u8>) {
        let app = self;
        // Frozen at the snapshot so the game cannot run past it; a setup that
        // then fails gives it back (service_online).
        if !app.online_froze {
            app.online_froze = true;
            app.online_was_paused = app.paused;
        }
        app.paused = true;
        match app.emu_kind {
            ekGBA => {
                let g = gba_emu!(app).unwrap();
                (g.rom_path.clone(), g.state_bytes(false))
            }
            ekGB => {
                let g = gb_emu!(app).unwrap();
                (g.rom_path.clone(), g.state_bytes(false))
            }
            ekNDS | ekNone => ("".to_string(), Vec::new()),
        }
    }

    fn make_gba(&mut self, rom: &str) -> Result<Option<Box<Gba>>, String> {
        let app = self;
        let mut opts = online_core_options(app);
        if app.online.as_ref().unwrap().session_bios_hle {
            // the friend's BIOS differs: both on HLE
            opts.bios_path = "".to_string();
            opts.use_hle = true;
            opts.run_bios = false;
            opts.hle_after_bios = false;
        }
        let mut built = build_core(rom, &opts);
        if built.gba.is_none() {
            return Ok(None);
        }
        let g = built.gba.as_mut().unwrap();
        g.mp2k_hle = app.cfg.mp2k_hle;
        g.set_fifo_interp(app.cfg.fifo_interp);
        Ok(built.gba)
    }

    fn make_gb(&mut self, rom: &str, rtc_epoch: i64) -> Result<Option<Box<Gb>>, String> {
        let opts = CoreOptions { gb_rtc_frozen_at: Some(rtc_epoch), ..online_core_options(self) };
        Ok(build_core(rom, &opts).gb)
    }

    fn started(&mut self) {
        let app = self;
        app.online_froze = false;
        online_session_cores_live(app);
        app.rewind.clear();
        app.rewinding = false;
        // Cheats on one side would desync: the widget lets go of the solo engine
        app.cheats.window = false;
        let platform = if app.emu_kind == ekGBA { CheatPlatform::Gba } else { CheatPlatform::Gb };
        attach(&mut app.cheats, None, platform);
        core_replaced(&mut app.held);
        let _ = take_changes(&mut app.held);
        app.paused = false;
        app.online_paused = false;
        set_online_turbo(app, false);
        app.online_turbo = false;
        app.online_moved_at = get_ticks();
        link_auto_stop(app);
        link_cancel_setup(app);
    }

    fn has_bios(&self) -> bool {
        true
    }

    fn bios(&mut self) -> BiosIdentity {
        let o = online_core_options(self);
        // An unreadable image reads as no BIOS.
        bios_identity(
            &o.bios_path,
            if o.use_hle {
                0
            } else if o.hle_after_bios {
                2
            } else {
                1
            },
        )
        .unwrap_or_default()
    }

    fn has_resynced(&self) -> bool {
        true
    }

    fn resynced(&mut self) {
        let app = self;
        // A re-sync built fresh cores: the new local one plays on, at 2x if it was.
        online_session_cores_live(app);
        core_replaced(&mut app.held);
        let _ = take_changes(&mut app.held);
        let t = app.online_turbo;
        set_online_turbo(app, t);
    }

    fn ended(&mut self) {
        let app = self;
        let (g, b) = take_solo(app.online.as_mut().unwrap());
        if g.is_some() {
            app.gba_emu = g;
            app.dbg = Some(new_gba_debug());
        } else if b.is_some() {
            app.gb_emu = b;
            app.gb_dbg = Some(new_gb_debug());
        }
        app.rewind.clear();
        set_online_turbo(app, false);
        // The solo core is the session's (no cheats): its codes come back
        let platform = if app.emu_kind == ekGBA { CheatPlatform::Gba } else { CheatPlatform::Gb };
        attach(&mut app.cheats, cheat_engine!(app), platform);
        load_cheats(app);
        new_core_takes_held_input(app);
    }

    fn remote_pause(&mut self, on: bool) {
        self.paused = on;
        self.online_paused = on;
    }

    fn remote_speed(&mut self, on: bool) {
        set_online_turbo(self, on);
        self.online_turbo = on;
    }

    fn paused(&mut self) -> bool {
        self.paused
    }

    fn double(&mut self) -> bool {
        online_turbo_now(self)
    }

    fn away(&mut self) -> bool {
        false
    }
}
