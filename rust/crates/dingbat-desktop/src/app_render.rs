//! dingbat.nim lines 930-1193: Screenshots, and Rendering up to show_menu_bar.
use super::*;

// ──────────────────────────── Screenshots ────────────────────────────

/// BGR555 to 8-bit RGB. `correct` mirrors the present shader's colour
/// correction (AGB model, or CGB with `gbc`) so the PNG matches the screen.
pub fn bgr555_to_rgb(px: u16, correct: bool, gbc: bool) -> [u8; 3] {
    let mut result = [0u8; 3];
    let r5 = (px & 0x1F) as f64 / 31.0;
    let g5 = ((px >> 5) & 0x1F) as f64 / 31.0;
    let b5 = ((px >> 10) & 0x1F) as f64 / 31.0;
    if correct && gbc {
        const lum: f64 = 0.94;
        let r = r5.powf(2.2) * lum;
        let g = g5.powf(2.2) * lum;
        let b = b5.powf(2.2) * lum;
        let mixed = [0.82 * r + 0.240 * g - 0.060 * b,
                     0.125 * r + 0.665 * g + 0.210 * b,
                     0.195 * r + 0.075 * g + 0.730 * b];
        for i in 0..=2 {
            result[i] = 255.0f64.min((0.0f64.max(1.0f64.min(mixed[i])).powf(1.0 / 2.2) * 255.0).round()) as u8;
        }
    } else if correct {
        let r = r5.powf(4.0);
        let g = g5.powf(4.0);
        let b = b5.powf(4.0);
        let mixed = [(0.0 * b + 50.0 * g + 240.0 * r) / 255.0,
                     (30.0 * b + 230.0 * g + 10.0 * r) / 255.0,
                     (220.0 * b + 10.0 * g + 50.0 * r) / 255.0];
        for i in 0..=2 {
            result[i] = 255.0f64.min((mixed[i].powf(1.0 / 2.2) * 255.0).round()) as u8;
        }
    } else {
        result[0] = (r5 * 255.0).round() as u8;
        result[1] = (g5 * 255.0).round() as u8;
        result[2] = (b5 * 255.0).round() as u8;
    }
    result
}

/// Nim's changeFileExt(path, ""): the name without its extension (a leading
/// dot is not one).
fn change_file_ext_none(name: &str) -> String {
    let b = name.as_bytes();
    for i in (0..b.len()).rev() {
        if b[i] == b'/' {
            break;
        }
        if b[i] == b'.' {
            if i > 0 && b[i - 1] != b'/' {
                return name[..i].to_string();
            }
            break;
        }
    }
    name.to_string()
}

/// Write the current frame to config_dir/screenshots/<rom>-<timestamp>.png,
/// colour-corrected when the setting is on so it matches the screen.
pub fn save_screenshot(app: &mut App) {
    if app.emu_kind == ekNone {
        return;
    }
    let border = sgb_border_active(app);
    // A DS game's picture as shown: with HD 3D on, the HD screens
    let (w, h) = if app.emu_kind == ekNDS { screen_size(app.nds.as_mut().unwrap()) } else { output_size(app) };
    let correct = app.cfg.color_correction;
    let gbc = app.emu_kind == ekGB;
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    let shades = dmg_shades_on(app);
    let mut put = |i: isize, v: u16, corr: bool| {
        let c = if shades && gb::dmg_shade(v) >= 0 { dmg_shade_rgb(v) } else { bgr555_to_rgb(v, corr, gbc) };
        rgb[(i * 3 + 0) as usize] = c[0];
        rgb[(i * 3 + 1) as usize] = c[1];
        rgb[(i * 3 + 2) as usize] = c[2];
    };
    if border {
        // The shader's composite: backdrop, Game Boy window at (48, 40), opaque
        // border on top. The border is SNES art: no LCD colour correction.
        let s = gb_emu!(app).unwrap();
        // PORT: the border's words copied (the core lends them mutably).
        let bp: Vec<u16> = gb::sgb_border_ptr(s).to_vec();
        let backdrop = gb::sgb_backdrop(s);
        for i in 0..w * h {
            put(i, backdrop, false);
        }
        for y in 0..GB_H {
            for x in 0..GB_W {
                put((y + 40) * w + (x + 48), s.ppu.framebuffer[(y * GB_W + x) as usize], correct);
            }
        }
        for i in 0..w * h {
            if (bp[i as usize] & 0x8000u16) != 0 {
                put(i, bp[i as usize] & 0x7FFFu16, false);
            }
        }
    } else {
        match app.emu_kind {
            ekGBA => {
                let fb = &gba_emu!(app).unwrap().ppu.framebuffer;
                for i in 0..w * h {
                    put(i, fb[i as usize], correct);
                }
            }
            ekGB => {
                let fb = &gb_emu!(app).unwrap().ppu.framebuffer;
                for i in 0..w * h {
                    put(i, fb[i as usize], correct);
                }
            }
            ekNDS => {
                // Both screens, top above bottom; the DS's own LCDs, so no correction
                let mut pic: Vec<u16> = Vec::new();
                compose(app.nds.as_mut().unwrap(), &mut pic, true);
                for i in 0..w * h {
                    put(i, pic[i as usize], false);
                }
            }
            ekNone => return,
        }
    }
    let dir = format!("{}/screenshots", config_dir());
    // PORT: the OS error's text is Rust's (Nim's OSError msg words it differently).
    if let Err(e) = std::fs::create_dir_all(&dir) {
        println!("Screenshot failed (mkdir): {}", e);
        return;
    }
    let rom = current_rom_path(app);
    let rom = match rom.rfind('/') {
        Some(i) => rom[i + 1..].to_string(),
        None => rom,
    };
    let base = if rom.len() > 0 { change_file_ext_none(&rom) } else { "screenshot".to_string() };
    let (yy, mo, dd, hh, mi, ss) = local_now_ymdhms();
    let path = format!("{}/{}-{:04}{:02}{:02}-{:02}{:02}{:02}.png", dir, base, yy, mo, dd, hh, mi, ss);
    if png::write_png(&path, w, h, 3, &rgb) {
        println!("Screenshot saved: {}", path);
    } else {
        println!("Screenshot failed: {}", path);
    }
}

// ──────────────────────────── Rendering ────────────────────────────

pub fn render_logo(app: &mut App) {
    let (mut w, mut h) = (0i32, 0i32);
    let _ = get_window_size(app.window.unwrap(), &mut w, &mut h);
    let window_aspect = w as f32 / h as f32;
    pr::draw_logo(window_aspect * app.canvas_aspect, 0.5f32);
}

/// Which core's framebuffer upload_frame reads.
// PORT: the Nim passes `ptr uint16` into the app's core; a slice of it
// cannot be held beside `app`, so upload_frame takes the core to read from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FrameSrc {
    fsGba,
    fsGb,
}
pub use FrameSrc::*;

/// Upload the frame through the LCD response model. The model advances once
/// per uploaded frame (emulated time), so settling is independent of the
/// display's refresh rate.
pub fn upload_frame(app: &mut App, fb: FrameSrc, w: isize, h: isize) {
    let gb = app.emu_kind == ekGB && gb_emu!(app).is_some();
    // The GBA color-correction shader linearizes with lcdGamma 4.0, so while it
    // is on, the AGB table must be built for that chain (see set_panel).
    let cgb = gb && gb_emu!(app).unwrap().cgb_enabled;
    let sgb = gb && gb::sgb_active(gb_emu!(app).unwrap());
    let panel = lcd_response::resolve(app.cfg.lcd_response, app.emu_kind == ekGBA, cgb, sgb);
    lcd_response::set_panel(&mut app.lcd_resp, panel,
                            if app.emu_kind == ekGBA && app.cfg.color_correction { 4.0 } else { 0.0 });
    let src: &[u16] = match fb {
        fsGba => &gba_emu!(app).unwrap().ppu.framebuffer,
        fsGb => &gb_emu!(app).unwrap().ppu.framebuffer,
    };
    let upload = lcd_response::apply(&mut app.lcd_resp, src, w * h);
    pr::game_upload(0, w, h, upload);
}

// PORT: dropped when defined(gputime) (an OpenGL timing probe).

/// After a GBA frame has run outside a present.
pub fn note_gba_frame(app: &mut App) {
    if !gba_emu!(app).unwrap().ppu.frame_static {
        app.gba_changed_unuploaded = true;
    }
}

pub fn render_game(app: &mut App) {
    if app.emu_kind != ekNone {
        // Pushed every present: Settings' Apply has no callback into this module.
        // filter_mode carries only the smoothing filters; grid and subpixel are
        // separate stages.
        let vf = app.cfg.video_filter;
        app.look.lcd_grid = vf == vfGrid;
        app.look.subpixel = vf == vfSubpixel;
        app.look.filter_mode = if vf == vfHq4x || vf == vfXbr { vf.ord() } else { 0 };
        app.look.dmg_remap = dmg_shades_on(app);
        for (i, &c) in DMG_SHADES.iter().enumerate() {
            app.look.dmg_pal[i * 3] = (c >> 16) as f32 / 255.0;
            app.look.dmg_pal[i * 3 + 1] = ((c >> 8) & 0xFF) as f32 / 255.0;
            app.look.dmg_pal[i * 3 + 2] = (c & 0xFF) as f32 / 255.0;
        }
    }
    let (mut vx, mut vy, mut vw, mut vh) = game_viewport(app);
    match app.emu_kind {
        ekGBA => {
            if gba_emu!(app).is_none() {
                return;
            }
            app.look.sgb_border = false;
            app.look.scan_height = GBA_H as f32;
            app.look.scan_width = GBA_W as f32;
            // The LCD model needs static frames too, or a settling cell freezes
            if app.cfg.lcd_response || app.gba_changed_unuploaded || !gba_emu!(app).unwrap().ppu.frame_static {
                upload_frame(app, fsGba, GBA_W, GBA_H);
                app.gba_changed_unuploaded = false;
            }
            pr::draw_game(vx, vy, vw, vh, &app.look);
        }
        ekGB => {
            if gb_emu!(app).is_none() {
                return;
            }
            let border = sgb_border_active(app);
            app.look.sgb_border = border;
            // The scanline pitch follows the OUTPUT (224 rows with a border), not the
            // Game Boy texture.
            app.look.scan_height = if border { gb::SGB_BORDER_H as f32 } else { GB_H as f32 };
            app.look.scan_width = if border { gb::SGB_BORDER_W as f32 } else { GB_W as f32 };
            if border {
                let bd = gb::sgb_backdrop(gb_emu!(app).unwrap());
                app.look.sgb_backdrop = [((bd & 0x1F) as f64 / 31.0) as f32,
                                         (((bd >> 5) & 0x1F) as f64 / 31.0) as f32,
                                         (((bd >> 10) & 0x1F) as f64 / 31.0) as f32];
                let r#gen = gb::sgb_border_gen(gb_emu!(app).unwrap());
                if r#gen != app.border_gen {
                    app.border_gen = r#gen;
                    pr::border_upload(gb::sgb_border_ptr(gb_emu!(app).unwrap()));
                }
            }
            // A border appearing or going changes the picture's size: resize once,
            // on the edge.
            if border != app.border_shown {
                app.border_shown = border;
                resize_to_output(app);
                (vx, vy, vw, vh) = game_viewport(app);
            }
            upload_frame(app, fsGb, GB_W, GB_H);
            if app.rumble_on {
                // ±1 window-unit viewport jitter (pixel density and UI scale applied),
                // alternating per present; ImGui renders unshaken.
                app.rumble_flip = !app.rumble_flip;
                let px = 1.0f32.max((get_window_pixel_density(app.window.unwrap()) * ui_scale()).round()) as isize;
                let off = if app.rumble_flip { px } else { -px };
                pr::draw_game(vx + off, vy - off, vw, vh, &app.look);
            } else {
                pr::draw_game(vx, vy, vw, vh, &app.look);
            }
        }
        ekNDS => {
            if app.nds.is_none() {
                return;
            }
            app.look.sgb_border = false;
            app.look.scan_height = NDS_H as f32;
            app.look.scan_width = NDS_W as f32;
            // HD 3D follows the setting live. The texture is 256k x 384k at scale k;
            // window, viewport and scan_* stay at 1x: HD only sharpens.
            set_hd(app.nds.as_mut().unwrap(), app.cfg.nds_hd);
            let (tw, th) = screen_size(app.nds.as_mut().unwrap());
            if hd_scale(app.nds.as_mut().unwrap()) != app.nds_tex_scale {
                app.nds_tex_scale = hd_scale(app.nds.as_mut().unwrap());
                pr::game_alloc(tw, th);
                app.look.tex_width = tw as f32;
                app.look.tex_height = th as f32;
            }
            // Top screen above bottom. No LCD response model: it models GB/GBA panels.
            pr::game_upload(0, tw, th / 2, top_screen(app.nds.as_ref().unwrap()));
            pr::game_upload(th / 2, tw, th / 2, bottom_screen(app.nds.as_ref().unwrap()));
            pr::draw_game(vx, vy, vw, vh, &app.look);
        }
        ekNone => {
            render_logo(app);
        }
    }
}
