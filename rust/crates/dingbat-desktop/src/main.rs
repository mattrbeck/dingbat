//! src/dingbat.nim: the desktop app. dingbat.nim is one Nim module; here it
//! is this file plus the app_*.rs files below, one namespace (each starts
//! `use super::*;`), split by the Nim's section headers:
//!   main.rs        lines 1-245 (Helpers, App State) and 2361-2980 (Main)  D6
//!   app_load.rs    246-929   ROM Loading, Input log, Save States, Cheats  D6
//!   app_render.rs  930-1193  Screenshots, Rendering up to show_menu_bar   D2
//!   app_ui.rs      1194-1595 notices, render_imgui                        D4
//!   app_input.rs   1596-1925 Controllers, Input, FPS Title                D6
//!   app_netlink.rs 1926-2125 Network link                                 D4
//!   app_online.rs  2126-2360 Online link                                  D6
//!   app_fault.rs   not in the Nim: a core that panics closes its game
//!
//! PORT: the Nim's `var app: AppState` and the module's other globals are
//! one `App` (rust/DESKTOP_SPLIT.md rule 1); every proc takes
//! `app: &mut App` first. The app's cores are reached through `gba_emu!` /
//! `gb_emu!` (rule 3).
// nim.cfg's `app = "gui"`: no console window beside the app.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]
#![allow(non_camel_case_types, non_upper_case_globals, non_snake_case)]

pub use std::collections::HashMap;
pub use std::fs::File;
pub use std::time::SystemTime;

pub use dingbat_core::common::atomicfile::*;
pub use dingbat_core::common::cheats::*;
pub use dingbat_core::common::config::*;
pub use dingbat_core::common::input::*;
pub use dingbat_core::common::lcd_response::*;
pub use dingbat_core::common::linksync::*;
pub use dingbat_core::common::rewind::*;
pub use dingbat_core::common::serialize::*;
// The two cores share many names (run_until_frame, state_bytes, ...): they
// are called qualified, `gba::run_until_frame(g)`, `gb::state_bytes(g, ..)`.
pub use dingbat_core::common::lcd_response;
pub use dingbat_core::gb::{self, Gb, GbLink, GbRollbackSession};
pub use dingbat_core::gba::{self, Gba, Link, NetLink, NetLinkError, RollbackSession};
pub use dingbat_core::nds;
pub use dingbat_core::{knob, nim_enum};

pub use dingbat_desktop::sys::imgui::*;
pub use dingbat_desktop::sys::sdl::*;

pub use dingbat_desktop::cheats_widget::*;
pub use dingbat_desktop::config_editor::*;
pub use dingbat_desktop::controller_widget::*;
pub use dingbat_desktop::file_explorer::*;
pub use dingbat_desktop::game_load::*;
pub use dingbat_desktop::game_lock::*;
pub use dingbat_desktop::gb_debug::{GbDebug, any_window_open, new_gb_debug};
pub use dingbat_desktop::gba_debug::{GbaDebug, new_gba_debug};
#[cfg(feature = "gui_driver")]
pub use dingbat_desktop::gui_driver::*;
pub use dingbat_desktop::held_input::*;
pub use dingbat_desktop::keybindings_widget::*;
pub use dingbat_desktop::link_cable::*;
pub use dingbat_desktop::nds_game::*;
pub use dingbat_desktop::notice::*;
pub use dingbat_desktop::online_link::*;
pub use dingbat_desktop::persist::*;
pub use dingbat_desktop::present_shader::*;
pub use dingbat_desktop::save_states_widget::*;
pub use dingbat_desktop::sys::imgui_sdl3::*;
pub use dingbat_desktop::util::*;
pub use dingbat_desktop::window_restore::*;
// `from dingbat/frontend/presenter as pr import nil`
pub use dingbat_desktop::png;
pub use dingbat_desktop::presenter as pr;
pub use dingbat_desktop::rtc::net_init;
pub use dingbat_desktop::{game_load, game_lock, gb_debug, gba_debug, held_input, nds_game, online_link, persist};
// dingbat.nim's `active` is OnlineLink's (lcd_response's is not used here).
pub use dingbat_desktop::online_link::active;
// The binding keycode mask: config.nim's (sdl3's is the same value).
pub use dingbat_core::common::config::SDLK_SCANCODE_MASK;
#[cfg(feature = "gui_driver")]
pub use dingbat_desktop::gui_driver;

/// The app's GBA core (rust/DESKTOP_SPLIT.md rule 3): `app.gba_emu`, else
/// the one a pending handshake, the network link or the online session
/// holds. Nim `app.gba_emu` -> `gba_emu!(app)` (`Option<&mut Gba>`);
/// `app.gba_emu != nil` -> `gba_emu!(app).is_some()`. It borrows only those
/// fields of `app`.
#[allow(unused_macros)]
macro_rules! gba_emu {
    ($app:expr) => {
        match $app.gba_emu.as_deref_mut() {
            Some(g) => Some(g),
            None => match $app.link.pending.as_mut() {
                Some(nl) => Some(&mut *nl.core.gba),
                None => match $app.netlink.as_mut() {
                    Some(nl) => Some(&mut *nl.core.gba),
                    None => match $app.online.as_mut() {
                        Some(ol) => match ol.rb_gba.as_mut() {
                            Some(rb) => Some(&mut *rb.link.cores[ol.rb_local as usize]),
                            None => None,
                        },
                        None => None,
                    },
                },
            },
        }
    };
}

/// The app's GB core: `app.gb_emu`, else the online session's local one.
#[allow(unused_macros)]
macro_rules! gb_emu {
    ($app:expr) => {
        match $app.gb_emu.as_deref_mut() {
            Some(g) => Some(g),
            None => match $app.online.as_mut() {
                Some(ol) => match ol.rb_gb.as_mut() {
                    Some(rb) => Some(&mut *rb.link.cores[ol.rb_local as usize]),
                    None => None,
                },
                None => None,
            },
        }
    };
}

/// Both cores at once, as `(gba_emu!(app), gb_emu!(app))` (which cannot be
/// held together: each borrows the online session).
#[allow(unused_macros)]
macro_rules! emus {
    ($app:expr) => {{
        let (o_gba, o_gb) = match $app.online.as_mut() {
            Some(ol) => {
                let l = ol.rb_local as usize;
                (
                    ol.rb_gba.as_mut().map(|rb| &mut *rb.link.cores[l]),
                    ol.rb_gb.as_mut().map(|rb| &mut *rb.link.cores[l]),
                )
            }
            None => (None, None),
        };
        let g: Option<&mut Gba> = match $app.gba_emu.as_deref_mut() {
            Some(g) => Some(g),
            None => match $app.link.pending.as_mut() {
                Some(nl) => Some(&mut *nl.core.gba),
                None => match $app.netlink.as_mut() {
                    Some(nl) => Some(&mut *nl.core.gba),
                    None => o_gba,
                },
            },
        };
        let b: Option<&mut Gb> = match $app.gb_emu.as_deref_mut() {
            Some(b) => Some(b),
            None => o_gb,
        };
        (g, b)
    }};
}

/// current_cheat_engine() as a field-level borrow, so `app.cheats` stays
/// usable beside it (`attach(&mut app.cheats, cheat_engine!(app), ..)`).
#[allow(unused_macros)]
macro_rules! cheat_engine {
    ($app:expr) => {
        match $app.emu_kind {
            EmuKind::ekGBA => match gba_emu!($app) {
                Some(g) => g.cheats.as_deref_mut(),
                None => None,
            },
            EmuKind::ekGB => match gb_emu!($app) {
                Some(g) => g.cheats.as_deref_mut(),
                None => None,
            },
            EmuKind::ekNDS | EmuKind::ekNone => None, // no DS cheats on the desktop yet
        }
    };
}

mod app_fault;
mod app_input;
mod app_load;
mod app_netlink;
mod app_online;
mod app_render;
mod app_ui;

pub use app_fault::*;
pub use app_input::*;
pub use app_load::*;
pub use app_netlink::*;
pub use app_online::*;
pub use app_render::*;
pub use app_ui::*;
// The app's own, over the library's same-named ones (called qualified)
pub use app_input::apply_trigger;
pub use app_load::state_identity;

pub const VERSION: &str = "0.1.0";
pub const GBA_W: isize = 240;
pub const GBA_H: isize = 160;
pub const GB_W: isize = 160;
pub const GB_H: isize = 144;

// Mod key for keyboard shortcuts
#[cfg(target_os = "macos")]
pub const MOD_KEY_MASK: SDL_Keymod = SDL_KMOD_GUI;
#[cfg(target_os = "macos")]
pub const MOD_KEY_STR: &str = "Cmd";
#[cfg(not(target_os = "macos"))]
pub const MOD_KEY_MASK: SDL_Keymod = SDL_KMOD_CTRL;
#[cfg(not(target_os = "macos"))]
pub const MOD_KEY_STR: &str = "Ctrl";

pub const LOGO_PNG_DATA: &[u8] = include_bytes!("../../../../.github/readme/dingbat.png");

// The sdl3 package types SDL_WINDOWPOS_CENTERED as uint; positions are cint
pub const WINDOW_CENTERED: i32 = SDL_WINDOWPOS_CENTERED as i32;

// ──────────────────────────── Helpers ────────────────────────────

pub fn print_help() {
    println!("dingbat - A GBA emulator");
    println!();
    println!("Usage: dingbat [options] [BIOS] [ROM]");
    println!();
    println!("Options:");
    println!("  -h, --help       Show this help message");
    println!("  --hle            Use HLE BIOS (no external BIOS file needed)");
    println!("  --hle-after-bios Run real BIOS for init, then use HLE for SWI calls");
    println!("  --run-bios       Run the BIOS intro");
    println!("  --skip-bios      Skip the BIOS intro");
    println!("  (BIOS options and a BIOS argument hold for this run; Settings keep theirs)");
    println!("  --version        Print version");
    println!();
    println!("Network link (2-player, GBA only; the same game, or two that trade):");
    println!("  --listen PORT       Host the link on PORT (this side is unit 0)");
    println!("  --connect HOST:PORT Join a host's link (this side is unit 1)");
    println!("  --netlink-delay-ms N  Add N ms of send latency (network simulation)");
    println!("  --online CODE         Link online on start: as typing CODE in Link Cable");
    println!("{}", "  --signal URL          Online link signaling server (default ".to_string() + SIGNAL_URL + ")");
    println!("  --link-auto         Zero-config auto-pair on localhost (same as opening");
    println!("                      the Link Cable window)");
    println!("  Two windows on one computer can't open the same ROM file (they would");
    println!("  share its save): open a different game in each (Ruby and Sapphire),");
    println!("  or a copy of the ROM file under another name.");
    println!();
    println!("Verification:");
    println!("  --capture N:PATH    After N presented frames, write the back buffer");
    println!("                      (the real composited picture, letterbox excluded,");
    println!("                      in device pixels: 2x the window on a Retina display)");
    println!("                      to PATH as a PNG and exit");
}

// ──────────────────────────── App State ────────────────────────────

nim_enum! {
    pub enum EmuKind { ekNone, ekGBA, ekGB, ekNDS } // ekNDS: DS beta only
}
pub use EmuKind::*;

nim_enum! {
    /// The Link Cable window's tabs
    pub enum LinkTab {
        ltOnline,  // anyone, anywhere (frontend/online_link.nim)
        ltLocal,   // another window on this computer (auto-pairs over localhost)
        ltNetwork, // Host/Join by address (TCP)
    }
}
pub use LinkTab::*;

/// AppState's fields in order, then dingbat.nim's module-level vars
/// (rust/DESKTOP_SPLIT.md rule 1). PORT: fields that aliased a core
/// (GbaDebug.gba, GbDebug.gb, LinkCable.pending_gba, CheatsWidget.engine)
/// are gone (rule 4); the cores have one owner (rule 3).
pub struct App {
    pub cfg: Config,
    pub cur_path: String, // what load_rom last loaded (a zip: the zip); Reset reloads it
    pub gba_emu: Option<Box<Gba>>,
    pub gb_emu: Option<Box<Gb>>,
    pub nds: Option<NdsGame>, // a DS game (DS beta; frontend/nds_game.nim)
    pub emu_kind: EmuKind,
    pub window: Option<Window>,
    pub io: Option<CPtr<ImGuiIO>>,
    pub look: Look,           // the game shader's inputs
    pub nds_tex_scale: isize, // a DS game's texture: 256x384 times this (HD 3D)
    // The SGB border layer is uploaded and sampled only while the cart runs
    // as a Super Game Boy and has transferred a border.
    pub border_shown: bool, // what the last present decided; drives window sizing
    pub border_gen: u32,    // last border generation uploaded to the texture
    pub canvas_aspect: f32,
    pub fe: FileExplorer,
    pub ce: ConfigEditor,
    pub dbg: Option<GbaDebug>,
    pub gb_dbg: Option<GbDebug>,
    pub cheats: CheatsWidget,
    pub save_states: SaveStatesWidget,
    pub state_slot_texs: [pr::UiTexture; NUM_SLOTS as usize], // thumbnails for the grid
    pub scale: isize,
    pub running: bool,
    pub paused: bool,
    // Save states run only at frame boundaries: the main loop services these
    // right after run_until_frame.
    pub pending_save: bool,
    pub pending_load: bool,
    pub pending_step: bool, // frame advance: run exactly one frame while paused
    // Set when a save state is refused; render_state_notice draws it.
    pub state_notice: String,
    pub state_notice_hint: String,
    // Set when a ROM could not be loaded; render_load_notice draws it.
    pub load_notice: String,
    pub load_notice_hint: String,
    // A core that panicked (app_fault.rs): its notice, and the game it ran
    pub fault_title: String,
    pub fault_text: String,
    pub fault_hint: String,
    pub fault_path: String,
    // This window's hold on its game's files: a second window fails to open it
    pub game_lock: GameLock,
    // Command-line BIOS choices: for this run only, never written to cfg
    pub boot_overrides: BootOverrides,
    // A battery save that can't be written; shown in the same modal once
    // state_notice is clear (poll_battery_notice).
    pub battery: BatteryNotice,
    pub rewind: Rewind,
    pub rewind_ds: bool, // `rewind` is a DS game's ring (no keyframes)
    pub rewinding: bool, // true while the rewind key is held
    pub last_rewind_pop: u64,
    // Active 2-player network link (nil = single-player). While set, the core
    // runs via netlink.step_frame (keeps the socket pumped and both sides in
    // sync); rewind, frame advance, turbo and state load are off (they desync).
    // PORT: the link owns the core meanwhile (gba_emu!).
    pub netlink: Option<NetLink>,
    // ImGui "Link Cable" window; pairing is non-blocking.
    pub link_window: bool,
    pub link_tab: LinkTab,       // the tab showing (this run only)
    pub link_tab_shown: LinkTab, // last frame's, for the pairing that follows it
    pub link_tab_pick: bool,     // select link_tab on the next draw (CLI)
    pub link: LinkCable,         // pairing state (frontend/link_cable.nim)
    // Online link play (frontend/online_link.nim): input rollback over WebRTC
    // with the web and iOS apps. While it runs, app.gba_emu/gb_emu is this
    // player's core of the session's two, ticked by online.tick.
    // PORT: the session owns that core; gba_emu!/gb_emu! find it there.
    pub online: Option<OnlineLink>,
    pub online_code: [u8; CODE_MAX as usize + 1], // the Link Cable window's code box
    pub online_paused: bool,                      // app.paused as last told to (or by) the friend
    pub online_turbo: bool,                       // 2x Speed, the same
    pub online_moved_at: u64,                     // last frame the session advanced (getTicks)
    pub online_froze: bool,                       // the snapshot paused the game; setup still running
    pub online_was_paused: bool,                  // and whether it was paused before that
    pub toast: String,                            // a line under the game for a few seconds
    pub toast_until: u64,
    pub fullscreen: bool,
    pub fs_track: FullscreenTrack, // the window's real state (window_restore.nim)
    pub enable_overlay: bool,
    pub last_mouse_tick: u64,
    pub drag_hover: bool, // a file is being dragged over the window

    // ---- dingbat.nim's module-level vars ----
    // --capture N:PATH. Reads the actual back buffer, so it proves the shader
    // path rather than the core's buffers. -1 disables.
    pub capture_after: isize,
    pub capture_path: String,
    pub present_count: isize,
    // Emulated-frames FPS (not the UI framerate), updated once a second
    pub emu_fps: f64,
    // LCD response (common/lcd_response.nim): presentation-only, safe to change
    // live. Cell state is dropped on ROM load.
    pub lcd_resp: LcdResponse,
    // MBC5 rumble (GB cart types 0x1C-0x1E): update_rumble polls the motor into
    // rumble_on each loop; render_game shakes the viewport, rumble_flip alternating
    // the direction per present.
    pub rumble_on: bool,
    pub rumble_flip: bool,
    pub rumble_last_pulse: u64,
    // Frame period in performance-counter ticks, which the frame scheduler paces
    // by: GB/GBA 280896 cycles at 16.777216 MHz, or the DS's. Set in main; load_rom
    // picks the core's.
    pub gbx_frame_ticks: u64,
    pub nds_frame_ticks: u64,
    pub frame_ticks: u64,
    pub ui_base_style: ImGuiStyle, // ImGui's dark style at 100%, scaled from afresh
    pub input_log: Option<File>,
    pub input_log_open: bool,
    pub input_log_frame: isize,
    pub input_log_mask: isize,
    // A GBA frame changed since the last upload. Unpaced (fast-forward, turbo),
    // a changed frame may go unpresented and the next static one would keep the
    // old texture on screen
    pub gba_changed_unuploaded: bool,
    pub imgui_skipped: bool, // the last render_imgui returned before igNewFrame
    // Open gamepads by joystick instance id. SDL emits EVENT_GAMEPAD_ADDED for
    // pads attached at init, so hotplug covers startup. Every pad is player 1.
    pub controllers: HashMap<SDL_JoystickID, Gamepad>,
    // What the keyboard, each pad and each pad's stick hold, merged for the core
    // (frontend/held_input.nim)
    pub held: HeldInput,
    // What a key binds to the DS's X and Y outside a DS game: nothing
    pub no_ds_keys: HashMap<i32, DsInput>,
    pub fps_frames: isize,
    pub fps_us: i64,
    pub fps_last_time: SystemTime,
    pub fps_second: i64,
    pub pending_title: String,
    // Tests: DINGBAT_LINK_STOP_AT=N holds the session at frame N and, once the
    // friend's inputs up to it are in, logs both cores' checksum (the other
    // side's tests/online_peer.nim logs its own to compare).
    #[cfg(feature = "gui_driver")]
    pub link_stop_at: isize,
    #[cfg(feature = "gui_driver")]
    pub link_stop_said: bool,
}

/// Nim's `getTime().toUnix()`.
pub fn unix_now() -> i64 {
    match SystemTime::now().duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

impl App {
    /// The state before main builds AppState: every AppState field zero (Nim's
    /// `var app: AppState` is nil until then) and the module vars at their
    /// initialisers. PORT: main assigns the AppState(...) fields over this.
    pub fn new() -> App {
        App {
            cfg: Config::default(),
            cur_path: String::new(),
            gba_emu: None,
            gb_emu: None,
            nds: None,
            emu_kind: ekNone,
            window: None,
            io: None,
            look: Look::default(),
            nds_tex_scale: 0,
            border_shown: false,
            border_gen: 0,
            canvas_aspect: 0.0,
            fe: FileExplorer::default(),
            ce: ConfigEditor::default(),
            dbg: None,
            gb_dbg: None,
            cheats: new_cheats_widget(),
            save_states: new_save_states_widget(),
            state_slot_texs: Default::default(),
            scale: 0,
            running: false,
            paused: false,
            pending_save: false,
            pending_load: false,
            pending_step: false,
            state_notice: String::new(),
            state_notice_hint: String::new(),
            load_notice: String::new(),
            load_notice_hint: String::new(),
            fault_title: String::new(),
            fault_text: String::new(),
            fault_hint: String::new(),
            fault_path: String::new(),
            game_lock: GameLock::default(),
            boot_overrides: BootOverrides::default(),
            battery: BatteryNotice::default(),
            rewind: Rewind::default(),
            rewind_ds: false,
            rewinding: false,
            last_rewind_pop: 0,
            netlink: None,
            link_window: false,
            link_tab: ltOnline,
            link_tab_shown: ltOnline,
            link_tab_pick: false,
            link: init_link_cable(),
            online: None,
            online_code: [0; CODE_MAX as usize + 1],
            online_paused: false,
            online_turbo: false,
            online_moved_at: 0,
            online_froze: false,
            online_was_paused: false,
            toast: String::new(),
            toast_until: 0,
            fullscreen: false,
            fs_track: FullscreenTrack::default(),
            enable_overlay: false,
            last_mouse_tick: 0,
            drag_hover: false,

            capture_after: -1,
            capture_path: String::new(),
            present_count: 0,
            emu_fps: 0.0,
            lcd_resp: LcdResponse::default(),
            rumble_on: false,
            rumble_flip: false,
            rumble_last_pulse: 0,
            gbx_frame_ticks: 0,
            nds_frame_ticks: 0,
            frame_ticks: 0,
            ui_base_style: ImGuiStyle_zeroed(),
            input_log: None,
            input_log_open: false,
            input_log_frame: 0,
            input_log_mask: 0,
            gba_changed_unuploaded: false,
            imgui_skipped: false,
            controllers: HashMap::new(),
            held: HeldInput::default(),
            no_ds_keys: HashMap::new(),
            fps_frames: 0,
            fps_us: 0,
            fps_last_time: SystemTime::now(),
            fps_second: unix_now() % 60,
            pending_title: String::new(),
            #[cfg(feature = "gui_driver")]
            link_stop_at: std::env::var("DINGBAT_LINK_STOP_AT")
                .unwrap_or_else(|_| "0".to_string())
                .parse::<isize>()
                .unwrap(),
            #[cfg(feature = "gui_driver")]
            link_stop_said: false,
        }
    }
}

pub const TOAST_MS: u64 = 4000;

pub fn show_toast(app: &mut App, text: &str) {
    // A line under the game for a few seconds (render_online_badge).
    app.toast = text.to_string();
    app.toast_until = get_ticks() + TOAST_MS;
}

pub fn online_on(app: &mut App) -> bool {
    // The online session runs: its rollback applies this player's buttons.
    app.online.is_some() && started(app.online.as_mut().unwrap())
}

/// Stalled on the friend this long: "Waiting for your friend..." under the
/// game (a round trip's stall is normal and says nothing).
pub const ONLINE_STALL_CARD_MS: u64 = 1000;

pub fn online_badge_text(app: &mut App) -> String {
    // Under the game: the latest toast, else what the link waits on.
    if app.online.is_none() {
        return "".to_string();
    }
    let now = get_ticks();
    if app.toast.len() > 0 && now < app.toast_until {
        return app.toast.clone();
    }
    if !online_on(app) {
        return "".to_string();
    }
    if reconnecting(app.online.as_mut().unwrap()) {
        return if app.online.as_ref().unwrap().reconnect_away {
            "Your friend switched away - waiting for them".to_string()
        } else {
            "Reconnecting...".to_string()
        };
    }
    if app.online.as_ref().unwrap().peer_away_shown {
        return "Your friend switched away - their game is paused".to_string();
    }
    if !app.paused && now - app.online_moved_at > ONLINE_STALL_CARD_MS {
        return "Waiting for your friend...".to_string();
    }
    "".to_string()
}

// ---- std/os helpers, as dingbat.nim uses them ----

/// Nim `extractFilename`.
pub fn extract_filename(path: &str) -> String {
    match path.rfind(|c| c == '/' || (cfg!(windows) && c == '\\')) {
        Some(i) => path[i + 1..].to_string(),
        None => path.to_string(),
    }
}

/// Nim `splitFile(path).ext`: the last extension with its dot, "" if none
/// (a leading dot names a hidden file, not an extension).
pub fn split_file_ext(path: &str) -> String {
    let name = extract_filename(path);
    match name.rfind('.') {
        Some(i) if i > 0 => name[i..].to_string(),
        _ => "".to_string(),
    }
}

/// Nim `changeFileExt(path, ext)` (`ext` with its dot).
pub fn change_file_ext(path: &str, ext: &str) -> String {
    let e = split_file_ext(path);
    path[..path.len() - e.len()].to_string() + ext
}

/// Nim `a / b`.
pub fn path_join(a: &str, b: &str) -> String {
    if a.is_empty() {
        return b.to_string();
    }
    if a.ends_with('/') { format!("{a}{b}") } else { format!("{a}/{b}") }
}

/// Nim `fileExists`.
pub fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

pub fn load_logo_texture() -> f32 {
    // The logo's height over its width.
    let buf: Vec<u8> = LOGO_PNG_DATA.to_vec();
    let (mut w, mut h, mut comp) = (0isize, 0isize, 0isize);
    // PORT: stbi's failure raised; a bad embedded logo ends the program the same way.
    let pixels = png::load_from_memory(&buf, &mut w, &mut h, &mut comp, png::RGBA).expect("logo PNG");
    pr::logo_upload(&pixels, w, h);
    h as f32 / w as f32
}

// ---- std/parseopt, as main reads the command line ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CmdLineKind {
    cmdEnd,
    cmdShortOption,
    cmdLongOption,
    cmdArgument,
}
pub use CmdLineKind::*;

/// Nim's `OptParser` with no `shortNoVal`/`longNoVal`: `--key:val`,
/// `--key=val`, `-abc` (three short options), `-k:val`; any other word is
/// an argument.
pub struct OptParser {
    pub args: Vec<String>,
    pub idx: usize,
    pub pos: usize, // within a short-option word, past the '-'
    pub kind: CmdLineKind,
    pub key: String,
    pub val: String,
}

pub fn init_opt_parser(args: Vec<String>) -> OptParser {
    OptParser { args, idx: 0, pos: 0, kind: cmdEnd, key: String::new(), val: String::new() }
}

fn split_key_val(s: &str) -> (String, String) {
    match s.find(|c| c == ':' || c == '=') {
        Some(i) => (s[..i].to_string(), s[i + 1..].to_string()),
        None => (s.to_string(), String::new()),
    }
}

impl OptParser {
    pub fn next(&mut self) {
        self.val.clear();
        if self.pos > 0 {
            // more short options in the same word
            let w: Vec<char> = self.args[self.idx].chars().collect();
            if self.pos < w.len() {
                self.kind = cmdShortOption;
                self.key = w[self.pos].to_string();
                self.pos += 1;
                if self.pos < w.len() && (w[self.pos] == ':' || w[self.pos] == '=') {
                    self.val = w[self.pos + 1..].iter().collect();
                    self.pos = 0;
                    self.idx += 1;
                } else if self.pos >= w.len() {
                    self.pos = 0;
                    self.idx += 1;
                }
                return;
            }
            self.pos = 0;
            self.idx += 1;
        }
        if self.idx >= self.args.len() {
            self.kind = cmdEnd;
            self.key.clear();
            return;
        }
        let a = self.args[self.idx].clone();
        if a.starts_with("--") {
            self.kind = cmdLongOption;
            let (k, v) = split_key_val(&a[2..]);
            self.key = k;
            self.val = v;
            self.idx += 1;
        } else if a.starts_with('-') && a.len() > 1 {
            self.pos = 1;
            self.next();
        } else {
            self.kind = cmdArgument;
            self.key = a;
            self.idx += 1;
        }
    }
}

/// Nim's `parseInt` on a command-line value: a bad number ends the program,
/// as the Nim's uncaught ValueError does.
fn parse_int_or_die(v: &str) -> isize {
    match parse_int_str(v) {
        Ok(n) => n,
        Err(()) => {
            eprintln!("Error: unhandled exception: invalid integer: {} [ValueError]", v);
            std::process::exit(1);
        }
    }
}

// ---- the widgets' hooks (rust/DESKTOP_SPLIT.md rule 5) ----

impl SaveStatesHost for App {
    fn w(&mut self) -> &mut SaveStatesWidget {
        &mut self.save_states
    }
    // Save/Load run synchronously: render_imgui is always at a frame boundary
    // (after process_pending_state).
    fn has_on_open(&self) -> bool {
        true
    }
    fn on_open(&mut self) {
        refresh_state_slots(self);
    }
    fn has_on_save(&self) -> bool {
        true
    }
    fn on_save(&mut self, slot: isize) {
        if !save_state_slot(self, slot) {
            self.save_states.notice = SLOT_SAVE_FAILED.to_string();
        }
    }
    fn has_on_load(&self) -> bool {
        true
    }
    fn on_load(&mut self, slot: isize) {
        if !load_state_slot(self, slot) {
            // Raw wording goes to the log only.
            self.save_states.notice = state_reject_sentence(self);
            if last_state_error().len() > 0 {
                println!("Slot load refused: {}", last_state_error());
            }
        }
    }
    fn has_on_delete(&self) -> bool {
        true
    }
    fn on_delete(&mut self, slot: isize) {
        delete_state_slot(self, slot);
    }
}

impl CheatsHost for App {
    fn parts(&mut self) -> (&mut CheatsWidget, Option<&mut CheatEngine>) {
        (&mut self.cheats, cheat_engine!(self))
    }
    fn has_on_change(&self) -> bool {
        true
    }
    fn on_change(&mut self) {
        on_cheats_changed(self);
    }
}

impl ConfigEditorHost for App {
    fn parts(&mut self) -> (&mut ConfigEditor, &mut Config, &mut FileExplorer) {
        (&mut self.ce, &mut self.cfg, &mut self.fe)
    }
    fn has_live_sync(&self) -> bool {
        true
    }
    // "Reset to Defaults" changes settings no widget owns: push them live.
    fn live_sync(&mut self) {
        let app = self;
        apply_color_correction(app);
        apply_master_volume(app);
        apply_mp2k_hle(app);
        apply_fifo_interp(app);
        apply_pitch_correct_ff(app);
        apply_audio_lowpass(app);
        if app.scale != app.cfg.frame_size {
            app.scale = app.cfg.frame_size;
            if app.emu_kind != ekNone {
                resize_to_output(app);
            }
        }
    }
}

// ──────────────────────────── Main ────────────────────────────

/// Off for --capture runs (CI), where nobody could close the box.
static PANIC_BOX: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// A panic outside a core's work ends the app. Say why in a box first: a
/// Windows build has no console, and a Mac app started from Finder none
/// either. One in a core's work closes that game (app_fault.rs).
fn install_panic_box() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let caught = note_caught_panic(info);
        prev(info);
        if caught || cfg!(feature = "gui_driver") || !PANIC_BOX.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let mut msg = info.payload_as_str().unwrap_or("a panic").to_string();
        if let Some(l) = info.location() {
            msg += &format!("\n\n{}:{}", l.file(), l.line());
        }
        let _ = show_simple_message_box(SDL_MESSAGEBOX_ERROR, "dingbat stopped", &msg, None);
    }));
}

fn main() {
    install_panic_box();
    dingbat_applepack::install();
    // PORT: Nim's module-level `app` and globals, here from the start.
    let mut app_owned = App::new();
    let app = &mut app_owned;

    let mut rom_path = "".to_string();
    let mut boot_ov = BootOverrides::default();
    let mut listen_port: isize = 0;
    let mut connect_to = "".to_string();
    let mut netlink_delay: isize = 0;
    let mut link_auto = false;
    let mut signal_url = SIGNAL_URL.to_string();
    let mut online_code = "".to_string();
    let mut pos_args: Vec<String> = Vec::new();

    // args() panics on an argument that is not UTF-8 (a Linux file name);
    // lossy, such a path is "not found" instead.
    let mut p = init_opt_parser(std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect());
    loop {
        p.next();
        match p.kind {
            cmdEnd => break,
            cmdShortOption | cmdLongOption => match p.key.as_str() {
                "h" | "help" => {
                    print_help();
                    std::process::exit(0);
                }
                "version" => {
                    println!("{}", VERSION);
                    std::process::exit(0);
                }
                "hle" => boot_ov.use_hle = true,
                "hle-after-bios" => boot_ov.hle_after_bios = true,
                "run-bios" => boot_ov.run_bios = Some(true),
                "skip-bios" => boot_ov.run_bios = Some(false),
                "listen" => {
                    // Accepts --listen:PORT or --listen PORT
                    let mut v = p.val.clone();
                    if v.len() == 0 {
                        p.next();
                        v = p.key.clone();
                    }
                    listen_port = parse_int_or_die(&v);
                }
                "connect" => {
                    let mut v = p.val.clone();
                    if v.len() == 0 {
                        p.next();
                        v = p.key.clone();
                    }
                    connect_to = v;
                }
                "netlink-delay-ms" => {
                    let mut v = p.val.clone();
                    if v.len() == 0 {
                        p.next();
                        v = p.key.clone();
                    }
                    netlink_delay = parse_int_or_die(&v);
                }
                "capture" => {
                    let parts: Vec<&str> = p.val.splitn(2, ':').collect();
                    app.capture_after = parse_int_or_die(parts[0]);
                    PANIC_BOX.store(false, std::sync::atomic::Ordering::Relaxed);
                    app.capture_path = if parts.len() > 1 { parts[1].to_string() } else { "capture.png".to_string() };
                }
                "link-auto" => {
                    link_auto = true;
                }
                "signal" => {
                    let mut v = p.val.clone();
                    if v.len() == 0 {
                        p.next();
                        v = p.key.clone();
                    }
                    signal_url = v;
                }
                "online" => {
                    let mut v = p.val.clone();
                    if v.len() == 0 {
                        p.next();
                        v = p.key.clone();
                    }
                    online_code = v;
                }
                _ => {
                    println!("{}", "Unknown option: --".to_string() + &p.key);
                    std::process::exit(1);
                }
            },
            cmdArgument => {
                pos_args.push(p.key.clone());
            }
        }
    }

    match pos_args.len() {
        0 => {}
        1 => rom_path = pos_args[0].clone(),
        2 => {
            boot_ov.bios_path = pos_args[0].clone();
            rom_path = pos_args[1].clone();
        }
        _ => {
            println!("Too many arguments.");
            std::process::exit(1);
        }
    }

    // Command-line BIOS choices stay in app.boot_overrides, out of cfg, so
    // save_config never makes them permanent.
    let mut cfg = load_config();
    // Start fullscreen only if the platform restores windows; otherwise clear
    // the saved flag (as macOS discards window state at quit), so nothing stale
    // comes back when the system setting is turned on later.
    let start_fs = start_fullscreen(cfg.fullscreen, system_restores_windows());
    if cfg.fullscreen != start_fs {
        cfg.fullscreen = start_fs;
        cfg.save_config();
    }

    if !init(SDL_INIT_VIDEO | SDL_INIT_AUDIO | SDL_INIT_GAMEPAD) {
        println!("SDL init failed: {}", get_error());
        std::process::exit(1);
    }
    // PORT: `defer: sdl3.quit()` and the two defers below run at the end of main.
    // PORT: audio_out.nim's SDL-stream branch is a sink the desktop installs
    // (rust/DESKTOP_SPLIT.md rule 9), before any core is built.
    dingbat_desktop::sys::audio::audio_install();
    // PORT: the RTCs' local time zone, which the Nim cores read from std/times.
    dingbat_desktop::sys::host_time::host_time_install();
    fault_install();

    if !pr::choose_backend() {
        println!("No Metal device: dingbat draws with Metal on macOS");
        std::process::exit(1);
    }

    // Created hidden, then centred and shown: SDL_CreateWindow takes no position.
    // HIGH_PIXEL_DENSITY: on Retina (and Wayland, density = desktop scale) the
    // back buffer is device pixels, not 1x pixel-doubled by the compositor.
    // Window sizes, positions and the mouse stay in points; drawing and captures
    // use getWindowSizeInPixels. Windows and X11 windows are already in pixels (SDL 3
    // is per-monitor DPI aware), so the flag does nothing there; the display
    // scale becomes the UI scale (display_ui_scale), applied before showing.
    #[cfg(feature = "gui_driver")]
    let hidden = {
        driver_init();
        driver_enabled()
    };
    #[cfg(not(feature = "gui_driver"))]
    let hidden = false;
    let window = create_window(
        "dingbat",
        (GBA_W * cfg.frame_size) as i32,
        (GBA_H * cfg.frame_size) as i32,
        SDL_WindowFlags(
            pr::window_flags().0
                | SDL_WINDOW_RESIZABLE.0
                | SDL_WINDOW_HIDDEN.0
                | SDL_WINDOW_HIGH_PIXEL_DENSITY.0
                | (if start_fs { SDL_WINDOW_FULLSCREEN.0 } else { 0u64 }),
        ),
    );
    if window.is_none() {
        println!("Failed to create window: {}", get_error());
        std::process::exit(1);
    }
    let window = window.unwrap();
    set_ui_scale(display_ui_scale(&window));
    if !start_fs {
        let k = window_units(&window, cfg.frame_size);
        let _ = set_window_size(&window, (GBA_W as f64 * k).round() as i32, (GBA_H as f64 * k).round() as i32);
    }
    let _ = set_window_position(&window, WINDOW_CENTERED, WINDOW_CENTERED);
    if !hidden {
        let _ = show_window(&window);
    }

    // Reading the back buffer is set up front (a Metal layer must allow it)
    let readable = app.capture_after >= 0 || cfg!(feature = "gui_driver");
    if !pr::init(&window, readable) {
        std::process::exit(1);
    }
    let canvas_aspect = load_logo_texture();

    let _ = igCreateContext(None);
    igStyleColorsDark(None);
    app.ui_base_style = *igGetStyle();
    apply_ui_scale(app, ui_scale());
    let io_ptr = igGetIO_Nil();
    // Retina needs nothing here: the SDL 3 backend sets
    // io.DisplayFramebufferScale each frame and ImGui 1.92 rasterises the font
    // at it. Windows/X11 scale goes through apply_ui_scale.
    pr::imgui_init(&window);

    let fe = new_file_explorer(&mut cfg);
    let mut fe = fe;
    let ce = new_config_editor(&mut cfg, &mut fe);
    // PORT: ce.live_sync is App's ConfigEditorHost::live_sync.

    // app = AppState(...)
    app.cfg = cfg;
    app.gba_emu = None;
    app.window = Some(window);
    app.io = Some(io_ptr);
    app.canvas_aspect = canvas_aspect;
    app.fe = fe;
    app.ce = ce;
    app.cheats = new_cheats_widget();
    app.save_states = new_save_states_widget();
    app.dbg = None;
    // PORT: dropped when defined(gputime) (DINGBAT_SCALE)
    app.scale = app.cfg.frame_size;
    app.running = true;
    app.paused = false;
    app.fullscreen = start_fs;
    app.enable_overlay = false;
    app.last_mouse_tick = get_ticks();
    app.rewind = new_rewind(REWIND_CAP_BYTES, REWIND_INTERVAL, REWIND_KEY_EVERY);
    app.link = init_link_cable();
    app.boot_overrides = boot_ov;
    app.ce.bios.overrides = app.boot_overrides.describe();
    // Started fullscreen, the window is at its 100% size: rescale on leaving.
    if start_fs && ui_scale() != 1.0 {
        app.fs_track.refit = true;
    }
    // PORT: the Save States window's on_open/on_save/on_load/on_delete are
    // App's SaveStatesHost methods.

    // The look starts all 0/false, so set the configured value now
    // (tex_height too: 0 would make the scanline fract() darken everything)
    apply_color_correction(app);
    apply_panel_uniforms(app);

    if listen_port > 0 && connect_to.len() > 0 {
        println!("Use either --listen or --connect, not both.");
        std::process::exit(1);
    }

    init_online(app, &signal_url);

    if rom_path != "" {
        if !file_exists(&rom_path) {
            println!("ROM file not found: {}", rom_path);
            std::process::exit(1);
        }
        load_rom(app, &rom_path, false);
        if listen_port > 0 || connect_to.len() > 0 {
            establish_netlink(app, listen_port, &connect_to, netlink_delay);
        } else if link_auto {
            // update_link_auto starts pairing while the tab shows.
            if link_ready(app) {
                app.link_window = true;
                app.link_tab = ltLocal;
                app.link_tab_pick = true;
            } else {
                println!("NETLINK: --link-auto needs a GBA ROM; ignoring");
            }
        }
    } else if listen_port > 0 || connect_to.len() > 0 {
        println!("NETLINK: --listen/--connect need a ROM path; ignoring");
    } else if link_auto {
        println!("NETLINK: --link-auto needs a ROM path; ignoring");
    }
    if online_code.len() > 0 {
        if online_ready(app) {
            app.link_window = true;
            let oc = online_code.as_bytes();
            for i in 0..usize::min(oc.len(), app.online_code.len() - 1) {
                app.online_code[i] = oc[i];
            }
            online_link::connect(app, &online_code);
        } else {
            println!("netlink: --online needs a Game Boy or GBA ROM; ignoring");
        }
    }

    // The UI runs at the display's refresh rate, decoupled from emulation:
    //  - Emulation faster (fast forward): presents are skipped down to the
    //    display rate (upload + swap is ~1 ms per frame).
    //  - Emulation slower (60 fps on 120 Hz): pacing happens here, skipping
    //    emulation while audio is ahead, so the loop never blocks in the APU.
    // The rate is the window's display's, now: read again each second, as the
    // window moves to another display or the display's rate changes.
    // PORT: main's nested procs are local macros over these locals.
    let mut present_interval = 8u64;
    let mut refresh_hz = 0f32;
    let mut refresh_checked = 0u64;
    macro_rules! follow_refresh {
        () => {{
            let mode = get_current_display_mode(get_display_for_window(app.window.as_ref().unwrap()));
            if let Some(mode) = mode {
                if mode.refresh_rate > 0.0 && mode.refresh_rate != refresh_hz {
                    refresh_hz = mode.refresh_rate;
                    present_interval = (1000f32 / refresh_hz) as u64;
                }
            }
        }};
    }
    follow_refresh!();
    let mut last_present = get_ticks();
    // Normal play: fixed 16.743 ms wall-clock slot (280896 cycles / 16.777216
    // MHz, GB too); the audio queue is only a bounds check. Turbo and
    // fast-forward pace by audio.
    let sched_freq = get_performance_frequency();
    app.gbx_frame_ticks = sched_freq * 280896u64 / 16777216u64;
    // A DS frame is a little shorter: 1120380 cycles at 67.027964 MHz
    app.nds_frame_ticks = sched_freq * NDS_FRAME_CYCLES as u64 / NDS_MASTER_HZ as u64;
    app.frame_ticks = if app.emu_kind == ekNDS { app.nds_frame_ticks } else { app.gbx_frame_ticks };
    let mut next_frame_due = get_performance_counter();
    // Within this of a slot the idle wait sleeps precisely, not in 1 ms steps
    // (which overshoot by a few ms)
    let precise_wait = sched_freq * 4 / 1000;
    // A paced frame's swap is held to a steady offset from its release, so
    // varying emulation time does not move frames across refreshes. The offset
    // is the 90th percentile of the last two seconds' release-to-ready times; a
    // slower frame goes out as soon as it's ready.
    let mut frame_start: u64 = 0;
    let mut ready_ring: [u64; 120] = [0; 120];
    let mut ready_next: usize = 0;
    let mut present_hold = 0u64;
    macro_rules! hold_learn {
        ($ready:expr) => {{
            let ready: u64 = $ready;
            ready_ring[ready_next] = ready;
            ready_next = (ready_next + 1) % ready_ring.len();
            let mut sorted = ready_ring;
            sorted.sort();
            present_hold = u64::min(sorted[ready_ring.len() * 9 / 10] + sched_freq / 4000, app.frame_ticks / 2);
        }};
    }

    let mut sched_refilling = true; // start with an empty queue: fill to target
    let mut frame_early = false; // this frame refills the queue ahead of its slot

    macro_rules! scheduler_frame_due {
        ($queued:expr, $low:expr, $target:expr, $high:expr) => {{
            let (queued, low, target, high): (u32, u32, u32, u32) = ($queued, $low, $target, $high);
            let now = get_performance_counter();
            frame_early = false;
            if next_frame_due + app.frame_ticks < now {
                // Stalled: resync instead of bursting missed slots
                next_frame_due = now;
            }
            'due: {
                if queued > high {
                    break 'due false; // queue ran away: hold until it drains
                }
                // Hysteresis: below `low`, burst until `target`. Stopping at `low` makes
                // the cadence follow audio drain granularity, not the wall clock.
                if queued < low {
                    sched_refilling = true;
                }
                if sched_refilling {
                    if queued < target {
                        frame_early = now < next_frame_due;
                        break 'due true;
                    }
                    sched_refilling = false;
                }
                now >= next_frame_due
            }
        }};
    }

    macro_rules! scheduler_frame_ran {
        () => {{
            // Clamp to one period from now: refill bursts must not bank future slots
            // (a burst/hold sawtooth)
            next_frame_due = u64::min(next_frame_due + app.frame_ticks, get_performance_counter() + app.frame_ticks);
        }};
    }

    macro_rules! is_paced {
        () => {{
            // True while emulation is meant to run at exactly hardware speed
            match app.emu_kind {
                ekGBA => match gba_emu!(app) {
                    Some(g) => g.apu.sync && !g.apu.turbo,
                    None => false,
                },
                ekGB => match gb_emu!(app) {
                    Some(g) => g.apu.sync && !g.apu.turbo,
                    None => false,
                },
                ekNDS => match app.nds.as_ref() {
                    Some(n) => n.sync && !n.turbo,
                    None => false,
                },
                ekNone => false,
            }
        }};
    }

    macro_rules! gba_frame_due {
        () => {{
            let g = gba_emu!(app).unwrap();
            if !g.apu.sync || g.apu.turbo {
                !g.audio_ahead()
            } else {
                // s16 stereo is 4 B/frame: 1024/3072/8192 B ≈ 7.8/23.4/62.5 ms of audio
                // PORT: no getter under test_harness (the Nim app does not build so); 0 there.
                #[cfg(not(feature = "test_harness"))]
                let q = g.audio_queued_bytes();
                #[cfg(feature = "test_harness")]
                let q = 0u32;
                scheduler_frame_due!(q, 1024, 3072, 8192)
            }
        }};
    }

    macro_rules! gb_frame_due {
        () => {{
            let g = gb_emu!(app).unwrap();
            if !g.apu.sync || g.apu.turbo {
                !g.apu.audio_ahead()
            } else {
                // f32 stereo is 8 B/frame: the same time bounds are 2048/6144/16384 B
                // PORT: no getter under test_harness (the Nim app does not build so); 0 there.
                #[cfg(not(feature = "test_harness"))]
                let q = g.apu.audio_queued_bytes();
                #[cfg(feature = "test_harness")]
                let q = 0u32;
                scheduler_frame_due!(q, 2048, 6144, 16384)
            }
        }};
    }

    macro_rules! nds_frame_due {
        () => {{
            let g = app.nds.as_mut().unwrap();
            if !g.sync || g.turbo {
                !nds_game::audio_ahead(g)
            } else {
                // f32 stereo as the GB's, on the DS's own frame period
                let q = nds_game::audio_queued_bytes(g);
                scheduler_frame_due!(q, 2048, 6144, 16384)
            }
        }};
    }

    // DINGBAT_PACING_LOG=1: one line per second with emulated-frame counts and
    // audio queue depth bounds (qmin=0 would mean an underrun)
    let pacing_log = std::env::var("DINGBAT_PACING_LOG").unwrap_or_default().len() > 0;
    let mut pace_frames: isize = 0;
    let mut pace_total: isize = 0;
    let mut pace_min_q = u32::MAX;
    let mut pace_max_q = 0u32;
    let mut pace_start = 0u64;
    let mut pace_last = 0u64;
    // DINGBAT_FRAME_TRACE=<path>: one CSV row per present, written at quit:
    // slot due, emulation start/end, swap issued/returned, on the glass
    // (performance-counter ticks; due is 0 for a present with no new frame and
    // only paced play keeps it, shown 0 where unknown: OpenGL, or a hidden
    // window), and the frames emulated since the last present
    let trace_path = std::env::var("DINGBAT_FRAME_TRACE").unwrap_or_default();
    let mut trace: Vec<[u64; 8]> = Vec::new();
    let mut trace_frames = 0u64; // frames emulated since the last present
    let (mut trace_due, mut trace_end, mut trace_ready, mut trace_swap) = (0u64, 0u64, 0u64, 0u64);
    // DINGBAT_LATENCY_TEST=<trials>: inject an UP press where SDL keys are
    // applied; time until (a) the framebuffer differs and (b) that frame is
    // swapped. Needs a GBA ROM static until UP, responding next frame (tonc
    // m7_demo.gba).
    let mut lat_trials: isize = 0;
    if let Ok(n) = parse_int_str(&std::env::var("DINGBAT_LATENCY_TEST").unwrap_or_else(|_| "0".to_string())) {
        lat_trials = n;
    }
    let mut lat_state = 0; // 0 settle, 1 awaiting fb change, 2 awaiting present
    let mut lat_settle = 0;
    let mut lat_inject_at = 0u64;
    let mut lat_rng = 0x9E3779B97F4A7C15u64;
    let (mut lat_t0, mut lat_t1) = (0u64, 0u64);
    let mut lat_base: u32 = 0;
    let mut lat_wait = 0;
    let mut lat_change_ms: Vec<f64> = Vec::new();
    let mut lat_present_ms: Vec<f64> = Vec::new();
    let lat_freq = get_performance_frequency() as f64;
    let lat_ms = |a: u64, b: u64| -> f64 { (b - a) as f64 * 1000.0 / lat_freq };
    let lat_fb_hash = |g: &mut Gba| -> u32 {
        let mut result = 0x811C9DC5u32;
        for &v in g.ppu.framebuffer.iter() {
            result = (result ^ (v & 0xFF) as u32) * 0x01000193u32;
            result = (result ^ (v >> 8) as u32) * 0x01000193u32;
        }
        result
    };
    let lat_stats = |xs: &Vec<f64>| -> (f64, f64, f64) {
        let mut mn = xs[0];
        let mut mx = xs[0];
        let mut s = 0.0;
        for &x in xs.iter() {
            mn = f64::min(mn, x);
            mx = f64::max(mx, x);
            s += x;
        }
        (mn, s / xs.len() as f64, mx)
    };
    macro_rules! lat_poll_input {
        () => {{
            // Timed from when the press was due, as a real key's wait would be
            if lat_trials > 0
                && lat_state == 0
                && lat_inject_at != 0
                && gba_emu!(app).is_some()
                && get_performance_counter() >= lat_inject_at
            {
                lat_t0 = lat_inject_at;
                lat_inject_at = 0;
                lat_settle = 0;
                lat_base = lat_fb_hash(gba_emu!(app).unwrap());
                (gba_emu!(app).unwrap()).handle_input(Input::UP, true);
                lat_wait = 0;
                lat_state = 1;
            }
        }};
    }
    if lat_trials > 0 {
        println!(
            "LATENCY: present_interval={} ms, display refresh={} Hz",
            present_interval,
            dingbat_core::nim::nim_float32_str(refresh_hz)
        );
    }
    while app.running {
        #[cfg(feature = "gui_driver")]
        driver_poll(app.window.as_ref().unwrap());
        if get_ticks() - refresh_checked >= 1000 {
            refresh_checked = get_ticks();
            follow_refresh!();
        }
        let mut emulated = false;
        // Frame advance bypasses audio pacing: exactly one frame
        let stepping = app.paused && app.pending_step;
        app.pending_step = false;
        // The core's frame (or rewind step): a panic in it closes the game
        let ran = caught(|| {
            if app.rewinding && app.emu_kind != ekNone && app.netlink.is_none() && !online_on(app) {
                // ~30 pops/s of 10-frame snapshots ≈ 5x realtime. A snapshot restores
                // the framebuffer, so presenting shows the rewound frame.
                let now_r = get_ticks();
                if now_r - app.last_rewind_pop >= 33 {
                    app.last_rewind_pop = now_r;
                    // PORT: pop's raise is outside the Nim's try: it ends the program.
                    let snap = app.rewind.pop().unwrap_or_else(|e| panic!("{}", e));
                    if snap.len() > 0 {
                        input_log_event(app, "rewind");
                        let r: Result<(), String> = match app.emu_kind {
                            ekGBA => (gba_emu!(app).unwrap()).apply_state_payload(&snap).map_err(|e| e.msg),
                            ekGB => (gb_emu!(app).unwrap()).apply_state_payload(&snap).map_err(|e| e.msg),
                            ekNDS => {
                                if !nds_game::rewind_apply(app.nds.as_mut().unwrap(), &snap) {
                                    Err(last_state_error())
                                } else {
                                    Ok(())
                                }
                            }
                            ekNone => Ok(()),
                        };
                        match r {
                            Ok(()) => emulated = true,
                            Err(msg) => {
                                println!("Rewind failed: {}", msg);
                                app.rewinding = false;
                            }
                        }
                    }
                }
            } else if !app.paused || stepping {
                frame_start = get_performance_counter();
                match app.emu_kind {
                    ekGBA => {
                        if gba_emu!(app).is_some() && (stepping || gba_frame_due!()) {
                            if app.netlink.is_some() {
                                // Parked on the peer, it returns after LINK_FRAME_BUDGET_MS so
                                // input and drawing go on; the frame resumes next iteration.
                                match app.netlink.as_mut().unwrap().step_frame_for(LINK_FRAME_BUDGET_MS) {
                                    Ok(e) => emulated = e,
                                    Err(e) => {
                                        println!("NETLINK: link lost: {} — continuing single-player", e.msg);
                                        teardown_netlink(app, &e.msg);
                                    }
                                }
                            } else if online_on(app) {
                                emulated = online_step(app);
                            } else {
                                input_log_frame_start(app);
                                (gba_emu!(app).unwrap()).run_until_frame();
                                emulated = true;
                            }
                        }
                    }
                    ekGB => {
                        if gb_emu!(app).is_some() && (stepping || gb_frame_due!()) {
                            if online_on(app) {
                                emulated = online_step(app);
                            } else {
                                (gb_emu!(app).unwrap()).run_until_frame();
                                emulated = true;
                            }
                        }
                    }
                    ekNDS => {
                        if app.nds.is_some() && (stepping || nds_frame_due!()) {
                            let (v, m, pc) = (app.cfg.volume, app.cfg.mute, app.cfg.pitch_correct_ff);
                            nds_game::run_frame(app.nds.as_mut().unwrap(), v, m, pc);
                            emulated = true;
                        }
                    }
                    ekNone => {}
                }
                if emulated && is_paced!() {
                    trace_due = next_frame_due;
                    if trace_path.len() > 0 {
                        trace_end = get_performance_counter();
                    }
                    scheduler_frame_ran!();
                }
                if emulated {
                    trace_frames += 1;
                }
                if emulated && app.emu_kind == ekGBA && gba_emu!(app).is_some() {
                    note_gba_frame(app);
                }
                if emulated && app.cfg.rewind && app.netlink.is_none() && !online_on(app) {
                    match app.emu_kind {
                        ekGBA => {
                            let g = gba_emu!(app).unwrap();
                            let _ = app.rewind.maybe_push(g, &mut |g: &mut Gba| g.state_payload(), None);
                        }
                        ekGB => {
                            let g = gb_emu!(app).unwrap();
                            let _ = app.rewind.maybe_push(g, &mut |g: &mut Gb| g.state_payload(), None);
                        }
                        ekNDS => {
                            // A DS switched off has nothing to come back to
                            if !nds_game::powered_off(app.nds.as_mut().unwrap()) {
                                let n = app.nds.as_mut().unwrap();
                                let _ = app.rewind.maybe_push(n, &mut |n: &mut NdsGame| nds_game::rewind_payload(n), None);
                            }
                        }
                        ekNone => {}
                    }
                }
            }
        });
        if let Err(note) = ran {
            emulated = false;
            core_fault(app, &note);
        }
        if lat_trials > 0 && app.emu_kind == ekGBA && gba_emu!(app).is_some() && !app.paused {
            match lat_state {
                0 => {
                    if emulated {
                        lat_settle += 1;
                    }
                    if lat_settle >= 40 {
                        // let the screen go static between trials
                        // Random phase within the frame period, to sample the whole
                        // arrival-time distribution
                        if lat_inject_at == 0 {
                            lat_rng = lat_rng * 6364136223846793005u64 + 1442695040888963407u64;
                            lat_inject_at = get_performance_counter() + (lat_rng >> 33) % app.frame_ticks;
                        }
                    }
                }
                1 => {
                    if emulated {
                        if lat_fb_hash(gba_emu!(app).unwrap()) != lat_base {
                            lat_t1 = get_performance_counter();
                            lat_state = 2;
                        } else {
                            lat_wait += 1;
                            if lat_wait > 10 {
                                println!("LATENCY: no fb change within 10 frames — wrong ROM or key?");
                                (gba_emu!(app).unwrap()).handle_input(Input::UP, false);
                                lat_state = 0;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // Linked: the socket is read even while paused, and BYE ends the link.
        guard_core(app, service_netlink);
        guard_core(app, service_online);
        // States run at a frame boundary (a core parked mid-frame on the peer
        // keeps them pending)
        if (app.pending_save || app.pending_load) && app.emu_kind != ekNone && !link_mid_frame(app) {
            guard_core(app, process_pending_state);
        }
        poll_battery_notice(app);
        if pacing_log && app.emu_kind == ekGBA && gba_emu!(app).is_some() && !app.paused {
            // PORT: no getter under test_harness (the Nim app does not build so); 0 there.
            #[cfg(not(feature = "test_harness"))]
            let q = (gba_emu!(app).unwrap()).audio_queued_bytes();
            #[cfg(feature = "test_harness")]
            let q = 0u32;
            pace_min_q = u32::min(pace_min_q, q);
            pace_max_q = u32::max(pace_max_q, q);
            if emulated {
                if pace_start == 0 {
                    pace_start = get_ticks();
                    pace_last = pace_start;
                }
                pace_frames += 1;
                pace_total += 1;
            }
            if pace_start != 0 {
                let t = get_ticks();
                if t - pace_last >= 1000 {
                    let elapsed = (t - pace_start) as f64 / 1000.0;
                    println!(
                        "pacing t={:.2}s frames_1s={} total={} avg_fps={:.4} qmin={} qmax={}",
                        elapsed,
                        pace_frames,
                        pace_total,
                        (pace_total - 1) as f64 / elapsed,
                        pace_min_q,
                        pace_max_q
                    );
                    pace_last = t;
                    pace_frames = 0;
                    pace_min_q = u32::MAX;
                    pace_max_q = 0;
                }
            }
        }
        guard_core(app, handle_input);
        lat_poll_input!();
        update_rumble(app);
        update_link_auto(app);
        service_link_setup(app);
        let now = get_ticks();
        let mut presented = false;
        // A paced frame presents immediately (waiting for the next slot adds up to
        // a display period of latency). The interval bounds the present rate under
        // turbo and refreshes the UI when nothing ran; while paced frames arrive
        // they refresh the UI, as an extra present would compete with their swap.
        let ui_interval = if is_paced!() && !app.paused {
            u64::max(present_interval, 2 * app.frame_ticks * 1000 / sched_freq)
        } else {
            present_interval
        };
        // Unpaced, at most two presents are on their way to the glass (Metal:
        // each waits for a refresh, and a window's takes one more in the
        // compositor), so every refresh shows a new frame and the loop never
        // stalls behind a full queue; after two refreshes it presents anyway.
        let glass_free = pr::waiting() < 2 || now - last_present >= 2 * present_interval;
        // macOS: paced frames present as they run, except those a refill runs ahead
        // of their slots (filling the audio queue as play starts). Presented, they
        // queue ahead of the glass, and paced play, a little slower than the
        // display, takes ~10 s to drain them, each frame 15-30 ms later until then.
        let paced = is_paced!();
        let burst = cfg!(target_os = "macos") && frame_early;
        if (emulated && paced && !burst) || (!(emulated && paced) && now - last_present >= ui_interval && glass_free) {
            last_present = now;
            // Black letterbox behind a game; brand purple on the home screen.
            if app.emu_kind == ekNone {
                pr::begin(app.window.as_ref().unwrap(), 60.0f32 / 255.0, 61.0f32 / 255.0, 107.0f32 / 255.0);
            } else {
                pr::begin(app.window.as_ref().unwrap(), 0f32, 0f32, 0f32);
            }
            render_game(app);
            app.present_count += 1;
            if app.capture_after >= 0 && app.present_count >= app.capture_after {
                let (cx, cy, cw, ch) = game_viewport(app);
                let pix = pr::read(cx, cy, cw, ch);
                if pix.len() > 0 && png::write_png(&app.capture_path, cw, ch, 3, &pix) {
                    println!("capture written: {} {}x{}", app.capture_path, cw, ch);
                } else {
                    println!("capture FAILED: {}", app.capture_path);
                }
                app.running = false;
            }
            render_imgui(app);
            #[cfg(feature = "gui_driver")]
            driver_frame(app.window.as_ref().unwrap());
            if emulated && is_paced!() && !app.rewinding {
                let ready = get_performance_counter();
                if trace_path.len() > 0 {
                    trace_ready = ready;
                }
                let present_at = frame_start + present_hold;
                if ready < present_at {
                    delay_precise((present_at - ready) * 1_000_000_000u64 / sched_freq);
                }
                hold_learn!(ready - frame_start);
            }
            if trace_path.len() > 0 {
                trace_swap = get_performance_counter();
            }
            let present_seq = pr::present(app.window.as_ref().unwrap());
            presented = true;
            if app.pending_title.len() > 0 {
                let _ = set_window_title(app.window.as_ref().unwrap(), &app.pending_title);
                app.pending_title = "".to_string();
            }
            if trace_path.len() > 0 {
                trace.push([
                    if emulated { trace_due } else { 0u64 },
                    frame_start,
                    trace_end,
                    trace_ready,
                    trace_swap,
                    get_performance_counter(),
                    present_seq,
                    trace_frames,
                ]);
                trace_frames = 0;
            }
            if lat_trials > 0 && lat_state == 2 {
                let t2 = get_performance_counter();
                lat_change_ms.push(lat_ms(lat_t0, lat_t1));
                lat_present_ms.push(lat_ms(lat_t0, t2));
                println!(
                    "LATENCY trial {}: inject→fb-change {:.2} ms, inject→present {:.2} ms",
                    lat_present_ms.len(),
                    lat_ms(lat_t0, lat_t1),
                    lat_ms(lat_t0, t2)
                );
                (gba_emu!(app).unwrap()).handle_input(Input::UP, false);
                lat_state = 0;
                if lat_present_ms.len() as isize >= lat_trials {
                    let (c0, c1, c2) = lat_stats(&lat_change_ms);
                    let (p0, p1, p2) = lat_stats(&lat_present_ms);
                    println!("LATENCY inject→fb-change ms: min {:.2} avg {:.2} max {:.2}", c0, c1, c2);
                    println!("LATENCY inject→present ms:  min {:.2} avg {:.2} max {:.2}", p0, p1, p2);
                    app.running = false;
                }
            }
        }
        update_fps_title(app, emulated);
        if !emulated && !presented {
            // Idle without spinning. Close to a paced slot, wake on it exactly: a
            // late release moves the frame across a refresh (a repeat, then a
            // drop). Input is re-read on waking.
            let wait = next_frame_due - u64::min(next_frame_due, get_performance_counter());
            if is_paced!() && !app.paused && wait > 0 && wait <= precise_wait {
                delay_precise(wait * 1_000_000_000u64 / sched_freq);
                guard_core(app, handle_input);
                lat_poll_input!();
            } else {
                delay(1);
            }
        }
    }
    if trace_path.len() > 0 {
        let mut csv = format!(
            "# freq={} frame_ticks={}\ndue,start,emulated,ready,swap,swapped,shown,frames\n",
            get_performance_frequency(),
            app.frame_ticks
        );
        for r in trace.iter() {
            let mut row = *r;
            row[6] = pr::shown_at(r[6], get_performance_frequency() as u64);
            csv.push_str(&(row.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",") + "\n"));
        }
        if let Err(e) = std::fs::write(&trace_path, csv) {
            // PORT: the Nim's writeFile raise ends the program the same way.
            eprintln!("Error: unhandled exception: cannot open: {} [IOError] ({})", trace_path, e);
            std::process::exit(1);
        }
    }
    // The peer hears BYE instead of waiting out its timeout
    link_auto_stop(app);
    link_cancel_setup(app);
    teardown_netlink(app, "");
    if app.online.is_some() {
        online_link::quitting(app);
    }
    flush_saves(app);
    input_log_close(app);
    // Last first: the UI textures, the presenter, the window, SDL
    app.state_slot_texs = Default::default();
    app.gb_dbg = None;
    pr::shutdown();
    app.window = None;
    quit();
}
