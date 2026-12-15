//! A panic in the iOS library faults the core instead of killing the app
//! (api.rs, "PORT: faults"). Built by `cargo test`, which unwinds whatever
//! the profile says, as the iOS libraries do (rust/tools/build-ios-core.sh):
//!
//!   cargo test -p dingbat-ios --test panic_fault
//!
//! The panic hook and its note are process-wide, so the tests take turns.
#![forbid(unsafe_code)]

use dingbat_core::nds::render::{Raster, new_renderer, render_frame};
use dingbat_core::nds::{Polygon, vram::new_vram};
use dingbat_ios::api::*;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static TURN: Mutex<()> = Mutex::new(());

const INJECTED: &str = "panic: index 23840 not in 0 .. 23039 (injected) at crates/dingbat-ios/src/api.rs:";

/// A writable copy of a ROM from tests/roms (the core writes its save beside it).
fn staged(name: &str, dir: &str) -> String {
    let tmp: PathBuf = std::env::temp_dir().join(dir);
    std::fs::create_dir_all(&tmp).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/roms").join(name);
    let dst = tmp.join(name);
    std::fs::copy(&src, &dst).unwrap();
    let _ = std::fs::remove_file(dst.with_extension("sav"));
    dst.to_string_lossy().into_owned()
}

fn run(st: &mut State, frames: usize) {
    for _ in 0..frames {
        dingbat_run_frame(st);
    }
}

#[test]
fn a_panic_in_a_frame_faults_the_core() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let rom = staged("lcdflicker.gb", "dingbat_ios_panic_fault");
    with_state(|st| {
        dingbat_init(st);
        dingbat_set_rewind(st, 1, 0);
        assert_eq!(dingbat_load_rom(st, &rom, None), 0);
        run(st, 150);
        dingbat_debug_fault_after(st, 30);
        run(st, 31);
        assert_eq!(dingbat_fault(st), 1, "the injected panic faults the core");
        let msg = dingbat_fault_message(st);
        assert!(msg.starts_with(INJECTED), "the message names the panic and where: {msg}");
        assert_eq!((dingbat_fault_frame(st), dingbat_fault_count(st), dingbat_fault_same(st)), (180, 1, 0));

        let (frame, picture) = (st.clip_frame_index, framebuffer_vec(st));
        dingbat_run_frame(st);
        dingbat_run_frame_ahead(st, 2);
        assert_eq!(st.clip_frame_index, frame, "a faulted core runs no frames");
        assert_eq!(framebuffer_vec(st), picture);
        assert_eq!(dingbat_state_size(st), 0, "and gives no state");

        // Going back clears it; the same frames reach the same panic again.
        assert!(dingbat_fault_go_back(st, 1) >= 1);
        assert_eq!(dingbat_fault(st), 0, "going back clears the fault");
        assert!(st.clip_frame_index <= 120);
        run(st, (180 - st.clip_frame_index) as usize);
        assert_eq!(dingbat_fault(st), 0, "and the game runs");
        run(st, 1);
        assert_eq!(dingbat_fault(st), 1, "a second fault");
        assert!(dingbat_fault_message(st).starts_with(INJECTED));
        assert_eq!((dingbat_fault_frame(st), dingbat_fault_count(st), dingbat_fault_same(st)), (180, 2, 1));

        // Reset and reload clear it too.
        dingbat_debug_fault_after(st, -1);
        assert_eq!(dingbat_reset(st), 0);
        assert_eq!(dingbat_fault(st), 0, "a reset clears the fault");
        let frame = st.clip_frame_index;
        run(st, 30);
        assert_eq!((dingbat_fault(st), st.clip_frame_index), (0, frame + 30), "the reset game runs");
        dingbat_debug_fault_after(st, 5);
        run(st, 6);
        assert_eq!(dingbat_fault(st), 1);
        assert_eq!(dingbat_load_rom(st, &rom, None), 0);
        assert_eq!(dingbat_fault(st), 0, "a load clears the fault");
        run(st, 30);
        assert_eq!(dingbat_fault(st), 0, "the reloaded game runs");
        assert!(dingbat_state_size(st) > 0, "and gives states again");

        // Under run-ahead too, and the frame is not left marked as one.
        dingbat_debug_fault_after(st, 0);
        dingbat_run_frame_ahead(st, 2);
        assert_eq!(dingbat_fault(st), 1, "run-ahead's canonical frame");
        assert!(!st.ahead_frame);
        dingbat_unload(st, 1);
    });
}

#[test]
fn a_panic_anywhere_in_an_export_faults_the_core() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let rom = staged("lcdflicker.gb", "dingbat_ios_panic_export");
    with_state(|st| {
        dingbat_init(st);
        assert_eq!(dingbat_load_rom(st, &rom, None), 0);
        run(st, 10);
    });
    // What exports.rs runs each export's body in, with a panic outside any
    // guard_core: the export's fallback comes back.
    let r = exported(-7, || {
        with_state(|st| {
            dingbat_run_frame(st);
            if st.clip_frame_index > 0 {
                panic!("outside the frame");
            }
            0
        })
    });
    assert_eq!(r, -7);
    with_state(|st| {
        let msg = dingbat_fault_message(st);
        assert!(msg.starts_with("panic: outside the frame at crates/dingbat-ios/tests/panic_fault.rs:"), "{msg}");
        let frame = st.clip_frame_index;
        run(st, 5);
        assert_eq!(st.clip_frame_index, frame, "a faulted core runs no frames");
        assert_eq!(dingbat_reset(st), 0);
        run(st, 5);
        assert_eq!(dingbat_fault(st), 0, "and a reset clears it");
        dingbat_unload(st, 1);
    });
}

#[test]
fn a_panic_on_a_raster_thread_faults_instead_of_hanging() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    with_state(dingbat_init);
    // A polygon whose vertices are not there: every band panics, the
    // caller's and each worker's, and the scope hands the panic back.
    let poly = Polygon { first: 1 << 20, count: 3, ymin: 0, ymax: 191, ..Default::default() };
    let mut raster = Raster::default();
    raster.set_threads(4);
    let (mut r, vram) = (new_renderer(), new_vram());
    let t = Instant::now();
    let got = exported(-1, || {
        render_frame::<1>(&mut r, &vram, &[poly], &[], 0, 0, &mut raster);
        0
    });
    assert_eq!(got, -1);
    assert!(t.elapsed() < Duration::from_secs(10));
    with_state(|st| {
        let msg = dingbat_fault_message(st);
        assert!(msg.starts_with("panic: ") && msg.contains("src/nds/gpu3d/render.rs:"), "{msg}");
        dingbat_unload(st, 1);
        assert_eq!(dingbat_fault(st), 0);
    });
}
