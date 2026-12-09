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
//!
//! PORT: the Nim's `var app: AppState` and the module's other globals are
//! one `App` (rust/DESKTOP_SPLIT.md rule 1); every proc takes
//! `app: &mut App` first. The app's cores are reached through `gba_emu!` /
//! `gb_emu!` (rule 3).
#![forbid(unsafe_code)]
#![allow(non_camel_case_types, non_upper_case_globals, non_snake_case)]
#![allow(unused_imports, unused_variables, unused_mut, unused_assignments, dead_code, unused_parens)]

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
pub use dingbat_core::gb::{self, Gb, GbLink, GbRollbackSession};
pub use dingbat_core::gba::{self, Gba, Link, NetLink, NetLinkError, RollbackSession};
pub use dingbat_core::nds;
pub use dingbat_core::common::lcd_response;
pub use dingbat_core::{knob, nim_enum};

pub use dingbat_desktop::sys::imgui::*;
pub use dingbat_desktop::sys::sdl::*;

pub use dingbat_desktop::cheats_widget::*;
pub use dingbat_desktop::config_editor::*;
pub use dingbat_desktop::controller_widget::*;
pub use dingbat_desktop::file_explorer::*;
pub use dingbat_desktop::game_load::*;
pub use dingbat_desktop::game_lock::*;
pub use dingbat_desktop::gb_debug::*;
pub use dingbat_desktop::gba_debug::*;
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
#[cfg(feature = "gui_driver")]
pub use dingbat_desktop::gui_driver::*;
// `from dingbat/frontend/presenter as pr import nil`
pub use dingbat_desktop::presenter as pr;
pub use dingbat_desktop::png;
pub use dingbat_desktop::{game_load, game_lock, nds_game, online_link, persist};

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

mod app_input;
mod app_load;
mod app_netlink;
mod app_online;
mod app_render;
mod app_ui;

pub use app_input::*;
pub use app_load::*;
pub use app_netlink::*;
pub use app_online::*;
pub use app_render::*;
pub use app_ui::*;

// D6 STAND-INS: the front-end types App holds whose modules have not landed
// yet, so App compiles today. Each goes as its module lands (an item here
// shadows the module's glob import above).
mod stand_ins {
    use super::*;
    #[derive(Default)] pub struct Look;
    #[derive(Default)] pub struct FileExplorer;
    #[derive(Default)] pub struct ConfigEditor;
    #[derive(Default)] pub struct GbaDebug;
    #[derive(Default)] pub struct GbDebug;
    #[derive(Default)] pub struct CheatsWidget;
    #[derive(Default)] pub struct SaveStatesWidget;
    pub const NUM_SLOTS: isize = 9;
    #[derive(Default)] pub struct GameLock;
    #[derive(Default)] pub struct BatteryNotice;
    #[derive(Default)] pub struct LinkCable { pub pending: Option<NetLink> }
    #[derive(Default)] pub struct OnlineLink {
        pub rb_gba: Option<RollbackSession>,
        pub rb_gb: Option<GbRollbackSession>,
        pub rb_local: isize,
        pub reconnect_away: bool,
        pub peer_away_shown: bool,
    }
    pub fn started(ol: &OnlineLink) -> bool { false }
    pub fn reconnecting(ol: &OnlineLink) -> bool { false }
    pub const SIGNAL_URL: &str = "wss://signal.dingbat.gg/signal";
    pub const CODE_MAX: isize = 12;
    #[derive(Default)] pub struct FullscreenTrack;
    #[derive(Default)] pub struct HeldInput;
    #[derive(Default)] pub struct NdsGame;
}
pub use stand_ins::{
    BatteryNotice, CODE_MAX, CheatsWidget, ConfigEditor, FileExplorer, FullscreenTrack, GameLock,
    GbDebug, GbaDebug, HeldInput, LinkCable, Look, NUM_SLOTS, NdsGame, OnlineLink, SaveStatesWidget,
    SIGNAL_URL, reconnecting, started,
};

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
    pub window: Option<CPtr<SDL_Window>>,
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
    pub state_slot_texs: [u64; NUM_SLOTS as usize], // thumbnails for the grid (0 = none)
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
    pub online_paused: bool,     // app.paused as last told to (or by) the friend
    pub online_turbo: bool,      // 2x Speed, the same
    pub online_moved_at: u64,    // last frame the session advanced (getTicks)
    pub online_froze: bool,      // the snapshot paused the game; setup still running
    pub online_was_paused: bool, // and whether it was paused before that
    pub toast: String,           // a line under the game for a few seconds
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
    pub controllers: HashMap<SDL_JoystickID, CPtr<SDL_Gamepad>>,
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
            cheats: CheatsWidget::default(),
            save_states: SaveStatesWidget::default(),
            state_slot_texs: [0; NUM_SLOTS as usize],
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
            link: LinkCable::default(),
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
    if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// Nim `fileExists`.
pub fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

fn main() {}
