//! presenter.nim's `dbmtl_*` (presenter_metal.mm, compiled by build.rs);
//! SDL's Metal view calls are in sdl.rs. Owner: bucket D2.
//! Pixel arguments are slices whose length is checked against the size the
//! C side reads.

use std::ffi::{c_char, c_int, c_void};

use super::cimgui_types::{ImDrawCallback, ImDrawCmd, ImDrawData, ImDrawList};
use super::extra_d2::PixelSlice;
use super::{cstr, from_cstr, CPtr};

mod c {
    use super::*;
    unsafe extern "C" {
        pub fn dbmtl_available() -> c_int;
        pub fn dbmtl_init(layer: *mut c_void, msl: *const c_char, readable: c_int, vsync: c_int) -> c_int;
        pub fn dbmtl_device_name() -> *const c_char;
        pub fn dbmtl_logo_upload(px: *const c_void, w: c_int, h: c_int);
        pub fn dbmtl_game_alloc(w: c_int, h: c_int);
        pub fn dbmtl_game_upload(y0: c_int, w: c_int, h: c_int, px: *const c_void);
        pub fn dbmtl_border_upload(px: *const c_void);
        pub fn dbmtl_begin(pw: c_int, ph: c_int, r: f32, g: f32, b: f32);
        pub fn dbmtl_draw_game(x: c_int, y: c_int, w: c_int, h: c_int, params: *const c_void);
        pub fn dbmtl_draw_logo(aspect: f32, scale: f32);
        pub fn dbmtl_read(x: c_int, y: c_int, w: c_int, h: c_int, rgb: *mut u8) -> c_int;
        pub fn dbmtl_present() -> u64;
        pub fn dbmtl_shown_at(seq: u64) -> f64;
        pub fn dbmtl_waiting() -> c_int;
        pub fn dbmtl_imgui_init();
        pub fn dbmtl_imgui_new_frame();
        pub fn dbmtl_imgui_render(dd: *mut c_void);
        pub fn dbmtl_ui_texture(old: u64, px: *const c_void, w: c_int, h: c_int, bgr555: c_int) -> u64;
        pub fn dbmtl_ui_nearest(list: *const ImDrawList, cmd: *const ImDrawCmd);
    }
}

/// present_shader's MSL Params block, byte for byte (presenter.nim's
/// MetalParams).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MetalParams {
    pub sgb_backdrop: [f32; 4],
    pub dmg_pal: [f32; 16],
    pub tex_width: f32,
    pub tex_height: f32,
    pub scan_width: f32,
    pub scan_height: f32,
    pub color_correct: i32,
    pub panel_gbc: i32,
    pub lcd_grid: i32,
    pub subpixel: i32,
    pub sgb_border: i32,
    pub filter_mode: i32,
    pub dmg_remap: i32,
    pub pad0: i32,
}
const _: () = assert!(std::mem::size_of::<MetalParams>() == 128);

// PORT: sdl.rs's metal_create_view returns CPtr<c_void>, which is not Copy
// (CPtr derives Copy, so it needs T: Copy, and c_void is not): a view kept for
// metal_destroy_view could not also go to metal_get_layer. These take a
// Copy handle; presenter.rs imports them by name over sdl.rs's.

/// SDL_MetalView, non-NULL.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MetalView(std::ptr::NonNull<c_void>);

pub fn metal_create_view(window: CPtr<super::sdl::SDL_Window>) -> Option<MetalView> {
    // SAFETY: a live window; the view is SDL's until metal_destroy_view.
    std::ptr::NonNull::new(unsafe { sdl3_sys::everything::SDL_Metal_CreateView(window.as_ptr()) }).map(MetalView)
}

/// The view's CAMetalLayer (NULL possible), for dbmtl_init.
pub fn metal_get_layer(view: MetalView) -> *mut c_void {
    // SAFETY: a view metal_create_view returned.
    unsafe { sdl3_sys::everything::SDL_Metal_GetLayer(view.0.as_ptr()) }
}

pub fn metal_destroy_view(view: MetalView) {
    // SAFETY: a view metal_create_view returned, destroyed once.
    unsafe { sdl3_sys::everything::SDL_Metal_DestroyView(view.0.as_ptr()) }
}

pub fn dbmtl_available() -> i32 {
    // SAFETY: plain call; asks Metal for the default device and lets it go.
    unsafe { c::dbmtl_available() }
}

/// `layer`: what sdl's metal_get_layer returned.
pub fn dbmtl_init(layer: *mut c_void, msl: &str, readable: i32, vsync: i32) -> i32 {
    let m = cstr(msl);
    // SAFETY: SDL's layer (or NULL, which ObjC messages as nil) and a
    // NUL-terminated shader source Metal copies.
    unsafe { c::dbmtl_init(layer, m.as_ptr(), readable, vsync) }
}

/// Nim `$dbmtl_device_name()`.
pub fn dbmtl_device_name() -> String {
    // SAFETY: plain call after dbmtl_init; the string is copied at once.
    from_cstr(unsafe { c::dbmtl_device_name() })
}

pub fn dbmtl_logo_upload<P: PixelSlice + ?Sized>(px: &P, w: i32, h: i32) {
    assert!(w >= 0 && h >= 0 && px.byte_len() >= w as usize * h as usize * 4);
    // SAFETY: w*h RGBA8 pixels, checked above; copied by Metal.
    unsafe { c::dbmtl_logo_upload(px.ptr(), w, h) }
}

pub fn dbmtl_game_alloc(w: i32, h: i32) {
    // SAFETY: plain call after dbmtl_init.
    unsafe { c::dbmtl_game_alloc(w, h) }
}

pub fn dbmtl_game_upload<P: PixelSlice + ?Sized>(y0: i32, w: i32, h: i32, px: &P) {
    assert!(w >= 0 && h >= 0 && px.byte_len() >= w as usize * h as usize * 2);
    // SAFETY: w*h BGR555 words, checked above; copied by Metal.
    unsafe { c::dbmtl_game_upload(y0, w, h, px.ptr()) }
}

pub fn dbmtl_border_upload<P: PixelSlice + ?Sized>(px: &P) {
    assert!(px.byte_len() >= 256 * 224 * 2);
    // SAFETY: 256x224 BGR555 words, checked above; copied by Metal.
    unsafe { c::dbmtl_border_upload(px.ptr()) }
}

pub fn dbmtl_begin(pw: i32, ph: i32, r: f32, g: f32, b: f32) {
    // SAFETY: plain call after dbmtl_init.
    unsafe { c::dbmtl_begin(pw, ph, r, g, b) }
}

pub fn dbmtl_draw_game(x: i32, y: i32, w: i32, h: i32, params: &MetalParams) {
    // SAFETY: a 128-byte Params block the call copies.
    unsafe { c::dbmtl_draw_game(x, y, w, h, params as *const MetalParams as *const c_void) }
}

pub fn dbmtl_draw_logo(aspect: f32, scale: f32) {
    // SAFETY: plain call after dbmtl_init.
    unsafe { c::dbmtl_draw_logo(aspect, scale) }
}

pub fn dbmtl_read(x: i32, y: i32, w: i32, h: i32, rgb: &mut [u8]) -> i32 {
    if w <= 0 || h <= 0 || rgb.len() < w as usize * h as usize * 3 {
        return 0;
    }
    // SAFETY: room for w*h RGB pixels, checked above.
    unsafe { c::dbmtl_read(x, y, w, h, rgb.as_mut_ptr()) }
}

pub fn dbmtl_present() -> u64 {
    // SAFETY: plain call.
    unsafe { c::dbmtl_present() }
}

pub fn dbmtl_shown_at(seq: u64) -> f64 {
    // SAFETY: plain call.
    unsafe { c::dbmtl_shown_at(seq) }
}

pub fn dbmtl_waiting() -> i32 {
    // SAFETY: plain call.
    unsafe { c::dbmtl_waiting() }
}

pub fn dbmtl_imgui_init() {
    // SAFETY: plain call after dbmtl_init, with an ImGui context current.
    unsafe { c::dbmtl_imgui_init() }
}

pub fn dbmtl_imgui_new_frame() {
    // SAFETY: plain call.
    unsafe { c::dbmtl_imgui_new_frame() }
}

pub fn dbmtl_imgui_render(dd: Option<CPtr<ImDrawData>>) {
    // SAFETY: igGetDrawData's result after igRender (or NULL).
    unsafe { c::dbmtl_imgui_render(dd.map_or(std::ptr::null_mut(), |d| d.as_ptr() as *mut c_void)) }
}

pub fn dbmtl_ui_texture<P: PixelSlice + ?Sized>(old: u64, px: &P, w: i32, h: i32, bgr555: i32) -> u64 {
    let bpp = if bgr555 != 0 { 2 } else { 4 };
    assert!(w >= 0 && h >= 0 && px.byte_len() >= w as usize * h as usize * bpp);
    // SAFETY: w*h pixels of the format named, checked above; `old` is 0 or
    // a texture this function returned.
    unsafe { c::dbmtl_ui_texture(old, px.ptr(), w, h, bgr555) }
}

/// `dbmtl_ui_nearest` as an ImDrawList callback (ImGui calls it).
pub fn dbmtl_ui_nearest_callback() -> ImDrawCallback {
    Some(c::dbmtl_ui_nearest)
}
