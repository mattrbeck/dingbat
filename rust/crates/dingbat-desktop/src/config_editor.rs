//! The Settings window: the five tabs' widgets, Apply / Revert / OK, Reset
//! to Defaults, and the X's "Discard changes?".
//!
//! PORT: `ConfigEditor.cfg` and `.fe` aliased the app's Config and
//! FileExplorer, and `live_sync` reached back into the app: the host
//! (DESKTOP_SPLIT.md rules 4 and 5) hands all three over,
//! `ConfigEditorHost::parts()`. Procs that only touch the editor take it;
//! those that need the Config take it after the editor. `render` is
//! `render_config_editor` (the widgets' shared name, PORTING.md overloads).
#![forbid(unsafe_code)]

use crate::bios_selection::*;
use crate::controller_widget::*;
use crate::file_explorer::*;
use crate::general_widget::*;
use crate::keybindings_widget::*;
use crate::notice::*;
use crate::sys::imgui::*;
use crate::util::*;
use crate::video_widget::*;
use dingbat_core::common::config::*;
use dingbat_core::common::input::*;

#[derive(Clone, Default)]
pub struct ConfigEditor {
    pub bios: BiosSelection,
    pub video: VideoWidget,
    pub keybindings: KeybindingsWidget,
    pub controller: ControllerWidget,
    pub general: GeneralWidget,
    pub open: bool,
    prev_open: bool,
}

/// The app's side of the editor: the editor with the Config and the
/// FileExplorer it edits through, and `live_sync`, which pushes settings no
/// widget owns (color-correction uniform, master volume, the audio
/// niceties, frame size) into the live core.
pub trait ConfigEditorHost {
    fn parts(&mut self) -> (&mut ConfigEditor, &mut Config, &mut FileExplorer);
    /// Nim `ed.live_sync != nil`.
    fn has_live_sync(&self) -> bool {
        false
    }
    fn live_sync(&mut self) {}
}

pub fn new_config_editor(cfg: &mut Config, fe: &mut FileExplorer) -> ConfigEditor {
    ConfigEditor {
        bios: new_bios_selection(cfg, fe),
        video: new_video_widget(cfg),
        keybindings: new_keybindings_widget(cfg),
        controller: new_controller_widget(cfg),
        general: new_general_widget(cfg),
        open: false,
        prev_open: false,
    }
}

fn do_reset(ed: &mut ConfigEditor, cfg: &mut Config) {
    reset_bios_selection(&mut ed.bios, cfg);
    reset_video_widget(&mut ed.video, cfg);
    reset_keybindings_widget(&mut ed.keybindings, cfg);
    reset_controller_widget(&mut ed.controller, cfg);
    reset_general_widget(&mut ed.general, cfg);
}

fn do_apply(ed: &mut ConfigEditor, cfg: &mut Config) {
    apply_bios_selection(&mut ed.bios, cfg);
    apply_video_widget(&mut ed.video, cfg);
    apply_keybindings_widget(&mut ed.keybindings, cfg);
    apply_controller_widget(&mut ed.controller, cfg);
    apply_general_widget(&mut ed.general, cfg);
    save_config(cfg);
}

/// Apply would change the settings file: the X asks before dropping them.
pub fn has_unapplied_edits(ed: &mut ConfigEditor, cfg: &mut Config) -> bool {
    let mut pending = cfg.clone();
    apply_to_bios_selection(&mut ed.bios, &mut pending);
    apply_to_video_widget(&mut ed.video, &mut pending);
    apply_to_keybindings_widget(&mut ed.keybindings, &mut pending);
    apply_to_controller_widget(&mut ed.controller, &mut pending);
    apply_to_general_widget(&mut ed.general, &mut pending);
    !same_file(&pending, cfg)
}

fn end_captures(ed: &mut ConfigEditor) {
    ed.keybindings.selection = None;
    ed.controller.selection = None;
    ed.keybindings.ds_selection = None;
    ed.controller.ds_selection = None;
}

// Restore every setting to its default while keeping the user's data (file
// paths, recents, explorer directory, the runtime headless flag); the list of
// what is kept lives in reset_to_defaults, so a new setting resets too.
fn do_factory_reset(h: &mut dyn ConfigEditorHost) {
    let (ed, cfg, _fe) = h.parts();
    reset_to_defaults(cfg);
    do_reset(ed, cfg);
    do_apply(ed, cfg);
    if h.has_live_sync() {
        h.live_sync();
    }
}

/// A Keybindings capture takes key releases only while Settings is open and
/// its tab is on screen
pub fn capturing_keys(ed: &ConfigEditor) -> bool {
    ed.open && wants_input_keybindings_widget(&ed.keybindings)
}

pub fn capturing_buttons(ed: &ConfigEditor) -> bool {
    ed.open && wants_input_controller_widget(&ed.controller)
}

pub fn render_config_editor(h: &mut dyn ConfigEditorHost) {
    let (mut ed, mut cfg, mut fe) = h.parts();
    if ed.open && !ed.prev_open {
        do_reset(ed, cfg);
    }
    ed.prev_open = ed.open;
    // The DS's rows follow the DS beta box as it is ticked, before Apply
    let ds = ed.general.ds_beta;
    ed.keybindings.show_ds = ds;
    ed.controller.show_ds = ds;
    ed.bios.show_ds = ds;
    ed.video.show_ds = ds;

    // Only the tab bar below says a tab is on screen: closed, or collapsed
    // (igBegin false), none is, so no capture keeps taking keys.
    ed.keybindings.visible = false;
    ed.controller.visible = false;
    if !ed.open {
        return;
    }

    // Sized window, not AlwaysAutoResize: auto-resize re-fits on every tab switch
    // and cannot host the negative-sized footer child below. Height clamps to
    // the viewport so the pinned action row never falls off a small window.
    let work_h = igGetMainViewport().unwrap().WorkSize.y;
    igSetNextWindowPos(
        ImVec2 { x: ui_px(60.0), y: ui_px(28.0) },
        ImGuiCond_FirstUseEver as i32,
        ImVec2 { x: 0.0, y: 0.0 },
    );
    igSetNextWindowSize(
        ImVec2 { x: ui_px(560.0), y: ui_px(460.0).min(work_h - ui_px(56.0)) },
        ImGuiCond_FirstUseEver as i32,
    );
    let shown = igBegin("Settings", Some(&mut ed.open), 0);
    // The X: a capture in progress ends with it; edits Apply would save are
    // asked about first, and the window stays open until the answer.
    if !ed.open {
        end_captures(ed);
        if has_unapplied_edits(ed, cfg) {
            ed.open = true;
            igOpenPopup_Str("Discard changes?", 0);
        }
    }
    if shown {
        // The tab pane reserves room for the action row: a too-short window
        // scrolls the pane, never the buttons.
        let footer = igGetFrameHeightWithSpacing() + ui_px(10.0);
        let _ = igBeginChild_Str(
            "##settings_tabs",
            ImVec2 { x: 0.0, y: -footer },
            0 as ImGuiChildFlags,
            0 as ImGuiWindowFlags,
        );
        if igBeginTabBar("SettingsTabBar", 0) {
            ed.keybindings.visible = igBeginTabItem("Keybindings", None, 0);
            if ed.keybindings.visible {
                igBeginGroup();
                render_keybindings_widget(&mut ed.keybindings);
                igEndGroup();
                igEndTabItem();
            }

            ed.video.visible = igBeginTabItem("Video", None, 0);
            if ed.video.visible {
                igBeginGroup();
                render_video_widget(&mut ed.video);
                igEndGroup();
                igEndTabItem();
            }

            ed.controller.visible = igBeginTabItem("Controller", None, 0);
            if ed.controller.visible {
                igBeginGroup();
                render_controller_widget(&mut ed.controller);
                igEndGroup();
                igEndTabItem();
            }

            ed.bios.visible = igBeginTabItem("BIOS", None, 0);
            if ed.bios.visible {
                igBeginGroup();
                render_bios_selection(&mut ed.bios, fe, cfg);
                igEndGroup();
                igEndTabItem();
            }

            ed.general.visible = igBeginTabItem("General", None, 0);
            if ed.general.visible {
                igBeginGroup();
                render_general_widget(&mut ed.general);
                igEndGroup();
                igEndTabItem();
            }

            igEndTabBar();
        }
        igEndChild();

        igSeparator();

        if igButton("Apply", ImVec2 { x: 0.0, y: 0.0 }) {
            do_apply(ed, cfg);
        }
        igSameLine(0.0, -1.0);
        if igButton("Revert", ImVec2 { x: 0.0, y: 0.0 }) {
            do_reset(ed, cfg);
        }
        igSameLine(0.0, -1.0);
        if igButton("OK", ImVec2 { x: 0.0, y: 0.0 }) {
            do_apply(ed, cfg);
            ed.open = false;
        }
        igSameLine(0.0, -1.0);
        if igButton("Reset to Defaults", ImVec2 { x: 0.0, y: 0.0 }) {
            igOpenPopup_Str("Reset settings?", 0);
        }

        if igBeginPopupModal("Reset settings?", None, ImGuiWindowFlags_AlwaysAutoResize as i32) {
            igText("Restore all settings to their defaults?");
            igText("Your ROMs, saves, recents and BIOS paths are kept.");
            igSeparator();
            if igButton("Reset", ImVec2 { x: ui_px(120.0), y: 0.0 }) {
                do_factory_reset(h);
                // the hook may have moved things: take them afresh (rule 5)
                (ed, cfg, fe) = h.parts();
                igCloseCurrentPopup();
            }
            igSameLine(0.0, -1.0);
            // Escape cancels; Return does nothing here (Reset is not undoable)
            if igButton("Cancel", ImVec2 { x: ui_px(120.0), y: 0.0 }) || modal_key() == mkCancel {
                igCloseCurrentPopup();
            }
            igEndPopup();
        }
    }

    // Outside `shown`: the X of a collapsed window asks too
    if igBeginPopupModal("Discard changes?", None, ImGuiWindowFlags_AlwaysAutoResize as i32) {
        igText("These settings have not been applied.");
        igSeparator();
        if igButton("Apply", ImVec2 { x: ui_px(100.0), y: 0.0 }) {
            do_apply(ed, cfg);
            ed.open = false;
            igCloseCurrentPopup();
        }
        igSameLine(0.0, -1.0);
        if igButton("Discard", ImVec2 { x: ui_px(100.0), y: 0.0 }) {
            ed.open = false;
            igCloseCurrentPopup();
        }
        igSameLine(0.0, -1.0);
        // Escape cancels. Return does nothing: Apply and Discard each act on
        // edits the player may not have looked at.
        if igButton("Cancel", ImVec2 { x: ui_px(100.0), y: 0.0 }) || modal_key() == mkCancel {
            igCloseCurrentPopup();
        }
        igEndPopup();
    }

    igEnd();
}
