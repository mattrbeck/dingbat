//! Port of `src/dingbat_wasm.nim`: the web app's GB/GBC/GBA core, the
//! logic behind every export. Safe Rust only; `lib.rs` is the C boundary
//! (raw pointers in, slices here).
//!
//! PORT: the Nim module's `var`s are the fields of `Em` (one thread-local,
//! `with_em`). Two exceptions: `frameCount` is an exported C symbol
//! (`lib.rs`), and `cameraFrame` is its own thread-local because the camera
//! cart reads it from inside a frame, while `Em` is borrowed.
//!
//! PORT: ownership. The Nim aliases `stateGba` with `stateNet.gba` and holds
//! the printer by a ref the GB core's driver also holds. Here `state_gba` is
//! always the machine; a NetCore keeps a stand-in in `nc.gba` and gets the
//! machine only for the length of each call into it (`net_call`). The
//! printer lives in the solo GB core's driver (`PrinterSlot::InCore`) and is
//! moved out (`Detached`) when that core is dropped while the Nim still
//! holds it.
//!
//! PORT: an exception the Nim leaves uncaught in an export (a failed file
//! read, a corrupt rewind delta, a rollback checkpoint that will not load) is
//! an `Err` here; the export then returns its failure value.
#![forbid(unsafe_code)]
#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]

use std::cell::RefCell;
use std::ffi::c_void;

use dingbat_core::common::cheats::{self, CheatEngine};
use dingbat_core::common::input::Input;
use dingbat_core::common::lcd_response::{self, LcdResponse};
use dingbat_core::common::linkproto::{LINK_BYE_SHUTDOWN, crc32};
use dingbat_core::common::linksync::{BiosIdentity, CORE_ID, bios_identity};
use dingbat_core::common::rewind::{
    REWIND_CAP_BYTES, REWIND_INTERVAL, REWIND_KEY_EVERY, Rewind, RewindThumb, new_rewind,
};
use dingbat_core::common::rom_exts::GB_ROM_EXTS;
use dingbat_core::common::serialize::{
    bgr555_bytes, last_state_error, last_state_reject_kind, pack_state, set_last_state_error,
};
use dingbat_core::common::web_audio::{audioBuffer, audioSuppressed, slowmoStretch};
use dingbat_core::gb::{self, Gb, GbLink, GbPrinter, GbRollbackSession};
use dingbat_core::gba::{self, Gba, Link, NetCore, RollbackSession};

pub const GBA_W: isize = 240;
pub const GBA_H: isize = 160;
pub const GB_W: isize = 160;
pub const GB_H: isize = 144;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EmuKind {
    #[default]
    ekNone,
    ekGBA,
    ekGB,
}
pub use EmuKind::*;

/// PORT: where Nim's `statePrinter` ref points (see the top).
#[derive(Default)]
pub enum PrinterSlot {
    #[default]
    None,
    /// The solo GB core's serial driver holds it.
    InCore,
    /// Its core is gone; the Nim's ref still holds it.
    Detached(GbPrinter),
}

#[derive(Clone, Default)]
pub struct ClipAnchor {
    pub frame: isize,    // canonical frame index this state is the start of
    pub packed: Vec<u8>, // zlib'd state payload
    pub thumb: Vec<u8>,  // zlib'd BGR555 thumbnail (may be empty)
    pub tw: isize,
    pub th: isize,
}

const CLIP_SNAP_INTERVAL: isize = 60; // anchor + thumbnail cadence (frames)
const CLIP_MAX_FRAMES: isize = 60 * 60; // rolling history window (~60 s)
const CLIP_CAP_BYTES: isize = 12 * 1024 * 1024;
// PORT: zippy's BestSpeed; miniz_oxide level 1.
const CLIP_DEFLATE_LEVEL: u8 = 1;

const CAM_SRC_W: isize = 128;
const CAM_SRC_H: isize = 120;

pub struct Em {
    pub state_kind: EmuKind,
    pub state_gba: Option<Box<Gba>>,
    pub state_gb: Option<Box<Gb>>,
    pub state_net: Option<NetCore>,
    pub state_rollback: Option<RollbackSession>,
    pub state_gb_rollback: Option<GbRollbackSession>,
    pub state_link: Option<Link>,
    pub state_gb_link: Option<GbLink>,
    pub rb_local: isize,
    pub state_printer: PrinterSlot,
    pub rewind_history: Option<Rewind>,
    pub spec_enabled: bool,
    pub net_out: Vec<u8>,
    pub net_error_msg: String,
    pub cur_rom_path: String,
    pub cur_rom_crc: u32,
    pub cur_rom_crc_valid: bool,
    pub color_lut_gba: Vec<u32>,
    pub color_lut_gbc: Vec<u32>,
    pub rgba_buffer: Vec<u32>,
    pub color_correct: bool,
    pub sgb_requested: bool,
    pub sgb_border_wanted: bool,
    pub opt_gba_bios_mode: i32,
    pub opt_gba_run_bios: bool,
    pub opt_mp2k_hle: bool,
    pub opt_fifo_interp: bool,
    pub rb_bios_hle: bool,
    pub lcd_on: bool,
    pub lcd_resp: LcdResponse,
    pub game_ptr: *const u16,
    pub glow_buffer: Vec<u32>,
    pub clip_replaying: bool,
    pub clip_held_turbo: bool,
    pub clip_held_slowmo: bool,
    pub state_image: Vec<u8>,
    pub opt_silent: bool,
    pub chan_mutes: i32,
    pub clip_cap_bytes: isize,
    pub clip_anchors: Vec<ClipAnchor>,
    pub clip_anchor_bytes: isize,
    pub clip_inputs: Vec<u16>,
    pub clip_inputs_start: isize,
    pub clip_frame_index: isize,
    pub clip_cur_buttons: u16,
    pub clip_live_stash: Vec<u8>,
    pub clip_cursor: isize,
    pub clip_end: isize,
    pub clip_strip_thumbs: Vec<u8>,
    pub clip_strip_ago: Vec<isize>,
    pub clip_strip_w: isize,
    pub clip_strip_h: isize,
    pub printer_take_buf: Vec<u8>,
    pub printer_log_buf: Vec<u16>,
    pub rewind_cap_bytes: isize,
    pub rewind_enabled: bool,
    pub runahead_frame: Vec<u16>,
    pub scrub_thumbs: Vec<u8>,
    pub scrub_ids: Vec<isize>,
    pub scrub_thumb_w: isize,
    pub scrub_thumb_h: isize,
    pub link_rgba: [Vec<u32>; 2],
    pub link_shade_on: [bool; 2],
    pub link_shades: [[u32; 4]; 2],
    pub rb_epoch: i64,
    pub rb_dump_image: Vec<u8>,
    // PORT: the C strings handed to JS, NUL-terminated (Nim strings are).
    pub cheat_err_buf: Vec<u8>,
    pub net_debug_str: Vec<u8>,
    pub state_error_c: Vec<u8>,
    pub net_error_c: Vec<u8>,
}

impl Em {
    pub fn new() -> Em {
        Em {
            state_kind: ekNone,
            state_gba: None,
            state_gb: None,
            state_net: None,
            state_rollback: None,
            state_gb_rollback: None,
            state_link: None,
            state_gb_link: None,
            rb_local: 0,
            state_printer: PrinterSlot::None,
            rewind_history: None,
            spec_enabled: false,
            net_out: Vec::new(),
            net_error_msg: String::new(),
            cur_rom_path: String::new(),
            cur_rom_crc: 0,
            cur_rom_crc_valid: false,
            color_lut_gba: vec![0u32; 0x8000],
            color_lut_gbc: vec![0u32; 0x8000],
            rgba_buffer: Vec::new(),
            color_correct: true,
            sgb_requested: false,
            sgb_border_wanted: true,
            opt_gba_bios_mode: 0,
            opt_gba_run_bios: true,
            opt_mp2k_hle: false,
            opt_fifo_interp: true,
            rb_bios_hle: false,
            lcd_on: false,
            lcd_resp: LcdResponse::default(),
            game_ptr: core::ptr::null(),
            glow_buffer: Vec::new(),
            clip_replaying: false,
            clip_held_turbo: false,
            clip_held_slowmo: false,
            state_image: Vec::new(),
            opt_silent: false,
            chan_mutes: 0,
            clip_cap_bytes: CLIP_CAP_BYTES,
            clip_anchors: Vec::new(),
            clip_anchor_bytes: 0,
            clip_inputs: Vec::new(),
            clip_inputs_start: 0,
            clip_frame_index: 0,
            clip_cur_buttons: 0,
            clip_live_stash: Vec::new(),
            clip_cursor: 0,
            clip_end: 0,
            clip_strip_thumbs: Vec::new(),
            clip_strip_ago: Vec::new(),
            clip_strip_w: 0,
            clip_strip_h: 0,
            printer_take_buf: Vec::new(),
            printer_log_buf: Vec::new(),
            rewind_cap_bytes: REWIND_CAP_BYTES,
            rewind_enabled: true,
            runahead_frame: Vec::new(),
            scrub_thumbs: Vec::new(),
            scrub_ids: Vec::new(),
            scrub_thumb_w: 0,
            scrub_thumb_h: 0,
            link_rgba: [Vec::new(), Vec::new()],
            link_shade_on: [false, false],
            link_shades: [[0u32; 4]; 2],
            rb_epoch: 0,
            rb_dump_image: Vec::new(),
            cheat_err_buf: vec![0u8],
            net_debug_str: vec![0u8],
            state_error_c: vec![0u8],
            net_error_c: vec![0u8],
        }
    }
}

thread_local! {
    static EM: RefCell<Em> = RefCell::new(Em::new());
    // PORT: Nim's `cameraFrame`, apart from `Em` (see the top).
    static CAMERA_FRAME: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

pub fn with_em<R>(f: impl FnOnce(&mut Em) -> R) -> R {
    EM.with_borrow_mut(f)
}

/// `inc frameCount` (the exported C int lives in lib.rs).
#[inline]
fn inc_frame_count() {
    crate::frameCount.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}

/// `frameCount = 0`.
#[inline]
fn reset_frame_count() {
    crate::frameCount.store(0, core::sync::atomic::Ordering::Relaxed);
}

/// A NUL-terminated copy of `s` for JS (Nim's `cstring(s)`).
fn c_string(buf: &mut Vec<u8>, s: &str) -> *const c_void {
    buf.clear();
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
    buf.as_ptr() as *const c_void
}

/// os.splitFile(path).ext.toLowerAscii(): the dot kept, a leading dot part of
/// the name.
fn split_file_ext_lower(path: &str) -> String {
    let file = match path.rfind('/') {
        Some(k) => &path[k + 1..],
        None => path,
    };
    let fb = file.as_bytes();
    let mut i = fb.len();
    while i > 0 {
        i -= 1;
        if fb[i] == b'.' {
            if i > 0 && fb[..i].iter().any(|&c| c != b'.') {
                return file[i..].to_ascii_lowercase();
            }
            break;
        }
    }
    String::new()
}

fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

/// PORT: the machine travels into the NetCore for the call (see the top).
fn net_call<R>(em: &mut Em, f: impl FnOnce(&mut NetCore) -> R) -> R {
    let nc = em.state_net.as_mut().expect("stateNet is nil");
    let g = em.state_gba.as_mut().expect("stateGba is nil under a NetCore");
    core::mem::swap(&mut nc.gba, g);
    let r = f(nc);
    core::mem::swap(&mut nc.gba, g);
    r
}

/// Nim `stateGb = nil`, keeping a printer the Nim still holds (see the top).
fn drop_state_gb(em: &mut Em) {
    if let Some(mut g) = em.state_gb.take() {
        if let PrinterSlot::InCore = em.state_printer {
            let p =
                core::mem::take(&mut g.serial.driver.as_mut().expect("serial driver is nil").printer_driver().printer);
            em.state_printer = PrinterSlot::Detached(p);
        }
    }
}

/// Nim's `statePrinter` (nil -> None).
fn state_printer(em: &mut Em) -> Option<&mut GbPrinter> {
    match &mut em.state_printer {
        PrinterSlot::None => None,
        PrinterSlot::Detached(p) => Some(p),
        PrinterSlot::InCore => {
            let g = em.state_gb.as_mut().expect("stateGb is nil");
            Some(&mut g.serial.driver.as_mut().expect("serial driver is nil").printer_driver().printer)
        }
    }
}

// LCD color correction as BGR555 -> RGBA8888 tables, one per panel:
//  - GBA: the desktop game shader's model (linearize with gamma 4.0, mix
//    channels, re-gamma with 2.2).
//  - GB/GBC: Pokefan531's "GBC-Color" model (libretro): gamma 2.2, luminance
//    0.94, channel-mix matrix, re-gamma.

/// Nim's `min`/`max` on floats (`if a <= b: a else: b`).
#[inline]
fn fmin(a: f64, b: f64) -> f64 {
    if a <= b { a } else { b }
}
#[inline]
fn fmax(a: f64, b: f64) -> f64 {
    if b <= a { a } else { b }
}

pub fn build_color_luts(em: &mut Em, correct: bool) {
    for i in 0..0x8000usize {
        let r5 = (i & 0x1F) as f64 / 31.0;
        let g5 = ((i >> 5) & 0x1F) as f64 / 31.0;
        let b5 = ((i >> 10) & 0x1F) as f64 / 31.0;
        let mut gba = [0u32; 3];
        let mut gbc = [0u32; 3];
        if correct {
            {
                // GBA (AGB panel)
                let r = r5.powf(4.0);
                let g = g5.powf(4.0);
                let b = b5.powf(4.0);
                let mixed = [
                    (0.0 * b + 50.0 * g + 240.0 * r) / 255.0,
                    (30.0 * b + 230.0 * g + 10.0 * r) / 255.0,
                    (220.0 * b + 10.0 * g + 50.0 * r) / 255.0,
                ];
                for c in 0..=2 {
                    gba[c] = fmin(255.0, (mixed[c].powf(1.0 / 2.2) * 255.0).round()) as u32;
                }
            }
            {
                // GB/GBC (CGB panel)
                const lum: f64 = 0.94;
                let r = r5.powf(2.2) * lum;
                let g = g5.powf(2.2) * lum;
                let b = b5.powf(2.2) * lum;
                let mixed = [
                    0.82 * r + 0.240 * g - 0.060 * b,
                    0.125 * r + 0.665 * g + 0.210 * b,
                    0.195 * r + 0.075 * g + 0.730 * b,
                ];
                for c in 0..=2 {
                    gbc[c] = fmin(255.0, (fmax(0.0, fmin(1.0, mixed[c])).powf(1.0 / 2.2) * 255.0).round()) as u32;
                }
            }
        } else {
            for (dst, v) in [(0usize, r5), (1, g5), (2, b5)] {
                gba[dst] = (v * 255.0).round() as u32;
                gbc[dst] = gba[dst];
            }
        }
        em.color_lut_gba[i] = 0xFF000000u32 | (gba[2] << 16) | (gba[1] << 8) | gba[0];
        em.color_lut_gbc[i] = 0xFF000000u32 | (gbc[2] << 16) | (gbc[1] << 8) | gbc[0];
    }
}

pub fn wasm_color_lut_ptr(em: &mut Em) -> *const c_void {
    match em.state_kind {
        ekGBA => em.color_lut_gba.as_ptr() as *const c_void,
        ekGB => em.color_lut_gbc.as_ptr() as *const c_void,
        ekNone => core::ptr::null(),
    }
}

pub fn wasm_set_color_correction(em: &mut Em, on: i32) {
    em.color_correct = on != 0;
    let c = em.color_correct;
    build_color_luts(em, c);
    sync_lcd_panel(em);
}

// --- Core-construction settings: take effect at the next ROM load / reset.

pub fn wasm_set_gba_bios_mode(em: &mut Em, mode: i32) {
    em.opt_gba_bios_mode = mode.clamp(0, 2);
}

pub fn wasm_set_gba_run_bios(em: &mut Em, on: i32) {
    em.opt_gba_run_bios = on != 0;
}

/// Nim default: `force_hle = false`.
fn make_gba(em: &mut Em, rom_path: &str, force_hle: bool) -> std::io::Result<Box<Gba>> {
    let have_bios = file_exists("bios.bin") && !force_hle;
    let bios = if have_bios { "bios.bin" } else { "" };
    let mode = if have_bios { em.opt_gba_bios_mode } else { 0 };
    let mut result = gba::new_gba(bios, rom_path, have_bios && em.opt_gba_run_bios, mode == 0, mode == 2)?;
    result.mp2k_hle = em.opt_mp2k_hle;
    gba::set_fifo_interp(&mut result, em.opt_fifo_interp);
    Ok(result)
}

// LCD response (common/lcd_response.nim): a per-pixel model of how the panel
// settles. Presentation-only, safe to change mid-frame.

pub fn sync_lcd_panel(em: &mut Em) {
    let gb = em.state_kind == ekGB && em.state_gb.is_some();
    let cgb = gb && em.state_gb.as_ref().unwrap().cgb_enabled;
    let sgb = gb && gb::sgb_active(em.state_gb.as_mut().unwrap());
    let panel = lcd_response::resolve(em.lcd_on, em.state_kind == ekGBA, cgb, sgb);
    let display_gamma = if em.state_kind == ekGBA && em.color_correct { 4.0 } else { 0.0 };
    lcd_response::set_panel(&mut em.lcd_resp, panel, display_gamma);
}

pub fn wasm_set_lcd_response(em: &mut Em, on: i32) {
    em.lcd_on = on != 0;
    sync_lcd_panel(em);
    lcd_response::reset(&mut em.lcd_resp); // drop stale cell state
}

pub fn wasm_set_mp2k_hle(em: &mut Em, on: i32) {
    em.opt_mp2k_hle = on != 0;
    if em.state_kind == ekGBA && em.state_gba.is_some() {
        em.state_gba.as_mut().unwrap().mp2k_hle = em.opt_mp2k_hle;
    }
}

pub fn wasm_set_fifo_interp(em: &mut Em, on: i32) {
    em.opt_fifo_interp = on != 0;
    if em.state_kind == ekGBA && em.state_gba.is_some() {
        gba::set_fifo_interp(em.state_gba.as_mut().unwrap(), em.opt_fifo_interp);
    }
}

pub fn wasm_mp2k_available(em: &mut Em) -> i32 {
    if em.state_kind == ekGBA
        && em.state_gba.is_some()
        && em.state_gba.as_ref().unwrap().mp2k.is_some()
        && em.state_gba.as_ref().unwrap().mp2k.as_ref().unwrap().engaged
    {
        1
    } else {
        0
    }
}

pub fn wasm_hle_audio_active(em: &mut Em) -> i32 {
    if em.state_kind != ekGBA || em.state_gba.is_none() || !em.state_gba.as_ref().unwrap().mp2k_hle {
        return 0;
    }
    let g = em.state_gba.as_mut().unwrap();
    if g.mp2k.is_some() && g.mp2k.as_ref().unwrap().engaged && gba::mixer_live(g) {
        return 1;
    }
    if g.gs_bon.is_some() && g.gs_bon.as_ref().unwrap().engaged {
        return 1;
    }
    0
}

// --- WebGL2 present path ---

/// PORT: Nim's `fb: ptr UncheckedArray[uint16]` names one of these.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FbSrc {
    GbaFb,
    GbFb,
    Runahead,
}

fn prepare_game_frame(em: &mut Em, src: FbSrc, pixels: isize) {
    if em.lcd_on {
        sync_lcd_panel(em);
    }
    let fb: &[u16] = match src {
        FbSrc::GbaFb => &em.state_gba.as_ref().unwrap().ppu.framebuffer,
        FbSrc::GbFb => &em.state_gb.as_ref().unwrap().ppu.framebuffer,
        FbSrc::Runahead => &em.runahead_frame,
    };
    em.game_ptr = lcd_response::apply(&mut em.lcd_resp, fb, pixels).as_ptr();
}

pub fn wasm_game_fb_ptr(em: &mut Em) -> *const c_void {
    em.game_ptr as *const c_void
}

pub fn wasm_native_fb_ptr(em: &mut Em) -> *const c_void {
    match em.state_kind {
        ekGBA => match &em.state_gba {
            Some(g) => g.ppu.framebuffer.as_ptr() as *const c_void,
            None => core::ptr::null(),
        },
        ekGB => match &em.state_gb {
            Some(g) => g.ppu.framebuffer.as_ptr() as *const c_void,
            None => core::ptr::null(),
        },
        ekNone => core::ptr::null(),
    }
}

// --- Super Game Boy ---

pub fn wasm_sgb_enable(em: &mut Em, on: i32) {
    em.sgb_requested = on != 0;
}

pub fn wasm_sgb_active(em: &mut Em) -> i32 {
    if em.state_kind == ekGB && em.state_gb.is_some() && gb::sgb_active(em.state_gb.as_mut().unwrap()) { 1 } else { 0 }
}

pub fn wasm_sgb_border(em: &mut Em) -> i32 {
    if em.state_kind == ekGB
        && em.state_gb.is_some()
        && em.sgb_border_wanted
        && gb::sgb_has_border(em.state_gb.as_mut().unwrap())
    {
        1
    } else {
        0
    }
}

pub fn wasm_sgb_border_show(em: &mut Em, on: i32) {
    em.sgb_border_wanted = on != 0;
}

pub fn wasm_sgb_border_ptr(em: &mut Em) -> *const c_void {
    if em.state_kind == ekGB && em.state_gb.is_some() && gb::sgb_active(em.state_gb.as_mut().unwrap()) {
        gb::sgb_border_ptr(em.state_gb.as_mut().unwrap()).as_ptr() as *const c_void
    } else {
        core::ptr::null()
    }
}

pub fn wasm_sgb_border_gen(em: &mut Em) -> i32 {
    if em.state_kind == ekGB && em.state_gb.is_some() && gb::sgb_active(em.state_gb.as_mut().unwrap()) {
        gb::sgb_border_gen(em.state_gb.as_mut().unwrap()) as i32
    } else {
        0
    }
}

pub fn wasm_sgb_backdrop(em: &mut Em) -> i32 {
    if em.state_kind == ekGB && em.state_gb.is_some() && gb::sgb_active(em.state_gb.as_mut().unwrap()) {
        gb::sgb_backdrop(em.state_gb.as_mut().unwrap()) as i32
    } else {
        0
    }
}

pub fn wasm_out_w(em: &mut Em) -> i32 {
    if wasm_sgb_border(em) != 0 {
        gb::SGB_BORDER_W as i32
    } else if em.state_kind == ekGB {
        GB_W as i32
    } else if em.state_kind == ekGBA {
        GBA_W as i32
    } else {
        0
    }
}

pub fn wasm_out_h(em: &mut Em) -> i32 {
    if wasm_sgb_border(em) != 0 {
        gb::SGB_BORDER_H as i32
    } else if em.state_kind == ekGB {
        GB_H as i32
    } else if em.state_kind == ekGBA {
        GBA_H as i32
    } else {
        0
    }
}

pub fn wasm_panel_gbc(em: &mut Em) -> i32 {
    if em.state_kind == ekGB { 1 } else { 0 }
}

// --- Ambient-glow sampler ---

/// Straight 5->8 bit: border art and the backdrop are SNES output and the
/// shader does not correct them either.
#[inline(always)]
fn unpack(v: u16) -> u32 {
    let r = (v & 0x1F) as u32;
    let g = ((v >> 5) & 0x1F) as u32;
    let b = ((v >> 10) & 0x1F) as u32;
    0xFF000000u32 | ((b * 255 / 31) << 16) | ((g * 255 / 31) << 8) | (r * 255 / 31)
}

pub fn wasm_glow_sample(
    em: &mut Em,
    gw: i32,
    gh: i32,
    remap: i32,
    p0: u32,
    p1: u32,
    p2: u32,
    p3: u32,
) -> *const c_void {
    if gw <= 0 || gh <= 0 {
        return core::ptr::null();
    }
    let has_fb = match em.state_kind {
        ekGBA => em.state_gba.is_some(),
        ekGB => em.state_gb.is_some(),
        ekNone => false,
    };
    if !has_fb {
        return core::ptr::null();
    }
    let game_w = if em.state_kind == ekGB { GB_W } else { GBA_W };
    let game_h = if em.state_kind == ekGB { GB_H } else { GBA_H };

    let border = wasm_sgb_border(em) != 0;
    let out_w = if border { gb::SGB_BORDER_W } else { game_w };
    let out_h = if border { gb::SGB_BORDER_H } else { game_h };
    let off_x = if border { (gb::SGB_BORDER_W - GB_W) / 2 } else { 0 };
    let off_y = if border { (gb::SGB_BORDER_H - GB_H) / 2 } else { 0 };
    let backdrop = if border { gb::sgb_backdrop(em.state_gb.as_mut().unwrap()) } else { 0u16 };
    let (gw, gh) = (gw as isize, gh as isize);

    if em.glow_buffer.len() as isize != gw * gh {
        em.glow_buffer.resize((gw * gh) as usize, 0);
    }
    let is_gb = em.state_kind == ekGB;
    let fb: &[u16] = if is_gb {
        &em.state_gb.as_ref().unwrap().ppu.framebuffer
    } else {
        &em.state_gba.as_ref().unwrap().ppu.framebuffer
    };
    let lut: &[u32] = if is_gb { &em.color_lut_gbc } else { &em.color_lut_gba };
    let bp: &[u16] = if border { &em.state_gb.as_ref().unwrap().sgb.as_ref().unwrap().border } else { &[] };
    for y in 0..gh {
        let oy = ((2 * y + 1) * out_h) / (2 * gh);
        for x in 0..gw {
            let ox = ((2 * x + 1) * out_w) / (2 * gw);
            let px: u32;
            if border && (bp[(oy * gb::SGB_BORDER_W + ox) as usize] & 0x8000u16) != 0 {
                px = unpack(bp[(oy * gb::SGB_BORDER_W + ox) as usize] & 0x7FFFu16);
            } else {
                let gx = ox - off_x;
                let gy = oy - off_y;
                if gx >= 0 && gx < game_w && gy >= 0 && gy < game_h {
                    let raw = fb[(gy * game_w + gx) as usize] & 0x7FFFu16;
                    // A chosen shade palette is already display space, so it
                    // bypasses the panel model here as in the shader.
                    let shade = if remap != 0 { gb::dmg_shade(raw) } else { -1 };
                    px = match shade {
                        0 => p0,
                        1 => p1,
                        2 => p2,
                        3 => p3,
                        _ => lut[raw as usize],
                    };
                } else {
                    px = unpack(backdrop);
                }
            }
            em.glow_buffer[(y * gw + x) as usize] = px;
        }
    }
    em.glow_buffer.as_ptr() as *const c_void
}

pub fn wasm_fb_ptr(em: &mut Em) -> *const c_void {
    let has_fb = match em.state_kind {
        ekGBA => em.state_gba.is_some(),
        ekGB => em.state_gb.is_some(),
        ekNone => false,
    };
    if !has_fb {
        return core::ptr::null();
    }
    let pixels = if em.state_kind == ekGB { GB_W * GB_H } else { GBA_W * GBA_H };
    if em.rgba_buffer.len() as isize != pixels {
        em.rgba_buffer.resize(pixels as usize, 0);
    }
    let is_gb = em.state_kind == ekGB;
    let fb: &[u16] = if is_gb {
        &em.state_gb.as_ref().unwrap().ppu.framebuffer
    } else {
        &em.state_gba.as_ref().unwrap().ppu.framebuffer
    };
    let lut: &[u32] = if is_gb { &em.color_lut_gbc } else { &em.color_lut_gba };
    for i in 0..pixels as usize {
        em.rgba_buffer[i] = lut[(fb[i] & 0x7FFF) as usize];
    }
    em.rgba_buffer.as_ptr() as *const c_void
}

pub fn get_audio_buffer_ptr() -> *const c_void {
    audioBuffer.with_borrow(|b| if b.len() > 0 { b.as_ptr() as *const c_void } else { core::ptr::null() })
}

pub fn get_audio_buffer_len() -> i32 {
    audioBuffer.with_borrow(|b| b.len() as i32)
}

pub fn clear_audio_buffer() {
    audioBuffer.with_borrow_mut(|b| b.truncate(0));
}

// --- Save states ---
// These exports run from JS event handlers, which the browser never
// interleaves with the RAF callback, so they always run at a frame boundary.

pub fn wasm_state_size(em: &mut Em) -> i32 {
    match em.state_kind {
        ekGBA => em.state_image = pack_state(&gba::state_bytes(em.state_gba.as_mut().unwrap(), false)),
        ekGB => em.state_image = pack_state(&gb::state_bytes(em.state_gb.as_mut().unwrap(), false)),
        ekNone => em.state_image = Vec::new(),
    }
    em.state_image.len() as i32
}

pub fn wasm_state_plain_size(em: &mut Em) -> i32 {
    match em.state_kind {
        ekGBA => em.state_image = gba::state_bytes(em.state_gba.as_mut().unwrap(), false),
        ekGB => em.state_image = gb::state_bytes(em.state_gb.as_mut().unwrap(), false),
        ekNone => em.state_image = Vec::new(),
    }
    em.state_image.len() as i32
}

pub fn wasm_state_data(em: &mut Em) -> *const c_void {
    if em.state_image.len() > 0 { em.state_image.as_ptr() as *const c_void } else { core::ptr::null() }
}

/// PORT: `data` is None for a nil pointer or len <= 0.
pub fn wasm_pack_state(em: &mut Em, data: Option<&[u8]>) -> i32 {
    let Some(image) = data else { return 0 };
    em.state_image = pack_state(image);
    em.state_image.len() as i32
}

pub fn wasm_flush_save(em: &mut Em) {
    match em.state_kind {
        ekGBA => {
            if let Some(g) = em.state_gba.as_mut() {
                gba::write_save(g);
            }
        }
        ekGB => {
            if let Some(g) = em.state_gb.as_mut() {
                gb::mbc_save(&mut g.cartridge);
            }
        }
        ekNone => {}
    }
}

pub fn wasm_set_turbo(em: &mut Em, on: i32) {
    let t = on != 0;
    if let Some(rb) = em.state_rollback.as_mut() {
        for core in rb.link.cores.iter_mut() {
            core.apu.turbo = t;
        }
    } else if let Some(rb) = em.state_gb_rollback.as_mut() {
        for core in rb.link.cores.iter_mut() {
            core.apu.turbo = t;
        }
    } else if em.clip_replaying {
        em.clip_held_turbo = t;
    } else {
        match em.state_kind {
            ekGBA => em.state_gba.as_mut().unwrap().apu.turbo = t,
            ekGB => em.state_gb.as_mut().unwrap().apu.turbo = t,
            ekNone => {}
        }
    }
}

pub fn wasm_set_slowmo(em: &mut Em, on: i32) {
    if em.clip_replaying {
        em.clip_held_slowmo = on != 0;
    } else {
        slowmoStretch.set(on != 0);
    }
}

pub fn wasm_set_pitch_correct_ff(em: &mut Em, on: i32) {
    let t = on != 0;
    if let Some(rb) = em.state_rollback.as_mut() {
        for core in rb.link.cores.iter_mut() {
            gba::set_pitch_correct_ff(core, t);
        }
    } else if let Some(rb) = em.state_gb_rollback.as_mut() {
        for core in rb.link.cores.iter_mut() {
            gb::set_pitch_correct_ff(&mut core.apu, t);
        }
    } else {
        match em.state_kind {
            ekGBA => gba::set_pitch_correct_ff(em.state_gba.as_mut().unwrap(), t),
            ekGB => gb::set_pitch_correct_ff(&mut em.state_gb.as_mut().unwrap().apu, t),
            ekNone => {}
        }
    }
}

fn apply_channel_mutes(em: &mut Em) {
    let chan_mutes = em.chan_mutes;
    // Nim `template mask(apu, n)`.
    let mask = |channel_mask: &mut [bool]| {
        for i in 0..channel_mask.len() {
            channel_mask[i] = (chan_mutes & (1i32 << i)) == 0;
        }
    };
    if let Some(rb) = em.state_rollback.as_mut() {
        mask(&mut rb.link.cores[em.rb_local as usize].apu.channel_mask[..6]);
    } else if let Some(rb) = em.state_gb_rollback.as_mut() {
        mask(&mut rb.link.cores[em.rb_local as usize].apu.channel_mask[..4]);
    } else if let Some(l) = em.state_link.as_mut() {
        mask(&mut l.cores[0].apu.channel_mask[..6]);
    } else if let Some(l) = em.state_gb_link.as_mut() {
        mask(&mut l.cores[0].apu.channel_mask[..4]);
    } else {
        match em.state_kind {
            ekGBA => mask(&mut em.state_gba.as_mut().unwrap().apu.channel_mask[..6]),
            ekGB => mask(&mut em.state_gb.as_mut().unwrap().apu.channel_mask[..4]),
            ekNone => {}
        }
    }
}

fn apply_audio_silent(em: &mut Em) {
    let (opt_silent, rb_local) = (em.opt_silent, em.rb_local);
    if let Some(rb) = em.state_rollback.as_mut() {
        for (i, core) in rb.link.cores.iter_mut().enumerate() {
            gba::set_audio_silent(core, opt_silent || i as isize != rb_local);
        }
    } else if let Some(rb) = em.state_gb_rollback.as_mut() {
        for (i, core) in rb.link.cores.iter_mut().enumerate() {
            core.apu.silent = opt_silent || i as isize != rb_local;
        }
    } else if let Some(l) = em.state_link.as_mut() {
        for (i, core) in l.cores.iter_mut().enumerate() {
            gba::set_audio_silent(core, opt_silent || i != 0);
        }
    } else if let Some(l) = em.state_gb_link.as_mut() {
        for (i, core) in l.cores.iter_mut().enumerate() {
            core.apu.silent = opt_silent || i != 0;
        }
    } else {
        match em.state_kind {
            ekGBA => gba::set_audio_silent(em.state_gba.as_mut().unwrap(), opt_silent),
            ekGB => em.state_gb.as_mut().unwrap().apu.silent = opt_silent,
            ekNone => {}
        }
    }
    apply_channel_mutes(em); // the same moments: every core build
}

pub fn wasm_set_channel_mutes(em: &mut Em, bits: i32) {
    em.chan_mutes = bits;
    apply_channel_mutes(em);
}

pub fn wasm_set_audio_silent(em: &mut Em, on: i32) {
    em.opt_silent = on != 0;
    apply_audio_silent(em);
}

pub fn wasm_state_error(em: &mut Em) -> *const c_void {
    c_string(&mut em.state_error_c, &last_state_error())
}

pub fn wasm_state_error_kind(_em: &mut Em) -> i32 {
    last_state_reject_kind() as i32
}

/// PORT: `data` is None for a nil pointer or len <= 0.
pub fn wasm_load_state(em: &mut Em, data: Option<&[u8]>, keep_rewind: i32) -> i32 {
    set_last_state_error("");
    let Some(image) = data else { return 0 };
    if em.state_net.is_some() {
        return 0; // loading a state mid-link would desync the pair
    }
    let ok = match em.state_kind {
        ekGBA => gba::load_state_bytes(em.state_gba.as_mut().unwrap(), image),
        ekGB => gb::load_state_bytes(em.state_gb.as_mut().unwrap(), image),
        ekNone => false,
    };
    if ok && keep_rewind == 0 && em.rewind_history.is_some() {
        // A loaded state starts a new timeline; rewinding must not walk into the old one.
        em.rewind_history.as_mut().unwrap().clear();
    }
    if ok { 1 } else { 0 }
}

pub fn bench_frames(em: &mut Em, n: i32) {
    if em.state_net.is_some() {
        return; // free-running past the peer would desync
    }
    match em.state_kind {
        ekGBA => {
            for _ in 0..n {
                gba::step_frame(em.state_gba.as_mut().unwrap());
            }
        }
        ekGB => {
            for _ in 0..n {
                gb::step_frame(em.state_gb.as_mut().unwrap());
            }
        }
        ekNone => {}
    }
}

pub fn is_stopped(em: &mut Em) -> i32 {
    if em.state_kind == ekGBA && em.state_gba.is_some() && em.state_gba.as_ref().unwrap().cpu.stopped { 1 } else { 0 }
}

pub fn wasm_rumble(em: &mut Em) -> i32 {
    if em.state_kind == ekGB && em.state_gb.is_some() && gb::mbc_rumble(&em.state_gb.as_ref().unwrap().cartridge) {
        1
    } else if em.state_kind == ekGBA && em.state_gba.is_some() && gba::gpio_rumble(em.state_gba.as_mut().unwrap()) {
        1
    } else {
        0
    }
}

pub fn wasm_set_tilt(em: &mut Em, x: f64, y: f64) {
    if em.state_kind == ekGB && em.state_gb.is_some() {
        gb::set_accelerometer(&mut em.state_gb.as_mut().unwrap().cartridge, x, y);
    } else if em.state_kind == ekGBA && em.state_gba.is_some() {
        let g = em.state_gba.as_mut().unwrap();
        if g.bus.tilt_present {
            g.bus.tilt_in_x = x;
            g.bus.tilt_in_y = y;
        } else if g.bus.gpio.gyro_present {
            // Gyro carts are rate sensors: x is the rotation rate (CW positive,
            // Assumed); y is unused.
            g.bus.gpio.gyro_z = x;
        }
    }
}

pub fn wasm_cart_has_tilt(em: &mut Em) -> i32 {
    if em.state_kind == ekGB
        && em.state_gb.is_some()
        && matches!(em.state_gb.as_ref().unwrap().cartridge.kind, gb::MbcKind::Mbc7(_))
    {
        1
    } else if em.state_kind == ekGBA && em.state_gba.is_some() && em.state_gba.as_ref().unwrap().bus.tilt_present {
        1
    } else if em.state_kind == ekGBA && em.state_gba.is_some() && em.state_gba.as_ref().unwrap().bus.gpio.gyro_present {
        2
    } else {
        0
    }
}

// --- Retroactive clip capture ---

fn clip_core_turbo(em: &mut Em) -> bool {
    match em.state_kind {
        ekGBA => em.state_gba.as_ref().unwrap().apu.turbo,
        ekGB => em.state_gb.as_ref().unwrap().apu.turbo,
        ekNone => false,
    }
}

fn clip_set_core_turbo(em: &mut Em, on: bool) {
    match em.state_kind {
        ekGBA => em.state_gba.as_mut().unwrap().apu.turbo = on,
        ekGB => em.state_gb.as_mut().unwrap().apu.turbo = on,
        ekNone => {}
    }
}

fn clip_speed_1x(em: &mut Em) {
    em.clip_held_turbo = clip_core_turbo(em);
    em.clip_held_slowmo = slowmoStretch.get();
    clip_set_core_turbo(em, false);
    slowmoStretch.set(false);
}

fn clip_speed_restore(em: &mut Em) {
    let t = em.clip_held_turbo;
    clip_set_core_turbo(em, t);
    slowmoStretch.set(em.clip_held_slowmo);
    em.clip_held_turbo = false;
    em.clip_held_slowmo = false;
}

pub fn set_clip_cap_bytes(em: &mut Em, n: i32) {
    if n > 0 {
        em.clip_cap_bytes = n as isize;
    }
}

fn clip_reset(em: &mut Em) {
    em.clip_anchors.truncate(0);
    em.clip_anchor_bytes = 0;
    em.clip_inputs.truncate(0);
    em.clip_inputs_start = 0;
    em.clip_frame_index = 0;
    em.clip_cur_buttons = 0;
    em.clip_live_stash = Vec::new();
    // A new core gets its speed from JS; slow motion is global and must not
    // stay off for it.
    if em.clip_replaying {
        slowmoStretch.set(em.clip_held_slowmo);
    }
    em.clip_replaying = false;
}

fn clip_anchor_size(a: &ClipAnchor) -> isize {
    a.packed.len() as isize
}

fn clip_capture_thumb(em: &mut Em) -> (Vec<u8>, isize, isize) {
    match em.state_kind {
        ekGBA => (bgr555_bytes(&em.state_gba.as_ref().unwrap().ppu.framebuffer), GBA_W, GBA_H),
        ekGB => (bgr555_bytes(&em.state_gb.as_ref().unwrap().ppu.framebuffer), GB_W, GB_H),
        ekNone => (Vec::new(), 0, 0),
    }
}

fn clip_note_frame(em: &mut Em) {
    if em.clip_replaying {
        return;
    }
    if em.clip_frame_index % CLIP_SNAP_INTERVAL == 0 {
        let payload = match em.state_kind {
            ekGBA => gba::state_payload(em.state_gba.as_mut().unwrap()),
            ekGB => gb::state_payload(em.state_gb.as_mut().unwrap()),
            ekNone => Vec::new(),
        };
        if payload.len() > 0 {
            let t = clip_capture_thumb(em);
            let mut a = ClipAnchor {
                frame: em.clip_frame_index,
                packed: miniz_oxide::deflate::compress_to_vec_zlib(&payload, CLIP_DEFLATE_LEVEL),
                thumb: Vec::new(),
                tw: t.1,
                th: t.2,
            };
            if t.0.len() > 0 {
                a.thumb = miniz_oxide::deflate::compress_to_vec_zlib(&t.0, CLIP_DEFLATE_LEVEL);
            }
            em.clip_anchor_bytes += clip_anchor_size(&a);
            em.clip_anchors.push(a);
        }
    }
    em.clip_inputs.push(em.clip_cur_buttons);
    em.clip_frame_index += 1;
    // Evict from the front by time, then by bytes.
    let oldest = em.clip_frame_index - CLIP_MAX_FRAMES;
    while em.clip_anchors.len() > 1 && em.clip_anchors[1].frame <= oldest {
        em.clip_anchor_bytes -= clip_anchor_size(&em.clip_anchors[0]);
        em.clip_anchors.remove(0);
    }
    while em.clip_anchors.len() > 1 && em.clip_anchor_bytes > em.clip_cap_bytes {
        em.clip_anchor_bytes -= clip_anchor_size(&em.clip_anchors[0]);
        em.clip_anchors.remove(0);
    }
    if em.clip_anchors.len() > 0 && em.clip_inputs_start < em.clip_anchors[0].frame {
        let drop = em.clip_anchors[0].frame - em.clip_inputs_start;
        if drop > 0 && drop <= em.clip_inputs.len() as isize {
            em.clip_inputs.drain(0..drop as usize); // ≤3600 u16s, copying is trivial
            em.clip_inputs_start += drop;
        }
    }
}

fn clip_apply_payload(em: &mut Em, payload: &[u8]) -> bool {
    let r = match em.state_kind {
        ekGBA => gba::apply_state_payload(em.state_gba.as_mut().unwrap(), payload),
        ekGB => gb::apply_state_payload(em.state_gb.as_mut().unwrap(), payload),
        ekNone => return false,
    };
    r.is_ok()
}

fn clip_set_buttons(em: &mut Em, mask: u16) {
    for i in 0..Input::COUNT {
        let down = (mask & (1u16 << i)) != 0;
        let inp = Input::from_ord(i as isize).unwrap();
        match em.state_kind {
            ekGBA => gba::handle_input(em.state_gba.as_mut().unwrap(), inp, down),
            ekGB => gb::handle_input(em.state_gb.as_mut().unwrap(), inp, down),
            ekNone => {}
        }
    }
}

fn clip_available(em: &mut Em) -> bool {
    em.state_kind != ekNone
        && em.state_net.is_none()
        && em.state_link.is_none()
        && em.state_gb_link.is_none()
        && em.state_rollback.is_none()
        && em.state_gb_rollback.is_none()
}

pub fn clip_history_frames(em: &mut Em) -> i32 {
    if !clip_available(em) || em.clip_anchors.len() == 0 {
        return 0;
    }
    (em.clip_frame_index - em.clip_anchors[0].frame) as i32
}

// --- Clip scrubber strip ---

pub fn clip_scrub_generate(em: &mut Em, max_samples: i32) -> i32 {
    em.clip_strip_thumbs = Vec::new();
    em.clip_strip_ago = Vec::new();
    if !clip_available(em) {
        return 0;
    }
    let mut usable: Vec<usize> = Vec::new();
    for i in (0..em.clip_anchors.len()).rev() {
        if em.clip_anchors[i].thumb.len() > 0 {
            usable.push(i);
        }
    }
    if usable.len() == 0 {
        return 0;
    }
    let n = core::cmp::min(core::cmp::max(1, max_samples as isize), usable.len() as isize);
    for s in 0..n {
        // Not a fixed stride: that misses the oldest frame when the count doesn't divide.
        let i = usable[(if n == 1 { 0 } else { s * (usable.len() as isize - 1) / (n - 1) }) as usize];
        let pixels = match miniz_oxide::inflate::decompress_to_vec_zlib(&em.clip_anchors[i].thumb) {
            Ok(p) => p,
            Err(_) => continue, // in-process bytes; unreachable
        };
        em.clip_strip_w = em.clip_anchors[i].tw;
        em.clip_strip_h = em.clip_anchors[i].th;
        em.clip_strip_thumbs.extend_from_slice(&pixels);
        em.clip_strip_ago.push(em.clip_frame_index - em.clip_anchors[i].frame);
    }
    em.clip_strip_ago.len() as i32
}

pub fn clip_scrub_count(em: &mut Em) -> i32 {
    em.clip_strip_ago.len() as i32
}
pub fn clip_scrub_thumb_w(em: &mut Em) -> i32 {
    em.clip_strip_w as i32
}
pub fn clip_scrub_thumb_h(em: &mut Em) -> i32 {
    em.clip_strip_h as i32
}
pub fn clip_scrub_thumbs_ptr(em: &mut Em) -> *const c_void {
    if em.clip_strip_thumbs.len() > 0 { em.clip_strip_thumbs.as_ptr() as *const c_void } else { core::ptr::null() }
}

pub fn clip_scrub_release(em: &mut Em) {
    em.clip_strip_thumbs = Vec::new();
}

pub fn clip_scrub_frames_ago(em: &mut Em, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= em.clip_strip_ago.len() {
        return 0;
    }
    em.clip_strip_ago[sample as usize] as i32
}

pub fn clip_begin(em: &mut Em, start_ago: i32, end_ago: i32) -> i32 {
    if !clip_available(em) {
        return 0;
    }
    if em.clip_replaying || em.clip_anchors.len() == 0 {
        return 0;
    }
    let mut start_frame = em.clip_frame_index - core::cmp::max(0, start_ago as isize);
    let end_frame = em.clip_frame_index - core::cmp::max(0, end_ago as isize);
    // Clamp to what history covers: a short clip beats no clip.
    if start_frame < em.clip_anchors[0].frame {
        start_frame = em.clip_anchors[0].frame;
    }
    if start_frame < em.clip_inputs_start {
        start_frame = em.clip_inputs_start;
    }
    if end_frame <= start_frame {
        return 0;
    }
    let mut pick = 0usize;
    for i in 0..em.clip_anchors.len() {
        if em.clip_anchors[i].frame <= start_frame {
            pick = i;
        } else {
            break;
        }
    }
    let anchor_payload = match miniz_oxide::inflate::decompress_to_vec_zlib(&em.clip_anchors[pick].packed) {
        Ok(p) => p,
        Err(_) => return 0,
    };
    em.clip_live_stash = match em.state_kind {
        ekGBA => gba::state_payload(em.state_gba.as_mut().unwrap()),
        ekGB => gb::state_payload(em.state_gb.as_mut().unwrap()),
        ekNone => Vec::new(),
    };
    if em.clip_live_stash.len() == 0 {
        return 0;
    }
    if !clip_apply_payload(em, &anchor_payload) {
        em.clip_live_stash = Vec::new();
        return 0;
    }
    em.clip_cursor = em.clip_anchors[pick].frame;
    em.clip_end = end_frame;
    em.clip_replaying = true;
    clip_speed_1x(em);
    // A replay re-sends serial bytes the printer already processed; mute it.
    if let Some(p) = state_printer(em) {
        p.muted = true;
    }
    // Silent pre-roll (< CLIP_SNAP_INTERVAL frames) to the exact start frame.
    audioSuppressed.set(true);
    while em.clip_cursor < start_frame {
        let idx = em.clip_cursor - em.clip_inputs_start;
        if idx >= 0 && idx < em.clip_inputs.len() as isize {
            let m = em.clip_inputs[idx as usize];
            clip_set_buttons(em, m);
        }
        match em.state_kind {
            ekGBA => gba::step_frame(em.state_gba.as_mut().unwrap()),
            ekGB => gb::step_frame(em.state_gb.as_mut().unwrap()),
            ekNone => break,
        }
        em.clip_cursor += 1;
    }
    audioSuppressed.set(false);
    // Present the start frame now: the recorder attaches to the canvas after
    // this returns.
    match em.state_kind {
        ekGBA => prepare_game_frame(em, FbSrc::GbaFb, GBA_W * GBA_H),
        ekGB => prepare_game_frame(em, FbSrc::GbFb, GB_W * GB_H),
        ekNone => {}
    }
    (em.clip_end - em.clip_cursor) as i32
}

pub fn clip_tick(em: &mut Em) -> i32 {
    if !em.clip_replaying {
        return -1;
    }
    if em.clip_cursor >= em.clip_end {
        let stash = core::mem::take(&mut em.clip_live_stash);
        let _ = clip_apply_payload(em, &stash);
        em.clip_live_stash = Vec::new();
        em.clip_replaying = false;
        clip_speed_restore(em);
        if let Some(p) = state_printer(em) {
            p.muted = false;
        }
        let b = em.clip_cur_buttons;
        clip_set_buttons(em, b); // re-apply what the player holds NOW
        return -1;
    }
    let idx = em.clip_cursor - em.clip_inputs_start;
    if idx >= 0 && idx < em.clip_inputs.len() as isize {
        let m = em.clip_inputs[idx as usize];
        clip_set_buttons(em, m);
    }
    match em.state_kind {
        ekGBA => {
            gba::step_frame(em.state_gba.as_mut().unwrap());
            prepare_game_frame(em, FbSrc::GbaFb, GBA_W * GBA_H);
        }
        ekGB => {
            gb::step_frame(em.state_gb.as_mut().unwrap());
            prepare_game_frame(em, FbSrc::GbFb, GB_W * GB_H);
        }
        ekNone => return -1,
    }
    em.clip_cursor += 1;
    (em.clip_end - em.clip_cursor) as i32
}

pub fn clip_abort(em: &mut Em) {
    if !em.clip_replaying {
        return;
    }
    let stash = core::mem::take(&mut em.clip_live_stash);
    let _ = clip_apply_payload(em, &stash);
    em.clip_live_stash = Vec::new();
    em.clip_replaying = false;
    clip_speed_restore(em);
    if let Some(p) = state_printer(em) {
        p.muted = false;
    }
    let b = em.clip_cur_buttons;
    clip_set_buttons(em, b);
}

// --- Game Boy Printer ---

fn printer_attach(em: &mut Em) {
    if em.state_kind != ekGB || em.state_gb.is_none() {
        return;
    }
    gb::set_serial_driver(
        em.state_gb.as_mut().unwrap(),
        gb::GbSerialDriver {
            kind: gb::GbSerialDriverKind::Printer(gb::GbPrinterDriver { printer: gb::new_gb_printer() }),
        },
    );
    em.state_printer = PrinterSlot::InCore;
}

pub fn printer_log_len(em: &mut Em) -> i32 {
    let log = match state_printer(em) {
        None => return 0,
        Some(p) => p.log.clone(),
    };
    em.printer_log_buf = log;
    em.printer_log_buf.len() as i32
}

pub fn printer_log_ptr(em: &mut Em) -> *const c_void {
    if em.printer_log_buf.len() > 0 { em.printer_log_buf.as_ptr() as *const c_void } else { core::ptr::null() }
}

pub fn printer_disconnect(em: &mut Em) {
    em.state_printer = PrinterSlot::None;
}

pub fn printer_poll(em: &mut Em) -> i32 {
    match state_printer(em) {
        Some(p) => p.outbox.len() as i32,
        None => 0,
    }
}

pub fn printer_take(em: &mut Em) -> i32 {
    let shades = match state_printer(em) {
        None => return 0,
        Some(p) => {
            if p.outbox.len() == 0 {
                return 0;
            }
            p.outbox.remove(0)
        }
    };
    const GRAY: [u8; 4] = [255u8, 170, 85, 0];
    em.printer_take_buf.resize(shades.len(), 0);
    for i in 0..shades.len() {
        em.printer_take_buf[i] = GRAY[(shades[i] & 3) as usize];
    }
    (shades.len() / 160) as i32
}

pub fn printer_take_ptr(em: &mut Em) -> *const c_void {
    if em.printer_take_buf.len() > 0 { em.printer_take_buf.as_ptr() as *const c_void } else { core::ptr::null() }
}

// --- GB Camera webcam source ---

fn camera_source_from_buffer(x: isize, y: isize) -> u8 {
    CAMERA_FRAME.with_borrow(|f| {
        if f.len() as isize == CAM_SRC_W * CAM_SRC_H { f[(y * CAM_SRC_W + x) as usize] } else { 0x80u8 }
    })
}

pub fn wasm_cart_has_camera(em: &mut Em) -> i32 {
    if em.state_kind == ekGB
        && em.state_gb.is_some()
        && matches!(em.state_gb.as_ref().unwrap().cartridge.kind, gb::MbcKind::PocketCamera(_))
    {
        1
    } else {
        0
    }
}

pub fn wasm_camera_attach(em: &mut Em) -> i32 {
    if em.state_kind != ekGB || em.state_gb.is_none() {
        return 0;
    }
    CAMERA_FRAME.with_borrow_mut(|f| {
        if f.len() as isize != CAM_SRC_W * CAM_SRC_H {
            *f = vec![0u8; (CAM_SRC_W * CAM_SRC_H) as usize];
            for i in 0..f.len() {
                f[i] = 0x80;
            }
        }
    });
    gb::set_camera_source(&mut em.state_gb.as_mut().unwrap().cartridge, Some(camera_source_from_buffer));
    CAMERA_FRAME.with_borrow(|f| f.len() as i32)
}

pub fn wasm_camera_frame_ptr(_em: &mut Em) -> *const c_void {
    CAMERA_FRAME.with_borrow(|f| if f.len() > 0 { f.as_ptr() as *const c_void } else { core::ptr::null() })
}

pub fn set_input(em: &mut Em, input_id: i32, pressed: i32) {
    if input_id < 0 || input_id as usize > Input::COUNT - 1 {
        return;
    }
    let inp = Input::from_ord(input_id as isize).unwrap();
    let down = pressed != 0;
    if down {
        em.clip_cur_buttons = em.clip_cur_buttons | (1u16 << input_id);
    } else {
        em.clip_cur_buttons = em.clip_cur_buttons & !(1u16 << input_id);
    }
    // During a clip replay the input log owns the core; clip_tick re-applies
    // the live mask when it ends.
    if em.clip_replaying {
        return;
    }
    // Online, input goes through the netcore so a speculative rollback
    // replays the exact press timing.
    if em.state_net.is_some() {
        net_call(em, |nc| gba::note_input(nc, inp, down));
        return;
    }
    match em.state_kind {
        ekGBA => gba::handle_input(em.state_gba.as_mut().unwrap(), inp, down),
        ekGB => gb::handle_input(em.state_gb.as_mut().unwrap(), inp, down),
        ekNone => {}
    }
}

// Rewind history (common/rewind.nim): pushed every REWIND_INTERVAL frames
// from loop_tick, popped by JS while the rewind button is held, cleared when
// a new core is created.

/// Nim `new_rewind(cap)` with the other two at their defaults.
fn new_rewind_cap(cap: isize) -> Rewind {
    new_rewind(cap, REWIND_INTERVAL, REWIND_KEY_EVERY)
}

pub fn set_rewind_cap_bytes(em: &mut Em, n: i32) {
    if n > 0 {
        em.rewind_cap_bytes = n as isize;
    }
}

pub fn set_rewind_enabled(em: &mut Em, on: i32) {
    em.rewind_enabled = on != 0;
    if !em.rewind_enabled {
        em.rewind_history = None;
    } else if em.rewind_history.is_none() && em.state_kind != ekNone && em.state_net.is_none() {
        // Solo only: rewinding one side of a link desyncs the pair. Linked
        // modes either clear stateKind or hold stateNet.
        em.rewind_history = Some(new_rewind_cap(em.rewind_cap_bytes));
    }
}

fn gba_rewind_thumb(g: &mut Gba) -> RewindThumb {
    RewindThumb { w: GBA_W, h: GBA_H, pixels: bgr555_bytes(&g.ppu.framebuffer) }
}

fn gb_rewind_thumb(g: &mut Gb) -> RewindThumb {
    RewindThumb { w: GB_W, h: GB_H, pixels: bgr555_bytes(&g.ppu.framebuffer) }
}

fn push_rewind_gba(em: &mut Em) {
    if let (Some(rw), Some(g)) = (em.rewind_history.as_mut(), em.state_gba.as_mut()) {
        let _ = rw.maybe_push(
            &mut **g,
            &mut |g: &mut Gba| gba::state_payload(g),
            Some(&mut |g: &mut Gba| gba_rewind_thumb(g)),
        );
    }
}

fn push_rewind_gb(em: &mut Em) {
    if let (Some(rw), Some(g)) = (em.rewind_history.as_mut(), em.state_gb.as_mut()) {
        let _ =
            rw.maybe_push(&mut **g, &mut |g: &mut Gb| gb::state_payload(g), Some(&mut |g: &mut Gb| gb_rewind_thumb(g)));
    }
}

pub fn loop_tick(em: &mut Em) {
    if em.state_net.is_some() {
        return; // online link mode: netlink_tick drives frames
    }
    if em.clip_replaying {
        return; // clip_tick owns the core during a replay
    }
    inc_frame_count();
    clip_note_frame(em);
    match em.state_kind {
        ekGBA => {
            gba::step_frame(em.state_gba.as_mut().unwrap());
            if em.rewind_history.is_some() {
                push_rewind_gba(em);
            }
            // gamePtr is refreshed every frame (even static ones) so the uploader
            // always has a valid pointer and the LCD response keeps decaying.
            prepare_game_frame(em, FbSrc::GbaFb, GBA_W * GBA_H);
        }
        ekGB => {
            gb::step_frame(em.state_gb.as_mut().unwrap());
            if let Some(p) = state_printer(em) {
                gb::printer::tick_frame(p);
            }
            if em.rewind_history.is_some() {
                push_rewind_gb(em);
            }
            prepare_game_frame(em, FbSrc::GbFb, GB_W * GB_H);
        }
        ekNone => {}
    }
}

// Run-ahead (docs/run-ahead.md): each tick runs one canonical frame (audio
// kept), snapshots, silently runs N more with the same input, presents that
// future frame and restores the snapshot. The future frame needs its own
// buffer: ppu.framebuffer is serialized, so the restore would revert it.

pub fn runahead_tick(em: &mut Em, n: i32) {
    if em.state_net.is_some() {
        return;
    }
    if em.state_link.is_some() || em.state_gb_link.is_some() {
        return;
    }
    if em.state_rollback.is_some() || em.state_gb_rollback.is_some() {
        return;
    }
    if em.clip_replaying {
        return;
    }
    inc_frame_count();
    clip_note_frame(em); // canonical frames only; lookahead steps are not history
    match em.state_kind {
        ekGBA => {
            gba::step_frame(em.state_gba.as_mut().unwrap()); // canonical frame; its audio is played
            if em.rewind_history.is_some() {
                push_rewind_gba(em);
            }
            if n <= 0 {
                prepare_game_frame(em, FbSrc::GbaFb, GBA_W * GBA_H);
                return;
            }
            let g = em.state_gba.as_mut().unwrap();
            let snap = gba::state_payload(g);
            // Lookahead audio is thrown away: don't mix it. The field is set
            // directly: the restore below re-latches the sound HLEs anyway.
            g.apu.silent = true;
            for _ in 0..n as isize {
                gba::step_frame(g);
            }
            g.apu.silent = em.opt_silent;
            let px = (GBA_W * GBA_H) as usize;
            if em.runahead_frame.len() != px {
                em.runahead_frame.resize(px, 0);
            }
            em.runahead_frame.copy_from_slice(&g.ppu.framebuffer[..px]);
            // snapshot came from this build one call ago; unreachable
            let _ = gba::apply_state_payload(g, &snap);
            prepare_game_frame(em, FbSrc::Runahead, GBA_W * GBA_H);
        }
        ekGB => {
            gb::step_frame(em.state_gb.as_mut().unwrap());
            if let Some(p) = state_printer(em) {
                gb::printer::tick_frame(p);
            }
            if em.rewind_history.is_some() {
                push_rewind_gb(em);
            }
            if n <= 0 {
                prepare_game_frame(em, FbSrc::GbFb, GB_W * GB_H);
                return;
            }
            let snap = gb::state_payload(em.state_gb.as_mut().unwrap());
            // Lookahead frames feed the printer bytes the canonical timeline has
            // not sent yet; snapshot around them so no phantom print survives.
            let prn_snap = state_printer(em).map(|p| gb::printer::clone(p));
            let opt_silent = em.opt_silent;
            let g = em.state_gb.as_mut().unwrap();
            g.apu.silent = true; // lookahead audio is thrown away
            for _ in 0..n as isize {
                gb::step_frame(g);
            }
            g.apu.silent = opt_silent;
            if let Some(ps) = prn_snap {
                gb::printer::copy_into(&ps, state_printer(em).unwrap());
            }
            let g = em.state_gb.as_mut().unwrap();
            let px = (GB_W * GB_H) as usize;
            if em.runahead_frame.len() != px {
                em.runahead_frame.resize(px, 0);
            }
            em.runahead_frame.copy_from_slice(&g.ppu.framebuffer[..px]);
            let _ = gb::apply_state_payload(g, &snap);
            prepare_game_frame(em, FbSrc::Runahead, GB_W * GB_H);
        }
        ekNone => {}
    }
}

pub fn wasm_rewind_pop(em: &mut Em) -> i32 {
    if em.state_kind == ekNone || em.rewind_history.is_none() {
        return 0;
    }
    let snap = match em.rewind_history.as_mut().unwrap().pop() {
        Ok(s) => s,
        Err(_) => return 0,
    };
    if snap.len() == 0 {
        return 0;
    }
    match em.state_kind {
        ekGBA => {
            if gba::apply_state_payload(em.state_gba.as_mut().unwrap(), &snap).is_err() {
                return 0;
            }
            prepare_game_frame(em, FbSrc::GbaFb, GBA_W * GBA_H);
        }
        ekGB => {
            if gb::apply_state_payload(em.state_gb.as_mut().unwrap(), &snap).is_err() {
                return 0;
            }
            prepare_game_frame(em, FbSrc::GbFb, GB_W * GB_H);
        }
        ekNone => return 0,
    }
    1
}

// --- Rewind scrubber (bug-report timeline) ---

fn current_payload(em: &mut Em) -> Vec<u8> {
    match em.state_kind {
        ekGBA => match em.state_gba.as_mut() {
            Some(g) => gba::state_payload(g),
            None => Vec::new(),
        },
        ekGB => match em.state_gb.as_mut() {
            Some(g) => gb::state_payload(g),
            None => Vec::new(),
        },
        ekNone => Vec::new(),
    }
}

fn apply_payload(em: &mut Em, payload: &[u8]) -> Result<(), dingbat_core::common::serialize::StateError> {
    match em.state_kind {
        ekGBA => gba::apply_state_payload(em.state_gba.as_mut().unwrap(), payload),
        ekGB => gb::apply_state_payload(em.state_gb.as_mut().unwrap(), payload),
        ekNone => Ok(()),
    }
}

pub fn wasm_rewind_scrub_generate(em: &mut Em, max_samples: i32) -> i32 {
    em.scrub_thumbs = Vec::new();
    em.scrub_ids = Vec::new();
    if em.rewind_history.is_none() || em.state_kind == ekNone {
        return 0;
    }
    let rw = em.rewind_history.as_ref().unwrap();
    let count = rw.thumb_count();
    if count == 0 {
        return 0;
    }
    let n = core::cmp::min(core::cmp::max(1, max_samples as isize), count);
    for s in 0..n {
        let i = if n == 1 { 0 } else { s * (count - 1) / (n - 1) };
        let t = rw.thumb_at(i);
        if t.pixels.len() == 0 {
            continue; // unreachable: never a hole in the strip
        }
        // Geometry is fixed per core for the life of the ring.
        em.scrub_thumb_w = t.w;
        em.scrub_thumb_h = t.h;
        em.scrub_thumbs.extend_from_slice(&t.pixels);
        em.scrub_ids.push(rw.thumb_id(i));
    }
    em.scrub_ids.len() as i32
}

pub fn wasm_rewind_scrub_count(em: &mut Em) -> i32 {
    em.scrub_ids.len() as i32
}
pub fn wasm_rewind_scrub_thumb_w(em: &mut Em) -> i32 {
    em.scrub_thumb_w as i32
}
pub fn wasm_rewind_scrub_thumb_h(em: &mut Em) -> i32 {
    em.scrub_thumb_h as i32
}
pub fn wasm_rewind_scrub_thumbs_ptr(em: &mut Em) -> *const c_void {
    if em.scrub_thumbs.len() > 0 { em.scrub_thumbs.as_ptr() as *const c_void } else { core::ptr::null() }
}

pub fn wasm_rewind_scrub_release(em: &mut Em) {
    em.scrub_thumbs = Vec::new();
}

pub fn wasm_rewind_scrub_seconds_ago(em: &mut Em, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= em.scrub_ids.len() || em.rewind_history.is_none() {
        return 0;
    }
    let rw = em.rewind_history.as_ref().unwrap();
    let index = rw.index_of_id(em.scrub_ids[sample as usize]);
    if index < 0 {
        return 0;
    }
    let frames = index * rw.snapshot_interval();
    (frames * 10 / 60) as i32
}

pub fn wasm_rewind_scrub_state_size(em: &mut Em, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= em.scrub_ids.len() || em.rewind_history.is_none() {
        return 0;
    }
    // By absolute ID: a positional index would slide onto a different moment
    // if anything evicted since the strip was captured.
    let snap = match em.rewind_history.as_ref().unwrap().snapshot_by_id(em.scrub_ids[sample as usize]) {
        Ok(s) => s,
        Err(_) => return 0,
    };
    if snap.len() == 0 {
        return 0;
    }
    let stash = current_payload(em);
    em.state_image = Vec::new();
    match apply_payload(em, &snap) {
        Ok(()) => {
            em.state_image = match em.state_kind {
                ekGBA => pack_state(&gba::state_bytes(em.state_gba.as_mut().unwrap(), true)),
                ekGB => pack_state(&gb::state_bytes(em.state_gb.as_mut().unwrap(), true)),
                ekNone => Vec::new(),
            };
        }
        Err(_) => em.state_image = Vec::new(),
    }
    if stash.len() > 0 {
        let _ = apply_payload(em, &stash);
    }
    em.state_image.len() as i32
}

// --- Committing to a scrubbed moment ---

fn cart_save_bytes(em: &mut Em) -> Vec<u8> {
    match em.state_kind {
        ekGBA => match em.state_gba.as_ref() {
            // PORT: Nim also tests `storage != nil`; it is a field here.
            Some(g) => g.storage.memory.clone(),
            None => Vec::new(),
        },
        ekGB => match em.state_gb.as_ref() {
            // No battery, no .sav: nothing to warn about.
            Some(g) if g.cartridge.has_battery => g.cartridge.ram.clone(),
            _ => Vec::new(),
        },
        ekNone => Vec::new(),
    }
}

pub fn wasm_rewind_scrub_save_differs(em: &mut Em, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= em.scrub_ids.len() || em.rewind_history.is_none() {
        return 0;
    }
    let now = cart_save_bytes(em);
    if now.len() == 0 {
        return 0;
    }
    let snap = match em.rewind_history.as_ref().unwrap().snapshot_by_id(em.scrub_ids[sample as usize]) {
        Ok(s) => s,
        Err(_) => return 0,
    };
    if snap.len() == 0 {
        return 0;
    }
    let stash = current_payload(em);
    if stash.len() == 0 {
        return 0;
    }
    let differs = match apply_payload(em, &snap) {
        Ok(()) => cart_save_bytes(em) != now,
        Err(_) => false,
    };
    let _ = apply_payload(em, &stash);
    if differs { 1 } else { 0 }
}

pub fn wasm_rewind_commit(em: &mut Em, sample: i32) -> i32 {
    if em.rewind_history.is_none() {
        return 0;
    }
    if em.state_net.is_some() || em.state_link.is_some() || em.state_gb_link.is_some() {
        return 0;
    }
    if em.state_rollback.is_some() || em.state_gb_rollback.is_some() {
        return 0;
    }
    if em.clip_replaying {
        return 0;
    }
    if sample < 0 || sample as usize >= em.scrub_ids.len() {
        return 0;
    }
    let id = em.scrub_ids[sample as usize];
    let snap = match em.rewind_history.as_mut().unwrap().rewind_to_id(id) {
        Ok(s) => s,
        Err(_) => return 0,
    };
    if snap.len() == 0 {
        return 0;
    }
    if apply_payload(em, &snap).is_err() {
        return 0;
    }
    // The printer's protocol state is not in the payload, so it is now ahead
    // of the core it is wired to (see resync).
    if let Some(p) = state_printer(em) {
        gb::printer::resync(p);
    }
    match em.state_kind {
        ekGBA => prepare_game_frame(em, FbSrc::GbaFb, GBA_W * GBA_H),
        ekGB => prepare_game_frame(em, FbSrc::GbFb, GB_W * GB_H),
        ekNone => return 0,
    }
    1
}

// --- 2P local link mode ---

pub fn link_set_shades(em: &mut Em, player: i32, on: i32, p0: u32, p1: u32, p2: u32, p3: u32) {
    if player < 0 || player > 1 {
        return;
    }
    em.link_shade_on[player as usize] = on != 0;
    em.link_shades[player as usize] = [p0, p1, p2, p3];
}

#[inline]
fn gb_link_pixel(
    link_shade_on: &[bool; 2],
    link_shades: &[[u32; 4]; 2],
    color_lut_gbc: &[u32],
    p: usize,
    v: u16,
) -> u32 {
    let raw = v & 0x7FFFu16;
    if link_shade_on[p] {
        let shade = gb::dmg_shade(raw);
        if shade >= 0 {
            return link_shades[p][shade as usize];
        }
    }
    color_lut_gbc[raw as usize]
}

pub fn link_exit(em: &mut Em) {
    if let Some(l) = em.state_link.as_mut() {
        for core in l.cores.iter_mut() {
            gba::write_save(core);
        }
        em.state_link = None;
    }
    if let Some(l) = em.state_gb_link.as_mut() {
        for core in l.cores.iter_mut() {
            gb::mbc_save(&mut core.cartridge);
        }
        em.state_gb_link = None;
    }
    audioSuppressed.set(false);
}

fn gb_link_init(em: &mut Em, rom1_path: &str, rom2_path: &str) -> std::io::Result<i32> {
    let mut cores: Vec<Box<Gb>> = Vec::new();
    let bootrom = if file_exists("bootrom.bin") { "bootrom.bin" } else { "" };
    for path in [rom1_path, rom2_path] {
        if !file_exists(path) {
            return Ok(0);
        }
        let mut core = gb::new_gb(bootrom, path, false, bootrom.len() > 0, false, false)?;
        gb::post_init(&mut core);
        cores.push(core);
    }
    em.state_gb_link = Some(gb::new_gb_link(cores));
    apply_audio_silent(em);
    for p in 0..=1 {
        em.link_rgba[p] = vec![0u32; (GB_W * GB_H) as usize];
        em.link_shade_on[p] = false;
    }
    reset_frame_count();
    Ok(1)
}

/// Nim `stateNet = nil` (the machine stays in `state_gba`).
fn drop_net(em: &mut Em) {
    em.state_net = None;
}

pub fn link_init(em: &mut Em, rom1_path: &str, rom2_path: &str) -> i32 {
    link_exit(em);
    drop_net(em); // entering 2P mode tears down any online link session
    em.net_out.truncate(0);
    em.net_error_msg.truncate(0);
    // Tear down any running single-core session (mirrors initFromEmscripten).
    if let Some(g) = em.state_gb.as_mut() {
        gb::mbc_save(&mut g.cartridge);
    }
    em.state_kind = ekNone;
    em.state_gba = None;
    drop_state_gb(em);
    em.rewind_history = None; // rewinding one core would desync the pair
    if GB_ROM_EXTS.contains(&split_file_ext_lower(rom1_path).as_str()) {
        return gb_link_init(em, rom1_path, rom2_path).unwrap_or(0);
    }
    let mut cores: Vec<Box<Gba>> = Vec::new();
    for path in [rom1_path, rom2_path] {
        if !file_exists(path) {
            return 0;
        }
        let Ok(mut core) = make_gba(em, path, false) else { return 0 };
        if gba::post_init(&mut core).is_err() {
            return 0;
        }
        cores.push(core);
    }
    // Only player 1 is heard (apply_audio_silent).
    em.state_link = Some(gba::new_link(cores));
    apply_audio_silent(em);
    for p in 0..=1 {
        em.link_rgba[p] = vec![0u32; (GBA_W * GBA_H) as usize];
    }
    reset_frame_count();
    1
}

pub fn link_tick(em: &mut Em) {
    if em.state_gb_link.is_some() {
        inc_frame_count();
        let l = em.state_gb_link.as_mut().unwrap();
        gb::step_frame_link(l);
        for p in 0..=1usize {
            let fb = &l.cores[p].ppu.framebuffer;
            for i in 0..(GB_W * GB_H) as usize {
                em.link_rgba[p][i] = gb_link_pixel(&em.link_shade_on, &em.link_shades, &em.color_lut_gbc, p, fb[i]);
            }
        }
        return;
    }
    if em.state_link.is_none() {
        return;
    }
    inc_frame_count();
    let l = em.state_link.as_mut().unwrap();
    gba::step_frame_link(l);
    for p in 0..=1usize {
        let core = &l.cores[p];
        if core.ppu.frame_static {
            continue; // unchanged since the previous frame
        }
        let fb = &core.ppu.framebuffer;
        for i in 0..(GBA_W * GBA_H) as usize {
            em.link_rgba[p][i] = em.color_lut_gba[(fb[i] & 0x7FFF) as usize];
        }
    }
}

pub fn link_fb_ptr(em: &mut Em, player: i32) -> *const c_void {
    if player < 0 || player > 1 || em.link_rgba[player as usize].len() == 0 {
        return core::ptr::null();
    }
    if em.state_link.is_none() && em.state_gb_link.is_none() {
        return core::ptr::null();
    }
    em.link_rgba[player as usize].as_ptr() as *const c_void
}

pub fn link_input(em: &mut Em, player: i32, input_id: i32, pressed: i32) {
    if input_id < 0 || input_id as usize > Input::COUNT - 1 {
        return;
    }
    let inp = Input::from_ord(input_id as isize).unwrap();
    if let Some(l) = em.state_gb_link.as_mut() {
        if player < 0 || player >= l.cores.len() as i32 {
            return;
        }
        gb::handle_input(&mut l.cores[player as usize], inp, pressed != 0);
        return;
    }
    let Some(l) = em.state_link.as_mut() else { return };
    if player < 0 || player >= l.cores.len() as i32 {
        return;
    }
    gba::handle_input(&mut l.cores[player as usize], inp, pressed != 0);
}

// --- Input-rollback online play ---
// Both cores run locally; only per-frame input bitmasks cross the network.
//
// PORT: wrap_rollback_audio / wrap_gb_rollback_audio replace the local
// core's scheduler dispatch so its samples are dropped (audioSuppressed)
// while the session replays. The Rust scheduler holds no closure to wrap.
// A session replays only inside feed_remote (a tick's own reconcile never
// finds a misprediction: a frame simulated on a prediction is confirmed
// only when its input is fed), and every core stepped there is replaying;
// the remote core is silent and appends nothing. So rollback_feed holds
// audioSuppressed over feed_remote: the same samples are dropped.

fn rollback_render(em: &mut Em) {
    let Some(rb) = em.state_rollback.as_ref() else { return };
    let p = em.rb_local as usize;
    let fb = &rb.link.cores[p].ppu.framebuffer;
    for i in 0..(GBA_W * GBA_H) as usize {
        em.link_rgba[p][i] = em.color_lut_gba[(fb[i] & 0x7FFF) as usize];
    }
}

fn gb_rollback_render(em: &mut Em) {
    let Some(rb) = em.state_gb_rollback.as_ref() else { return };
    let p = em.rb_local as usize;
    let fb = &rb.link.cores[p].ppu.framebuffer;
    for i in 0..(GB_W * GB_H) as usize {
        em.link_rgba[p][i] = gb_link_pixel(&em.link_shade_on, &em.link_shades, &em.color_lut_gbc, p, fb[i]);
    }
}

fn gb_rollback_init(em: &mut Em, rom1_path: &str, rom2_path: &str, epoch: i64) -> std::io::Result<i32> {
    let mut cores: Vec<Box<Gb>> = Vec::new();
    let bootrom = if file_exists("bootrom.bin") { "bootrom.bin" } else { "" };
    gb::enable_deterministic_gb_rtc(epoch); // applies to cartridge/state loads below
    for path in [rom1_path, rom2_path] {
        if !file_exists(path) {
            return Ok(0);
        }
        let mut core = gb::new_gb(bootrom, path, false, bootrom.len() > 0, false, false)?;
        gb::post_init(&mut core);
        cores.push(core);
    }
    // PORT: wrap_gb_rollback_audio(cores[rbLocal]): see above.
    em.state_gb_rollback = Some(gb::new_gb_rollback_session(gb::new_gb_link(cores), em.rb_local, 12, 120));
    apply_audio_silent(em);
    for p in 0..=1 {
        em.link_rgba[p] = vec![0u32; (GB_W * GB_H) as usize];
    }
    reset_frame_count();
    Ok(1)
}

pub fn rollback_exit(em: &mut Em) {
    if let Some(rb) = em.state_rollback.as_mut() {
        for core in rb.link.cores.iter_mut() {
            gba::write_save(core);
        }
        em.state_rollback = None;
    }
    if let Some(rb) = em.state_gb_rollback.as_mut() {
        for core in rb.link.cores.iter_mut() {
            gb::mbc_save(&mut core.cartridge);
        }
        em.state_gb_rollback = None;
    }
    audioSuppressed.set(false);
}

pub fn rollback_exit_to_single(em: &mut Em) -> i32 {
    if let Some(mut rb) = em.state_gb_rollback.take() {
        let mut gcore = rb.link.cores.swap_remove(em.rb_local as usize);
        gb::mbc_save(&mut gcore.cartridge);
        drop(rb);
        audioSuppressed.set(false);
        em.state_gb = Some(gcore);
        em.state_kind = ekGB;
        apply_audio_silent(em);
        // Every solo GB core has a printer.
        printer_attach(em);
        em.rgba_buffer.resize((GB_W * GB_H) as usize, 0);
        lcd_response::reset(&mut em.lcd_resp);
        return 1;
    }
    let Some(mut rb) = em.state_rollback.take() else { return 0 };
    let mut core = rb.link.cores.swap_remove(em.rb_local as usize);
    gba::write_save(&mut core);
    gba::set_sio_driver(&mut core, gba::SioDriver { kind: gba::SioDriverKind::Null }); // cable unplugged
    drop(rb);
    audioSuppressed.set(false);
    em.state_gba = Some(core);
    em.state_kind = ekGBA;
    apply_audio_silent(em);
    em.rgba_buffer.resize((GBA_W * GBA_H) as usize, 0);
    lcd_response::reset(&mut em.lcd_resp);
    1
}

pub fn rollback_init(em: &mut Em, rom1_path: &str, rom2_path: &str, local_player: i32, epoch: f64) -> i32 {
    rollback_exit(em);
    link_exit(em);
    drop_net(em);
    em.net_out.truncate(0);
    em.net_error_msg.truncate(0);
    if let Some(g) = em.state_gb.as_mut() {
        gb::mbc_save(&mut g.cartridge);
    }
    em.state_kind = ekNone;
    em.state_gba = None;
    drop_state_gb(em);
    em.rewind_history = None;
    if local_player < 0 || local_player > 1 {
        return 0;
    }
    em.rb_local = local_player as isize;
    em.rb_epoch = epoch as i64;
    em.link_shade_on = [false, false];
    if GB_ROM_EXTS.contains(&split_file_ext_lower(rom1_path).as_str()) {
        return gb_rollback_init(em, rom1_path, rom2_path, epoch as i64).unwrap_or(0);
    }
    let mut cores: Vec<Box<Gba>> = Vec::new();
    let rb_bios_hle = em.rb_bios_hle;
    for path in [rom1_path, rom2_path] {
        if !file_exists(path) {
            return 0;
        }
        let Ok(mut core) = make_gba(em, path, rb_bios_hle) else { return 0 };
        if gba::post_init(&mut core).is_err() {
            return 0;
        }
        gba::enable_deterministic_rtc(&mut core, epoch as i64);
        cores.push(core);
    }
    // PORT: wrap_rollback_audio(cores[rbLocal]): see above.
    em.state_rollback = Some(gba::new_rollback_session(gba::new_link(cores), em.rb_local, 12, 120));
    apply_audio_silent(em);
    for p in 0..=1 {
        em.link_rgba[p] = vec![0u32; (GBA_W * GBA_H) as usize];
    }
    reset_frame_count();
    1
}

pub fn rollback_tick(em: &mut Em, local_bits: i32) -> i32 {
    if let Some(rb) = em.state_gb_rollback.as_mut() {
        match gb::rollback::tick_session(rb, local_bits as u16) {
            Ok(gb::grbStalled) | Err(_) => return -1,
            Ok(_) => {}
        }
        inc_frame_count();
        gb_rollback_render(em);
        return (em.state_gb_rollback.as_ref().unwrap().head - 1) as i32;
    }
    let Some(rb) = em.state_rollback.as_mut() else { return -1 };
    let st = match gba::rollback::tick_session(rb, local_bits as u16) {
        Ok(s) => s,
        Err(_) => return -1,
    };
    if st == gba::rbStalled {
        return -1;
    }
    inc_frame_count();
    rollback_render(em);
    (em.state_rollback.as_ref().unwrap().head - 1) as i32
}

pub fn rollback_feed(em: &mut Em, frame: i32, bits: i32) {
    if frame < 0 {
        return;
    }
    if let Some(rb) = em.state_gb_rollback.as_mut() {
        // PORT: the replay's samples are dropped (see above).
        audioSuppressed.set(true);
        let _ = gb::rollback::feed_remote(rb, frame as isize, bits as u16);
        audioSuppressed.set(false);
        return;
    }
    let Some(rb) = em.state_rollback.as_mut() else { return };
    audioSuppressed.set(true);
    let _ = gba::rollback::feed_remote(rb, frame as isize, bits as u16);
    audioSuppressed.set(false);
}

pub fn rollback_fb_ptr(em: &mut Em) -> *const c_void {
    if em.state_rollback.is_none() && em.state_gb_rollback.is_none() {
        return core::ptr::null();
    }
    em.link_rgba[em.rb_local as usize].as_ptr() as *const c_void
}

pub fn rollback_head(em: &mut Em) -> i32 {
    if let Some(rb) = em.state_gb_rollback.as_ref() {
        rb.head as i32
    } else if let Some(rb) = em.state_rollback.as_ref() {
        rb.head as i32
    } else {
        -1
    }
}

pub fn rollback_confirmed(em: &mut Em) -> i32 {
    if let Some(rb) = em.state_gb_rollback.as_ref() {
        rb.confirmed as i32
    } else if let Some(rb) = em.state_rollback.as_ref() {
        rb.confirmed as i32
    } else {
        -1
    }
}

/// PORT: `data` is None for a nil pointer or len <= 0.
pub fn rollback_load_state(em: &mut Em, player: i32, data: Option<&[u8]>) -> i32 {
    let Some(image) = data else { return 0 };
    if player < 0 || player > 1 {
        return 0;
    }
    if let Some(rb) = em.state_gb_rollback.as_mut() {
        gb::enable_deterministic_gb_rtc(em.rb_epoch); // frozen shared clock before the load
        return if gb::load_state_bytes(&mut rb.link.cores[player as usize], image) { 1 } else { 0 };
    }
    let Some(rb) = em.state_rollback.as_mut() else { return 0 };
    let core = &mut rb.link.cores[player as usize];
    if !gba::load_state_bytes(core, image) {
        return 0;
    }
    gba::enable_deterministic_rtc(core, em.rb_epoch); // both peers agree on this clock
    1
}

pub fn rollback_dump_size(em: &mut Em, player: i32) -> i32 {
    if player < 0 || player > 1 {
        return 0;
    }
    if let Some(rb) = em.state_gb_rollback.as_mut() {
        em.rb_dump_image = gb::state_bytes(&mut rb.link.cores[player as usize], false);
        return em.rb_dump_image.len() as i32;
    }
    if let Some(rb) = em.state_rollback.as_mut() {
        em.rb_dump_image = gba::state_bytes(&mut rb.link.cores[player as usize], false);
        return em.rb_dump_image.len() as i32;
    }
    0
}

pub fn rollback_dump_data(em: &mut Em) -> *const c_void {
    if em.rb_dump_image.len() > 0 { em.rb_dump_image.as_ptr() as *const c_void } else { core::ptr::null() }
}

pub fn rollback_dump_packed(em: &mut Em, player: i32) -> i32 {
    let n = rollback_dump_size(em, player);
    if n <= 0 {
        return 0;
    }
    em.rb_dump_image = pack_state(&em.rb_dump_image);
    em.rb_dump_image.len() as i32
}

/// PORT: `outp` is None for a nil pointer.
pub fn rollback_sync_poll(em: &mut Em, outp: Option<&mut [u32; 3]>) -> i32 {
    let q: Option<&mut Vec<(isize, u64)>> = if let Some(rb) = em.state_gb_rollback.as_mut() {
        Some(&mut rb.sync_out)
    } else if let Some(rb) = em.state_rollback.as_mut() {
        Some(&mut rb.sync_out)
    } else {
        None
    };
    let (Some(q), Some(outp)) = (q, outp) else { return 0 };
    if q.len() == 0 {
        return 0;
    }
    let (f, h) = q.remove(0);
    outp[0] = f as u32;
    outp[1] = (h >> 32) as u32;
    outp[2] = (h & 0xFFFFFFFFu64) as u32;
    1
}

pub fn rollback_set_sync_every(em: &mut Em, frames: i32) {
    if let Some(rb) = em.state_gb_rollback.as_mut() {
        rb.sync_every = core::cmp::max(0, frames as isize);
    } else if let Some(rb) = em.state_rollback.as_mut() {
        rb.sync_every = core::cmp::max(0, frames as isize);
    }
}

/// PORT: `outp` is None for a nil pointer (Nim writes through it anyway).
pub fn rollback_fingerprint_live(em: &mut Em, outp: Option<&mut [u32; 2]>) -> i32 {
    let h: u64;
    if let Some(rb) = em.state_gb_rollback.as_mut() {
        h = gb::rollback::fingerprint(rb);
    } else if let Some(rb) = em.state_rollback.as_mut() {
        h = gba::rollback::fingerprint(rb);
    } else {
        return 0;
    }
    if let Some(outp) = outp {
        outp[0] = (h >> 32) as u32;
        outp[1] = (h & 0xFFFFFFFFu64) as u32;
    }
    1
}

pub fn rollback_bios_identity(em: &mut Em, outp: Option<&mut [u32; 2]>) {
    // PORT: an unreadable bios.bin (Nim raises) reads as none.
    let id = bios_identity("bios.bin", em.opt_gba_bios_mode as isize).unwrap_or(BiosIdentity { mode: 0, hash: 0 });
    if let Some(outp) = outp {
        outp[0] = id.mode as u32;
        outp[1] = id.hash;
    }
}

pub fn rollback_set_bios_hle(em: &mut Em, on: i32) {
    em.rb_bios_hle = on != 0;
}

pub fn core_id(outp: Option<&mut [u32; 2]>) {
    if let Some(outp) = outp {
        outp[0] = (CORE_ID >> 32) as u32;
        outp[1] = (CORE_ID & 0xFFFFFFFFu64) as u32;
    }
}

pub fn rollback_transfers(em: &mut Em) -> i32 {
    if let Some(rb) = em.state_gb_rollback.as_ref() {
        return (rb.link.transfers & 0x7fffffff) as i32;
    }
    let Some(rb) = em.state_rollback.as_ref() else { return 0 };
    (rb.link.transfers & 0x7fffffff) as i32
}

// --- Cheats ---

fn current_cheat_engine(em: &mut Em) -> Option<&mut CheatEngine> {
    match em.state_kind {
        ekGBA => em.state_gba.as_mut().and_then(|g| g.cheats.as_deref_mut()),
        ekGB => em.state_gb.as_mut().and_then(|g| g.cheats.as_deref_mut()),
        ekNone => None,
    }
}

fn refresh_cheat_rom_patches(em: &mut Em) {
    match em.state_kind {
        ekGBA => {
            if let Some(g) = em.state_gba.as_mut() {
                gba::refresh_cheat_rom_patches(g);
            }
        }
        ekGB => {
            if let Some(g) = em.state_gb.as_mut() {
                gb::refresh_cheat_rom_patches(g);
            }
        }
        ekNone => {}
    }
}

pub fn load_cheats(em: &mut Em, text: &str) -> *const c_void {
    let Some(eng) = current_cheat_engine(em) else { return c_string(&mut em.cheat_err_buf, "") };
    cheats::deserialize(eng, text);
    refresh_cheat_rom_patches(em);
    let mut buf = String::new();
    let eng = current_cheat_engine(em).unwrap();
    for c in eng.cheats.iter() {
        if c.error.len() > 0 {
            if buf.len() > 0 {
                buf.push('\n');
            }
            buf.push_str(&format!("{}: {}", if c.name.len() > 0 { c.name.as_str() } else { "?" }, c.error));
        }
    }
    c_string(&mut em.cheat_err_buf, &buf)
}

pub fn init_from_emscripten(em: &mut Em, rom_path: &str) {
    link_exit(em);
    // A rollback session's cores go too (their files are rbrom*.sav). One left
    // behind would be promoted over this core by rollback_exit_to_single and
    // persisted under this game's name.
    rollback_exit(em);
    clip_reset(em); // capture history belongs to the previous core
    em.state_printer = PrinterSlot::None; // the printer belongs to the previous core
    drop_net(em); // JS closes the channel
    em.net_out.truncate(0);
    em.net_error_msg.truncate(0);
    // Do not flush the outgoing GB core: every solo game's battery file is the
    // one `rom.sav`, and JS has already written the incoming game's save there,
    // so a flush would put the old cart's RAM under the new game.
    let path = rom_path.to_string();
    let ext = split_file_ext_lower(&path);
    if GB_ROM_EXTS.contains(&ext.as_str()) {
        em.state_kind = ekGB;
        em.cur_rom_crc_valid = false; // the cached CRC belongs to a GBA cart
        let bootrom = if file_exists("bootrom.bin") { "bootrom.bin" } else { "" };
        // PORT: a ROM that cannot be read (Nim raises) leaves no core.
        let mut g = match gb::new_gb(bootrom, &path, false, bootrom.len() > 0, false, false) {
            Ok(g) => g,
            Err(_) => {
                em.state_kind = ekNone;
                em.state_gb = None;
                return;
            }
        };
        g.sgb_requested = em.sgb_requested;
        gb::post_init(&mut g);
        em.state_gb = Some(g);
        printer_attach(em); // a printer is always plugged in on solo GB
        em.rgba_buffer.resize((GB_W * GB_H) as usize, 0);
    } else {
        em.state_kind = ekGBA;
        em.cur_rom_path = path.clone(); // remembered so netlink_attach can re-derive the ROM CRC
        let made = match make_gba(em, &path, false) {
            Ok(mut g) => match gba::post_init(&mut g) {
                Ok(()) => Some(g),
                Err(_) => None,
            },
            Err(_) => None,
        };
        let Some(g) = made else {
            em.state_kind = ekNone;
            em.state_gba = None;
            return;
        };
        em.state_gba = Some(g);
        // Hash the cartridge buffer over its unpadded length: the same bytes a
        // peer gets from hashing the file.
        let cart = &em.state_gba.as_ref().unwrap().cartridge;
        em.cur_rom_crc = crc32(&cart.rom[0..cart.rom_size as usize]);
        em.cur_rom_crc_valid = true;
        em.rgba_buffer.resize((GBA_W * GBA_H) as usize, 0);
        reset_frame_count();
    }
    lcd_response::reset(&mut em.lcd_resp); // panel state is per-core (and per-resolution)
    em.rewind_history = if em.rewind_enabled { Some(new_rewind_cap(em.rewind_cap_bytes)) } else { None };
    apply_audio_silent(em);
}

// --- Online link mode ---

fn net_collect(em: &mut Em) {
    let Some(nc) = em.state_net.as_mut() else { return };
    for f in gba::take_outgoing(nc) {
        em.net_out.extend_from_slice(&f);
    }
}

pub fn netlink_set_speculative(em: &mut Em, on: i32) {
    em.spec_enabled = on != 0;
}

/// Nim `new_net_core(stateGba, ...)`: the machine stays in `state_gba` (see
/// the top) and the NetCore keeps a stand-in.
fn make_net_core(em: &mut Em, is_host: i32, allow_crc_mismatch: i32) {
    let gba_box = em.state_gba.take().unwrap();
    let nc = gba::new_net_core(
        gba_box,
        if is_host != 0 { 0 } else { 1 },
        em.cur_rom_crc,
        allow_crc_mismatch == 0,
        gba::NETLINK_LEAD_RAF,
        gba::NETLINK_LEAD,
        em.spec_enabled,
        true,
    );
    em.state_net = Some(nc);
    let nc = em.state_net.as_mut().unwrap();
    let mut stand_in: Box<Gba> = Box::default();
    core::mem::swap(&mut nc.gba, &mut stand_in);
    em.state_gba = Some(stand_in);
}

pub fn netlink_init(em: &mut Em, rom_path: &str, is_host: i32, allow_crc_mismatch: i32) -> i32 {
    init_from_emscripten(em, rom_path); // also tears down any previous session
    if em.state_kind != ekGBA {
        return 0;
    }
    em.rewind_history = None; // rewinding one side would desync the pair
    make_net_core(em, is_host, allow_crc_mismatch);
    net_collect(em);
    reset_frame_count();
    1
}

pub fn gba_awaiting_link(em: &mut Em) -> i32 {
    if em.state_net.is_some() || em.state_kind != ekGBA || em.state_gba.is_none() {
        return 0;
    }
    if gba::sio_mode(em.state_gba.as_mut().unwrap()) == gba::smMulti { 1 } else { 0 }
}

pub fn netlink_attach(em: &mut Em, is_host: i32, allow_crc_mismatch: i32) -> i32 {
    if em.state_kind != ekGBA || em.state_gba.is_none() || em.state_net.is_some() {
        return 0;
    }
    if !em.cur_rom_crc_valid {
        return 0;
    }
    em.rewind_history = None; // rewinding one side would desync the pair
    make_net_core(em, is_host, allow_crc_mismatch);
    net_call(em, |nc| gba::rebaseline(nc));
    // A multi-mode transfer started under the no-cable driver is stuck busy
    // with no completion scheduled; clear it so the game's retry goes through
    // the remote driver. No data is latched.
    let g = em.state_gba.as_mut().unwrap();
    if (g.serial.siocnt & 0x0080u16) != 0 {
        g.serial.siocnt = g.serial.siocnt & !0x0080u16;
    }
    net_collect(em);
    1
}

pub fn netlink_exit(em: &mut Em) {
    if em.state_net.is_none() {
        return;
    }
    net_call(em, |nc| gba::send_bye(nc, LINK_BYE_SHUTDOWN));
    net_collect(em);
    // PORT: Nim drops stateNet, then swaps the driver; the RemoteSioDriver's
    // detach still reaches the NetCore through its ref. Here the NetCore is
    // on board for the swap, then dropped.
    if em.state_gba.is_some() {
        net_call(em, |nc| {
            gba::run_net_core(nc, |g| gba::set_sio_driver(g, gba::SioDriver { kind: gba::SioDriverKind::Null }))
        });
    }
    drop_net(em);
    if let Some(g) = em.state_gba.as_mut() {
        gba::write_save(g);
    }
    em.rewind_history = if em.rewind_enabled { Some(new_rewind_cap(em.rewind_cap_bytes)) } else { None };
}

/// PORT: `data` is None for a nil pointer or len <= 0.
pub fn netlink_feed(em: &mut Em, data: Option<&[u8]>) -> i32 {
    if em.state_net.is_none() {
        return 0;
    }
    let Some(data) = data else { return 0 };
    match net_call(em, |nc| gba::feed_net_core(nc, data)) {
        Ok(()) => {
            net_collect(em);
            1
        }
        Err(e) => {
            em.net_error_msg = e.msg;
            0
        }
    }
}

/// PORT: `buf` is None for a nil pointer or cap <= 0.
pub fn netlink_drain(em: &mut Em, buf: Option<&mut [u8]>) -> i32 {
    net_collect(em);
    let Some(buf) = buf else { return 0 };
    if em.net_out.len() == 0 {
        return 0;
    }
    let n = core::cmp::min(em.net_out.len(), buf.len());
    buf[..n].copy_from_slice(&em.net_out[..n]);
    if n == em.net_out.len() {
        em.net_out.truncate(0);
    } else {
        em.net_out.drain(0..n);
    }
    n as i32
}

pub fn netlink_tick(em: &mut Em) -> i32 {
    if em.state_net.is_none() {
        return 4;
    }
    if em.net_error_msg.len() > 0 {
        return 3;
    }
    if em.state_net.as_ref().unwrap().hello == gba::hsFailed {
        em.net_error_msg = em.state_net.as_ref().unwrap().hello_error.clone();
        return 3;
    }
    let mut r = net_call(em, |nc| gba::try_advance(nc));
    while r == gba::naProgress {
        r = net_call(em, |nc| gba::try_advance(nc));
    }
    net_collect(em);
    match r {
        gba::naHello => 0,
        gba::naStalled => 2,
        gba::naFrame => {
            inc_frame_count();
            prepare_game_frame(em, FbSrc::GbaFb, GBA_W * GBA_H);
            1
        }
        gba::naProgress => 1, // unreachable: the loop above only exits on the other results
    }
}

pub fn netlink_stalled(em: &mut Em) -> i32 {
    if em.state_net.is_some() && em.state_net.as_ref().unwrap().stalled { 1 } else { 0 }
}

pub fn netlink_peer_done(em: &mut Em) -> i32 {
    if em.state_net.is_some() && em.state_net.as_ref().unwrap().peer_done { 1 } else { 0 }
}

pub fn netlink_crc_mismatch(em: &mut Em) -> i32 {
    if em.state_net.is_some() && em.state_net.as_ref().unwrap().crc_mismatch { 1 } else { 0 }
}

pub fn netlink_error_msg(em: &mut Em) -> *const c_void {
    let msg = em.net_error_msg.clone();
    c_string(&mut em.net_error_c, &msg)
}

pub fn netlink_debug(em: &mut Em) -> *const c_void {
    let s = if em.state_net.is_some() { net_call(em, |nc| gba::debug_state(nc)) } else { "no session".to_string() };
    c_string(&mut em.net_debug_str, &s)
}

pub fn wasm_ew16(em: &mut Em, offset: i32) -> i32 {
    let Some(g) = em.state_gba.as_ref() else { return 0 };
    if offset < 0 || offset as isize + 1 >= g.bus.wram_board.len() as isize {
        return 0;
    }
    let o = offset as usize;
    ((g.bus.wram_board[o] as u16) | ((g.bus.wram_board[o + 1] as u16) << 8)) as i32
}

/// The module's top-level statement, run by `main`.
pub fn module_init(em: &mut Em) {
    let c = em.color_correct;
    build_color_luts(em, c);
}
