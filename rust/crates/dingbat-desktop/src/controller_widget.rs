//! Settings > Controller.
//!
//! PORT: `ControllerWidget.cfg` aliased the app's Config: the procs that
//! used it take `cfg` (DESKTOP_SPLIT.md rule 4); render/reset/apply_to/
//! apply/wants_input carry the type as a suffix (PORTING.md, overloads).
//! A loop over a table's pairs that stops at the first match visits the
//! keys in the Nim Table's order (util.rs `nim_table_order`).
#![forbid(unsafe_code)]

use crate::sys::imgui::*;
use crate::sys::sdl::*;
use crate::util::*;
use dingbat_core::common::config::*;
use dingbat_core::common::input::*;
use std::collections::HashMap;

#[derive(Clone)]
pub struct ControllerWidget {
    pub editing: HashMap<i32, Input>,
    pub selection: Option<Input>,
    pub rumble: bool,
    pub visible: bool,
    hovered_col: ImVec4,
    // The DS's X and Y, shown (and captured after R) only with DS beta on
    pub show_ds: bool,
    pub ds_editing: HashMap<i32, DsInput>,
    pub ds_selection: Option<DsInput>,
}

impl Default for ControllerWidget {
    fn default() -> Self {
        ControllerWidget {
            editing: HashMap::new(),
            selection: None,
            rumble: false,
            visible: false,
            hovered_col: ImVec4 { x: 0.0, y: 0.0, z: 0.0, w: 0.0 },
            show_ds: false,
            ds_editing: HashMap::new(),
            ds_selection: None,
        }
    }
}

pub fn new_controller_widget(cfg: &mut Config) -> ControllerWidget {
    let col_ptr = igGetStyleColorVec4(ImGuiCol_ButtonHovered as i32);
    let col = match col_ptr {
        Some(p) => *p,
        None => ImVec4 { x: 0.4, y: 0.4, z: 0.8, w: 1.0 },
    };
    ControllerWidget { editing: HashMap::new(), selection: None, hovered_col: col, ..Default::default() }
}

pub fn wants_input_controller_widget(w: &ControllerWidget) -> bool {
    w.visible && (w.selection.is_some() || w.ds_selection.is_some())
}

pub fn button_released(w: &mut ControllerWidget, button: i32) {
    // Buttons past DPAD_RIGHT (paddles, touchpad on newer SDL) have no name in
    // the table and would not round-trip through the yaml config.
    if controller_button_name(button).len() == 0 {
        return;
    }
    if w.selection.is_some() {
        let sel = w.selection.unwrap();
        let mut old_btn: i32 = -1;
        for k in nim_table_order(w.editing.keys().copied()) {
            if w.editing[&k] == sel {
                old_btn = k;
                break;
            }
        }
        if old_btn >= 0 {
            w.editing.remove(&old_btn);
        }
        w.editing.insert(button, sel);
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
        let mut old_btn: i32 = -1;
        for k in nim_table_order(w.ds_editing.keys().copied()) {
            if w.ds_editing[&k] == sel {
                old_btn = k;
                break;
            }
        }
        if old_btn >= 0 {
            w.ds_editing.remove(&old_btn);
        }
        w.ds_editing.insert(button, sel);
        w.ds_selection = if sel < DsInput::dsY { DsInput::from_ord(sel.ord() + 1) } else { None };
    }
}

fn find_button_for_input(w: &ControllerWidget, inp: Input) -> i32 {
    for k in nim_table_order(w.editing.keys().copied()) {
        if w.editing[&k] == inp {
            return k;
        }
    }
    -1
}

fn controller_connected() -> bool {
    has_gamepad()
}

pub fn render_controller_widget(w: &mut ControllerWidget) {
    // Rumble also drives the viewport shake, so it sits above the
    // no-controller early-out.
    let _ = igCheckbox("Rumble", &mut w.rumble);
    igSameLine(0.0, -1.0);
    help_marker(
        &("Vibrate the controller and shake the screen while a rumble ".to_string()
            + "cartridge's motor runs (GB MBC5 and GBA rumble carts)"),
    );
    igSeparator();
    if !controller_connected() {
        igText("No controller detected");
        w.selection = None;
        w.ds_selection = None;
        return;
    }

    if igButton("Reset to defaults", ImVec2 { x: 0.0, y: 0.0 }) {
        w.editing = default_controller_bindings();
        w.selection = None;
        w.ds_selection = None;
        if w.show_ds {
            w.ds_editing = default_ds_controller_bindings();
        }
    }

    let btn_size = ImVec2 { x: ui_px(96.0), y: 0.0 };
    for &inp in Input::ALL {
        let selected = w.selection.is_some() && w.selection.unwrap() == inp;
        let button = find_button_for_input(w, inp);
        let btn_text = if selected {
            "...".to_string()
        } else if button < 0 {
            "---".to_string()
        } else {
            controller_button_name(button)
        };
        if selected {
            igPushStyleColor_Vec4(ImGuiCol_Button as i32, w.hovered_col);
        }
        if igButton(&(btn_text + "##pad" + input_str(inp)), btn_size) {
            w.selection = Some(inp);
            w.ds_selection = None;
        }
        if selected {
            igPopStyleColor(1);
        }
        igSameLine(0.0, -1.0);
        igText(input_str(inp));
    }

    if w.show_ds {
        for &inp in DsInput::ALL {
            let selected = w.ds_selection.is_some() && w.ds_selection.unwrap() == inp;
            let mut button: i32 = -1;
            for k in nim_table_order(w.ds_editing.keys().copied()) {
                if w.ds_editing[&k] == inp {
                    button = k;
                    break;
                }
            }
            let btn_text = if selected {
                "...".to_string()
            } else if button < 0 {
                "---".to_string()
            } else {
                controller_button_name(button)
            };
            if selected {
                igPushStyleColor_Vec4(ImGuiCol_Button as i32, w.hovered_col);
            }
            if igButton(&(btn_text + "##padds" + ds_input_str(inp)), btn_size) {
                w.ds_selection = Some(inp);
                w.selection = None;
            }
            if selected {
                igPopStyleColor(1);
            }
            igSameLine(0.0, -1.0);
            igText(&(ds_input_str(inp).to_ascii_uppercase() + " (DS)"));
        }
        igTextDisabled("X and Y count only in DS games, where they come");
        igTextDisabled("before the buttons above.");
    }

    igTextDisabled("Left stick acts as the D-pad; holding the right");
    igTextDisabled("trigger fast-forwards. These are not rebindable.");
}

pub fn reset_controller_widget(w: &mut ControllerWidget, cfg: &mut Config) {
    w.selection = None;
    w.ds_selection = None;
    w.rumble = cfg.gb_rumble;
    w.editing = HashMap::new();
    for (k, v) in cfg.controller_bindings.iter() {
        w.editing.insert(*k, *v);
    }
    w.ds_editing = cfg.nds_controller_bindings.clone();
}

pub fn apply_to_controller_widget(w: &mut ControllerWidget, cfg: &mut Config) {
    cfg.controller_bindings = HashMap::new();
    for (k, v) in w.editing.iter() {
        cfg.controller_bindings.insert(*k, *v);
    }
    cfg.nds_controller_bindings = w.ds_editing.clone();
    cfg.gb_rumble = w.rumble;
}

pub fn apply_controller_widget(w: &mut ControllerWidget, cfg: &mut Config) {
    apply_to_controller_widget(w, cfg);
    w.selection = None;
    w.ds_selection = None;
}
