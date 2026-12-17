//! The app's modal notices (notice.rs: Open ROM, State, Settings, Save file)
//! in a real Dear ImGui context with no window: Return, keypad Enter and
//! Escape close a notice as OK does; a key pressed on the frame a notice
//! appears, or the press that closed the one before it, does not; a held key
//! closes one notice at most; and the keyboard is ImGui's
//! (WantCaptureKeyboard) for as long as one is up, which is what keeps the key
//! from the game (held_input.rs `modal_key_of`, desktop_input_test). And every
//! string the desktop draws has its characters in ImGui's built-in font (no em
//! dash, curly quote or "...": those draw as "?").
//!
//! Needs Dear ImGui only (no SDL, no GL):
//!   cargo build --profile testrel -p dingbat-desktop --no-default-features --features imgui,test_harness --bin desktop_modal_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_desktop::link_tabs::*;
use dingbat_desktop::notice::*;
use dingbat_desktop::sys::imgui::*;
use std::path::{Path, PathBuf};

// A failed assertion prints and exits 1.
macro_rules! do_assert {
    ($cond:expr) => {
        if !($cond) {
            eprintln!("Error: unhandled exception: `{}`  [AssertionDefect]", stringify!($cond));
            std::process::exit(1);
        }
    };
    ($cond:expr, $msg:expr) => {
        if !($cond) {
            eprintln!("Error: unhandled exception: `{}` {} [AssertionDefect]", stringify!($cond), $msg);
            std::process::exit(1);
        }
    };
}

// ---- the UI sources' string literals ----
//
// Every non-ASCII string literal of the UI sources, read at run time:
// dingbat-desktop's src/ (not src/bin: the tests) and all of dingbat-core's
// src/, skipping comments, the arguments of println!/eprintln!/print!/
// eprint!/echo!, raw strings (shaders), byte and C strings, and attributes.

fn rs_files(dir: &Path, skip: Option<&Path>, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        if Some(p.as_path()) == skip {
            continue;
        }
        if p.is_dir() {
            rs_files(&p, skip, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// One `"..."` literal's text, escapes decoded, from `i` (just past the
/// opening quote); returns it and the index past the closing quote.
fn read_str(b: &[u8], mut i: usize, line: &mut usize) -> (String, usize) {
    let mut out: Vec<u8> = vec![];
    while i < b.len() {
        let c = b[i];
        if c == b'"' {
            return (String::from_utf8_lossy(&out).into_owned(), i + 1);
        }
        if c == b'\n' {
            *line += 1;
        }
        if c == b'\\' && i + 1 < b.len() {
            let e = b[i + 1];
            i += 2;
            match e {
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'r' => out.push(b'\r'),
                b'0' => out.push(0),
                b'\\' | b'"' | b'\'' => out.push(e),
                b'x' => {
                    let v = u8::from_str_radix(std::str::from_utf8(&b[i..i + 2]).unwrap_or("3f"), 16).unwrap_or(b'?');
                    out.push(v);
                    i += 2;
                }
                b'u' => {
                    // \u{XXXX}
                    let end = i + b[i..].iter().position(|&c| c == b'}').unwrap_or(0);
                    let hex = std::str::from_utf8(&b[i + 1..end]).unwrap_or("").replace('_', "");
                    let ch = char::from_u32(u32::from_str_radix(&hex, 16).unwrap_or(0x3F)).unwrap_or('?');
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    i = end + 1;
                }
                b'\n' => {
                    // a line continuation: the newline and the next line's indent go
                    *line += 1;
                    while i < b.len() && (b[i] == b' ' || b[i] == b'\t' || b[i] == b'\n' || b[i] == b'\r') {
                        if b[i] == b'\n' {
                            *line += 1;
                        }
                        i += 1;
                    }
                }
                _ => out.push(e),
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    (String::from_utf8_lossy(&out).into_owned(), i)
}

/// Past a raw string `r#*"..."#*` whose `r` is at `i`.
fn skip_raw(b: &[u8], mut i: usize, line: &mut usize) -> usize {
    i += 1;
    let mut hashes = 0;
    while i < b.len() && b[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    i += 1; // the quote
    while i < b.len() {
        if b[i] == b'\n' {
            *line += 1;
        }
        if b[i] == b'"' && b[i + 1..].iter().take(hashes).filter(|&&c| c == b'#').count() == hashes {
            return i + 1 + hashes;
        }
        i += 1;
    }
    i
}

/// Every non-ASCII string literal in one file, as (line, text).
fn scan_literals(src: &str) -> Vec<(usize, String)> {
    let b = src.as_bytes();
    let mut found = vec![];
    let mut line = 1usize;
    let mut i = 0usize;
    // Open delimiters; `true` marks one whose contents are skipped (an
    // echo-like macro's arguments, an attribute).
    let mut stack: Vec<(u8, bool)> = vec![];
    let skipping = |stack: &Vec<(u8, bool)>| stack.iter().any(|&(_, s)| s);
    let mut pending_skip = false; // the next opening delimiter starts a skipped region
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            let mut depth = 0;
            while i < b.len() {
                if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if b[i] == b'*' && i + 1 < b.len() && b[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
            continue;
        }
        if c == b'\'' {
            // a char literal, or a lifetime / label
            if i + 1 < b.len() && b[i + 1] == b'\\' {
                i += 2;
                while i < b.len() && b[i] != b'\'' {
                    i += 1;
                }
                i += 1;
                continue;
            }
            let ch_len = src[i + 1..].chars().next().map_or(1, |ch| ch.len_utf8());
            if i + 1 + ch_len < b.len() && b[i + 1 + ch_len] == b'\'' {
                i += 2 + ch_len;
                continue;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            let start = line;
            let (s, ni) = read_str(b, i + 1, &mut line);
            i = ni;
            if !skipping(&stack) && s.bytes().any(|c| c >= 0x80) {
                found.push((start, s));
            }
            continue;
        }
        if is_ident(c) {
            let st = i;
            while i < b.len() && is_ident(b[i]) {
                i += 1;
            }
            let word = &src[st..i];
            let prev_ident = st > 0 && is_ident(b[st - 1]);
            if !prev_ident && i < b.len() {
                // raw, byte and C strings: not UI text
                let mut h = i;
                while h < b.len() && b[h] == b'#' {
                    h += 1;
                }
                if (word == "r" || word == "br" || word == "cr") && h < b.len() && b[h] == b'"' {
                    i = skip_raw(b, i - 1, &mut line);
                    continue;
                }
                if (word == "b" || word == "c") && b[i] == b'"' {
                    let (_, ni) = read_str(b, i + 1, &mut line);
                    i = ni;
                    continue;
                }
                if word == "b" && b[i] == b'\'' {
                    i += 1;
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    while i < b.len() && b[i] != b'\'' {
                        i += 1;
                    }
                    i += 1;
                    continue;
                }
                if matches!(word, "println" | "eprintln" | "print" | "eprint" | "echo") && b[i] == b'!' {
                    pending_skip = true;
                    i += 1;
                }
            }
            continue;
        }
        if c == b'#' {
            // an attribute: #[...] or #![...]
            let mut j = i + 1;
            if j < b.len() && b[j] == b'!' {
                j += 1;
            }
            if j < b.len() && b[j] == b'[' {
                pending_skip = true;
                i = j;
                continue;
            }
            i += 1;
            continue;
        }
        if c == b'(' || c == b'[' || c == b'{' {
            stack.push((c, pending_skip));
            pending_skip = false;
            i += 1;
            continue;
        }
        if c == b')' || c == b']' || c == b'}' {
            stack.pop();
            i += 1;
            continue;
        }
        if !c.is_ascii_whitespace() {
            pending_skip = false;
        }
        i += 1;
    }
    found
}

/// (file, line, text) for every non-ASCII string literal in the UI sources.
fn ui_string_literals() -> Vec<(String, usize, String)> {
    let desktop = Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates = desktop.parent().unwrap();
    let mut files: Vec<PathBuf> = vec![];
    rs_files(&desktop.join("src"), Some(&desktop.join("src").join("bin")), &mut files);
    rs_files(&crates.join("dingbat-core").join("src"), None, &mut files);
    let mut rel: Vec<(String, PathBuf)> =
        files.into_iter().map(|p| (p.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/"), p)).collect();
    do_assert!(rel.len() > 0, format!("no sources under {}", crates.display()));
    rel.sort();
    let mut result = vec![];
    for (f, p) in rel {
        let src = std::fs::read_to_string(&p).unwrap();
        for (line, s) in scan_literals(&src) {
            result.push((f.clone(), line, s));
        }
    }
    result
}

// ---- the notices ----

// The test's state, passed down.
struct T {
    io: CPtr<ImGuiIO>,
    first: String,
    first_hint: String,
    second: String,
    second_hint: String,
    wants_keyboard: bool,
}

/// One iteration of the app's present phase, as render_imgui orders them:
/// the second notice waits for the first (render_load_notice).
fn frame(t: &mut T, n: isize) {
    for _ in 0..n {
        igNewFrame();
        t.wants_keyboard = t.io.WantCaptureKeyboard;
        render_notice("State##notice", &mut t.first, &mut t.first_hint);
        if t.first.len() == 0 {
            render_notice("Open ROM##notice", &mut t.second, &mut t.second_hint);
        }
        igRender();
    }
}

/// One frame of the Link Cable window's tab bar; the tab whose contents drew.
fn link_frame(tabs: &mut LinkTabs) -> Option<LinkTab> {
    let mut drew = None;
    igNewFrame();
    if igBegin("Link Cable", None, 0) && igBeginTabBar("##link_tabs", 0) {
        for &tab in LinkTab::ALL {
            if tabs.begin(tab) {
                drew = Some(tab);
                igEndTabItem();
            }
        }
        igEndTabBar();
    }
    igEnd();
    igRender();
    drew
}

fn key(t: &mut T, k: ImGuiKey, down: bool) {
    ImGuiIO_AddKeyEvent(t.io, k, down)
}

fn tap(t: &mut T, k: ImGuiKey) {
    key(t, k, true);
    frame(t, 1);
    key(t, k, false);
    frame(t, 1);
}

/// The ImGuiKey's name, as the failure messages print it.
fn key_name(k: ImGuiKey) -> &'static str {
    match k {
        ImGuiKey_Enter => "ImGui_Key_Enter",
        ImGuiKey_KeypadEnter => "ImGui_Key_KeypadEnter",
        ImGuiKey_Escape => "ImGui_Key_Escape",
        _ => "?",
    }
}

fn main() {
    let _ = igCreateContext(None);
    let mut io = igGetIO_Nil();
    io.DisplaySize = ImVec2 { x: 800.0, y: 600.0 };
    io.DeltaTime = 1.0 / 60.0;
    // The atlas is built by ImGui itself and handed to a renderer that is not
    // there; nothing here draws.
    io.BackendFlags = io.BackendFlags | ImGuiBackendFlags_RendererHasTextures as i32;
    let _ = ImFontAtlas_AddFontDefault(io_fonts(io), None);

    let mut t = T {
        io,
        first: String::new(),
        first_hint: String::new(),
        second: String::new(),
        second_hint: String::new(),
        wants_keyboard: false,
    };
    let t = &mut t;

    for k in [ImGuiKey_Enter, ImGuiKey_KeypadEnter, ImGuiKey_Escape] {
        t.first = "No quick save yet.".to_string();
        t.first_hint = "Slot 0 is empty.".to_string();
        frame(t, 3);
        do_assert!(t.first.len() > 0 && t.wants_keyboard);
        tap(t, k);
        do_assert!(t.first == "" && t.first_hint == "", key_name(k).to_string() + " left the notice up");
        frame(t, 2);
        do_assert!(!t.wants_keyboard, "the keyboard stayed ImGui's after the notice");
    }

    // pressed_as_it_appears
    {
        // The game's Start (Return) pressed on the frame a battery notice pops up
        t.first = "Can't write the save file.".to_string();
        key(t, ImGuiKey_Enter, true);
        frame(t, 1);
        key(t, ImGuiKey_Enter, false);
        frame(t, 3);
        do_assert!(t.first.len() > 0, "a press from before the notice closed it");
        tap(t, ImGuiKey_Escape);
        do_assert!(t.first == "");
    }

    // queued_notice_survives
    {
        // One Return closes the notice in front; the one queued behind it opens
        // that frame and stays until a press of its own
        t.first = "A state from another game.".to_string();
        t.second = "Couldn't load game.gb.".to_string();
        frame(t, 3);
        tap(t, ImGuiKey_Enter);
        do_assert!(t.first == "");
        frame(t, 3);
        do_assert!(t.second.len() > 0, "the Return that closed the first notice closed the second");
        do_assert!(t.wants_keyboard);
        tap(t, ImGuiKey_Enter);
        do_assert!(t.second == "");
    }

    // held_key_closes_one
    {
        t.first = "One.".to_string();
        t.second = "Two.".to_string();
        frame(t, 3);
        key(t, ImGuiKey_Escape, true);
        frame(t, 120); // two seconds held: key repeats
        key(t, ImGuiKey_Escape, false);
        frame(t, 1);
        do_assert!(t.first == "" && t.second.len() > 0, "a held Escape closed both");
        tap(t, ImGuiKey_Escape);
        do_assert!(t.second == "");
    }

    // nothing_else_closes
    {
        // No key, no click: it waits
        t.first = "Still here.".to_string();
        frame(t, 30);
        do_assert!(t.first.len() > 0);
    }

    // a_link_asked_for_on_the_command_line_shows_its_tab
    for asked in [ltLocal, ltNetwork] {
        let mut tabs = LinkTabs::new();
        tabs.ask(asked);
        let mut drawn = vec![];
        for _ in 0..4 {
            drawn.push(link_frame(&mut tabs));
            do_assert!(tabs.tab == asked, format!("asked for {:?}, the window went to {:?}", asked, tabs.tab));
        }
        do_assert!(drawn.last() == Some(&Some(asked)), format!("{:?} drawn: {:?}", asked, drawn));
        // Closed and opened again at another tab, then left alone
        tabs.ask(ltOnline);
        for _ in 0..4 {
            link_frame(&mut tabs);
        }
        do_assert!(link_frame(&mut tabs) == Some(ltOnline) && tabs.tab == ltOnline);
    }

    // every_ui_string_has_a_glyph
    {
        // The desktop draws with ImGui's built-in ProggyClean (it loads no other),
        // which has U+0020-00FF and little else: an em dash, a curly quote or "..."
        // draws as "?". Every string literal in the desktop's UI sources, and in
        // the core files whose messages it shows (a State notice, a cheat's error,
        // the Link Cable window's "Handshake failed: ..."), must have each
        // character in that font. Log lines (println!), shader sources (raw
        // strings) and attributes never reach ImGui and are skipped.
        frame(t, 1);
        let font = igGetFont();
        let mut missing: Vec<String> = vec![];
        for (file, line, s) in ui_string_literals() {
            for r in s.chars() {
                let r = r as u32;
                if r > 0xFFFF || !ImFont_IsGlyphInFont(font, r as ImWchar) {
                    missing.push(format!("{}:{}: U+{:04X} in \"{}\"", file, line, r & 0xFFFF, s));
                    break;
                }
            }
        }
        do_assert!(
            missing.len() == 0,
            "characters the desktop's font can't draw:\n  ".to_string() + &missing.join("\n  ")
        );
    }

    igDestroyContext(None);
    println!("ok");
}
