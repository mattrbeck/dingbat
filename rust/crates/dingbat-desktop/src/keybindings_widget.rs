//! Settings > Keybindings.
//!
//! PORT: `KeybindingsWidget.cfg` aliased the app's Config: the procs that
//! used it take `cfg` (DESKTOP_SPLIT.md rule 4); render/reset/apply_to/
//! apply/wants_input carry the type as a suffix (PORTING.md, overloads).
//! A loop over a table's pairs that stops at the first match visits the
//! keys in the Nim Table's order (util.rs `nim_table_order`).
#![forbid(unsafe_code)]

use crate::held_input::*;
use crate::sys::imgui::*;
use crate::sys::sdl::*;
use crate::util::*;
use dingbat_core::common::config::*;
use dingbat_core::common::input::*;
use std::collections::HashMap;

#[derive(Clone)]
pub struct KeybindingsWidget {
    pub editing: HashMap<i32, Input>,
    pub selection: Option<Input>,
    pub visible: bool,
    hovered_col: ImVec4,
    // The DS's X and Y, shown (and captured after R) only with DS beta on
    pub show_ds: bool,
    pub ds_editing: HashMap<i32, DsInput>,
    pub ds_selection: Option<DsInput>,
}

impl Default for KeybindingsWidget {
    fn default() -> Self {
        KeybindingsWidget {
            editing: HashMap::new(),
            selection: None,
            visible: false,
            hovered_col: ImVec4 { x: 0.0, y: 0.0, z: 0.0, w: 0.0 },
            show_ds: false,
            ds_editing: HashMap::new(),
            ds_selection: None,
        }
    }
}

pub fn new_keybindings_widget(cfg: &mut Config) -> KeybindingsWidget {
    let col_ptr = igGetStyleColorVec4(ImGuiCol_ButtonHovered as i32);
    let col = match col_ptr {
        Some(p) => *p,
        None => ImVec4 { x: 0.4, y: 0.4, z: 0.8, w: 1.0 },
    };
    KeybindingsWidget { editing: HashMap::new(), selection: None, hovered_col: col, ..Default::default() }
}

pub fn wants_input_keybindings_widget(w: &KeybindingsWidget) -> bool {
    w.visible && (w.selection.is_some() || w.ds_selection.is_some())
}

pub fn key_released(w: &mut KeybindingsWidget, keycode: i32) {
    // A key the game can never receive is refused; the capture stays on the
    // input, which keeps its old key.
    if !bindable_key(keycode) {
        return;
    }
    if w.selection.is_some() {
        let sel = w.selection.unwrap();
        let mut old_key: i32 = -1;
        for k in nim_table_order(w.editing.keys().copied()) {
            if w.editing[&k] == sel {
                old_key = k;
                break;
            }
        }
        if old_key >= 0 {
            w.editing.remove(&old_key);
        }
        w.editing.insert(keycode, sel);
        let next_ord = sel.ord() + 1;
        if next_ord <= Input::R.ord() {
            w.selection = Input::from_ord(next_ord);
        } else {
            w.selection = None;
            if w.show_ds {
                w.ds_selection = Some(DsInput::dsX);
            }
        }
    } else if w.ds_selection.is_some() {
        let sel = w.ds_selection.unwrap();
        let mut old_key: i32 = -1;
        for k in nim_table_order(w.ds_editing.keys().copied()) {
            if w.ds_editing[&k] == sel {
                old_key = k;
                break;
            }
        }
        if old_key >= 0 {
            w.ds_editing.remove(&old_key);
        }
        w.ds_editing.insert(keycode, sel);
        w.ds_selection = if sel < DsInput::dsY { DsInput::from_ord(sel.ord() + 1) } else { None };
    }
}

fn find_key_for_input(w: &KeybindingsWidget, inp: Input) -> i32 {
    for k in nim_table_order(w.editing.keys().copied()) {
        if w.editing[&k] == inp {
            return k;
        }
    }
    -1
}

fn load_preset(w: &mut KeybindingsWidget, bindings: HashMap<i32, Input>, ds: HashMap<i32, DsInput>) {
    w.editing = HashMap::new();
    for (k, v) in bindings.iter() {
        w.editing.insert(*k, *v);
    }
    w.selection = None;
    w.ds_selection = None;
    // The DS keys are left as they are where they are not on screen
    if w.show_ds {
        w.ds_editing = ds;
    }
}

fn key_label(keycode: i32) -> String {
    // Scancode-masked keycodes (bit 30) go back through the scancode so
    // getKeyName yields the keyboard map's printable character.
    if keycode < 0 {
        "---".to_string()
    } else if (keycode & 0x40000000) != 0 {
        get_key_name(get_key_from_scancode(SDL_Scancode(keycode ^ 0x40000000), SDL_Keymod(0), false))
    } else {
        get_key_name(SDL_Keycode(keycode as u32))
    }
}

pub fn render_keybindings_widget(w: &mut KeybindingsWidget) {
    if igBeginCombo("Preset", "Select preset...", 0) {
        if igSelectable_Bool("Default", false, 0, ImVec2 { x: 0.0, y: 0.0 }) {
            load_preset(w, default_keybindings(), default_ds_keybindings());
        }
        if igSelectable_Bool("Home-row", false, 0, ImVec2 { x: 0.0, y: 0.0 }) {
            load_preset(w, homerow_keybindings(), homerow_ds_keybindings());
        }
        igEndCombo();
    }

    let btn_size = ImVec2 { x: ui_px(48.0), y: 0.0 };
    for &inp in Input::ALL {
        let selected = w.selection.is_some() && w.selection.unwrap() == inp;
        let btn_text = key_label(find_key_for_input(w, inp));
        if selected {
            igPushStyleColor_Vec4(ImGuiCol_Button as i32, w.hovered_col);
        }
        if igButton(&(btn_text + "##" + input_str(inp)), btn_size) {
            w.selection = Some(inp);
            w.ds_selection = None;
        }
        if selected {
            igPopStyleColor(1);
        }
        igSameLine(0.0, -1.0);
        igText(input_str(inp));
    }

    if !w.show_ds {
        return;
    }
    for &inp in DsInput::ALL {
        let selected = w.ds_selection.is_some() && w.ds_selection.unwrap() == inp;
        let mut keycode: i32 = -1;
        for k in nim_table_order(w.ds_editing.keys().copied()) {
            if w.ds_editing[&k] == inp {
                keycode = k;
                break;
            }
        }
        if selected {
            igPushStyleColor_Vec4(ImGuiCol_Button as i32, w.hovered_col);
        }
        if igButton(&(key_label(keycode) + "##ds" + ds_input_str(inp)), btn_size) {
            w.ds_selection = Some(inp);
            w.selection = None;
        }
        if selected {
            igPopStyleColor(1);
        }
        igSameLine(0.0, -1.0);
        igText(&(ds_input_str(inp).to_ascii_uppercase() + " (DS)"));
    }
    igTextDisabled("X and Y count only in DS games, where they come before");
    igTextDisabled("the keys above.");
}

pub fn reset_keybindings_widget(w: &mut KeybindingsWidget, cfg: &mut Config) {
    w.selection = None;
    w.ds_selection = None;
    w.editing = HashMap::new();
    for (k, v) in cfg.keybindings.iter() {
        w.editing.insert(*k, *v);
    }
    w.ds_editing = cfg.nds_keybindings.clone();
}

pub fn apply_to_keybindings_widget(w: &mut KeybindingsWidget, cfg: &mut Config) {
    cfg.keybindings = HashMap::new();
    for (k, v) in w.editing.iter() {
        cfg.keybindings.insert(*k, *v);
    }
    cfg.nds_keybindings = w.ds_editing.clone();
}

pub fn apply_keybindings_widget(w: &mut KeybindingsWidget, cfg: &mut Config) {
    apply_to_keybindings_widget(w, cfg);
    w.selection = None;
    w.ds_selection = None;
}
