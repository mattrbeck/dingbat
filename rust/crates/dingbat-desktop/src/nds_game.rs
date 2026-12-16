//! A DS game on the desktop (Settings > General > Advanced > DS beta): the
//! windowless parts, so desktop_nds_test builds them headless. Follows the
//! web (dingbat-em-nds) and iOS (dingbat-ios) front ends; docs/nds/desktop.md.
//!
//! - optional BIOS / firmware dumps; HLE BIOS and built-in firmware without;
//! - the cart's save chip in `<rom>.sav` beside the ROM;
//! - the firmware flash (name, birthday, language, Wi-Fi) kept once per
//!   computer in the config folder, shared by every DS game;
//! - sound queued to the audio queue (not under test_harness: no SDL there);
//! - save states in the desktop's slot files; HD 3D screens.
#![forbid(unsafe_code)]

use crate::game_load::paths::{change_file_ext, extract_filename, file_exists, parent_dir};
use dingbat_core::common::atomicfile::{write_file_atomic, write_save_file};
#[cfg(not(feature = "test_harness"))]
use dingbat_core::common::audio_out::{SampleFormat, audio_clear, audio_open, audio_put_f32, audio_queued, audio_wait};
use dingbat_core::common::input::{DsInput, Input};
use dingbat_core::common::serialize::{
    StateRejectKind, last_state_error, pack_state, set_last_state_error, set_last_state_reject_kind,
};
use dingbat_core::nds::NdsButton::{self, *};
use dingbat_core::nds::{Nds, host, nds, savestate};

pub const NDS_W: isize = 256; // the picture: top screen over bottom
pub const NDS_SCREEN_H: isize = 192;
pub const NDS_H: isize = 2 * NDS_SCREEN_H;
pub const NDS_FRAME_CYCLES: isize = dingbat_core::nds::sched::FRAME_CYCLES as isize; // master cycles a frame (59.8261 Hz)
pub const NDS_MASTER_HZ: isize = dingbat_core::nds::sched::MASTER_HZ as isize;
/// Frames between battery writes while the game keeps writing its chip
/// (a GB/GBA battery is written every frame; a DS save is up to 8 MB)
const NDS_SAVE_EVERY: isize = 60;

/// Where the dumps and the flash are: "" = none (HLE BIOS, built-in
/// firmware; a flash with nowhere to go lasts until the game closes).
#[derive(Clone, Default, Debug)]
pub struct NdsPaths {
    pub bios9: String,
    pub bios7: String,
    pub firmware: String,
    pub flash: String,
}

#[derive(Clone)]
pub struct NdsGame {
    pub core: Box<Nds>,
    pub rom_path: String,
    pub save_path: String, // the cart's battery file
    flash_path: String,
    fw_base: Vec<u8>,     // the firmware base the flash is written on
    pub lid_closed: bool, // the hinge as the player set it
    pub stylus: bool,     // a touch is down (it started on the bottom screen)
    pub sync: bool,       // paced by audio; false = Fast Forward
    pub turbo: bool,      // 2x Speed
    // The cart's save, as the GB cart and GBA storage report theirs
    // (persist.rs BatteryNotice)
    pub save_error: String,
    pub save_error_new: bool,
    frames_unsaved: isize,
    sound: host::SoundOut,
}

/// `game` set, or None and `error` says why (game_load.rs BuiltCore)
#[derive(Default)]
pub struct BuiltNds {
    pub game: Option<NdsGame>,
    pub error: String,
    pub detail: String,
}

/// A file's bytes; empty for "" or a missing file.
fn read_bytes(path: &str) -> Vec<u8> {
    if path.len() == 0 || !file_exists(path) {
        return Vec::new();
    }
    match std::fs::read(path) {
        Ok(v) => v,
        Err(_) => Vec::new(),
    }
}

pub use dingbat_core::nds::host::is_nds_file;

// ──────────────────────────── Loading, saving ────────────────────────────

/// Builds a DS on `rom_path` without touching the running game; `error`
/// says why on failure. The chip starts from `<rom>.sav` (set_data rules,
/// docs/nds/saves.md); the lid starts open.
pub fn build_nds(rom_path: &str, paths: &NdsPaths) -> BuiltNds {
    let name = extract_filename(rom_path);
    let rom = read_bytes(rom_path);
    if !host::looks_like_nds_rom(&rom) {
        return BuiltNds {
            error: format!("{name} isn't a DS ROM."),
            detail: "no DS header (the logo or header CRC)".to_string(),
            ..Default::default()
        };
    }
    let dump = read_bytes(&paths.firmware);
    let base = host::fw_base_of(&dump);
    let firmware = host::firmware_for(&read_bytes(&paths.flash), dump, &base);
    let core = nds::new_nds(
        rom,
        read_bytes(&paths.bios9),
        read_bytes(&paths.bios7),
        firmware,
        false,
        dingbat_core::nds::NdsBoot::Direct,
    );
    let mut g = NdsGame {
        core,
        rom_path: rom_path.to_string(),
        save_path: change_file_ext(rom_path, "sav"),
        flash_path: paths.flash.clone(),
        fw_base: base,
        lid_closed: false,
        stylus: false,
        sync: true,
        turbo: false,
        save_error: String::new(),
        save_error_new: false,
        frames_unsaved: 0,
        sound: host::SoundOut::default(),
    };
    let save = read_bytes(&g.save_path);
    if save.len() > 0 {
        g.core.cart.backup.set_data(save);
    }
    g.core.set_lid(false);
    BuiltNds { game: Some(g), ..Default::default() }
}

/// Writes the battery file and the flash if dirty. A failed write stays
/// dirty for the next flush; returns its reason ("" when none failed).
pub fn flush(g: &mut NdsGame) -> String {
    let mut result = String::new();
    g.frames_unsaved = 0;
    if g.core.cart.backup.dirty && g.core.cart.backup.data.len() > 0 {
        match write_save_file(&g.save_path, &g.core.cart.backup.data, true) {
            Ok(()) => {
                g.core.cart.backup.dirty = false;
                g.save_error = String::new();
            }
            Err(e) => {
                if g.save_error.len() == 0 {
                    g.save_error_new = true;
                }
                g.save_error = e.to_string();
                result = e.to_string();
            }
        }
    }
    if g.core.spi.firmware_dirty && g.flash_path.len() > 0 {
        let record = host::flash_record(&g.core.spi.firmware, &g.fw_base);
        let written = std::fs::create_dir_all(parent_dir(&g.flash_path))
            .and_then(|()| write_file_atomic(&g.flash_path, &record, true));
        match written {
            Ok(()) => g.core.spi.firmware_dirty = false,
            Err(e) => eprintln!("DS: could not keep the firmware settings: {}", e),
        }
    }
    result
}

/// Once a frame: flushes NDS_SAVE_EVERY frames after the cart save or
/// firmware goes dirty.
pub fn after_frame(g: &mut NdsGame) {
    if g.core.cart.backup.dirty || g.core.spi.firmware_dirty {
        g.frames_unsaved += 1;
        if g.frames_unsaved >= NDS_SAVE_EVERY {
            let _ = flush(g);
        }
    }
}

const NDS_BUTTON_OF: [NdsButton; Input::COUNT] = [nbUp, nbDown, nbLeft, nbRight, nbA, nbB, nbSelect, nbStart, nbL, nbR];
const NDS_EXTRA_OF: [NdsButton; DsInput::COUNT] = [nbX, nbY];

/// A GB/GBA input (bound as the player has them) on the DS's own button.
pub fn press(g: &mut NdsGame, inp: Input, pressed: bool) {
    g.core.set_button(NDS_BUTTON_OF[inp.ord() as usize], pressed);
}

pub fn press_ds_input(g: &mut NdsGame, inp: DsInput, pressed: bool) {
    g.core.set_button(NDS_EXTRA_OF[inp.ord() as usize], pressed);
}

/// `touch_point`'s result.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct TouchPoint {
    pub x: isize,
    pub y: isize,
    pub bottom: bool,
}

/// A window point (top-left origin) to bottom-screen pixels via the
/// letterboxed `view` (x, y from the top, w, h). `bottom`: the point is on
/// the bottom screen; x, y are clamped to it either way (stylus dragged off).
pub fn touch_point(mx: isize, my: isize, view: (isize, isize, isize, isize)) -> TouchPoint {
    let (vx, vy, vw, vh) = view;
    if vw <= 0 || vh <= 0 {
        return TouchPoint { x: 0, y: 0, bottom: false };
    }
    let px = (mx - vx) * NDS_W / vw;
    let py = (my - vy) * NDS_H / vh;
    let mut result = TouchPoint::default();
    result.bottom = mx >= vx && mx < vx + vw && py >= NDS_SCREEN_H && py < NDS_H;
    result.x = px.clamp(0, NDS_W - 1);
    result.y = (py - NDS_SCREEN_H).clamp(0, NDS_SCREEN_H - 1);
    result
}

/// The stylus on the bottom screen; no touch lands while the lid is shut.
pub fn set_touch(g: &mut NdsGame, x: isize, y: isize, down: bool) {
    g.stylus = down && !g.lid_closed;
    let s = g.stylus;
    g.core.set_touch(x, y, s);
}

/// The stylus comes up where it was.
pub fn lift_stylus(g: &mut NdsGame) {
    g.stylus = false;
    let (x, y) = (g.core.input.touch_x, g.core.input.touch_y);
    g.core.set_touch(x, y, false);
}

/// Close or open the hinge (opening raises the ARM7's lid IRQ; a game
/// typically sleeps while it is shut).
pub fn set_lid(g: &mut NdsGame, closed: bool) {
    g.lid_closed = closed;
    if closed {
        set_touch(g, 0, 0, false);
    }
    g.core.set_lid(closed);
}

/// What the desktop names this game's slot files by (persist.rs).
pub fn state_identity(g: &mut NdsGame) -> u32 {
    savestate::rom_identity(&g.core.cart.rom)
}

/// A slot file with both screens' thumbnail. Fails when the game switched
/// the DS off (the web's rule).
pub fn save_state_file(g: &mut NdsGame, path: &str) -> bool {
    set_last_state_error("");
    if g.core.powered_off() {
        set_last_state_error("the game switched the DS off");
        return false;
    }
    let r: std::io::Result<()> = (|| {
        std::fs::create_dir_all(parent_dir(path))?;
        write_file_atomic(path, &pack_state(&g.core.state_bytes(true)), true)
    })();
    match r {
        Ok(()) => true,
        Err(e) => {
            set_last_state_error(&e.to_string());
            eprintln!("Save state failed: {}", e);
            false
        }
    }
}

/// A slot file; on failure the machine is untouched (`last_state_reject_kind`
/// says why). The lid stays where the player has it, not the state's.
pub fn load_state_file(g: &mut NdsGame, path: &str) -> bool {
    set_last_state_error("");
    set_last_state_reject_kind(StateRejectKind::None);
    if !file_exists(path) {
        set_last_state_reject_kind(StateRejectKind::NoFile);
        set_last_state_error(&("no file at ".to_string() + path));
        return false;
    }
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            set_last_state_reject_kind(StateRejectKind::NoFile);
            set_last_state_error(&e.to_string());
            return false;
        }
    };
    let result = g.core.load_state_bytes(&data);
    if result {
        let lid = g.lid_closed;
        g.core.set_lid(lid);
        if !g.stylus && g.core.input.touching {
            let (x, y) = (g.core.input.touch_x, g.core.input.touch_y);
            g.core.set_touch(x, y, false);
        }
        g.core.spu.clear_samples();
    } else {
        eprintln!("Load state failed: {}", last_state_error());
    }
    result
}

/// A state image (plain or packed) made for this game; never raises.
pub fn state_is_for(g: &mut NdsGame, data: &[u8]) -> bool {
    g.core.state_is_for(data)
}

/// The game shut the DS down: both screens black, no sound, no states.
pub fn powered_off(g: &mut NdsGame) -> bool {
    g.core.powered_off()
}

/// Asleep (the lid shut, or the game's own sleep) or switched off.
pub fn asleep(g: &mut NdsGame) -> bool {
    g.core.asleep()
}

/// A rewind ring's snapshot: aligned, so deltas between two line up.
pub fn rewind_payload(g: &mut NdsGame) -> Vec<u8> {
    g.core.state_payload(true)
}

/// A snapshot this game took for the ring; the lid is then where the
/// snapshot had it.
pub fn rewind_apply(g: &mut NdsGame, snap: &[u8]) -> bool {
    let result = g.core.load_own_payload(snap, true);
    g.lid_closed = g.core.input.lid_closed;
    g.stylus = false;
    if g.core.input.touching {
        let (x, y) = (g.core.input.touch_x, g.core.input.touch_y);
        g.core.set_touch(x, y, false);
    }
    result
}

// ──────────────────────────── The screens ────────────────────────────
// HD 3D (Settings > Video > 3D resolution, docs/nds/hd3d.md): at 2..4 the
// core also draws both screens at that multiple of 256x192, 3D at that
// resolution, and those are shown. Display only: 1x screens, machine and
// states are unchanged; window and touch screen keep to the 1x picture.

pub fn hd_scale(g: &mut NdsGame) -> isize {
    g.core.hd_scale()
}

/// 1 = off, 2..4; no-op when unchanged (the presenter calls every frame).
/// Gpu.hd_restart shows the 1x screens scaled up until the next frame, so a
/// paused game shows its picture, not black. The core keeps the scale
/// through loads and rewinds; a reboot is a new core, set again by the
/// frontend.
pub fn set_hd(g: &mut NdsGame, scale: isize) {
    let k = scale.clamp(1, 4);
    if k == g.core.hd_scale() {
        return;
    }
    g.core.set_hd_scale(k);
    g.core.hd_restart();
}

/// The picture shown, top screen above bottom: 256x384, or 256k x 384k
/// with HD 3D at k (the presenter's texture).
pub fn screen_size(g: &mut NdsGame) -> (isize, isize) {
    let k = g.core.hd_scale();
    (NDS_W * k, NDS_H * k)
}

/// The top screen as shown (screen_size's width, half its height).
pub fn top_screen(g: &NdsGame) -> &[u16] {
    if g.core.gpu.hd > 1 { &g.core.gpu.hd_top } else { &g.core.gpu.top }
}

pub fn bottom_screen(g: &NdsGame) -> &[u16] {
    if g.core.gpu.hd > 1 { &g.core.gpu.hd_bottom } else { &g.core.gpu.bottom }
}

/// Both screens as one BGR555 picture, top above bottom: 256x384, or with
/// `hd` the picture shown (screen_size).
pub fn compose(g: &mut NdsGame, dst: &mut Vec<u16>, hd: bool) {
    let (w, h) = if hd { screen_size(g) } else { (NDS_W, NDS_H) };
    let screen = (w * (h / 2)) as usize;
    if dst.len() as isize != w * h {
        dst.resize((w * h) as usize, 0);
    }
    let (t, b) = if hd { (top_screen(g), bottom_screen(g)) } else { (&g.core.gpu.top[..], &g.core.gpu.bottom[..]) };
    dst[0..screen].copy_from_slice(&t[0..screen]);
    dst[screen..2 * screen].copy_from_slice(&b[0..screen]);
}

// ──────────────────────────── Sound ────────────────────────────
// The SPU's interleaved float32 stereo at 33513982 / 1024 Hz (io/spu.rs),
// queued each frame to common/audio_out.rs, which each core opens for
// itself, at the DS rate rounded to a whole Hz. Pacing is the GB APU's, in
// sample frames: ahead past 512 queued, blocking backstop past 4096.

pub const NDS_AUDIO_RATE: isize = host::AUDIO_RATE;

/// Take the audio queue at the DS rate. Call only once the game takes
/// over: a core built and then rejected must not have taken it.
pub fn open_audio(_g: &mut NdsGame) {
    #[cfg(not(feature = "test_harness"))]
    {
        if !audio_open(SampleFormat::F32, NDS_AUDIO_RATE, true) {
            eprintln!("Warning: DS failed to open audio device");
        }
    }
}

pub fn audio_queued_bytes(_g: &mut NdsGame) -> u32 {
    #[cfg(feature = "test_harness")]
    {
        0u32
    }
    #[cfg(not(feature = "test_harness"))]
    {
        audio_queued()
    }
}

/// Synced sound buffered comfortably ahead of playback: the frontend's
/// signal to hold the next frame (the APUs' audio_ahead).
pub fn audio_ahead(g: &mut NdsGame) -> bool {
    g.sync && audio_queued_bytes(g) > host::SYNC_AHEAD_BYTES
}

/// This frame's samples to the device, after volume and 2x. Asleep or off,
/// the SPU makes nothing, so a frame of silence keeps the device clock
/// pacing frames at real speed.
pub fn queue_audio(g: &mut NdsGame, volume: isize, mute: bool, pitch_correct: bool) {
    let out = g.sound.frame(&mut g.core, volume, mute, g.turbo && g.sync, pitch_correct);
    if out.is_empty() {
        return;
    }
    #[cfg(not(feature = "test_harness"))]
    {
        if !g.sync {
            audio_clear(); // keep only the freshest, as the APUs do unsynced
        } else {
            while audio_queued() > host::SYNC_BACKSTOP_BYTES {
                audio_wait(1);
            }
        }
        audio_put_f32(out);
    }
}

/// One frame (to the next V-blank), its sound queued, the battery followed.
pub fn run_frame(g: &mut NdsGame, volume: isize, mute: bool, pitch_correct: bool) {
    g.core.run_frame();
    queue_audio(g, volume, mute, pitch_correct);
    after_frame(g);
}
