//! ImGui "Cheats" window. Owns no core state: it mutates the `CheatEngine`
//! the app hands it and calls `on_change` after any edit so the app can
//! re-apply ROM patches and persist.
//!
//! PORT: `engine` (the live core's) and `on_change` are the host's
//! (DESKTOP_SPLIT.md rules 4 and 5): `render` takes `h: &mut dyn CheatsHost`
//! and is `render_cheats_widget` (the widgets' shared name, PORTING.md
//! overloads).
#![forbid(unsafe_code)]

use crate::sys::imgui::*;
use crate::util::*;
use dingbat_core::common::cheats::*;
use std::ptr::null_mut;

#[derive(Clone, Debug)]
pub struct CheatsWidget {
    pub window: bool,
    pub platform: CheatPlatform,
    name_buf: [u8; 128],
    code_buf: [u8; 512],
    add_error: String,
}

impl Default for CheatsWidget {
    fn default() -> Self {
        CheatsWidget {
            window: false,
            platform: CheatPlatform::Gb,
            name_buf: [0; 128],
            code_buf: [0; 512],
            add_error: String::new(),
        }
    }
}

/// The app's side of the widget: the widget itself, the live core's engine
/// (None when no ROM) and the `on_change` hook (called after any mutation).
pub trait CheatsHost {
    /// The widget and the engine at once (both are edited in one statement).
    fn parts(&mut self) -> (&mut CheatsWidget, Option<&mut CheatEngine>);
    fn w(&mut self) -> &mut CheatsWidget {
        self.parts().0
    }
    fn engine(&mut self) -> Option<&mut CheatEngine> {
        self.parts().1
    }
    /// Nim `w.on_change != nil`.
    fn has_on_change(&self) -> bool {
        false
    }
    fn on_change(&mut self) {}
}

pub fn new_cheats_widget() -> CheatsWidget {
    CheatsWidget { window: false, ..Default::default() }
}

/// Point the widget at a freshly loaded game's engine.
// PORT: the engine is not kept (the host hands it over each time).
pub fn attach(w: &mut CheatsWidget, engine: Option<&mut CheatEngine>, platform: CheatPlatform) {
    w.platform = platform;
    w.add_error = "".to_string();
}

fn buf_to_string(buf: &[u8]) -> String {
    let mut result: Vec<u8> = vec![];
    for &c in buf {
        if c == 0 {
            break;
        }
        result.push(c);
    }
    String::from_utf8_lossy(&result).into_owned()
}

fn set_buf(buf: &mut [u8], s: &str) {
    let n = s.len().min(buf.len() - 1);
    for i in 0..n {
        buf[i] = s.as_bytes()[i];
    }
    buf[n] = 0;
}

/// Nim's `strip()`: its Whitespace set, both ends.
fn nim_strip(s: &str) -> String {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\x0B' | '\r' | '\n' | '\x0C')).to_string()
}

const HINT_GB: &str = "Game Genie: ABC-DEF-GHI   GameShark: 011234C0";
const HINT_GBA: &str = "GameShark/AR v3: XXXXXXXX YYYYYYYY   CodeBreaker: 82XXXXXX YYYY";

fn red() -> ImVec4 {
    ImVec4 { x: 1.0, y: 0.35, z: 0.35, w: 1.0 }
}
fn dim() -> ImVec4 {
    ImVec4 { x: 0.6, y: 0.6, z: 0.6, w: 1.0 }
}

fn do_add(h: &mut dyn CheatsHost) {
    let codes = nim_strip(&buf_to_string(&h.w().code_buf));
    if codes.len() == 0 {
        h.w().add_error = "enter at least one code".to_string();
        return;
    }
    let mut name = nim_strip(&buf_to_string(&h.w().name_buf));
    if name.len() == 0 {
        name = "Cheat ".to_string() + &(h.engine().unwrap().cheats.len() + 1).to_string();
    }
    let mut c = Cheat { name, codes, format: CheatFormat::Auto, enabled: true, ..Default::default() };
    h.engine().unwrap().reparse(&mut c);
    if c.error.len() > 0 {
        h.w().add_error = c.error;
        return;
    }
    h.engine().unwrap().cheats.push(c);
    h.w().add_error = "".to_string();
    set_buf(&mut h.w().name_buf, "");
    set_buf(&mut h.w().code_buf, "");
    if h.has_on_change() {
        h.on_change();
    }
}

pub fn render_cheats_widget(h: &mut dyn CheatsHost) {
    if !h.w().window {
        return;
    }
    igSetNextWindowSize(ImVec2 { x: ui_px(420.0), y: ui_px(380.0) }, ImGuiCond_FirstUseEver as i32);
    if igBegin("Cheats", Some(&mut h.w().window), 0) {
        if h.engine().is_none() {
            igTextColored(dim(), "Load a game to manage cheats.");
            igEnd();
            return;
        }

        if h.engine().unwrap().cheats.len() == 0 {
            igTextColored(dim(), "No cheats yet. Add one below.");
        } else {
            let mut delete_idx: isize = -1;
            let mut changed = false;
            let n = h.engine().unwrap().cheats.len();
            for i in 0..n {
                igPushID_Int(i as i32);
                let mut en = h.engine().unwrap().cheats[i].enabled;
                if igCheckbox("##en", &mut en) {
                    h.engine().unwrap().cheats[i].enabled = en;
                    changed = true;
                }
                igSameLine(0.0, -1.0);
                if igSmallButton("x") {
                    delete_idx = i as isize;
                }
                igSameLine(0.0, -1.0);
                let nm = h.engine().unwrap().cheats[i].name.clone();
                igTextUnformatted(&nm);
                let err = h.engine().unwrap().cheats[i].error.clone();
                if err.len() > 0 {
                    igTextColored(red(), &format!("  {}", err));
                } else {
                    let summary = h.engine().unwrap().cheats[i].codes.replace("\n", "  ");
                    igTextColored(dim(), &format!("  {}", summary));
                }
                igPopID();
            }
            if delete_idx >= 0 {
                h.engine().unwrap().cheats.remove(delete_idx as usize);
                changed = true;
            }
            if changed && h.has_on_change() {
                h.on_change();
            }
        }

        igSeparator();

        igTextUnformatted("Add cheat");
        igSetNextItemWidth(-1.0);
        let _ = igInputTextWithHint("##name", "name (optional)", &mut h.w().name_buf, 0, None, null_mut());
        let hint = if h.w().platform == CheatPlatform::Gba { HINT_GBA } else { HINT_GB };
        let _ = igInputTextMultiline(
            "##codes",
            &mut h.w().code_buf,
            ImVec2 { x: -1.0, y: ui_px(60.0) },
            0,
            None,
            null_mut(),
        );
        igTextColored(dim(), hint);
        if igButton("Add", ImVec2 { x: 0.0, y: 0.0 }) {
            do_add(h);
        }
        if h.w().add_error.len() > 0 {
            igSameLine(0.0, -1.0);
            let e = h.w().add_error.clone();
            igTextColored(red(), &e);
        }
    }
    igEnd();
}
