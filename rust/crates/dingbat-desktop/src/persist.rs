//! Port of src/dingbat/frontend/persist.nim.
//!
//! The desktop's windowless decisions about a game's files (headless in
//! tests/desktop_persist_test.nim): the battery-write failure notice, the
//! state-save failure text, and slot file names. dingbat.nim draws and does
//! the file work.
#![forbid(unsafe_code)]

use crate::game_load::nimos::{extract_filename, file_exists, join_path};

/// The "save file can't be written" modal: one per run of failures
/// (`save_error_new` flags the first), gone on dismiss or when a write
/// lands.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct BatteryNotice {
    pub text: String, // what the modal says; "" = nothing to show
    pub hint: String, // the OS's wording, shown smaller
}

pub fn battery_notice_sentence(path: &str) -> String {
    String::from(
        "dingbat can't write this game's save file, so progress saved in the \
         game is not being kept. Check that the folder is writable and the disk \
         has room; it keeps retrying.\n\n",
    ) + path
}

/// Once per loop iteration with the running core's save path, `save_error`
/// and `save_error_new` (consumed here). No core: pass "" for `err`.
pub fn poll(n: &mut BatteryNotice, path: &str, err: &str, fresh: &mut bool) {
    if err.len() == 0 {
        n.text = String::new(); // a write landed, or another game is running
        n.hint = String::new();
    } else if *fresh {
        *fresh = false;
        n.text = battery_notice_sentence(path);
        n.hint = err.to_string();
    }
}

/// The player's OK: not shown again until a write succeeds and then fails.
pub fn dismiss(n: &mut BatteryNotice) {
    n.text = String::new();
    n.hint = String::new();
}

// A state write goes to a temp file and is renamed over the slot only once
// it is whole, so a failed one (full disk, unwritable folder) changed nothing.
pub const QUICK_SAVE_FAILED: &str = "Quick Save didn't work, so nothing was changed: the Quick slot still \
     holds what it held before.";
pub const SLOT_SAVE_FAILED: &str = "Saving didn't work; that slot still holds what it held before.";

// ──────────────────────────── Save-state slot files ────────────────────────────
//
// A slot file is named by the ROM's file name and identity (a hash of the
// whole ROM: `state_rom_identity`), so two games sharing a file name keep
// separate slots. Older names (file name alone; for GBA, file name plus
// `state_prior_rom_identity`, a hash of the first 1 MB) are still read when
// the slot has no file of its own and the state names this cart; never
// written.

/// `<rom file name>-<identity, 8 hex digits>[.slotN].state`; slot 0 is the
/// Quick slot.
pub fn state_file_name(rom_path: &str, identity: u32, slot: isize) -> String {
    let mut result = extract_filename(rom_path) + "-" + &format!("{:08X}", identity);
    if slot != 0 {
        result.push_str(&format!(".slot{}", slot));
    }
    result.push_str(".state");
    result
}

/// What builds before the identity names called the slot.
pub fn legacy_state_file_name(rom_path: &str, slot: isize) -> String {
    let mut result = extract_filename(rom_path);
    if slot != 0 {
        result.push_str(&format!(".slot{}", slot));
    }
    result.push_str(".state");
    result
}

// PORT: `ours` cannot raise; a caller whose check fails returns false (Nim's
// `except CatchableError: false` covered both the read and `ours`).
fn legacy_state_is_ours(path: &str, ours: &mut dyn FnMut(&[u8]) -> bool) -> bool {
    if !file_exists(path) {
        return false;
    }
    match std::fs::read(path) {
        Ok(data) => ours(&data),
        Err(_) => false,
    }
}

/// An older build's names for the slot, newest first.
fn older_state_files(dir: &str, rom_path: &str, identity: u32, prior: u32, slot: isize) -> Vec<String> {
    let mut result = Vec::new();
    if prior != identity {
        result.push(join_path(dir, &state_file_name(rom_path, prior, slot)));
    }
    result.push(join_path(dir, &legacy_state_file_name(rom_path, slot)));
    result
}

/// The file a slot shows and loads: its own, else an older build's file
/// that names this cart (`ours`), else its own name (not there). `prior`
/// is the identity the previous names used (`state_prior_rom_identity`).
// PORT: Nim's default `prior = identity` is passed by every caller.
pub fn state_read_path(
    dir: &str,
    rom_path: &str,
    identity: u32,
    slot: isize,
    ours: &mut dyn FnMut(&[u8]) -> bool,
    prior: u32,
) -> String {
    let result = join_path(dir, &state_file_name(rom_path, identity, slot));
    if file_exists(&result) {
        return result;
    }
    for old in older_state_files(dir, rom_path, identity, prior, slot) {
        if legacy_state_is_ours(&old, ours) {
            return old;
        }
    }
    result
}

/// Every file Delete must remove so the slot shows empty: its own and any
/// older build's for this cart. Never another game's.
pub fn state_delete_paths(
    dir: &str,
    rom_path: &str,
    identity: u32,
    slot: isize,
    ours: &mut dyn FnMut(&[u8]) -> bool,
    prior: u32,
) -> Vec<String> {
    let mut result = Vec::new();
    let own = join_path(dir, &state_file_name(rom_path, identity, slot));
    if file_exists(&own) {
        result.push(own);
    }
    for old in older_state_files(dir, rom_path, identity, prior, slot) {
        if legacy_state_is_ours(&old, ours) {
            result.push(old);
        }
    }
    result
}
