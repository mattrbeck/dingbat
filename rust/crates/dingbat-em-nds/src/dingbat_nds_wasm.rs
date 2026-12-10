//! Port of `src/dingbat_nds_wasm.nim`: the DS core's WebAssembly entry, the
//! logic behind every export. Safe Rust only; `lib.rs` is the C boundary.
//!
//! Loading a game: nds_rom_alloc(len) returns a buffer inside the core, the
//! page writes the ROM there once, then nds_boot(...) builds the core on it
//! (moved, not copied: a 128 MB ROM must not exist twice in the heap).
//!
//! PORT: the Nim module's `var`s are the fields of `Ds` (one thread-local,
//! `with_ds`). An exception the Nim leaves uncaught in an export (a corrupt
//! rewind delta) is an `Err` here; the export returns its failure value.
#![forbid(unsafe_code)]
#![allow(non_snake_case)]

use std::cell::RefCell;
use std::ffi::c_void;

use dingbat_core::common::rewind::{REWIND_CAP_BYTES, Rewind};
use dingbat_core::common::serialize::{last_state_error, last_state_reject_kind, pack_state, set_last_state_error};
use dingbat_core::nds::gpu;
use dingbat_core::nds::rewinding::{
    NDS_RW_THUMB_H, NDS_RW_THUMB_W, nds_rewind_frame, nds_rewind_tick, nds_save_chip, new_nds_rewind,
};
use dingbat_core::nds::{DsCheatMem, DsCheats, HdSide, Nds, NdsButton, Slot2Kind, nbDirect};
use dingbat_core::nds::{backup, boot, cheats, nds, savestate, slot2, spu};

pub struct Ds {
    pub core: Option<Box<Nds>>,
    pub rom_buf: Vec<u8>,
    pub fb_top: Vec<u32>,
    pub fb_bottom: Vec<u32>,
    pub status: Vec<u8>,      // NUL-terminated (Nim's cstring(status))
    pub state_image: Vec<u8>, // the last nds_state_size() result
    pub last_bios9: Vec<u8>,  // what nds_reboot reuses
    pub last_bios7: Vec<u8>,
    pub last_firmware: Vec<u8>,
    pub hd_scale: isize,            // HD 3D (docs/nds/hd3d.md): kept across boots, a display setting
    pub gpu_on: bool,               // host-GPU 3D export (docs/nds/gpu3d.md): kept across boots
    pub gpu_skip: bool,             // ...and its skip of the CPU's 3D where the machine reads none
    pub gpu_handback: bool,         // ...and its handback of frames the CPU draws whole (at 1x)
    pub screens_replaced_at: isize, // the export's frame count when the screens were last replaced
    // Run-ahead's screens (nds_runahead): shown instead of the machine's own
    // until the next frame runs.
    pub ahead_top: Vec<u16>,
    pub ahead_bottom: Vec<u16>,
    pub ahead_hd_top: Vec<u16>,
    pub ahead_hd_bottom: Vec<u16>,
    pub ahead_valid: bool,
    pub synth_fw: Vec<u8>,
    pub cheat_list: Option<DsCheats>,
    pub cheat_err: Vec<u8>, // NUL-terminated
    pub rewind_wanted: bool,
    pub rewind_cap: isize,
    pub rewind_ring: Option<Rewind>,
    pub scrub_thumbs: Vec<u8>,
    pub scrub_ids: Vec<isize>,
    pub bench_payload: Vec<u8>,
    pub state_error_c: Vec<u8>, // NUL-terminated
}

impl Ds {
    fn new() -> Ds {
        Ds {
            core: None,
            rom_buf: Vec::new(),
            fb_top: Vec::new(),
            fb_bottom: Vec::new(),
            status: vec![0u8],
            state_image: Vec::new(),
            last_bios9: Vec::new(),
            last_bios7: Vec::new(),
            last_firmware: Vec::new(),
            hd_scale: 1,
            gpu_on: false,
            gpu_skip: false,
            gpu_handback: false,
            screens_replaced_at: -1,
            ahead_top: Vec::new(),
            ahead_bottom: Vec::new(),
            ahead_hd_top: Vec::new(),
            ahead_hd_bottom: Vec::new(),
            ahead_valid: false,
            synth_fw: Vec::new(),
            cheat_list: None,
            cheat_err: vec![0u8],
            rewind_wanted: false,
            rewind_cap: REWIND_CAP_BYTES,
            rewind_ring: None,
            scrub_thumbs: Vec::new(),
            scrub_ids: Vec::new(),
            bench_payload: Vec::new(),
            state_error_c: vec![0u8],
        }
    }
}

thread_local! {
    static DS: RefCell<Ds> = RefCell::new(Ds::new());
}

pub fn with_ds<R>(f: impl FnOnce(&mut Ds) -> R) -> R {
    DS.with_borrow_mut(f)
}

/// A NUL-terminated copy of `s` for JS (Nim's `cstring(s)`).
fn c_string(buf: &mut Vec<u8>, s: &str) -> *const c_void {
    buf.clear();
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
    buf.as_ptr() as *const c_void
}

fn ptr_of<T>(v: &[T]) -> *const c_void {
    if v.is_empty() { core::ptr::null() } else { v.as_ptr() as *const c_void }
}

/// `rom_alloc`: the ROM's buffer, `len` bytes, for the page to fill before
/// nds_boot. Drops the running core first: it holds the previous ROM.
/// PORT: zero-filled (Nim: newSeqUninit); the page overwrites every byte.
pub fn nds_rom_alloc(ds: &mut Ds, len: i32) -> *mut c_void {
    ds.core = None;
    ds.rom_buf = vec![0u8; core::cmp::max(0, len) as usize];
    if len > 0 { ds.rom_buf.as_mut_ptr() as *mut c_void } else { core::ptr::null_mut() }
}

fn boot_with(ds: &mut Ds, rom: Vec<u8>, save: &[u8]) {
    let mut core =
        nds::new_nds(rom, ds.last_bios9.clone(), ds.last_bios7.clone(), ds.last_firmware.clone(), false, nbDirect);
    ds.screens_replaced_at = -1;
    if ds.hd_scale > 1 {
        nds::set_hd_scale(&mut core, ds.hd_scale);
    }
    if ds.gpu_on {
        nds::set_gpu_export(&mut core, true);
    }
    if ds.gpu_skip {
        nds::set_gpu_skip(&mut core, true);
    }
    if ds.gpu_handback {
        nds::set_gpu_handback(&mut core, true);
    }
    if save.len() > 0 {
        backup::set_data(&mut core.cart.backup, save.to_vec());
    }
    ds.core = Some(core);
    rewind_reset(ds);
    cheats_follow_game(ds);
}

/// Build the core on the buffer nds_rom_alloc handed out. A BIOS/firmware
/// left out (len 0) gets the HLE BIOS / synthesized firmware. `save` is the
/// cart backup to start from (0 = detect).
pub fn nds_boot(ds: &mut Ds, b9: &[u8], b7: &[u8], fw: &[u8], save: &[u8]) -> i32 {
    if ds.rom_buf.len() == 0 {
        return 0;
    }
    ds.last_bios9 = b9.to_vec();
    ds.last_bios7 = b7.to_vec();
    ds.last_firmware = fw.to_vec();
    let rom = core::mem::take(&mut ds.rom_buf);
    boot_with(ds, rom, save);
    1
}

/// Power-cycle the running game: a fresh core on the same ROM and BIOS,
/// starting from `save`. The firmware is kept as the old core left it.
pub fn nds_reboot(ds: &mut Ds, save: &[u8]) -> i32 {
    let Some(core) = ds.core.as_mut() else { return 0 };
    if core.cart.rom.len() == 0 {
        return 0;
    }
    let rom = core::mem::take(&mut core.cart.rom);
    let fw_dirty = core.spi.firmware_dirty;
    ds.last_firmware = core::mem::take(&mut core.spi.firmware);
    ds.core = None;
    boot_with(ds, rom, save);
    ds.core.as_mut().unwrap().spi.firmware_dirty = fw_dirty;
    1
}

/// Drop the core and its ROM (a GB/GBA game takes over).
pub fn nds_unload(ds: &mut Ds) {
    ds.core = None;
    ds.rom_buf = Vec::new();
}

/// One-call load from a page-owned ROM copy (small homebrew; tests).
pub fn nds_load(ds: &mut Ds, rom: &[u8], b9: &[u8], b7: &[u8], fw: &[u8]) -> i32 {
    ds.rom_buf = rom.to_vec();
    nds_boot(ds, b9, b7, fw, &[])
}

/// One frame (to the next V-blank), the cheats after it, and a rewind
/// snapshot when one is due.
pub fn nds_run_frame(ds: &mut Ds) {
    if ds.core.is_some() {
        step_frame(ds);
    }
}

pub fn nds_frame_count(ds: &mut Ds) -> i32 {
    match &ds.core {
        None => 0,
        Some(c) => c.gpu.frame_count as i32,
    }
}

pub fn nds_powered_off(ds: &mut Ds) -> i32 {
    match ds.core.as_mut() {
        Some(c) => {
            if nds::powered_off(c) {
                1
            } else {
                0
            }
        }
        None => 0,
    }
}

// Video: each screen is 256x192 BGR555, read in place by the app's WebGL
// presenter. nds_fb_top/nds_fb_bottom convert to RGBA8888 on demand.

pub fn nds_fb555_top(ds: &mut Ds) -> *const c_void {
    match &ds.core {
        None => core::ptr::null(),
        Some(_) if ds.ahead_valid => ds.ahead_top.as_ptr() as *const c_void,
        Some(c) => c.gpu.top.as_ptr() as *const c_void,
    }
}

pub fn nds_fb555_bottom(ds: &mut Ds) -> *const c_void {
    match &ds.core {
        None => core::ptr::null(),
        Some(_) if ds.ahead_valid => ds.ahead_bottom.as_ptr() as *const c_void,
        Some(c) => c.gpu.bottom.as_ptr() as *const c_void,
    }
}

pub fn nds_set_hd(ds: &mut Ds, k: i32) {
    ds.hd_scale = (k as isize).clamp(1, 4);
    if let Some(c) = ds.core.as_mut() {
        nds::set_hd_scale(c, ds.hd_scale);
    }
}

pub fn nds_hd_scale(ds: &mut Ds) -> i32 {
    match ds.core.as_mut() {
        None => ds.hd_scale as i32,
        Some(c) => nds::hd_scale(c) as i32,
    }
}

pub fn nds_hd_fb555_top(ds: &mut Ds) -> *const c_void {
    match &ds.core {
        Some(c) if c.gpu.hd_top.len() > 0 => {
            if ds.ahead_valid && ds.ahead_hd_top.len() == c.gpu.hd_top.len() {
                ds.ahead_hd_top.as_ptr() as *const c_void
            } else {
                c.gpu.hd_top.as_ptr() as *const c_void
            }
        }
        _ => core::ptr::null(),
    }
}

pub fn nds_hd_fb555_bottom(ds: &mut Ds) -> *const c_void {
    match &ds.core {
        Some(c) if c.gpu.hd_bottom.len() > 0 => {
            if ds.ahead_valid && ds.ahead_hd_bottom.len() == c.gpu.hd_bottom.len() {
                ds.ahead_hd_bottom.as_ptr() as *const c_void
            } else {
                c.gpu.hd_bottom.as_ptr() as *const c_void
            }
        }
        _ => core::ptr::null(),
    }
}

// Host-GPU 3D (docs/nds/gpu3d.md).

pub fn nds_set_gpu(ds: &mut Ds, on: i32) {
    let was = ds.gpu_on;
    ds.gpu_on = on != 0;
    if let Some(c) = ds.core.as_mut() {
        // (turned on: no export of the frame shown yet, nds_gpu_current)
        if ds.gpu_on && !was {
            ds.screens_replaced_at = c.gpu.gpu_frames;
        }
        nds::set_gpu_export(c, ds.gpu_on);
    }
}

pub fn nds_set_gpu_skip(ds: &mut Ds, on: i32) {
    ds.gpu_skip = on != 0;
    if let Some(c) = ds.core.as_mut() {
        nds::set_gpu_skip(c, ds.gpu_skip);
    }
}

pub fn nds_set_gpu_handback(ds: &mut Ds, on: i32) {
    ds.gpu_handback = on != 0;
    if let Some(c) = ds.core.as_mut() {
        nds::set_gpu_handback(c, ds.gpu_handback);
    }
}

pub fn nds_gpu_frame_cpu(ds: &mut Ds) -> i32 {
    match &ds.core {
        Some(c) if c.gpu.gpu_frame_cpu => 1,
        _ => 0,
    }
}

pub fn nds_gpu_frames(ds: &mut Ds) -> i32 {
    match &ds.core {
        Some(c) if c.gpu.gpu_on => c.gpu.gpu_frames as i32,
        _ => 0,
    }
}

pub fn nds_gpu_scene(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.gpu3d.gpu_scene))
}

pub fn nds_gpu_scene_len(ds: &mut Ds) -> i32 {
    ds.core.as_ref().map_or(0, |c| c.gpu3d.gpu_scene.len() as i32)
}

pub fn nds_gpu_late_count(ds: &mut Ds) -> i32 {
    match &ds.core {
        Some(c) if c.gpu3d.gpu_late_frame == c.gpu.gpu_frames => c.gpu3d.gpu_late.len() as i32,
        _ => 0,
    }
}

// PORT: the three below check the core and `i` (Nim, built -d:danger,
// reads whatever is there); out of range answers nil / 0.
pub fn nds_gpu_late(ds: &mut Ds, i: i32) -> *const c_void {
    match ds.core.as_ref().and_then(|c| c.gpu3d.gpu_late.get(i as usize)) {
        Some(v) => v.as_ptr() as *const c_void,
        None => core::ptr::null(),
    }
}

pub fn nds_gpu_late_len(ds: &mut Ds, i: i32) -> i32 {
    ds.core.as_ref().and_then(|c| c.gpu3d.gpu_late.get(i as usize)).map_or(0, |v| v.len() as i32)
}

pub fn nds_gpu_late_line(ds: &mut Ds, i: i32) -> i32 {
    ds.core.as_ref().and_then(|c| c.gpu3d.gpu_late_line.get(i as usize)).map_or(0, |&l| l as i32)
}

pub fn nds_gpu_tex(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.gpu3d.gpu_tex))
}

pub fn nds_gpu_pal(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.gpu3d.gpu_pal))
}

pub fn nds_gpu_plane(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.gpu.gpu_plane))
}

pub fn nds_gpu_plane2(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.gpu.gpu_plane2))
}

pub fn nds_gpu_epoch() -> u32 {
    gpu::gpu_epoch.with(|c| c.get())
}

/// Per row of nds_gpu_plane (second: nds_gpu_plane2), the epoch + 1 it was
/// last written at.
pub fn nds_gpu_rows(ds: &mut Ds, second: i32) -> *const c_void {
    match &ds.core {
        None => core::ptr::null(),
        Some(c) if second != 0 => c.gpu.gpu_row2_at.as_ptr() as *const c_void,
        Some(c) => c.gpu.gpu_row_at.as_ptr() as *const c_void,
    }
}

pub fn nds_gpu_lines(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.gpu.gpu_lines))
}

pub fn nds_fb_top(ds: &mut Ds) -> *const c_void {
    ds.fb_top.resize(256 * 192, 0);
    if let Some(c) = &ds.core {
        for i in 0..256 * 192 {
            ds.fb_top[i] = nds::bgr555_to_rgba(c.gpu.top[i]);
        }
    }
    ds.fb_top.as_ptr() as *const c_void
}

pub fn nds_fb_bottom(ds: &mut Ds) -> *const c_void {
    ds.fb_bottom.resize(256 * 192, 0);
    if let Some(c) = &ds.core {
        for i in 0..256 * 192 {
            ds.fb_bottom[i] = nds::bgr555_to_rgba(c.gpu.bottom[i]);
        }
    }
    ds.fb_bottom.as_ptr() as *const c_void
}

pub fn nds_set_button(ds: &mut Ds, id: i32, pressed: i32) {
    if let Some(c) = ds.core.as_mut() {
        if let Some(b) = NdsButton::from_ord(id as isize) {
            nds::set_button(c, b, pressed != 0);
        }
    }
}

pub fn nds_set_touch(ds: &mut Ds, x: i32, y: i32, down: i32) {
    if let Some(c) = ds.core.as_mut() {
        nds::set_touch(c, x as isize, y as isize, down != 0);
    }
}

/// Close (1) or open (0) the hinge.
pub fn nds_set_lid(ds: &mut Ds, closed: i32) {
    if let Some(c) = ds.core.as_mut() {
        nds::set_lid(c, closed != 0);
    }
}

/// Queue mono int16 microphone samples at `rate` Hz (lib.rs checks the
/// pointer and n > 0).
pub fn nds_push_mic(ds: &mut Ds, samples: &[i16], rate: i32) {
    if let Some(c) = ds.core.as_mut() {
        if samples.len() > 0 && rate > 0 {
            nds::push_mic(c, samples, rate as isize);
        }
    }
}

// Audio: interleaved stereo float32 at 32728.5 Hz.

pub fn nds_audio_frames(ds: &mut Ds) -> i32 {
    ds.core.as_ref().map_or(0, |c| spu::sample_count(&c.spu) as i32)
}

pub fn nds_audio_ptr(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.spu.samples))
}

pub fn nds_audio_clear(ds: &mut Ds) {
    if let Some(c) = ds.core.as_mut() {
        spu::clear_samples(&mut c.spu);
    }
}

// GBA slot: kind 0 = empty, 1 = GBA cart (rom + its .sav), 2 = Rumble Pak,
// 3 = Memory Expansion Pak.

pub fn nds_insert_slot2(ds: &mut Ds, kind: i32, rom: &[u8], save: &[u8]) -> i32 {
    let Some(c) = ds.core.as_mut() else { return 0 };
    let Some(k) = Slot2Kind::from_ord(kind as isize) else { return 0 };
    nds::insert_slot2(c, k, rom.to_vec(), save.to_vec());
    1
}

pub fn nds_slot2_save_len(ds: &mut Ds) -> i32 {
    match ds.core.as_mut() {
        None => 0,
        Some(c) => slot2::gba_cart(&mut c.slot2).map_or(0, |g| g.save.len() as i32),
    }
}

pub fn nds_slot2_save_ptr(ds: &mut Ds) -> *const c_void {
    match ds.core.as_mut() {
        None => core::ptr::null(),
        Some(c) => slot2::gba_cart(&mut c.slot2).map_or(core::ptr::null(), |g| ptr_of(&g.save)),
    }
}

pub fn nds_slot2_save_dirty(ds: &mut Ds) -> i32 {
    let Some(c) = ds.core.as_mut() else { return 0 };
    if !slot2::save_dirty(&c.slot2) {
        return 0;
    }
    slot2::set_save_dirty(&mut c.slot2, false);
    1
}

/// Slot-2 rumble strength 0..255.
pub fn nds_rumble(ds: &mut Ds) -> i32 {
    ds.core.as_mut().map_or(0, |c| nds::slot2_rumble(c) as i32)
}

// The cart's save chip.

pub fn nds_save_size(ds: &mut Ds) -> i32 {
    ds.core.as_ref().map_or(0, |c| c.cart.backup.data.len() as i32)
}

pub fn nds_save_ptr(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.cart.backup.data))
}

pub fn nds_save_dirty(ds: &mut Ds) -> i32 {
    match &ds.core {
        Some(c) if c.cart.backup.dirty => 1,
        _ => 0,
    }
}

pub fn nds_save_clean(ds: &mut Ds) {
    if let Some(c) = ds.core.as_mut() {
        c.cart.backup.dirty = false;
    }
}

// The firmware flash.

pub fn nds_firmware_len(ds: &mut Ds) -> i32 {
    ds.core.as_ref().map_or(0, |c| c.spi.firmware.len() as i32)
}

pub fn nds_firmware_ptr(ds: &mut Ds) -> *const c_void {
    ds.core.as_ref().map_or(core::ptr::null(), |c| ptr_of(&c.spi.firmware))
}

pub fn nds_firmware_dirty(ds: &mut Ds) -> i32 {
    match &ds.core {
        Some(c) if c.spi.firmware_dirty => 1,
        _ => 0,
    }
}

pub fn nds_firmware_clean(ds: &mut Ds) {
    if let Some(c) = ds.core.as_mut() {
        c.spi.firmware_dirty = false;
    }
}

/// The firmware a boot without one gets, 256 KB. Needs no core.
pub fn nds_synth_firmware(ds: &mut Ds) -> *const c_void {
    ds.synth_fw = boot::synth_firmware();
    ds.synth_fw.as_ptr() as *const c_void
}

pub fn nds_status(ds: &mut Ds) -> *const c_void {
    let Some(c) = &ds.core else { return c_string(&mut ds.status, "no ROM") };
    let s = format!("frame {}  arm9 pc {:08X}  arm7 pc {:08X}", c.gpu.frame_count, c.arm9.next_pc, c.arm7.next_pc);
    c_string(&mut ds.status, &s)
}

// Save states (nds/savestate.nim).

pub fn nds_state_size(ds: &mut Ds, thumbnail: i32) -> i32 {
    ds.state_image = match ds.core.as_mut() {
        None => Vec::new(),
        Some(c) => pack_state(&savestate::state_bytes(c, thumbnail != 0)),
    };
    ds.state_image.len() as i32
}

pub fn nds_state_plain_size(ds: &mut Ds) -> i32 {
    ds.state_image = match ds.core.as_mut() {
        None => Vec::new(),
        Some(c) => savestate::state_bytes(c, false),
    };
    ds.state_image.len() as i32
}

pub fn nds_state_data(ds: &mut Ds) -> *const c_void {
    ptr_of(&ds.state_image)
}

/// The screens were replaced by something other than a frame (state load,
/// rewind pop or commit).
fn screens_replaced(ds: &mut Ds) {
    if let Some(c) = &ds.core {
        ds.screens_replaced_at = c.gpu.gpu_frames;
    }
}

pub fn nds_gpu_current(ds: &mut Ds) -> i32 {
    match &ds.core {
        Some(c) if c.gpu.gpu_on && c.gpu.gpu_frames > 0 && c.gpu.gpu_frames != ds.screens_replaced_at => 1,
        _ => 0,
    }
}

/// The 1x screens as shown (BGR555 bytes, 256x192 each) into the core's.
/// PORT: lib.rs hands both as bytes (`None` for nil).
pub fn nds_put_screens(ds: &mut Ds, top: Option<&[u8]>, bottom: Option<&[u8]>) {
    let (Some(c), Some(top), Some(bottom)) = (ds.core.as_mut(), top, bottom) else { return };
    for (d, s) in c.gpu.top[..256 * 192].iter_mut().zip(top.chunks_exact(2)) {
        *d = u16::from_le_bytes([s[0], s[1]]);
    }
    for (d, s) in c.gpu.bottom[..256 * 192].iter_mut().zip(bottom.chunks_exact(2)) {
        *d = u16::from_le_bytes([s[0], s[1]]);
    }
}

/// Apply a state (packed or plain). `data` is None for nil or len <= 0.
pub fn nds_state_load_keep(ds: &mut Ds, data: Option<&[u8]>, keep_rewind: i32) -> i32 {
    set_last_state_error("");
    let (Some(c), Some(image)) = (ds.core.as_mut(), data) else { return 0 };
    if savestate::load_state_bytes(c, image) {
        screens_replaced(ds);
        // Rewinding from here must not walk into the old timeline.
        if keep_rewind == 0 {
            rewind_reset(ds);
        }
        1
    } else {
        0
    }
}

pub fn nds_state_load(ds: &mut Ds, data: Option<&[u8]>) -> i32 {
    nds_state_load_keep(ds, data, 0)
}

pub fn nds_state_error_kind() -> i32 {
    last_state_reject_kind() as i32
}

pub fn nds_state_error(ds: &mut Ds) -> *const c_void {
    c_string(&mut ds.state_error_c, &last_state_error())
}

// --- Cheats (nds/cheats.nim). The list lives here, not in the core, so
// nds_reboot keeps it.

/// Nim's `cheat_mem(n)`: the cheat engine's view of the machine.
struct CheatMem<'a>(&'a mut Nds);

impl DsCheatMem for CheatMem<'_> {
    fn read8(&mut self, a: u32) -> u32 {
        nds::cheat_read::<8>(self.0, a)
    }
    fn read16(&mut self, a: u32) -> u32 {
        nds::cheat_read::<16>(self.0, a)
    }
    fn read32(&mut self, a: u32) -> u32 {
        nds::cheat_read::<32>(self.0, a)
    }
    fn write8(&mut self, a: u32, v: u32) {
        nds::cheat_write::<8>(self.0, a, v)
    }
    fn write16(&mut self, a: u32, v: u32) {
        nds::cheat_write::<16>(self.0, a, v)
    }
    fn write32(&mut self, a: u32, v: u32) {
        nds::cheat_write::<32>(self.0, a, v)
    }
}

fn the_cheats(ds: &mut Ds) -> &mut DsCheats {
    ds.cheat_list.get_or_insert_with(DsCheats::default)
}

/// The CodeBreaker header check needs this game's code and header CRC.
fn cheats_follow_game(ds: &mut Ds) {
    let rom = &ds.core.as_ref().unwrap().cart.rom;
    if rom.len() >= 0x160 {
        let gamecode =
            (rom[0x0C] as u32) | ((rom[0x0D] as u32) << 8) | ((rom[0x0E] as u32) << 16) | ((rom[0x0F] as u32) << 24);
        let crc16 = (rom[0x15E] as u32) | ((rom[0x15F] as u32) << 8);
        let l = the_cheats(ds);
        l.gamecode = gamecode;
        l.crc16 = crc16;
    }
}

/// Replace the cheat list with `.cht` text: the refused cheats as
/// "name: why" lines, "" when every one parsed.
pub fn nds_load_cheats(ds: &mut Ds, text: &str) -> *const c_void {
    cheats::load(the_cheats(ds), text);
    let err = cheats::errors(ds.cheat_list.as_ref().unwrap());
    c_string(&mut ds.cheat_err, &err)
}

fn run_cheats(list: &mut Option<DsCheats>, core: &mut Nds) {
    if cheats::active(list.as_ref()) {
        cheats::run(list.as_mut(), &mut CheatMem(core));
    }
}

// --- Rewind (common/rewind.nim, nds/rewinding.nim).

fn rewind_reset(ds: &mut Ds) {
    ds.ahead_valid = false;
    ds.rewind_ring = if ds.rewind_wanted && ds.core.is_some() { Some(new_nds_rewind(ds.rewind_cap)) } else { None };
}

/// Rewind on (1) or off (0), its memory cap in bytes (0: the default).
pub fn nds_rewind_enable(ds: &mut Ds, on: i32, cap_bytes: i32) {
    ds.rewind_cap = if cap_bytes > 0 { cap_bytes as isize } else { REWIND_CAP_BYTES };
    let was = ds.rewind_wanted;
    ds.rewind_wanted = on != 0;
    if !ds.rewind_wanted {
        ds.rewind_ring = None;
    } else if !was || ds.rewind_ring.is_none() {
        rewind_reset(ds);
    }
}

/// Step back one snapshot. 1 when applied, 0 when the history is used up.
pub fn nds_rewind_pop(ds: &mut Ds) -> i32 {
    let (Some(_), Some(ring)) = (ds.core.as_ref(), ds.rewind_ring.as_mut()) else { return 0 };
    let Ok(snap) = ring.pop() else { return 0 };
    if snap.len() == 0 {
        return 0;
    }
    ds.ahead_valid = false;
    screens_replaced(ds);
    if savestate::load_own_payload(ds.core.as_mut().unwrap(), &snap, true) { 1 } else { 0 }
}

pub fn nds_rewind_depth(ds: &mut Ds) -> i32 {
    ds.rewind_ring.as_ref().map_or(0, |r| r.len() as i32)
}

pub fn nds_rewind_bytes(ds: &mut Ds) -> i32 {
    ds.rewind_ring.as_ref().map_or(0, |r| r.mem_used() as i32)
}

// --- The rewind scrubber: samples are held by snapshot ID.

pub fn nds_rewind_scrub_generate(ds: &mut Ds, max_samples: i32) -> i32 {
    ds.scrub_thumbs = Vec::new();
    ds.scrub_ids = Vec::new();
    let (Some(_), Some(ring)) = (ds.core.as_ref(), ds.rewind_ring.as_ref()) else { return 0 };
    let count = ring.thumb_count();
    if count == 0 {
        return 0;
    }
    let n = core::cmp::min(core::cmp::max(1, max_samples as isize), count);
    for s in 0..n {
        let i = if n == 1 { 0 } else { s * (count - 1) / (n - 1) };
        let t = ring.thumb_at(i);
        if t.pixels.len() == 0 {
            continue;
        }
        ds.scrub_thumbs.extend_from_slice(&t.pixels);
        ds.scrub_ids.push(ring.thumb_id(i));
    }
    ds.scrub_ids.len() as i32
}

pub fn nds_rewind_scrub_thumb_w() -> i32 {
    NDS_RW_THUMB_W as i32
}

pub fn nds_rewind_scrub_thumb_h() -> i32 {
    NDS_RW_THUMB_H as i32
}

pub fn nds_rewind_scrub_thumbs_ptr(ds: &mut Ds) -> *const c_void {
    ptr_of(&ds.scrub_thumbs)
}

pub fn nds_rewind_scrub_release(ds: &mut Ds) {
    ds.scrub_thumbs = Vec::new();
}

fn scrub_snap(ds: &mut Ds, sample: i32) -> Vec<u8> {
    if sample < 0 || sample as usize >= ds.scrub_ids.len() {
        return Vec::new();
    }
    match ds.rewind_ring.as_ref() {
        None => Vec::new(),
        Some(r) => r.snapshot_by_id(ds.scrub_ids[sample as usize]).unwrap_or_default(),
    }
}

/// Age in tenths of a second, counted in snapshots back from the newest.
pub fn nds_rewind_scrub_seconds_ago(ds: &mut Ds, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= ds.scrub_ids.len() {
        return 0;
    }
    let Some(r) = ds.rewind_ring.as_ref() else { return 0 };
    let index = r.index_of_id(ds.scrub_ids[sample as usize]);
    if index < 0 {
        return 0;
    }
    (index * r.snapshot_interval() * 10 / 60) as i32
}

/// The sample's whole .state image (packed, with its thumbnail) into the
/// nds_state_data() buffer, the live machine put back; its size.
pub fn nds_rewind_scrub_state_size(ds: &mut Ds, sample: i32) -> i32 {
    ds.state_image = Vec::new();
    let snap = scrub_snap(ds, sample);
    if snap.len() == 0 {
        return 0;
    }
    // PORT: no core (the ROM buffer was re-allocated) answers 0.
    let Some(c) = ds.core.as_mut() else { return 0 };
    let stash = savestate::state_payload(c, false);
    if savestate::load_own_payload(c, &snap, false) {
        ds.state_image = pack_state(&savestate::state_bytes(c, true));
    }
    let _ = savestate::load_own_payload(c, &stash, false);
    ds.state_image.len() as i32
}

/// 1 when committing to `sample` would change the cart's save chip.
pub fn nds_rewind_scrub_save_differs(ds: &mut Ds, sample: i32) -> i32 {
    let snap = scrub_snap(ds, sample);
    if snap.len() == 0 {
        return 0;
    }
    let Some(c) = ds.core.as_mut() else { return 0 };
    let now = nds_save_chip(c);
    if now.len() == 0 {
        return 0;
    }
    let stash = savestate::state_payload(c, false);
    let mut differs = false;
    if savestate::load_own_payload(c, &snap, false) {
        differs = nds_save_chip(c) != now;
    }
    let _ = savestate::load_own_payload(c, &stash, false);
    if differs { 1 } else { 0 }
}

/// Rewind the machine to `sample` and drop every newer snapshot.
pub fn nds_rewind_commit(ds: &mut Ds, sample: i32) -> i32 {
    if ds.core.is_none() || ds.rewind_ring.is_none() {
        return 0;
    }
    if sample < 0 || sample as usize >= ds.scrub_ids.len() {
        return 0;
    }
    let id = ds.scrub_ids[sample as usize];
    let Ok(snap) = ds.rewind_ring.as_mut().unwrap().rewind_to_id(id) else { return 0 };
    if snap.len() == 0 {
        return 0;
    }
    ds.ahead_valid = false;
    screens_replaced(ds);
    if savestate::load_own_payload(ds.core.as_mut().unwrap(), &snap, true) { 1 } else { 0 }
}

fn step_frame(ds: &mut Ds) {
    ds.ahead_valid = false;
    let core = ds.core.as_mut().unwrap();
    nds_rewind_frame(ds.rewind_ring.as_mut(), core);
    nds::run_frame(core);
    run_cheats(&mut ds.cheat_list, core);
    nds_rewind_tick(ds.rewind_ring.as_mut(), core);
}

// --- Run-ahead: snapshot, run n more frames with the same input, keep
// their screens, drop their sound and restore the snapshot.

pub fn nds_runahead(ds: &mut Ds, n: i32) -> i32 {
    ds.ahead_valid = false;
    let Some(core) = ds.core.as_mut() else { return 0 };
    if n <= 0 || nds::powered_off(core) {
        return 0;
    }
    let snap = savestate::state_payload(core, false);
    let fw_dirty = core.spi.firmware_dirty;
    // HD 3D's history (not in the snapshot) goes back too.
    let hd = core.gpu.hd > 1;
    let side = if hd { gpu::hd_side(core) } else { HdSide::default() };
    for _ in 0..n as isize {
        nds::run_frame(core);
        run_cheats(&mut ds.cheat_list, core);
    }
    ds.ahead_top.resize(256 * 192, 0);
    ds.ahead_bottom.resize(256 * 192, 0);
    ds.ahead_top.copy_from_slice(&core.gpu.top[..256 * 192]);
    ds.ahead_bottom.copy_from_slice(&core.gpu.bottom[..256 * 192]);
    if hd {
        // the look ahead's HD screens are shown; the timeline's come back
        ds.ahead_hd_top = core::mem::take(&mut core.gpu.hd_top);
        ds.ahead_hd_bottom = core::mem::take(&mut core.gpu.hd_bottom);
    }
    if !savestate::load_own_payload(core, &snap, false) {
        return 0;
    }
    if hd {
        gpu::set_hd_side(core, side);
    }
    core.spi.firmware_dirty = fw_dirty;
    ds.ahead_valid = true;
    1
}

// --- Payload timing (the page's bench).

pub fn nds_payload_take(ds: &mut Ds) -> i32 {
    let Some(c) = ds.core.as_mut() else { return 0 };
    ds.bench_payload = savestate::state_payload(c, false);
    ds.bench_payload.len() as i32
}

pub fn nds_payload_restore(ds: &mut Ds) -> i32 {
    let Some(c) = ds.core.as_mut() else { return 0 };
    if ds.bench_payload.len() == 0 {
        return 0;
    }
    if savestate::load_own_payload(c, &ds.bench_payload, false) { 1 } else { 0 }
}

pub fn nds_payload_restore_checked(ds: &mut Ds) -> i32 {
    let Some(c) = ds.core.as_mut() else { return 0 };
    if ds.bench_payload.len() == 0 {
        return 0;
    }
    if savestate::load_state_payload(c, &ds.bench_payload) { 1 } else { 0 }
}
