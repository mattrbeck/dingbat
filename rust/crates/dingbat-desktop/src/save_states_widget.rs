//! ImGui "Save States" window: a 3x3 grid of slots; slot 0 is the Quick slot
//! shared with the Quick Save / Quick Load hotkeys. Owns no core state and does
//! no file or GL work: the app fills slots via `set_slot`, refreshes through
//! `on_open`, and saves/loads in the callbacks.
//!
//! PORT: the four callbacks are the host's (DESKTOP_SPLIT.md rule 5):
//! `render` takes `h: &mut dyn SaveStatesHost` and is
//! `render_save_states_widget` (the widgets' shared name, PORTING.md
//! overloads).
#![forbid(unsafe_code)]

use crate::sys::imgui::*;
use crate::util::*;

pub const NUM_SLOTS: isize = 9;

#[derive(Clone, Debug, Default)]
pub struct StateSlot {
    pub used: bool,
    pub label: String, // timestamp text, or "" when empty
    pub tex: u64,      // its ImTextureID (presenter.ui_texture; 0 = none)
    pub w: f32,        // thumbnail display size in pixels
    pub h: f32,
}

#[derive(Clone, Debug, Default)]
pub struct SaveStatesWidget {
    pub window: bool,
    pub selected: isize,
    pub have_rom: bool,
    pub notice: String,       // last Save/Load failure, shown under the grid
    pub load_blocked: String, // why Load is off (a link is up), "" = allowed
    pub slots: [StateSlot; NUM_SLOTS as usize],
    was_open: bool,
}

/// The app's side of the widget: the widget and its four hooks
/// (`on_open` (re)populates slots + textures).
pub trait SaveStatesHost {
    fn w(&mut self) -> &mut SaveStatesWidget;
    /// Nim `w.on_open != nil`, and so on for each hook.
    fn has_on_open(&self) -> bool {
        false
    }
    fn on_open(&mut self) {}
    fn has_on_save(&self) -> bool {
        false
    }
    fn on_save(&mut self, slot: isize) {}
    fn has_on_load(&self) -> bool {
        false
    }
    fn on_load(&mut self, slot: isize) {}
    fn has_on_delete(&self) -> bool {
        false
    }
    fn on_delete(&mut self, slot: isize) {}
}

pub fn new_save_states_widget() -> SaveStatesWidget {
    SaveStatesWidget { window: false, selected: 0, ..Default::default() }
}

pub fn set_slot(w: &mut SaveStatesWidget, i: isize, used: bool, label: &str, tex: u64, tw: f32, th: f32) {
    if !(0..NUM_SLOTS).contains(&i) {
        return;
    }
    w.slots[i as usize] = StateSlot { used, label: label.to_string(), tex, w: tw, h: th };
}

/// Re-run on_open on the next render, before any Save/Load/Delete can act
/// on the grid, and drop the notice under it; call after a state file
/// changes outside the widget (Quick Save while the window is open) and
/// when another game loads (its slots are other files, and the notice was
/// about the last game's).
pub fn mark_stale(w: &mut SaveStatesWidget) {
    w.was_open = false;
    w.notice = "".to_string();
}

fn dim() -> ImVec4 {
    ImVec4 { x: 0.6, y: 0.6, z: 0.6, w: 1.0 }
}
fn sel_col() -> ImVec4 {
    ImVec4 { x: 0.26, y: 0.59, z: 0.98, w: 1.0 }
}
// Near-black surround for unselected thumbnails; the default Col_Button blue
// read as a selection ring around every cell.
fn thumb_bg() -> ImVec4 {
    ImVec4 { x: 0.09, y: 0.10, z: 0.12, w: 1.0 }
}

pub fn calc_text_size(text: &str) -> ImVec2 {
    let s = igCalcTextSize(text, false, -1.0f32);
    ImVec2 { x: s.x, y: s.y }
}

/// Truncate with a trailing ".." to fit `avail` px. Captions are ASCII
/// timestamps, so byte truncation is safe.
fn fit_caption(text: &str, avail: f32) -> String {
    if calc_text_size(text).x <= avail {
        return text.to_string();
    }
    let mut result = text.as_bytes().to_vec();
    while result.len() > 1 {
        result.truncate(result.len() - 1);
        let test = String::from_utf8_lossy(&result).into_owned() + "..";
        if calc_text_size(&test).x <= avail {
            return test;
        }
    }
    "".to_string()
}

pub fn render_save_states_widget(h: &mut dyn SaveStatesHost) {
    if !h.w().window {
        h.w().was_open = false;
        return;
    }
    if !h.w().was_open {
        h.w().was_open = true;
        if h.has_on_open() {
            h.on_open();
        }
    }

    // Tall enough for three rows plus the action row (~500px) but clamped to
    // the viewport, so the pinned action row never falls off the app window.
    // Position is pinned too: imgui's cascading default y=60 pushed even a
    // height-clamped window past the bottom edge.
    let work_h = igGetMainViewport().unwrap().WorkSize.y;
    igSetNextWindowPos(
        ImVec2 { x: ui_px(60.0), y: ui_px(28.0) },
        ImGuiCond_FirstUseEver as i32,
        ImVec2 { x: 0.0, y: 0.0 },
    );
    // Width 470: 3 x 136px cells + 2 x 10 spacing + padding + room for the grid
    // child's scrollbar, which otherwise eats the third column's captions.
    igSetNextWindowSize(
        ImVec2 { x: ui_px(470.0), y: ui_px(500.0).min(work_h - ui_px(56.0)) },
        ImGuiCond_FirstUseEver as i32,
    );
    if igBegin("Save States", Some(&mut h.w().window), 0) {
        if !h.w().have_rom {
            igTextUnformatted("Load a game to use save states.");
        } else {
            igTextUnformatted("Click a slot, then Save or Load.");
            igTextColored(dim(), "Slot 1 is the Quick slot (Quick Save / Quick Load).");
            igSeparator();

            // The grid child reserves room for the action row: a too-small window
            // scrolls the grid, never the buttons.
            let footer = igGetFrameHeightWithSpacing() + ui_px(10.0);
            let _ =
                igBeginChild_Str("##slots", ImVec2 { x: 0.0, y: -footer }, 0 as ImGuiChildFlags, 0 as ImGuiWindowFlags);
            // Every cell is the same fixed-size button, thumbnail or not (sizing to
            // the thumbnail misaligned the rows). Thumbnails are letterboxed inside
            // it; the inset leaves a ring of button color so the selected state
            // still reads.
            let cell_w = ui_px(136.0);
            let cell_h = ui_px(90.0); // 3:2 like the GBA screen; GB (10:9) letterboxes
            let thumb_inset = ui_px(3.0);
            for i in 0..NUM_SLOTS {
                igPushID_Int(i as i32);
                let w = h.w();
                let selected = i == w.selected;
                let has_thumb = w.slots[i as usize].used && w.slots[i as usize].tex != 0;
                if selected {
                    igPushStyleColor_Vec4(ImGuiCol_Button as i32, sel_col());
                } else if has_thumb {
                    igPushStyleColor_Vec4(ImGuiCol_Button as i32, thumb_bg());
                }
                igBeginGroup();
                let cell_x = igGetCursorPosX();
                let slot = w.slots[i as usize].clone();
                let mut clicked = false;
                if has_thumb {
                    clicked = igButton("##thumb", ImVec2 { x: cell_w, y: cell_h });
                    let rmin = igGetItemRectMin();
                    let rmax = igGetItemRectMax();
                    let fit_w = cell_w - thumb_inset * 2.0;
                    let fit_h = cell_h - thumb_inset * 2.0;
                    let scale = (fit_w / slot.w.max(1.0f32)).min(fit_h / slot.h.max(1.0f32));
                    let dw = slot.w * scale;
                    let dh = slot.h * scale;
                    let x0 = (rmin.x + rmax.x - dw) * 0.5f32;
                    let y0 = (rmin.y + rmax.y - dh) * 0.5f32;
                    let tref = tex_ref(slot.tex as ImTextureID);
                    ImDrawList_AddImage(
                        igGetWindowDrawList(),
                        tref,
                        ImVec2 { x: x0, y: y0 },
                        ImVec2 { x: x0 + dw, y: y0 + dh },
                        ImVec2 { x: 0.0, y: 0.0 },
                        ImVec2 { x: 1.0, y: 1.0 },
                        0xFFFFFFFFu32,
                    );
                } else if slot.used {
                    // State file with no embedded thumbnail (older format).
                    clicked = igButton("No preview", ImVec2 { x: cell_w, y: cell_h });
                } else {
                    clicked = igButton("Empty", ImVec2 { x: cell_w, y: cell_h });
                }
                // One caption line per slot, right-aligned to the cell edge. It must
                // never exceed cell_w (that widens the group and misaligns the
                // columns), so the timestamp truncates to the space the tag leaves.
                let tag = (i + 1).to_string() + (if i == 0 { " · Quick" } else { "" });
                igTextColored(dim(), &tag);
                igSameLine(0.0, 0.0);
                let avail = cell_x + cell_w - igGetCursorPosX() - ui_px(8.0);
                let cap = fit_caption(if slot.label.len() > 0 { &slot.label } else { "empty" }, avail);
                igSetCursorPosX(cell_x + cell_w - calc_text_size(&cap).x);
                if slot.label.len() > 0 {
                    igTextUnformatted(&cap);
                } else {
                    igTextColored(dim(), &cap);
                }
                igEndGroup();
                if selected || has_thumb {
                    igPopStyleColor(1);
                }
                if clicked {
                    h.w().selected = i;
                }
                igPopID();
                if i % 3 != 2 {
                    igSameLine(0.0, ui_px(10.0));
                }
            }
            igEndChild();

            igSeparator();
            let sel_i = h.w().selected as usize;
            let sel = h.w().slots[sel_i].clone();
            let btn_w = ui_px(90.0);
            let gap = ui_px(10.0);
            if !sel.used {
                igBeginDisabled(true);
            }
            if igButton("Delete", ImVec2 { x: btn_w, y: 0.0 }) {
                if h.has_on_delete() {
                    let s = h.w().selected;
                    h.on_delete(s);
                }
                if h.has_on_open() {
                    h.on_open();
                }
            }
            if !sel.used {
                igEndDisabled();
            }
            // Right-aligned from the window width, not igGetContentRegionAvail,
            // whose return signature differs across imguin versions.
            let pad = ui_px(8.0);
            igSameLine(0.0, 0.0);
            igSetCursorPosX(igGetCursorPosX().max(igGetWindowWidth() - (btn_w * 2.0 + gap + pad)));
            if igButton("Save", ImVec2 { x: btn_w, y: 0.0 }) {
                h.w().notice = "".to_string();
                if h.has_on_save() {
                    let s = h.w().selected;
                    h.on_save(s);
                }
                if h.has_on_open() {
                    h.on_open();
                }
            }
            igSameLine(0.0, gap);
            let no_load = !sel.used || h.w().load_blocked.len() > 0;
            if no_load {
                igBeginDisabled(true);
            }
            if igButton("Load", ImVec2 { x: btn_w, y: 0.0 }) {
                h.w().notice = "".to_string();
                if h.has_on_load() {
                    let s = h.w().selected;
                    h.on_load(s);
                }
            }
            if no_load {
                igEndDisabled();
            }
            if h.w().load_blocked.len() > 0 {
                let t = h.w().load_blocked.clone();
                igTextColored(dim(), &t);
            }
            if h.w().notice.len() > 0 {
                let t = h.w().notice.clone();
                igTextColored(ImVec4 { x: 1.0, y: 0.45, z: 0.42, w: 1.0 }, &t);
            }
        }
    }
    igEnd();
}
