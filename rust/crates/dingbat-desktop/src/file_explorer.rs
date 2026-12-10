//! The Open ROM / BIOS file dialog.
//!
//! PORT: `FileExplorer.cfg` aliased the app's Config: the procs that used it
//! take `cfg` (DESKTOP_SPLIT.md rule 4). `render` is `render_file_explorer`
//! (the widgets' shared name, PORTING.md overloads). Nim's std/os path
//! procs are game_load's `nimos` ones.
#![forbid(unsafe_code)]

use crate::game_load::nimos::{join_path, normalize_path, parent_dir};
use crate::sys::imgui::*;
use crate::util::*;
use dingbat_core::common::config::*;

#[derive(Clone, Debug, Default)]
struct FileEntry {
    name: String,
    is_file: bool,
    extension: String,
    hidden: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FileExplorer {
    entries: Vec<FileEntry>,
    selected_idx: isize,
    show_hidden: bool,
    pub open: bool,
}

fn gather_entries(fe: &mut FileExplorer, cfg: &mut Config) {
    fe.entries.clear();
    // PORT: walkDir yields nothing for a missing directory and the Nim drops
    // any error; read_dir's errors are dropped the same way.
    if let Ok(rd) = std::fs::read_dir(&cfg.explorer_dir) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().into_owned();
            // walkDir's pcFile: a regular file, not a link to one
            let is_file = ent.file_type().map(|t| t.is_file()).unwrap_or(false);
            let dot_pos = name.rfind('.').map_or(-1, |p| p as isize);
            let ext = if dot_pos > 0 && dot_pos < name.len() as isize - 1 {
                name[dot_pos as usize + 1..].to_string()
            } else {
                "".to_string()
            };
            let hidden = name.starts_with('.');
            fe.entries.push(FileEntry { name, is_file, extension: ext, hidden });
        }
    }
    fe.entries.push(FileEntry { name: "..".to_string(), is_file: false, extension: "".to_string(), hidden: false });
    fe.entries.sort_by(|a, b| {
        if a.is_file && !b.is_file {
            std::cmp::Ordering::Greater
        } else if !a.is_file && b.is_file {
            std::cmp::Ordering::Less
        } else {
            a.name.as_bytes().cmp(b.name.as_bytes())
        }
    });
}

pub fn new_file_explorer(cfg: &mut Config) -> FileExplorer {
    let mut result = FileExplorer { selected_idx: -1, ..Default::default() };
    gather_entries(&mut result, cfg);
    result
}

pub fn close(fe: &mut FileExplorer) {
    fe.open = false;
    igCloseCurrentPopup();
}

/// Directories always; files only with one of `extensions` (any, if none).
fn shown(entry: &FileEntry, extensions: &[&str]) -> bool {
    if !entry.is_file || extensions.len() == 0 {
        return true;
    }
    extensions.contains(&entry.extension.as_str())
}

pub fn render_file_explorer(
    fe: &mut FileExplorer,
    cfg: &mut Config,
    name: &str,
    open_popup: bool,
    extensions: &[&str],
    handler: &mut dyn FnMut(&str),
) {
    if open_popup {
        fe.open = true;
        // Each dialog starts with nothing selected: the ROM and BIOS dialogs
        // share this explorer, and a selection left by one (the BIOS image) is
        // a row the other hides but Open would still load.
        fe.selected_idx = -1;
        igOpenPopup_Str(name, 0);
    }

    let mut center = ImVec2 { x: 0.0, y: 0.0 };
    let vp = igGetMainViewport();
    if let Some(vp) = vp {
        let c = ImGuiViewport_GetCenter(vp);
        center = ImVec2 { x: c.x, y: c.y };
    }
    igSetNextWindowPos(center, ImGuiCond_Appearing as i32, ImVec2 { x: 0.5f32, y: 0.5f32 });

    if igBeginPopupModal(name, None, ImGuiWindowFlags_AlwaysAutoResize as i32) {
        let sep = if cfg!(windows) { "\\" } else { "/" };
        let parts: Vec<String> = cfg.explorer_dir.split(sep).map(|s| s.to_string()).collect();
        let mut parts_clean: Vec<String> = vec![];
        for p in &parts {
            if p.len() > 0 {
                parts_clean.push(p.clone());
            }
        }

        let mut first = true;
        let mut so_far = "".to_string();
        for (idx, part) in parts_clean.iter().enumerate() {
            if !first {
                igSameLine(0.0, -1.0);
            }
            first = false;
            #[cfg(windows)]
            {
                so_far = if idx == 0 { part.clone() } else { so_far.clone() + sep + part };
            }
            #[cfg(not(windows))]
            {
                so_far = "/".to_string() + &parts_clean[0..=idx].join("/");
            }
            let target = so_far.clone();
            if igButton(part, ImVec2 { x: 0.0, y: 0.0 }) {
                cfg.explorer_dir = normalize_path(&target);
                cfg.save_config();
                gather_entries(fe, cfg);
                fe.selected_idx = -1;
            }
        }

        let mut disp_size = ImVec2 { x: 800.0, y: 600.0 };
        let vp2 = igGetMainViewport();
        if let Some(vp2) = vp2 {
            disp_size = vp2.Size;
        }
        let width = (disp_size.x - ui_px(40.0)).min(ui_px(600.0));
        let height = (disp_size.y - ui_px(40.0)).min(16f32 * igGetTextLineHeightWithSpacing());

        let mut navigate_to = "".to_string();
        if igBeginListBox("##files", ImVec2 { x: width, y: height }) {
            for idx in 0..fe.entries.len() {
                let entry = fe.entries[idx].clone();
                if entry.hidden && !fe.show_hidden {
                    continue;
                }
                if !shown(&entry, extensions) {
                    continue;
                }
                let is_selected = idx as isize == fe.selected_idx;
                let label = if entry.is_file {
                    "[F] ".to_string() + &entry.name
                } else {
                    "[D] ".to_string() + &entry.name + "/"
                };
                if igSelectable_Bool(
                    &label,
                    is_selected,
                    ImGuiSelectableFlags_AllowDoubleClick as i32,
                    ImVec2 { x: 0.0, y: 0.0 },
                ) {
                    if entry.is_file {
                        fe.selected_idx = idx as isize;
                        if igIsMouseDoubleClicked_Nil(0) {
                            let path = join_path(&cfg.explorer_dir, &entry.name);
                            handler(&path);
                            close(fe);
                        }
                    } else if igIsMouseDoubleClicked_Nil(0) {
                        navigate_to = if entry.name == ".." {
                            parent_dir(&cfg.explorer_dir)
                        } else {
                            join_path(&cfg.explorer_dir, &entry.name)
                        };
                    }
                }
                if is_selected {
                    igSetItemDefaultFocus();
                }
            }
            igEndListBox();
        }
        if navigate_to.len() > 0 {
            cfg.explorer_dir = normalize_path(&navigate_to);
            cfg.save_config();
            gather_entries(fe, cfg);
            fe.selected_idx = -1;
        }

        igBeginGroup();
        if igButton("Open", ImVec2 { x: 0.0, y: 0.0 }) {
            if fe.selected_idx >= 0
                && fe.selected_idx < fe.entries.len() as isize
                && fe.entries[fe.selected_idx as usize].is_file
                && shown(&fe.entries[fe.selected_idx as usize], extensions)
            {
                let path = join_path(&cfg.explorer_dir, &fe.entries[fe.selected_idx as usize].name);
                handler(&path);
                close(fe);
            }
        }
        igSameLine(0.0, -1.0);
        if igButton("Cancel", ImVec2 { x: 0.0, y: 0.0 }) {
            close(fe);
        }
        igSameLine(0.0, ui_px(10.0));
        let _ = igCheckbox("Show hidden files?", &mut fe.show_hidden);
        igEndGroup();

        igEndPopup();
    }
}
