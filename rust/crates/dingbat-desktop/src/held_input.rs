//! What the player holds, from every source, and where a key event goes.
//! No SDL, ImGui or GL here, so the tests build it headless; the app feeds
//! it the SDL events and applies what it returns.
//!
//! The keyboard, each pad's buttons and each pad's left stick can hold the
//! same input. Each source's holds are kept apart, keyed by what was pressed
//! with the input that press meant, and the core is told their union. So a
//! release lets go of exactly what its own press held, whatever the bindings
//! are by then and whatever else holds that input.
#![forbid(unsafe_code)]

use dingbat_core::common::input::*;
use dingbat_core::nim_enum;
use std::collections::HashMap;

// SDL2 keycodes the router needs (SDL_keycode.h). Keys without a character
// are their scancode with bit 30 set.
pub const KEY_TAB: i32 = 9;
pub const KEY_BACKQUOTE: i32 = 96;
pub const KEY_1: i32 = 49;
pub const KEY_F9: i32 = 0x40000042;
pub const KEY_F12: i32 = 0x40000045;

// The keys whose own press carries the shortcut modifier, so it always takes
// the shortcut branch: Cmd (LGUI, RGUI) on macOS, Ctrl (LCTRL, RCTRL) elsewhere
#[cfg(target_os = "macos")]
pub const SHORTCUT_KEYS: [i32; 2] = [0x400000E3, 0x400000E7];
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_KEYS: [i32; 2] = [0x400000E0, 0x400000E4];

/// `set[Input]` / `set[DsInput]` as a bit mask, bit = ordinal (PORTING.md).
#[inline(always)]
pub fn input_bit(inp: Input) -> u32 {
    1u32 << (inp as u32)
}

#[inline(always)]
pub fn ds_input_bit(inp: DsInput) -> u32 {
    1u32 << (inp as u32)
}

#[derive(Clone, Debug, Default)]
pub struct PadHolds {
    pub buttons: HashMap<i32, Input>,      // held button -> the input its press meant
    pub ds_buttons: HashMap<i32, DsInput>, // held button -> the DS X/Y it meant
    pub stick: u32,                        // set[Input]: left-stick directions past the deadzone
    pub trigger: bool,                     // right trigger past the threshold
}

#[derive(Clone, Debug, Default)]
pub struct HeldInput {
    pub keys: HashMap<i32, Input>,      // held key -> the input its press meant
    pub ds_keys: HashMap<i32, DsInput>, // held key -> the DS X/Y its press meant
    pub pads: HashMap<i32, PadHolds>,   // by joystick instance id
    pub told: u32,                      // set[Input]: what the core was last told is held
    pub ds_told: u32,                   // set[DsInput]: the same for a DS game's X and Y
    pub trigger_seen: bool,             // some pad's trigger, as last applied
    pub trigger_ff: bool,               // that pull turned fast forward on
    pub turbo_before: bool,             // 2x Speed before that pull
}

/// The two speed toggles of the running core's APU
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Speed {
    pub sync: bool,  // paced by audio: "Fast Forward" is checked when false
    pub turbo: bool, // "2x Speed"
}

nim_enum! {
    pub enum KeyRoute {
        krNone,        // nothing (more) to do
        krCapture,     // the Keybindings capture takes this release
        krShortcut,    // Cmd (macOS) / Ctrl + key, on its first press
        krMark,        // F9: playtest checkpoint
        krScreenshot,  // F12
        krRewind,      // backquote: rewind while `pressed`
        krFastForward, // Tab (Shift+Tab for 2x)
        krChannel,     // 1-6: toggle an audio channel
    }
}
pub use KeyRoute::*;

nim_enum! {
    /// What a key means to an open modal (frontend/notice.rs)
    pub enum ModalKey {
        mkNone,    // nothing
        mkDefault, // Return / keypad Enter: the default button
        mkCancel,  // Escape: close, or the Cancel button
    }
}
pub use ModalKey::*;

/// Every input some key, pad button or stick holds
pub fn held(h: &HeldInput) -> u32 {
    let mut result = 0u32;
    for inp in h.keys.values() {
        result |= input_bit(*inp);
    }
    for pad in h.pads.values() {
        for inp in pad.buttons.values() {
            result |= input_bit(*inp);
        }
        result = result | pad.stick;
    }
    result
}

/// What the core must be told for it to hold exactly `held`
/// (pressed, released)
pub fn take_changes(h: &mut HeldInput) -> (u32, u32) {
    let now = held(h);
    let result = (now & !h.told, h.told & !now);
    h.told = now;
    result
}

/// The DS's X and Y as some key or pad button holds them (only while a DS
/// game runs does anything bind them: `route_key`, `pad_ds_button`)
pub fn ds_held(h: &HeldInput) -> u32 {
    let mut result = 0u32;
    for inp in h.ds_keys.values() {
        result |= ds_input_bit(*inp);
    }
    for pad in h.pads.values() {
        for inp in pad.ds_buttons.values() {
            result |= ds_input_bit(*inp);
        }
    }
    result
}

pub fn take_ds_changes(h: &mut HeldInput) -> (u32, u32) {
    let now = ds_held(h);
    let result = (now & !h.ds_told, h.ds_told & !now);
    h.ds_told = now;
    result
}

/// A fresh core holds nothing and runs at normal speed: the next
/// take_changes presses what is still held, and a trigger still held
/// engages fast forward again.
pub fn core_replaced(h: &mut HeldInput) {
    h.told = 0;
    h.ds_told = 0;
    h.trigger_seen = false;
    h.trigger_ff = false;
}

/// Keys the game can never receive: the shortcut modifier (its own press
/// takes the shortcut branch), and the keys handle_input claims first.
pub fn bindable_key(key: i32) -> bool {
    !SHORTCUT_KEYS.contains(&key) && ![KEY_F9, KEY_F12, KEY_BACKQUOTE].contains(&key)
}

/// One KeyDown (`pressed`) or KeyUp. A release lets go of what its press
/// held before anything filters the keyboard: whatever has the keyboard now
/// (ImGui field or modal, binding capture, Cmd/Ctrl) took it after the game
/// saw the press, and a swallowed release would leave the button or rewind
/// stuck. Everything else acts on the press, so releases under Cmd/Ctrl,
/// or SDL releasing all keys on focus loss, fire nothing.
/// `ds_bindings` (a DS game's X and Y; empty otherwise) come first.
pub fn route_key(
    h: &mut HeldInput,
    bindings: &HashMap<i32, Input>,
    key: i32,
    pressed: bool,
    repeat: bool,
    shortcut_mod: bool,
    imgui_keyboard: bool,
    capturing: bool,
    ds_bindings: &HashMap<i32, DsInput>,
) -> KeyRoute {
    if !pressed {
        h.keys.remove(&key);
        h.ds_keys.remove(&key);
        if key == KEY_BACKQUOTE {
            return krRewind;
        }
    }
    if imgui_keyboard {
        return krNone;
    }
    if capturing {
        return if pressed { krNone } else { krCapture };
    }
    if !pressed {
        return krNone;
    }
    if shortcut_mod {
        return if repeat { krNone } else { krShortcut };
    }
    if key == KEY_F9 {
        return if repeat { krNone } else { krMark };
    }
    if key == KEY_F12 {
        return if repeat { krNone } else { krScreenshot };
    }
    if key == KEY_BACKQUOTE {
        return krRewind;
    }
    if ds_bindings.contains_key(&key) {
        h.ds_keys.insert(key, ds_bindings[&key]);
        return krNone;
    }
    if bindings.contains_key(&key) {
        h.keys.insert(key, bindings[&key]);
        return krNone;
    }
    // Toggles: a key held down repeats, and must not flip them back and forth
    if repeat {
        return krNone;
    }
    if key == KEY_TAB {
        return krFastForward;
    }
    if key >= KEY_1 && key < KEY_1 + 6 {
        return krChannel;
    }
    krNone
}

/// A key press (not a repeat) as an open modal takes it. The game never
/// gets it: the modal sets WantCaptureKeyboard, so `route_key` drops the
/// press. A press on the frame the modal appears is not for it: it closed
/// the modal before (a queued notice opens the frame the previous one
/// closes), or the game was given it.
pub fn modal_key_of(appearing: bool, escape: bool, enter: bool) -> ModalKey {
    if appearing {
        mkNone
    } else if escape {
        mkCancel
    } else if enter {
        mkDefault
    } else {
        mkNone
    }
}

pub fn pad_added(h: &mut HeldInput, pad: i32) {
    h.pads.insert(pad, PadHolds::default());
}

/// SDL recentres an unplugged pad before it says so; whatever is left of
/// this pad goes with it, and nothing any other source holds
pub fn pad_removed(h: &mut HeldInput, pad: i32) {
    h.pads.remove(&pad);
}

/// A button press holds its bound input (`inp`, when `bound`); its release
/// lets go of whatever the press held
pub fn pad_button(h: &mut HeldInput, pad: i32, button: i32, bound: bool, inp: Input, pressed: bool) {
    if !h.pads.contains_key(&pad) {
        return;
    }
    if !pressed {
        h.pads.get_mut(&pad).unwrap().buttons.remove(&button);
    } else if bound {
        h.pads.get_mut(&pad).unwrap().buttons.insert(button, inp);
    }
}

/// A DS game's X or Y on a pad button (bound by `nds_controller_bindings`,
/// ahead of that button's `Input`). Its release goes to `pad_button` as
/// well as here: each lets go of what its own press held.
pub fn pad_ds_button(h: &mut HeldInput, pad: i32, button: i32, inp: DsInput, pressed: bool) {
    if !h.pads.contains_key(&pad) {
        return;
    }
    if pressed {
        h.pads.get_mut(&pad).unwrap().ds_buttons.insert(button, inp);
    } else {
        h.pads.get_mut(&pad).unwrap().ds_buttons.remove(&button);
    }
}

/// One direction of this pad's left stick, past the deadzone or not
pub fn pad_stick(h: &mut HeldInput, pad: i32, dir: Input, active: bool) {
    if !h.pads.contains_key(&pad) {
        return;
    }
    if active {
        h.pads.get_mut(&pad).unwrap().stick |= input_bit(dir);
    } else {
        h.pads.get_mut(&pad).unwrap().stick &= !input_bit(dir);
    }
}

pub fn pad_trigger(h: &mut HeldInput, pad: i32, on: bool) {
    if !h.pads.contains_key(&pad) {
        return;
    }
    h.pads.get_mut(&pad).unwrap().trigger = on;
}

pub fn trigger_held(h: &HeldInput) -> bool {
    for pad in h.pads.values() {
        if pad.trigger {
            return true;
        }
    }
    false
}

/// The right trigger, from any pad, is fast forward while held. A pull
/// while fast forward is already on (Tab) or while linked (it would run
/// ahead of the peer) does nothing, nor does its release. A pull clears 2x
/// Speed, as the menu's radio does; the release restores the prior speed
/// unless it was changed during the hold.
pub fn apply_trigger(h: &mut HeldInput, s: &mut Speed, linked: bool) {
    let pulled = trigger_held(h);
    if pulled == h.trigger_seen {
        return;
    }
    h.trigger_seen = pulled;
    if pulled {
        if !s.sync || linked {
            return;
        }
        h.trigger_ff = true;
        h.turbo_before = s.turbo;
        s.sync = false;
        s.turbo = false;
    } else if h.trigger_ff {
        h.trigger_ff = false;
        if !s.sync {
            s.sync = true;
            s.turbo = h.turbo_before;
        }
    }
}
