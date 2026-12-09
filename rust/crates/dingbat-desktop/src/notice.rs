//! The app's modal notices (a sentence for the player, until OK) and the keys
//! every modal answers: Return for its default button, Escape to close or
//! cancel. Only the ImGui core here, no SDL or GL, so desktop_modal_test
//! drives it headless.
//!
//! The game never sees these keys (held_input.rs `modal_key_of`).
#![forbid(unsafe_code)]

use crate::held_input::*;
use crate::sys::imgui::*;
use crate::util::*;
pub use crate::held_input::ModalKey;
pub use crate::held_input::ModalKey::*;

/// Inside a BeginPopupModal: this frame's Escape or Return, as the modal
/// takes it (held_input.rs `modal_key_of`). Repeats are not presses, so a
/// held key closes one modal at most.
pub fn modal_key() -> ModalKey {
    modal_key_of(
        igIsWindowAppearing(),
        igIsKeyPressed_Bool(ImGuiKey_Escape, false),
        igIsKeyPressed_Bool(ImGuiKey_Enter, false) || igIsKeyPressed_Bool(ImGuiKey_KeypadEnter, false),
    )
}

/// A modal sentence for the user, until OK, Return, Escape or the X clears
/// `text`.
pub fn render_notice(popup: &str, text: &mut String, hint: &mut String) {
    if text.len() == 0 {
        // Cleared from outside (a battery write landed): ImGui keeps a popup
        // open until it is closed from inside it.
        if igIsPopupOpen_Str(popup, 0) && igBeginPopupModal(popup, None, ImGuiWindowFlags_AlwaysAutoResize as i32) {
            igCloseCurrentPopup();
            igEndPopup();
        }
        return;
    }
    if !igIsPopupOpen_Str(popup, 0) {
        igOpenPopup_Str(popup, 0);
    }
    let mut center = ImVec2 { x: 0.0, y: 0.0 };
    let vp = igGetMainViewport();
    if let Some(vp) = vp {
        let c = ImGuiViewport_GetCenter(vp);
        center = ImVec2 { x: c.x, y: c.y };
    }
    igSetNextWindowPos(center, ImGuiCond_Appearing as i32, ImVec2 { x: 0.5, y: 0.5 });
    igSetNextWindowSizeConstraints(
        ImVec2 { x: ui_px(380.0), y: 0.0 },
        ImVec2 { x: ui_px(560.0), y: ui_px(400.0) },
        None,
        std::ptr::null_mut(),
    );
    let mut stay_open = true;
    if igBeginPopupModal(popup, Some(&mut stay_open), ImGuiWindowFlags_AlwaysAutoResize as i32) {
        igPushTextWrapPos(0.0);
        igTextUnformatted(text);
        if hint.len() > 0 {
            igSpacing();
            // Through "%s", not as the format string: the hint carries core wording
            // built from the FILE's own bytes, and a '%' in there would read
            // arguments that were never pushed.
            igTextDisabled(hint);
        }
        igPopTextWrapPos();
        igSpacing();
        // OK is the only button: Return and Escape both mean it
        if igButton("OK", ImVec2 { x: ui_px(120.0), y: 0.0 }) || modal_key() != mkNone {
            *text = String::new();
            *hint = String::new();
            igCloseCurrentPopup();
        }
        igEndPopup();
    }
    if !stay_open {
        *text = String::new();
        *hint = String::new();
    }
}
