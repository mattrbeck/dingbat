//! Port of src/dingbat/frontend/game_lock.nim.
//!
//! Which dingbat window owns a game's files. Two windows on one ROM would
//! each rewrite the whole `.sav` over the other's progress and share the
//! state slots and cheats, so a second window on a game is refused.
//!
//! A window holds two OS advisory locks (flock / LockFileEx) on files under
//! `config_dir/locks`, not next to the ROM (its folder may be read-only):
//!
//! * battery and cheat files: keyed like `<rom>.sav` / `<rom>.cht` (ROM
//!   folder, symlinks resolved, plus name minus extension). A zip's ROM sits
//!   in a cache folder keyed by the zip's real path, so a zip opened twice
//!   is covered too;
//! * save-state slots: `<rom file name>-<identity>` (persist.nim), shared by
//!   every folder's copy of a game under the same file name.
//!
//! The OS drops a lock when its process ends, so a crash never leaves a game
//! unopenable. No SDL: tests/desktop_persist_test.nim runs two "windows" in
//! one process, since two open file descriptions conflict under both flock
//! and LockFileEx.
#![forbid(unsafe_code)]

use crate::game_load::nimos::{
    absolute_path, change_file_ext, expand_filename, extract_filename, join_path, parent_dir,
};
use crate::persist::state_file_name;
use dingbat_core::nim_enum;
use std::fs::{File, OpenOptions, TryLockError};

/// One lock. `key` names what it covers ("" = nothing); `held` is false
/// for a claim that reuses the window's own lock (a Reset) or that went
/// ahead without one (the lock file could not be made).
// PORT: the Nim's fd / Handle is the open `File` (std's `try_lock` is flock
// LOCK_EX|LOCK_NB on Unix and LockFileEx EXCLUSIVE|FAIL_IMMEDIATELY on
// Windows; std opens O_CLOEXEC / not inheritable, so a child process never
// keeps the lock alive after dingbat ends). Not Clone: dropping a
// FileLock closes the file, which lets go of the lock (Nim kept an
// overwritten or forgotten fd open until the process ended).
#[derive(Default, Debug)]
pub struct FileLock {
    pub key: String,
    pub held: bool,
    file: Option<File>,
}

nim_enum! {
    pub enum LockResult {
        lrTaken,  // this window has it now
        lrBusy,   // another process has it
        lrNoLock, // the lock file could not be made or opened: go ahead unlocked
    }
}
pub use LockResult::*;

/// What a window holds for its running game, or what `load_rom` has
/// claimed for the game it is loading.
#[derive(Default, Debug)]
pub struct GameLock {
    pub files: FileLock,  // `.sav` and `.cht`
    pub states: FileLock, // the save-state slots
}

nim_enum! {
    pub enum Refusal { rfNone, rfFiles, rfStates }
}
pub use Refusal::*;

/// A lock file's name: stable across builds (two versions of dingbat may run
/// at once), unlike `hashes.hash`.
fn fnv1a64(s: &str) -> u64 {
    let mut result = 0xcbf29ce484222325u64;
    for &c in s.as_bytes() {
        result = (result ^ c as u64) * 0x100000001b3u64;
    }
    result
}

/// macOS and Windows file systems ignore case by default: `Pokemon.gba`
/// and `pokemon.gba` are one file there, and one `.sav`.
fn fold(key: String) -> String {
    if cfg!(any(windows, target_os = "macos")) { key.to_ascii_lowercase() } else { key }
}

fn canonical_dir(path: &str) -> String {
    let dir = parent_dir(&absolute_path(path));
    match expand_filename(&dir) {
        Ok(d) => d,
        Err(_) => dir,
    }
}

/// What `<rom>.sav` and `<rom>.cht` are named from: the folder (symlinks
/// resolved) and the file name minus extension. `Tetris.gb` and
/// `Tetris.gbc` side by side share it, as they share `Tetris.sav`.
pub fn files_key(rom_path: &str) -> String {
    fold(join_path(&canonical_dir(rom_path), &change_file_ext(&extract_filename(rom_path), "")))
}

/// What the save-state slots are named from (persist.nim `state_file_name`):
/// every slot of a game under that file name, in whatever folder.
pub fn states_key(rom_path: &str, identity: u32) -> String {
    fold(state_file_name(rom_path, identity, 0))
}

pub fn lock_path(lock_dir: &str, kind: &str, key: &str) -> String {
    join_path(lock_dir, &format!("{}-{:016x}.lock", kind, fnv1a64(key)))
}

/// Closing the handle drops the lock. The file stays: removing it would let
/// a process that had it open lock an unlinked file while a third locks a
/// new one under the same name.
pub fn release(l: &mut FileLock) {
    // PORT: replacing `l` drops its File, which closes it (Nim: close(fd)).
    *l = FileLock::default();
}

/// Takes the lock in the file at `path` for `key`, without waiting.
pub fn try_lock(path: &str, key: &str, l: &mut FileLock) -> LockResult {
    *l = FileLock { key: key.to_string(), ..Default::default() };
    if std::fs::create_dir_all(parent_dir(path)).is_err() {
        return lrNoLock;
    }
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o644);
    }
    let f = match opts.open(path) {
        Ok(f) => f,
        Err(_) => return lrNoLock,
    };
    match f.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return lrBusy,
        Err(TryLockError::Error(_)) => return lrNoLock,
    }
    l.file = Some(f);
    l.held = true;
    lrTaken
}

/// The window's own lock is reused (a Reset, or the same file under another
/// spelling); otherwise take it. False only when another window has it.
fn claim(held: &FileLock, lock_dir: &str, kind: &str, key: &str, c: &mut FileLock) -> bool {
    if held.key.len() > 0 && held.key == key {
        *c = FileLock { key: key.to_string(), ..Default::default() };
        return true;
    }
    let r = try_lock(&lock_path(lock_dir, kind, key), key, c);
    if r == lrNoLock {
        eprintln!("Couldn't lock {} for {}; opening it anyway", kind, key);
    }
    r != lrBusy
}

/// Before the new core reads `<rom>.sav`: false when another window has
/// this game's battery and cheat files.
pub fn claim_files(held: &GameLock, lock_dir: &str, rom_path: &str, c: &mut GameLock) -> bool {
    claim(&held.files, lock_dir, "files", &files_key(rom_path), &mut c.files)
}

/// Once the new core has said what cart it is: false when another window
/// has a copy of this game under the same file name.
pub fn claim_states(held: &GameLock, lock_dir: &str, rom_path: &str, identity: u32, c: &mut GameLock) -> bool {
    claim(&held.states, lock_dir, "states", &states_key(rom_path, identity), &mut c.states)
}

/// The load was refused or failed: let go of what it took (never the
/// window's own locks, which a claim only reuses).
pub fn abandon(c: &mut GameLock) {
    release(&mut c.files);
    release(&mut c.states);
}

fn commit_one(held: &mut FileLock, c: &mut FileLock) {
    if !c.held && c.key.len() > 0 && c.key == held.key {
        *c = FileLock::default(); // reused: the window keeps its own
    } else {
        release(held);
        *held = core::mem::take(c);
    }
}

/// The new game is running: its locks replace the old game's, and the old
/// game's are released only now.
pub fn commit(held: &mut GameLock, c: &mut GameLock) {
    commit_one(&mut held.files, &mut c.files);
    commit_one(&mut held.states, &mut c.states);
}

// What the Link Cable window and a refused load say about pairing two
// windows on one computer.
pub const LINK_SAME_MACHINE_HINT: &str = "To link two windows on this computer, open a different game in each \
     (Ruby and Sapphire, say) or a copy of the ROM file under another name.";

/// The load notice for a refused game (the text, the hint below it).
pub fn refusal_notice(why: Refusal, name: &str, rom_name: &str) -> (String, String) {
    match why {
        rfNone => (String::new(), String::new()),
        rfFiles => (
            format!("{name} is already open in another dingbat window."),
            format!("Both windows would write {}, each ", change_file_ext(rom_name, ".sav"))
                + "over the other's progress. "
                + LINK_SAME_MACHINE_HINT,
        ),
        rfStates => (
            format!("A copy of {name} is already open in another dingbat window."),
            format!("Both copies are called {rom_name}, so they would share save states. ")
                + "Rename this copy, or link with a different game in each window "
                + "(Ruby and Sapphire, say).",
        ),
    }
}
