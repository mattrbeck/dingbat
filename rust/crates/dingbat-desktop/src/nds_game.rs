//! Port of src/dingbat/frontend/nds_game.nim.
//!
//! A DS game on the desktop (Settings > General > Advanced > DS beta): the
//! windowless parts, so tests/desktop_nds_test.nim builds them headless.
//! Follows the web (src/dingbat_nds_wasm.nim) and iOS (src/dingbat_ios.nim)
//! front ends; docs/nds/desktop.md.
//!
//! - optional BIOS / firmware dumps; HLE BIOS and built-in firmware without;
//! - the cart's save chip in `<rom>.sav` beside the ROM;
//! - the firmware flash (name, birthday, language, Wi-Fi) kept once per
//!   computer in the config folder, shared by every DS game;
//! - sound queued to the audio queue (not under test_harness: no SDL there);
//! - save states in the desktop's slot files; HD 3D screens.
#![forbid(unsafe_code)]

use crate::game_load::ROM_EXTS;
use crate::game_load::nimos::{change_file_ext, extract_filename, file_exists, parent_dir, split_file};
use dingbat_core::common::atomicfile::write_file_atomic;
#[cfg(not(feature = "test_harness"))]
use dingbat_core::common::audio_out::{audio_clear, audio_open, audio_put_f32, audio_queued, audio_wait, sfF32};
use dingbat_core::common::input::{DsInput, Input};
use dingbat_core::common::serialize::{
    last_state_error, pack_state, set_last_state_error, set_last_state_reject_kind, srkNoFile, srkNone,
};
use dingbat_core::common::timestretch::{TimeStretch, new_time_stretch};
use dingbat_core::nds::NdsButton::{self, *};
use dingbat_core::nds::{Nds, backup, boot, gpu, nds, savestate, spu};

pub const NDS_W: isize = 256; // the picture: top screen over bottom
pub const NDS_SCREEN_H: isize = 192;
pub const NDS_H: isize = 2 * NDS_SCREEN_H;
pub const NDS_FRAME_CYCLES: isize = dingbat_core::nds::sched::FRAME_CYCLES; // master cycles a frame (59.8261 Hz)
pub const NDS_MASTER_HZ: isize = dingbat_core::nds::sched::MASTER_HZ;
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
    fw_base: String,      // the firmware base the flash is written on
    pub lid_closed: bool, // the hinge as the player set it
    pub stylus: bool,     // a touch is down (it started on the bottom screen)
    pub sync: bool,       // paced by audio; false = Fast Forward
    pub turbo: bool,      // 2x Speed
    // The cart's save, as the GB cart and GBA storage report theirs
    // (persist.nim BatteryNotice)
    pub save_error: String,
    pub save_error_new: bool,
    frames_unsaved: isize,
    // Sound (queue_audio)
    out_buf: Vec<f32>,
    stretch: Option<TimeStretch>,
    stretch_on: bool,
    stretch_in: isize,
    stretch_out: isize,
    turbo_parity: bool,
}

/// `game` set, or None and `error` says why (game_load.nim BuiltCore)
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

/// GBATEK's header checks, as the web's NdsUtil.looksLikeNdsRom: the logo's
/// CRC CF56h at 15Ch, or the header CRC16 at 15Eh over 000h..15Dh.
pub fn looks_like_nds_rom(head: &[u8]) -> bool {
    if head.len() < 0x200 {
        return false;
    }
    let logo = head[0x15C] as u16 | ((head[0x15D] as u16) << 8);
    if logo == 0xCF56u16 {
        return true;
    }
    let crc = head[0x15E] as u16 | ((head[0x15F] as u16) << 8);
    crc == boot::crc16(&head[0..=0x15D], 0xFFFF)
}

/// A DS game: `.nds`, or a file of another name (not a GB/GBA one or a
/// zip) whose header passes the DS checks.
pub fn is_nds_file(path: &str) -> bool {
    let ext = split_file(path).2.to_ascii_lowercase();
    if ext == ".nds" {
        return true;
    }
    if ROM_EXTS.contains(&ext.as_str()) || ext == ".zip" || !file_exists(path) {
        return false;
    }
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut head = vec![0u8; 0x200];
    if std::io::Read::read_exact(&mut f, &mut head).is_err() {
        return false;
    }
    looks_like_nds_rom(&head)
}

// ──────────────────────────── The firmware flash ────────────────────────────
// The written flash is kept with the firmware base it was written on:
// "built-in" or the dump's signature (fnv1a32 ":" length, the web's
// saveSignature), and the next boot uses it only on that base. Over a dump:
// the written image whole. On the built-in firmware: only its user area,
// laid over this build's synth_firmware, so later fixes to the built-in
// header or wifi calibration still reach it. Record format is the iOS app's:
// image, base, base length (u32 LE), magic.

const NDS_FW_BUILTIN: &str = "built-in";
const NDS_FLASH_MAGIC: &str = "DGBNDSFW";

fn fw_base_of(dump: &[u8]) -> String {
    if dump.len() == 0 {
        return NDS_FW_BUILTIN.to_string();
    }
    let mut h = 0x811c9dc5u32;
    for &b in dump {
        h = (h ^ b as u32) * 0x01000193u32;
    }
    format!("{}:{}", h, dump.len())
}

/// [020h]*8 - 400h to + 200h: the three access points and both user
/// settings copies (3FE00h when the header says nothing usable).
fn fw_user_area(img: &[u8]) -> (isize, isize) {
    let mut u = if img.len() >= 0x22 { (img[0x20] as isize | ((img[0x21] as isize) << 8)) * 8 } else { 0 };
    if u <= 0 || u + 0x200 > img.len() as isize {
        u = 0x3FE00;
    }
    (core::cmp::max(0, u - 0x400), u + 0x200)
}

/// `base` with `written`'s user area; empty when the two place it apart.
fn fw_overlay_user(base: &[u8], written: &[u8]) -> Vec<u8> {
    let (s, e) = fw_user_area(base);
    let (ws, we) = fw_user_area(written);
    if s != ws || e != we || (written.len() as isize) < e || (base.len() as isize) < e {
        return Vec::new();
    }
    let mut result = base.to_vec();
    result[s as usize..e as usize].copy_from_slice(&written[s as usize..e as usize]);
    result
}

// PORT: the base is read as UTF-8 (lossy); fw_base_of only writes ASCII.
fn read_flash_record(path: &str) -> (Vec<u8>, String) {
    let raw = read_bytes(path);
    let m = NDS_FLASH_MAGIC.len();
    if raw.len() < m + 4 {
        return (Vec::new(), String::new());
    }
    if &raw[raw.len() - m..] != NDS_FLASH_MAGIC.as_bytes() {
        return (Vec::new(), String::new());
    }
    let lp = raw.len() - m - 4;
    let blen = raw[lp] as isize
        | ((raw[lp + 1] as isize) << 8)
        | ((raw[lp + 2] as isize) << 16)
        | ((raw[lp + 3] as isize) << 24);
    if blen < 0 || blen > lp as isize {
        return (Vec::new(), String::new());
    }
    let base = String::from_utf8_lossy(&raw[lp - blen as usize..lp]).into_owned();
    let data = raw[0..lp - blen as usize].to_vec();
    (data, base)
}

fn write_flash_record(path: &str, data: &[u8], base: &str) -> std::io::Result<()> {
    let mut s = data.to_vec();
    s.extend_from_slice(base.as_bytes());
    let n = base.len() as u32;
    for i in 0..4 {
        s.push(((n >> (8 * i)) & 0xFF) as u8);
    }
    s.extend_from_slice(NDS_FLASH_MAGIC.as_bytes());
    std::fs::create_dir_all(parent_dir(path))?;
    write_file_atomic(path, &s, true)
}

/// The firmware the next boot gets: the written record on this base, else
/// the dump, else empty (the core synthesizes one).
fn firmware_for(flash_path: &str, dump: Vec<u8>, base: &str) -> Vec<u8> {
    let rec = read_flash_record(flash_path);
    if rec.1 != base || rec.0.len() == 0 {
        return dump;
    }
    if dump.len() > 0 {
        return rec.0;
    }
    let laid = fw_overlay_user(&boot::synth_firmware(), &rec.0);
    if laid.len() > 0 { laid } else { rec.0 }
}

// ──────────────────────────── Loading, saving ────────────────────────────

/// Builds a DS on `rom_path` without touching the running game; `error`
/// says why on failure. The chip starts from `<rom>.sav` (set_data rules,
/// docs/nds/saves.md); the lid starts open.
// PORT: nothing here returns an error in Rust (Nim's try covered raising
// reads), so there is no "Couldn't load" branch.
pub fn build_nds(rom_path: &str, paths: &NdsPaths) -> BuiltNds {
    let name = extract_filename(rom_path);
    let rom = read_bytes(rom_path);
    if !looks_like_nds_rom(&rom) {
        return BuiltNds {
            error: format!("{name} isn't a DS ROM."),
            detail: "no DS header (the logo or header CRC)".to_string(),
            ..Default::default()
        };
    }
    let dump = read_bytes(&paths.firmware);
    let base = fw_base_of(&dump);
    let firmware = firmware_for(&paths.flash, dump, &base);
    let core = nds::new_nds(
        rom,
        read_bytes(&paths.bios9),
        read_bytes(&paths.bios7),
        firmware,
        false,
        dingbat_core::nds::nbDirect,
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
        out_buf: Vec::new(),
        stretch: None,
        stretch_on: false,
        stretch_in: 0,
        stretch_out: 0,
        turbo_parity: false,
    };
    let save = read_bytes(&g.save_path);
    if save.len() > 0 {
        backup::set_data(&mut g.core.cart.backup, save);
    }
    nds::set_lid(&mut g.core, false);
    BuiltNds { game: Some(g), ..Default::default() }
}

/// Writes the battery file and the flash if dirty. A failed write stays
/// dirty for the next flush; returns its reason ("" when none failed).
// PORT: Nim's `g == nil or g.core == nil` is the caller's Option.
pub fn flush(g: &mut NdsGame) -> String {
    let mut result = String::new();
    g.frames_unsaved = 0;
    if g.core.cart.backup.dirty && g.core.cart.backup.data.len() > 0 {
        match write_file_atomic(&g.save_path, &g.core.cart.backup.data, true) {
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
        match write_flash_record(&g.flash_path, &g.core.spi.firmware, &g.fw_base) {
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
    nds::set_button(&mut g.core, NDS_BUTTON_OF[inp.ord() as usize], pressed);
}

pub fn press_ds_input(g: &mut NdsGame, inp: DsInput, pressed: bool) {
    nds::set_button(&mut g.core, NDS_EXTRA_OF[inp.ord() as usize], pressed);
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
    nds::set_touch(&mut g.core, x, y, s);
}

/// The stylus comes up where it was.
pub fn lift_stylus(g: &mut NdsGame) {
    g.stylus = false;
    let (x, y) = (g.core.input.touch_x, g.core.input.touch_y);
    nds::set_touch(&mut g.core, x, y, false);
}

/// Close or open the hinge (opening raises the ARM7's lid IRQ; a game
/// typically sleeps while it is shut).
pub fn set_lid(g: &mut NdsGame, closed: bool) {
    g.lid_closed = closed;
    if closed {
        set_touch(g, 0, 0, false);
    }
    nds::set_lid(&mut g.core, closed);
}

/// What the desktop names this game's slot files by (persist.nim).
pub fn state_identity(g: &mut NdsGame) -> u32 {
    savestate::rom_identity(&g.core.cart.rom)
}

/// A slot file with both screens' thumbnail. Fails when the game switched
/// the DS off (the web's rule).
pub fn save_state_file(g: &mut NdsGame, path: &str) -> bool {
    set_last_state_error("");
    if nds::powered_off(&mut g.core) {
        set_last_state_error("the game switched the DS off");
        return false;
    }
    let r: std::io::Result<()> = (|| {
        std::fs::create_dir_all(parent_dir(path))?;
        write_file_atomic(path, &pack_state(&savestate::state_bytes(&mut g.core, true)), true)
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
    set_last_state_reject_kind(srkNone);
    if !file_exists(path) {
        set_last_state_reject_kind(srkNoFile);
        set_last_state_error(&("no file at ".to_string() + path));
        return false;
    }
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            set_last_state_reject_kind(srkNoFile);
            set_last_state_error(&e.to_string());
            return false;
        }
    };
    let result = savestate::load_state_bytes(&mut g.core, &data);
    if result {
        let lid = g.lid_closed;
        nds::set_lid(&mut g.core, lid);
        if !g.stylus && g.core.input.touching {
            let (x, y) = (g.core.input.touch_x, g.core.input.touch_y);
            nds::set_touch(&mut g.core, x, y, false);
        }
        spu::clear_samples(&mut g.core.spu);
    } else {
        eprintln!("Load state failed: {}", last_state_error());
    }
    result
}

/// A state image (plain or packed) made for this game; never raises.
pub fn state_is_for(g: &mut NdsGame, data: &[u8]) -> bool {
    savestate::state_is_for(&g.core, data)
}

/// The game shut the DS down: both screens black, no sound, no states.
pub fn powered_off(g: &mut NdsGame) -> bool {
    nds::powered_off(&mut g.core)
}

/// Asleep (the lid shut, or the game's own sleep) or switched off.
pub fn asleep(g: &mut NdsGame) -> bool {
    nds::asleep(&mut g.core)
}

/// A rewind ring's snapshot: aligned, so deltas between two line up.
pub fn rewind_payload(g: &mut NdsGame) -> Vec<u8> {
    savestate::state_payload(&mut g.core, true)
}

/// A snapshot this game took for the ring; the lid is then where the
/// snapshot had it.
pub fn rewind_apply(g: &mut NdsGame, snap: &[u8]) -> bool {
    let result = savestate::load_own_payload(&mut g.core, snap, true);
    g.lid_closed = g.core.input.lid_closed;
    g.stylus = false;
    if g.core.input.touching {
        let (x, y) = (g.core.input.touch_x, g.core.input.touch_y);
        nds::set_touch(&mut g.core, x, y, false);
    }
    result
}

// ──────────────────────────── The screens ────────────────────────────
// HD 3D (Settings > Video > 3D resolution, docs/nds/hd3d.md): at 2..4 the
// core also draws both screens at that multiple of 256x192, 3D at that
// resolution, and those are shown. Display only: 1x screens, machine and
// states are unchanged; window and touch screen keep to the 1x picture.

pub fn hd_scale(g: &mut NdsGame) -> isize {
    nds::hd_scale(&mut g.core)
}

/// 1 = off, 2..4; no-op when unchanged (the presenter calls every frame).
/// Gpu.hd_restart shows the 1x screens scaled up until the next frame, so a
/// paused game shows its picture, not black. The core keeps the scale
/// through loads and rewinds; a reboot is a new core, set again by the
/// frontend.
pub fn set_hd(g: &mut NdsGame, scale: isize) {
    let k = scale.clamp(1, 4);
    if k == nds::hd_scale(&mut g.core) {
        return;
    }
    nds::set_hd_scale(&mut g.core, k);
    gpu::hd_restart(&mut g.core);
}

/// The picture shown, top screen above bottom: 256x384, or 256k x 384k
/// with HD 3D at k (the presenter's texture).
pub fn screen_size(g: &mut NdsGame) -> (isize, isize) {
    let k = nds::hd_scale(&mut g.core);
    (NDS_W * k, NDS_H * k)
}

/// The top screen as shown (screen_size's width, half its height).
// PORT: a slice of the screen in place of Nim's `ptr uint16` to its start.
pub fn top_screen(g: &NdsGame) -> &[u16] {
    if g.core.gpu.hd > 1 { &g.core.gpu.hd_top } else { &g.core.gpu.top }
}

pub fn bottom_screen(g: &NdsGame) -> &[u16] {
    if g.core.gpu.hd > 1 { &g.core.gpu.hd_bottom } else { &g.core.gpu.bottom }
}

/// Both screens as one BGR555 picture, top above bottom: 256x384, or with
/// `hd` the picture shown (screen_size).
// PORT: Nim's default `hd = false` is passed by every caller.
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
// The SPU's interleaved float32 stereo at 33513982 / 1024 Hz (io/spu.nim),
// queued each frame to common/audio_out.nim, which each core opens for
// itself, at the DS rate rounded to a whole Hz. Pacing is the GB APU's, in
// sample frames: ahead past 512 queued, blocking backstop past 4096.

pub const NDS_AUDIO_RATE: isize = (spu::SAMPLE_RATE + 0.5) as isize; // 32728 (32728.498)
const NDS_FRAME_SAMPLES: isize = NDS_FRAME_CYCLES / spu::SPU_TICK_CYCLES; // 547 a frame
const NDS_SYNC_AHEAD_BYTES: u32 = 512u32 * 8;
const NDS_SYNC_BACKSTOP_BYTES: u32 = 4096u32 * 8;

/// Take the audio queue at the DS rate. Call only once the game takes
/// over: a core built and then rejected must not have taken it.
pub fn open_audio(g: &mut NdsGame) {
    #[cfg(not(feature = "test_harness"))]
    {
        if !audio_open(sfF32, NDS_AUDIO_RATE, true) {
            eprintln!("Warning: DS failed to open audio device");
        }
    }
}

pub fn audio_queued_bytes(g: &mut NdsGame) -> u32 {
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
    g.sync && audio_queued_bytes(g) > NDS_SYNC_AHEAD_BYTES
}

/// This frame's samples to the device, after volume and 2x. Asleep or off,
/// the SPU makes nothing, so a frame of silence keeps the device clock
/// pacing frames at real speed.
pub fn queue_audio(g: &mut NdsGame, volume: isize, mute: bool, pitch_correct: bool) {
    let made = spu::sample_count(&g.core.spu);
    let n = if nds::asleep(&mut g.core) { core::cmp::max(made, NDS_FRAME_SAMPLES) } else { made };
    if n == 0 {
        return;
    }
    let silent = mute || volume <= 0;
    let vf = volume.clamp(0, 100) as f32 / 100f32;
    g.out_buf.resize((2 * n) as usize, 0.0);
    for i in 0..(2 * n) as usize {
        g.out_buf[i] = if silent || i as isize >= 2 * made {
            0f32
        } else if vf != 1f32 {
            g.core.spu.samples[i] * vf
        } else {
            g.core.spu.samples[i]
        };
    }
    spu::clear_samples(&mut g.core.spu);
    let mut frames = n;
    if g.turbo && g.sync {
        if pitch_correct && !silent {
            // WSOLA: every frame in, exactly half as many out over time.
            if !g.stretch_on {
                if g.stretch.is_none() {
                    g.stretch = Some(new_time_stretch());
                } else {
                    g.stretch.as_mut().unwrap().reset();
                }
                g.stretch_on = true;
                g.stretch_in = 0;
                g.stretch_out = 0;
            }
            let stretch = g.stretch.as_mut().unwrap();
            for i in 0..n as usize {
                stretch.push(g.out_buf[2 * i], g.out_buf[2 * i + 1]);
            }
            g.stretch_in += n;
            frames = g.stretch_in / 2 - g.stretch_out;
            for o in 0..frames as usize {
                let (l, r) = stretch.pull();
                g.out_buf[2 * o] = l;
                g.out_buf[2 * o + 1] = r;
            }
            g.stretch_out += frames;
        } else {
            // Every other frame: the octave-up 2x.
            g.stretch_on = false;
            frames = 0;
            for i in 0..n as usize {
                g.turbo_parity = !g.turbo_parity;
                if g.turbo_parity {
                    g.out_buf[2 * frames as usize] = g.out_buf[2 * i];
                    g.out_buf[2 * frames as usize + 1] = g.out_buf[2 * i + 1];
                    frames += 1;
                }
            }
        }
    } else {
        g.stretch_on = false;
    }
    if frames == 0 {
        return;
    }
    #[cfg(not(feature = "test_harness"))]
    {
        if !g.sync {
            audio_clear(); // keep only the freshest, as the APUs do unsynced
        } else {
            while audio_queued() > NDS_SYNC_BACKSTOP_BYTES {
                audio_wait(1);
            }
        }
        audio_put_f32(&g.out_buf[0..(2 * frames) as usize]);
    }
}

/// One frame (to the next V-blank), its sound queued, the battery followed.
pub fn run_frame(g: &mut NdsGame, volume: isize, mute: bool, pitch_correct: bool) {
    nds::run_frame(&mut g.core);
    queue_audio(g, volume, mute, pitch_correct);
    after_frame(g);
}
