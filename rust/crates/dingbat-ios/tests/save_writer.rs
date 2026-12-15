//! The battery saves' writer thread (writer.rs) and the state seal
//! (dingbat_state_open / _seal): a slow or failing write never holds up a
//! frame, everything that reads a save waits for it, a failure leaves the
//! save dirty, a kill leaves the last complete file, and a sealed state is
//! byte for byte the state dingbat_state_size gives.
//!
//!   cargo test -p dingbat-ios --test save_writer
//!
//! The writer and its test hook are process-wide, so the tests take turns.
#![forbid(unsafe_code)]

use dingbat_ios::api::*;
use dingbat_ios::writer::{self, Stage};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

static TURN: Mutex<()> = Mutex::new(());

/// How long the hook holds a write whose path has "slow" in it.
static SLOW_MS: AtomicU64 = AtomicU64::new(0);
/// Paths with "fail" in them fail while this is set; "boom" ones panic.
static FAIL: AtomicBool = AtomicBool::new(false);
/// Set once a "slow" write has started.
static STARTED: AtomicBool = AtomicBool::new(false);
/// Each write as it reaches its rename: (path, last byte).
static LANDED: Mutex<Vec<(String, u8)>> = Mutex::new(Vec::new());

fn test_hook(path: &str, stage: Stage) -> io::Result<()> {
    if stage == Stage::Start && path.contains("slow") {
        STARTED.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(SLOW_MS.load(Ordering::SeqCst)));
    }
    if path.contains("fail") && FAIL.load(Ordering::SeqCst) {
        return Err(io::Error::other("injected write failure"));
    }
    if path.contains("boom") {
        panic!("injected writer panic");
    }
    if stage == Stage::Rename {
        let tmp = format!("{path}.tmp{}", std::process::id());
        let end = std::fs::read(&tmp).ok().and_then(|d| d.last().copied()).unwrap_or(0);
        LANDED.lock().unwrap_or_else(|e| e.into_inner()).push((path.to_string(), end));
    }
    Ok(())
}

fn turn() -> std::sync::MutexGuard<'static, ()> {
    let g = TURN.lock().unwrap_or_else(|e| e.into_inner());
    SLOW_MS.store(0, Ordering::SeqCst);
    FAIL.store(false, Ordering::SeqCst);
    STARTED.store(false, Ordering::SeqCst);
    LANDED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    writer::set_test_hook(Some(test_hook));
    with_state(dingbat_init);
    g
}

/// Waits for a "slow" write to start: until then a newer write to its path
/// replaces it.
fn wait_started() {
    let t = Instant::now();
    while !STARTED.load(Ordering::SeqCst) {
        assert!(t.elapsed() < Duration::from_secs(5), "the writer never started");
        std::thread::yield_now();
    }
}

fn scratch(dir: &str) -> PathBuf {
    let d = std::env::temp_dir().join(dir);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A writable copy of a ROM from tests/roms (the core writes its save beside it).
fn staged(name: &str, dir: &str) -> String {
    let dst = scratch(dir).join(name);
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/roms").join(name);
    std::fs::copy(&src, &dst).unwrap();
    dst.to_string_lossy().into_owned()
}

fn sav_of(rom: &str) -> String {
    Path::new(rom).with_extension("sav").to_string_lossy().into_owned()
}

/// The GBA test ROM with an SRAM tag. It keeps its results at the start of
/// the SRAM; the tests write the last byte (`touch`).
const SRAM_ROM: &str = "prefetchsplit.gba";

/// Loaded, run past its start, its save on disk.
fn boot(st: &mut State, rom: &str) {
    assert_eq!(dingbat_load_rom(st, rom, None), 0);
    for _ in 0..30 {
        dingbat_run_frame(st);
    }
    dingbat_flush_save(st);
}

/// The save's last byte changed, so the game writes it at its next frame.
fn touch(st: &mut State, v: u8) {
    let g = st.cores.gba().expect("a GBA game");
    assert!(!g.storage.memory.is_empty(), "{SRAM_ROM} has its SRAM");
    *g.storage.memory.last_mut().unwrap() = v;
    g.storage.dirty = true;
}

/// The SRAM's last byte, in the core and in the file.
fn last(st: &mut State) -> u8 {
    *st.cores.gba().unwrap().storage.memory.last().unwrap()
}

fn file_last(sav: &str) -> u8 {
    let d = std::fs::read(sav).unwrap();
    assert_eq!(d.len(), 0x8000);
    d[0x7FFF]
}

fn gba_dirty(st: &mut State) -> (bool, String) {
    let s = &st.cores.gba().unwrap().storage;
    (s.dirty, s.save_error.clone())
}

#[test]
fn a_slow_write_does_not_hold_up_a_frame() {
    let _turn = turn();
    let rom = staged(SRAM_ROM, "dingbat_ios_writer_slow");
    let sav = sav_of(&rom);
    with_state(|st| {
        boot(st, &rom);
        LANDED.lock().unwrap().clear();
        STARTED.store(false, Ordering::SeqCst);
        SLOW_MS.store(700, Ordering::SeqCst);

        // A frame that writes the save.
        touch(st, 0x5A);
        let t = Instant::now();
        dingbat_run_frame(st);
        assert!(t.elapsed() < Duration::from_millis(350), "the frame took {:?}", t.elapsed());
        assert_eq!(gba_dirty(st), (false, String::new()), "the write is taken");
        wait_started();
        // The queued flush neither.
        touch(st, 0x5B);
        let t = Instant::now();
        dingbat_flush_save_queued(st);
        assert!(t.elapsed() < Duration::from_millis(350), "the queued flush took {:?}", t.elapsed());

        // The waiting flush returns with the newest bytes on disk.
        dingbat_flush_save(st);
        assert!(t.elapsed() >= Duration::from_millis(600), "the flush waited ({:?})", t.elapsed());
        assert_eq!(file_last(&sav), 0x5B);

        // Each path in the order written; nothing older lands after a newer one.
        let landed = LANDED.lock().unwrap().clone();
        let mine = landed.iter().filter(|(p, _)| *p == sav).map(|(_, b)| *b).collect::<Vec<u8>>();
        assert_eq!(mine, vec![0x5A, 0x5B], "both writes, in order");
        dingbat_unload(st, 0);
    });
}

#[test]
fn drain_waits_for_what_was_queued_before_it() {
    let _turn = turn();
    let d = scratch("dingbat_ios_writer_order");
    let a = d.join("a-slow.sav").to_string_lossy().into_owned();
    let b = d.join("b.sav").to_string_lossy().into_owned();
    SLOW_MS.store(300, Ordering::SeqCst);
    writer::put(&a, &[1; 64], true).unwrap();
    // The first write to `a` under way, a second and a third queue behind it:
    // the third replaces the second, which has not started.
    let t = Instant::now();
    wait_started();
    writer::put(&b, &[7; 16], true).unwrap();
    writer::put(&a, &[2; 64], true).unwrap();
    writer::put(&a, &[3; 64], true).unwrap();
    assert!(!Path::new(&b).exists() || t.elapsed() >= Duration::from_millis(250), "b waits behind a");

    // From another thread too, while the writer is busy.
    let other = std::thread::spawn(|| {
        writer::drain();
        Instant::now()
    });
    writer::drain();
    let done = Instant::now();
    assert_eq!(std::fs::read(&a).unwrap(), vec![3; 64]);
    assert_eq!(std::fs::read(&b).unwrap(), vec![7; 16]);
    let other_done = other.join().unwrap();
    assert!(other_done >= t, "the other thread's drain returned");
    let landed: Vec<(String, u8)> = LANDED.lock().unwrap().clone();
    let a_order: Vec<u8> = landed.iter().filter(|(p, _)| *p == a).map(|&(_, x)| x).collect();
    assert_eq!(a_order, vec![1, 3], "a: the first, then the newest (the second replaced)");
    assert!(done.duration_since(t) >= Duration::from_millis(250), "drain waited for the slow ones");
    // An idle writer drains at once.
    let t = Instant::now();
    writer::drain();
    assert!(t.elapsed() < Duration::from_millis(50));
}

#[test]
fn a_failed_write_leaves_the_save_dirty() {
    let _turn = turn();
    let rom = staged(SRAM_ROM, "dingbat_ios_writer_fail");
    let sav = sav_of(&rom);
    with_state(|st| {
        boot(st, &rom);
        let before = std::fs::read(&sav).unwrap();

        FAIL.store(true, Ordering::SeqCst);
        touch(st, 0x11);
        dingbat_run_frame(st); // queued: taken as written
        writer::drain(); // ... and failed
        assert!(writer::failures_waiting());
        // The next frame hands the failure back: dirty again, the error kept,
        // and the frame's own write (queued again) is told of the last one.
        dingbat_run_frame(st);
        let (dirty, err) = gba_dirty(st);
        assert!(dirty, "a failed write leaves the save dirty");
        assert!(err.contains("injected write failure"), "with its error: {err:?}");
        assert_eq!(std::fs::read(&sav).unwrap(), before, "the old file stands");

        // The waiting flush reports its own write's failure.
        dingbat_flush_save(st);
        assert!(gba_dirty(st).0);
        FAIL.store(false, Ordering::SeqCst);
        dingbat_flush_save(st);
        assert_eq!(gba_dirty(st), (false, String::new()), "written once the disk takes it");
        assert_eq!(file_last(&sav), 0x11);
        dingbat_unload(st, 0);
    });
}

#[test]
fn a_queued_flush_that_fails_is_retried_by_the_next_flush() {
    let _turn = turn();
    let rom = staged(SRAM_ROM, "dingbat_ios_writer_fail2");
    let sav = sav_of(&rom);
    with_state(|st| {
        boot(st, &rom);
        FAIL.store(true, Ordering::SeqCst);
        touch(st, 0x33);
        dingbat_flush_save_queued(st);
        writer::drain();
        FAIL.store(false, Ordering::SeqCst);
        // No frame since: the failure waits until a flush (or frame) takes
        // it back, and the save is written again.
        assert!(!gba_dirty(st).0);
        dingbat_flush_save_queued(st);
        assert!(gba_dirty(st).0, "told of the last write's failure, it stays dirty");
        writer::drain();
        assert_eq!(file_last(&sav), 0x33, "and written once the disk takes it");
        // (that write's Err told the core of the one before; the next flush
        // finds it written and clears both)
        dingbat_flush_save(st);
        assert_eq!(gba_dirty(st), (false, String::new()));
        assert_eq!(file_last(&sav), 0x33);
        dingbat_unload(st, 0);
    });
}

#[test]
fn what_reads_a_save_waits_for_the_writer() {
    let _turn = turn();
    let rom = staged(SRAM_ROM, "dingbat_ios_writer_slow_reload");
    let sav = sav_of(&rom);
    with_state(|st| {
        boot(st, &rom);
        SLOW_MS.store(300, Ordering::SeqCst);

        // A reload reads the file the frame before it queued.
        touch(st, 0x44);
        dingbat_run_frame(st);
        assert_eq!(dingbat_load_rom(st, &rom, None), 0);
        assert_eq!(last(st), 0x44, "load waited for the write");
        for _ in 0..5 {
            dingbat_run_frame(st);
        }

        // So does a reset.
        touch(st, 0x45);
        dingbat_run_frame(st);
        assert_eq!(dingbat_reset(st), 0);
        assert_eq!(last(st), 0x45, "reset waited for the write");
        for _ in 0..5 {
            dingbat_run_frame(st);
        }

        // Unloading without a flush still lets what was queued land first.
        touch(st, 0x46);
        dingbat_run_frame(st);
        dingbat_unload(st, 0);
        assert_eq!(file_last(&sav), 0x46, "unload waited for the write");
    });
}

#[test]
fn a_panic_in_a_write_is_its_failure() {
    let _turn = turn();
    let d = scratch("dingbat_ios_writer_unwind");
    let p = d.join("x-boom.sav").to_string_lossy().into_owned();
    std::fs::write(&p, b"old").unwrap();
    writer::put(&p, b"new", true).unwrap();
    let t = Instant::now();
    writer::drain();
    assert!(t.elapsed() < Duration::from_secs(5), "drain returns after the panic");
    let e = writer::take_failure(&p).expect("the panic is the write's failure");
    assert!(e.contains("panicked") && e.contains("injected writer panic"), "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"old");
    // The writer lives on: the next write lands, and a write to the same path
    // is told of the last one's failure until one succeeds.
    let q = d.join("y.sav").to_string_lossy().into_owned();
    writer::put(&q, b"fine", true).unwrap();
    assert!(writer::put(&p, b"again", true).is_err(), "the last write here failed");
    writer::drain();
    assert_eq!(std::fs::read(&q).unwrap(), b"fine");
    assert!(writer::take_failure(&q).is_none());
    // No fault anywhere: the panic was the writer's, not a core's.
    with_state(|st| assert_eq!(dingbat_fault(st), 0));
    let _ = writer::take_failure(&p);
}

/// The child half of `a_kill_leaves_the_last_complete_file` (does nothing in
/// a plain run): queues a write that stops at a stage, then waits to be killed.
#[test]
fn kill_child() {
    let Ok(path) = std::env::var("DINGBAT_WRITER_KILL_PATH") else { return };
    fn hold(path: &str, stage: Stage) -> io::Result<()> {
        let at = if std::env::var("DINGBAT_WRITER_KILL_AT").as_deref() == Ok("start") { Stage::Start } else { Stage::Rename };
        if stage == at {
            std::fs::write(format!("{path}.held"), b"").unwrap();
            std::thread::sleep(Duration::from_secs(60));
        }
        let _ = path;
        Ok(())
    }
    writer::set_test_hook(Some(hold));
    with_state(dingbat_init);
    writer::put(&path, &[0xEE; 4096], true).unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn a_kill_leaves_the_last_complete_file() {
    let _turn = turn();
    for at in ["start", "rename"] {
        let d = scratch(&format!("dingbat_ios_writer_kill_{at}"));
        let p = d.join("rom.sav").to_string_lossy().into_owned();
        std::fs::write(&p, [0x11; 4096]).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "kill_child", "--nocapture", "--test-threads=1"])
            .env("DINGBAT_WRITER_KILL_PATH", &p)
            .env("DINGBAT_WRITER_KILL_AT", at)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let t = Instant::now();
        while !Path::new(&format!("{p}.held")).exists() {
            assert!(t.elapsed() < Duration::from_secs(30), "the child never reached {at}");
            std::thread::sleep(Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), vec![0x11; 4096], "killed at {at}: the old file stands");
        let tmp = format!("{p}.tmp{}", child.id());
        if at == "rename" {
            // The finished temp file is left beside it, never under its name.
            assert_eq!(std::fs::read(&tmp).unwrap(), vec![0xEE; 4096]);
        } else {
            assert!(!Path::new(&tmp).exists());
        }
    }
}

/// state_size's bytes, then open + seal's (on another thread), from the same moment.
fn both_ways(st: &mut State) -> (Vec<u8>, Vec<u8>, usize) {
    let n = dingbat_state_size(st);
    assert!(n > 0);
    let packed = st.state_image.clone();
    let n = dingbat_state_open(st);
    assert!(n > 0);
    let open = st.state_image.clone();
    let open_len = open.len();
    assert_ne!(open, packed);
    assert!(dingbat_state_seal_bound(open.len() as isize) as usize >= open.len());
    let sealed = std::thread::spawn(move || dingbat_state_seal(&open)).join().unwrap();
    (packed, sealed, open_len)
}

#[test]
fn a_sealed_state_is_the_state() {
    let _turn = turn();
    for (name, dir) in [("lcdflicker.gb", "dingbat_ios_seal_gb"), (SRAM_ROM, "dingbat_ios_seal_gba")] {
        let rom = staged(name, dir);
        with_state(|st| {
            assert_eq!(dingbat_load_rom(st, &rom, None), 0);
            for _ in 0..90 {
                dingbat_run_frame(st);
            }
            let (packed, sealed, _) = both_ways(st);
            assert_eq!(sealed, packed, "{name}: seal gives dingbat_state_size's bytes");
            assert!(dingbat_state_seal(&packed).is_empty(), "a packed state is not an open one");
            assert!(dingbat_state_seal(&packed[..20]).is_empty());
            assert_eq!(dingbat_load_state(st, Some(&sealed), 1), 1, "{name}: and loads");
            dingbat_unload(st, 0);
        });
    }
}

/// A DS cartridge with nothing on it but a header that passes the checks.
fn blank_nds(dir: &str) -> String {
    let mut rom = vec![0u8; 0x8000];
    rom[0..4].copy_from_slice(b"SEAL");
    let crc = dingbat_core::nds::boot::crc16(&rom[0..=0x15D], 0xFFFF);
    rom[0x15E] = crc as u8;
    rom[0x15F] = (crc >> 8) as u8;
    let p = scratch(dir).join("blank.nds");
    std::fs::write(&p, &rom).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn a_sealed_ds_state_is_the_state() {
    let _turn = turn();
    // A real game when DINGBAT_NDS_ROMS names one, else the blank cartridge.
    let real = std::env::var("DINGBAT_NDS_ROMS").ok().and_then(|d| {
        std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "nds"))
    });
    let rom = real.map_or_else(|| blank_nds("dingbat_ios_seal_nds"), |p| p.to_string_lossy().into_owned());
    with_state(|st| {
        dingbat_set_nds_flash_path(st, None);
        assert_eq!(dingbat_load_rom(st, &rom, None), 0, "{rom}");
        assert_eq!(dingbat_is_nds(st), 1);
        for _ in 0..30 {
            dingbat_run_frame(st);
        }
        let (packed, sealed, open) = both_ways(st);
        assert!(open > 4 << 20, "a DS-sized state ({open} bytes before the deflate)");
        assert_eq!(sealed, packed, "DS: seal gives dingbat_state_size's bytes");
        assert_eq!(dingbat_load_state(st, Some(&sealed), 1), 1);
        dingbat_unload(st, 0);
    });
}
