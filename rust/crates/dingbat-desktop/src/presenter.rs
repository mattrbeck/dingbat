//! Draws the game picture and the UI into the window: Metal (presenter_metal.mm)
//! on macOS, OpenGL 3.3 core (presenter_gl.rs) on Windows and Linux, chosen
//! when building. One design for both: the same shader source
//! (present_shader.rs), the same calls in the same order each present:
//!
//!   begin -> game_upload* -> draw_game | draw_logo -> [read] ->
//!   imgui_new_frame ... imgui_render -> [read] -> present
//!
//! Rects are back-buffer pixels from the bottom left, as glViewport's.
// The Metal build is macOS without the `opengl` feature (which draws with GL
// on a Mac, to check presenter_gl).
#![forbid(unsafe_code)]

use std::cell::Cell;

use crate::sys::imgui::*;
#[cfg(all(target_os = "macos", not(feature = "opengl")))]
use crate::sys::imgui_sdl3::*;
use crate::sys::sdl::*;

pub use crate::present_shader::Look;
#[cfg(all(target_os = "macos", not(feature = "opengl")))]
use crate::present_shader::PRESENT_MSL;
#[cfg(all(target_os = "macos", not(feature = "opengl")))]
use crate::sys::metal::*;

#[cfg(any(not(target_os = "macos"), feature = "opengl"))]
use crate::presenter_gl::*;

/// An ImGui image's texture, freed when dropped; `id()` is its
/// ImTextureID (0 until ui_texture fills it).
#[cfg(all(target_os = "macos", not(feature = "opengl")))]
pub type UiTexture = MetalUiTexture;
#[cfg(any(not(target_os = "macos"), feature = "opengl"))]
pub type UiTexture = GlUiTexture;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backend {
    pbGL,
    pbMetal,
}
pub use Backend::*;

#[cfg(all(target_os = "macos", not(feature = "opengl")))]
pub const backend: Backend = pbMetal;
#[cfg(any(not(target_os = "macos"), feature = "opengl"))]
pub const backend: Backend = pbGL;

thread_local! {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    static metal_view: std::cell::RefCell<Option<MetalView>> = const { std::cell::RefCell::new(None) };
    // the present's back buffer, from begin
    static frame_pw: Cell<isize> = const { Cell::new(0) };
    static frame_ph: Cell<isize> = const { Cell::new(0) };
}

/// Before the window: false if this machine cannot draw (macOS: no Metal
/// device, which no Mac that runs macOS 11 lacks; a VM without a GPU might).
pub fn choose_backend() -> bool {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        dbmtl_available() != 0
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        true
    }
}

pub fn window_flags() -> SDL_WindowFlags {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        SDL_WINDOW_METAL
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        gl_window_flags()
    }
}

/// After the window exists. `readable`: read() will be used (captures, the
/// GUI driver), which a Metal layer must allow up front.
#[cfg_attr(any(not(target_os = "macos"), feature = "opengl"), allow(unused_variables))]
pub fn init(window: &Window, readable: bool) -> bool {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        let Some(v) = metal_create_view(window) else {
            println!("Failed to create a Metal view: {}", get_error());
            return false;
        };
        let vsync = std::env::var("DINGBAT_METAL_VSYNC").unwrap_or_default() != "0";
        let ok = dbmtl_init(&v, PRESENT_MSL, readable as i32, vsync as i32) != 0;
        metal_view.replace(Some(v));
        ok
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        gl_init(window)
    }
}

pub fn shutdown() {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        drop(metal_view.take());
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        gl_shutdown();
    }
}

pub fn logo_upload(px: &[u8], w: isize, h: isize) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_logo_upload(px, w as i32, h as i32);
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_logo_upload(px, w, h);
}

/// The game texture's size: on a core load, and when a DS's HD scale moves.
pub fn game_alloc(w: isize, h: isize) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_game_alloc(w as i32, h as i32);
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_game_alloc(w, h);
}

/// Rows y0 ..< y0+h of the game texture, BGR555 words. A present that
/// uploads replaces the whole picture before it draws.
pub fn game_upload(y0: isize, w: isize, h: isize, px: &[u16]) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_game_upload(y0 as i32, w as i32, h as i32, px);
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_game_upload(y0, w, h, px);
}

/// The SGB border layer: 256x224 BGR555 words, bit 15 opaque.
pub fn border_upload(px: &[u16]) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_border_upload(px);
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_border_upload(px);
}

/// Start a present: the whole back buffer cleared to (r, g, b).
pub fn begin(window: &Window, r: f32, g: f32, b: f32) {
    let (mut pw, mut ph) = (0i32, 0i32);
    let _ = get_window_size_in_pixels(window, &mut pw, &mut ph);
    frame_pw.set(pw as isize);
    frame_ph.set(ph as isize);
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_begin(pw, ph, r, g, b);
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_begin(frame_pw.get(), frame_ph.get(), r, g, b);
}

pub fn draw_game(x: isize, y: isize, w: isize, h: isize, look: &Look) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        let mut p = MetalParams {
            tex_width: look.tex_width,
            tex_height: look.tex_height,
            scan_width: look.scan_width,
            scan_height: look.scan_height,
            color_correct: look.color_correct as i32,
            panel_gbc: look.panel_gbc as i32,
            lcd_grid: look.lcd_grid as i32,
            subpixel: look.subpixel as i32,
            sgb_border: look.sgb_border as i32,
            filter_mode: look.filter_mode as i32,
            dmg_remap: look.dmg_remap as i32,
            ..Default::default()
        };
        for i in 0..=2 {
            p.sgb_backdrop[i] = look.sgb_backdrop[i];
        }
        for s in 0..=3 {
            for i in 0..=2 {
                p.dmg_pal[s * 4 + i] = look.dmg_pal[s * 3 + i];
            }
        }
        dbmtl_draw_game(x as i32, y as i32, w as i32, h as i32, &p);
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_draw_game(x, y, w, h, frame_pw.get(), frame_ph.get(), look);
}

/// The home screen's logo over the whole window, alpha-blended.
pub fn draw_logo(aspect: f32, scale: f32) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_draw_logo(aspect, scale);
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_draw_logo(aspect, scale);
}

/// What this present has drawn so far in (x, y, w, h): RGB, top row first.
/// Empty if it could not be read.
pub fn read(x: isize, y: isize, w: isize, h: isize) -> Vec<u8> {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        let mut result: Vec<u8> = Vec::new();
        if w <= 0 || h <= 0 {
            return result;
        }
        result = vec![0u8; (w * h * 3) as usize];
        if dbmtl_read(x as i32, y as i32, w as i32, h as i32, &mut result) == 0 {
            result.truncate(0);
        }
        result
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        gl_read(x, y, w, h)
    }
}

/// The present's number for shown_at (0: OpenGL, which cannot tell).
#[cfg_attr(all(target_os = "macos", not(feature = "opengl")), allow(unused_variables))]
pub fn present(window: &Window) -> u64 {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        dbmtl_present()
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        gl_present(window);
        0
    }
}

/// Presents not yet on the glass (0 on OpenGL, which cannot tell)
pub fn waiting() -> isize {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        dbmtl_waiting() as isize
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        0
    }
}

/// When present `seq` reached the glass, in performance-counter ticks of
/// `freq` per second (both count mach_absolute_time on macOS); 0 unknown.
#[cfg_attr(any(not(target_os = "macos"), feature = "opengl"), allow(unused_variables))]
pub fn shown_at(seq: u64, freq: u64) -> u64 {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        if seq != 0 {
            let t = dbmtl_shown_at(seq);
            if t > 0.0 {
                return (t * freq as f64) as u64;
            }
        }
    }
    0
}

pub fn imgui_init(window: &Window) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        let _ = ImGui_ImplSDL3_InitForMetal(window);
        dbmtl_imgui_init();
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        gl_imgui_init(window);
    }
}

pub fn imgui_new_frame() {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_imgui_new_frame();
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_imgui_new_frame();
}

pub fn imgui_render(dd: Option<CPtr<ImDrawData>>) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_imgui_render(dd);
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    gl_imgui_render(dd);
}

/// Create or refill an ImGui image: w x h BGR555 words or RGBA8. ImGui's
/// Metal backend always samples linearly: there a nearest image is drawn
/// between ui_nearest_begin/end.
pub fn ui_texture<P: PixelSlice + ?Sized>(tex: &mut UiTexture, px: &P, w: isize, h: isize, bgr555: bool, linear: bool) {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        let _ = linear;
        dbmtl_ui_texture(tex, px, w as i32, h as i32, bgr555 as i32);
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        gl_ui_texture(tex, px, w, h, bgr555, linear);
    }
}

/// ImGui images drawn from here to ui_nearest_end sample nearest, as their
/// `linear = false` textures do on OpenGL.
pub fn ui_nearest_begin() {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    dbmtl_add_ui_nearest(igGetWindowDrawList());
}

pub fn ui_nearest_end() {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        ImDrawList_AddResetRenderState(igGetWindowDrawList());
    }
}

/// The overlay's lines about what draws.
pub fn info() -> Vec<String> {
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    {
        vec!["Metal".to_string(), format!("  Device: {}", dbmtl_device_name())]
    }
    #[cfg(any(not(target_os = "macos"), feature = "opengl"))]
    {
        gl_info()
    }
}
