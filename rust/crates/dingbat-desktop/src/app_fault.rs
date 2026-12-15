//! A core that panics is closed, not the app. Built with panic = "unwind"
//! (the `desktop` profile, which packaging uses), the main loop's work on a
//! core runs under `caught`; a panic there drops that game, keeps its
//! battery save, and says so, in the iOS app's words. Built "abort" (every
//! other profile), a panic still ends the app after the box.
//!
//! A panic in the middle of writing a battery save leaves that file as its
//! last complete write (atomic), and nothing more is written from that core.
use super::*;
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    // Inside `caught`: the panic hook keeps the panic's text, shows no box
    static CATCHING: Cell<bool> = const { Cell::new(false) };
    static NOTE: RefCell<String> = const { RefCell::new(String::new()) };
    // Set while a battery save is being written; left set by a panic there
    static IN_SAVE_WRITE: Cell<bool> = const { Cell::new(false) };
}

/// The panic hook's first question: true when `caught` will take this
/// panic, whose text and place it keeps for the notice.
pub fn note_caught_panic(info: &std::panic::PanicHookInfo) -> bool {
    if !cfg!(panic = "unwind") || !CATCHING.get() {
        return false;
    }
    let mut s = info.payload_as_str().unwrap_or("a panic").to_string();
    if let Some(l) = info.location() {
        s += &format!(" at {}:{}:{}", l.file(), l.line(), l.column());
    }
    NOTE.with_borrow_mut(|n| {
        if n.is_empty() {
            *n = s;
        }
    });
    true
}

/// `f`, or the panic's text and place.
pub fn caught<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    let was = CATCHING.replace(true);
    let r = catch_unwind(AssertUnwindSafe(f));
    CATCHING.set(was);
    r.map_err(|p| {
        let n = NOTE.take();
        if !n.is_empty() {
            return n;
        }
        p.downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic".to_string())
    })
}

/// The cores' battery writer (atomicfile's `set_save_writer`): the same
/// atomic write, marked while it runs.
fn save_writer(path: &str, data: &[u8], sync: bool) -> std::io::Result<()> {
    IN_SAVE_WRITE.set(true);
    let r = write_file_atomic(path, data, sync);
    IN_SAVE_WRITE.set(false);
    r
}

pub fn fault_install() {
    set_save_writer(save_writer);
}

/// Runs `body` on the app's core; a panic closes the game.
pub fn guard_core(app: &mut App, body: impl FnOnce(&mut App)) {
    if let Err(note) = caught(|| body(app)) {
        core_fault(app, &note);
    }
}

/// The core panicked: keep its save, end any link without running it again,
/// drop it, and tell the player.
pub fn core_fault(app: &mut App, note: &str) {
    println!("The game stopped: {note}");
    let torn = IN_SAVE_WRITE.replace(false);
    let path = app.cur_path.clone();
    let name = game_name(&path);
    // The cartridge RAM is the bus's, not the frame's: progress up to the
    // panic is kept, unless the panic came while writing it
    if !torn {
        if let Err(e) = caught(|| flush_saves(app)) {
            println!("Saving after the stop failed: {e}");
        }
    }
    IN_SAVE_WRITE.set(false);
    // The friend hears BYE; a torn link frame is not finished
    let _ = caught(|| {
        link_auto_stop(app);
        link_cancel_setup(app);
        teardown(&mut app.link, &mut app.gba_emu, &mut app.netlink, "the game stopped");
        if app.online.is_some() && online_link::active(app.online.as_mut().unwrap()) {
            online_link::disconnect(app);
        }
    });
    app.netlink = None;
    app.link.pending = None;
    app.gba_emu = None;
    app.gb_emu = None;
    app.nds = None;
    app.emu_kind = ekNone;
    app.dbg = None;
    app.gb_dbg = None;
    app.cheats.window = false;
    app.rewind.clear();
    app.rewinding = false;
    app.paused = false;
    app.pending_save = false;
    app.pending_load = false;
    app.pending_step = false;
    app.cur_path = String::new();
    abandon(&mut app.game_lock);
    input_log_close(app);
    mark_stale(&mut app.save_states);
    update_rumble(app);

    let again = path.len() > 0 && path == app.fault_path;
    app.fault_path = path;
    app.fault_title = if again { "It stopped again".to_string() } else { format!("{name} stopped") };
    let what = if again { "an internal error again" } else { "an internal error" };
    let save = if torn {
        "Your in-game save is as it was before its last write."
    } else {
        "Your in-game save is safe."
    };
    app.fault_text = format!("dingbat hit {what} and closed the game. {save}");
    app.fault_hint = format!("Technical details: {note}");
}

/// The file's name without its extension: what the player calls the game.
fn game_name(path: &str) -> String {
    let f = extract_filename(path);
    let e = split_file_ext(&f);
    let n = &f[..f.len() - e.len()];
    if n.is_empty() { "The game".to_string() } else { n.to_string() }
}

/// The notice a core_fault leaves. Before the other notices.
pub fn render_fault_notice(app: &mut App) {
    let popup = format!("{}##fault", app.fault_title);
    render_notice(&popup, &mut app.fault_text, &mut app.fault_hint);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gb_with_battery(dir: &std::path::Path, name: &str) -> (String, Box<Gb>) {
        let mut rom = vec![0u8; 0x8000];
        rom[0x147] = 0x03; // MBC1 + RAM + battery
        rom[0x149] = 0x02; // 8 KiB
        let p = dir.join(name).to_string_lossy().into_owned();
        std::fs::write(&p, &rom).unwrap();
        let opts = CoreOptions { headless: true, use_hle: true, ..Default::default() };
        let g = build_core(&p, &opts).gb.unwrap();
        (p, g)
    }

    fn app_running(path: &str, g: Box<Gb>) -> App {
        let mut app = App::new();
        app.gb_emu = Some(g);
        app.emu_kind = ekGB;
        app.cur_path = path.to_string();
        app
    }

    #[test]
    fn a_panic_closes_the_game_and_keeps_its_save() {
        std::panic::set_hook(Box::new(|info| {
            note_caught_panic(info);
        }));
        let dir = std::env::temp_dir().join(format!("dingbat_fault_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // A panic in the frame: the save written since goes to disk
        let (p, g) = gb_with_battery(&dir, "Fault Game.gb");
        let mut app = app_running(&p, g);
        let r = caught(|| {
            let g = app.gb_emu.as_mut().unwrap();
            g.cartridge.ram[0] = 7;
            g.cartridge.ram_dirty = true;
            panic!("boom");
        });
        let note = r.unwrap_err();
        assert!(note.starts_with("boom at ") && note.contains("app_fault.rs"), "{note}");
        core_fault(&mut app, &note);
        assert!(app.gb_emu.is_none() && app.emu_kind == ekNone && app.cur_path.is_empty());
        assert_eq!(std::fs::read(dir.join("Fault Game.sav")).unwrap()[0], 7);
        assert_eq!(app.fault_title, "Fault Game stopped");
        assert!(app.fault_text.ends_with("Your in-game save is safe."), "{}", app.fault_text);
        assert!(app.fault_hint.contains("boom"));

        // The same game again: "again"; a panic mid-write writes nothing more
        let (p, g) = gb_with_battery(&dir, "Fault Game.gb");
        app.gb_emu = Some(g);
        app.emu_kind = ekGB;
        app.cur_path = p;
        let note = caught(|| {
            let g = app.gb_emu.as_mut().unwrap();
            g.cartridge.ram[0] = 8;
            g.cartridge.ram_dirty = true;
            IN_SAVE_WRITE.set(true);
            panic!("in the write");
        })
        .unwrap_err();
        core_fault(&mut app, &note);
        assert_eq!(std::fs::read(dir.join("Fault Game.sav")).unwrap()[0], 7);
        assert_eq!(app.fault_title, "It stopped again");
        assert!(app.fault_text.contains("again") && app.fault_text.contains("before its last write"));
        assert!(!IN_SAVE_WRITE.get());

        // No panic: the value comes back
        assert_eq!(caught(|| 5), Ok(5));
        let _ = std::panic::take_hook();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
