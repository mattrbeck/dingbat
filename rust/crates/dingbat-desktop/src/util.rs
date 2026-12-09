#![forbid(unsafe_code)]

use crate::sys::imgui::*;
use std::cell::Cell;

thread_local! {
    /// The menus' and windows' scale: the display's content scale where SDL
    /// sizes windows in pixels (Windows at 125% or 150%, X11 with Xft.dpi),
    /// 1 on a Mac, whose pixel density covers it. The app sets it
    /// (apply_ui_scale); ImGui's own sizes and font follow from the style.
    static UI_SCALE: Cell<f32> = const { Cell::new(1.0f32) };
}

// PORT: the Nim's module `var ui_scale*` (DESKTOP_SPLIT.md rule 2).
pub fn ui_scale() -> f32 {
    UI_SCALE.with(|c| c.get())
}

pub fn set_ui_scale(v: f32) {
    UI_SCALE.with(|c| c.set(v))
}

/// A size the UI code spells in pixels at 100%, at the current scale.
pub fn ui_px(v: f32) -> f32 {
    v * ui_scale()
}

pub fn help_marker(desc: &str) {
    igTextDisabled("(?)");
    if igIsItemHovered(0) {
        if igBeginTooltip() {
            igPushTextWrapPos(igGetFontSize() * 35.0f32);
            igTextUnformatted(desc);
            igPopTextWrapPos();
            igEndTooltip();
        }
    }
}

/// hashes.nim `hashWangYi1`: what Nim 2 hashes an integer key with.
fn hash_wang_yi1(x: u64) -> u64 {
    const P0: u64 = 0xa0761d6478bd642f;
    const P1: u64 = 0xe7037ed1a0b428db;
    const P58: u64 = 0xeb44accab455d165 ^ 8;
    fn hi_xor_lo(a: u64, b: u64) -> u64 {
        let r = (a as u128) * (b as u128);
        ((r >> 64) as u64) ^ (r as u64)
    }
    hi_xor_lo(hi_xor_lo(P0, x ^ P1), P58)
}

/// The order a Nim `Table[cint, T]` built by `initTable` visits these keys
/// in (`pairs`): by hash slot. The widgets take the first key bound to an
/// input, and the default pad mapping binds two buttons to A and two to B,
/// so which one shows depends on this order.
// PORT: Config's tables are HashMaps (random order); this keeps the Nim's
// choice. Probing collisions are placed in ascending key order, where the
// Nim's depend on insertion order.
pub fn nim_table_order(keys: impl Iterator<Item = i32>) -> Vec<i32> {
    let mut ks: Vec<i32> = keys.collect();
    ks.sort();
    // initTable(): slotsNeeded(defaultInitialSize = 32) slots, grown as
    // mustRehash says
    let mut cap = 64usize;
    while cap < ks.len() + ks.len() / 2 || cap - ks.len() < 4 {
        cap *= 2;
    }
    let mut slots: Vec<Option<i32>> = vec![None; cap];
    for k in ks {
        let mut hc = hash_wang_yi1(k as i64 as u64);
        if hc == 0 {
            hc = 314159265; // hashcommon's genHashImpl: 0 marks an empty slot
        }
        let mut h = (hc as usize) & (cap - 1);
        while slots[h].is_some() {
            h = (h + 1) & (cap - 1);
        }
        slots[h] = Some(k);
    }
    slots.into_iter().flatten().collect()
}
