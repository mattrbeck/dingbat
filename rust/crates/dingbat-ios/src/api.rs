//! Port of `src/dingbat_ios.nim`: everything behind the C API, in safe Rust.
//! `exports.rs` is the C boundary: each `dingbat_*` symbol there reads its
//! C arguments and calls the function of the same name here.
//!
//! PORT: the Nim module's `var`s are the fields of one `State`, kept in a
//! `thread_local!` (`with_state`): the API is single-threaded by contract
//! (the shell's main thread). Every proc takes `st: &mut State` first. The
//! audio ring the render thread drains is `audio.rs`, outside it.
//!
//! PORT: Nim's `stateGba`/`stateGb` alias a session's core while a link or
//! rollback session runs (`stateGba = rbGba.link.cores[rbLocal]`). Here the
//! session owns its cores and `Cores::gba()` / `gb()` give the live one:
//! the session's local core (rollback), player 1's (local link), else the
//! solo core. `statePrinter` is the printer inside the live GB core's serial
//! driver (`Cores::printer()`): the solo core always has one, a session's
//! core never does, exactly when Nim's ref is non-nil.
//!
//! PORT: faults. Nim catches any exception a core raises (a Defect too) and
//! faults the core. Here a core's error (a `StateError`) is a `Fault`, and a
//! panic is caught where Nim's `except Exception` is (`caught`); every
//! export runs under `exported`, so a panic anywhere else faults the core
//! too instead of unwinding into C. That takes a library built with
//! `panic = "unwind"`, as the iOS ones are (rust/tools/build-ios-core.sh);
//! built `abort`, as the workspace profiles are, a panic still aborts, and
//! the injected fault (`fault_inject_frame`) returns a `Fault` instead of
//! panicking.
//!
//! PORT: not in the Nim. Battery saves go to a writer thread (writer.rs,
//! installed by `dingbat_init`), so a frame never waits for a phone's fsync:
//! everything that reads or replaces a save file first waits for it and
//! writes its own saves in place (`settled`), and a queued write that failed
//! makes its save dirty again (`note_writes`). `dingbat_state_open` /
//! `_seal` split `dingbat_state_size` so the hash and the deflate run off
//! the display tick. (An unmerged Nim branch, ios-stalls-2, did the same in
//! C.)

#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, non_camel_case_types, clippy::all)]

use crate::audio;
use crate::writer;
use dingbat_core::common::atomicfile::{set_save_writer, write_save_file};
use dingbat_core::common::audio_out::{
    SampleFormat, audio_clear, audio_open, audio_put_f32, audio_queued, audio_set_sink, audio_wait,
};
use dingbat_core::common::cheats;
use dingbat_core::common::input::Input;
use dingbat_core::common::lcd_response::{self, LcdResponse};
use dingbat_core::common::linksync::{CORE_ID, bios_identity};
use dingbat_core::common::rewind::{
    REWIND_CAP_BYTES, REWIND_INTERVAL, REWIND_KEY_EVERY, Rewind, RewindThumb, new_rewind,
};
use dingbat_core::common::rom_exts::{GB_ROM_EXTS, ROM_EXTS};
use dingbat_core::common::serialize::{
    STATE_HEADER_SIZE, StateError, StateRejectKind, bgr555_bytes, last_state_error, last_state_reject_kind,
    pack_state, seal_state, set_last_state_error, set_last_state_reject_kind, state_unhashed,
};
use dingbat_core::common::timestretch::TimeStretch;
use dingbat_core::common::zippy;
use dingbat_core::gb::{self, Gb, GbLink, GbPrinter, GbRollbackSession};
use dingbat_core::gba::{self, Gba, Link, RollbackSession};
use dingbat_core::nds::{self, Nds, NdsButton, NdsButton::*};
use std::cell::RefCell;
use std::io::Read;
use std::sync::{Mutex, MutexGuard};

pub const GBA_W: isize = 240;
pub const GBA_H: isize = 160;
pub const GB_W: isize = 160;
pub const GB_H: isize = 144;
pub const NDS_W: isize = 256; // the composite: top screen over bottom
pub const NDS_SCREEN_H: isize = 192;
pub const NDS_H: isize = 2 * NDS_SCREEN_H;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EmuKind {
    #[default]
    ekNone,
    ekGBA,
    ekGB,
    ekNDS,
}
pub use EmuKind::*;

// Clip capture state (procs under "Retroactive clip capture").
pub const CLIP_SNAP_INTERVAL: isize = 60; // anchor + thumbnail cadence (frames)
pub const CLIP_MAX_FRAMES: isize = 60 * 60; // rolling history window (~60 s)
pub const CLIP_CAP_BYTES: isize = 24 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct ClipAnchor {
    pub frame: isize,    // canonical frame index this state is the start of
    pub packed: Vec<u8>, // zlib'd state payload
    pub thumb: Vec<u8>,  // zlib'd BGR555 thumbnail (may be empty)
    pub tw: isize,
    pub th: isize,
}

/// What a core raised (Nim: the exception's name and message).
#[derive(Clone, Debug)]
pub struct Fault {
    pub name: String,
    pub msg: String,
}

impl Fault {
    fn new(name: &str, msg: &str) -> Fault {
        Fault { name: name.to_string(), msg: msg.to_string() }
    }
}

impl From<StateError> for Fault {
    fn from(e: StateError) -> Fault {
        Fault { name: "StateError".to_string(), msg: e.msg }
    }
}

type Res<T> = Result<T, Fault>;

/// The machines (Nim: stateGba, stateGb, stateNds and the sessions' cores).
#[derive(Default)]
pub struct Cores {
    pub state_gba: Option<Box<Gba>>,
    pub state_gb: Option<Box<Gb>>,
    pub state_nds: Option<Box<Nds>>,
    // Online link (input rollback, web rollback_*): both players' cores run here
    // and only inputs cross the network. The session's local core is also the
    // live one, so the picture, audio and save exports serve it; anything
    // that would move it outside the session (frames, input, states, rewind,
    // cheats, reset) fails.
    pub rb_gba: Option<Box<RollbackSession>>,
    pub rb_gb: Option<Box<GbRollbackSession>>,
    pub rb_local: isize, // the core this player drives
    // Local 2P (web link_*): two cores of one ROM on the in-process cable. Player
    // 1's core is the live one (the game's save, the sound heard); player 2's
    // runs silent on its own battery file.
    pub lk_gba: Option<Box<Link>>,
    pub lk_gb: Option<Box<GbLink>>,
}

impl Cores {
    /// Nim `stateGba`.
    pub fn gba(&mut self) -> Option<&mut Gba> {
        if self.rb_gba.is_some() {
            let l = self.rb_local as usize;
            return self.rb_gba.as_deref_mut().map(|rb| &mut *rb.link.cores[l]);
        }
        if self.lk_gba.is_some() {
            return self.lk_gba.as_deref_mut().map(|lk| &mut *lk.cores[0]);
        }
        self.state_gba.as_deref_mut()
    }
    /// Nim `stateGb`.
    pub fn gb(&mut self) -> Option<&mut Gb> {
        if self.rb_gb.is_some() {
            let l = self.rb_local as usize;
            return self.rb_gb.as_deref_mut().map(|rb| &mut *rb.link.cores[l]);
        }
        if self.lk_gb.is_some() {
            return self.lk_gb.as_deref_mut().map(|lk| &mut *lk.cores[0]);
        }
        self.state_gb.as_deref_mut()
    }
    /// Nim `stateNds`.
    pub fn nds(&mut self) -> Option<&mut Nds> {
        self.state_nds.as_deref_mut()
    }
    /// Nim `statePrinter`: always attached on a solo GB core.
    pub fn printer(&mut self) -> Option<&mut GbPrinter> {
        printer_of(self.gb()?)
    }
    fn gba_(&mut self) -> &mut Gba {
        self.gba().expect("stateGba is nil")
    }
    fn gb_(&mut self) -> &mut Gb {
        self.gb().expect("stateGb is nil")
    }
    fn nds_(&mut self) -> &mut Nds {
        self.nds().expect("stateNds is nil")
    }
}

fn printer_of(g: &mut Gb) -> Option<&mut GbPrinter> {
    match g.serial.driver.as_deref_mut() {
        Some(gb::GbSerialDriver { kind: gb::GbSerialDriverKind::Printer(d) }) => Some(&mut d.printer),
        _ => None,
    }
}

pub const SEG_AHEAD: u16 = 0x8000u16;
pub const SEG_MAX_RUNS: isize = 200_000; // button changes; ~1.6 MB, hours of play

pub struct State {
    pub state_kind: EmuKind,
    pub cores: Cores,
    pub rom_path: String,
    pub bios_path: String,
    pub rb_bios_hle: bool, // the next link session's GBA cores on HLE, no image
    pub rewind_history: Option<Box<Rewind>>,

    pub clip_cap_bytes: isize,
    pub clip_anchors: Vec<ClipAnchor>,
    pub clip_anchor_bytes: isize,
    pub clip_inputs: Vec<u16>,    // button mask per canonical frame
    pub clip_inputs_start: isize, // absolute frame of clipInputs[0]
    pub clip_frame_index: isize,  // canonical frames since core init
    pub clip_cur_buttons: u16,    // live mask, mirrored from set_input
    pub clip_live_stash: Vec<u8>, // live state while a replay runs
    pub clip_cursor: isize,
    pub clip_end: isize,
    pub clip_replaying: bool,

    pub rb_epoch: i64, // the shared RTC clock

    // LCD color correction as BGR555 -> RGBA8888 tables, one per panel.
    pub color_lut_gba: Vec<u32>,
    pub color_lut_gbc: Vec<u32>,
    pub rgba_buffer: Vec<u32>,
    pub color_correct: bool,
    pub init_once: bool,

    // --- Options read at the next core construction (load or reset) ---
    pub opt_gba_bios_mode: i32, // 0 = HLE, 1 = real BIOS, 2 = real BIOS boot + HLE SWIs
    pub opt_gba_run_bios: bool,
    pub opt_mp2k_hle: bool,
    pub opt_fifo_interp: bool,
    pub opt_sgb: bool,
    pub opt_sgb_border: bool,
    pub opt_gb_model: i32, // 0 = from the cart header, 1 = DMG, 2 = CGB
    pub opt_silent: bool,
    pub opt_volume: i32,
    pub opt_mute: bool,
    pub chan_mutes: i32,
    pub opt_turbo: bool,
    pub opt_pitch_correct: bool,
    pub opt_fast_forward: bool,
    pub rewind_enabled: bool,
    pub rewind_cap_bytes: isize,
    /// Rings made from here on compress on a worker thread (not in the Nim).
    pub rewind_worker: bool,

    // LCD response (common/lcd_response.nim): presentation only.
    pub lcd_on: bool,
    pub lcd_resp: LcdResponse,
    /// Nim `gamePtr`: the picture to present (never read here, only handed out).
    pub game_ptr: *const u16,

    pub nds_composite: Vec<u16>,
    pub nds_hd_scale: isize,    // kept across DS boots, a display setting
    pub nds_gpu_on: bool,       // the export
    pub nds_gpu_skip: bool,     // ...and the skip of the CPU's 3D where the machine reads none
    pub nds_gpu_handback: bool, // ...and the handback of frames the CPU draws whole (at 1x)
    pub nds_hd_composite: Vec<u16>,
    pub nds_hd_k: isize, // the scale ndsHdComposite was built at
    /// The 3D rasteriser's threads (not in the Nim): 0 picks by scale
    /// (`nds_raster_policy`), else that many.
    pub nds_raster_threads: isize,
    /// Performance cores (the host's count, set by the C boundary; 0 unknown).
    pub perf_cores: isize,
    pub nds_screens_replaced_at: isize,

    pub nds_bios9_path: String, // "" = HLE / synthesized
    pub nds_bios7_path: String,
    pub nds_firmware_path: String,
    pub nds_flash_path: String, // where the console's flash is kept ("" = nowhere)
    pub nds_bios9: Vec<u8>,     // what the running game booted on (a reset reuses them)
    pub nds_bios7: Vec<u8>,
    pub nds_fw_base: Vec<u8>, // the firmware base the running core's flash was written on
    pub nds_save_path: String,
    pub nds_lid_closed: bool,

    pub nds_out: Vec<f32>,
    pub nds_stretch: Option<TimeStretch>,
    pub nds_stretch_on: bool,
    pub nds_stretch_in: isize, // frames pushed / pulled since it engaged
    pub nds_stretch_out: isize,
    pub nds_turbo_parity: bool,

    // --- Core faults ---
    pub core_fault: String,                 // "" while the core is sound, else what stopped it
    pub core_fault_frame: isize,            // canonical frame (clipFrameIndex) it stopped on; -1 on the DS
    pub core_fault_count: isize,            // faults since this game was loaded (a reset keeps it)
    pub core_fault_same: bool,              // this fault came on the frame the last one did
    pub last_fault_frame: isize,            // -1 once frame numbers stop being comparable
    pub rewind_frames: Vec<(isize, isize)>, // (rewind snapshot id, clipFrameIndex it starts)
    /// Raise an IndexDefect inside the frame that starts at this clipFrameIndex,
    /// as a core bug would: tests/ios_api_test.nim, and DEBUG app builds.
    pub fault_inject_frame: isize,

    // Session replay (a fault's bug report).
    pub seg_max_runs: isize,       // the cap in force (tests lower it)
    pub seg_payload: Vec<u8>,      // the start; "" = power-on
    pub seg_frame: isize,          // clipFrameIndex it starts
    pub seg_runs: Vec<(u16, u32)>, // (buttons or SEG_AHEAD, frames)
    pub seg_ok: bool,              // false: too long, the DS, a link session
    pub ahead_frame: bool,         // the frame being noted runs with run-ahead

    pub runahead_frame: Vec<u16>,
    pub nds_top_rgba: Vec<u32>,
    pub glow_buffer: Vec<u32>,
    pub printer_take_buf: Vec<u8>,
    pub state_image: Vec<u8>,
    pub scrub_thumbs: Vec<u8>,
    pub scrub_ids: Vec<isize>,
    pub scrub_thumb_w: isize,
    pub scrub_thumb_h: isize,
    pub cheat_err_buf: String,
    pub clip_strip_thumbs: Vec<u8>,
    pub clip_strip_ago: Vec<isize>,
    pub clip_strip_w: isize,
    pub clip_strip_h: isize,
    pub fault_runs: Vec<u8>, // the report's buttons as runs
    pub fault_frames: isize, // frames the runs cover
    pub fault_report_from: isize,
    pub fault_power_on: bool,
    pub fault_checks: String,
    pub rb_rom_paths: [String; 2],
    pub rb_dump_image: Vec<u8>,
    pub lk_rgba: Vec<u32>,
}

impl State {
    pub fn new() -> State {
        // The cores' audio_out calls go to the ring (audio_out.nim's iOS branch).
        audio_set_sink(&audio::IOS_SINK);
        State {
            state_kind: ekNone,
            cores: Cores::default(),
            rom_path: String::new(),
            bios_path: String::new(),
            rb_bios_hle: false,
            rewind_history: None,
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
            clip_replaying: false,
            rb_epoch: 0,
            color_lut_gba: vec![0u32; 0x8000],
            color_lut_gbc: vec![0u32; 0x8000],
            rgba_buffer: Vec::new(),
            color_correct: true,
            init_once: false,
            opt_gba_bios_mode: 0,
            opt_gba_run_bios: true,
            opt_mp2k_hle: false,
            opt_fifo_interp: true,
            opt_sgb: false,
            opt_sgb_border: true,
            opt_gb_model: 0,
            opt_silent: false,
            opt_volume: 100,
            opt_mute: false,
            chan_mutes: 0,
            opt_turbo: false,
            opt_pitch_correct: true,
            opt_fast_forward: false,
            rewind_enabled: true,
            rewind_cap_bytes: REWIND_CAP_BYTES,
            rewind_worker: true,
            lcd_on: false,
            lcd_resp: LcdResponse::default(),
            game_ptr: core::ptr::null(),
            nds_composite: Vec::new(),
            nds_hd_scale: 1,
            nds_gpu_on: false,
            nds_gpu_skip: false,
            nds_gpu_handback: false,
            nds_hd_composite: Vec::new(),
            nds_hd_k: 1,
            nds_raster_threads: 0,
            perf_cores: 0,
            nds_screens_replaced_at: -1,
            nds_bios9_path: String::new(),
            nds_bios7_path: String::new(),
            nds_firmware_path: String::new(),
            nds_flash_path: String::new(),
            nds_bios9: Vec::new(),
            nds_bios7: Vec::new(),
            nds_fw_base: Vec::new(),
            nds_save_path: String::new(),
            nds_lid_closed: false,
            nds_out: Vec::new(),
            nds_stretch: None,
            nds_stretch_on: false,
            nds_stretch_in: 0,
            nds_stretch_out: 0,
            nds_turbo_parity: false,
            core_fault: String::new(),
            core_fault_frame: -1,
            core_fault_count: 0,
            core_fault_same: false,
            last_fault_frame: -1,
            rewind_frames: Vec::new(),
            fault_inject_frame: -1,
            seg_max_runs: SEG_MAX_RUNS,
            seg_payload: Vec::new(),
            seg_frame: 0,
            seg_runs: Vec::new(),
            seg_ok: false,
            ahead_frame: false,
            runahead_frame: Vec::new(),
            nds_top_rgba: Vec::new(),
            glow_buffer: Vec::new(),
            printer_take_buf: Vec::new(),
            state_image: Vec::new(),
            scrub_thumbs: Vec::new(),
            scrub_ids: Vec::new(),
            scrub_thumb_w: 0,
            scrub_thumb_h: 0,
            cheat_err_buf: String::new(),
            clip_strip_thumbs: Vec::new(),
            clip_strip_ago: Vec::new(),
            clip_strip_w: 0,
            clip_strip_h: 0,
            fault_runs: Vec::new(),
            fault_frames: 0,
            fault_report_from: -1,
            fault_power_on: false,
            fault_checks: String::new(),
            rb_rom_paths: [String::new(), String::new()],
            rb_dump_image: Vec::new(),
            lk_rgba: Vec::new(),
        }
    }
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::new());
}

/// The API's state for one call (or, in tests, for a whole run).
pub fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with_borrow_mut(f)
}

#[inline]
fn rb_active(st: &State) -> bool {
    st.cores.rb_gba.is_some() || st.cores.rb_gb.is_some()
}

#[inline]
fn lk_active(st: &State) -> bool {
    st.cores.lk_gba.is_some() || st.cores.lk_gb.is_some()
}

/// A session owns the live core: nothing outside it may move it.
#[inline]
fn core_shared(st: &State) -> bool {
    rb_active(st) || lk_active(st)
}

// --- Nim os/strutils helpers ---

fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

/// Nim `splitFile(path).ext`: the last component's extension, dot included.
fn split_ext(path: &str) -> &str {
    let name_start = path.rfind('/').map_or(0, |i| i + 1);
    let name = &path[name_start..];
    match name.rfind('.') {
        Some(i) if i > 0 => &name[i..],
        _ => "",
    }
}

fn ext_lower(path: &str) -> String {
    split_ext(path).to_ascii_lowercase()
}

/// Nim `changeFileExt(path, ext)`.
fn change_file_ext(path: &str, ext: &str) -> String {
    let e = split_ext(path);
    format!("{}.{}", &path[..path.len() - e.len()], ext)
}

// LCD color correction as BGR555 -> RGBA8888 tables, one per panel (the same
// models as dingbat_wasm.nim's build_color_luts and the Metal shader):
//  - GBA: linearize with gamma 4.0, mix channels, re-gamma with 2.2.
//  - GB/GBC: Pokefan531's "GBC-Color": gamma 2.2, luminance 0.94, matrix.
// Only the low-rate consumers (thumbnails, ambient glow) read these; the
// present path corrects in the shader.
fn build_color_luts(st: &mut State, correct: bool) {
    for i in 0..0x8000usize {
        let r5 = (i & 0x1F) as f64 / 31.0;
        let g5 = ((i >> 5) & 0x1F) as f64 / 31.0;
        let b5 = ((i >> 10) & 0x1F) as f64 / 31.0;
        let mut gba = [0u32; 3];
        let mut gbc = [0u32; 3];
        if correct {
            {
                let r = r5.powf(4.0);
                let g = g5.powf(4.0);
                let b = b5.powf(4.0);
                let mixed = [
                    (0.0 * b + 50.0 * g + 240.0 * r) / 255.0,
                    (30.0 * b + 230.0 * g + 10.0 * r) / 255.0,
                    (220.0 * b + 10.0 * g + 50.0 * r) / 255.0,
                ];
                for c in 0..=2 {
                    gba[c] = f64::min(255.0, (mixed[c].powf(1.0 / 2.2) * 255.0).round()) as u32;
                }
            }
            {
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
                    gbc[c] = f64::min(255.0, (f64::max(0.0, f64::min(1.0, mixed[c])).powf(1.0 / 2.2) * 255.0).round())
                        as u32;
                }
            }
        } else {
            for (dst, v) in [(0usize, r5), (1, g5), (2, b5)] {
                gba[dst] = (v * 255.0).round() as u32;
                gbc[dst] = gba[dst];
            }
        }
        st.color_lut_gba[i] = 0xFF000000u32 | (gba[2] << 16) | (gba[1] << 8) | gba[0];
        st.color_lut_gbc[i] = 0xFF000000u32 | (gbc[2] << 16) | (gbc[1] << 8) | gbc[0];
    }
}

/// Must be called once before any other API; safe to call again (later
/// calls do nothing).
pub fn dingbat_init(st: &mut State) {
    if st.init_once {
        return;
    }
    st.init_once = true;
    install_panic_hook();
    set_save_writer(writer::put);
    // PORT: NimMain() (Nim module init) has no counterpart; the sink is
    // installed when the state is made.
    let cc = st.color_correct;
    build_color_luts(st, cc);
}

fn new_ring(st: &State) -> Option<Box<Rewind>> {
    // The ring for the core that just loaded, nil when rewind is off or no
    // core runs. A DS's has no keyframes and its own thumbnails.
    if !st.rewind_enabled {
        None
    } else {
        let mut rw = match st.state_kind {
            ekGBA | ekGB => new_rewind(st.rewind_cap_bytes, REWIND_INTERVAL, REWIND_KEY_EVERY),
            ekNDS => nds::rewinding::new_nds_rewind(st.rewind_cap_bytes),
            ekNone => return None,
        };
        // The ring gives back the same either way; off the emulation thread a
        // capture costs it the serialising alone.
        rw.set_background(st.rewind_worker);
        Some(Box::new(rw))
    }
}

fn nds_compose(st: &mut State) {
    if st.nds_composite.len() as isize != NDS_W * NDS_H {
        st.nds_composite.resize((NDS_W * NDS_H) as usize, 0);
    }
    const SCREEN: usize = (NDS_W * NDS_SCREEN_H) as usize;
    let State { cores, nds_composite, nds_hd_composite, nds_hd_k, .. } = &mut *st;
    let n = cores.nds_();
    nds_composite[..SCREEN].copy_from_slice(&n.gpu.top[..SCREEN]);
    nds_composite[SCREEN..2 * SCREEN].copy_from_slice(&n.gpu.bottom[..SCREEN]);
    let hd = n.gpu.hd_top.len();
    if hd > 0 && n.gpu.hd_bottom.len() == hd {
        *nds_hd_k = n.hd_scale();
        if nds_hd_composite.len() != 2 * hd {
            nds_hd_composite.resize(2 * hd, 0);
        }
        nds_hd_composite[..hd].copy_from_slice(&n.gpu.hd_top[..hd]);
        nds_hd_composite[hd..2 * hd].copy_from_slice(&n.gpu.hd_bottom[..hd]);
    } else {
        *nds_hd_composite = Vec::new();
        *nds_hd_k = 1;
    }
}

fn sync_lcd_panel(st: &mut State) {
    let gb = st.state_kind == ekGB && st.cores.gb().is_some();
    let gba = st.state_kind == ekGBA;
    let cgb = gb && st.cores.gb_().cgb_enabled;
    let sgb = gb && st.cores.gb_().sgb_active();
    let panel = lcd_response::resolve(st.lcd_on, gba, cgb, sgb);
    let gamma = if st.state_kind == ekGBA && st.color_correct { 4.0 } else { 0.0 };
    st.lcd_resp.set_panel(panel, gamma);
}

/// Which picture prepare_game_frame is handed (Nim passes the pointer).
#[derive(Clone, Copy)]
enum FbSrc {
    Live,
    Runahead,
}

fn prepare_game_frame(st: &mut State, src: FbSrc, pixels: isize) {
    if st.lcd_on {
        sync_lcd_panel(st);
    }
    let State { state_kind, cores, nds_composite, runahead_frame, lcd_resp, game_ptr, .. } = &mut *st;
    let fb = match src {
        FbSrc::Live => live_fb_of(*state_kind, cores, nds_composite),
        FbSrc::Runahead => Some(&runahead_frame[..]),
    };
    let Some(fb) = fb else { return };
    *game_ptr = lcd_resp.apply(fb, pixels).as_ptr();
}

fn live_fb_of<'a>(kind: EmuKind, cores: &'a mut Cores, nds_composite: &'a [u16]) -> Option<&'a [u16]> {
    match kind {
        ekGBA => cores.gba().map(|g| &g.ppu.framebuffer[..]),
        ekGB => cores.gb().map(|g| &g.ppu.framebuffer[..]),
        ekNDS => {
            if nds_composite.is_empty() {
                None
            } else {
                Some(nds_composite)
            }
        }
        ekNone => None,
    }
}

/// Nim `live_fb()`: the core's own picture (nil when there is none).
pub fn live_fb(st: &mut State) -> Option<&[u16]> {
    let State { state_kind, cores, nds_composite, .. } = &mut *st;
    live_fb_of(*state_kind, cores, nds_composite)
}

fn game_pixels(st: &State) -> isize {
    match st.state_kind {
        ekGB => GB_W * GB_H,
        ekNDS => NDS_W * NDS_H,
        _ => GBA_W * GBA_H,
    }
}

fn present_live(st: &mut State) {
    // The picture after anything but a frame: see ndsScreensReplacedAt.
    if st.state_kind == ekNDS {
        st.nds_screens_replaced_at = st.cores.nds_().gpu.gpu_frames;
    }
    present_frame(st);
}

fn present_frame(st: &mut State) {
    if st.state_kind == ekNDS {
        // No LCD response model for the DS's panels (the web has none either):
        // the composite is the picture.
        nds_compose(st);
        st.game_ptr = st.nds_composite.as_ptr();
        return;
    }
    let px = game_pixels(st);
    if live_fb(st).is_some() {
        prepare_game_frame(st, FbSrc::Live, px);
    }
}

fn apply_channel_mutes(st: &mut State) {
    let m = st.chan_mutes;
    match st.state_kind {
        ekGBA => {
            let apu = &mut st.cores.gba_().apu;
            for i in 0..6 {
                apu.channel_mask[i] = (m & (1i32 << i)) == 0;
            }
        }
        ekGB => {
            let apu = &mut st.cores.gb_().apu;
            for i in 0..4 {
                apu.channel_mask[i] = (m & (1i32 << i)) == 0;
            }
        }
        ekNDS | ekNone => {} // the DS's 16 voices have no output mask
    }
}

fn apply_audio(st: &mut State) {
    // Every output-side option onto the live core; called after each build.
    // A clip replay runs at 1x whatever the player's speed.
    st.opt_silent = st.opt_mute || st.opt_volume <= 0;
    let (vol, mute, silent, turbo, pc, ff) = (
        st.opt_volume as isize,
        st.opt_mute,
        st.opt_silent,
        st.opt_turbo && !st.clip_replaying,
        st.opt_pitch_correct,
        st.opt_fast_forward,
    );
    match st.state_kind {
        ekGBA => {
            let g = st.cores.gba_();
            g.set_master_volume(vol, mute);
            g.set_audio_silent(silent);
            g.apu.turbo = turbo;
            g.set_pitch_correct_ff(pc);
            g.apu.sync = !ff;
        }
        ekGB => {
            let g = st.cores.gb_();
            g.apu.set_master_volume(vol, mute);
            g.apu.silent = silent;
            g.apu.turbo = turbo;
            g.apu.set_pitch_correct_ff(pc);
            g.apu.sync = !ff;
        }
        ekNDS | ekNone => {} // the DS's output path reads the options per frame
    }
    // The friend's core: silent, and nothing of it reaches the audio ring.
    let l = st.cores.rb_local;
    if let Some(rb) = st.cores.rb_gba.as_deref_mut() {
        let rc = &mut rb.link.cores[(1 - l) as usize];
        rc.set_audio_silent(true);
        rc.apu.owns_audio = false;
    }
    if let Some(rb) = st.cores.rb_gb.as_deref_mut() {
        let rc = &mut rb.link.cores[(1 - l) as usize];
        rc.apu.silent = true;
        rc.apu.owns_audio = false;
    }
    if let Some(lk) = st.cores.lk_gba.as_deref_mut() {
        lk.cores[1].set_audio_silent(true);
        lk.cores[1].apu.owns_audio = false;
    }
    if let Some(lk) = st.cores.lk_gb.as_deref_mut() {
        lk.cores[1].apu.silent = true;
        lk.cores[1].apu.owns_audio = false;
    }
    apply_channel_mutes(st);
}

// --- Nintendo DS ---
// DS-only API (as the web's dingbat_nds_wasm.nim, docs/nds/web.md): optional
// BIOS/firmware dumps, the battery file beside the ROM, the firmware flash
// kept per device, the lid, sound into the GB/GBA audio ring.

fn read_bytes(path: &str) -> Vec<u8> {
    // A file's bytes straight into a seq; empty for "" or a missing file.
    if path.is_empty() || !file_exists(path) {
        return Vec::new();
    }
    std::fs::read(path).unwrap_or_default()
}

fn looks_like_nds_rom(head: &[u8]) -> bool {
    // GBATEK's header checks, as the web's NdsUtil.looksLikeNdsRom: the logo's
    // CRC CF56h at 15Ch, or the header CRC16 at 15Eh over 000h..15Dh.
    if head.len() < 0x200 {
        return false;
    }
    let logo = (head[0x15C] as u16) | ((head[0x15D] as u16) << 8);
    if logo == 0xCF56u16 {
        return true;
    }
    let crc = (head[0x15E] as u16) | ((head[0x15F] as u16) << 8);
    crc == nds::boot::crc16(&head[0..=0x15D], 0xFFFFu16)
}

fn is_nds_file(path: &str) -> bool {
    // A DS game: `.nds`, or a file of another name (not a GB/GBA one) whose
    // header passes the DS checks.
    let ext = ext_lower(path);
    if ext == ".nds" {
        return true;
    }
    if ROM_EXTS.contains(&ext.as_str()) || !file_exists(path) {
        return false;
    }
    let Ok(f) = std::fs::File::open(path) else { return false };
    let mut head: Vec<u8> = Vec::with_capacity(0x200);
    if f.take(0x200).read_to_end(&mut head).is_err() || head.len() != 0x200 {
        return false;
    }
    looks_like_nds_rom(&head)
}

// The firmware flash (docs/nds/web.md "Firmware settings"): one per console,
// shared by every DS game, kept with the base it was written on.

const NDS_FW_BUILTIN: &[u8] = b"built-in";
/// The flash file's trailer: base bytes, base length (u32 LE), this magic.
const NDS_FLASH_MAGIC: &[u8] = b"DGBNDSFW";

fn fw_base_of(dump: &[u8]) -> Vec<u8> {
    if dump.is_empty() {
        return NDS_FW_BUILTIN.to_vec();
    }
    let mut h = 0x811c9dc5u32;
    for &b in dump {
        h = (h ^ (b as u32)) * 0x01000193u32;
    }
    format!("{}:{}", h, dump.len()).into_bytes()
}

fn fw_user_area(img: &[u8]) -> (isize, isize) {
    // [020h]*8 - 400h to + 200h: the three access points and both user
    // settings copies (3FE00h when the header says nothing usable).
    let mut u: isize = if img.len() >= 0x22 { ((img[0x20] as isize) | ((img[0x21] as isize) << 8)) * 8 } else { 0 };
    if u <= 0 || u + 0x200 > img.len() as isize {
        u = 0x3FE00;
    }
    (isize::max(0, u - 0x400), u + 0x200)
}

fn fw_overlay_user(base: &[u8], written: &[u8]) -> Vec<u8> {
    // `base` with `written`'s user area; empty when the two place it apart.
    let (s, e) = fw_user_area(base);
    let (ws, we) = fw_user_area(written);
    if s != ws || e != we || (written.len() as isize) < e || (base.len() as isize) < e {
        return Vec::new();
    }
    let mut result = base.to_vec();
    result[s as usize..e as usize].copy_from_slice(&written[s as usize..e as usize]);
    result
}

fn read_flash_record(path: &str) -> (Vec<u8>, Vec<u8>) {
    let raw = read_bytes(path);
    let m = NDS_FLASH_MAGIC.len();
    if raw.len() < m + 4 {
        return (Vec::new(), Vec::new());
    }
    if &raw[raw.len() - m..] != NDS_FLASH_MAGIC {
        return (Vec::new(), Vec::new());
    }
    let lp = raw.len() - m - 4;
    let blen = (raw[lp] as isize)
        | ((raw[lp + 1] as isize) << 8)
        | ((raw[lp + 2] as isize) << 16)
        | ((raw[lp + 3] as isize) << 24);
    if blen < 0 || blen > lp as isize {
        return (Vec::new(), Vec::new());
    }
    let blen = blen as usize;
    let base = raw[lp - blen..lp].to_vec();
    let data = raw[..lp - blen].to_vec();
    (data, base)
}

fn write_flash_record(path: &str, data: &[u8], base: &[u8]) -> std::io::Result<()> {
    let mut s = data.to_vec();
    s.extend_from_slice(base);
    let n = base.len() as u32;
    for i in 0..4 {
        s.push(((n >> (8 * i)) & 0xFF) as u8);
    }
    s.extend_from_slice(NDS_FLASH_MAGIC);
    write_save_file(path, &s, true)
}

fn nds_firmware_for(st: &State, dump: Vec<u8>, base: &[u8]) -> Vec<u8> {
    // The firmware the next boot gets: the written record on this base, else
    // the dump, else empty (the core synthesizes one).
    let (rec_data, rec_base) = read_flash_record(&st.nds_flash_path);
    if rec_base != base || rec_data.is_empty() {
        return dump;
    }
    if !dump.is_empty() {
        return rec_data;
    }
    let laid = fw_overlay_user(&nds::boot::synth_firmware(), &rec_data);
    if !laid.is_empty() { laid } else { rec_data }
}

fn nds_flush(st: &mut State) {
    // The battery file when the game wrote the chip, and the flash when a
    // game wrote it (and there is somewhere to keep it). A write that fails
    // stays dirty for the next flush.
    let State { cores, nds_save_path, nds_flash_path, nds_fw_base, .. } = &mut *st;
    let Some(n) = cores.nds() else { return };
    let b = &mut n.cart.backup;
    if b.dirty && !b.data.is_empty() && !nds_save_path.is_empty() {
        if write_save_file(nds_save_path, &b.data, true).is_ok() {
            b.dirty = false;
        }
    }
    if n.spi.firmware_dirty && !nds_flash_path.is_empty() {
        if write_flash_record(nds_flash_path, &n.spi.firmware, nds_fw_base).is_ok() {
            n.spi.firmware_dirty = false;
        }
    }
}

// Sound: the SPU's interleaved float32 stereo at 33513982 / 1024 Hz, queued
// after each frame to the same ring at that rate rounded to a whole Hz.
// Pacing thresholds are the GB APU's, in frames: ahead past 512 queued,
// blocking backstop past 4096.

pub const NDS_AUDIO_RATE: isize = (nds::spu::SAMPLE_RATE + 0.5) as isize; // 32728 (32728.498)
pub const NDS_FRAME_SAMPLES: isize = (nds::sched::FRAME_CYCLES / nds::spu::SPU_TICK_CYCLES) as isize; // 547 a frame
const NDS_SYNC_AHEAD_BYTES: u32 = 512u32 * 8;
const NDS_SYNC_BACKSTOP_BYTES: u32 = 4096u32 * 8;

fn nds_audio_open() {
    let _ = audio_open(SampleFormat::F32, NDS_AUDIO_RATE, true);
}

fn nds_queue_audio(st: &mut State) {
    // This frame's samples into the ring, after volume and 2x. Asleep or
    // switched off the SPU stands still, but time does not: a frame's worth
    // of silence keeps the ring's clock pacing the frames at real speed.
    let State {
        cores,
        nds_out,
        nds_stretch,
        nds_stretch_on,
        nds_stretch_in,
        nds_stretch_out,
        nds_turbo_parity,
        opt_mute,
        opt_volume,
        opt_turbo,
        opt_pitch_correct,
        opt_fast_forward,
        ..
    } = &mut *st;
    let n_ = cores.nds_();
    let made = n_.spu.sample_count() as isize;
    let n = if n_.asleep() { isize::max(made, NDS_FRAME_SAMPLES) } else { made };
    if n == 0 {
        return;
    }
    let silent = *opt_mute || *opt_volume <= 0;
    let vf = *opt_volume as f32 / 100f32;
    nds_out.resize((2 * n) as usize, 0.0);
    for i in 0..(2 * n) as usize {
        nds_out[i] = if silent || i as isize >= 2 * made {
            0f32
        } else if vf != 1f32 {
            n_.spu.samples[i] * vf
        } else {
            n_.spu.samples[i]
        };
    }
    n_.spu.clear_samples();
    let mut frames = n;
    if *opt_turbo {
        if *opt_pitch_correct && !silent {
            // WSOLA: every frame in, exactly half as many out over time.
            if !*nds_stretch_on {
                match nds_stretch {
                    None => *nds_stretch = Some(TimeStretch::new()),
                    Some(s) => s.reset(),
                }
                *nds_stretch_on = true;
                *nds_stretch_in = 0;
                *nds_stretch_out = 0;
            }
            let ts = nds_stretch.as_mut().unwrap();
            for i in 0..n as usize {
                ts.push(nds_out[2 * i], nds_out[2 * i + 1]);
            }
            *nds_stretch_in += n;
            frames = *nds_stretch_in / 2 - *nds_stretch_out;
            for o in 0..frames as usize {
                let (l, r) = ts.pull();
                nds_out[2 * o] = l;
                nds_out[2 * o + 1] = r;
            }
            *nds_stretch_out += frames;
        } else {
            // Every other frame: the octave-up 2x.
            *nds_stretch_on = false;
            frames = 0;
            for i in 0..n as usize {
                *nds_turbo_parity = !*nds_turbo_parity;
                if *nds_turbo_parity {
                    nds_out[2 * frames as usize] = nds_out[2 * i];
                    nds_out[2 * frames as usize + 1] = nds_out[2 * i + 1];
                    frames += 1;
                }
            }
        }
    } else {
        *nds_stretch_on = false;
    }
    if frames == 0 {
        return;
    }
    if *opt_fast_forward {
        audio_clear(); // keep only the freshest, as the APUs do unsynced
    } else {
        while audio_queued() > NDS_SYNC_BACKSTOP_BYTES {
            audio_wait(1);
        }
    }
    audio_put_f32(&nds_out[..(frames * 2) as usize]);
}

fn nds_audio_ahead(st: &State) -> bool {
    !st.opt_fast_forward && audio_queued() > NDS_SYNC_AHEAD_BYTES
}

fn nds_build(st: &mut State, rom: Vec<u8>, save: Vec<u8>, firmware: Vec<u8>) {
    // A DS on `rom`, the BIOS in ndsBios9/ndsBios7 (empty = HLE) and
    // `firmware` (empty = synthesized), its chip starting from `save`. Every
    // boot starts with the lid open.
    st.cores.state_nds =
        Some(nds::nds::new_nds(rom, st.nds_bios9.clone(), st.nds_bios7.clone(), firmware, false, nds::NdsBoot::Direct));
    let (hd, gon, gskip, ghb) = (st.nds_hd_scale, st.nds_gpu_on, st.nds_gpu_skip, st.nds_gpu_handback);
    let n = st.cores.nds_();
    if hd > 1 {
        n.set_hd_scale(hd);
    }
    if gon {
        n.set_gpu_export(true);
    }
    if gskip {
        n.set_gpu_skip(true);
    }
    if ghb {
        n.set_gpu_handback(true);
    }
    if !save.is_empty() {
        n.cart.backup.set_data(save);
    }
    nds_apply_raster(st);
    st.nds_lid_closed = false;
    st.cores.nds_().set_lid(false);
    st.nds_stretch_on = false;
    nds_audio_open();
}

fn nds_reboot(st: &mut State) {
    // Power-cycle in place (the web's nds_reboot): same ROM, the BIOS the game
    // started with, the flash as the old core left it (still dirty when there
    // was nowhere to keep it), the battery file as just flushed.
    settled(st, nds_flush);
    let n = st.cores.nds_();
    let rom = core::mem::take(&mut n.cart.rom);
    let fw_dirty = n.spi.firmware_dirty;
    let fw = core::mem::take(&mut n.spi.firmware);
    st.cores.state_nds = None;
    let save = read_bytes(&st.nds_save_path);
    nds_build(st, rom, save, fw);
    st.cores.nds_().spi.firmware_dirty = fw_dirty;
    // A power cycle is not a moment to rewind across.
    if let Some(rw) = st.rewind_history.as_deref_mut() {
        rw.clear();
    }
}

pub fn dingbat_set_nds_bios(st: &mut State, bios9: Option<&str>, bios7: Option<&str>, firmware: Option<&str>) {
    // Paths of the user's dumps (NULL = the HLE BIOS / the synthesized
    // firmware), read when the next DS game loads.
    st.nds_bios9_path = bios9.unwrap_or("").to_string();
    st.nds_bios7_path = bios7.unwrap_or("").to_string();
    st.nds_firmware_path = firmware.unwrap_or("").to_string();
}

pub fn dingbat_set_nds_flash_path(st: &mut State, path: Option<&str>) {
    // Where this device's DS flash is kept (NULL = nowhere).
    st.nds_flash_path = path.unwrap_or("").to_string();
}

/// The battery save on disk when this returns, with the real result.
fn flush_current_save(st: &mut State) {
    settled(st, flush_queued);
}

/// The battery save handed to the save writer (writer.rs), not waited for.
fn flush_queued(st: &mut State) {
    match st.state_kind {
        ekGBA => {
            if let Some(g) = st.cores.gba() {
                g.write_save();
            }
        }
        ekGB => {
            if let Some(g) = st.cores.gb() {
                g.cartridge.mbc_save();
            }
        }
        ekNDS => nds_flush(st),
        ekNone => {}
    }
}

/// `f`, which writes battery saves, run once every queued save write has
/// finished (and its failures are back with their cores), its own writes
/// done on this thread: what reads or replaces a save file after it finds
/// the file as the cores left it.
fn settled<R>(st: &mut State, f: impl FnOnce(&mut State) -> R) -> R {
    writer::drain();
    note_writes(st);
    writer::inline(|| f(st))
}

/// A queued write that failed marks its core's save dirty again, with the
/// error, as the write failing in place would have: the next flush retries
/// it and the game never takes a lost write for a saved one.
fn note_writes(st: &mut State) {
    if !writer::failures_waiting() {
        return;
    }
    fn gb_failed(g: &mut Gb) {
        let c = &mut g.cartridge;
        if let Some(e) = writer::take_failure(&c.sav_path) {
            c.ram_dirty = true;
            c.save_error_new |= c.save_error.is_empty();
            c.save_error = e;
        }
    }
    fn gba_failed(g: &mut Gba) {
        let s = &mut g.storage;
        if let Some(e) = writer::take_failure(&s.save_path) {
            s.dirty = true;
            s.save_error_new |= s.save_error.is_empty();
            s.save_error = e;
        }
    }
    let State { cores, nds_save_path, nds_flash_path, .. } = &mut *st;
    if let Some(g) = cores.state_gb.as_deref_mut() {
        gb_failed(g);
    }
    if let Some(g) = cores.state_gba.as_deref_mut() {
        gba_failed(g);
    }
    if let Some(rb) = cores.rb_gb.as_deref_mut() {
        rb.link.cores.iter_mut().for_each(|g| gb_failed(g));
    }
    if let Some(rb) = cores.rb_gba.as_deref_mut() {
        rb.link.cores.iter_mut().for_each(|g| gba_failed(g));
    }
    if let Some(lk) = cores.lk_gb.as_deref_mut() {
        lk.cores.iter_mut().for_each(|g| gb_failed(g));
    }
    if let Some(lk) = cores.lk_gba.as_deref_mut() {
        lk.cores.iter_mut().for_each(|g| gba_failed(g));
    }
    if let Some(n) = cores.state_nds.as_deref_mut() {
        if writer::take_failure(nds_save_path).is_some() {
            n.cart.backup.dirty = true;
        }
        if writer::take_failure(nds_flash_path).is_some() {
            n.spi.firmware_dirty = true;
        }
    }
}

// --- Core faults ---
// An exception out of a core (an error, or a panic) must not cross into
// Swift. The exports that run a core catch it here, any other export in
// `exported`, and the core is *faulted*: it runs no frames, gives no state
// and drives no motor until something replaces it.

#[inline]
fn faulted(st: &State) -> bool {
    !st.core_fault.is_empty()
}

fn seg_begin(st: &mut State, payload: Vec<u8>) {
    st.seg_payload = payload;
    st.seg_frame = st.clip_frame_index;
    st.seg_runs.truncate(0);
    st.seg_ok = matches!(st.state_kind, ekGB | ekGBA);
}

fn seg_note(st: &mut State, mask: u16) {
    if !st.seg_ok {
        return;
    }
    let len = st.seg_runs.len();
    if len > 0 && st.seg_runs[len - 1].0 == mask && st.seg_runs[len - 1].1 < u32::MAX {
        st.seg_runs[len - 1].1 += 1;
    } else if len as isize >= st.seg_max_runs {
        st.seg_ok = false;
        st.seg_runs.truncate(0);
    } else {
        st.seg_runs.push((mask, 1u32));
    }
}

fn note_fault(st: &mut State, e: Fault) {
    let frame = if matches!(st.state_kind, ekGB | ekGBA) { st.clip_frame_index - 1 } else { -1 };
    st.core_fault_same = frame >= 0 && frame == st.last_fault_frame;
    st.last_fault_frame = frame;
    st.core_fault_frame = frame;
    st.core_fault_count += 1;
    st.core_fault = format!("{}: {}", e.name, e.msg);
    // A rewind worker that panicked took the ring with it, and everything that
    // waits on the ring would panic again: a fresh one lets going back work.
    if st.rewind_history.as_deref().is_some_and(|rw| rw.worker_died()) {
        st.rewind_history = new_ring(st);
        st.rewind_frames.truncate(0);
    }
    // The cartridge RAM is the bus's, not the frame's: progress up to the fault
    // is kept whatever the player picks next.
    let _ = caught(|| flush_current_save(st));
}

/// Nim `guard_core`: `body` runs a core; what it raises faults the core.
fn guard_core(st: &mut State, body: impl FnOnce(&mut State) -> Res<()>) {
    if let Err(e) = caught(|| body(st)).and_then(|r| r) {
        note_fault(st, e);
    }
}

// A panic's text and place, from the hook: the first since the last one
// caught, from any thread, so a worker's panic names the fault rather than
// the one it causes on the API thread (a scope's "a scoped thread panicked").
static PANIC_NOTE: Mutex<Option<(std::thread::ThreadId, String)>> = Mutex::new(None);

fn panic_note() -> MutexGuard<'static, Option<(std::thread::ThreadId, String)>> {
    PANIC_NOTE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps each panic's text and `file:line` for the fault it becomes; the
/// hook before it (stderr) still runs. Once per process.
fn install_panic_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let mut s = info.payload_as_str().unwrap_or("a panic").to_string();
            if let Some(l) = info.location() {
                s += &format!(" at {}:{}:{}", l.file(), l.line(), l.column());
            }
            panic_note().get_or_insert((std::thread::current().id(), s));
            prev(info);
        }));
    });
}

/// `f`, or the Fault its panic makes (Nim's `except Exception`). Under
/// `panic = "abort"` the panic never comes back.
fn caught<R>(f: impl FnOnce() -> R) -> Res<R> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|p| {
        let msg = match panic_note().take() {
            Some((_, s)) => s,
            None => p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic".to_string()),
        };
        Fault::new("panic", &msg)
    })
}

/// An export's whole call (exports.rs): a panic anywhere in it faults the
/// core, as guard_core would, and the export returns `fallback` instead of
/// unwinding into C.
pub fn exported<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    match caught(f) {
        Ok(r) => r,
        Err(e) => {
            // (try_: an export called from inside another finds the state taken)
            let _ = ST.try_with(|c| {
                if let Ok(mut st) = c.try_borrow_mut() {
                    note_fault(&mut st, e);
                }
            });
            fallback
        }
    }
}

/// The audio ring's exports (the render thread's among them): a panic there
/// returns `fallback`. The ring is not the core, so it faults nothing.
pub fn exported_audio<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    exported_any(fallback, f)
}

/// The exports any thread may call, which touch no core (the audio ring's,
/// the save writer's, the state seal): a panic returns `fallback`.
pub fn exported_any<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let _ = panic_text(p);
        fallback
    })
}

/// A panic caught off the core: its note when this thread's (so no fault
/// takes it for its own), else what it carried.
pub(crate) fn panic_text(p: Box<dyn std::any::Any + Send>) -> String {
    let mut note = panic_note();
    if note.as_ref().is_some_and(|(t, _)| *t == std::thread::current().id()) {
        return note.take().map(|(_, s)| s).unwrap_or_default();
    }
    drop(note);
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic".to_string())
}

fn load_rom_impl(st: &mut State, path: &str, bios: &str) -> i32 {
    if !file_exists(path) {
        return -1;
    }
    // A reset keeps the count and the last fault's frame: it replays from
    // power-on, so the same frame is the same moment.
    if path != st.rom_path {
        st.core_fault_count = 0;
        st.last_fault_frame = -1;
    }
    st.core_fault.clear();
    st.rewind_frames.truncate(0);
    dingbat_rollback_exit(st);
    dingbat_link_exit(st);
    flush_current_save(st);
    let ext = ext_lower(path);
    // (statePrinter = nil: it goes with the GB core below.)
    // One core at a time: the DS's ROM alone can be 128 MB, so the old core
    // goes before the new game is read.
    st.cores.state_nds = None;
    st.cores.state_gba = None;
    st.cores.state_gb = None;
    st.game_ptr = core::ptr::null();
    match caught(|| load_rom_try(st, path, bios, &ext)).and_then(|r| r) {
        Ok(r) => r,
        Err(_) => {
            // A panic building the core too: refused, not escaped.
            st.state_kind = ekNone;
            st.cores.state_gba = None;
            st.cores.state_gb = None;
            st.cores.state_nds = None;
            st.game_ptr = core::ptr::null();
            -2
        }
    }
}

/// The `try` body of load_rom_impl.
fn load_rom_try(st: &mut State, path: &str, bios: &str, ext: &str) -> Res<i32> {
    let io = |e: std::io::Error| Fault::new("IOError", &e.to_string());
    if is_nds_file(path) {
        st.state_kind = ekNone;
        let rom = read_bytes(path);
        if !looks_like_nds_rom(&rom) {
            return Ok(-2);
        }
        st.nds_bios9 = read_bytes(&st.nds_bios9_path);
        st.nds_bios7 = read_bytes(&st.nds_bios7_path);
        let dump = read_bytes(&st.nds_firmware_path);
        st.nds_fw_base = fw_base_of(&dump);
        st.nds_save_path = change_file_ext(path, "sav");
        let save = read_bytes(&st.nds_save_path);
        let base = st.nds_fw_base.clone();
        let fw = nds_firmware_for(st, dump, &base);
        nds_build(st, rom, save, fw);
        st.state_kind = ekNDS;
    } else if GB_ROM_EXTS.contains(&ext) {
        st.state_kind = ekGB;
        let bootrom = if !bios.is_empty() && file_exists(bios) { bios } else { "" };
        let g = gb::new_gb(bootrom, path, false, !bootrom.is_empty(), st.opt_gb_model == 2, st.opt_gb_model == 1)
            .map_err(io)?;
        st.cores.state_gb = Some(g);
        let opt_sgb = st.opt_sgb;
        let g = st.cores.gb_();
        g.sgb_requested = opt_sgb;
        g.post_init();
        g.set_serial_driver(gb::GbSerialDriver {
            kind: gb::GbSerialDriverKind::Printer(gb::GbPrinterDriver { printer: gb::new_gb_printer() }),
        });
    } else {
        st.state_kind = ekGBA;
        let have_bios = !bios.is_empty() && file_exists(bios);
        let mode = if have_bios { st.opt_gba_bios_mode } else { 0 };
        let g = gba::new_gba(
            if have_bios { bios } else { "" },
            path,
            have_bios && st.opt_gba_run_bios,
            mode == 0,
            mode == 2,
        )
        .map_err(io)?;
        st.cores.state_gba = Some(g);
        let (mp2k, fifo) = (st.opt_mp2k_hle, st.opt_fifo_interp);
        let g = st.cores.gba_();
        g.post_init().map_err(io)?;
        g.mp2k_hle = mp2k;
        g.set_fifo_interp(fifo);
    }
    st.rom_path = path.to_string();
    st.bios_path = bios.to_string();
    clip_reset(st);
    seg_begin(st, Vec::new()); // power-on
    st.lcd_resp.reset();
    st.rewind_history = new_ring(st);
    apply_audio(st);
    present_live(st);
    Ok(0)
}

/// Battery saves live at `<rom minus extension>.sav` next to the ROM, so the
/// path must be writable. 0 on success, -1 if missing, -2 on core init failure.
pub fn dingbat_load_rom(st: &mut State, rom_path: &str, bios_path: Option<&str>) -> i32 {
    let bios = bios_path.unwrap_or("");
    load_rom_impl(st, rom_path, bios)
}

/// Write the image to persist_path (battery saves go alongside it) and load
/// it. dingbat_load_rom's codes, or -3 if the bytes could not be written.
pub fn dingbat_load_rom_bytes(
    st: &mut State,
    data: Option<&[u8]>,
    persist_path: Option<&str>,
    bios_path: Option<&str>,
) -> i32 {
    let (Some(image), Some(persist_path)) = (data, persist_path) else { return -3 };
    if image.is_empty() {
        return -3;
    }
    if std::fs::write(persist_path, image).is_err() {
        return -3;
    }
    dingbat_load_rom(st, persist_path, bios_path)
}

/// Drop the core (closing a game), flushing its battery save first unless
/// `flush` is 0.
pub fn dingbat_unload(st: &mut State, flush: i32) {
    if flush != 0 {
        flush_current_save(st);
    } else {
        // Nothing of this game lands after it is gone (the files may be next).
        writer::drain();
    }
    if rb_active(st) {
        if flush != 0 {
            dingbat_rollback_exit(st);
        } else {
            st.cores.rb_gba = None;
            st.cores.rb_gb = None;
            gb::GB_RTC_NOW_OVERRIDE.set(-1);
        }
    }
    if lk_active(st) {
        if flush != 0 {
            dingbat_link_exit(st);
        } else {
            st.cores.lk_gba = None;
            st.cores.lk_gb = None;
        }
    }
    st.state_kind = ekNone;
    st.cores.state_gba = None;
    st.cores.state_gb = None;
    st.cores.state_nds = None;
    st.rewind_history = None;
    st.game_ptr = core::ptr::null();
    st.rom_path = String::new();
    st.core_fault = String::new();
    st.core_fault_count = 0;
    st.last_fault_frame = -1;
    st.fault_inject_frame = -1;
}

/// Hard reset: flushes the battery save and reloads the current ROM. A DS
/// game reboots in place instead (nds_reboot): the ROM is not read again.
pub fn dingbat_reset(st: &mut State) -> i32 {
    if st.state_kind == ekNone || st.rom_path.is_empty() || core_shared(st) {
        return -1;
    }
    if st.state_kind == ekNDS {
        nds_reboot(st);
        // The rebuilt core is sound: Restart on the fault sheet lands here.
        st.core_fault.clear();
        clip_reset(st);
        present_live(st);
        return 0;
    }
    let (rom, bios) = (st.rom_path.clone(), st.bios_path.clone());
    load_rom_impl(st, &rom, &bios)
}

pub fn dingbat_loaded(st: &mut State) -> i32 {
    if st.state_kind == ekNone { 0 } else { 1 }
}

pub fn dingbat_is_nds(st: &mut State) -> i32 {
    if st.state_kind == ekNDS { 1 } else { 0 }
}

/// The running DS core, nil otherwise: for tests, not part of the C API.
pub fn ios_nds_core(st: &mut State) -> Option<&mut Nds> {
    if st.state_kind == ekNDS { st.cores.nds() } else { None }
}

pub fn dingbat_is_gb(st: &mut State) -> i32 {
    if st.state_kind == ekGB { 1 } else { 0 }
}

/// 1 for a Game Boy core running in colour mode.
pub fn dingbat_is_cgb(st: &mut State) -> i32 {
    if st.state_kind == ekGB && st.cores.gb().map_or(false, |g| g.cgb_enabled) { 1 } else { 0 }
}

// --- Frames ---

fn push_rewind(st: &mut State) {
    let kind = st.state_kind;
    {
        let State { rewind_history, cores, .. } = &mut *st;
        let Some(rw) = rewind_history.as_deref_mut() else { return };
        match kind {
            ekGBA => {
                let _ = rw.maybe_push(
                    cores.gba_(),
                    &mut |g: &mut Gba| g.state_payload(),
                    Some(&mut |g: &mut Gba| RewindThumb {
                        w: GBA_W,
                        h: GBA_H,
                        pixels: bgr555_bytes(&g.ppu.framebuffer),
                    }),
                );
            }
            ekGB => {
                let _ = rw.maybe_push(
                    cores.gb_(),
                    &mut |g: &mut Gb| g.state_payload(),
                    Some(&mut |g: &mut Gb| RewindThumb { w: GB_W, h: GB_H, pixels: bgr555_bytes(&g.ppu.framebuffer) }),
                );
            }
            ekNDS => nds::rewinding::nds_rewind_tick(Some(rw), cores.nds_()),
            ekNone => {}
        }
    }
    // Which frame each snapshot starts, so going back to a clip anchor can cut
    // the ring at the same moment (dingbat_fault_go_back). After the step, so
    // clipFrameIndex already names the frame the snapshot starts.
    if matches!(kind, ekGB | ekGBA) {
        let rw = st.rewind_history.as_deref().unwrap();
        let id = rw.newest_id();
        if id >= 0 && (st.rewind_frames.is_empty() || st.rewind_frames[st.rewind_frames.len() - 1].0 != id) {
            st.rewind_frames.push((id, st.clip_frame_index));
            // (not oldest_id: with the ring on a worker that waits for this
            // capture's compression; an entry kept a little longer is never
            // read, as snapshot_frame stops at the ID asked for)
            let oldest = rw.oldest_id_nowait();
            let mut drop = 0usize;
            while drop < st.rewind_frames.len() && st.rewind_frames[drop].0 < oldest {
                drop += 1;
            }
            if drop > 64 {
                st.rewind_frames.drain(..drop);
            }
        }
    }
}

/// A fault `frames` canonical frames from now (GB/GBA); < 0 cancels.
pub fn dingbat_debug_fault_after(st: &mut State, frames: i32) {
    st.fault_inject_frame = if frames < 0 { -1 } else { st.clip_frame_index + frames as isize };
}

fn step_canonical(st: &mut State) -> Res<()> {
    clip_note_frame(st);
    // Not cleared when it fires: going back reaches it again, as a real bug
    // would; closing the game cancels it.
    if st.fault_inject_frame >= 0 && st.clip_frame_index - 1 == st.fault_inject_frame {
        // A real panic where one can be caught, so the injection tests the catch.
        #[cfg(panic = "unwind")]
        panic!("index 23840 not in 0 .. 23039 (injected)");
        #[cfg(not(panic = "unwind"))]
        return Err(Fault::new("IndexDefect", "index 23840 not in 0 .. 23039 (injected)"));
    }
    match st.state_kind {
        ekGBA => st.cores.gba_().step_frame(),
        ekGB => {
            st.cores.gb_().step_frame();
            if let Some(p) = st.cores.printer() {
                p.tick_frame();
            }
        }
        ekNDS => {
            // (a snapshot's frame drawn whole under the GPU's skip: rewinding.nim)
            let State { rewind_history, cores, .. } = &mut *st;
            nds::rewinding::nds_rewind_frame(rewind_history.as_deref_mut(), cores.nds_());
            cores.nds_().run_frame();
            nds_queue_audio(st);
        }
        ekNone => {}
    }
    push_rewind(st);
    Ok(())
}

/// One emulated frame; its picture is then at dingbat_game_fb(). Nothing
/// while the core is faulted.
pub fn dingbat_run_frame(st: &mut State) {
    if st.state_kind == ekNone || core_shared(st) || faulted(st) {
        return;
    }
    note_writes(st);
    guard_core(st, |st| {
        step_canonical(st)?;
        present_frame(st);
        Ok(())
    });
}

/// dingbat_run_frame with N frames of run-ahead (docs/run-ahead.md).
pub fn dingbat_run_frame_ahead(st: &mut State, n: i32) {
    if st.state_kind == ekNone || core_shared(st) || faulted(st) {
        return;
    }
    note_writes(st);
    guard_core(st, |st| run_frame_ahead(st, n));
}

fn run_frame_ahead(st: &mut State, n: i32) -> Res<()> {
    st.ahead_frame = n > 0 && st.state_kind != ekNDS;
    let r = caught(|| step_canonical(st)).and_then(|r| r);
    st.ahead_frame = false;
    r?;
    if n <= 0 || st.state_kind == ekNDS {
        // no run-ahead on the DS: a plain frame
        present_frame(st);
        return Ok(());
    }
    let pixels = game_pixels(st);
    let silent = st.opt_silent;
    match st.state_kind {
        ekGBA => {
            let State { cores, runahead_frame, .. } = &mut *st;
            let g = cores.gba_();
            let snap = g.state_payload();
            // The canonical frame's sound stays queued: the lookahead adds none, and
            // the restore must neither clear the queue nor drop the part-filled buffer.
            let (owns, pos) = (g.apu.owns_audio, g.apu.buffer_pos);
            g.apu.silent = true;
            g.apu.lookahead = true;
            g.apu.owns_audio = false;
            // A panic in a frame ahead still puts the core back on the canonical
            // one, its sound flags too, before it faults.
            let ran = caught(|| {
                for _ in 0..n {
                    g.step_frame();
                }
            });
            g.apu.silent = silent;
            if runahead_frame.len() as isize != pixels {
                runahead_frame.resize(pixels as usize, 0);
            }
            runahead_frame.copy_from_slice(&g.ppu.framebuffer[..pixels as usize]);
            let _ = g.apply_state_payload(&snap);
            g.apu.lookahead = false;
            (g.apu.owns_audio, g.apu.buffer_pos) = (owns, pos);
            ran?;
        }
        ekGB => {
            let State { cores, runahead_frame, .. } = &mut *st;
            let g = cores.gb_();
            let snap = g.state_payload();
            let prn_snap = printer_of(g).map(|p| p.clone());
            let (owns, pos) = (g.apu.owns_audio, g.apu.buffer_pos);
            g.apu.silent = true;
            g.apu.lookahead = true;
            g.apu.owns_audio = false;
            let ran = caught(|| {
                for _ in 0..n {
                    g.step_frame();
                }
            });
            g.apu.silent = silent;
            if let Some(s) = prn_snap {
                s.copy_into(printer_of(g).unwrap());
            }
            if runahead_frame.len() as isize != pixels {
                runahead_frame.resize(pixels as usize, 0);
            }
            runahead_frame.copy_from_slice(&g.ppu.framebuffer[..pixels as usize]);
            let _ = g.apply_state_payload(&snap);
            g.apu.lookahead = false;
            (g.apu.owns_audio, g.apu.buffer_pos) = (owns, pos);
            ran?;
        }
        ekNDS | ekNone => return Ok(()),
    }
    prepare_game_frame(st, FbSrc::Runahead, pixels);
    Ok(())
}

/// The picture to present: raw BGR555, the LCD response's output when that
/// is on. dingbat_fb_width x dingbat_fb_height.
pub fn dingbat_game_fb(st: &mut State) -> *const u16 {
    if st.state_kind == ekNone { core::ptr::null() } else { st.game_ptr }
}

/// The core's own BGR555 framebuffer (no LCD response).
pub fn dingbat_framebuffer(st: &mut State) -> *const u16 {
    match live_fb(st) {
        None => core::ptr::null(),
        Some(fb) => fb.as_ptr(),
    }
}

/// The loaded core's colour table (0x8000 RGBA8888 entries indexed by
/// BGR555), for stored pictures. nil on a DS: no panel model.
pub fn dingbat_color_lut(st: &mut State) -> *const u32 {
    match st.state_kind {
        ekGBA => st.color_lut_gba.as_ptr(),
        ekGB => st.color_lut_gbc.as_ptr(),
        ekNDS | ekNone => core::ptr::null(),
    }
}

/// Colour-corrected RGBA8888 (R first in memory) of the core's framebuffer,
/// converted on call (into `rgba_buffer`).
pub fn dingbat_framebuffer_rgba(st: &mut State) -> *const u32 {
    let n = game_pixels(st) as usize;
    let kind = st.state_kind;
    let State { state_kind, cores, nds_composite, rgba_buffer, color_lut_gba, color_lut_gbc, .. } = &mut *st;
    let Some(fb) = live_fb_of(*state_kind, cores, nds_composite) else { return core::ptr::null() };
    if kind == ekNDS {
        if rgba_buffer.len() != n {
            rgba_buffer.resize(n, 0);
        }
        for i in 0..n {
            rgba_buffer[i] = nds::nds::bgr555_to_rgba(fb[i] & 0x7FFF);
        }
        return rgba_buffer.as_ptr();
    }
    let lut = if kind == ekGB { &color_lut_gbc[..] } else { &color_lut_gba[..] };
    if rgba_buffer.len() != n {
        rgba_buffer.resize(n, 0);
    }
    for i in 0..n {
        rgba_buffer[i] = lut[(fb[i] & 0x7FFF) as usize];
    }
    rgba_buffer.as_ptr()
}

/// The DS's top screen alone, 256x192 RGBA8888 (R first), converted on call.
pub fn dingbat_nds_top_rgba(st: &mut State) -> *const u32 {
    if st.state_kind != ekNDS {
        return core::ptr::null();
    }
    const n: usize = (NDS_W * NDS_SCREEN_H) as usize;
    let State { cores, nds_top_rgba, .. } = &mut *st;
    if nds_top_rgba.len() != n {
        nds_top_rgba.resize(n, 0);
    }
    let top = &cores.nds_().gpu.top;
    for i in 0..n {
        nds_top_rgba[i] = nds::nds::bgr555_to_rgba(top[i] & 0x7FFF);
    }
    nds_top_rgba.as_ptr()
}

/// HD 3D at k x (1 = off, 2..4): kept for later DS boots and applied to the
/// running game.
pub fn dingbat_nds_set_hd(st: &mut State, k: i32) {
    st.nds_hd_scale = (k as isize).clamp(1, 4);
    let hd = st.nds_hd_scale;
    if st.state_kind != ekNDS || st.cores.nds_().hd_scale() == hd {
        return;
    }
    st.cores.nds_().set_hd_scale(hd);
    nds_apply_raster(st);
    st.cores.nds_().hd_restart();
    present_live(st);
}

/// The 3D rasteriser's threads at HD scale `hd` on a host with `perf_cores`
/// performance cores (0: unknown), the emulation thread counted (it takes
/// bands too). Mac, mean ms per frame, 1/2/4 threads: Dark Dawn 1x 6.36/6.25/
/// 6.21, 2x 7.89/7.41/7.18, 4x 11.07/9.61/8.91; SoulSilver 1x 1.79/1.65/1.58,
/// 4x 6.63/4.59/3.71. At 1x a second core buys under 0.2 ms.
pub fn nds_raster_policy(hd: isize, perf_cores: isize) -> isize {
    let want: isize = if hd <= 1 { 1 } else { 4 };
    let room = if perf_cores > 0 { perf_cores } else { 2 };
    want.clamp(1, room.max(1))
}

fn nds_apply_raster(st: &mut State) {
    let n = if st.nds_raster_threads > 0 {
        st.nds_raster_threads
    } else {
        nds_raster_policy(st.nds_hd_scale, st.perf_cores)
    };
    // (not state_kind: nds_build runs before the DS is the running core)
    if let Some(ds) = st.cores.state_nds.as_deref_mut() {
        ds.gpu3d.set_raster_threads(n as usize);
    }
}

/// The DS 3D rasteriser's threads: 0 picks by scale, n > 0 that many (at
/// most 8). Kept for later DS boots, applied to the running game. The
/// picture is the same either way.
pub fn dingbat_nds_set_raster_threads(st: &mut State, n: i32) {
    st.nds_raster_threads = (n as isize).clamp(0, 8);
    nds_apply_raster(st);
}

/// The threads the running DS game's 3D is drawn on (1 with none running).
pub fn dingbat_nds_raster_threads(st: &mut State) -> i32 {
    if st.state_kind == ekNDS { st.cores.nds_().gpu3d.raster.threads as i32 } else { 1 }
}

/// The HD scale the running DS game draws at (1 = none); with no DS game,
/// the one the next boots get.
pub fn dingbat_nds_hd_scale(st: &mut State) -> i32 {
    if st.state_kind == ekNDS { st.cores.nds_().hd_scale() as i32 } else { st.nds_hd_scale as i32 }
}

/// The HD composite (top over bottom, BGR555); nil with HD off or no DS game.
pub fn dingbat_nds_hd_fb(st: &mut State) -> *const u16 {
    if st.state_kind != ekNDS || st.nds_hd_composite.is_empty() {
        core::ptr::null()
    } else {
        st.nds_hd_composite.as_ptr()
    }
}

pub fn dingbat_nds_hd_fb_width(st: &mut State) -> i32 {
    if st.state_kind != ekNDS || st.nds_hd_composite.is_empty() { 0 } else { (NDS_W * st.nds_hd_k) as i32 }
}

pub fn dingbat_nds_hd_fb_height(st: &mut State) -> i32 {
    if st.state_kind != ekNDS || st.nds_hd_composite.is_empty() { 0 } else { (NDS_H * st.nds_hd_k) as i32 }
}

// --- 3D on the host GPU (docs/nds/gpu3d.md): the web's nds_gpu_* exports,
// read by the app's Metal renderer after each frame. nil / 0 with no DS game.

pub fn dingbat_nds_set_gpu(st: &mut State, on: i32) {
    let was = st.nds_gpu_on;
    st.nds_gpu_on = on != 0;
    if st.state_kind == ekNDS {
        // (turned on: there is no export of the frame shown yet, the core's
        // screens are the picture until a frame runs)
        if st.nds_gpu_on && !was {
            st.nds_screens_replaced_at = st.cores.nds_().gpu.gpu_frames;
        }
        let on = st.nds_gpu_on;
        st.cores.nds_().set_gpu_export(on);
    }
}

pub fn dingbat_nds_set_gpu_skip(st: &mut State, on: i32) {
    st.nds_gpu_skip = on != 0;
    if st.state_kind == ekNDS {
        let v = st.nds_gpu_skip;
        st.cores.nds_().set_gpu_skip(v);
    }
}

pub fn dingbat_nds_set_gpu_handback(st: &mut State, on: i32) {
    st.nds_gpu_handback = on != 0;
    if st.state_kind == ekNDS {
        let v = st.nds_gpu_handback;
        st.cores.nds_().set_gpu_handback(v);
    }
}

/// Nim `ndsGpuReady`: the running DS core, when its export is on.
fn nds_gpu_ready(st: &mut State) -> Option<&mut Nds> {
    if st.state_kind != ekNDS {
        return None;
    }
    let n = st.cores.nds_();
    if n.gpu.gpu_on { Some(n) } else { None }
}

pub fn dingbat_nds_gpu_frames(st: &mut State) -> i32 {
    match nds_gpu_ready(st) {
        None => 0,
        Some(n) => n.gpu.gpu_frames as i32,
    }
}

pub fn dingbat_nds_gpu_frame_cpu(st: &mut State) -> i32 {
    if nds_gpu_ready(st).map_or(false, |n| n.gpu.gpu_frame_cpu) { 1 } else { 0 }
}

pub fn dingbat_nds_gpu_scene(st: &mut State) -> *const u32 {
    match nds_gpu_ready(st) {
        Some(n) if !n.gpu3d.gpu_scene.is_empty() => n.gpu3d.gpu_scene.as_ptr(),
        _ => core::ptr::null(),
    }
}

pub fn dingbat_nds_gpu_scene_len(st: &mut State) -> i32 {
    match nds_gpu_ready(st) {
        None => 0,
        Some(n) => n.gpu3d.gpu_scene.len() as i32,
    }
}

pub fn dingbat_nds_gpu_late_count(st: &mut State) -> i32 {
    match nds_gpu_ready(st) {
        Some(n) if n.gpu3d.gpu_late_frame == n.gpu.gpu_frames => n.gpu3d.gpu_late.len() as i32,
        _ => 0,
    }
}

/// Nim `ndsLateOk(i)`.
fn nds_late_ok(st: &mut State, i: i32) -> Option<&mut Nds> {
    let n = nds_gpu_ready(st)?;
    if i >= 0 && (i as usize) < n.gpu3d.gpu_late.len() && !n.gpu3d.gpu_late[i as usize].is_empty() {
        Some(n)
    } else {
        None
    }
}

pub fn dingbat_nds_gpu_late(st: &mut State, i: i32) -> *const u32 {
    match nds_late_ok(st, i) {
        Some(n) => n.gpu3d.gpu_late[i as usize].as_ptr(),
        None => core::ptr::null(),
    }
}

pub fn dingbat_nds_gpu_late_len(st: &mut State, i: i32) -> i32 {
    match nds_late_ok(st, i) {
        Some(n) => n.gpu3d.gpu_late[i as usize].len() as i32,
        None => 0,
    }
}

pub fn dingbat_nds_gpu_late_line(st: &mut State, i: i32) -> i32 {
    match nds_late_ok(st, i) {
        Some(n) => n.gpu3d.gpu_late_line[i as usize] as i32,
        None => 0,
    }
}

pub fn dingbat_nds_gpu_tex(st: &mut State) -> *const u8 {
    match nds_gpu_ready(st) {
        Some(n) if !n.gpu3d.gpu_tex.is_empty() => n.gpu3d.gpu_tex.as_ptr(),
        _ => core::ptr::null(),
    }
}

pub fn dingbat_nds_gpu_pal(st: &mut State) -> *const u8 {
    match nds_gpu_ready(st) {
        Some(n) if !n.gpu3d.gpu_pal.is_empty() => n.gpu3d.gpu_pal.as_ptr(),
        _ => core::ptr::null(),
    }
}

/// Engine A's planes (second: gpu_valid's), 256 x 192 x 4 words.
pub fn dingbat_nds_gpu_plane(st: &mut State, second: i32) -> *const u32 {
    match nds_gpu_ready(st) {
        None => core::ptr::null(),
        Some(n) => {
            if second != 0 {
                if n.gpu.gpu_plane2.is_empty() { core::ptr::null() } else { n.gpu.gpu_plane2.as_ptr() }
            } else if n.gpu.gpu_plane.is_empty() {
                core::ptr::null()
            } else {
                n.gpu.gpu_plane.as_ptr()
            }
        }
    }
}

pub fn dingbat_nds_gpu_epoch(_st: &mut State) -> u32 {
    nds::gpu::epoch()
}

/// Per row of dingbat_nds_gpu_plane(second), the epoch + 1 it was last
/// written at.
pub fn dingbat_nds_gpu_rows(st: &mut State, second: i32) -> *const u32 {
    match nds_gpu_ready(st) {
        None => core::ptr::null(),
        Some(n) => {
            if second != 0 {
                n.gpu.gpu_row2_at.as_ptr()
            } else {
                n.gpu.gpu_row_at.as_ptr()
            }
        }
    }
}

pub fn dingbat_nds_gpu_lines(st: &mut State) -> *const u32 {
    match nds_gpu_ready(st) {
        Some(n) if !n.gpu.gpu_lines.is_empty() => n.gpu.gpu_lines.as_ptr(),
        _ => core::ptr::null(),
    }
}

/// 1 while the export is of the frame the core's screens show.
/// A switched-off DS shows its own (black) screens.
pub fn dingbat_nds_gpu_current(st: &mut State) -> i32 {
    let at = st.nds_screens_replaced_at;
    match nds_gpu_ready(st) {
        Some(n) => {
            if n.gpu.gpu_frames > 0 && !n.powered_off() && n.gpu.gpu_frames != at {
                1
            } else {
                0
            }
        }
        None => 0,
    }
}

/// The host GPU's 1x screens (256x192 BGR555 each) into the core's.
pub fn dingbat_nds_put_screens(st: &mut State, top: Option<&[u16]>, bottom: Option<&[u16]>) {
    let (Some(top), Some(bottom)) = (top, bottom) else { return };
    if st.state_kind != ekNDS {
        return;
    }
    const SCREEN: usize = (NDS_W * NDS_SCREEN_H) as usize;
    let n = st.cores.nds_();
    n.gpu.top[..SCREEN].copy_from_slice(&top[..SCREEN]);
    n.gpu.bottom[..SCREEN].copy_from_slice(&bottom[..SCREEN]);
    present_frame(st);
}

pub fn dingbat_nds_frame_count(st: &mut State) -> i32 {
    if st.state_kind == ekNDS { st.cores.nds_().gpu.frame_count as i32 } else { 0 }
}

pub fn dingbat_fb_width(st: &mut State) -> i32 {
    (match st.state_kind {
        ekGB => GB_W,
        ekNDS => NDS_W,
        _ => GBA_W,
    }) as i32
}

pub fn dingbat_fb_height(st: &mut State) -> i32 {
    (match st.state_kind {
        ekGB => GB_H,
        ekNDS => NDS_H,
        _ => GBA_H,
    }) as i32
}

/// 1 if the last GBA frame was unchanged (render skip) and no LCD response
/// is settling, so the shell may skip the upload.
pub fn dingbat_frame_static(st: &mut State) -> i32 {
    if st.state_kind == ekGBA && st.cores.gba_().ppu.frame_static && !st.lcd_on { 1 } else { 0 }
}

pub fn dingbat_panel_gbc(st: &mut State) -> i32 {
    if st.state_kind == ekGB { 1 } else { 0 }
}

// --- Video options ---

/// Rebuilds the thumbnail tables; the shader reads its own flag.
pub fn dingbat_set_color_correction(st: &mut State, on: i32) {
    st.color_correct = on != 0;
    let cc = st.color_correct;
    build_color_luts(st, cc);
    sync_lcd_panel(st);
}

pub fn dingbat_set_lcd_response(st: &mut State, on: i32) {
    st.lcd_on = on != 0;
    sync_lcd_panel(st);
    st.lcd_resp.reset();
}

// --- Super Game Boy ---

/// Consulted at the next load; the cart header still decides.
pub fn dingbat_set_sgb(st: &mut State, on: i32) {
    st.opt_sgb = on != 0;
}

pub fn dingbat_set_sgb_border(st: &mut State, on: i32) {
    st.opt_sgb_border = on != 0;
}

fn solo_gb_sgb(st: &mut State) -> Option<&mut Gb> {
    if st.state_kind != ekGB {
        return None;
    }
    let g = st.cores.gb()?;
    if g.sgb_active() { Some(g) } else { None }
}

pub fn dingbat_sgb_active(st: &mut State) -> i32 {
    if solo_gb_sgb(st).is_some() { 1 } else { 0 }
}

/// 1 when a border has been transferred AND the shell wants it shown.
pub fn dingbat_sgb_border(st: &mut State) -> i32 {
    let want = st.opt_sgb_border;
    if st.state_kind == ekGB && want {
        if let Some(g) = st.cores.gb() {
            if g.sgb_has_border() {
                return 1;
            }
        }
    }
    0
}

/// 256x224 BGR555, bit 15 = opaque.
pub fn dingbat_sgb_border_ptr(st: &mut State) -> *const u16 {
    match solo_gb_sgb(st) {
        Some(g) => g.sgb_border_ptr().as_ptr(),
        None => core::ptr::null(),
    }
}

pub fn dingbat_sgb_border_gen(st: &mut State) -> i32 {
    match solo_gb_sgb(st) {
        Some(g) => g.sgb_border_gen() as i32,
        None => 0,
    }
}

pub fn dingbat_sgb_backdrop(st: &mut State) -> i32 {
    match solo_gb_sgb(st) {
        Some(g) => g.sgb_backdrop() as i32,
        None => 0,
    }
}

// --- Ambient-glow sampler (dingbat_wasm.nim's wasm_glow_sample) ---

/// Straight 5->8 bit: border art and the backdrop are SNES output and the
/// shader does not correct them either.
#[inline(always)]
fn unpack(v: u16) -> u32 {
    let r = (v & 0x1F) as u32;
    let g = ((v >> 5) & 0x1F) as u32;
    let b = ((v >> 10) & 0x1F) as u32;
    0xFF000000u32 | ((b * 255 / 31) << 16) | ((g * 255 / 31) << 8) | (r * 255 / 31)
}

/// Point-sample the composited picture into a gw x gh RGBA8888 buffer (R
/// first in memory). One sample per cell.
pub fn dingbat_glow_sample(
    st: &mut State,
    gw: i32,
    gh: i32,
    remap: i32,
    p0: u32,
    p1: u32,
    p2: u32,
    p3: u32,
) -> *const u32 {
    if gw <= 0 || gh <= 0 {
        return core::ptr::null();
    }
    if live_fb(st).is_none() {
        return core::ptr::null();
    }
    let (gw, gh) = (gw as isize, gh as isize);
    if st.glow_buffer.len() as isize != gw * gh {
        st.glow_buffer.resize((gw * gh) as usize, 0);
    }
    if st.state_kind == ekNDS {
        // The 256x384 composite, straight 5->8 bit (no panel model, no shades).
        let State { nds_composite, glow_buffer, .. } = &mut *st;
        let fb = &nds_composite[..];
        for y in 0..gh {
            let oy = ((2 * y + 1) * NDS_H) / (2 * gh);
            for x in 0..gw {
                let ox = ((2 * x + 1) * NDS_W) / (2 * gw);
                glow_buffer[(y * gw + x) as usize] =
                    nds::nds::bgr555_to_rgba(fb[(oy * NDS_W + ox) as usize] & 0x7FFFu16);
            }
        }
        return glow_buffer.as_ptr();
    }
    let is_gb = st.state_kind == ekGB;
    let game_w = if is_gb { GB_W } else { GBA_W };
    let game_h = if is_gb { GB_H } else { GBA_H };
    let border = dingbat_sgb_border(st) != 0;
    let out_w = if border { gb::SGB_BORDER_W as isize } else { game_w };
    let out_h = if border { gb::SGB_BORDER_H as isize } else { game_h };
    let off_x = if border { (gb::SGB_BORDER_W as isize - GB_W) / 2 } else { 0 };
    let off_y = if border { (gb::SGB_BORDER_H as isize - GB_H) / 2 } else { 0 };
    // PORT: Nim reads the border through its pointer while it reads the
    // framebuffer; here it is copied first (both belong to the GB core).
    let bp: Vec<u16> = if border { st.cores.gb_().sgb_border_ptr().to_vec() } else { Vec::new() };
    let backdrop = if border { st.cores.gb_().sgb_backdrop() } else { 0u16 };
    let State { state_kind, cores, nds_composite, glow_buffer, color_lut_gba, color_lut_gbc, .. } = &mut *st;
    let lut = if is_gb { &color_lut_gbc[..] } else { &color_lut_gba[..] };
    let fb = live_fb_of(*state_kind, cores, nds_composite).unwrap();
    for y in 0..gh {
        let oy = ((2 * y + 1) * out_h) / (2 * gh);
        for x in 0..gw {
            let ox = ((2 * x + 1) * out_w) / (2 * gw);
            let px: u32;
            if border && (bp[(oy * gb::SGB_BORDER_W as isize + ox) as usize] & 0x8000u16) != 0 {
                px = unpack(bp[(oy * gb::SGB_BORDER_W as isize + ox) as usize] & 0x7FFFu16);
            } else {
                let gx = ox - off_x;
                let gy = oy - off_y;
                if gx >= 0 && gx < game_w && gy >= 0 && gy < game_h {
                    let raw = fb[(gy * game_w + gx) as usize] & 0x7FFFu16;
                    // A chosen shade palette is already display space, so it bypasses
                    // the panel model here as in the shader.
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
            glow_buffer[(y * gw + x) as usize] = px;
        }
    }
    glow_buffer.as_ptr()
}

/// The presented picture's width: 256 with an SGB border, else the game's.
pub fn dingbat_out_width(st: &mut State) -> i32 {
    if dingbat_sgb_border(st) != 0 { gb::SGB_BORDER_W as i32 } else { dingbat_fb_width(st) }
}

pub fn dingbat_out_height(st: &mut State) -> i32 {
    if dingbat_sgb_border(st) != 0 { gb::SGB_BORDER_H as i32 } else { dingbat_fb_height(st) }
}

// --- System options (next core construction) ---

pub fn dingbat_set_gba_bios_mode(st: &mut State, mode: i32) {
    st.opt_gba_bios_mode = mode.clamp(0, 2);
}

pub fn dingbat_set_gba_run_bios(st: &mut State, on: i32) {
    st.opt_gba_run_bios = on != 0;
}

pub fn dingbat_set_gb_model(st: &mut State, model: i32) {
    st.opt_gb_model = model.clamp(0, 2);
}

/// Remembered for later cores and applied to the live one.
pub fn dingbat_set_mp2k_hle(st: &mut State, on: i32) {
    st.opt_mp2k_hle = on != 0;
    // Not onto a linked core: the HLE runs in place of the game's own mixer
    // code, so switching it mid-session would desync the friend.
    if st.state_kind == ekGBA && st.cores.gba().is_some() && !core_shared(st) {
        let v = st.opt_mp2k_hle;
        st.cores.gba_().mp2k_hle = v;
    }
}

pub fn dingbat_set_fifo_interp(st: &mut State, on: i32) {
    st.opt_fifo_interp = on != 0;
    if st.state_kind == ekGBA {
        let v = st.opt_fifo_interp;
        if let Some(g) = st.cores.gba() {
            g.set_fifo_interp(v);
        }
    }
}

pub fn dingbat_mp2k_available(st: &mut State) -> i32 {
    if st.state_kind == ekGBA {
        if let Some(g) = st.cores.gba() {
            if g.mp2k.as_ref().map_or(false, |m| m.engaged) {
                return 1;
            }
        }
    }
    0
}

pub fn dingbat_hle_audio_active(st: &mut State) -> i32 {
    if st.state_kind != ekGBA {
        return 0;
    }
    let Some(g) = st.cores.gba() else { return 0 };
    if !g.mp2k_hle {
        return 0;
    }
    if g.mp2k.as_ref().map_or(false, |m| m.engaged) && g.mixer_live() {
        return 1;
    }
    if g.gs_bon.as_ref().map_or(false, |b| b.engaged) {
        return 1;
    }
    0
}

// --- Input ---

/// The app's input ids to the DS's buttons (web: NdsUtil.FROM_APP).
const NDS_BUTTON_OF: [NdsButton; 12] = [nbUp, nbDown, nbLeft, nbRight, nbA, nbB, nbSelect, nbStart, nbL, nbR, nbX, nbY];

/// input_id: 0 UP, 1 DOWN, 2 LEFT, 3 RIGHT, 4 A, 5 B, 6 SELECT, 7 START,
/// 8 L, 9 R; 10 X and 11 Y for a DS game (ignored elsewhere).
pub fn dingbat_set_input(st: &mut State, input_id: i32, pressed: i32) {
    if st.state_kind == ekNDS {
        if input_id >= 0 && input_id <= NDS_BUTTON_OF.len() as i32 - 1 {
            st.cores.nds_().set_button(NDS_BUTTON_OF[input_id as usize], pressed != 0);
        }
        return;
    }
    if input_id < 0 || input_id > Input::COUNT as i32 - 1 || core_shared(st) {
        return;
    }
    let inp = Input::from_ord(input_id as isize).unwrap();
    let down = pressed != 0;
    if down {
        st.clip_cur_buttons |= 1u16 << input_id;
    } else {
        st.clip_cur_buttons &= !(1u16 << input_id);
    }
    // During a clip replay the input log owns the core; the live mask is
    // re-applied when it ends.
    if st.clip_replaying {
        return;
    }
    match st.state_kind {
        ekGBA => st.cores.gba_().handle_input(inp, down),
        ekGB => st.cores.gb_().handle_input(inp, down),
        ekNDS | ekNone => {}
    }
}

/// The stylus on the bottom screen: x 0..255, y 0..191 (clamped), down 0/1.
/// A closed lid has no touch screen to reach.
pub fn dingbat_nds_touch(st: &mut State, x: i32, y: i32, down: i32) {
    if st.state_kind != ekNDS {
        return;
    }
    let d = down != 0 && !st.nds_lid_closed;
    st.cores.nds_().set_touch(x as isize, y as isize, d);
}

/// Close (1) or open (0) the hinge. Every boot starts open; a state load
/// tells the core the lid as last set here.
pub fn dingbat_nds_set_lid(st: &mut State, closed: i32) {
    st.nds_lid_closed = closed != 0;
    if st.state_kind != ekNDS {
        return;
    }
    let c = st.nds_lid_closed;
    if c {
        st.cores.nds_().set_touch(0, 0, false);
    }
    st.cores.nds_().set_lid(c);
}

/// Queue mono int16 microphone samples at `rate` Hz behind what is queued.
pub fn dingbat_nds_push_mic(st: &mut State, samples: Option<&[i16]>, rate: i32) {
    if let Some(samples) = samples {
        if st.state_kind == ekNDS && !samples.is_empty() && rate > 0 {
            st.cores.nds_().push_mic(samples, rate as u32);
        }
    }
}

/// 1 once the program has shut the DS down.
pub fn dingbat_nds_powered_off(st: &mut State) -> i32 {
    if st.state_kind == ekNDS && st.cores.nds_().powered_off() { 1 } else { 0 }
}

/// 1 while the GBA is in Stop mode or the DS sleeps, for a UI badge.
pub fn dingbat_is_stopped(st: &mut State) -> i32 {
    if st.state_kind == ekNDS {
        return if st.cores.nds_().asleep() { 1 } else { 0 };
    }
    if st.state_kind == ekGBA && st.cores.gba().map_or(false, |g| g.cpu.stopped) { 1 } else { 0 }
}

/// 1 while the cart's rumble motor is on. A faulted core's motor is off.
pub fn dingbat_rumble(st: &mut State) -> i32 {
    if faulted(st) {
        0
    } else if st.state_kind == ekGB && st.cores.gb().map_or(false, |g| g.cartridge.mbc_rumble()) {
        1
    } else if st.state_kind == ekGBA && st.cores.gba().map_or(false, |g| g.gpio_rumble()) {
        1
    } else {
        0
    }
}

/// Accelerometer input, -1..1 per axis; for a gyro cart x is the rotation rate.
pub fn dingbat_set_tilt(st: &mut State, x: f64, y: f64) {
    if st.state_kind == ekGB && st.cores.gb().is_some() {
        st.cores.gb_().cartridge.set_accelerometer(x, y);
    } else if st.state_kind == ekGBA && st.cores.gba().is_some() {
        let g = st.cores.gba_();
        if g.bus.tilt_present {
            g.bus.tilt_in_x = x;
            g.bus.tilt_in_y = y;
        } else if g.bus.gpio.gyro_present {
            g.bus.gpio.gyro_z = x;
        }
    }
}

/// 0 = none, 1 = tilt/accelerometer (MBC7, GBA tilt), 2 = gyro rate sensor.
pub fn dingbat_cart_has_tilt(st: &mut State) -> i32 {
    let kind = st.state_kind;
    if kind == ekGB && st.cores.gb().map_or(false, |g| matches!(g.cartridge.kind, gb::MbcKind::Mbc7(_))) {
        1
    } else if kind == ekGBA && st.cores.gba().map_or(false, |g| g.bus.tilt_present) {
        1
    } else if kind == ekGBA && st.cores.gba().map_or(false, |g| g.bus.gpio.gyro_present) {
        2
    } else {
        0
    }
}

// --- Game Boy Camera ---
const CAM_SRC_W: isize = 128;
const CAM_SRC_H: isize = 120;

thread_local! {
    /// Nim `cameraFrame`. PORT: apart from State, since the sensor callback
    /// reads it while a frame runs.
    pub static CAMERA_FRAME: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn camera_source_from_buffer(x: isize, y: isize) -> u8 {
    CAMERA_FRAME.with_borrow(|f| {
        if f.len() as isize == CAM_SRC_W * CAM_SRC_H { f[(y * CAM_SRC_W + x) as usize] } else { 0x80u8 }
    })
}

pub fn dingbat_cart_has_camera(st: &mut State) -> i32 {
    if st.state_kind == ekGB
        && st.cores.gb().map_or(false, |g| matches!(g.cartridge.kind, gb::MbcKind::PocketCamera(_)))
    {
        1
    } else {
        0
    }
}

/// Point the emulated sensor at dingbat_camera_frame (128x120 luminance,
/// 255 = bright). Returns the buffer's length.
pub fn dingbat_camera_attach(st: &mut State) -> i32 {
    if st.state_kind != ekGB || st.cores.gb().is_none() {
        return 0;
    }
    CAMERA_FRAME.with_borrow_mut(|f| {
        if f.len() as isize != CAM_SRC_W * CAM_SRC_H {
            *f = vec![0x80u8; (CAM_SRC_W * CAM_SRC_H) as usize];
        }
    });
    st.cores.gb_().cartridge.set_camera_source(Some(camera_source_from_buffer));
    CAMERA_FRAME.with_borrow(|f| f.len() as i32)
}

pub fn dingbat_camera_frame(_st: &mut State) -> *mut u8 {
    CAMERA_FRAME.with_borrow_mut(|f| if !f.is_empty() { f.as_mut_ptr() } else { core::ptr::null_mut() })
}

// --- Game Boy Printer ---

/// Finished prints waiting to be taken.
pub fn dingbat_printer_poll(st: &mut State) -> i32 {
    match st.cores.printer() {
        Some(p) => p.outbox.len() as i32,
        None => 0,
    }
}

/// Pop the oldest print into a grayscale buffer (160 x h, 255 = white).
/// Returns h, 0 when nothing is waiting.
pub fn dingbat_printer_take(st: &mut State) -> i32 {
    let State { cores, printer_take_buf, .. } = &mut *st;
    let Some(p) = cores.printer() else { return 0 };
    if p.outbox.is_empty() {
        return 0;
    }
    let shades = p.outbox.remove(0);
    const GRAY: [u8; 4] = [255u8, 170, 85, 0];
    printer_take_buf.resize(shades.len(), 0);
    for i in 0..shades.len() {
        printer_take_buf[i] = GRAY[(shades[i] & 3) as usize];
    }
    (shades.len() / 160) as i32
}

pub fn dingbat_printer_take_ptr(st: &mut State) -> *const u8 {
    if !st.printer_take_buf.is_empty() { st.printer_take_buf.as_ptr() } else { core::ptr::null() }
}

// --- Saves ---

/// Call on scenePhase background/exit and before reading the .sav file: the
/// file is on disk when it returns.
pub fn dingbat_flush_save(st: &mut State) {
    flush_current_save(st);
}

/// dingbat_flush_save without waiting for the file: for a checkpoint during
/// play, which calls dingbat_writer_drain off the display tick before it
/// reads the file.
pub fn dingbat_flush_save_queued(st: &mut State) {
    note_writes(st);
    flush_queued(st);
}

// --- Audio ---

/// volume 0..100; at 100 unmuted samples pass through bit-identical.
pub fn dingbat_set_volume(st: &mut State, volume: i32, mute: i32) {
    st.opt_volume = volume.clamp(0, 100);
    st.opt_mute = mute != 0;
    apply_audio(st);
}

/// Bit i mutes channel i: Square 1, Square 2, Wave, Noise, Sample A,
/// Sample B. Output only; kept across loads.
pub fn dingbat_set_channel_mutes(st: &mut State, bits: i32) {
    st.chan_mutes = bits;
    apply_channel_mutes(st);
}

/// Disables audio-sync pacing (the APU then keeps only the freshest samples).
pub fn dingbat_set_fast_forward(st: &mut State, enabled: i32) {
    st.opt_fast_forward = enabled != 0;
    apply_audio(st);
}

/// 2x: the APU drops every other sample (or time-stretches with pitch
/// correction), so audio pacing runs the game at double speed.
pub fn dingbat_set_turbo(st: &mut State, on: i32) {
    st.opt_turbo = on != 0;
    apply_audio(st);
}

/// Half speed: each sample is queued twice.
pub fn dingbat_set_slowmo(_st: &mut State, on: i32) {
    audio::dingbat_audio_set_stretch(if on != 0 { 1 } else { 0 });
}

pub fn dingbat_set_pitch_correct_ff(st: &mut State, on: i32) {
    st.opt_pitch_correct = on != 0;
    apply_audio(st);
}

/// 1 when synced audio is buffered comfortably ahead of playback.
pub fn dingbat_audio_ahead(st: &mut State) -> i32 {
    let ahead = match st.state_kind {
        ekGBA => st.cores.gba_().audio_ahead(),
        ekGB => st.cores.gb_().apu.audio_ahead(),
        ekNDS => nds_audio_ahead(st),
        ekNone => false,
    };
    if ahead { 1 } else { 0 }
}

// --- Save states ---
// Only valid at frame boundaries.

/// Serialize the full state into a retained buffer; its length, 0 when no
/// core runs, the DS is switched off or the core is faulted.
pub fn dingbat_state_size(st: &mut State) -> i32 {
    if faulted(st) {
        st.state_image = Vec::new();
        return 0;
    }
    st.state_image = match st.state_kind {
        ekGBA => pack_state(&st.cores.gba_().state_bytes(true)),
        ekGB => pack_state(&st.cores.gb_().state_bytes(true)),
        ekNDS => {
            let n = st.cores.nds_();
            if n.powered_off() { Vec::new() } else { pack_state(&n.state_bytes(true)) }
        }
        ekNone => Vec::new(),
    };
    st.state_image.len() as i32
}

/// dingbat_state_size without the payload hash and the deflate, which
/// dingbat_state_seal does on any thread: for a DS they took tens of ms of
/// the display tick on a phone. The image is at dingbat_state_data.
pub fn dingbat_state_open(st: &mut State) -> i32 {
    if faulted(st) {
        st.state_image = Vec::new();
        return 0;
    }
    let kind = st.state_kind;
    let cores = &mut st.cores;
    st.state_image = state_unhashed(|| match kind {
        ekGBA => cores.gba_().state_bytes(true),
        ekGB => cores.gb_().state_bytes(true),
        ekNDS => {
            let n = cores.nds_();
            if n.powered_off() { Vec::new() } else { n.state_bytes(true) }
        }
        ekNone => Vec::new(),
    });
    st.state_image.len() as i32
}

/// Room enough for dingbat_state_seal's result from an image of `len` bytes
/// (a larger one is reported, not cut).
pub fn dingbat_state_seal_bound(len: isize) -> isize {
    if len <= STATE_HEADER_SIZE { 0 } else { len + len / 4 + 1024 }
}

/// What dingbat_state_open left, hashed and deflated: the bytes
/// dingbat_state_size gives for that state. Empty for anything else. A pure
/// function of its input, for any thread.
pub fn dingbat_state_seal(image: &[u8]) -> Vec<u8> {
    seal_state(image).unwrap_or_default()
}

/// Pointer to the buffer produced by the last *_size() call.
pub fn dingbat_state_data(st: &mut State) -> *const u8 {
    if !st.state_image.is_empty() { st.state_image.as_ptr() } else { core::ptr::null() }
}

/// 1 on success; 0 on rejection with the core untouched. Success drops the
/// rewind ring unless keep_rewind.
pub fn dingbat_load_state(st: &mut State, data: Option<&[u8]>, keep_rewind: i32) -> i32 {
    set_last_state_error("");
    set_last_state_reject_kind(StateRejectKind::None);
    let Some(image) = data else { return 0 };
    if image.is_empty() || core_shared(st) {
        return 0;
    }
    let mut ok = false;
    // A state file is someone else's bytes: a check failing deep in the apply
    // leaves the core half-loaded, so it faults like a frame would.
    // PORT: the Rust loaders report a refusal as false and raise nothing.
    guard_core(st, |st| {
        ok = match st.state_kind {
            ekGBA => st.cores.gba_().load_state_bytes(image),
            ekGB => st.cores.gb_().load_state_bytes(image),
            ekNDS => st.cores.nds_().load_state_bytes(image),
            ekNone => false,
        };
        Ok(())
    });
    if ok {
        st.core_fault = String::new();
        st.last_fault_frame = -1; // the frame count does not follow a loaded state
        match caught(|| current_payload(st)) {
            Ok(p) => seg_begin(st, p),
            Err(_) => st.seg_ok = false,
        }
        if keep_rewind == 0 {
            if let Some(rw) = st.rewind_history.as_deref_mut() {
                rw.clear();
            }
        }
        if let Some(p) = st.cores.printer() {
            p.resync();
        }
        if st.state_kind == ekNDS {
            // The lid is where the app has it, not where the state had it.
            let c = st.nds_lid_closed;
            let n = st.cores.nds_();
            n.set_lid(c);
            if c {
                n.set_touch(0, 0, false);
            }
            n.spu.clear_samples();
        }
        nds_apply_raster(st);
        st.lcd_resp.reset();
        present_live(st);
    }
    if ok { 1 } else { 0 }
}

/// StateRejectKind ordinal: 0 none, 1 not a state, 2 wrong core, 3 wrong
/// ROM, 4 too new, 5 truncated, 6 corrupt, 7 no file, 8 incompatible.
pub fn dingbat_state_error_kind(_st: &mut State) -> i32 {
    last_state_reject_kind() as i32
}

pub fn dingbat_state_error(_st: &mut State) -> String {
    last_state_error()
}

// --- Rewind ---

/// Master switch; off frees the ring. cap_bytes > 0 sets the memory cap for
/// rings made from here on.
pub fn dingbat_set_rewind(st: &mut State, on: i32, cap_bytes: i32) {
    if cap_bytes > 0 {
        st.rewind_cap_bytes = cap_bytes as isize;
    }
    st.rewind_enabled = on != 0;
    if !st.rewind_enabled {
        st.rewind_history = None;
    } else if st.rewind_history.is_none() {
        st.rewind_history = new_ring(st);
    }
}

fn current_payload(st: &mut State) -> Vec<u8> {
    match st.state_kind {
        ekGBA => st.cores.gba().map_or(Vec::new(), |g| g.state_payload()),
        ekGB => st.cores.gb().map_or(Vec::new(), |g| g.state_payload()),
        ekNDS => st.cores.nds().map_or(Vec::new(), |n| n.state_payload(false)),
        ekNone => Vec::new(),
    }
}

/// `as_new` = false: a look at another moment and straight back, which
/// leaves the DS save chips' dirty flags as they were. Either way the live
/// core starts fresh from `payload`: the session replay's new start.
fn apply_payload(st: &mut State, payload: Vec<u8>, as_new: bool) -> Res<()> {
    match st.state_kind {
        ekGBA => {
            st.cores.gba_().apply_state_payload(&payload)?;
            seg_begin(st, payload);
        }
        ekGB => {
            st.cores.gb_().apply_state_payload(&payload)?;
            seg_begin(st, payload);
        }
        ekNDS => {
            if !st.cores.nds_().load_own_payload(&payload, as_new) {
                return Err(Fault::new("ValueError", &last_state_error()));
            }
            // The lid is where the app has it, not where the snapshot had it.
            let c = st.nds_lid_closed;
            let n = st.cores.nds_();
            n.set_lid(c);
            if c {
                n.set_touch(0, 0, false);
            }
            n.spu.clear_samples();
        }
        ekNone => {}
    }
    Ok(())
}

/// Step back one snapshot and present it. 1 when applied, 0 when history is
/// exhausted.
pub fn dingbat_rewind_pop(st: &mut State) -> i32 {
    if st.state_kind == ekNone || st.rewind_history.is_none() {
        return 0;
    }
    // PORT: a ring that cannot rebuild a snapshot (Nim raises out of the
    // export) gives 0.
    let Ok(snap) = st.rewind_history.as_deref_mut().unwrap().pop() else { return 0 };
    if snap.is_empty() {
        return 0;
    }
    if apply_payload(st, snap, true).is_err() {
        return 0;
    }
    present_live(st);
    1
}

/// Up to max_samples thumbnails spread evenly across history, newest first.
pub fn dingbat_rewind_scrub_generate(st: &mut State, max_samples: i32) -> i32 {
    st.scrub_thumbs = Vec::new();
    st.scrub_ids = Vec::new();
    if st.rewind_history.is_none() || st.state_kind == ekNone {
        return 0;
    }
    let rw = st.rewind_history.as_deref().unwrap();
    let count = rw.thumb_count();
    if count == 0 {
        return 0;
    }
    let n = isize::min(isize::max(1, max_samples as isize), count);
    for s in 0..n {
        let i = if n == 1 { 0 } else { s * (count - 1) / (n - 1) };
        let t = rw.thumb_at(i);
        if t.pixels.is_empty() {
            continue;
        }
        st.scrub_thumb_w = t.w;
        st.scrub_thumb_h = t.h;
        st.scrub_thumbs.extend_from_slice(&t.pixels);
        st.scrub_ids.push(rw.thumb_id(i));
    }
    st.scrub_ids.len() as i32
}

pub fn dingbat_rewind_scrub_thumb_w(st: &mut State) -> i32 {
    st.scrub_thumb_w as i32
}

pub fn dingbat_rewind_scrub_thumb_h(st: &mut State) -> i32 {
    st.scrub_thumb_h as i32
}

/// Packed BGR555 thumbnails, w*h*2 bytes each, in sample order.
pub fn dingbat_rewind_scrub_thumbs(st: &mut State) -> *const u8 {
    if !st.scrub_thumbs.is_empty() { st.scrub_thumbs.as_ptr() } else { core::ptr::null() }
}

/// Drops the pictures once the app has its images; the samples stay good.
pub fn dingbat_rewind_scrub_release(st: &mut State) {
    st.scrub_thumbs = Vec::new();
}

/// Age in tenths of a second.
pub fn dingbat_rewind_scrub_seconds_ago(st: &mut State, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= st.scrub_ids.len() || st.rewind_history.is_none() {
        return 0;
    }
    let rw = st.rewind_history.as_deref().unwrap();
    let index = rw.index_of_id(st.scrub_ids[sample as usize]);
    if index < 0 {
        return 0;
    }
    (index * rw.snapshot_interval() * 10 / 60) as i32
}

fn cart_save_bytes(st: &mut State) -> Vec<u8> {
    match st.state_kind {
        // PORT: a built GBA core always has its storage (Nim: `storage != nil`).
        ekGBA => st.cores.gba().map_or(Vec::new(), |g| g.storage.memory.clone()),
        ekGB => match st.cores.gb() {
            Some(g) if g.cartridge.has_battery => g.cartridge.ram.clone(),
            _ => Vec::new(),
        },
        ekNDS => st.cores.nds().map_or(Vec::new(), |n| n.nds_save_chip()),
        ekNone => Vec::new(),
    }
}

/// 1 when committing to `sample` would change the cartridge save data.
pub fn dingbat_rewind_scrub_save_differs(st: &mut State, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= st.scrub_ids.len() || st.rewind_history.is_none() {
        return 0;
    }
    let now = cart_save_bytes(st);
    if now.is_empty() {
        return 0;
    }
    let id = st.scrub_ids[sample as usize];
    let snap = st.rewind_history.as_deref().unwrap().snapshot_by_id(id).unwrap_or_default();
    if snap.is_empty() {
        return 0;
    }
    let stash = current_payload(st);
    if stash.is_empty() {
        return 0;
    }
    let differs = match apply_payload(st, snap, false) {
        Ok(()) => cart_save_bytes(st) != now,
        Err(_) => false,
    };
    let _ = apply_payload(st, stash, false);
    if differs { 1 } else { 0 }
}

/// Build the sample's full .state image into the dingbat_state_data()
/// buffer, put the live core back, and return the size (0 when gone).
pub fn dingbat_rewind_scrub_state_size(st: &mut State, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= st.scrub_ids.len() || st.rewind_history.is_none() {
        return 0;
    }
    // By absolute ID: a positional index would slide onto a different moment
    // if anything evicted since the strip was captured.
    let id = st.scrub_ids[sample as usize];
    let snap = st.rewind_history.as_deref().unwrap().snapshot_by_id(id).unwrap_or_default();
    if snap.is_empty() {
        return 0;
    }
    let stash = current_payload(st);
    st.state_image = Vec::new();
    st.state_image = match apply_payload(st, snap, false) {
        Ok(()) => match st.state_kind {
            ekGBA => pack_state(&st.cores.gba_().state_bytes(true)),
            ekGB => pack_state(&st.cores.gb_().state_bytes(true)),
            ekNDS => pack_state(&st.cores.nds_().state_bytes(true)),
            ekNone => Vec::new(),
        },
        Err(_) => Vec::new(),
    };
    if !stash.is_empty() {
        let _ = apply_payload(st, stash, false);
    }
    st.state_image.len() as i32
}

/// Rewind the live core to `sample` and drop every newer snapshot.
pub fn dingbat_rewind_commit(st: &mut State, sample: i32) -> i32 {
    if st.state_kind == ekNone || st.rewind_history.is_none() {
        return 0;
    }
    if sample < 0 || sample as usize >= st.scrub_ids.len() {
        return 0;
    }
    let id = st.scrub_ids[sample as usize];
    let frame = snapshot_frame(st, id);
    let snap = st.rewind_history.as_deref_mut().unwrap().rewind_to_id(id).unwrap_or_default();
    if snap.is_empty() {
        return 0;
    }
    if caught(|| apply_payload(st, snap, true)).and_then(|r| r).is_err() {
        return 0;
    }
    // A whole earlier moment: a fault is behind it, and so is the clip ring's
    // record of the frames after it.
    st.core_fault = String::new();
    if frame >= 0 {
        cut_timeline(st, frame);
    } else {
        let keep = (core::mem::take(&mut st.seg_payload), st.seg_ok); // the session replay starts here regardless
        clip_reset(st);
        (st.seg_payload, st.seg_ok) = keep;
        st.seg_frame = 0;
        st.last_fault_frame = -1;
    }
    if let Some(p) = st.cores.printer() {
        p.resync();
    }
    present_live(st);
    1
}

// --- Cheats ---

/// Replace the game's cheat list with `.cht` text. Newline-separated parse
/// errors ("name: message"), or "".
pub fn dingbat_load_cheats(st: &mut State, text: &str) -> String {
    st.cheat_err_buf = String::new();
    let shared = core_shared(st);
    let kind = st.state_kind;
    let has_eng = match kind {
        ekGBA => st.cores.gba().map_or(false, |g| g.cheats.is_some()),
        ekGB => st.cores.gb().map_or(false, |g| g.cheats.is_some()),
        ekNDS | ekNone => false,
    };
    if !has_eng || shared {
        return st.cheat_err_buf.clone();
    }
    match kind {
        ekGBA => {
            let g = st.cores.gba_();
            cheats::deserialize(g.cheats.as_deref_mut().unwrap(), text);
            g.refresh_cheat_rom_patches();
        }
        ekGB => {
            let g = st.cores.gb_();
            cheats::deserialize(g.cheats.as_deref_mut().unwrap(), text);
            g.refresh_cheat_rom_patches();
        }
        ekNDS | ekNone => {}
    }
    let State { cores, cheat_err_buf, .. } = &mut *st;
    let eng = match kind {
        ekGBA => cores.gba_().cheats.as_deref().unwrap(),
        _ => cores.gb_().cheats.as_deref().unwrap(),
    };
    for c in eng.cheats.iter() {
        if !c.error.is_empty() {
            if !cheat_err_buf.is_empty() {
                cheat_err_buf.push('\n');
            }
            cheat_err_buf.push_str(&format!("{}: {}", if !c.name.is_empty() { c.name.as_str() } else { "?" }, c.error));
        }
    }
    cheat_err_buf.clone()
}

// --- Retroactive clip capture ("Clip that!", dingbat_wasm.nim's clip_*) ---
// A ring of state anchors (one per second) plus a per-frame input log; replay
// from the anchor at or before the start rebuilds the frames the player saw.

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    zippy::compress(data, zippy::BEST_SPEED, zippy::dfZlib).expect("zippy")
}

fn zlib_uncompress(data: &[u8]) -> Res<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec_zlib(data).map_err(|e| Fault::new("ZippyError", &format!("{e:?}")))
}

fn clip_reset(st: &mut State) {
    st.clip_anchors.truncate(0);
    st.clip_anchor_bytes = 0;
    st.clip_inputs.truncate(0);
    st.clip_inputs_start = 0;
    st.clip_frame_index = 0;
    st.clip_cur_buttons = 0;
    st.clip_live_stash = Vec::new();
    st.clip_replaying = false;
    // The frame count restarts with no fresh start under it (a link session's
    // cores): the session replay has nothing to replay from until one comes.
    st.seg_ok = false;
}

// The cap is the states' alone: the pictures are not to cut the window short.
fn clip_anchor_size(a: &ClipAnchor) -> isize {
    a.packed.len() as isize
}

fn clip_note_frame(st: &mut State) {
    // Once per canonical frame before it steps: an anchor every second, the
    // held buttons every frame, and eviction past the window or the budget.
    if st.clip_replaying || matches!(st.state_kind, ekNone | ekNDS) {
        return; // no clips on the DS
    }
    if st.clip_frame_index % CLIP_SNAP_INTERVAL == 0 {
        let payload = current_payload(st);
        if !payload.is_empty() {
            let mut a =
                ClipAnchor { frame: st.clip_frame_index, packed: zlib_compress(&payload), ..Default::default() };
            let (w, h) = if st.state_kind == ekGB { (GB_W, GB_H) } else { (GBA_W, GBA_H) };
            let fb = live_fb(st).unwrap();
            a.thumb = zlib_compress(&bgr555_bytes(&fb[..(w * h) as usize]));
            a.tw = w;
            a.th = h;
            st.clip_anchor_bytes += clip_anchor_size(&a);
            st.clip_anchors.push(a);
        }
    }
    st.clip_inputs.push(st.clip_cur_buttons);
    let m = if st.ahead_frame { st.clip_cur_buttons | SEG_AHEAD } else { st.clip_cur_buttons };
    seg_note(st, m);
    st.clip_frame_index += 1;
    let oldest = st.clip_frame_index - CLIP_MAX_FRAMES;
    while st.clip_anchors.len() > 1 && st.clip_anchors[1].frame <= oldest {
        st.clip_anchor_bytes -= clip_anchor_size(&st.clip_anchors[0]);
        st.clip_anchors.remove(0);
    }
    while st.clip_anchors.len() > 1 && st.clip_anchor_bytes > st.clip_cap_bytes {
        st.clip_anchor_bytes -= clip_anchor_size(&st.clip_anchors[0]);
        st.clip_anchors.remove(0);
    }
    if !st.clip_anchors.is_empty() && st.clip_inputs_start < st.clip_anchors[0].frame {
        let drop = st.clip_anchors[0].frame - st.clip_inputs_start;
        if drop > 0 && drop <= st.clip_inputs.len() as isize {
            st.clip_inputs.drain(..drop as usize);
            st.clip_inputs_start += drop;
        }
    }
}

fn clip_apply_payload(st: &mut State, payload: Vec<u8>) -> bool {
    match apply_payload(st, payload, true) {
        Ok(()) => st.state_kind != ekNone,
        Err(_) => false,
    }
}

fn clip_set_buttons(st: &mut State, mask: u16) {
    for i in 0..Input::COUNT {
        let down = (mask & (1u16 << i)) != 0;
        let inp = Input::from_ord(i as isize).unwrap();
        match st.state_kind {
            ekGBA => st.cores.gba_().handle_input(inp, down),
            ekGB => st.cores.gb_().handle_input(inp, down),
            ekNDS | ekNone => {}
        }
    }
}

pub fn dingbat_set_clip_cap(st: &mut State, bytes: i32) {
    if bytes > 0 {
        st.clip_cap_bytes = bytes as isize;
    }
}

/// How far back a clip may start, in frames.
pub fn dingbat_clip_history_frames(st: &mut State) -> i32 {
    if st.state_kind == ekNone || st.clip_anchors.is_empty() {
        return 0;
    }
    (st.clip_frame_index - st.clip_anchors[0].frame) as i32
}

/// Up to max_samples anchor thumbnails spread across the window, newest
/// first. Returns the count.
pub fn dingbat_clip_scrub_generate(st: &mut State, max_samples: i32) -> i32 {
    st.clip_strip_thumbs = Vec::new();
    st.clip_strip_ago = Vec::new();
    if st.state_kind == ekNone {
        return 0;
    }
    let mut usable: Vec<usize> = Vec::new();
    for i in (0..st.clip_anchors.len()).rev() {
        if !st.clip_anchors[i].thumb.is_empty() {
            usable.push(i);
        }
    }
    if usable.is_empty() {
        return 0;
    }
    let n = isize::min(isize::max(1, max_samples as isize), usable.len() as isize);
    for s in 0..n {
        let i = usable[if n == 1 { 0 } else { (s * (usable.len() as isize - 1) / (n - 1)) as usize }];
        let Ok(pixels) = zlib_uncompress(&st.clip_anchors[i].thumb) else { continue };
        st.clip_strip_w = st.clip_anchors[i].tw;
        st.clip_strip_h = st.clip_anchors[i].th;
        st.clip_strip_thumbs.extend_from_slice(&pixels);
        st.clip_strip_ago.push(st.clip_frame_index - st.clip_anchors[i].frame);
    }
    st.clip_strip_ago.len() as i32
}

pub fn dingbat_clip_scrub_thumb_w(st: &mut State) -> i32 {
    st.clip_strip_w as i32
}

pub fn dingbat_clip_scrub_thumb_h(st: &mut State) -> i32 {
    st.clip_strip_h as i32
}

pub fn dingbat_clip_scrub_thumbs(st: &mut State) -> *const u8 {
    if !st.clip_strip_thumbs.is_empty() { st.clip_strip_thumbs.as_ptr() } else { core::ptr::null() }
}

pub fn dingbat_clip_scrub_release(st: &mut State) {
    st.clip_strip_thumbs = Vec::new();
}

pub fn dingbat_clip_scrub_frames_ago(st: &mut State, sample: i32) -> i32 {
    if sample < 0 || sample as usize >= st.clip_strip_ago.len() {
        return 0;
    }
    st.clip_strip_ago[sample as usize] as i32
}

/// For tests/ios_api_test: the harness drops samples, so 2x is read off the
/// APU rather than counted.
#[cfg(feature = "test_harness")]
pub fn core_turbo(st: &mut State) -> bool {
    match st.state_kind {
        ekGBA => st.cores.gba_().apu.turbo,
        ekGB => st.cores.gb_().apu.turbo,
        ekNDS | ekNone => false,
    }
}

/// Arm a replay of [start_ago, end_ago) frames before now: stash the live
/// state, restore the anchor at or before the start, silently re-emulate
/// to the start frame. Returns the frames the replay runs, 0 with no usable
/// history.
pub fn dingbat_clip_begin(st: &mut State, start_ago: i32, end_ago: i32) -> i32 {
    if matches!(st.state_kind, ekNone | ekNDS) || st.clip_replaying || st.clip_anchors.is_empty() {
        return 0;
    }
    let mut start_frame = st.clip_frame_index - isize::max(0, start_ago as isize);
    let end_frame = st.clip_frame_index - isize::max(0, end_ago as isize);
    if start_frame < st.clip_anchors[0].frame {
        start_frame = st.clip_anchors[0].frame;
    }
    if start_frame < st.clip_inputs_start {
        start_frame = st.clip_inputs_start;
    }
    if end_frame <= start_frame {
        return 0;
    }
    let mut pick = 0usize;
    for i in 0..st.clip_anchors.len() {
        if st.clip_anchors[i].frame <= start_frame {
            pick = i;
        } else {
            break;
        }
    }
    let Ok(anchor_payload) = zlib_uncompress(&st.clip_anchors[pick].packed) else { return 0 };
    st.clip_live_stash = current_payload(st);
    if st.clip_live_stash.is_empty() {
        return 0;
    }
    if !clip_apply_payload(st, anchor_payload) {
        st.clip_live_stash = Vec::new();
        return 0;
    }
    st.clip_cursor = st.clip_anchors[pick].frame;
    st.clip_end = end_frame;
    st.clip_replaying = true;
    apply_audio(st);
    if let Some(p) = st.cores.printer() {
        p.muted = true;
    }
    // Silent pre-roll to exactly the chosen frame: its sound is dropped.
    let mode = audio::dingbat_audio_get_mode();
    audio::dingbat_audio_set_mode(2);
    let broke = caught(|| {
        while st.clip_cursor < start_frame {
            let idx = st.clip_cursor - st.clip_inputs_start;
            if idx >= 0 && idx < st.clip_inputs.len() as isize {
                let m = st.clip_inputs[idx as usize];
                clip_set_buttons(st, m);
            }
            match st.state_kind {
                ekGBA => st.cores.gba_().step_frame(),
                ekGB => st.cores.gb_().step_frame(),
                ekNDS | ekNone => break,
            }
            st.clip_cursor += 1;
        }
    })
    .is_err();
    audio::dingbat_audio_set_mode(mode);
    if broke {
        // The replay hit a core bug: the live state comes back untouched and the
        // clip fails.
        dingbat_clip_abort(st);
        return 0;
    }
    (st.clip_end - st.clip_cursor) as i32
}

/// One replay frame with its logged input; its picture is then at
/// dingbat_framebuffer. Frames remaining, or -1 once done (the live state
/// is already back), as it is when the replay hits a core bug.
pub fn dingbat_clip_tick(st: &mut State) -> i32 {
    match caught(|| clip_tick_impl(st)) {
        Ok(r) => r,
        Err(_) => {
            dingbat_clip_abort(st);
            -1
        }
    }
}

fn clip_tick_impl(st: &mut State) -> i32 {
    if !st.clip_replaying {
        return -1;
    }
    if st.clip_cursor >= st.clip_end {
        let stash = core::mem::take(&mut st.clip_live_stash);
        let _ = clip_apply_payload(st, stash);
        st.clip_live_stash = Vec::new();
        st.clip_replaying = false;
        apply_audio(st);
        if let Some(p) = st.cores.printer() {
            p.muted = false;
        }
        let m = st.clip_cur_buttons;
        clip_set_buttons(st, m);
        present_live(st);
        return -1;
    }
    let idx = st.clip_cursor - st.clip_inputs_start;
    if idx >= 0 && idx < st.clip_inputs.len() as isize {
        let m = st.clip_inputs[idx as usize];
        clip_set_buttons(st, m);
    }
    match st.state_kind {
        ekGBA => st.cores.gba_().step_frame(),
        ekGB => st.cores.gb_().step_frame(),
        ekNDS | ekNone => return -1,
    }
    st.clip_cursor += 1;
    (st.clip_end - st.clip_cursor) as i32
}

/// Bail out of a replay: the live state comes back.
pub fn dingbat_clip_abort(st: &mut State) {
    if !st.clip_replaying {
        return;
    }
    let stash = core::mem::take(&mut st.clip_live_stash);
    let _ = clip_apply_payload(st, stash);
    st.clip_live_stash = Vec::new();
    st.clip_replaying = false;
    apply_audio(st);
    if let Some(p) = st.cores.printer() {
        p.muted = false;
    }
    let m = st.clip_cur_buttons;
    clip_set_buttons(st, m);
    present_live(st);
}

// --- Core faults: what the shell shows and the ways out ---
// Going back and the bug report both work from the clip ring. GB and GBA
// only; the DS keeps no clip ring.

fn snapshot_frame(st: &State, id: isize) -> isize {
    // The clipFrameIndex rewind snapshot `id` starts, -1 when not recorded.
    for i in (0..st.rewind_frames.len()).rev() {
        if st.rewind_frames[i].0 == id {
            return st.rewind_frames[i].1;
        }
        if st.rewind_frames[i].0 < id {
            break;
        }
    }
    -1
}

fn cut_timeline(st: &mut State, frame: isize) {
    // The live core now starts `frame` of the clip ring's count: what the ring
    // holds from there on did not happen.
    while !st.clip_anchors.is_empty() && st.clip_anchors[st.clip_anchors.len() - 1].frame >= frame {
        st.clip_anchor_bytes -= clip_anchor_size(&st.clip_anchors[st.clip_anchors.len() - 1]);
        st.clip_anchors.truncate(st.clip_anchors.len() - 1);
    }
    let keep = (frame - st.clip_inputs_start).clamp(0, st.clip_inputs.len() as isize);
    st.clip_inputs.truncate(keep as usize);
    if st.clip_inputs.is_empty() {
        st.clip_inputs_start = frame;
    }
    st.clip_frame_index = frame;
    while !st.rewind_frames.is_empty() && st.rewind_frames[st.rewind_frames.len() - 1].1 > frame {
        st.rewind_frames.truncate(st.rewind_frames.len() - 1);
    }
    // Only ever right after a state went onto the core, so the session replay
    // has just begun there.
    st.seg_frame = frame;
}

/// 1 while the core is faulted: ask after running frames.
pub fn dingbat_fault(st: &mut State) -> i32 {
    if faulted(st) { 1 } else { 0 }
}

/// The exception's name and message ("IndexDefect: index 23840 not in ...").
pub fn dingbat_fault_message(st: &mut State) -> String {
    st.core_fault.clone()
}

/// The frame it stopped on, counted from power-on (or from the last loaded
/// state); -1 on the DS.
pub fn dingbat_fault_frame(st: &mut State) -> i32 {
    st.core_fault_frame as i32
}

/// Faults since the game was opened; a reset keeps counting.
pub fn dingbat_fault_count(st: &mut State) -> i32 {
    st.core_fault_count as i32
}

/// 1 when this fault came on the same frame as the one before it.
pub fn dingbat_fault_same(st: &mut State) -> i32 {
    if st.core_fault_same { 1 } else { 0 }
}

/// Seconds the clip ring can go back from the fault (or from now), 0 when
/// it cannot.
pub fn dingbat_fault_history(st: &mut State) -> i32 {
    if !matches!(st.state_kind, ekGB | ekGBA) || core_shared(st) || st.clip_replaying || st.clip_anchors.is_empty() {
        return 0;
    }
    let base = if faulted(st) { st.core_fault_frame } else { st.clip_frame_index };
    (isize::max(0, base - st.clip_anchors[0].frame) / 60) as i32
}

fn fault_anchor(st: &State, seconds: isize) -> isize {
    // Index of the newest anchor at least `seconds` before the fault (or now),
    // else the oldest; -1 with none.
    if st.clip_anchors.is_empty() {
        return -1;
    }
    let base = if faulted(st) { st.core_fault_frame } else { st.clip_frame_index };
    let target = base - seconds * 60;
    let mut result = 0isize;
    for i in 0..st.clip_anchors.len() {
        if st.clip_anchors[i].frame <= target {
            result = i as isize;
        } else {
            break;
        }
    }
    result
}

/// Put the core back on the anchor `seconds` before the fault (or as far as
/// the ring reaches), forget everything after it, and clear the fault.
/// Returns the seconds actually gone back, -1 when it could not.
pub fn dingbat_fault_go_back(st: &mut State, seconds: i32) -> i32 {
    if dingbat_fault_history(st) == 0 {
        return -1;
    }
    let pick = fault_anchor(st, seconds as isize);
    let a = st.clip_anchors[pick as usize].clone();
    let base = if faulted(st) { st.core_fault_frame } else { st.clip_frame_index };
    let applied = zlib_uncompress(&a.packed).and_then(|p| caught(|| apply_payload(st, p, true)).and_then(|r| r));
    if applied.is_err() {
        return -1;
    }
    cut_timeline(st, a.frame);
    if st.rewind_history.is_some() {
        // The ring's newest snapshot at or before the anchor becomes its newest.
        let rw = st.rewind_history.as_deref_mut().unwrap();
        if !st.rewind_frames.is_empty() && rw.index_of_id(st.rewind_frames[st.rewind_frames.len() - 1].0) >= 0 {
            let _ = rw.rewind_to_id(st.rewind_frames[st.rewind_frames.len() - 1].0);
        } else {
            rw.clear();
            st.rewind_frames.truncate(0);
        }
    }
    st.core_fault = String::new();
    if let Some(p) = st.cores.printer() {
        p.resync();
    }
    st.lcd_resp.reset();
    let m = st.clip_cur_buttons;
    clip_set_buttons(st, m);
    present_live(st);
    ((base - a.frame + 30) / 60) as i32
}

fn fnv64(s: &[u8]) -> u64 {
    // FNV-1a: the same in every build, so a report's fingerprints compare
    // with any later dingbat's.
    let mut result = 14695981039346656037u64;
    for &c in s {
        result = (result ^ (c as u64)) * 1099511628211u64;
    }
    result
}

fn fault_run(st: &mut State, mask: u16, n: isize) {
    // One run onto the report's buttons: uint16 buttons then uint32 frames,
    // little-endian. A button change costs 6 bytes, a quiet stretch nothing.
    if n <= 0 {
        return;
    }
    st.fault_frames += n;
    let r = &mut st.fault_runs;
    let len = r.len();
    if len >= 6 && ((r[len - 6] as u16) | ((r[len - 5] as u16) << 8)) == mask {
        let mut prev = 0u32;
        for k in 0..=3 {
            prev |= (r[len - 4 + k] as u32) << (8 * k);
        }
        if prev as u64 + n as u64 <= u32::MAX as u64 {
            let total = prev + n as u32;
            for k in 0..=3 {
                r[len - 4 + k] = ((total >> (8 * k)) & 0xFF) as u8;
            }
            return;
        }
    }
    r.push((mask & 0xFF) as u8);
    r.push((mask >> 8) as u8);
    for k in 0..=3 {
        r.push((((n as u32) >> (8 * k)) & 0xFF) as u8);
    }
}

fn core_apply_raw(st: &mut State, payload: &[u8]) -> Res<()> {
    // A state onto the live core without starting a session replay there: a
    // look that is put straight back.
    match st.state_kind {
        ekGBA => st.cores.gba_().apply_state_payload(payload)?,
        ekGB => st.cores.gb_().apply_state_payload(payload)?,
        _ => {}
    }
    Ok(())
}

/// A bug report's replay of the fault: where the live core last started
/// fresh, and every frame's buttons from there through the faulting one as
/// runs. From power-on: returns 0 and dingbat_fault_report_power_on() is 1.
/// Else that start's .state image is in the dingbat_state_data() buffer and
/// its size is returned. -1: nothing to replay. The live core is put back.
pub fn dingbat_fault_report_size(st: &mut State, seconds: i32) -> i32 {
    st.state_image = Vec::new();
    st.fault_runs = Vec::new();
    st.fault_frames = 0;
    st.fault_report_from = -1;
    st.fault_power_on = false;
    st.fault_checks = String::new();
    if !matches!(st.state_kind, ekGB | ekGBA) || st.clip_replaying {
        return -1;
    }
    let last = if faulted(st) { st.core_fault_frame } else { st.clip_frame_index - 1 };
    let start: Vec<u8>;
    if st.seg_ok && st.seg_frame <= last + 1 {
        start = st.seg_payload.clone();
        st.fault_power_on = start.is_empty();
        st.fault_report_from = st.seg_frame;
        let mut left = last - st.seg_frame + 1;
        for k in 0..st.seg_runs.len() {
            let (mask, n) = st.seg_runs[k];
            let take = isize::min(n as isize, left);
            fault_run(st, mask, take);
            left -= take;
            if left <= 0 {
                break;
            }
        }
    } else {
        let pick = fault_anchor(st, seconds as isize);
        if pick < 0 {
            return -1;
        }
        let a = st.clip_anchors[pick as usize].clone();
        let Ok(s) = zlib_uncompress(&a.packed) else { return -1 };
        start = s;
        st.fault_report_from = a.frame;
        for f in a.frame..=last {
            let idx = f - st.clip_inputs_start;
            if idx >= 0 && idx < st.clip_inputs.len() as isize {
                let m = st.clip_inputs[idx as usize];
                fault_run(st, m, 1);
            }
        }
    }
    if !st.fault_power_on {
        let stash = caught(|| current_payload(st)).unwrap_or_default();
        let image = caught(|| -> Res<Vec<u8>> {
            core_apply_raw(st, &start)?;
            Ok(match st.state_kind {
                ekGBA => pack_state(&st.cores.gba_().state_bytes(true)),
                ekGB => pack_state(&st.cores.gb_().state_bytes(true)),
                _ => Vec::new(),
            })
        });
        st.state_image = image.and_then(|r| r).unwrap_or_default();
        if !stash.is_empty() {
            let _ = caught(|| core_apply_raw(st, &stash));
        }
        if st.state_image.is_empty() {
            st.fault_report_from = -1;
            st.fault_runs = Vec::new();
            st.fault_frames = 0;
            return -1;
        }
    }
    // The whole state's fingerprint at each clip anchor after the start.
    for k in 0..st.clip_anchors.len() {
        let an = &st.clip_anchors[k];
        if an.frame <= st.fault_report_from || an.frame > last {
            continue;
        }
        if let Ok(p) = zlib_uncompress(&an.packed) {
            let f = an.frame;
            if !st.fault_checks.is_empty() {
                st.fault_checks.push(',');
            }
            st.fault_checks.push_str(&format!("{}:{:016X}", f, fnv64(&p)));
        }
    }
    st.state_image.len() as i32
}

/// 1 when the report's replay starts at power-on (it carries no state).
pub fn dingbat_fault_report_power_on(st: &mut State) -> i32 {
    if st.fault_power_on { 1 } else { 0 }
}

/// The frame the report's state starts (the inputs' first frame).
pub fn dingbat_fault_report_from(st: &mut State) -> i32 {
    st.fault_report_from as i32
}

/// Frames the report's buttons cover.
pub fn dingbat_fault_report_input_count(st: &mut State) -> i32 {
    st.fault_frames as i32
}

/// Bytes at dingbat_fault_report_runs: 6 per run.
pub fn dingbat_fault_report_runs_size(st: &mut State) -> i32 {
    st.fault_runs.len() as i32
}

pub fn dingbat_fault_report_runs(st: &mut State) -> *const u8 {
    if !st.fault_runs.is_empty() { st.fault_runs.as_ptr() } else { core::ptr::null() }
}

/// "frame:FNV,frame:FNV": the state payload's FNV-1a 64 (hex) at the start
/// of each anchor frame after the report's state, up to the fault.
pub fn dingbat_fault_report_checks(st: &mut State) -> String {
    st.fault_checks.clone()
}

// --- Online link: input rollback (dingbat_wasm.nim's rollback_*) ---
// The shell runs dingbat_rollback_tick once per frame with this player's
// buttons, sends the returned frame and buttons to the friend, and feeds the
// friend's with dingbat_rollback_feed. Core 0 is the host's game, core 1 the
// guest's.
//
// PORT: rb_mute_replays (a wrap of the local core's scheduler.dispatch that
// lets go of the audio queue for each APU sample of a re-simulated frame):
// Rust's scheduler holds no closure; the session's `mute_replays` sets the
// core's `replay_mute` around its replay, which does the same.

fn rb_become_live(st: &mut State) {
    // The session's local core is the one the picture and audio exports serve.
    if st.cores.rb_gba.is_some() {
        st.state_kind = ekGBA;
        st.cores.state_gb = None;
    } else if st.cores.rb_gb.is_some() {
        st.state_kind = ekGB;
        st.cores.state_gba = None;
    }
    // (statePrinter = nil: the cable is the link's.)
    st.rewind_history = None;
    st.rom_path = st.rb_rom_paths[st.cores.rb_local as usize].clone();
    clip_reset(st);
    st.lcd_resp.reset();
    apply_audio(st);
    present_live(st);
}

/// rom0/rom1: the host's and the guest's ROM files; `local_player` (0/1) the
/// core this player drives; `epoch` the shared unix-seconds RTC seed. The
/// solo core is flushed and dropped. 1, or 0 with no game loaded. A DS game
/// (either side) returns 0 up front with nothing touched.
pub fn dingbat_rollback_init(
    st: &mut State,
    rom0: Option<&str>,
    rom1: Option<&str>,
    local_player: i32,
    epoch: f64,
) -> i32 {
    if let (Some(r0), Some(r1)) = (rom0, rom1) {
        if is_nds_file(r0) || is_nds_file(r1) {
            return 0;
        }
    }
    dingbat_rollback_exit(st);
    dingbat_link_exit(st);
    flush_current_save(st);
    st.state_kind = ekNone;
    st.cores.state_gba = None;
    st.cores.state_gb = None;
    st.cores.state_nds = None;
    st.rewind_history = None;
    st.game_ptr = core::ptr::null();
    let (Some(rom0), Some(rom1)) = (rom0, rom1) else { return 0 };
    if local_player < 0 || local_player > 1 {
        return 0;
    }
    st.cores.rb_local = local_player as isize;
    st.rb_epoch = epoch as i64;
    st.rb_rom_paths = [rom0.to_string(), rom1.to_string()];
    match rollback_init_try(st) {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(_) => {
            st.cores.rb_gba = None;
            st.cores.rb_gb = None;
            gb::GB_RTC_NOW_OVERRIDE.set(-1);
            return 0;
        }
    }
    rb_become_live(st);
    1
}

/// The `try` body of dingbat_rollback_init; Ok(false) where it returns 0.
fn rollback_init_try(st: &mut State) -> Res<bool> {
    let io = |e: std::io::Error| Fault::new("IOError", &e.to_string());
    let local = st.cores.rb_local;
    if GB_ROM_EXTS.contains(&ext_lower(&st.rb_rom_paths[0]).as_str()) {
        // As the web build: the cart header picks the model, and the boot ROM
        // only when one is installed.
        let bootrom =
            if !st.bios_path.is_empty() && file_exists(&st.bios_path) { st.bios_path.clone() } else { String::new() };
        gb::enable_deterministic_gb_rtc(st.rb_epoch); // applies to the cart and state loads
        let mut cores: Vec<Box<Gb>> = Vec::new();
        for path in st.rb_rom_paths.iter() {
            if !file_exists(path) {
                return Ok(false);
            }
            let mut core = gb::new_gb(&bootrom, path, false, !bootrom.is_empty(), false, false).map_err(io)?;
            core.post_init();
            cores.push(core);
        }
        let mut rb = gb::new_gb_rollback_session(gb::new_gb_link(cores), local, 12, 120);
        rb.mute_replays = true; // rb_mute_replays(cores[rbLocal])
        st.cores.rb_gb = Some(Box::new(rb));
    } else {
        let have_bios = !st.bios_path.is_empty() && file_exists(&st.bios_path) && !st.rb_bios_hle;
        let mode = if have_bios { st.opt_gba_bios_mode } else { 0 };
        let mut cores: Vec<Box<Gba>> = Vec::new();
        for path in st.rb_rom_paths.iter() {
            if !file_exists(path) {
                return Ok(false);
            }
            let mut core = gba::new_gba(
                if have_bios { &st.bios_path } else { "" },
                path,
                have_bios && st.opt_gba_run_bios,
                mode == 0,
                mode == 2,
            )
            .map_err(io)?;
            core.post_init().map_err(io)?; // builds the APU state set_fifo_interp touches
            core.mp2k_hle = st.opt_mp2k_hle;
            core.set_fifo_interp(st.opt_fifo_interp);
            core.enable_deterministic_rtc(st.rb_epoch);
            cores.push(core);
        }
        let mut rb = gba::new_rollback_session(gba::new_link(cores), local, 12, 120);
        rb.mute_replays = true; // rb_mute_replays(cores[rbLocal])
        st.cores.rb_gba = Some(Box::new(rb));
    }
    Ok(true)
}

/// Seed core `player` from a full save state before the first tick. The
/// shared RTC is re-applied after. 1 on success.
pub fn dingbat_rollback_load_state(st: &mut State, player: i32, data: Option<&[u8]>) -> i32 {
    let Some(image) = data else { return 0 };
    if player < 0 || player > 1 || image.is_empty() {
        return 0;
    }
    let mut ok = false;
    let epoch = st.rb_epoch;
    if let Some(rb) = st.cores.rb_gb.as_deref_mut() {
        gb::enable_deterministic_gb_rtc(epoch);
        ok = rb.link.cores[player as usize].load_state_bytes(image);
    } else if let Some(rb) = st.cores.rb_gba.as_deref_mut() {
        let core = &mut rb.link.cores[player as usize];
        ok = core.load_state_bytes(image);
        if ok {
            core.enable_deterministic_rtc(epoch);
        }
    }
    if ok && player as isize == st.cores.rb_local {
        st.lcd_resp.reset();
        present_live(st);
    }
    if ok { 1 } else { 0 }
}

/// One frame with this player's buttons and the friend's predicted ones.
/// The frame just simulated, or -1 when stalled or faulted.
pub fn dingbat_rollback_tick(st: &mut State, local_bits: i32) -> i32 {
    if faulted(st) {
        return -1;
    }
    note_writes(st);
    match caught(|| rollback_tick_body(st, local_bits)).and_then(|r| r) {
        Ok(r) => r,
        Err(e) => {
            note_fault(st, e);
            -1
        }
    }
}

/// The guard_core body of dingbat_rollback_tick.
fn rollback_tick_body(st: &mut State, local_bits: i32) -> Res<i32> {
    if let Some(rb) = st.cores.rb_gb.as_deref_mut() {
        if rb.tick_session(local_bits as u16)? == gb::GbRbStatus::Stalled {
            return Ok(-1);
        }
        present_live(st);
        return Ok((st.cores.rb_gb.as_deref().unwrap().head - 1) as i32);
    }
    let Some(rb) = st.cores.rb_gba.as_deref_mut() else { return Ok(-1) };
    if rb.tick_session(local_bits as u16)? == gba::RollbackStatus::Stalled {
        return Ok(-1);
    }
    present_live(st);
    Ok((st.cores.rb_gba.as_deref().unwrap().head - 1) as i32)
}

/// The friend's buttons for `frame` (may roll back and re-simulate).
pub fn dingbat_rollback_feed(st: &mut State, frame: i32, bits: i32) {
    if frame < 0 || faulted(st) {
        return;
    }
    guard_core(st, |st| {
        if let Some(rb) = st.cores.rb_gb.as_deref_mut() {
            rb.feed_remote(frame as isize, bits as u16)?;
        } else if let Some(rb) = st.cores.rb_gba.as_deref_mut() {
            rb.feed_remote(frame as isize, bits as u16)?;
        }
        Ok(())
    });
}

pub fn dingbat_rollback_active(st: &mut State) -> i32 {
    if rb_active(st) { 1 } else { 0 }
}

/// Monotonic count of transfers on the emulated cable.
pub fn dingbat_rollback_transfers(st: &mut State) -> i32 {
    if let Some(rb) = st.cores.rb_gb.as_deref() {
        return (rb.link.transfers & 0x7fffffff) as i32;
    }
    if let Some(rb) = st.cores.rb_gba.as_deref() {
        return (rb.link.transfers & 0x7fffffff) as i32;
    }
    0
}

/// End the session with nothing kept running (both battery saves written).
pub fn dingbat_rollback_exit(st: &mut State) {
    if rb_active(st) {
        settled(st, rollback_exit_settled);
    }
}

fn rollback_exit_settled(st: &mut State) {
    if let Some(rb) = st.cores.rb_gba.as_deref_mut() {
        for core in rb.link.cores.iter_mut() {
            core.write_save();
        }
        st.cores.rb_gba = None;
    } else if let Some(rb) = st.cores.rb_gb.as_deref_mut() {
        for core in rb.link.cores.iter_mut() {
            core.cartridge.mbc_save();
        }
        st.cores.rb_gb = None;
        gb::GB_RTC_NOW_OVERRIDE.set(-1);
    } else {
        return;
    }
    st.state_kind = ekNone;
    st.cores.state_gba = None;
    st.cores.state_gb = None;
    st.game_ptr = core::ptr::null();
}

/// Leave the session but keep playing: this player's core becomes the solo
/// core with the cable unplugged (a GB core gets its printer back); the
/// friend's core goes. 1, 0 with no session.
pub fn dingbat_rollback_exit_to_single(st: &mut State) -> i32 {
    settled(st, rollback_exit_to_single_settled)
}

fn rollback_exit_to_single_settled(st: &mut State) -> i32 {
    let local = st.cores.rb_local as usize;
    if let Some(mut rb) = st.cores.rb_gb.take() {
        let mut core = rb.link.cores.swap_remove(local);
        core.cartridge.mbc_save();
        drop(rb);
        gb::GB_RTC_NOW_OVERRIDE.set(-1);
        st.state_kind = ekGB;
        core.set_serial_driver(gb::GbSerialDriver {
            kind: gb::GbSerialDriverKind::Printer(gb::GbPrinterDriver { printer: gb::new_gb_printer() }),
        });
        st.cores.state_gb = Some(core);
        st.cores.state_gba = None;
    } else if let Some(mut rb) = st.cores.rb_gba.take() {
        let mut core = rb.link.cores.swap_remove(local);
        core.write_save();
        core.set_sio_driver(gba::SioDriver { kind: gba::SioDriverKind::Null });
        drop(rb);
        st.state_kind = ekGBA;
        st.cores.state_gba = Some(core);
        st.cores.state_gb = None;
    } else {
        return 0;
    }
    st.rom_path = st.rb_rom_paths[local].clone();
    st.rewind_history = new_ring(st);
    clip_reset(st);
    st.lcd_resp.reset();
    apply_audio(st);
    present_live(st);
    1
}

/// Next frame to simulate; -1 with no session.
pub fn dingbat_rollback_head(st: &mut State) -> i32 {
    if let Some(rb) = st.cores.rb_gb.as_deref() {
        rb.head as i32
    } else if let Some(rb) = st.cores.rb_gba.as_deref() {
        rb.head as i32
    } else {
        -1
    }
}

/// Last frame with the friend's real input; -1 for none.
pub fn dingbat_rollback_confirmed(st: &mut State) -> i32 {
    if let Some(rb) = st.cores.rb_gb.as_deref() {
        rb.confirmed as i32
    } else if let Some(rb) = st.cores.rb_gba.as_deref() {
        rb.confirmed as i32
    } else {
        -1
    }
}

/// Debug: core `player`'s full state into a buffer, its length.
pub fn dingbat_rollback_dump_size(st: &mut State, player: i32) -> i32 {
    st.rb_dump_image = Vec::new();
    if player < 0 || player > 1 {
        return 0;
    }
    if let Some(rb) = st.cores.rb_gb.as_deref_mut() {
        st.rb_dump_image = rb.link.cores[player as usize].state_bytes(false);
    } else if let Some(rb) = st.cores.rb_gba.as_deref_mut() {
        st.rb_dump_image = rb.link.cores[player as usize].state_bytes(false);
    }
    st.rb_dump_image.len() as i32
}

pub fn dingbat_rollback_dump_data(st: &mut State) -> *const u8 {
    if !st.rb_dump_image.is_empty() { st.rb_dump_image.as_ptr() } else { core::ptr::null() }
}

/// Core `player`'s state, packed as a session's STATE transfer is.
pub fn dingbat_rollback_dump_packed(st: &mut State, player: i32) -> i32 {
    if dingbat_rollback_dump_size(st, player) <= 0 {
        return 0;
    }
    st.rb_dump_image = pack_state(&st.rb_dump_image);
    st.rb_dump_image.len() as i32
}

/// The oldest final sync fingerprint: frame, hash high, hash low.
pub fn dingbat_rollback_sync_poll(st: &mut State) -> Option<[u32; 3]> {
    let q: &mut Vec<(isize, u64)> = if let Some(rb) = st.cores.rb_gb.as_deref_mut() {
        &mut rb.sync_out
    } else if let Some(rb) = st.cores.rb_gba.as_deref_mut() {
        &mut rb.sync_out
    } else {
        return None;
    };
    if q.is_empty() {
        return None;
    }
    let (f, h) = q.remove(0);
    Some([f as u32, (h >> 32) as u32, (h & 0xFFFFFFFFu64) as u32])
}

/// This build's GBA BIOS for the HELLO (linksync.bios_identity): mode, hash.
pub fn dingbat_rollback_bios_identity(st: &mut State) -> [u32; 2] {
    // PORT: an unreadable image (Nim's readFile raises out of the export) is
    // no BIOS.
    let id = bios_identity(&st.bios_path, st.opt_gba_bios_mode as isize).unwrap_or_default();
    [id.mode as u32, id.hash]
}

/// The next dingbat_rollback_init's GBA cores on HLE without an image.
pub fn dingbat_rollback_set_bios_hle(st: &mut State, on: i32) {
    st.rb_bios_hle = on != 0;
}

/// linksync.CORE_ID (high, low): sent in the rollback HELLO.
pub fn dingbat_core_id(_st: &mut State) -> [u32; 2] {
    [(CORE_ID >> 32) as u32, (CORE_ID & 0xFFFFFFFFu64) as u32]
}

// --- 2P local link (dingbat_wasm.nim's link_*) ---

/// Player 1 on `rom0` (the game's own file), player 2 on `rom1`. The solo
/// core is flushed and dropped. 1, or 0 with no game loaded.
pub fn dingbat_link_init(st: &mut State, rom0: Option<&str>, rom1: Option<&str>) -> i32 {
    if let (Some(r0), Some(r1)) = (rom0, rom1) {
        if is_nds_file(r0) || is_nds_file(r1) {
            return 0;
        }
    }
    dingbat_link_exit(st);
    dingbat_rollback_exit(st);
    flush_current_save(st);
    st.state_kind = ekNone;
    st.cores.state_gba = None;
    st.cores.state_gb = None;
    st.cores.state_nds = None;
    st.rewind_history = None; // rewinding one core would desync the pair
    st.game_ptr = core::ptr::null();
    let (Some(rom0), Some(rom1)) = (rom0, rom1) else { return 0 };
    let paths = [rom0.to_string(), rom1.to_string()];
    match link_init_try(st, &paths) {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(_) => {
            st.cores.lk_gba = None;
            st.cores.lk_gb = None;
            st.state_kind = ekNone;
            return 0;
        }
    }
    st.rom_path = paths[0].clone();
    clip_reset(st);
    st.lcd_resp.reset();
    apply_audio(st);
    present_live(st);
    1
}

/// The `try` body of dingbat_link_init; Ok(false) where it returns 0.
fn link_init_try(st: &mut State, paths: &[String; 2]) -> Res<bool> {
    let io = |e: std::io::Error| Fault::new("IOError", &e.to_string());
    if GB_ROM_EXTS.contains(&ext_lower(&paths[0]).as_str()) {
        let bootrom =
            if !st.bios_path.is_empty() && file_exists(&st.bios_path) { st.bios_path.clone() } else { String::new() };
        let mut cores: Vec<Box<Gb>> = Vec::new();
        for path in paths.iter() {
            if !file_exists(path) {
                return Ok(false);
            }
            let mut core = gb::new_gb(&bootrom, path, false, !bootrom.is_empty(), false, false).map_err(io)?;
            core.post_init();
            cores.push(core);
        }
        st.cores.lk_gb = Some(Box::new(gb::new_gb_link(cores)));
        st.state_kind = ekGB;
    } else {
        let have_bios = !st.bios_path.is_empty() && file_exists(&st.bios_path);
        let mode = if have_bios { st.opt_gba_bios_mode } else { 0 };
        let mut cores: Vec<Box<Gba>> = Vec::new();
        for path in paths.iter() {
            if !file_exists(path) {
                return Ok(false);
            }
            let mut core = gba::new_gba(
                if have_bios { &st.bios_path } else { "" },
                path,
                have_bios && st.opt_gba_run_bios,
                mode == 0,
                mode == 2,
            )
            .map_err(io)?;
            core.post_init().map_err(io)?;
            core.mp2k_hle = st.opt_mp2k_hle;
            core.set_fifo_interp(st.opt_fifo_interp);
            cores.push(core);
        }
        st.cores.lk_gba = Some(Box::new(gba::new_link(cores)));
        st.state_kind = ekGBA;
    }
    Ok(true)
}

/// Both cores one lockstep frame; player 1's picture is then at
/// dingbat_game_fb(), each player's raw at dingbat_link_fb.
pub fn dingbat_link_tick(st: &mut State) {
    if faulted(st) {
        return;
    }
    note_writes(st);
    guard_core(st, |st| {
        if let Some(lk) = st.cores.lk_gb.as_deref_mut() {
            lk.step_frame_link();
        } else if let Some(lk) = st.cores.lk_gba.as_deref_mut() {
            lk.step_frame_link();
        } else {
            return Ok(());
        }
        present_live(st);
        Ok(())
    });
}

fn link_fb_of(cores: &mut Cores, player: i32) -> Option<&[u16]> {
    if player < 0 || player > 1 {
        return None;
    }
    if let Some(lk) = cores.lk_gb.as_deref() {
        return Some(&lk.cores[player as usize].ppu.framebuffer[..]);
    }
    if let Some(lk) = cores.lk_gba.as_deref() {
        return Some(&lk.cores[player as usize].ppu.framebuffer[..]);
    }
    None
}

/// `player`'s (0/1) BGR555 framebuffer, the game's size.
pub fn dingbat_link_fb(st: &mut State, player: i32) -> *const u16 {
    match link_fb_of(&mut st.cores, player) {
        Some(fb) => fb.as_ptr(),
        None => core::ptr::null(),
    }
}

/// `player`'s picture as colour-corrected RGBA8888, converted on call.
pub fn dingbat_link_rgba(st: &mut State, player: i32) -> *const u32 {
    let n = game_pixels(st) as usize;
    let gb_lut = st.cores.lk_gb.is_some();
    let State { cores, lk_rgba, color_lut_gba, color_lut_gbc, .. } = &mut *st;
    let Some(fb) = link_fb_of(cores, player) else { return core::ptr::null() };
    let lut = if gb_lut { &color_lut_gbc[..] } else { &color_lut_gba[..] };
    if lk_rgba.len() != n {
        lk_rgba.resize(n, 0);
    }
    for i in 0..n {
        lk_rgba[i] = lut[(fb[i] & 0x7FFF) as usize];
    }
    lk_rgba.as_ptr()
}

/// 1 when `player`'s link core is a Game Boy drawing in its four DMG shades.
pub fn dingbat_link_mono(st: &mut State, player: i32) -> i32 {
    if player < 0 || player > 1 {
        return 0;
    }
    let Some(lk) = st.cores.lk_gb.as_deref_mut() else { return 0 };
    let c = &mut lk.cores[player as usize];
    if c.cgb_enabled || c.sgb_active() { 0 } else { 1 }
}

pub fn dingbat_link_input(st: &mut State, player: i32, input_id: i32, pressed: i32) {
    if input_id < 0 || input_id > Input::COUNT as i32 - 1 || player < 0 || player > 1 {
        return;
    }
    let inp = Input::from_ord(input_id as isize).unwrap();
    if let Some(lk) = st.cores.lk_gb.as_deref_mut() {
        lk.cores[player as usize].handle_input(inp, pressed != 0);
    } else if let Some(lk) = st.cores.lk_gba.as_deref_mut() {
        lk.cores[player as usize].handle_input(inp, pressed != 0);
    }
}

pub fn dingbat_link_active(st: &mut State) -> i32 {
    if lk_active(st) { 1 } else { 0 }
}

/// Both players' battery saves to their files.
pub fn dingbat_link_flush_saves(st: &mut State) {
    settled(st, link_flush_queued);
}

fn link_flush_queued(st: &mut State) {
    if let Some(lk) = st.cores.lk_gba.as_deref_mut() {
        for core in lk.cores.iter_mut() {
            core.write_save();
        }
    }
    if let Some(lk) = st.cores.lk_gb.as_deref_mut() {
        for core in lk.cores.iter_mut() {
            core.cartridge.mbc_save();
        }
    }
}

/// Both saves written, the pair dropped; no game left loaded.
pub fn dingbat_link_exit(st: &mut State) {
    if !lk_active(st) {
        return;
    }
    dingbat_link_flush_saves(st);
    st.cores.lk_gba = None;
    st.cores.lk_gb = None;
    st.state_kind = ekNone;
    st.cores.state_gba = None;
    st.cores.state_gb = None;
    st.game_ptr = core::ptr::null();
}

// --- For tests: what the pointers above point at, read safely ---

/// What dingbat_game_fb() points at (one of the pictures it can name).
pub fn game_fb_vec(st: &mut State) -> Vec<u16> {
    let p = dingbat_game_fb(st);
    if p.is_null() {
        return Vec::new();
    }
    let n = game_pixels(st) as usize;
    if st.lcd_resp.outbuf.as_ptr() == p {
        return st.lcd_resp.outbuf[..n].to_vec();
    }
    if st.runahead_frame.as_ptr() == p {
        return st.runahead_frame[..n].to_vec();
    }
    if st.nds_composite.as_ptr() == p {
        return st.nds_composite[..n].to_vec();
    }
    match live_fb(st) {
        Some(fb) if fb.as_ptr() == p => fb[..n].to_vec(),
        _ => Vec::new(),
    }
}

/// What dingbat_framebuffer() points at.
pub fn framebuffer_vec(st: &mut State) -> Vec<u16> {
    live_fb(st).map_or(Vec::new(), |fb| fb.to_vec())
}

/// What dingbat_link_fb(player) points at.
pub fn link_fb_vec(st: &mut State, player: i32) -> Vec<u16> {
    link_fb_of(&mut st.cores, player).map_or(Vec::new(), |fb| fb.to_vec())
}
