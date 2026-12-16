//! The desktop's settings file (`~/.config/dingbat/dingbat.json`), read, and
//! written back merged with whatever another dingbat window saved meanwhile.

use dingbat_core::common::atomicfile::write_file_atomic;
use dingbat_core::common::input::*;
use dingbat_core::ord_enum;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

// Keycode name <-> SDL keycode table, mirroring the Crystal LibSDL::Keycode enum
// names (lowercased, e.g. "semicolon") so config files stay compatible.
pub const SDLK_SCANCODE_MASK: i32 = 1 << 30;

pub const SC_CAPSLOCK: i32 = 57;
pub const SC_F1: i32 = 58;
pub const SC_F2: i32 = 59;
pub const SC_F3: i32 = 60;
pub const SC_F4: i32 = 61;
pub const SC_F5: i32 = 62;
pub const SC_F6: i32 = 63;
pub const SC_F7: i32 = 64;
pub const SC_F8: i32 = 65;
pub const SC_F9: i32 = 66;
pub const SC_F10: i32 = 67;
pub const SC_F11: i32 = 68;
pub const SC_F12: i32 = 69;
pub const SC_PRINTSCREEN: i32 = 70;
pub const SC_SCROLLLOCK: i32 = 71;
pub const SC_PAUSE: i32 = 72;
pub const SC_INSERT: i32 = 73;
pub const SC_HOME: i32 = 74;
pub const SC_PAGEUP: i32 = 75;
pub const SC_END: i32 = 77;
pub const SC_PAGEDOWN: i32 = 78;
pub const SC_RIGHT: i32 = 79;
pub const SC_LEFT: i32 = 80;
pub const SC_DOWN: i32 = 81;
pub const SC_UP: i32 = 82;
pub const SC_LCTRL: i32 = 224;
pub const SC_LSHIFT: i32 = 225;
pub const SC_LALT: i32 = 226;
pub const SC_LGUI: i32 = 227;
pub const SC_RCTRL: i32 = 228;
pub const SC_RSHIFT: i32 = 229;
pub const SC_RALT: i32 = 230;
pub const SC_RGUI: i32 = 231;

pub const KEYCODE_TABLE: &[(&str, i32)] = &[
    // Printable / ASCII keycodes
    ("backspace", 8),
    ("tab", 9),
    ("return", 13),
    ("escape", 27),
    ("space", 32),
    ("exclaim", 33),
    ("quotedbl", 34),
    ("hash", 35),
    ("percent", 37),
    ("dollar", 38), // Crystal has DOLLAR=38 (typo; '&'=38 too)
    ("ampersand", 38),
    ("quote", 39),
    ("leftparen", 40),
    ("rightparen", 41),
    ("asterisk", 42),
    ("plus", 43),
    ("comma", 44),
    ("minus", 45),
    ("period", 46),
    ("slash", 47),
    ("key_0", 48),
    ("key_1", 49),
    ("key_2", 50),
    ("key_3", 51),
    ("key_4", 52),
    ("key_5", 53),
    ("key_6", 54),
    ("key_7", 55),
    ("key_8", 56),
    ("key_9", 57),
    ("colon", 58),
    ("semicolon", 59),
    ("less", 60),
    ("equals", 61),
    ("greater", 62),
    ("question", 63),
    ("at", 64),
    ("leftbracket", 91),
    ("backslash", 92),
    ("rightbracket", 93),
    ("caret", 94),
    ("underscore", 95),
    ("backquote", 96),
    ("a", 97),
    ("b", 98),
    ("c", 99),
    ("d", 100),
    ("e", 101),
    ("f", 102),
    ("g", 103),
    ("h", 104),
    ("i", 105),
    ("j", 106),
    ("k", 107),
    ("l", 108),
    ("m", 109),
    ("n", 110),
    ("o", 111),
    ("p", 112),
    ("q", 113),
    ("r", 114),
    ("s", 115),
    ("t", 116),
    ("u", 117),
    ("v", 118),
    ("w", 119),
    ("x", 120),
    ("y", 121),
    ("z", 122),
    ("delete", 127),
    // Scancode-masked keycodes
    ("capslock", SC_CAPSLOCK | SDLK_SCANCODE_MASK),
    ("f1", SC_F1 | SDLK_SCANCODE_MASK),
    ("f2", SC_F2 | SDLK_SCANCODE_MASK),
    ("f3", SC_F3 | SDLK_SCANCODE_MASK),
    ("f4", SC_F4 | SDLK_SCANCODE_MASK),
    ("f5", SC_F5 | SDLK_SCANCODE_MASK),
    ("f6", SC_F6 | SDLK_SCANCODE_MASK),
    ("f7", SC_F7 | SDLK_SCANCODE_MASK),
    ("f8", SC_F8 | SDLK_SCANCODE_MASK),
    ("f9", SC_F9 | SDLK_SCANCODE_MASK),
    ("f10", SC_F10 | SDLK_SCANCODE_MASK),
    ("f11", SC_F11 | SDLK_SCANCODE_MASK),
    ("f12", SC_F12 | SDLK_SCANCODE_MASK),
    ("printscreen", SC_PRINTSCREEN | SDLK_SCANCODE_MASK),
    ("scrolllock", SC_SCROLLLOCK | SDLK_SCANCODE_MASK),
    ("pause", SC_PAUSE | SDLK_SCANCODE_MASK),
    ("insert", SC_INSERT | SDLK_SCANCODE_MASK),
    ("home", SC_HOME | SDLK_SCANCODE_MASK),
    ("pageup", SC_PAGEUP | SDLK_SCANCODE_MASK),
    ("end", SC_END | SDLK_SCANCODE_MASK),
    ("pagedown", SC_PAGEDOWN | SDLK_SCANCODE_MASK),
    ("right", SC_RIGHT | SDLK_SCANCODE_MASK),
    ("left", SC_LEFT | SDLK_SCANCODE_MASK),
    ("down", SC_DOWN | SDLK_SCANCODE_MASK),
    ("up", SC_UP | SDLK_SCANCODE_MASK),
    ("lctrl", SC_LCTRL | SDLK_SCANCODE_MASK),
    ("lshift", SC_LSHIFT | SDLK_SCANCODE_MASK),
    ("lalt", SC_LALT | SDLK_SCANCODE_MASK),
    ("lgui", SC_LGUI | SDLK_SCANCODE_MASK),
    ("rctrl", SC_RCTRL | SDLK_SCANCODE_MASK),
    ("rshift", SC_RSHIFT | SDLK_SCANCODE_MASK),
    ("ralt", SC_RALT | SDLK_SCANCODE_MASK),
    ("rgui", SC_RGUI | SDLK_SCANCODE_MASK),
];

pub fn build_name_to_code() -> HashMap<String, i32> {
    let mut result = HashMap::new();
    for &(name, code) in KEYCODE_TABLE {
        result.insert(name.to_string(), code);
    }
    result
}

pub fn build_code_to_name() -> HashMap<i32, String> {
    // Reverse so the first entry for a duplicate code wins (DOLLAR/AMPERSAND = 38)
    let mut result = HashMap::new();
    for i in (0..KEYCODE_TABLE.len()).rev() {
        let (name, code) = KEYCODE_TABLE[i];
        result.insert(code, name.to_string());
    }
    result
}

pub static NAME_TO_CODE: LazyLock<HashMap<String, i32>> = LazyLock::new(build_name_to_code);
pub static CODE_TO_NAME: LazyLock<HashMap<i32, String>> = LazyLock::new(build_code_to_name);

pub fn key_name_to_code(name: &str) -> i32 {
    *NAME_TO_CODE.get(&name.to_ascii_lowercase()).unwrap_or(&-1)
}

pub fn key_code_to_name(code: i32) -> String {
    CODE_TO_NAME.get(&code).cloned().unwrap_or_default()
}

/// A key as the config file names it: the table name, else the decimal
/// keycode. Keypad keys and non-US letters have no table name; without the
/// number their binding was written as a blank key and lost.
pub fn keycode_file_name(code: i32) -> String {
    let mut result = key_code_to_name(code);
    if result.is_empty() {
        result = code.to_string();
    }
    result
}

pub fn keycode_from_file_name(name: &str) -> i32 {
    let mut result = key_name_to_code(name);
    if result < 0
        && !name.is_empty()
        && name.bytes().all(|c| c.is_ascii_digit())
        && let Ok(v) = name.parse::<isize>()
        && v <= i32::MAX as isize
    {
        result = v as i32;
    }
    result
}

pub fn input_from_name(name: &str) -> Result<Input, String> {
    match name.to_ascii_lowercase().as_str() {
        "up" => Ok(Input::UP),
        "down" => Ok(Input::DOWN),
        "left" => Ok(Input::LEFT),
        "right" => Ok(Input::RIGHT),
        "a" => Ok(Input::A),
        "b" => Ok(Input::B),
        "select" => Ok(Input::SELECT),
        "start" => Ok(Input::START),
        "l" => Ok(Input::L),
        "r" => Ok(Input::R),
        _ => Err(format!("Unknown input: {name}")),
    }
}

/// The name a settings file uses for an input.
pub trait InputName {
    fn name(self) -> &'static str;
}

impl InputName for Input {
    fn name(self) -> &'static str {
        match self {
            Input::UP => "UP",
            Input::DOWN => "DOWN",
            Input::LEFT => "LEFT",
            Input::RIGHT => "RIGHT",
            Input::A => "A",
            Input::B => "B",
            Input::SELECT => "SELECT",
            Input::START => "START",
            Input::L => "L",
            Input::R => "R",
        }
    }
}

impl InputName for DsInput {
    fn name(self) -> &'static str {
        match self {
            DsInput::X => "x",
            DsInput::Y => "y",
        }
    }
}

/// The style-insensitive form enum names are compared in: the first
/// character as is, the rest lowercased with `_` dropped.
pub fn ident_normalize(s: &str) -> String {
    let mut result = String::new();
    for (i, c) in s.chars().enumerate() {
        if i == 0 {
            result.push(c);
        } else if c.is_ascii_uppercase() {
            result.push(c.to_ascii_lowercase());
        } else if c != '_' {
            result.push(c);
        }
    }
    result
}

/// A DS-only input name, read style-insensitively (`ident_normalize`).
pub fn ds_input_from_name(s: &str) -> Option<DsInput> {
    match ident_normalize(s).as_str() {
        "x" => Some(DsInput::X),
        "y" => Some(DsInput::Y),
        _ => None,
    }
}

// Controller button names by SDL_GameControllerButton ordinal, matching
// SDL_GameControllerGetStringForButton; a table, so the settings file needs no SDL.
pub const CONTROLLER_BUTTON_NAMES: [&str; 15] = [
    "a",
    "b",
    "x",
    "y",
    "back",
    "guide",
    "start",
    "leftstick",
    "rightstick",
    "leftshoulder",
    "rightshoulder",
    "dpup",
    "dpdown",
    "dpleft",
    "dpright",
];

pub fn controller_button_name(button: i32) -> String {
    if button >= 0 && button < CONTROLLER_BUTTON_NAMES.len() as i32 {
        CONTROLLER_BUTTON_NAMES[button as usize].to_string()
    } else {
        String::new()
    }
}

pub fn controller_button_from_name(name: &str) -> i32 {
    let lowered = name.to_ascii_lowercase();
    for (i, n) in CONTROLLER_BUTTON_NAMES.iter().enumerate() {
        if *n == lowered {
            return i as i32;
        }
    }
    -1
}

// Default controller bindings, by SDL_GameControllerButton ordinal.
// X/Y intentionally duplicate A/B (GBA-style face buttons on a 4-button pad).
pub const DEFAULT_CONTROLLER_MAPPING: [(i32, Input); 12] = [
    (0, Input::A),      // a
    (1, Input::B),      // b
    (2, Input::A),      // x
    (3, Input::B),      // y
    (4, Input::SELECT), // back
    (6, Input::START),  // start
    (9, Input::L),      // leftshoulder
    (10, Input::R),     // rightshoulder
    (11, Input::UP),    // dpup
    (12, Input::DOWN),  // dpdown
    (13, Input::LEFT),  // dpleft
    (14, Input::RIGHT), // dpright
];

const _: () = {
    // Every emulated input must be reachable and no button may be bound twice
    let mut covered: u32 = 0;
    let mut i = 0;
    while i < DEFAULT_CONTROLLER_MAPPING.len() {
        let (btn, inp) = DEFAULT_CONTROLLER_MAPPING[i];
        covered |= 1 << (inp as u8);
        assert!(!CONTROLLER_BUTTON_NAMES[btn as usize].is_empty(), "unnamed controller button");
        i += 1;
    }
    let mut inp = 0;
    while inp < Input::COUNT {
        assert!(covered & (1 << inp) != 0, "default controller mapping misses an Input");
        inp += 1;
    }
    let mut i = 0;
    while i < DEFAULT_CONTROLLER_MAPPING.len() {
        let mut j = i + 1;
        while j < DEFAULT_CONTROLLER_MAPPING.len() {
            assert!(
                DEFAULT_CONTROLLER_MAPPING[i].0 != DEFAULT_CONTROLLER_MAPPING[j].0,
                "controller button bound twice in default mapping"
            );
            j += 1;
        }
        i += 1;
    }
};

pub fn default_controller_bindings() -> HashMap<i32, Input> {
    let mut result = HashMap::new();
    for (btn, inp) in DEFAULT_CONTROLLER_MAPPING {
        result.insert(btn, inp);
    }
    result
}

/// The pad's X and Y (by label, as the web maps a standard pad) are the
/// DS's X and Y. They also hold A and B above; in a DS game these win.
pub fn default_ds_controller_bindings() -> HashMap<i32, DsInput> {
    HashMap::from([(2, DsInput::X), (3, DsInput::Y)])
}

// Windows: %APPDATA%\dingbat (the native location); elsewhere: ~/.config/dingbat
pub static CONFIG_DIR: LazyLock<String> = LazyLock::new(|| {
    #[cfg(windows)]
    {
        let app = std::env::var("APPDATA").unwrap_or_default();
        format!("{}\\dingbat", app.trim_end_matches(['\\', '/']))
    }
    #[cfg(not(windows))]
    {
        "~/.config/dingbat".to_string()
    }
});
pub static CONFIG_FILE: LazyLock<String> = LazyLock::new(|| {
    #[cfg(windows)]
    {
        format!("{}\\dingbat.json", *CONFIG_DIR)
    }
    #[cfg(not(windows))]
    {
        format!("{}/dingbat.json", *CONFIG_DIR)
    }
});

/// A leading `~` or `~/` becomes the home directory.
pub fn expand_tilde(path: &str) -> String {
    let b = path.as_bytes();
    if b.is_empty() || b[0] != b'~' {
        return path.to_string();
    }
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    let home = home.trim_end_matches(['/', '\\']);
    if b.len() == 1 {
        format!("{home}/")
    } else if b[1] == b'/' || b[1] == b'\\' {
        format!("{home}/{}", &path[2..])
    } else {
        path.to_string()
    }
}

/// The working directory; "" when it is gone.
pub fn get_current_dir() -> String {
    std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The per-user config/data directory (tilde expanded)
pub fn config_dir() -> String {
    expand_tilde(&CONFIG_DIR)
}

// Default keybindings: arrows = D-pad, Z=A, X=B, Backspace=SELECT,
// Return=START, A=L, S=R
pub fn default_keybindings() -> HashMap<i32, Input> {
    let mut result = HashMap::new();
    result.insert(key_name_to_code("up"), Input::UP);
    result.insert(key_name_to_code("down"), Input::DOWN);
    result.insert(key_name_to_code("left"), Input::LEFT);
    result.insert(key_name_to_code("right"), Input::RIGHT);
    result.insert(key_name_to_code("z"), Input::A);
    result.insert(key_name_to_code("x"), Input::B);
    result.insert(key_name_to_code("backspace"), Input::SELECT);
    result.insert(key_name_to_code("return"), Input::START);
    result.insert(key_name_to_code("a"), Input::L);
    result.insert(key_name_to_code("s"), Input::R);
    result
}

pub fn homerow_keybindings() -> HashMap<i32, Input> {
    let mut result = HashMap::new();
    result.insert(key_name_to_code("e"), Input::UP);
    result.insert(key_name_to_code("d"), Input::DOWN);
    result.insert(key_name_to_code("s"), Input::LEFT);
    result.insert(key_name_to_code("f"), Input::RIGHT);
    result.insert(key_name_to_code("k"), Input::A);
    result.insert(key_name_to_code("j"), Input::B);
    result.insert(key_name_to_code("l"), Input::SELECT);
    result.insert(key_name_to_code("semicolon"), Input::START);
    result.insert(key_name_to_code("w"), Input::L);
    result.insert(key_name_to_code("r"), Input::R);
    result
}

// The DS's X and Y on the keyboard: free keys in each preset, the web's
// choice (D and C beside Z/X; I and U beside the home-row J/K)
pub fn default_ds_keybindings() -> HashMap<i32, DsInput> {
    HashMap::from([(key_name_to_code("d"), DsInput::X), (key_name_to_code("c"), DsInput::Y)])
}

pub fn homerow_ds_keybindings() -> HashMap<i32, DsInput> {
    HashMap::from([(key_name_to_code("i"), DsInput::X), (key_name_to_code("u"), DsInput::Y)])
}

ord_enum! {
    /// GPU upscale filter. Stored by string value so new
    /// filters can be appended without churning saved files.
    pub enum VideoFilter {
        None,
        Hq4x,
        Xbr,
        // Screen-structure looks share the selector with the smoothing filters so
        // exactly one is active. Not shader filter_mode values; the frontends
        // translate them.
        Grid,
        Subpixel,
    }
}
impl VideoFilter {
    /// The name a settings file uses for the filter.
    pub fn name(self) -> &'static str {
        match self {
            VideoFilter::None => "none",
            VideoFilter::Hq4x => "hq4x",
            VideoFilter::Xbr => "xbr",
            VideoFilter::Grid => "grid",
            VideoFilter::Subpixel => "rgb",
        }
    }
}

/// A filter name, read style-insensitively (`ident_normalize`).
impl std::str::FromStr for VideoFilter {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match ident_normalize(s).as_str() {
            "none" => Ok(VideoFilter::None),
            "hq4x" => Ok(VideoFilter::Hq4x),
            "xbr" => Ok(VideoFilter::Xbr),
            "grid" => Ok(VideoFilter::Grid),
            "rgb" => Ok(VideoFilter::Subpixel),
            _ => Err(format!("Invalid enum value: {s}")),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub explorer_dir: String,
    pub keybindings: HashMap<i32, Input>,
    pub controller_bindings: HashMap<i32, Input>, // SDL_GamepadButton ordinal (SDL 2's numbers) → Input
    pub recents: Vec<String>,
    pub run_bios: bool,
    pub bios_path: String, // GBA BIOS path
    pub headless: bool,
    pub gb_bootrom_path: String, // GB/GBC boot ROM path
    pub gb_rumble: bool,         // GB MBC5 and GBA GPIO; "gb_" kept for config-file compat
    pub use_hle: bool,           // use HLE BIOS for SWI calls
    pub hle_after_bios: bool,    // run real BIOS for init, then use HLE for SWI calls
    pub volume: isize,           // master volume 0..100
    pub mute: bool,
    pub color_correction: bool,
    pub video_filter: VideoFilter,
    pub lcd_response: bool,
    pub preserve_aspect: bool,
    // sgb_enable is OFF by default (a fresh install plays monochrome carts as
    // a Game Boy); sgb_border defaults ON, being most of what the adapter does.
    pub sgb_enable: bool,
    pub sgb_border: bool,
    pub rewind: bool,
    pub pitch_correct_ff: bool,
    pub audio_lowpass: bool, // analog-output low-pass on the GBA mix (cap/speaker smoothing)
    // GBA DirectSound FIFO interpolation (cubic): on removes reconstruction
    // noise; off is the bit-true DAC output.
    pub fifo_interp: bool,
    pub mp2k_hle: bool,
    pub frame_size: isize, // window size, a multiple of the native picture (1..8)
    pub fullscreen: bool,
    // The "nds" keys are written only when they differ from their defaults, so
    // a file from a user who never turned DS beta on stays as it was.
    pub ds_beta: bool,
    pub nds_bios9_path: String,
    pub nds_bios7_path: String,
    pub nds_firmware_path: String,
    pub nds_keybindings: HashMap<i32, DsInput>,
    pub nds_controller_bindings: HashMap<i32, DsInput>,
    pub nds_hd: isize, // DS 3D resolution: 1 = native, 2..4 (HD 3D)
    // Each file key's text as this process last read or wrote it. save_config
    // writes only the keys whose value differs and takes the rest from the
    // file as it is now, so a second dingbat window's changes survive.
    pub file_entries: HashMap<String, String>,
    pub notice: String,
    pub save_error: String, // the last write's failure; "" once one succeeds
}

impl Config {
    /// The settings a missing file gives (the Default is empty).
    pub fn with_defaults() -> Self {
        Config {
            explorer_dir: get_current_dir(),
            keybindings: default_keybindings(),
            controller_bindings: default_controller_bindings(),
            recents: vec![],
            run_bios: false,
            use_hle: true, // fresh configs have no BIOS file → HLE
            bios_path: String::new(),
            headless: false,
            gb_bootrom_path: String::new(),
            gb_rumble: true,
            volume: 100,
            mute: false,
            color_correction: true,
            video_filter: VideoFilter::None,
            lcd_response: false,
            preserve_aspect: true,
            sgb_enable: false,
            sgb_border: true,
            rewind: true,
            // Both on since defaults rev 2 (CONFIG_DEFAULTS_REV).
            pitch_correct_ff: true,
            audio_lowpass: true,
            fifo_interp: true,
            mp2k_hle: false,
            frame_size: 3,
            fullscreen: false,
            ds_beta: false,
            nds_keybindings: default_ds_keybindings(),
            nds_controller_bindings: default_ds_controller_bindings(),
            nds_hd: 1,
            ..Default::default()
        }
    }
}

impl Config {
    /// Every setting back to Config::with_defaults()'s, keeping the user's data (file
    /// paths, recents, the explorer folder), the runtime headless flag and
    /// this process's file bookkeeping. A field added later resets too.
    pub fn reset_to_defaults(&mut self) {
        let mut d = Config::with_defaults();
        d.explorer_dir = self.explorer_dir.clone();
        d.recents = self.recents.clone();
        d.bios_path = self.bios_path.clone();
        d.gb_bootrom_path = self.gb_bootrom_path.clone();
        d.nds_bios9_path = self.nds_bios9_path.clone();
        d.nds_bios7_path = self.nds_bios7_path.clone();
        d.nds_firmware_path = self.nds_firmware_path.clone();
        d.headless = self.headless;
        d.fullscreen = self.fullscreen; // where the window is, not a setting
        d.file_entries = self.file_entries.clone();
        d.notice = self.notice.clone();
        d.save_error = self.save_error.clone();
        *self = d;
    }
}

/// The command line's BIOS choices. They hold for this run only: kept
/// in the app, never written into the Config, so never saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BootOverrides {
    pub use_hle: bool,          // --hle
    pub hle_after_bios: bool,   // --hle-after-bios
    pub run_bios: Option<bool>, // --run-bios / --skip-bios, the last one given
    pub bios_path: String,      // `dingbat BIOS ROM`
}

/// What a ROM load boots with: the saved settings, then the overrides,
/// then the GBA fallback when no BIOS image is there to run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BootSettings {
    pub bios_path: String,
    pub run_bios: bool, // GBA: boot through the BIOS intro
    pub use_hle: bool,
    pub hle_after_bios: bool,
    pub gb_run_bios: bool, // GB: run the boot ROM (its own path; no fallback needed)
    pub note: String,      // why the GBA does not boot as configured; "" when it does
}

/// There is something at `path` and it is not a directory.
pub fn file_exists(path: &str) -> bool {
    std::fs::metadata(path).map(|m| !m.is_dir()).unwrap_or(false)
}

pub fn dir_exists(path: &str) -> bool {
    std::fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false)
}

pub fn gba_bios_file_ok(path: &str) -> bool {
    !path.is_empty() && file_exists(path)
}

impl Config {
    pub fn boot_settings(&self, ov: &BootOverrides) -> BootSettings {
        let mut result = BootSettings {
            bios_path: self.bios_path.clone(),
            run_bios: self.run_bios,
            use_hle: self.use_hle,
            hle_after_bios: self.hle_after_bios,
            ..Default::default()
        };
        if ov.use_hle {
            result.use_hle = true;
            result.run_bios = false;
        }
        if ov.hle_after_bios {
            result.hle_after_bios = true;
            result.run_bios = true;
        }
        if !ov.bios_path.is_empty() {
            result.bios_path = ov.bios_path.clone();
            // An explicit BIOS implies real-BIOS mode unless --hle* was passed
            if !ov.use_hle && !ov.hle_after_bios {
                result.use_hle = false;
            }
        }
        if let Some(r) = ov.run_bios {
            result.run_bios = r;
        }
        result.gb_run_bios = result.run_bios;
        // Without an image the core maps a stub that answers IRQs only: a BIOS
        // call from anywhere but HLE, or an intro, would hang at the stub.
        if !gba_bios_file_ok(&result.bios_path) && (!result.use_hle || result.run_bios) {
            result.note = (if result.bios_path.is_empty() {
                "No GBA BIOS file is set".to_string()
            } else {
                format!("The GBA BIOS file {} is missing", result.bios_path)
            }) + ", so GBA games use HLE and skip the intro.";
            result.use_hle = true;
            result.run_bios = false;
        }
        result
    }
}

impl BootOverrides {
    /// The overrides in force, as the command line spelled them; "" for none.
    pub fn describe(&self) -> String {
        let mut parts: Vec<String> = vec![];
        if self.use_hle {
            parts.push("--hle".to_string());
        }
        if self.hle_after_bios {
            parts.push("--hle-after-bios".to_string());
        }
        if let Some(r) = self.run_bios {
            parts.push(if r { "--run-bios" } else { "--skip-bios" }.to_string());
        }
        if !self.bios_path.is_empty() {
            parts.push(format!("BIOS {}", self.bios_path));
        }
        parts.join(", ")
    }
}

/// Rev 2 (2026-09-30) turned pitch_correct_ff and audio_lowpass on: a rev-1
/// file's `false` for those two is the old default saved with some other
/// change, not a choice, so a rev-1 file takes the new defaults for them.
pub const CONFIG_DEFAULTS_REV: isize = 2;

/// The settings `j` (the file's top-level object) gives, the defaults for
/// the rest. A value of the wrong type is skipped, or, for a bool, read as
/// the default named here.
pub fn parse_config(j: &Map<String, Value>) -> Config {
    let mut cfg = Config::with_defaults();
    let get_bool = |v: &Value, default: bool| v.as_bool().unwrap_or(default);
    let get_int = |v: Option<&Value>| v.and_then(Value::as_i64).map(|n| n as isize);
    let get_str = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    fn get_obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
        v.and_then(Value::as_object)
    }
    let defaults_rev = get_int(j.get("defaults_rev")).unwrap_or(1);
    if let Some(s) = get_str(j.get("explorer_dir")) {
        cfg.explorer_dir = s;
    }
    if let Some(a) = j.get("recents").and_then(Value::as_array) {
        cfg.recents = a.iter().filter_map(|r| r.as_str().map(str::to_string)).collect();
    }
    for (key, field, default) in [
        ("run_bios", &mut cfg.run_bios, false),
        ("mute", &mut cfg.mute, false),
        ("color_correction", &mut cfg.color_correction, true),
        ("lcd_response", &mut cfg.lcd_response, false),
        ("preserve_aspect", &mut cfg.preserve_aspect, true),
        ("rewind", &mut cfg.rewind, true),
        ("fifo_interp", &mut cfg.fifo_interp, true),
        ("mp2k_hle", &mut cfg.mp2k_hle, false),
        ("fullscreen", &mut cfg.fullscreen, false),
    ] {
        if let Some(v) = j.get(key) {
            *field = get_bool(v, default);
        }
    }
    if defaults_rev >= 2 {
        if let Some(v) = j.get("pitch_correct_ff") {
            cfg.pitch_correct_ff = get_bool(v, true);
        }
        if let Some(v) = j.get("audio_lowpass") {
            cfg.audio_lowpass = get_bool(v, true);
        }
    }
    if let Some(n) = get_int(j.get("volume")) {
        cfg.volume = n.clamp(0, 100);
    }
    if let Some(s) = get_str(j.get("video_filter")) {
        cfg.video_filter = s.parse::<VideoFilter>().unwrap_or(VideoFilter::None);
    }
    if let Some(n) = get_int(j.get("frame_size")) {
        cfg.frame_size = n.clamp(1, 8);
    }
    let mut hle_key_present = false;
    if let Some(gba) = get_obj(j.get("gba")) {
        if let Some(s) = get_str(gba.get("bios")) {
            cfg.bios_path = s;
        }
        if let Some(v) = gba.get("hle") {
            hle_key_present = true;
            cfg.use_hle = get_bool(v, false);
        }
        if let Some(v) = gba.get("hle_after_bios") {
            cfg.hle_after_bios = get_bool(v, false);
        }
    }
    if !hle_key_present {
        // No saved SWI mode: HLE exactly when no BIOS file is set.
        cfg.use_hle = cfg.bios_path.is_empty();
    }
    if let Some(gb) = get_obj(j.get("gb")) {
        if let Some(s) = get_str(gb.get("bootrom")) {
            cfg.gb_bootrom_path = s;
        }
        for (key, field) in
            [("rumble", &mut cfg.gb_rumble), ("sgb", &mut cfg.sgb_enable), ("sgb_border", &mut cfg.sgb_border)]
        {
            if let Some(b) = gb.get(key).and_then(Value::as_bool) {
                *field = b;
            }
        }
    }
    if let Some(nds) = get_obj(j.get("nds")) {
        if let Some(b) = nds.get("beta").and_then(Value::as_bool) {
            cfg.ds_beta = b;
        }
        for (key, field) in [
            ("bios9", &mut cfg.nds_bios9_path),
            ("bios7", &mut cfg.nds_bios7_path),
            ("firmware", &mut cfg.nds_firmware_path),
        ] {
            if let Some(s) = get_str(nds.get(key)) {
                *field = s;
            }
        }
        if let Some(n) = get_int(nds.get("hd")) {
            cfg.nds_hd = n.clamp(1, 4);
        }
        if let Some(t) = get_obj(nds.get("keybindings")) {
            cfg.nds_keybindings = bindings(t, keycode_from_file_name, ds_input_from_name);
        }
        if let Some(t) = get_obj(nds.get("controller_bindings")) {
            cfg.nds_controller_bindings = bindings(t, controller_button_from_name, ds_input_from_name);
        }
    }
    let input = |s: &str| input_from_name(s).ok();
    if let Some(t) = get_obj(j.get("keybindings")) {
        cfg.keybindings = bindings(t, keycode_from_file_name, input);
    }
    if let Some(t) = get_obj(j.get("controller_bindings")) {
        cfg.controller_bindings = bindings(t, controller_button_from_name, input);
    }
    cfg
}

/// A table of key or button names to input names; a pair either side of
/// which is not a name is skipped.
fn bindings<T>(t: &Map<String, Value>, code: fn(&str) -> i32, input: impl Fn(&str) -> Option<T>) -> HashMap<i32, T> {
    let mut result = HashMap::new();
    for (k, v) in t {
        let c = code(k);
        if c >= 0
            && let Some(x) = input(v.as_str().unwrap_or(""))
        {
            result.insert(c, x);
        }
    }
    result
}

/// None when the text is not a settings file (not JSON, or not an object).
/// serde_json refuses nesting past 128, so no file can exhaust the stack.
pub fn parse_config_text(text: &str) -> Option<Config> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(j)) => Some(parse_config(&j)),
        _ => None,
    }
}

/// Renames an unreadable config file out of the way, never over an earlier
/// one; the new name, or "" when it could not be moved.
pub fn move_aside(path: &str) -> String {
    let mut result = format!("{path}.bad");
    let mut n = 1;
    while file_exists(&result) || dir_exists(&result) {
        n += 1;
        result = format!("{path}.bad{n}");
    }
    if std::fs::rename(path, &result).is_err() {
        result = String::new();
    }
    result
}

fn json_str(s: &str) -> String {
    Value::from(s).to_string()
}

/// `{ "k": v, ... }` as the file lays it out, its members one level in from
/// `indent`; each `v` is already laid out at that level.
fn json_object(members: &[(String, String)], indent: usize) -> String {
    if members.is_empty() {
        return "{}".to_string();
    }
    let pad = " ".repeat(indent + 2);
    let lines: Vec<String> = members.iter().map(|(k, v)| format!("{pad}{}: {v}", json_str(k))).collect();
    format!("{{\n{}\n{}}}", lines.join(",\n"), " ".repeat(indent))
}

fn json_array(items: &[String], indent: usize) -> String {
    if items.is_empty() {
        return "[]".to_string();
    }
    let pad = " ".repeat(indent + 2);
    let lines: Vec<String> = items.iter().map(|s| format!("{pad}{}", json_str(s))).collect();
    format!("[\n{}\n{}]", lines.join(",\n"), " ".repeat(indent))
}

/// A binding table, sorted by input so the same bindings always read the
/// same; a code with no name is left out.
fn bindings_text<T: InputName + Copy>(
    t: &HashMap<i32, T>,
    name: fn(i32) -> String,
    sort_key: impl Fn(i32, T) -> isize,
    indent: usize,
) -> String {
    let mut members: Vec<(isize, String, String)> = vec![];
    for (k, v) in t {
        let n = name(*k);
        if !n.is_empty() {
            members.push((sort_key(*k, *v), n, v.name().to_ascii_lowercase()));
        }
    }
    members.sort();
    let members: Vec<(String, String)> = members.into_iter().map(|(_, k, v)| (k, json_str(&v))).collect();
    json_object(&members, indent)
}

/// (key, value as written); "gba.hle" sits in "gba". A value of "" is not
/// written.
pub type ConfigEntry = (String, String);

impl Config {
    /// The file, one entry per key.
    pub fn config_entries(&self) -> Vec<ConfigEntry> {
        let e = |k: &str, t: String| (k.to_string(), t);
        let b = |v: bool| v.to_string();
        // The DS keys are left out at their defaults, so a file written with DS
        // beta never touched is the file a build without it writes.
        let nds_path = |v: &str| if v.is_empty() { String::new() } else { json_str(v) };
        let nds_bindings = |t: &HashMap<i32, DsInput>, d: &HashMap<i32, DsInput>, name: fn(i32) -> String| {
            if t == d { String::new() } else { bindings_text(t, name, |_, v| v.ord(), 4) }
        };
        vec![
            e("defaults_rev", CONFIG_DEFAULTS_REV.to_string()),
            e("explorer_dir", json_str(&self.explorer_dir)),
            e("keybindings", bindings_text(&self.keybindings, keycode_file_name, |_, v| v.ord(), 2)),
            e(
                "controller_bindings",
                bindings_text(&self.controller_bindings, controller_button_name, |k, _| k as isize, 2),
            ),
            e("recents", json_array(&self.recents, 2)),
            e("run_bios", b(self.run_bios)),
            e("volume", self.volume.to_string()),
            e("mute", b(self.mute)),
            e("color_correction", b(self.color_correction)),
            e("video_filter", json_str(self.video_filter.name())),
            e("lcd_response", b(self.lcd_response)),
            e("preserve_aspect", b(self.preserve_aspect)),
            e("rewind", b(self.rewind)),
            e("pitch_correct_ff", b(self.pitch_correct_ff)),
            e("audio_lowpass", b(self.audio_lowpass)),
            e("fifo_interp", b(self.fifo_interp)),
            e("mp2k_hle", b(self.mp2k_hle)),
            e("frame_size", self.frame_size.to_string()),
            e("fullscreen", b(self.fullscreen)),
            e("gba.bios", json_str(&self.bios_path)),
            e("gba.hle", b(self.use_hle)),
            e("gba.hle_after_bios", b(self.hle_after_bios)),
            e("gb.bootrom", json_str(&self.gb_bootrom_path)),
            e("gb.rumble", b(self.gb_rumble)),
            e("gb.sgb", b(self.sgb_enable)),
            e("gb.sgb_border", b(self.sgb_border)),
            e("nds.beta", if self.ds_beta { b(true) } else { String::new() }),
            e("nds.bios9", nds_path(&self.nds_bios9_path)),
            e("nds.bios7", nds_path(&self.nds_bios7_path)),
            e("nds.firmware", nds_path(&self.nds_firmware_path)),
            e("nds.hd", if self.nds_hd != 1 { self.nds_hd.to_string() } else { String::new() }),
            e("nds.keybindings", nds_bindings(&self.nds_keybindings, &default_ds_keybindings(), keycode_file_name)),
            e(
                "nds.controller_bindings",
                nds_bindings(&self.nds_controller_bindings, &default_ds_controller_bindings(), controller_button_name),
            ),
        ]
    }
}

pub fn entry_table(entries: &[ConfigEntry]) -> HashMap<String, String> {
    let mut result = HashMap::new();
    for (key, text) in entries {
        result.insert(key.clone(), text.clone());
    }
    result
}

impl Config {
    /// save_config would write the same settings for both (bindings compared
    /// as sets, whatever order they were made in).
    pub fn same_file(&self, b: &Config) -> bool {
        self.config_entries() == b.config_entries()
    }
}

/// The file's text: the entries in their order, then each "a.b" in object
/// "a", the objects in their order.
pub fn render_entries(entries: &[ConfigEntry]) -> String {
    let mut top: Vec<(String, String)> = vec![];
    let mut sections: Vec<(String, Vec<(String, String)>)> = vec![];
    for (key, text) in entries {
        if text.is_empty() {
            continue;
        }
        match key.split_once('.') {
            None => top.push((key.clone(), text.clone())),
            Some((sec, name)) => match sections.last_mut() {
                Some((s, members)) if s == sec => members.push((name.to_string(), text.clone())),
                _ => sections.push((sec.to_string(), vec![(name.to_string(), text.clone())])),
            },
        }
    }
    for (sec, members) in &sections {
        top.push((sec.clone(), json_object(members, 2)));
    }
    json_object(&top, 0) + "\n"
}

/// The settings at `path`, or the defaults when there is no file. A file
/// that does not parse is moved aside rather than left for the next save to
/// overwrite with defaults, and `notice` says where it went.
pub fn load_config_file(path: &str) -> Config {
    let mut result: Option<Config> = None;
    if file_exists(path) {
        let mut text = String::new();
        // A file that is not UTF-8 is read lossily.
        if let Ok(b) = std::fs::read(path) {
            text = String::from_utf8_lossy(&b).into_owned();
        }
        result = parse_config_text(&text);
        if result.is_none() {
            let mut r = Config::with_defaults();
            let aside = move_aside(path);
            r.notice = if !aside.is_empty() {
                format!(
                    "Your settings file could not be read, so dingbat started with \
                     default settings. The old file was kept as {aside}."
                )
            } else {
                format!(
                    "Your settings file {path} could not be read, so dingbat \
                     started with default settings. Changes will not be saved over it."
                )
            };
            result = Some(r);
        }
    }
    let mut result = result.unwrap_or_else(Config::with_defaults);
    result.file_entries = entry_table(&result.config_entries());
    result
}

pub fn load_config() -> Config {
    load_config_file(&expand_tilde(&CONFIG_FILE))
}

impl Config {
    /// Writes the keys this process changed since it last read or wrote the
    /// file, over the file as it is now: another dingbat window's changes to
    /// any other key survive. The write replaces the file in one step. Never
    /// fails: a failure is kept in `save_error` and reported once in `notice`,
    /// until a write succeeds.
    pub fn save_config_file(&mut self, path: &str) {
        let current = self.config_entries();
        let mut merged = current.clone();
        let r = (|| -> Result<(), String> {
            if let Some(parent) = std::path::Path::new(path).parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            if file_exists(path) {
                let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                let on_disk = parse_config_text(&String::from_utf8_lossy(&bytes));
                match on_disk {
                    None => {
                        let aside = move_aside(path);
                        if aside.is_empty() {
                            return Err(format!("{path} does not parse and could not be moved aside"));
                        }
                        self.notice = format!(
                            "Your settings file had been damaged. It was kept as {aside} \
                         and replaced with the current settings."
                        );
                    }
                    Some(on_disk) => {
                        let theirs = entry_table(&on_disk.config_entries());
                        for e in merged.iter_mut() {
                            if self.file_entries.get(&e.0).map(|s| s.as_str()).unwrap_or("") == e.1
                                && theirs.contains_key(&e.0)
                            {
                                e.1 = theirs[&e.0].clone();
                            }
                        }
                    }
                }
            }
            write_file_atomic(path, render_entries(&merged).as_bytes(), true).map_err(|e| e.to_string())?;
            self.file_entries = entry_table(&current);
            self.save_error = String::new();
            Ok(())
        })();
        if let Err(msg) = r {
            if self.save_error.is_empty() {
                self.notice = format!("Settings could not be saved ({msg}). Changes last until dingbat quits.");
            }
            self.save_error = msg;
        }
    }

    pub fn save_config(&mut self) {
        self.save_config_file(&expand_tilde(&CONFIG_FILE))
    }
}
