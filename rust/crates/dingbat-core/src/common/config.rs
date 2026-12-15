//! Port of `src/dingbat/common/config.nim`: the desktop's settings file
//! (`~/.config/dingbat/dingbat.yml`), read, and written back merged with
//! whatever another dingbat window saved meanwhile.
//!
//! There is no yaml crate in the core: `load_to_json` at the bottom is a
//! hand-written reader for the YAML a settings file uses (block and flow
//! collections, plain / single- / double-quoted scalars with line folding,
//! comments, `---` / `...` documents), typing plain scalars exactly as
//! NimYAML's `guessType` does. Anchors, aliases, tags, block scalars (`|`,
//! `>`), `?` keys and `%` directives are not read: a file using them counts
//! as unreadable (moved aside, as a file NimYAML rejects is). dingbat never
//! writes any of them.

use super::atomicfile::write_file_atomic;
use super::input::*;
use super::lcd_response::parse_enabled;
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

impl Input {
    /// The name a settings file uses for the input.
    pub fn name(self) -> &'static str {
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

impl DsInput {
    pub fn name(self) -> &'static str {
        match self {
            DsInput::X => "x",
            DsInput::Y => "y",
        }
    }
}

/// Nim's `nimIdentNormalize`, which `parseEnum` compares with: the first
/// character as is, the rest lowercased with `_` dropped.
pub fn nim_ident_normalize(s: &str) -> String {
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

/// A DS-only input name, style-insensitively as Nim's parseEnum reads it.
impl std::str::FromStr for DsInput {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match nim_ident_normalize(s).as_str() {
            "x" => Ok(DsInput::X),
            "y" => Ok(DsInput::Y),
            _ => Err(format!("Invalid enum value: {s}")),
        }
    }
}

// Controller button names by SDL_GameControllerButton ordinal, matching
// SDL_GameControllerGetStringForButton; a table so the wasm build links no SDL.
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
        format!("{}\\dingbat.yml", *CONFIG_DIR)
    }
    #[cfg(not(windows))]
    {
        format!("{}/dingbat.yml", *CONFIG_DIR)
    }
});

/// Nim's `expandTilde`: a leading `~` or `~/` becomes the home directory.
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

nim_enum! {
    /// GPU upscale filter (both front-ends). Stored by string value so new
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

/// A filter name, style-insensitively as Nim's parseEnum reads it.
impl std::str::FromStr for VideoFilter {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match nim_ident_normalize(s).as_str() {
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

/// Nim's `fileExists`: there is something at `path` and it is not a directory.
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

impl JsonNode {
    pub fn parse_config(&self) -> Config {
        let mut cfg = Config::with_defaults();
        let defaults_rev = if self.has_key("defaults_rev") && self.idx("defaults_rev").is_int() {
            self.idx("defaults_rev").get_int(1)
        } else {
            1
        };
        if self.has_key("explorer_dir") && self.idx("explorer_dir").is_string() {
            cfg.explorer_dir = self.idx("explorer_dir").get_str(&get_current_dir());
        }
        if self.has_key("recents") && self.idx("recents").is_array() {
            for r in self.idx("recents").elems() {
                if r.is_string() {
                    cfg.recents.push(r.get_str(""));
                }
            }
        }
        if self.has_key("run_bios") {
            cfg.run_bios = self.idx("run_bios").get_bool(false);
        }
        if self.has_key("volume") && self.idx("volume").is_int() {
            cfg.volume = self.idx("volume").get_int(100).clamp(0, 100);
        }
        if self.has_key("mute") {
            cfg.mute = self.idx("mute").get_bool(false);
        }
        if self.has_key("color_correction") {
            cfg.color_correction = self.idx("color_correction").get_bool(true);
        }
        if self.has_key("video_filter") && self.idx("video_filter").is_string() {
            match self.idx("video_filter").get_str("none").parse::<VideoFilter>() {
                Ok(v) => cfg.video_filter = v,
                Err(_) => cfg.video_filter = VideoFilter::None,
            }
        }
        if self.has_key("scanlines") {
            // Migration: the old scanlines toggle became the LCD grid look, unless a
            // smoothing filter was also named (the old UI let the filter win).
            if self.idx("scanlines").get_bool(false) && cfg.video_filter == VideoFilter::None {
                cfg.video_filter = VideoFilter::Grid;
            }
        }
        if self.has_key("lcd_response") {
            // Two generations of stored value: a panel name from the six-way picker
            // era, or a bool; parse_enabled maps the old names on.
            cfg.lcd_response = if self.idx("lcd_response").is_string() {
                parse_enabled(&self.idx("lcd_response").get_str("off"))
            } else {
                self.idx("lcd_response").get_bool(false)
            };
        } else if self.has_key("frame_blend") {
            // Migration: the old interframe blend became the LCD response model.
            cfg.lcd_response = self.idx("frame_blend").get_bool(false);
        }
        if self.has_key("preserve_aspect") {
            cfg.preserve_aspect = self.idx("preserve_aspect").get_bool(true);
        }
        if self.has_key("rewind") {
            cfg.rewind = self.idx("rewind").get_bool(true);
        }
        if self.has_key("pitch_correct_ff") && defaults_rev >= 2 {
            cfg.pitch_correct_ff = self.idx("pitch_correct_ff").get_bool(true);
        }
        if self.has_key("audio_lowpass") && defaults_rev >= 2 {
            cfg.audio_lowpass = self.idx("audio_lowpass").get_bool(true);
        }
        if self.has_key("fifo_interp") {
            cfg.fifo_interp = self.idx("fifo_interp").get_bool(true);
        }
        if self.has_key("mp2k_hle") {
            cfg.mp2k_hle = self.idx("mp2k_hle").get_bool(false);
        }
        if self.has_key("frame_size") && self.idx("frame_size").is_int() {
            cfg.frame_size = self.idx("frame_size").get_int(3).clamp(1, 8);
        }
        if self.has_key("fullscreen") {
            cfg.fullscreen = self.idx("fullscreen").get_bool(false);
        }
        // bios path is nested under "gba" key to match Crystal's config structure
        let mut hle_key_present = false;
        if self.has_key("gba") && self.idx("gba").is_object() {
            let gba = self.idx("gba");
            if gba.has_key("bios") && gba.idx("bios").is_string() {
                cfg.bios_path = gba.idx("bios").get_str("");
            }
            if gba.has_key("hle") {
                hle_key_present = true;
                cfg.use_hle = gba.idx("hle").get_bool(false);
            }
            if gba.has_key("hle_after_bios") {
                cfg.hle_after_bios = gba.idx("hle_after_bios").get_bool(false);
            }
        }
        if !hle_key_present {
            // Legacy configs predate the persisted SWI mode: HLE exactly when no BIOS
            // file is configured
            cfg.use_hle = cfg.bios_path.is_empty();
        }
        if self.has_key("gb") && self.idx("gb").is_object() {
            let gb = self.idx("gb");
            if gb.has_key("bootrom") && gb.idx("bootrom").is_string() {
                cfg.gb_bootrom_path = gb.idx("bootrom").get_str("");
            }
            if gb.has_key("rumble") && gb.idx("rumble").is_bool() {
                cfg.gb_rumble = gb.idx("rumble").get_bool(true);
            }
            // No key -> OFF: a config predating the feature does not silently gain it.
            if gb.has_key("sgb") && gb.idx("sgb").is_bool() {
                cfg.sgb_enable = gb.idx("sgb").get_bool(false);
            }
            if gb.has_key("sgb_border") && gb.idx("sgb_border").is_bool() {
                cfg.sgb_border = gb.idx("sgb_border").get_bool(true);
            }
        }
        if self.has_key("nds") && self.idx("nds").is_object() {
            let nds = self.idx("nds");
            if nds.has_key("beta") && nds.idx("beta").is_bool() {
                cfg.ds_beta = nds.idx("beta").get_bool(false);
            }
            for (key, field) in [
                ("bios9", &mut cfg.nds_bios9_path),
                ("bios7", &mut cfg.nds_bios7_path),
                ("firmware", &mut cfg.nds_firmware_path),
            ] {
                if nds.has_key(key) && nds.idx(key).is_string() {
                    *field = nds.idx(key).get_str("");
                }
            }
            if nds.has_key("hd") && nds.idx("hd").is_int() {
                cfg.nds_hd = nds.idx("hd").get_int(1).clamp(1, 4);
            }
            if nds.has_key("keybindings") && nds.idx("keybindings").is_object() {
                cfg.nds_keybindings = HashMap::new();
                for (k, v) in nds.idx("keybindings").pairs() {
                    let keycode = keycode_from_file_name(k);
                    if keycode >= 0
                        && let Ok(x) = v.get_str("").parse::<DsInput>()
                    {
                        cfg.nds_keybindings.insert(keycode, x);
                    }
                }
            }
            if nds.has_key("controller_bindings") && nds.idx("controller_bindings").is_object() {
                cfg.nds_controller_bindings = HashMap::new();
                for (k, v) in nds.idx("controller_bindings").pairs() {
                    let button = controller_button_from_name(k);
                    if button >= 0
                        && let Ok(x) = v.get_str("").parse::<DsInput>()
                    {
                        cfg.nds_controller_bindings.insert(button, x);
                    }
                }
            }
        }
        if self.has_key("keybindings") && self.idx("keybindings").is_object() {
            cfg.keybindings = HashMap::new();
            for (k, v) in self.idx("keybindings").pairs() {
                let keycode = keycode_from_file_name(k);
                let Ok(input_val) = input_from_name(&v.get_str("")) else { continue };
                if keycode >= 0 {
                    cfg.keybindings.insert(keycode, input_val);
                }
            }
        }
        if self.has_key("controller_bindings") && self.idx("controller_bindings").is_object() {
            cfg.controller_bindings = HashMap::new();
            for (k, v) in self.idx("controller_bindings").pairs() {
                let button = controller_button_from_name(k);
                let Ok(input_val) = input_from_name(&v.get_str("")) else { continue };
                if button >= 0 {
                    cfg.controller_bindings.insert(button, input_val);
                }
            }
        }
        cfg
    }
}

/// None when the text is not a config file (not YAML, or not a mapping).
pub fn parse_config_text(text: &str) -> Option<Config> {
    if let Ok(docs) = load_to_json(text)
        && !docs.is_empty()
        && docs[0].is_object()
    {
        return Some(docs[0].parse_config());
    }
    None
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

// Quote YAML values containing special chars (or empty) so they round-trip
// through Crystal's YAML parser.
pub fn yaml_str(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    // Characters that require quoting in YAML
    const SPECIAL: &[u8] = b"{}[],#&*?|-<>=!%@`'\":";
    let mut needs_quote = false;
    for c in s.bytes() {
        if SPECIAL.contains(&c) || c == b'\n' || c == b'\r' {
            needs_quote = true;
            break;
        }
    }
    if needs_quote { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) } else { s.to_string() }
}

pub type ConfigEntry = (String, String); // (key, text); "gba.hle" sits under "gba:"

fn nds_path(name: &str, path: &str) -> String {
    if !path.is_empty() { format!("  {name}: {}", yaml_str(path)) } else { String::new() }
}

fn nds_bindings(
    name: &str,
    t: &HashMap<i32, DsInput>,
    defaults: &HashMap<i32, DsInput>,
    key_name: fn(i32) -> String,
) -> String {
    if t == defaults {
        return String::new();
    }
    let mut lines: Vec<(isize, String)> = vec![];
    for (k, v) in t {
        let n = key_name(*k);
        if !n.is_empty() {
            lines.push((v.ord(), format!("    {n}: {}", v.name())));
        }
    }
    lines.sort();
    if lines.is_empty() {
        return format!("  {name}: {{}}");
    }
    let mut result = format!("  {name}:");
    for (_, line) in &lines {
        result += "\n";
        result += line;
    }
    result
}

impl Config {
    /// The file, one entry per key, each rendered as the lines it writes.
    /// Bindings are sorted so the same bindings always read the same.
    pub fn config_entries(&self) -> Vec<ConfigEntry> {
        let mut kb: Vec<(isize, String)> = vec![];
        for (k, v) in &self.keybindings {
            kb.push((v.ord(), format!("  {}: {}", keycode_file_name(*k), v.name().to_ascii_lowercase())));
        }
        kb.sort();
        let mut pad: Vec<(i32, String)> = vec![];
        for (k, v) in &self.controller_bindings {
            let name = controller_button_name(*k);
            if !name.is_empty() {
                pad.push((*k, format!("  {name}: {}", v.name().to_ascii_lowercase())));
            }
        }
        pad.sort();
        let mut kb_text = "keybindings:".to_string();
        for (_, line) in &kb {
            kb_text += "\n";
            kb_text += line;
        }
        let mut pad_text = "controller_bindings:".to_string();
        for (_, line) in &pad {
            pad_text += "\n";
            pad_text += line;
        }
        let mut recents_text = "recents:".to_string();
        for r in &self.recents {
            recents_text += "\n- ";
            recents_text += &yaml_str(r);
        }
        let bios = if !self.bios_path.is_empty() { format!(" {}", yaml_str(&self.bios_path)) } else { String::new() };
        let bootrom = if !self.gb_bootrom_path.is_empty() {
            format!(" {}", yaml_str(&self.gb_bootrom_path))
        } else {
            String::new()
        };
        // The DS keys: "" (not written) at their defaults, so a file written with
        // DS beta never touched is the file a build without it writes.
        let e = |k: &str, t: String| (k.to_string(), t);
        vec![
            e("defaults_rev", format!("defaults_rev: {CONFIG_DEFAULTS_REV}")),
            e("explorer_dir", format!("explorer_dir: {}", yaml_str(&self.explorer_dir))),
            e("keybindings", kb_text),
            e("controller_bindings", pad_text),
            e("recents", recents_text),
            e("run_bios", format!("run_bios: {}", self.run_bios)),
            e("volume", format!("volume: {}", self.volume)),
            e("mute", format!("mute: {}", self.mute)),
            e("color_correction", format!("color_correction: {}", self.color_correction)),
            e("video_filter", format!("video_filter: {}", self.video_filter.name())),
            e("lcd_response", format!("lcd_response: {}", self.lcd_response)),
            e("preserve_aspect", format!("preserve_aspect: {}", self.preserve_aspect)),
            e("rewind", format!("rewind: {}", self.rewind)),
            e("pitch_correct_ff", format!("pitch_correct_ff: {}", self.pitch_correct_ff)),
            e("audio_lowpass", format!("audio_lowpass: {}", self.audio_lowpass)),
            e("fifo_interp", format!("fifo_interp: {}", self.fifo_interp)),
            e("mp2k_hle", format!("mp2k_hle: {}", self.mp2k_hle)),
            e("frame_size", format!("frame_size: {}", self.frame_size)),
            e("fullscreen", format!("fullscreen: {}", self.fullscreen)),
            e("gba.bios", format!("  bios:{bios}")),
            e("gba.hle", format!("  hle: {}", self.use_hle)),
            e("gba.hle_after_bios", format!("  hle_after_bios: {}", self.hle_after_bios)),
            e("gb.bootrom", format!("  bootrom:{bootrom}")),
            e("gb.rumble", format!("  rumble: {}", self.gb_rumble)),
            e("gb.sgb", format!("  sgb: {}", self.sgb_enable)),
            e("gb.sgb_border", format!("  sgb_border: {}", self.sgb_border)),
            e("nds.beta", if self.ds_beta { "  beta: true".to_string() } else { String::new() }),
            e("nds.bios9", nds_path("bios9", &self.nds_bios9_path)),
            e("nds.bios7", nds_path("bios7", &self.nds_bios7_path)),
            e("nds.firmware", nds_path("firmware", &self.nds_firmware_path)),
            e("nds.hd", if self.nds_hd != 1 { format!("  hd: {}", self.nds_hd) } else { String::new() }),
            e(
                "nds.keybindings",
                nds_bindings("keybindings", &self.nds_keybindings, &default_ds_keybindings(), keycode_file_name),
            ),
            e(
                "nds.controller_bindings",
                nds_bindings(
                    "controller_bindings",
                    &self.nds_controller_bindings,
                    &default_ds_controller_bindings(),
                    controller_button_name,
                ),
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

pub fn render_entries(entries: &[ConfigEntry]) -> String {
    let mut lines: Vec<String> = vec!["---".to_string()];
    let mut section = "";
    for (key, text) in entries {
        if text.is_empty() {
            continue; // a key written only when set (the DS's)
        }
        let dot = key.find('.').map(|d| d as isize).unwrap_or(-1);
        let sec = if dot > 0 { &key[..dot as usize] } else { "" };
        if sec != section && !sec.is_empty() {
            lines.push(format!("{sec}:"));
        }
        section = sec;
        lines.push(text.clone());
    }
    lines.join("\n") + "\n"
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

// ---------------------------------------------------------------------------
// ---- YAML: NimYAML's `loadToJson` (yaml/tojson.nim), for the subset above ----

/// std/json's JsonNode, as yaml/tojson builds it. JObject keeps insertion
/// order and a repeated key replaces the value in place (an OrderedTable).
#[derive(Clone, Debug, PartialEq)]
pub enum JsonNode {
    JNull,
    JBool(bool),
    JInt(i64),
    JFloat(f64),
    JString(String),
    JArray(Vec<JsonNode>),
    JObject(Vec<(String, JsonNode)>),
}
pub use JsonNode::*;

impl JsonNode {
    pub fn has_key(&self, key: &str) -> bool {
        match self {
            JObject(f) => f.iter().any(|(k, _)| k == key),
            _ => false,
        }
    }
    /// `j[key]`; callers check `has_key` first, as the Nim does.
    pub fn idx(&self, key: &str) -> &JsonNode {
        match self {
            JObject(f) => &f.iter().find(|(k, _)| k == key).expect("key not in JObject").1,
            _ => panic!("not a JObject"),
        }
    }
    pub fn is_bool(&self) -> bool {
        matches!(self, JBool(_))
    }
    pub fn is_int(&self) -> bool {
        matches!(self, JInt(_))
    }
    pub fn is_string(&self) -> bool {
        matches!(self, JString(_))
    }
    pub fn is_array(&self) -> bool {
        matches!(self, JArray(_))
    }
    pub fn is_object(&self) -> bool {
        matches!(self, JObject(_))
    }
    pub fn get_bool(&self, default: bool) -> bool {
        match self {
            JBool(b) => *b,
            _ => default,
        }
    }
    pub fn get_int(&self, default: isize) -> isize {
        match self {
            JInt(n) => *n as isize,
            _ => default,
        }
    }
    pub fn get_str(&self, default: &str) -> String {
        match self {
            JString(s) => s.clone(),
            _ => default.to_string(),
        }
    }
    pub fn elems(&self) -> &[JsonNode] {
        match self {
            JArray(e) => e,
            _ => panic!("not a JArray"),
        }
    }
    pub fn pairs(&self) -> impl Iterator<Item = (&str, &JsonNode)> {
        let f: &[(String, JsonNode)] = match self {
            JObject(f) => f,
            _ => panic!("not a JObject"),
        };
        f.iter().map(|(k, v)| (k.as_str(), v))
    }
}

fn obj_set(fields: &mut Vec<(String, JsonNode)>, key: String, value: JsonNode) {
    if let Some(f) = fields.iter_mut().find(|(k, _)| *k == key) {
        f.1 = value;
    } else {
        fields.push((key, value));
    }
}

nim_enum! {
    pub enum TypeHint {
        Integer, Float, FloatInf, FloatNaN, BoolTrue,
        BoolFalse, Null, Unknown, Timestamp,
    }
}
nim_enum! {
    pub enum YamlTypeHintState {
        Initial,
        F, FA, FAL, FALS, FALSE,
        N, NU, NUL, NULL,
        T, TR, TRU, TRUE,
        Point, PointI, PointIN, PointINF,
        PointN, PointNA, PointNAN,
        LowerF, LowerFA, LowerFAL, LowerFALS,
        LowerN, LowerNU, LowerNUL,
        LowerT, LowerTR, LowerTRU,
        PointLowerI, PointLowerIN,
        PointLowerN, PointLowerNA,
        Minus, Plus, Int1, Int2, Int3, Int4, Int,
        Decimal, NumE, NumEPlusMinus, Exponent,
        YearMinus, Month1, Month2, MonthMinus, MonthMinusNoYmd,
        Day1, Day1NoYmd, Day2, Day2NoYmd,
        AfterDayT, AfterDaySpace, Hour1, Hour2, HourColon,
        Minute1, Minute2, MinuteColon, Second1, Second2, Fraction,
        AfterTimeSpace, AfterTimeZ, AfterTimePlusMinus, TzHour1,
        TzHour2, TzHourColon, TzMinute1, TzMinute2,
    }
}

/// One step of NimYAML's `advanceTypeHint`: Some(next state), or None for
/// "return TypeHint::Unknown".
fn advance_type_hint(ch: u8, s: YamlTypeHintState) -> Option<YamlTypeHintState> {
    use YamlTypeHintState as Y;
    let next = match ch {
        b'~' => match s {
            Y::Initial => Y::NULL,
            _ => return None,
        },
        b'.' => match s {
            Y::Int1 | Y::Int2 | Y::Int3 | Y::Int4 | Y::Int => Y::Decimal,
            Y::Initial | Y::Minus | Y::Plus => Y::Point,
            Y::Second2 => Y::Fraction,
            _ => return None,
        },
        b'+' => match s {
            Y::Initial => Y::Plus,
            Y::NumE => Y::NumEPlusMinus,
            Y::Fraction | Y::Second2 => Y::AfterTimePlusMinus,
            _ => return None,
        },
        b'-' => match s {
            Y::Initial => Y::Minus,
            Y::NumE => Y::NumEPlusMinus,
            Y::Int4 => Y::YearMinus,
            Y::Month1 => Y::MonthMinusNoYmd,
            Y::Month2 => Y::MonthMinus,
            Y::Fraction | Y::Second2 => Y::AfterTimePlusMinus,
            _ => return None,
        },
        b'_' => match s {
            Y::Int1 | Y::Int2 | Y::Int3 | Y::Int4 => Y::Int,
            Y::Int | Y::Decimal => s,
            _ => return None,
        },
        b':' => match s {
            Y::Hour1 | Y::Hour2 => Y::HourColon,
            Y::Minute2 => Y::MinuteColon,
            Y::TzHour1 | Y::TzHour2 => Y::TzHourColon,
            _ => return None,
        },
        b'0'..=b'9' => match s {
            Y::Initial => Y::Int1,
            Y::Int1 => Y::Int2,
            Y::Int2 => Y::Int3,
            Y::Int3 => Y::Int4,
            Y::Int4 | Y::Minus | Y::Plus => Y::Int,
            Y::NumE | Y::NumEPlusMinus => Y::Exponent,
            Y::YearMinus => Y::Month1,
            Y::Month1 => Y::Month2,
            Y::MonthMinus => Y::Day1,
            Y::MonthMinusNoYmd => Y::Day1NoYmd,
            Y::Day1 => Y::Day2,
            Y::Day1NoYmd => Y::Day2NoYmd,
            Y::AfterDaySpace | Y::AfterDayT => Y::Hour1,
            Y::Hour1 => Y::Hour2,
            Y::HourColon => Y::Minute1,
            Y::Minute1 => Y::Minute2,
            Y::MinuteColon => Y::Second1,
            Y::Second1 => Y::Second2,
            Y::AfterTimePlusMinus => Y::TzHour1,
            Y::TzHour1 => Y::TzHour2,
            Y::TzHourColon => Y::TzMinute1,
            Y::TzMinute1 => Y::TzMinute2,
            Y::Point => Y::Decimal,
            Y::Int | Y::Decimal | Y::Exponent | Y::Fraction => s,
            _ => return None,
        },
        b'a' => match s {
            Y::F | Y::LowerF => Y::LowerFA,
            Y::PointN => Y::PointNA,
            Y::PointLowerN => Y::PointLowerNA,
            _ => return None,
        },
        b'A' => match s {
            Y::F => Y::FA,
            Y::PointN => Y::PointNA,
            _ => return None,
        },
        b'e' => match s {
            Y::Int | Y::Decimal | Y::Int1 | Y::Int2 | Y::Int3 | Y::Int4 => Y::NumE,
            Y::LowerFALS => Y::FALSE,
            Y::LowerTRU => Y::TRUE,
            _ => return None,
        },
        b'E' => match s {
            Y::Int | Y::Decimal | Y::Int1 | Y::Int2 | Y::Int3 | Y::Int4 => Y::NumE,
            Y::FALS => Y::FALSE,
            Y::TRU => Y::TRUE,
            _ => return None,
        },
        b'f' => match s {
            Y::Initial => Y::LowerF,
            Y::PointLowerIN => Y::PointINF,
            _ => return None,
        },
        b'F' => match s {
            Y::Initial => Y::F,
            Y::PointIN => Y::PointINF,
            _ => return None,
        },
        b'i' => match s {
            Y::Point => Y::PointLowerI,
            _ => return None,
        },
        b'I' => match s {
            Y::Point => Y::PointI,
            _ => return None,
        },
        b'l' => match s {
            Y::LowerNU => Y::LowerNUL,
            Y::LowerNUL => Y::NULL,
            Y::LowerFA => Y::LowerFAL,
            _ => return None,
        },
        b'L' => match s {
            Y::NU => Y::NUL,
            Y::NUL => Y::NULL,
            Y::FA => Y::FAL,
            _ => return None,
        },
        b'n' => match s {
            Y::Initial => Y::LowerN,
            Y::Point => Y::PointLowerN,
            Y::PointI | Y::PointLowerI => Y::PointLowerIN,
            Y::PointLowerNA => Y::PointNAN,
            _ => return None,
        },
        b'N' => match s {
            Y::Initial => Y::N,
            Y::Point => Y::PointN,
            Y::PointI => Y::PointIN,
            Y::PointNA => Y::PointNAN,
            _ => return None,
        },
        b'r' => match s {
            Y::T | Y::LowerT => Y::LowerTR,
            _ => return None,
        },
        b'R' => match s {
            Y::T => Y::TR,
            _ => return None,
        },
        b's' => match s {
            Y::LowerFAL => Y::LowerFALS,
            _ => return None,
        },
        b'S' => match s {
            Y::FAL => Y::FALS,
            _ => return None,
        },
        b't' => match s {
            Y::Initial => Y::LowerT,
            Y::Day1 | Y::Day2 | Y::Day1NoYmd | Y::Day2NoYmd => Y::AfterDayT,
            _ => return None,
        },
        b'T' => match s {
            Y::Initial => Y::T,
            Y::Day1 | Y::Day2 | Y::Day1NoYmd | Y::Day2NoYmd => Y::AfterDayT,
            _ => return None,
        },
        b'u' => match s {
            Y::N | Y::LowerN => Y::LowerNU,
            Y::LowerTR => Y::LowerTRU,
            _ => return None,
        },
        b'U' => match s {
            Y::N => Y::NU,
            Y::TR => Y::TRU,
            _ => return None,
        },
        b'Z' => match s {
            Y::Second2 | Y::Fraction | Y::AfterTimeSpace => Y::AfterTimeZ,
            _ => return None,
        },
        b' ' | b'\t' => match s {
            Y::Second2 | Y::Fraction => Y::AfterTimeSpace,
            Y::Day1 | Y::Day2 | Y::Day1NoYmd | Y::Day2NoYmd => Y::AfterDaySpace,
            Y::AfterTimeSpace | Y::AfterDaySpace => s,
            _ => return None,
        },
        _ => return None,
    };
    Some(next)
}

/// NimYAML's `guessType`.
pub fn guess_type(scalar: &[u8]) -> TypeHint {
    use YamlTypeHintState as Y;
    let mut type_hint_state = Y::Initial;
    for &c in scalar {
        match advance_type_hint(c, type_hint_state) {
            Some(s) => type_hint_state = s,
            None => return TypeHint::Unknown,
        }
    }
    match type_hint_state {
        Y::NULL | Y::Initial => TypeHint::Null,
        Y::TRUE => TypeHint::BoolTrue,
        Y::FALSE => TypeHint::BoolFalse,
        Y::Int1 | Y::Int2 | Y::Int3 | Y::Int4 | Y::Int => TypeHint::Integer,
        Y::Decimal | Y::Exponent => TypeHint::Float,
        Y::PointINF => TypeHint::FloatInf,
        Y::PointNAN => TypeHint::FloatNaN,
        Y::Day2 | Y::Second2 | Y::Fraction | Y::AfterTimeZ | Y::TzHour1 | Y::TzHour2 | Y::TzMinute1 | Y::TzMinute2 => {
            TypeHint::Timestamp
        }
        _ => TypeHint::Unknown,
    }
}

/// Nim's `parseFloat` on what `guessType` calls a float: the scan of
/// `nimParseBiggestFloat` decides whether the whole text is taken (else
/// ValueError); the value is Rust's parse of the digits.
fn nim_parse_float(s: &[u8]) -> Result<f64, String> {
    let mut i = 0;
    let mut kdigits = 0;
    let mut fdigits = 0;
    let mut has_sign = false;
    let dig = |i: usize| i < s.len() && s[i].is_ascii_digit();
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        has_sign = true;
        i += 1;
    }
    while dig(i) {
        kdigits += 1;
        i += 1;
        while i < s.len() && s[i] == b'_' {
            i += 1;
        }
    }
    if i < s.len() && s[i] == b'.' {
        i += 1;
        if kdigits <= 0 {
            while i < s.len() && s[i] == b'0' {
                i += 1;
                while i < s.len() && s[i] == b'_' {
                    i += 1;
                }
            }
        }
        while dig(i) {
            fdigits += 1;
            i += 1;
            while i < s.len() && s[i] == b'_' {
                i += 1;
            }
        }
    }
    let mut ok = !(kdigits + fdigits <= 0 && (i == 0 || (i == 1 && has_sign)));
    if ok && i + 1 < s.len() && (s[i] == b'e' || s[i] == b'E') {
        i += 1;
        if s[i] == b'+' || s[i] == b'-' {
            i += 1;
        }
        if !dig(i) {
            ok = false;
        }
        while dig(i) {
            i += 1;
            while i < s.len() && s[i] == b'_' {
                i += 1;
            }
        }
    }
    if !ok || i != s.len() {
        return Err("Cannot parse numeric value".to_string());
    }
    let clean: String = s.iter().filter(|&&c| c != b'_').map(|&c| c as char).collect();
    Ok(clean.parse::<f64>().unwrap_or(0.0))
}

/// yaml/tojson's `jsonFromScalar` for the two tags the subset has: `?`
/// (plain) and `!` (quoted, always a string).
fn json_from_scalar(content: Vec<u8>, plain: bool) -> Result<JsonNode, String> {
    let mapped_type = if plain { guess_type(&content) } else { TypeHint::Unknown };
    let text = |c: Vec<u8>| String::from_utf8(c).map_err(|_| "invalid UTF-8".to_string());
    Ok(match mapped_type {
        TypeHint::Integer => {
            let clean: String = content.iter().filter(|&&c| c != b'_').map(|&c| c as char).collect();
            JInt(clean.parse::<i64>().map_err(|_| "Cannot parse numeric value".to_string())?)
        }
        TypeHint::Float => JFloat(nim_parse_float(&content)?),
        TypeHint::FloatInf => JFloat(if content[0] == b'-' { f64::NEG_INFINITY } else { f64::INFINITY }),
        TypeHint::FloatNaN => JFloat(f64::NAN),
        TypeHint::BoolTrue => JBool(true),
        TypeHint::BoolFalse => JBool(false),
        TypeHint::Null => JNull,
        TypeHint::Unknown | TypeHint::Timestamp => JString(text(content)?),
    })
}

struct YamlReader<'a> {
    s: &'a [u8],
    i: usize,
    flow_min: isize, // the least column a flow collection's lines may start at
    depth: usize,    // collections open around the one being read
}

/// Nesting deeper than any config: the reader and the tree it builds recurse.
const YAML_MAX_DEPTH: usize = 64;

type YResult<T> = Result<T, String>;

fn is_ws(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

impl<'a> YamlReader<'a> {
    /// The byte at `i + k`, 0 past the end (the text holds no NUL).
    fn at(&self, k: usize) -> u8 {
        if self.i + k < self.s.len() { self.s[self.i + k] } else { 0 }
    }
    fn eof(&self) -> bool {
        self.i >= self.s.len()
    }
    /// `c` then a separator: a space, a tab, a line break or the end.
    fn ends_token(&self, k: usize) -> bool {
        let c = self.at(k);
        c == 0 || c == b'\n' || is_ws(c)
    }
    fn col(&self) -> isize {
        let mut j = self.i;
        while j > 0 && self.s[j - 1] != b'\n' {
            j -= 1;
        }
        (self.i - j) as isize
    }
    fn skip_ws(&mut self) -> bool {
        let start = self.i;
        while is_ws(self.at(0)) {
            self.i += 1;
        }
        self.i > start
    }
    fn skip_to_eol(&mut self) {
        while !self.eof() && self.at(0) != b'\n' {
            self.i += 1;
        }
    }
    /// The rest of the line is blank or a comment: consume it and its break.
    fn end_line(&mut self) -> YResult<()> {
        let had_ws = self.skip_ws();
        if self.at(0) == b'#' && had_ws {
            self.skip_to_eol();
        }
        if self.eof() {
            return Ok(());
        }
        if self.at(0) == b'\n' {
            self.i += 1;
            return Ok(());
        }
        Err("unexpected content at the end of a line".to_string())
    }
    fn rest_blank(&self, had_ws: bool) -> bool {
        let c = self.at(0);
        c == 0 || c == b'\n' || (c == b'#' && had_ws)
    }
    /// From a line start: past blank and comment lines to the next line with
    /// content; i stays at that line's start. Its indent is the leading
    /// spaces (tabs after them separate, as NimYAML reads them).
    fn next_content_line(&mut self) -> Option<isize> {
        loop {
            if self.eof() {
                return None;
            }
            let ls = self.i;
            let mut k = ls;
            while k < self.s.len() && self.s[k] == b' ' {
                k += 1;
            }
            let n = (k - ls) as isize;
            while k < self.s.len() && is_ws(self.s[k]) {
                k += 1;
            }
            if k >= self.s.len() {
                self.i = k;
                return None;
            }
            if self.s[k] == b'\n' {
                self.i = k + 1;
                continue;
            }
            if self.s[k] == b'#' {
                self.i = k;
                self.skip_to_eol();
                continue;
            }
            self.i = ls;
            return Some(n);
        }
    }
    fn enter_line(&mut self, n: isize) {
        self.i += n as usize;
        self.skip_ws();
    }
    fn at_marker(&self, n: isize, m: &[u8]) -> bool {
        n == 0 && self.s[self.i..].starts_with(m) && {
            let c = self.at(3);
            c == 0 || c == b'\n' || is_ws(c)
        }
    }
    fn at_any_marker(&self, n: isize) -> bool {
        self.at_marker(n, b"---") || self.at_marker(n, b"...")
    }

    /// The node starting at i. `indent` is its column, `parent` the indent of
    /// the block holding it; `inline_value`: it follows `key:` on its line,
    /// where no block collection may start. Returns with i at a line start.
    fn nest(&mut self) -> YResult<()> {
        self.depth += 1;
        if self.depth > YAML_MAX_DEPTH {
            return Err("collections nested too deeply".to_string());
        }
        Ok(())
    }

    fn parse_node_here(&mut self, indent: isize, parent: isize, inline_value: bool) -> YResult<JsonNode> {
        let c = self.at(0);
        match c {
            b'-' | b'?' | b':' if self.ends_token(1) => {
                if c == b'-' && !inline_value {
                    return self.parse_block_seq(indent);
                }
                Err("unexpected indicator".to_string())
            }
            b'[' | b'{' => {
                self.flow_min = parent + 1;
                let node = self.parse_flow()?;
                let had_ws = self.skip_ws();
                if self.at(0) == b':' {
                    return Err("a collection as a key".to_string());
                }
                self.end_line_after(had_ws)?;
                Ok(node)
            }
            b'"' | b'\'' => {
                let s = self.parse_quoted()?;
                let had_ws = self.skip_ws();
                if self.at(0) == b':' && self.ends_token(1) {
                    if inline_value {
                        return Err("mapping values are not allowed here".to_string());
                    }
                    self.i += 1;
                    return self.parse_block_map(indent, s);
                }
                self.end_line_after(had_ws)?;
                Ok(JString(s))
            }
            b'|' | b'>' | b'&' | b'*' | b'!' => {
                Err("unsupported YAML (block scalar, anchor, alias or tag)".to_string())
            }
            b'@' | b'`' | b',' | b']' | b'}' | b'#' => Err("a plain scalar cannot start here".to_string()),
            _ => {
                let (text, key) = self.plain_line(false)?;
                if key {
                    if inline_value {
                        return Err("mapping values are not allowed here".to_string());
                    }
                    let k = String::from_utf8(text).map_err(|_| "invalid UTF-8".to_string())?;
                    return self.parse_block_map(indent, k);
                }
                let text = self.continue_plain(text, parent)?;
                json_from_scalar(text, true)
            }
        }
    }

    fn end_line_after(&mut self, had_ws: bool) -> YResult<()> {
        if self.at(0) == b'#' && had_ws {
            self.skip_to_eol();
        }
        if self.eof() {
            return Ok(());
        }
        if self.at(0) == b'\n' {
            self.i += 1;
            return Ok(());
        }
        Err("unexpected content at the end of a line".to_string())
    }

    /// One line of a block plain scalar from i: (text, ended by `: `). Stops
    /// at the line break, at `: ` (consumed) or at a ` #` comment (i on `#`).
    fn plain_line(&mut self, continuation: bool) -> YResult<(Vec<u8>, bool)> {
        let start = self.i;
        let mut end = self.i;
        let mut key = false;
        loop {
            let c = self.at(0);
            if self.eof() || c == b'\n' {
                break;
            }
            if c == b':' && self.ends_token(1) {
                if continuation {
                    return Err("mapping values are not allowed here".to_string());
                }
                self.i += 1;
                key = true;
                break;
            }
            if c == b'#' && self.i > start && is_ws(self.s[self.i - 1]) {
                break;
            }
            self.i += 1;
            if !is_ws(c) {
                end = self.i;
            }
        }
        Ok((self.s[start..end].to_vec(), key))
    }

    /// The continuation lines of a block plain scalar (deeper than `parent`),
    /// folded; consumes through the scalar's last line break.
    fn continue_plain(&mut self, mut text: Vec<u8>, parent: isize) -> YResult<Vec<u8>> {
        loop {
            if self.at(0) == b'#' {
                self.skip_to_eol();
                break; // a comment ends the scalar
            }
            if self.eof() {
                break;
            }
            let save = self.i;
            self.i += 1;
            let mut blank = 0;
            let n;
            loop {
                let ls = self.i;
                let mut k = ls;
                while k < self.s.len() && self.s[k] == b' ' {
                    k += 1;
                }
                let spaces = (k - ls) as isize;
                while k < self.s.len() && is_ws(self.s[k]) {
                    k += 1;
                }
                if k < self.s.len() && self.s[k] == b'\n' {
                    blank += 1;
                    self.i = k + 1;
                    continue;
                }
                self.i = ls;
                n = if k >= self.s.len() { None } else { Some((spaces, k)) };
                break;
            }
            let Some((spaces, k)) = n else {
                self.i = save;
                break;
            };
            if spaces <= parent || self.at_any_marker(spaces) || self.s[k] == b'#' {
                self.i = save;
                break;
            }
            self.i = k;
            if blank == 0 {
                text.push(b' ');
            } else {
                text.extend(std::iter::repeat_n(b'\n', blank));
            }
            let (more, _) = self.plain_line(true)?;
            text.extend_from_slice(&more);
        }
        self.end_line()?;
        Ok(text)
    }

    /// A key on a line of a block mapping, through its `:`.
    fn parse_key(&mut self) -> YResult<String> {
        let c = self.at(0);
        match c {
            b'"' | b'\'' => {
                let s = self.parse_quoted()?;
                self.skip_ws();
                if self.at(0) == b':' && self.ends_token(1) {
                    self.i += 1;
                    return Ok(s);
                }
                Err("a mapping key was expected".to_string())
            }
            b'-' | b'?' | b':' if self.ends_token(1) => Err("a mapping key was expected".to_string()),
            b'[' | b'{' | b'|' | b'>' | b'&' | b'*' | b'!' | b'@' | b'`' | b',' | b']' | b'}' => {
                Err("unsupported or invalid mapping key".to_string())
            }
            _ => {
                let (text, key) = self.plain_line(false)?;
                if !key {
                    return Err("a mapping key was expected".to_string());
                }
                String::from_utf8(text).map_err(|_| "invalid UTF-8".to_string())
            }
        }
    }

    /// A block mapping at `indent`; i is just past its first key's `:`.
    fn parse_block_map(&mut self, indent: isize, first_key: String) -> YResult<JsonNode> {
        self.nest()?;
        let mut fields: Vec<(String, JsonNode)> = vec![];
        let mut key = first_key;
        loop {
            let value = self.parse_value_after_colon(indent)?;
            obj_set(&mut fields, key, value);
            match self.next_content_line() {
                None => break,
                Some(n) => {
                    if self.at_any_marker(n) || n < indent {
                        break;
                    }
                    if n > indent {
                        return Err("bad indentation of a mapping entry".to_string());
                    }
                    self.enter_line(n);
                    key = self.parse_key()?;
                }
            }
        }
        self.depth -= 1;
        Ok(JObject(fields))
    }

    fn parse_value_after_colon(&mut self, indent: isize) -> YResult<JsonNode> {
        let had_ws = self.skip_ws();
        if self.rest_blank(had_ws) {
            self.end_line_after(had_ws)?;
            return match self.next_content_line() {
                None => Ok(JNull),
                Some(n) => {
                    if self.at_any_marker(n) {
                        Ok(JNull)
                    } else if n > indent {
                        self.enter_line(n);
                        self.parse_node_here(n, indent, false)
                    } else if n == indent && self.at(n as usize) == b'-' && {
                        let c = self.at(n as usize + 1);
                        c == 0 || c == b'\n' || is_ws(c)
                    } {
                        self.enter_line(n);
                        self.parse_block_seq(n)
                    } else {
                        Ok(JNull)
                    }
                }
            };
        }
        if !had_ws {
            return Err("a value must follow `: `".to_string());
        }
        let col = self.col();
        self.parse_node_here(col, indent, true)
    }

    /// A block sequence at `indent`; i is on its first `-`.
    fn parse_block_seq(&mut self, indent: isize) -> YResult<JsonNode> {
        self.nest()?;
        let mut elems: Vec<JsonNode> = vec![];
        loop {
            self.i += 1; // the '-'
            let had_ws = self.skip_ws();
            if self.rest_blank(had_ws) {
                self.end_line_after(had_ws)?;
                match self.next_content_line() {
                    None => elems.push(JNull),
                    Some(n) => {
                        if !self.at_any_marker(n) && n > indent {
                            self.enter_line(n);
                            elems.push(self.parse_node_here(n, indent, false)?);
                        } else {
                            elems.push(JNull);
                        }
                    }
                }
            } else {
                let col = self.col();
                elems.push(self.parse_node_here(col, indent, false)?);
            }
            match self.next_content_line() {
                None => break,
                Some(n) => {
                    if self.at_any_marker(n) || n < indent {
                        break;
                    }
                    if n > indent {
                        return Err("bad indentation of a sequence entry".to_string());
                    }
                    let c = self.at(n as usize + 1);
                    if self.at(n as usize) == b'-' && (c == 0 || c == b'\n' || is_ws(c)) {
                        self.i += n as usize;
                        continue;
                    }
                    break; // an indentless sequence ends at its mapping's next key
                }
            }
        }
        self.depth -= 1;
        Ok(JArray(elems))
    }

    /// A single- or double-quoted scalar from its opening quote, folded.
    fn parse_quoted(&mut self) -> YResult<String> {
        let q = self.at(0);
        self.i += 1;
        let mut out: Vec<u8> = vec![];
        let mut pending: Vec<u8> = vec![];
        loop {
            if self.eof() {
                return Err("unterminated quoted scalar".to_string());
            }
            let c = self.at(0);
            if q == b'\'' && c == b'\'' {
                if self.at(1) == b'\'' {
                    out.append(&mut pending);
                    out.push(b'\'');
                    self.i += 2;
                    continue;
                }
                self.i += 1;
                break;
            }
            if q == b'"' && c == b'"' {
                self.i += 1;
                break;
            }
            if is_ws(c) {
                pending.push(c);
                self.i += 1;
                continue;
            }
            if c == b'\n' {
                pending.clear();
                self.i += 1;
                let blank = self.skip_blank_lines();
                if blank == 0 {
                    out.push(b' ');
                } else {
                    out.extend(std::iter::repeat_n(b'\n', blank));
                }
                continue;
            }
            if q == b'"' && c == b'\\' {
                out.append(&mut pending);
                self.i += 1;
                let e = self.at(0);
                if self.eof() {
                    return Err("unterminated quoted scalar".to_string());
                }
                self.i += 1;
                let simple: Option<u32> = match e {
                    b'0' => Some(0),
                    b'a' => Some(7),
                    b'b' => Some(8),
                    b't' | b'\t' => Some(9),
                    b'n' => Some(10),
                    b'v' => Some(11),
                    b'f' => Some(12),
                    b'r' => Some(13),
                    b'e' => Some(27),
                    b' ' => Some(32),
                    b'"' => Some(34),
                    b'/' => Some(47),
                    b'\\' => Some(92),
                    b'N' => Some(0x85),
                    b'_' => Some(0xA0),
                    b'L' => Some(0x2028),
                    b'P' => Some(0x2029),
                    _ => None,
                };
                let cp = if let Some(v) = simple {
                    v
                } else if e == b'x' || e == b'u' || e == b'U' {
                    let len = match e {
                        b'x' => 2,
                        b'u' => 4,
                        _ => 8,
                    };
                    let mut v: u32 = 0;
                    for _ in 0..len {
                        let h = self.at(0);
                        let d = (h as char).to_digit(16).ok_or_else(|| "invalid escape".to_string())?;
                        v = v * 16 + d;
                        self.i += 1;
                    }
                    v
                } else if e == b'\n' {
                    // An escaped line break: no fold space.
                    let blank = self.skip_blank_lines();
                    out.extend(std::iter::repeat_n(b'\n', blank));
                    continue;
                } else {
                    return Err("invalid escape".to_string());
                };
                let ch = char::from_u32(cp).ok_or_else(|| "invalid escape".to_string())?;
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                continue;
            }
            out.append(&mut pending);
            out.push(c);
            self.i += 1;
        }
        String::from_utf8(out).map_err(|_| "invalid UTF-8".to_string())
    }

    /// Past the leading whitespace of the line i starts, and of any blank
    /// lines first; the number of blank lines.
    fn skip_blank_lines(&mut self) -> usize {
        let mut blank = 0;
        loop {
            self.skip_ws();
            if self.at(0) == b'\n' {
                blank += 1;
                self.i += 1;
                continue;
            }
            return blank;
        }
    }

    /// Whitespace, line breaks and comments inside a flow collection.
    fn skip_flow_ws(&mut self) -> YResult<()> {
        let mut prev_ws = true;
        let mut new_line = false;
        loop {
            if self.eof() {
                return Err("unterminated flow collection".to_string());
            }
            let c = self.at(0);
            if is_ws(c) || c == b'\n' {
                prev_ws = true;
                new_line |= c == b'\n';
                self.i += 1;
            } else if c == b'#' && prev_ws {
                self.skip_to_eol();
            } else {
                if new_line && self.col() < self.flow_min {
                    return Err("a flow collection's line is not indented enough".to_string());
                }
                return Ok(());
            }
        }
    }

    /// A `[...]` or `{...}` collection from its opening bracket.
    fn parse_flow(&mut self) -> YResult<JsonNode> {
        self.nest()?;
        let open = self.at(0);
        self.i += 1;
        let node = if open == b'[' {
            let mut elems: Vec<JsonNode> = vec![];
            loop {
                self.skip_flow_ws()?;
                if self.at(0) == b']' {
                    self.i += 1;
                    break;
                }
                let (mut item, raw) = self.parse_flow_node()?;
                self.skip_flow_ws()?;
                if self.at(0) == b':' {
                    // `[a: 1]`: a single-pair mapping
                    let Some(key) = raw else { return Err("a collection as a key".to_string()) };
                    self.i += 1;
                    self.skip_flow_ws()?;
                    let value =
                        if self.at(0) == b',' || self.at(0) == b']' { JNull } else { self.parse_flow_node()?.0 };
                    item = JObject(vec![(key, value)]);
                    self.skip_flow_ws()?;
                }
                elems.push(item);
                match self.at(0) {
                    b',' => self.i += 1,
                    b']' => {
                        self.i += 1;
                        break;
                    }
                    _ => return Err("`,` or `]` expected".to_string()),
                }
            }
            JArray(elems)
        } else {
            let mut fields: Vec<(String, JsonNode)> = vec![];
            loop {
                self.skip_flow_ws()?;
                if self.at(0) == b'}' {
                    self.i += 1;
                    break;
                }
                let (_, raw) = self.parse_flow_node()?;
                let Some(key) = raw else { return Err("a collection as a key".to_string()) };
                self.skip_flow_ws()?;
                let mut value = JNull;
                if self.at(0) == b':' {
                    self.i += 1;
                    self.skip_flow_ws()?;
                    if self.at(0) != b',' && self.at(0) != b'}' {
                        value = self.parse_flow_node()?.0;
                    }
                    self.skip_flow_ws()?;
                }
                obj_set(&mut fields, key, value);
                match self.at(0) {
                    b',' => self.i += 1,
                    b'}' => {
                        self.i += 1;
                        break;
                    }
                    _ => return Err("`,` or `}` expected".to_string()),
                }
            }
            JObject(fields)
        };
        self.depth -= 1;
        Ok(node)
    }

    /// A node inside a flow collection: (node, its text when a scalar).
    fn parse_flow_node(&mut self) -> YResult<(JsonNode, Option<String>)> {
        let c = self.at(0);
        let flow_end = |c: u8| matches!(c, b',' | b'[' | b']' | b'{' | b'}');
        match c {
            b'[' | b'{' => Ok((self.parse_flow()?, None)),
            b'"' | b'\'' => {
                let s = self.parse_quoted()?;
                Ok((JString(s.clone()), Some(s)))
            }
            b'-' | b'?' | b':' if self.ends_token(1) || flow_end(self.at(1)) => Err("unexpected indicator".to_string()),
            b'|' | b'>' | b'&' | b'*' | b'!' => {
                Err("unsupported YAML (block scalar, anchor, alias or tag)".to_string())
            }
            b'@' | b'`' | b',' | b']' | b'}' | b'#' => Err("a plain scalar cannot start here".to_string()),
            _ => {
                let mut text: Vec<u8> = vec![];
                let mut end = 0;
                loop {
                    let c = self.at(0);
                    if self.eof() {
                        break;
                    }
                    if flow_end(c) {
                        break;
                    }
                    if c == b':' && {
                        let d = self.at(1);
                        d == 0 || d == b'\n' || is_ws(d) || flow_end(d)
                    } {
                        break;
                    }
                    if c == b'#' && !text.is_empty() && is_ws(*text.last().unwrap()) {
                        break;
                    }
                    if c == b'\n' {
                        // fold onto the next line unless the scalar ends there
                        let save = self.i;
                        text.truncate(end);
                        self.i += 1;
                        let blank = self.skip_blank_lines();
                        let d = self.at(0);
                        if self.eof()
                            || flow_end(d)
                            || d == b'#'
                            || (d == b':' && {
                                let e = self.at(1);
                                e == 0 || e == b'\n' || is_ws(e) || flow_end(e)
                            })
                        {
                            self.i = save;
                            break;
                        }
                        if self.col() < self.flow_min {
                            return Err("a flow collection's line is not indented enough".to_string());
                        }
                        if blank == 0 {
                            text.push(b' ');
                        } else {
                            text.extend(std::iter::repeat_n(b'\n', blank));
                        }
                        end = text.len();
                        continue;
                    }
                    text.push(c);
                    self.i += 1;
                    if !is_ws(c) {
                        end = text.len();
                    }
                }
                text.truncate(end);
                let raw = String::from_utf8(text.clone()).map_err(|_| "invalid UTF-8".to_string())?;
                Ok((json_from_scalar(text, true)?, Some(raw)))
            }
        }
    }
}

/// yaml/tojson's `loadToJson`: one JsonNode per document.
pub fn load_to_json(text: &str) -> Result<Vec<JsonNode>, String> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    if text.contains('\0') {
        return Err("NUL in the text".to_string());
    }
    let norm = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut p = YamlReader { s: norm.as_bytes(), i: 0, flow_min: 0, depth: 0 };
    let mut docs: Vec<JsonNode> = vec![];
    while let Some(n) = p.next_content_line() {
        if p.at_marker(n, b"---") {
            p.i += 3;
            let had_ws = p.skip_ws();
            if !p.rest_blank(had_ws) {
                return Err("content on the `---` line is not read".to_string());
            }
            p.end_line_after(had_ws)?;
        } else if p.at_marker(n, b"...") {
            p.i += 3;
            p.end_line()?;
            continue;
        }
        let node = match p.next_content_line() {
            None => JNull,
            Some(n) => {
                if p.at_any_marker(n) {
                    JNull
                } else {
                    p.enter_line(n);
                    p.parse_node_here(n, -1, false)?
                }
            }
        };
        docs.push(node);
        match p.next_content_line() {
            None => break,
            Some(n) => {
                if p.at_marker(n, b"...") {
                    p.i += 3;
                    p.end_line()?;
                } else if p.at_marker(n, b"---") {
                    // the next document
                } else {
                    return Err("content after the end of a document".to_string());
                }
            }
        }
    }
    Ok(docs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nesting_is_bounded() {
        let ok = |t: &str| load_to_json(t).is_ok();
        let flow = |n: usize| "[".repeat(n) + &"]".repeat(n);
        assert!(ok(&flow(YAML_MAX_DEPTH)));
        assert!(!ok(&flow(YAML_MAX_DEPTH + 1)));
        assert!(!ok(&"[{a: ".repeat(100_000)));
        let seq = |n: usize| "- ".repeat(n) + "x\n";
        assert!(ok(&seq(YAML_MAX_DEPTH)));
        assert!(!ok(&seq(YAML_MAX_DEPTH + 1)));
        assert!(!ok(&seq(1_000_000)));
        let map = |n: usize| (0..n).map(|i| format!("{}k:\n", " ".repeat(i))).collect::<String>();
        assert!(ok(&map(YAML_MAX_DEPTH)));
        assert!(!ok(&map(YAML_MAX_DEPTH + 1)));
        assert!(parse_config_text(&seq(1_000_000)).is_none());
    }
}
