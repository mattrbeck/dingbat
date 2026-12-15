//! Drive the desktop app from outside, as a user would:
//! keys, mouse, text, file drops, window events, and screenshots of the
//! whole window (menus and dialogs included). Built only with the
//! `gui_driver` feature; nothing here exists in a normal build.
//!
//! DINGBAT_DRIVE=<dir> names a directory. Append lines to <dir>/cmd; each
//! is `<id> <command> [args]`, run in order, one step per loop iteration,
//! and acknowledged as `<id> ok` (or `<id> error <why>`) in <dir>/ack:
//!
//! ```text
//! key <name> down|up [cmd] [ctrl] [shift] [alt] [caps] [repeat]
//!                         name as SDL_GetKeyFromName ("S", "Left", "Return",
//!                         "Tab", "`", "F12"), `_` for a space, or a raw keycode
//!                         (0x400000E3 = LGUI; 0x5A = 'Z', the key SDL 3
//!                         reports for z under Shift or Caps Lock)
//! text <utf-8>            typed into a focused field
//! move <x> <y>            mouse to window point (x, y)
//! down|up <x> <y> [right]
//! click <x> <y> [right]   move, down, a few frames, up
//! wheel <dy>
//! drop <path>             a file dropped on the window
//! drag over|leave         a file dragged over the window, or away
//! window focus_lost|focus_gained|close
//! quit                    the window's close box / Cmd+Q path
//! frames <n>              let n loop iterations run
//! sleep <ms>
//! shot <path.png>         the next presented frame, whole window
//! state                   acked `ok fullscreen=0|1 window=WxH`
//! show [front]            show the window (fullscreen needs it); front: above
//!                         other apps' windows, the keyboard left where it is
//!                         (macOS), so its frames reach the glass
//! fullscreen os           macOS: AppKit's own toggle, what the green button
//!                         and Ctrl+Cmd+F do
//! pad attach|detach       plug in / unplug a virtual SDL gamepad
//! pad button <n> down|up  its button n (SDL order)
//! pad axis <n> <value>    its axis n (-32768..32767)
//! pad rumble              acked `ok rumbles=<n> on=0|1`: rumble requests it
//!                         took, and whether the last was a buzz (not a stop)
//! ```
//!
//! The window is created hidden, so the user's real mouse and keyboard never
//! reach it and it never takes focus from what they are doing; the menu bar,
//! which normally shows only while the mouse is over the window, shows while
//! the driver's mouse is in it.
// PORT: the module's vars are thread_locals (DESKTOP_SPLIT.md rule 2);
// `raise`/`except CatchableError` is Result<_, String> carrying the message.
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io::Write;

use crate::presenter as pr;
#[cfg(target_os = "macos")]
use crate::sys::objc::*;
use crate::sys::sdl::*;


#[derive(Clone, Default)]
struct Step {
    id: String,
    words: Vec<String>,
    rest: String, // the line after the command word, for `text`/`drop`
}

thread_local! {
    static drive_dir: RefCell<String> = const { RefCell::new(String::new()) };
    static cmd_pos: Cell<usize> = const { Cell::new(0) };
    static pending: RefCell<Vec<Step>> = const { RefCell::new(Vec::new()) };
    static wait_frames: Cell<isize> = const { Cell::new(0) };
    static wait_until: Cell<u64> = const { Cell::new(0) };
    static shot_path: RefCell<String> = const { RefCell::new(String::new()) };
    static shot_id: RefCell<String> = const { RefCell::new(String::new()) };
    static mouse_x: Cell<i32> = const { Cell::new(0) };
    static mouse_y: Cell<i32> = const { Cell::new(0) };
    static mouse_in_: Cell<bool> = const { Cell::new(false) };
    // a `drop` path for handle_input (a pushed SDL drop event cannot own its path)
    static dropped_: RefCell<String> = const { RefCell::new(String::new()) };
    static pad_id: Cell<SDL_JoystickID> = const { Cell::new(SDL_JoystickID(0)) };
    static pad_joy: RefCell<Option<Joystick>> = const { RefCell::new(None) };
    static pad_rumbles: Cell<isize> = const { Cell::new(0) }; // rumble requests it took
    static pad_rumble_on: Cell<bool> = const { Cell::new(false) };
    static waiting: RefCell<Step> = RefCell::new(Step::default());
    static is_waiting: Cell<bool> = const { Cell::new(false) };
}

/// Nim's `gui_driver.mouse_in`.
pub fn mouse_in() -> bool {
    mouse_in_.get()
}

/// Nim's `gui_driver.dropped`.
pub fn dropped() -> String {
    dropped_.with_borrow(|s| s.clone())
}

pub fn set_dropped(s: &str) {
    dropped_.with_borrow_mut(|d| *d = s.to_string());
}

const NIM_WHITESPACE: [char; 6] = [' ', '\t', '\x0B', '\r', '\n', '\x0C'];

fn strip(s: &str) -> String {
    s.trim_matches(|c| NIM_WHITESPACE.contains(&c)).to_string()
}

fn split_whitespace(s: &str) -> Vec<String> {
    s.split(|c| NIM_WHITESPACE.contains(&c)).filter(|p| !p.is_empty()).map(|p| p.to_string()).collect()
}

/// Nim's splitLines: \n, \r\n and \r end a line; a trailing one gives a last "".
fn split_lines(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\n' || b[i] == b'\r' {
            out.push(String::from_utf8_lossy(&b[start..i]).into_owned());
            if b[i] == b'\r' && i + 1 < b.len() && b[i + 1] == b'\n' {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    out.push(String::from_utf8_lossy(&b[start..]).into_owned());
    out
}

/// Nim's parseInt (sign, digits, `_` between digits).
fn parse_int(s: &str) -> Result<isize, String> {
    let err = || format!("invalid integer: {}", s);
    let b = s.as_bytes();
    let mut i = 0;
    let neg = !b.is_empty() && b[0] == b'-';
    if !b.is_empty() && (b[0] == b'-' || b[0] == b'+') {
        i = 1;
    }
    if i >= b.len() || !b[i].is_ascii_digit() {
        return Err(err());
    }
    let mut v: i64 = 0;
    while i < b.len() {
        if b[i] == b'_' {
            i += 1;
            continue;
        }
        if !b[i].is_ascii_digit() {
            return Err(err());
        }
        v = v.checked_mul(10).and_then(|v| v.checked_add((b[i] - b'0') as i64)).ok_or_else(err)?;
        i += 1;
    }
    Ok((if neg { -v } else { v }) as isize)
}

/// Nim's parseHexInt (an optional 0x/0X/# prefix, hex digits, `_`).
fn parse_hex_int(s: &str) -> Result<isize, String> {
    let err = || format!("invalid hex integer: {}", s);
    let b = s.as_bytes();
    let mut i = 0;
    if b.len() >= 2 && b[0] == b'0' && (b[1] == b'x' || b[1] == b'X') {
        i = 2;
    } else if !b.is_empty() && b[0] == b'#' {
        i = 1;
    }
    let mut v: u64 = 0;
    let mut any = false;
    while i < b.len() {
        let d = match b[i] {
            b'_' => {
                i += 1;
                continue;
            }
            c @ b'0'..=b'9' => c - b'0',
            c @ b'a'..=b'f' => c - b'a' + 10,
            c @ b'A'..=b'F' => c - b'A' + 10,
            _ => return Err(err()),
        };
        v = (v << 4) | d as u64;
        any = true;
        i += 1;
    }
    if !any {
        return Err(err());
    }
    Ok(v as isize)
}

/// Nim's range-checked conversions (`cint(x)`, `int16(x)`, ...): out of
/// range is a RangeDefect there, a panic here.
fn conv<T: TryFrom<isize>>(v: isize) -> T {
    T::try_from(v).ok().expect("value out of range")
}

extern "C" fn pad_rumble_cb(userdata: *mut c_void, low: u16, high: u16) -> bool {
    pad_rumbles.set(pad_rumbles.get() + 1);
    pad_rumble_on.set(low != 0 || high != 0);
    true
}

/// `[nswindow toggleFullScreen:nil]`: the green button's own action.
#[cfg(target_os = "macos")]
fn ns_toggle_fullscreen(window: &Window) -> Result<(), String> {
    if !ns_window_toggle_fullscreen(window) {
        return Err("no NSWindow".to_string());
    }
    Ok(())
}

/// Above every other app's windows without taking the keyboard (`level`
/// floating, `orderFrontRegardless`): a shown window whose frames really
/// reach the glass while the user keeps working.
#[cfg(target_os = "macos")]
fn ns_float(window: &Window) -> Result<(), String> {
    if !ns_window_float(window, 3) {
        // NSFloatingWindowLevel
        return Err("no NSWindow".to_string());
    }
    Ok(())
}

/// A virtual gamepad, so hotplug, buttons, sticks and rumble go through
/// SDL's own gamepad events. Returns the ack text.
fn pad_cmd(w: &[String]) -> Result<String, String> {
    match w[1].as_str() {
        "attach" => {
            if pad_id.get().0 != 0 {
                return Err("pad already attached".to_string());
            }
            pad_id.set(attach_virtual_gamepad("dingbat virtual pad", 6, 15, pad_rumble_cb));
            if pad_id.get().0 == 0 {
                return Err(format!("attach: {}", get_error()));
            }
            pad_joy.replace(open_joystick(pad_id.get()));
            pad_rumbles.set(0);
            pad_rumble_on.set(false);
            Ok(format!("ok id={}", pad_id.get().0))
        }
        "button" => {
            let b: i32 = conv(parse_int(&w[2])?);
            // PORT: no NULL joystick reaches SDL: an unopened pad fails with
            // SDL's last error rather than its invalid-parameter one.
            let ok = pad_joy.with_borrow(|j| match j {
                Some(j) => set_joystick_virtual_button(j, b, w[3] == "down"),
                None => false,
            });
            if !ok {
                return Err(get_error());
            }
            Ok("ok".to_string())
        }
        "axis" => {
            let a: i32 = conv(parse_int(&w[2])?);
            let v: i16 = conv(parse_int(&w[3])?);
            let ok = pad_joy.with_borrow(|j| match j {
                Some(j) => set_joystick_virtual_axis(j, a, v),
                None => false,
            });
            if !ok {
                return Err(get_error());
            }
            Ok("ok".to_string())
        }
        "rumble" => Ok(format!("ok rumbles={} on={}", pad_rumbles.get(), pad_rumble_on.get() as i32)),
        "detach" => {
            drop(pad_joy.take());
            let _ = detach_virtual_joystick(pad_id.get());
            pad_id.set(SDL_JoystickID(0));
            Ok("ok".to_string())
        }
        _ => Err(format!("unknown pad command {}", w[1])),
    }
}

pub fn driver_enabled() -> bool {
    drive_dir.with_borrow(|d| d.len() > 0)
}

fn dir_path(name: &str) -> String {
    drive_dir.with_borrow(|d| format!("{}/{}", d, name))
}

pub fn driver_init() {
    let d = std::env::var("DINGBAT_DRIVE").unwrap_or_default();
    drive_dir.with_borrow_mut(|v| *v = d.clone());
    if d.len() > 0 {
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(dir_path("ack"), "").unwrap();
        if !std::path::Path::new(&dir_path("cmd")).is_file() {
            std::fs::write(dir_path("cmd"), "").unwrap();
        }
        // The hidden window never has keyboard focus, and without it SDL drops
        // gamepad presses (releases still pass)
        let _ = set_hint(HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, "1");
    }
}

fn ack(id: &str, msg: &str) {
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(dir_path("ack")).unwrap();
    writeln!(f, "{} {}", id, msg).unwrap();
}

fn read_new_lines() {
    let path = dir_path("cmd");
    let data = std::fs::read(&path).unwrap();
    let pos = cmd_pos.get();
    if data.len() <= pos {
        return;
    }
    let last_nl = match data.iter().rposition(|&c| c == b'\n') {
        Some(n) => n,
        None => return,
    };
    if last_nl < pos {
        return; // a line still being written
    }
    let chunk = String::from_utf8_lossy(&data[pos..=last_nl]).into_owned();
    for line in split_lines(&chunk) {
        let t = strip(&line);
        if t.len() == 0 {
            continue;
        }
        let parts = split_whitespace(&t);
        if parts.len() < 2 {
            ack(&parts[0], "error no command");
            continue;
        }
        let head = format!("{} {}", parts[0], parts[1]);
        let rest = if t.len() > head.len() {
            strip(&String::from_utf8_lossy(&t.as_bytes()[head.len()..]))
        } else {
            String::new()
        };
        pending.with_borrow_mut(|p| p.push(Step { id: parts[0].clone(), words: parts[1..].to_vec(), rest }));
    }
    cmd_pos.set(last_nl + 1);
}

fn push(e: &mut SDL_Event) -> Result<(), String> {
    if !push_event(e) {
        return Err(format!("SDL_PushEvent: {}", get_error()));
    }
    Ok(())
}

fn push_key(window: &Window, w: &[String]) -> Result<(), String> {
    if w.len() < 3 {
        return Err("key <name> down|up".to_string());
    }
    let sym = if w[1].starts_with("0x") {
        SDL_Keycode(conv(parse_hex_int(&w[1])?)) // raw SDL keycode
    } else {
        get_key_from_name(&w[1].replace('_', " ")) // Left_Shift
    };
    if sym.0 == 0 {
        return Err(format!("unknown key {}", w[1]));
    }
    let mut mods = SDL_Keymod(0);
    let mut repeat = false;
    for m in &w[3..] {
        match m.as_str() {
            "cmd" => mods = mods | SDL_KMOD_LGUI,
            "ctrl" => mods = mods | SDL_KMOD_LCTRL,
            "shift" => mods = mods | SDL_KMOD_LSHIFT,
            "alt" => mods = mods | SDL_KMOD_LALT,
            "caps" => mods = mods | SDL_KMOD_CAPS,
            "repeat" => repeat = true,
            _ => return Err(format!("unknown modifier {}", m)),
        }
    }
    let mut e = SDL_Event::default();
    let down = w[2] == "down";
    e.key_mut().r#type = if down { SDL_EVENT_KEY_DOWN } else { SDL_EVENT_KEY_UP };
    e.key_mut().windowID = get_window_id(window);
    e.key_mut().down = down;
    e.key_mut().repeat = repeat;
    e.key_mut().key = sym;
    let mut no_mods = SDL_Keymod(0);
    e.key_mut().scancode = get_scancode_from_key(sym, &mut no_mods);
    e.key_mut().r#mod = mods;
    push(&mut e)
}

fn push_text(window: &Window, s: &str) -> Result<(), String> {
    if !push_text_input(get_window_id(window), s) {
        return Err(format!("SDL_PushEvent: {}", get_error()));
    }
    Ok(())
}

fn push_motion(window: &Window, x: i32, y: i32) -> Result<(), String> {
    let mut e = SDL_Event::default();
    e.motion_mut().r#type = SDL_EVENT_MOUSE_MOTION;
    e.motion_mut().windowID = get_window_id(window);
    e.motion_mut().x = x as f32;
    e.motion_mut().y = y as f32;
    e.motion_mut().xrel = (x - mouse_x.get()) as f32;
    e.motion_mut().yrel = (y - mouse_y.get()) as f32;
    mouse_x.set(x);
    mouse_y.set(y);
    mouse_in_.set(true);
    push(&mut e)
}

fn push_button(window: &Window, x: i32, y: i32, down: bool, right: bool) -> Result<(), String> {
    let mut e = SDL_Event::default();
    e.button_mut().r#type = if down { SDL_EVENT_MOUSE_BUTTON_DOWN } else { SDL_EVENT_MOUSE_BUTTON_UP };
    e.button_mut().windowID = get_window_id(window);
    e.button_mut().button = if right { 3 } else { 1 };
    e.button_mut().down = down;
    e.button_mut().clicks = 1;
    e.button_mut().x = x as f32;
    e.button_mut().y = y as f32;
    push(&mut e)
}

fn push_window(window: &Window, what: &str) -> Result<(), String> {
    let mut e = SDL_Event::default();
    e.window_mut().r#type = match what {
        "focus_lost" => SDL_EVENT_WINDOW_FOCUS_LOST,
        "focus_gained" => SDL_EVENT_WINDOW_FOCUS_GAINED,
        "close" => SDL_EVENT_WINDOW_CLOSE_REQUESTED,
        _ => return Err(format!("unknown window event {}", what)),
    };
    e.window_mut().windowID = get_window_id(window);
    push(&mut e)
}

/// One step. False when it must wait (the ack comes later).
fn run(window: &Window, s: &Step) -> Result<bool, String> {
    let w = &s.words;
    match w[0].as_str() {
        "key" => push_key(window, w)?,
        "text" => push_text(window, &s.rest)?,
        "move" => push_motion(window, conv(parse_int(&w[1])?), conv(parse_int(&w[2])?))?,
        "down" | "up" => {
            let x: i32 = conv(parse_int(&w[1])?);
            let y: i32 = conv(parse_int(&w[2])?);
            push_motion(window, x, y)?;
            push_button(window, x, y, w[0] == "down", w.len() > 3 && w[3] == "right")?;
        }
        "click" => {
            let x: i32 = conv(parse_int(&w[1])?);
            let y: i32 = conv(parse_int(&w[2])?);
            let right = w.len() > 3 && w[3] == "right";
            push_motion(window, x, y)?;
            push_button(window, x, y, true, right)?;
            // the release a few frames later, as a hand would
            let mut up = vec!["up".to_string(), w[1].clone(), w[2].clone()];
            if right {
                up.push("right".to_string());
            }
            pending.with_borrow_mut(|p| {
                p.insert(0, Step { id: String::new(), words: up, rest: String::new() });
                p.insert(
                    0,
                    Step { id: String::new(), words: vec!["frames".to_string(), "3".to_string()], rest: String::new() },
                );
                p.insert(
                    0,
                    Step { id: String::new(), words: vec!["frames".to_string(), "3".to_string()], rest: String::new() },
                );
            });
            ack(&s.id, "ok");
            return Ok(true);
        }
        "wheel" => {
            let mut e = SDL_Event::default();
            e.wheel_mut().r#type = SDL_EVENT_MOUSE_WHEEL;
            e.wheel_mut().windowID = get_window_id(window);
            e.wheel_mut().y = parse_int(&w[1])? as f32;
            push(&mut e)?;
        }
        "drop" => {
            set_dropped(&s.rest); // handle_input takes it where SDL's drop would arrive
        }
        "drag" => {
            // drag over | drag leave: a file hovering, or gone
            let mut e = SDL_Event::default();
            e.drop_mut().r#type = if w[1] == "over" { SDL_EVENT_DROP_POSITION } else { SDL_EVENT_DROP_COMPLETE };
            e.drop_mut().windowID = get_window_id(window);
            push(&mut e)?;
        }
        "window" => push_window(window, &w[1])?,
        "quit" => {
            let mut e = SDL_Event::default();
            e.quit_mut().r#type = SDL_EVENT_QUIT;
            push(&mut e)?;
        }
        "frames" => {
            wait_frames.set(parse_int(&w[1])?);
            return Ok(false);
        }
        "sleep" => {
            wait_until.set(get_ticks() + conv::<u64>(parse_int(&w[1])?));
            return Ok(false);
        }
        "shot" => {
            shot_path.with_borrow_mut(|p| *p = w[1].clone());
            shot_id.with_borrow_mut(|p| *p = s.id.clone());
            return Ok(false);
        }
        "state" => {
            let (mut ww, mut wh) = (0i32, 0i32);
            let _ = get_window_size(window, &mut ww, &mut wh);
            let fs = (get_window_flags(window) & SDL_WINDOW_FULLSCREEN) != SDL_WindowFlags(0);
            ack(&s.id, &format!("ok fullscreen={} window={}x{}", fs as i32, ww, wh));
            return Ok(true);
        }
        "show" => {
            let _ = show_window(window);
            if w.len() > 1 && w[1] == "front" {
                #[cfg(target_os = "macos")]
                ns_float(window)?;
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = raise_window(window);
                }
            }
        }
        "fullscreen" => {
            #[cfg(target_os = "macos")]
            ns_toggle_fullscreen(window)?;
            #[cfg(not(target_os = "macos"))]
            return Err("fullscreen os: macOS only".to_string());
        }
        "pad" => {
            let a = pad_cmd(w)?;
            ack(&s.id, &a);
            return Ok(true);
        }
        _ => return Err(format!("unknown command {}", w[0])),
    }
    Ok(true)
}

/// Top of every loop iteration: run steps until one has to wait.
pub fn driver_poll(window: &Window) {
    if !driver_enabled() {
        return;
    }
    if is_waiting.get() {
        let wt = waiting.with_borrow(|s| s.clone());
        if wt.words[0] == "frames" {
            if wait_frames.get() > 0 {
                wait_frames.set(wait_frames.get() - 1);
            }
            if wait_frames.get() > 0 {
                return;
            }
        } else if wt.words[0] == "sleep" {
            if get_ticks() < wait_until.get() {
                return;
            }
        } else if wt.words[0] == "shot" {
            if shot_path.with_borrow(|p| p.len() > 0) {
                return; // driver_frame acks it
            }
        }
        if wt.id.len() > 0 && wt.words[0] != "shot" {
            ack(&wt.id, "ok");
        }
        is_waiting.set(false);
    }
    read_new_lines();
    while pending.with_borrow(|p| p.len() > 0) {
        let s = pending.with_borrow_mut(|p| p.remove(0));
        match run(window, &s) {
            Ok(true) => {
                if s.id.len() > 0 && !["click", "state", "pad"].contains(&s.words[0].as_str()) {
                    ack(&s.id, "ok");
                }
            }
            Ok(false) => {
                waiting.with_borrow_mut(|w| *w = s);
                is_waiting.set(true);
                return;
            }
            Err(msg) => {
                if s.id.len() > 0 {
                    ack(&s.id, &format!("error {}", msg));
                }
            }
        }
    }
}

/// After the UI is drawn, before the swap: take a pending screenshot.
pub fn driver_frame(window: &Window) {
    let path = shot_path.with_borrow(|p| p.clone());
    if path.len() == 0 {
        return;
    }
    let (mut w, mut h) = (0i32, 0i32);
    let _ = get_window_size_in_pixels(window, &mut w, &mut h);
    let pix = pr::read(0, 0, w as isize, h as isize);
    let (mut ww, mut wh) = (0i32, 0i32);
    let _ = get_window_size(window, &mut ww, &mut wh);
    let id = shot_id.with_borrow(|p| p.clone());
    if pix.len() > 0 && crate::png::write_png(&path, w as isize, h as isize, 3, &pix) {
        ack(&id, &format!("ok {}x{} px, window {}x{} pt", w, h, ww, wh));
    } else {
        ack(&id, &format!("error could not write {}", path));
    }
    shot_path.with_borrow_mut(|p| p.clear());
}
