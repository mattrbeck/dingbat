//! Clip-capture replay determinism (port of tests/clip_replay_test.nim). The
//! clip exporter keeps one compressed state anchor per second plus a
//! 2-byte-per-frame input log and RE-EMULATES a requested range, which is
//! only a clip of what happened if the replay is bit-identical. Run a core
//! live hashing every frame, replay an interior range from the anchor+input
//! log, and require every frame to match on the whole SERIALIZED MACHINE
//! STATE. Two negative controls (wrong anchor; one flipped button bit on an
//! input-sensitive ROM) stop it passing vacuously.
//!
//! Convention: the anchor at frame F is the state BEFORE frame F steps,
//! inputs[F] is the mask held DURING frame F, and anchors are stored deflated.
//!   cargo build --profile testrel -p dingbat-tests --bin clip_replay_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::input::Input;
use dingbat_core::common::serialize::StateError;
use dingbat_core::common::test_output::new_test_output;
use dingbat_core::{gb, gba};

// PORT: zippy compress(BestSpeed, dfZlib) / uncompress(dfZlib) -> miniz_oxide
// zlib level 1 / decompress_to_vec_zlib.
fn compress(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 1)
}

fn uncompress(data: &[u8]) -> Result<Vec<u8>, String> {
    miniz_oxide::inflate::decompress_to_vec_zlib(data).map_err(|e| format!("{:?}", e.status))
}

const Frames: isize = 420; // live frames to run
const AnchorEvery: isize = 60; // the shipping CLIP_SNAP_INTERVAL
const RangeStart: isize = 155; // deliberately NOT on an anchor: exercises the pre-roll
const RangeEnd: isize = 390;

fn check(failures: &mut isize, cond: bool, msg: &str) {
    if !cond {
        println!("FAIL: {}", msg);
        *failures += 1;
    }
}

fn fnv(s: &[u8]) -> u64 {
    let mut result = 0xcbf29ce484222325u64;
    for &c in s {
        result = (result ^ c as u64) * 0x100000001b3u64;
    }
    result
}

/// FNV-1a over the framebuffer. Any pixel differing anywhere changes it.
fn fbHash(fb: &[u16]) -> u64 {
    let mut result = 0xcbf29ce484222325u64;
    for &v in fb {
        result = (result ^ v as u64) * 0x100000001b3u64;
    }
    result
}

/// A deterministic, busy input pattern: buttons come and go at coprime
/// periods so the replay has real transitions to reproduce rather than a
/// constant mask (which every broken replay would also reproduce).
fn scriptMask(frame: isize) -> u16 {
    let mut m: u16 = 0;
    if (frame / 7) % 3 == 0 {
        m |= 1u16 << Input::A.ord();
    }
    if (frame / 11) % 4 == 0 {
        m |= 1u16 << Input::B.ord();
    }
    if (frame / 13) % 5 == 0 {
        m |= 1u16 << Input::RIGHT.ord();
    }
    if (frame / 17) % 5 == 1 {
        m |= 1u16 << Input::DOWN.ord();
    }
    if (frame / 23) % 7 == 0 {
        m |= 1u16 << Input::START.ord();
    }
    if (frame / 29) % 6 == 0 {
        m |= 1u16 << Input::SELECT.ord();
    }
    m
}

// PORT: Nim's generic over the two machine types (no common base) -> a trait
// the two machines implement, naming the core procs the test calls.
trait ClipEmu {
    fn set_test_output(&mut self);
    fn post_init(&mut self);
    fn handle_input(&mut self, i: Input, pressed: bool);
    fn step_frame(&mut self);
    fn state_payload(&mut self) -> Vec<u8>;
    fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError>;
    fn framebuffer(&self) -> &[u16];
}

impl ClipEmu for gb::Gb {
    fn set_test_output(&mut self) {
        self.test_output = Some(Box::new(new_test_output()));
    }
    fn post_init(&mut self) {
        gb::post_init(self);
    }
    fn handle_input(&mut self, i: Input, pressed: bool) {
        gb::handle_input(self, i, pressed);
    }
    fn step_frame(&mut self) {
        gb::step_frame(self);
    }
    fn state_payload(&mut self) -> Vec<u8> {
        gb::state_payload(self)
    }
    fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        gb::apply_state_payload(self, payload)
    }
    fn framebuffer(&self) -> &[u16] {
        &self.ppu.framebuffer
    }
}

impl ClipEmu for gba::Gba {
    fn set_test_output(&mut self) {
        self.test_output = Some(Box::new(new_test_output()));
    }
    fn post_init(&mut self) {
        gba::post_init(self).expect("post_init");
    }
    fn handle_input(&mut self, i: Input, pressed: bool) {
        gba::handle_input(self, i, pressed);
    }
    fn step_frame(&mut self) {
        gba::step_frame(self);
    }
    fn state_payload(&mut self) -> Vec<u8> {
        gba::state_payload(self)
    }
    fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        gba::apply_state_payload(self, payload)
    }
    fn framebuffer(&self) -> &[u16] {
        &self.ppu.framebuffer
    }
}

fn applyMask<T: ClipEmu>(e: &mut T, mask: u16) {
    for i in 0..=(Input::COUNT as isize - 1) {
        e.handle_input(Input::from_ord(i).unwrap(), (mask & (1u16 << i)) != 0);
    }
}

fn countDistinct(hs: &[u64]) -> isize {
    let mut result = 0;
    let mut seen: Vec<u64> = Vec::new();
    for &h in hs {
        if !seen.contains(&h) {
            seen.push(h);
            result += 1;
        }
    }
    result
}

/// `hasPicture`: the ROM animates, so the framebuffer comparison constrains
/// something. `readsInput`: the ROM's state depends on WHICH buttons are
/// held, so the wrong-input control is meaningful.
fn clipCase<T: ClipEmu>(failures: &mut isize, lbl: &str, emu: &mut T, hasPicture: bool, readsInput: bool) {
    emu.set_test_output();
    emu.post_init();

    let mut liveHash: Vec<u64> = vec![0; Frames as usize]; // framebuffer
    let mut stateHash: Vec<u64> = vec![0; Frames as usize]; // whole machine
    let mut inputs: Vec<u16> = vec![0; Frames as usize];
    let mut anchors: Vec<(isize, Vec<u8>)> = Vec::new();

    // --- live run: exactly what clip_note_frame + loop_tick do, in order -----
    for f in 0..Frames {
        if f % AnchorEvery == 0 {
            anchors.push((f, compress(&emu.state_payload())));
        }
        inputs[f as usize] = scriptMask(f);
        applyMask(emu, inputs[f as usize]);
        emu.step_frame();
        liveHash[f as usize] = fbHash(emu.framebuffer());
        stateHash[f as usize] = fnv(&emu.state_payload());
    }

    let liveStash = emu.state_payload();
    let liveEndHash = fbHash(emu.framebuffer());

    let distinctFrames = countDistinct(&liveHash);
    let distinctStates = countDistinct(&stateHash);
    if hasPicture {
        check(
            failures,
            distinctFrames > 1,
            &(format!("{}: the live run never changed the screen — the framebuffer ", lbl)
                + "comparison would pass vacuously"),
        );
    }
    check(
        failures,
        distinctStates > Frames / 2,
        &(format!("{}: only {} distinct machine states over {} ", lbl, distinctStates, Frames)
            + "frames — the state comparison is not constraining much"),
    );

    // Negative control 1: replaying from the PREVIOUS anchor is a shifted
    // history and must be caught on every ROM whose state evolves.
    {
        let probe = anchors[anchors.len() - 1].clone();
        let wrong = anchors[anchors.len() - 1 - 1].clone();
        emu.apply_state_payload(&uncompress(&wrong.1).unwrap()).unwrap();
        let mut diverged = false;
        for f in probe.0..Frames {
            applyMask(emu, inputs[f as usize]);
            emu.step_frame();
            if fnv(&emu.state_payload()) != stateHash[f as usize] {
                diverged = true;
                break;
            }
        }
        check(
            failures,
            diverged,
            &(format!("{}: NEGATIVE CONTROL — replaying from the WRONG anchor still ", lbl)
                + "matched the live run, so this test cannot detect divergence"),
        );
    }

    // Negative control 2: one wrong button bit, on a ROM that reads the keypad;
    // proves the input log is load-bearing.
    if readsInput {
        let probe = anchors[anchors.len() - 1].clone();
        emu.apply_state_payload(&uncompress(&probe.1).unwrap()).unwrap();
        let mut diverged = false;
        for f in probe.0..Frames {
            applyMask(emu, if f == probe.0 { inputs[f as usize] ^ 1u16 } else { inputs[f as usize] });
            emu.step_frame();
            if fnv(&emu.state_payload()) != stateHash[f as usize] {
                diverged = true;
                break;
            }
        }
        check(
            failures,
            diverged,
            &(format!("{}: NEGATIVE CONTROL — a replay fed one wrong button bit ", lbl)
                + "still matched the live run, so the input log is not being tested"),
        );
    }

    // --- the replay clip_begin performs -------------------------------------
    let mut pick = 0usize;
    for i in 0..anchors.len() {
        if anchors[i].0 <= RangeStart {
            pick = i;
        } else {
            break;
        }
    }
    check(
        failures,
        anchors[pick].0 <= RangeStart && RangeStart - anchors[pick].0 < AnchorEvery,
        &(format!("{}: anchor pick {} is not the newest one ", lbl, anchors[pick].0)
            + &format!("at or before {}", RangeStart)),
    );

    let mut restored = false;
    // PORT: try/except CatchableError over uncompress + apply_state_payload.
    match uncompress(&anchors[pick].1).and_then(|p| emu.apply_state_payload(&p).map_err(|e| e.to_string())) {
        Ok(()) => restored = true,
        Err(msg) => check(
            failures,
            false,
            &(format!("{}: anchor {} would not load: ", lbl, anchors[pick].0) + &msg),
        ),
    }
    if !restored {
        return;
    }

    let mut mismatch: isize = -1;
    let mut mismatchKind = "";
    let mut compared: isize = 0;
    for f in anchors[pick].0..RangeEnd {
        applyMask(emu, inputs[f as usize]);
        emu.step_frame();
        compared += 1;
        if fnv(&emu.state_payload()) != stateHash[f as usize] {
            mismatch = f;
            mismatchKind = "machine state";
            break;
        }
        if fbHash(emu.framebuffer()) != liveHash[f as usize] {
            mismatch = f;
            mismatchKind = "framebuffer";
            break;
        }
    }
    check(
        failures,
        mismatch < 0,
        &(format!("{}: replay diverged ({}) at frame {} ", lbl, mismatchKind, mismatch)
            + &format!("(anchor {}, pre-roll to {}, end {})", anchors[pick].0, RangeStart, RangeEnd)),
    );
    check(failures, compared >= RangeEnd - RangeStart, &format!("{}: replay only covered {} frames", lbl, compared));

    // clip_tick restores the live state when the range runs out; if that were
    // lossy the player would silently resume from the past.
    emu.apply_state_payload(&liveStash).unwrap();
    check(failures, emu.state_payload() == liveStash, &format!("{}: live-state restore did not round-trip", lbl));
    check(
        failures,
        fbHash(emu.framebuffer()) == liveEndHash,
        &format!("{}: live-state restore did not bring back the live frame", lbl),
    );

    println!(
        "{}",
        format!("{}: {} frames replayed bit-identically ", lbl, compared)
            + &format!("({} distinct live frames, {} distinct ", distinctFrames, distinctStates)
            + &format!("states, anchor {} -> {})", anchors[pick].0, RangeEnd)
    );
}

fn main() {
    let mut failures: isize = 0;
    let roms = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/roms");

    // gbaedge animates but idles waiting for START, so a stray UP changes
    // nothing and the input control would be a false alarm.
    clipCase(
        &mut failures,
        "GBA gbaedge",
        &mut *gba::new_gba("", &format!("{}/gbaedge.gba", roms), false, true, false).expect("new_gba"),
        true,
        false,
    );
    // inputrec folds every KEYINPUT sample into a time-weighted accumulator, so
    // its state depends on the exact input timeline. It draws nothing.
    clipCase(
        &mut failures,
        "GBA inputrec",
        &mut *gba::new_gba("", &format!("{}/inputrec.gba", roms), false, true, false).expect("new_gba"),
        false,
        true,
    );
    clipCase(
        &mut failures,
        "GB gbedge",
        &mut *gb::new_gb("", &format!("{}/gbedge.gb", roms), true, false, false, false).expect("new_gb"),
        true,
        true,
    );

    if failures > 0 {
        println!("clip replay: {} check(s) FAILED", failures);
        std::process::exit(1);
    }
    println!("clip replay: all checks passed");
}
