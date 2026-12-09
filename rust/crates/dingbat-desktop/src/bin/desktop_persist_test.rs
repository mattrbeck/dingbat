//! Port of tests/desktop_persist_test.nim.
//!
//! What the desktop app writes for a game, checked headless against the real
//! cores (tools/formal/DesktopState/SavePersistence.lean has the traces):
//! a battery write that fails keeps the game running and tells the player
//! once per run of failures (finding 4); a battery or save-state write cut
//! short leaves the previous file whole (finding 18); two games with the same
//! file name keep their own save-state slots (finding 2), also when they
//! differ only past their first 1 MB; a second window on a game another
//! window has open is refused (finding 1).
//!
//! Re-runs itself as a child (`--hold-lock <path>`) for the lock test.
//! Build: cargo build --profile testrel -p dingbat-desktop --no-default-features
//! --features test_harness --bin desktop_persist_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, unused)]

use dingbat_core::common::serialize::{STATE_FLAG_WHOLE_ROM, WHOLE_ROM_TRAILER_LEN, set_last_state_error, last_state_error};
use dingbat_core::gb::{self, Gb};
use dingbat_core::gba::{self, Gba};
use dingbat_desktop::game_load::nimos::*;
use dingbat_desktop::game_lock::*;
use dingbat_desktop::persist::*;
use std::cell::Cell;
use std::io::{BufRead, Write};

thread_local! {
    static FAILURES: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}", msg);
        FAILURES.with(|f| f.set(f.get() + 1));
    }
}

fn create_temp_dir(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let p = join_path(
        &std::env::temp_dir().to_string_lossy(),
        &format!("{}{}_{:08x}", prefix, std::process::id(), nanos),
    );
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn read_file(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

/// A ROM of zeros (4 KB unless `size`) carrying the SRAM library ID (32 KB
/// battery SRAM); `mark` makes a different game under the same name, and
/// `late_mark` one that differs only past the first 1 MB.
fn make_gba_rom(dir: &str, name: &str, folder: &str, mark: u8, size: usize, late_mark: u8) -> String {
    let mut rom = vec![0u8; size];
    for (i, &c) in b"SRAM_V113".iter().enumerate() {
        rom[0x200 + i] = c;
    }
    rom[0x800] = mark;
    if late_mark != 0 {
        rom[0x100800] = late_mark;
    }
    std::fs::create_dir_all(join_path(dir, folder)).unwrap();
    let result = join_path(&join_path(dir, folder), &(name.to_string() + ".gba"));
    std::fs::write(&result, &rom).unwrap();
    result
}

/// A 32 KB MBC1+RAM+BATTERY cartridge with 32 KB of RAM.
fn make_gb_rom(dir: &str, name: &str) -> String {
    let mut rom = vec![0u8; 0x8000];
    rom[0x0147] = 0x03;
    rom[0x0149] = 0x03;
    let result = join_path(dir, &(name.to_string() + ".gb"));
    std::fs::write(&result, &rom).unwrap();
    result
}

fn boot_gba(rom: &str) -> Box<Gba> {
    let mut result = gba::new_gba("", rom, false, true, false).unwrap();
    gba::post_init(&mut result).unwrap();
    result
}

fn boot_gb(rom: &str) -> Box<Gb> {
    let mut result = gb::new_gb("", rom, true, false, false, false).unwrap();
    gb::post_init(&mut result);
    result
}

fn no_temp_left(dir: &str) -> bool {
    // walkDirRec: regular files, not following links to folders
    fn walk(d: &std::path::Path) -> bool {
        let Ok(rd) = std::fs::read_dir(d) else { return true };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !walk(&e.path()) {
                    return false;
                }
            } else if ft.is_file() && e.file_name().to_string_lossy().contains(".tmp") {
                return false;
            }
        }
        true
    }
    walk(std::path::Path::new(dir))
}

// RLIMIT_FSIZE makes a write past the limit fail part way (EFBIG), the way
// a disk that fills mid-save does; SIGXFSZ would otherwise kill the test.
#[cfg(unix)]
fn cut_at(bytes: usize, body: &mut dyn FnMut()) {
    use dingbat_desktop::sys::posix::*;
    let mut old = RLimit { rlim_cur: 0, rlim_max: 0 };
    let _ = getrlimit(RLIMIT_FSIZE as i32, &mut old);
    let mut lim = old;
    lim.rlim_cur = bytes as rlim_t;
    let _ = setrlimit(RLIMIT_FSIZE as i32, &lim);
    body();
    let _ = setrlimit(RLIMIT_FSIZE as i32, &old);
}

/// A state as a build before the whole-ROM trailer wrote it.
fn without_whole_rom(img: &[u8]) -> Vec<u8> {
    let mut result = img[0..img.len() - 4 - WHOLE_ROM_TRAILER_LEN as usize].to_vec();
    result[14] = result[14] & !(STATE_FLAG_WHOLE_ROM as u8);
    result
}

// PORT: os `relativePath(path, base)` for two absolute paths.
fn relative_path(path: &str, base: &str) -> String {
    let p = normalize_path(path);
    let b = normalize_path(base);
    let pc: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    let bc: Vec<&str> = b.split('/').filter(|s| !s.is_empty()).collect();
    let mut k = 0;
    while k < pc.len() && k < bc.len() && pc[k] == bc[k] {
        k += 1;
    }
    let mut parts: Vec<&str> = Vec::new();
    for _ in k..bc.len() {
        parts.push("..");
    }
    parts.extend_from_slice(&pc[k..]);
    parts.join("/")
}

/// load_rom's order: the battery/cheat lock before the .sav is read, the
/// core built, the save-state lock once the cart is known, and the old
/// game's locks let go only when the new game is running.
fn open_game(w: &mut GameLock, locks: &str, rom: &str, builds: bool) -> Refusal {
    let mut c = GameLock::default();
    if !claim_files(w, locks, rom, &mut c) {
        return rfFiles;
    }
    if !builds {
        abandon(&mut c);
        return rfNone;
    }
    let mut g = boot_gba(rom);
    if !claim_states(w, locks, rom, gba::state_rom_identity(&mut g), &mut c) {
        abandon(&mut c);
        return rfStates;
    }
    commit(w, &mut c);
    rfNone
}

fn slot_read(sdir: &str, g: &mut Gba) -> String {
    let rom = g.rom_path.clone();
    let (id, prior) = (gba::state_rom_identity(g), gba::state_prior_rom_identity(g));
    state_read_path(sdir, &rom, id, 0, &mut |d| gba::state_is_for(g, d).unwrap_or(false), prior)
}

fn slot_dels(sdir: &str, g: &mut Gba) -> Vec<String> {
    let rom = g.rom_path.clone();
    let (id, prior) = (gba::state_rom_identity(g), gba::state_prior_rom_identity(g));
    state_delete_paths(sdir, &rom, id, 0, &mut |d| gba::state_is_for(g, d).unwrap_or(false), prior)
}

fn main() {
    // A child process for the lock test: takes the lock at the given path and
    // holds it until it is killed.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 2 && args[0] == "--hold-lock" {
        let mut l = FileLock::default();
        println!("{}", if try_lock(&args[1], "child", &mut l) == lrTaken { "locked" } else { "busy" });
        std::io::stdout().flush().unwrap();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        std::process::exit(0);
    }

    let dir = create_temp_dir("dingbat_desktop_persist_");
    let nowhere = join_path(&join_path(&dir, "missing-folder"), "game.sav"); // open(fmWrite) fails

    println!("=== A battery write that fails (finding 4) ===");

    {
        // GBA: write_save used to let the IOError out of the frame loop
        let mut g = boot_gba(&make_gba_rom(&dir, "gba_fail", "", 0, 0x1000, 0));
        let good = g.storage.save_path.clone();
        g.storage.save_path = nowhere.clone();
        g.storage.memory[0] = 0x5A;
        g.storage.dirty = true;
        let raised = false;
        gba::write_save(&mut g); // PORT: cannot raise (Nim's try/except)
        check(!raised, "GBA: a failed battery write does not raise");
        check(g.storage.dirty, "GBA: the RAM stays dirty, so the next frame retries");
        check(
            g.storage.save_error.len() > 0 && g.storage.save_error_new,
            "GBA: the failure is recorded and flagged as a new run",
        );

        let mut n = BatteryNotice::default();
        let st = &mut g.storage;
        poll(&mut n, &st.save_path, &st.save_error, &mut st.save_error_new);
        check(
            n.text.len() > 0 && n.hint == g.storage.save_error && !g.storage.save_error_new,
            "GBA: the notice opens and consumes the run's flag",
        );
        gba::write_save(&mut g);
        let st = &mut g.storage;
        poll(&mut n, &st.save_path, &st.save_error, &mut st.save_error_new);
        check(n.text.len() > 0, "GBA: still failing: the notice stays up");
        dismiss(&mut n);
        gba::write_save(&mut g);
        let st = &mut g.storage;
        poll(&mut n, &st.save_path, &st.save_error, &mut st.save_error_new);
        check(n.text.len() == 0, "GBA: dismissed, the same run does not reopen it");

        g.storage.save_path = good.clone();
        gba::write_save(&mut g);
        check(
            !g.storage.dirty
                && g.storage.save_error.len() == 0
                && file_exists(&good)
                && read_file(&good)[0] == 0x5A,
            "GBA: a write that lands clears the error and saves the RAM",
        );
        let st = &mut g.storage;
        poll(&mut n, &st.save_path, &st.save_error, &mut st.save_error_new);
        check(n.text.len() == 0, "GBA: no notice once the write lands");

        g.storage.save_path = nowhere.clone();
        g.storage.dirty = true;
        gba::write_save(&mut g);
        let st = &mut g.storage;
        poll(&mut n, &st.save_path, &st.save_error, &mut st.save_error_new);
        check(n.text.len() > 0, "GBA: a new run of failures after a success says so again");
        g.storage.save_path = good.clone();
        gba::write_save(&mut g);
        let st = &mut g.storage;
        poll(&mut n, &st.save_path, &st.save_error, &mut st.save_error_new);
        check(n.text.len() == 0, "GBA: a write that lands takes an open notice down");
    }

    {
        // GB: mbc_save caught the error but only said so on stdout, once ever
        let mut g = boot_gb(&make_gb_rom(&dir, "gb_fail"));
        let cart = &mut g.cartridge;
        let good = cart.sav_path.clone();
        cart.sav_path = nowhere.clone();
        cart.ram[0] = 0xA5;
        cart.ram_dirty = true;
        gb::mbc_save(cart);
        check(
            cart.ram_dirty && cart.save_error.len() > 0 && cart.save_error_new,
            "GB: a failed battery write is recorded and flagged, RAM stays dirty",
        );
        let mut n = BatteryNotice::default();
        poll(&mut n, &cart.sav_path, &cart.save_error, &mut cart.save_error_new);
        check(n.text.len() > 0, "GB: the notice opens");
        dismiss(&mut n);
        cart.sav_path = good.clone();
        gb::mbc_save(cart);
        check(
            !cart.ram_dirty && cart.save_error.len() == 0 && read_file(&good)[0] == 0xA5,
            "GB: a write that lands clears the error and saves the RAM",
        );
        cart.sav_path = nowhere.clone();
        cart.ram_dirty = true;
        gb::mbc_save(cart);
        poll(&mut n, &cart.sav_path, &cart.save_error, &mut cart.save_error_new);
        check(n.text.len() > 0, "GB: a later run of failures is reported again");
    }

    println!("=== A write cut short (finding 18) ===");

    #[cfg(unix)]
    {
        use dingbat_desktop::sys::posix::{SIGXFSZ, signal_ign};
        signal_ign(SIGXFSZ);

        {
            // GBA battery: the previous .sav survives, whole
            let mut g = boot_gba(&make_gba_rom(&dir, "gba_cut", "", 0, 0x1000, 0));
            for b in g.storage.memory.iter_mut() {
                *b = 0x11;
            }
            g.storage.dirty = true;
            gba::write_save(&mut g);
            let before = read_file(&g.storage.save_path);
            for cut in [1000usize, before.len() - 16] {
                for b in g.storage.memory.iter_mut() {
                    *b = 0x22;
                }
                g.storage.dirty = true;
                cut_at(cut, &mut || gba::write_save(&mut g));
                check(
                    read_file(&g.storage.save_path) == before,
                    &format!("GBA: a write cut at {} bytes leaves the previous .sav whole", cut),
                );
                check(
                    g.storage.dirty && g.storage.save_error.len() > 0,
                    &format!("GBA: cut at {}: reported, RAM kept dirty for the retry", cut),
                );
            }
            gba::write_save(&mut g);
            check(
                read_file(&g.storage.save_path) == vec![0x22u8; before.len()],
                "GBA: the retry after the cut writes the new RAM",
            );
        }

        {
            // GB battery: the same through mbc_save
            let mut g = boot_gb(&make_gb_rom(&dir, "gb_cut"));
            let cart = &mut g.cartridge;
            for b in cart.ram.iter_mut() {
                *b = 0x33;
            }
            cart.ram_dirty = true;
            gb::mbc_save(cart);
            let before = read_file(&cart.sav_path);
            for cut in [1000usize, before.len() - 16] {
                for b in cart.ram.iter_mut() {
                    *b = 0x44;
                }
                cart.ram_dirty = true;
                cut_at(cut, &mut || gb::mbc_save(cart));
                check(
                    read_file(&cart.sav_path) == before,
                    &format!("GB: a write cut at {} bytes leaves the previous .sav whole", cut),
                );
            }
        }

        {
            // a Quick Save that fails part way: the slot keeps the last good state
            let mut g = boot_gba(&make_gba_rom(&dir, "gba_state", "", 0, 0x1000, 0));
            let path = join_path(&join_path(&dir, "states"), "slot.state");
            check(gba::save_state(&mut g, &path, true), "a state saves");
            let before = read_file(&path);
            g.storage.memory[0] = 0x77; // the next state differs
            // Relative cuts: a packed state of this blank cart is under 1 KB.
            for cut in [before.len() / 2, before.len() - 16] {
                set_last_state_error("");
                let mut ok = true;
                cut_at(cut, &mut || ok = gba::save_state(&mut g, &path, true));
                check(
                    !ok && last_state_error().len() > 0,
                    &format!("state cut at {}: save_state says it failed, and why", cut),
                );
                check(
                    read_file(&path) == before,
                    &format!("state cut at {}: the previous state file is untouched", cut),
                );
            }
            check(gba::load_state(&mut g, &path), "the surviving state still loads");
        }

        check(no_temp_left(&dir), "no temp file is left behind by a failed write");
    }

    println!("=== Same file name, different game (finding 2) ===");

    {
        let mut a = boot_gba(&make_gba_rom(&dir, "Pokemon", "usa", 0, 0x1000, 0));
        let mut b = boot_gba(&make_gba_rom(&dir, "Pokemon", "hacks", 1, 0x1000, 0));
        let sdir = join_path(&dir, "slots");
        std::fs::create_dir_all(&sdir).unwrap();
        let (a_rom, b_rom) = (a.rom_path.clone(), b.rom_path.clone());
        let (a_id, b_id) = (gba::state_rom_identity(&mut a), gba::state_rom_identity(&mut b));
        let a_own = join_path(&sdir, &state_file_name(&a_rom, a_id, 0));
        let b_own = join_path(&sdir, &state_file_name(&b_rom, b_id, 0));
        check(a_own != b_own, "two games named Pokemon.gba get different Quick slot files");
        check(
            state_file_name(&a_rom, a_id, 3) != state_file_name(&a_rom, a_id, 0),
            "each slot has its own file",
        );
        // PORT: `a_ours` / `b_ours` are closures at each call (they borrow the core).
        macro_rules! ours {
            ($g:expr) => {
                &mut |d: &[u8]| gba::state_is_for(&mut $g, d).unwrap_or(false)
            };
        }

        check(gba::save_state(&mut b, &b_own, true), "B's Quick Save writes its own file");
        check(
            state_read_path(&sdir, &a_rom, a_id, 0, ours!(a), a_id) == a_own && !file_exists(&a_own),
            "A's Quick slot does not show B's state",
        );

        // A state an older build wrote under the bare file name, for A.
        let legacy = join_path(&sdir, &legacy_state_file_name(&a_rom, 0));
        check(gba::save_state(&mut a, &legacy, false), "an older build's Quick slot file for A");
        check(
            state_read_path(&sdir, &a_rom, a_id, 0, ours!(a), a_id) == legacy,
            "A reads its older-build Quick slot",
        );
        let p = state_read_path(&sdir, &a_rom, a_id, 0, ours!(a), a_id);
        check(gba::load_state(&mut a, &p), "and loads it");
        check(
            state_read_path(&sdir, &b_rom, b_id, 0, ours!(b), b_id) == b_own,
            "B never reads A's older-build file",
        );
        check(
            !state_delete_paths(&sdir, &b_rom, b_id, 0, ours!(b), b_id).contains(&legacy),
            "B's Delete never removes A's older-build file",
        );
        check(
            state_delete_paths(&sdir, &a_rom, a_id, 0, ours!(a), a_id) == vec![legacy.clone()],
            "A's Delete removes its older-build file",
        );
        check(gba::save_state(&mut a, &a_own, false), "A's next Quick Save writes the new name");
        check(
            state_read_path(&sdir, &a_rom, a_id, 0, ours!(a), a_id) == a_own,
            "and the new file is what the slot shows",
        );
        check(
            state_delete_paths(&sdir, &a_rom, a_id, 0, ours!(a), a_id) == vec![a_own.clone(), legacy.clone()],
            "A's Delete then removes both, so the slot shows empty",
        );
        check(file_exists(&b_own) && gba::load_state(&mut b, &b_own), "B's own state is untouched throughout");
    }

    {
        // GB: the same identity test
        let mut g = boot_gb(&make_gb_rom(&dir, "gb_ident"));
        let path = join_path(&dir, "gb_ident.state");
        check(gb::save_state(&mut g, &path, false), "a GB state saves");
        check(gb::state_is_for(&mut g, &read_file(&path)).unwrap(), "its header names its cart");
        let mut other = boot_gba(&make_gba_rom(&dir, "gba_ident", "", 0, 0x1000, 0));
        check(
            !gba::state_is_for(&mut other, &read_file(&path)).unwrap(),
            "a GBA cart does not claim a GB state",
        );
    }

    println!("=== A hack that differs only past 1 MB keeps its own slots ===");

    {
        let mut a = boot_gba(&make_gba_rom(&dir, "Emerald", "orig", 0, 0x200000, 0));
        let mut h = boot_gba(&make_gba_rom(&dir, "Emerald", "hack", 0, 0x200000, 1));
        check(
            gba::state_prior_rom_identity(&mut a) == gba::state_prior_rom_identity(&mut h)
                && gba::state_rom_identity(&mut a) != gba::state_rom_identity(&mut h),
            "the carts share their first 1 MB and not their whole-ROM identity",
        );
        let sdir = join_path(&dir, "slots-whole");
        std::fs::create_dir_all(&sdir).unwrap();
        let a_own = join_path(&sdir, &state_file_name(&a.rom_path.clone(), gba::state_rom_identity(&mut a), 0));
        let h_own = join_path(&sdir, &state_file_name(&h.rom_path.clone(), gba::state_rom_identity(&mut h), 0));
        // The name the previous build gave both carts' Quick slot: the 1 MB identity
        let prior = join_path(&sdir, &state_file_name(&a.rom_path.clone(), gba::state_prior_rom_identity(&mut a), 0));
        check(
            a_own != h_own && prior != a_own && prior != h_own,
            "each cart gets its own Quick slot file, apart from the previous name",
        );

        check(gba::save_state(&mut h, &h_own, false), "the hack's Quick Save writes its own file");
        check(
            slot_read(&sdir, &mut a) == a_own && !file_exists(&a_own),
            "the original's Quick slot does not show the hack's state",
        );
        check(!gba::load_state(&mut a, &h_own), "nor loads it");

        // The previous build's file for the original, under the 1 MB name
        std::fs::write(&prior, without_whole_rom(&gba::state_bytes(&mut a, true))).unwrap();
        check(slot_read(&sdir, &mut a) == prior, "the original reads the previous build's Quick slot");
        let p = slot_read(&sdir, &mut a);
        check(gba::load_state(&mut a, &p), "and loads it");
        check(slot_read(&sdir, &mut h) == h_own, "the hack still shows its own file");
        check(slot_dels(&sdir, &mut a) == vec![prior.clone()], "the original's Delete removes the previous build's file");

        // A file under the previous name that says which cart it is for
        std::fs::remove_file(&h_own).unwrap();
        check(gba::save_state(&mut a, &prior, false), "a state naming the original, under the previous name");
        check(
            slot_read(&sdir, &mut h) == h_own && !file_exists(&h_own),
            "the hack's empty slot does not show it",
        );
        check(!slot_dels(&sdir, &mut h).contains(&prior), "the hack's Delete never removes it");
        check(slot_read(&sdir, &mut a) == prior, "the original's slot does");

        check(gba::save_state(&mut a, &a_own, false), "the original's next Quick Save writes the new name");
        check(slot_read(&sdir, &mut a) == a_own, "and the new file is what the slot shows");
        check(
            slot_dels(&sdir, &mut a) == vec![a_own.clone(), prior.clone()],
            "Delete then removes both, so the slot shows empty",
        );

        // A cart of 1 MB or less keeps the name it had
        let mut s = boot_gba(&make_gba_rom(&dir, "Small", "", 0, 0x1000, 0));
        check(
            gba::state_rom_identity(&mut s) == gba::state_prior_rom_identity(&mut s),
            "a cart under 1 MB keeps its slot names",
        );
    }

    println!("=== A second window on an open game is refused (finding 1) ===");

    let locks = join_path(&dir, "locks");

    {
        let ruby = make_gba_rom(&dir, "Ruby", "lock", 0, 0x1000, 0);
        let sapphire = make_gba_rom(&dir, "Sapphire", "lock", 1, 0x1000, 0);
        let (mut w1, mut w2) = (GameLock::default(), GameLock::default());
        check(open_game(&mut w1, &locks, &ruby, true) == rfNone, "window 1 opens Ruby");
        check(open_game(&mut w2, &locks, &ruby, true) == rfFiles, "window 2 is refused Ruby");
        check(w2.files.key == "" && w2.states.key == "", "and the refused load holds nothing");
        let rel = relative_path(&ruby, &get_current_dir());
        check(open_game(&mut w2, &locks, &rel, true) == rfFiles, "also when the path is spelled relative");
        #[cfg(unix)]
        {
            let linked_dir = join_path(&dir, "lock-link");
            std::os::unix::fs::symlink(join_path(&dir, "lock"), &linked_dir).unwrap();
            check(
                open_game(&mut w2, &locks, &join_path(&linked_dir, "Ruby.gba"), true) == rfFiles,
                "also through a symlinked folder (the same Ruby.sav)",
            );
        }
        check(open_game(&mut w1, &locks, &ruby, true) == rfNone, "window 1's Reset keeps its game");
        check(w1.files.held && w1.states.held, "and its locks");
        check(open_game(&mut w2, &locks, &ruby, true) == rfFiles, "window 2 is still refused after the Reset");
        check(open_game(&mut w2, &locks, &sapphire, true) == rfNone, "window 2 opens Sapphire");
        check(
            open_game(&mut w1, &locks, &sapphire, true) == rfFiles,
            "window 1 is refused Sapphire and keeps running Ruby",
        );
        check(w1.files.key == files_key(&ruby), "window 1 still holds Ruby");
        check(open_game(&mut w2, &locks, &ruby, true) == rfFiles, "so window 2 is still refused Ruby");
        check(w2.files.key == files_key(&sapphire), "window 2 keeps Sapphire");

        // A file that turns out not to be a ROM lets go of the lock it took
        let emerald = make_gba_rom(&dir, "Emerald", "lock", 2, 0x1000, 0);
        check(
            open_game(&mut w1, &locks, &emerald, false) == rfNone && w1.files.key == files_key(&ruby),
            "a failed load leaves window 1 on Ruby",
        );
        let mut w3 = GameLock::default();
        check(open_game(&mut w3, &locks, &emerald, true) == rfNone, "and Emerald is free for another window");

        // Switching is what releases: window 1 moves on, and Ruby is free
        let leaf = make_gba_rom(&dir, "LeafGreen", "lock", 3, 0x1000, 0);
        check(open_game(&mut w1, &locks, &leaf, true) == rfNone, "window 1 switches to LeafGreen");
        check(open_game(&mut w2, &locks, &ruby, true) == rfNone, "and window 2 can now open Ruby");

        // Tetris.gb and Tetris.gbc beside each other write one Tetris.sav
        check(
            files_key(&join_path(&dir, "Tetris.gb")) == files_key(&join_path(&dir, "Tetris.gbc")),
            "same folder and name, other extension: the same battery lock",
        );

        // Copies: under another name, a second save of their own; under the same
        // name in another folder, the save states would be shared
        let copy = join_path(&join_path(&dir, "lock"), "Ruby copy.gba");
        std::fs::copy(&ruby, &copy).unwrap();
        let mut w4 = GameLock::default();
        check(open_game(&mut w4, &locks, &copy, true) == rfNone, "a copy under another name opens");
        let other = make_gba_rom(&dir, "Ruby", "elsewhere", 0, 0x1000, 0);
        let mut w5 = GameLock::default();
        check(
            open_game(&mut w5, &locks, &other, true) == rfStates,
            "a copy under the same name elsewhere is refused (shared slots)",
        );
        check(w5.files.key == "" && w5.states.key == "", "and holds nothing");
        let big_orig = make_gba_rom(&dir, "Emerald", "lock-orig", 0, 0x200000, 0);
        let big_hack = make_gba_rom(&dir, "Emerald", "lock-hack", 0, 0x200000, 1);
        let (mut w6, mut w7) = (GameLock::default(), GameLock::default());
        check(
            open_game(&mut w6, &locks, &big_orig, true) == rfNone && open_game(&mut w7, &locks, &big_hack, true) == rfNone,
            "a same-named hack that differs only past 1 MB opens beside the original: its slots are its own",
        );

        #[cfg(any(target_os = "macos", windows))]
        check(
            files_key(&join_path(&join_path(&dir, "lock"), "RUBY.gba")) == files_key(&ruby),
            "the name's case does not matter where the file system ignores it",
        );

        let (text, hint) = refusal_notice(rfFiles, "Ruby.gba", "Ruby.gba");
        check(
            text.contains("another dingbat window")
                && hint.contains("Ruby.sav")
                && hint.contains("Sapphire")
                && hint.contains("copy of the ROM file"),
            "the notice says why and what works for linking",
        );
    }

    {
        // the OS lets go when the holder dies, however it dies
        let path = lock_path(&locks, "files", "held by a child");
        let mut p = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--hold-lock", &path])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = String::new();
        std::io::BufReader::new(p.stdout.as_mut().unwrap()).read_line(&mut said).unwrap();
        let said = said.trim_end_matches(['\n', '\r']);
        check(said == "locked", "a child process takes the lock");
        let mut l = FileLock::default();
        check(try_lock(&path, "parent", &mut l) == lrBusy, "the parent cannot while it lives");
        let _ = p.kill();
        let _ = p.wait();
        check(try_lock(&path, "parent", &mut l) == lrTaken, "and can once it is killed");
        release(&mut l);
    }

    {
        // no lock file can be made: the game opens anyway
        let blocked = join_path(&dir, "not-a-folder");
        std::fs::write(&blocked, b"").unwrap();
        let mut l = FileLock::default();
        check(
            try_lock(&join_path(&blocked, "x.lock"), "k", &mut l) == lrNoLock,
            "a lock folder that cannot be made is not a refusal",
        );
        let w = GameLock::default();
        let mut c = GameLock::default();
        let unlockable = make_gba_rom(&dir, "Unlockable", "", 0, 0x1000, 0);
        check(
            claim_files(&w, &blocked, &unlockable, &mut c) && !c.files.held,
            "the load goes ahead unlocked",
        );
    }

    std::fs::remove_dir_all(&dir).unwrap();

    let failures = FAILURES.with(|f| f.get());
    if failures > 0 {
        println!("{} check(s) FAILED", failures);
        std::process::exit(1);
    }
    println!("ok");
}
