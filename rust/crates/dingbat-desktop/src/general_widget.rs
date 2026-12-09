//! Settings > General. Only an Advanced section for now, folded on every
//! open as the web's is, holding DS beta.
//!
//! PORT: `GeneralWidget.cfg` aliased the app's Config: the procs that used
//! it take `cfg` (DESKTOP_SPLIT.md rule 4). The widgets' shared proc names
//! (render, reset, apply_to, apply) carry the type as a suffix (PORTING.md,
//! overloads), so the app's glob import sees each once.
#![forbid(unsafe_code)]

use crate::sys::imgui::*;
use crate::util::*;
use dingbat_core::common::config::*;

#[derive(Clone, Debug, Default)]
pub struct GeneralWidget {
    pub ds_beta: bool,
    pub visible: bool,
}

pub fn new_general_widget(cfg: &mut Config) -> GeneralWidget {
    GeneralWidget::default()
}

pub fn render_general_widget(g: &mut GeneralWidget) {
    if igCollapsingHeader_TreeNodeFlags("Advanced", 0) {
        let _ = igCheckbox("DS beta", &mut g.ds_beta);
        igSameLine(0.0, -1.0);
        help_marker("Lets DS games load. An early, incomplete Nintendo DS core.");
        igTextDisabled("Takes effect on the next game opened.");
    }
}

pub fn reset_general_widget(g: &mut GeneralWidget, cfg: &mut Config) {
    g.ds_beta = cfg.ds_beta;
}

pub fn apply_to_general_widget(g: &mut GeneralWidget, cfg: &mut Config) {
    cfg.ds_beta = g.ds_beta;
}

pub fn apply_general_widget(g: &mut GeneralWidget, cfg: &mut Config) {
    apply_to_general_widget(g, cfg)
}
