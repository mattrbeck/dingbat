//! Machines move between threads: no Nim counterpart (the Nim build has no
//! threads). For each core:
//! - a machine built on the main thread, moved to a spawned thread for some
//!   frames, then moved back for more, ends in the state of one that ran
//!   every frame on the main thread;
//! - two machines stepping on two threads at once give, frame by frame, the
//!   state hashes they give stepped one after the other on one thread;
//! - a linked DS pair (an AirLink) moved to another thread runs as at home.
//! Host settings (the pinned clock, the time zone hook, the GB netplay clock)
//! set on the main thread reach a spawned thread. A rewind ring working off
//! the emulation thread gives back, at every step of a scripted run, what an
//! inline ring does.
//!
//!   ./thread_move_test [rom ...]   (.gb/.gbc/.gba/.nds; default: the
//!   committed tests/roms ones and $DINGBAT_NDS_ROMS, ~/.cache/dingbat-nds/roms)
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals)]

use dingbat_core::common::host::{set_unix_now_override, unix_now};
use dingbat_core::common::rewind::{Rewind, RewindThumb, new_rewind};
use dingbat_core::common::serialize::fnv1a;
use dingbat_core::gb;
use dingbat_core::gba;
use dingbat_core::gba::rtc_calendar::{local_zone_offset, set_local_zone_offset_hook, to_calendar_seconds};
use dingbat_core::nds::air::{firmware_with_mac, new_air_link};
use dingbat_core::nds::nds::new_nds;
use dingbat_core::nds::{self, AirLink, Nds, NdsBoot, boot};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};

static FAILURES: AtomicIsize = AtomicIsize::new(0);

fn check(cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {msg}");
    } else {
        println!("  [FAIL] {msg}");
        FAILURES.fetch_add(1, Ordering::Relaxed);
    }
}

/// A machine as the test drives it: one frame, and a hash of everything it
/// saves plus what it shows.
trait Machine: Send + 'static {
    fn frame(&mut self);
    fn hash(&mut self) -> u32;
}

fn hash_screen(h: u32, px: &[u16]) -> u32 {
    let mut b = Vec::with_capacity(px.len() * 2);
    for p in px {
        b.extend_from_slice(&p.to_le_bytes());
    }
    fnv1a(&b) ^ h.rotate_left(7)
}

impl Machine for Box<gb::Gb> {
    fn frame(&mut self) {
        self.step_frame();
    }
    fn hash(&mut self) -> u32 {
        hash_screen(fnv1a(&self.state_payload()), &self.ppu.framebuffer)
    }
}

impl Machine for Box<gba::Gba> {
    fn frame(&mut self) {
        self.step_frame();
    }
    fn hash(&mut self) -> u32 {
        hash_screen(fnv1a(&self.state_payload()), &self.ppu.framebuffer)
    }
}

impl Machine for Box<Nds> {
    fn frame(&mut self) {
        self.run_frame();
    }
    fn hash(&mut self) -> u32 {
        let h = hash_screen(fnv1a(&self.state_payload(false)), &self.gpu.top);
        hash_screen(h, &self.gpu.bottom)
    }
}

impl Machine for AirLink {
    fn frame(&mut self) {
        self.run_frames(1);
    }
    fn hash(&mut self) -> u32 {
        let mut h = 0u32;
        for m in self.machines.iter_mut() {
            h = h.rotate_left(5) ^ m.hash();
        }
        h
    }
}

fn run<M: Machine>(m: &mut M, frames: isize) -> Vec<u32> {
    (0..frames)
        .map(|_| {
            m.frame();
            m.hash()
        })
        .collect()
}

/// One machine: `a` frames on a spawned thread, `b` back on this one,
/// against `a + b` frames all here.
fn moved<M: Machine>(label: &str, make: &dyn Fn() -> M, a: isize, b: isize) {
    let mut home = make();
    let want = run(&mut home, a + b);
    let away = make();
    let (away, first) = std::thread::spawn(move || {
        let mut m = away;
        let h = run(&mut m, a);
        (m, h)
    })
    .join()
    .expect("the spawned thread ran");
    let mut back = away;
    let mut got = first;
    got.extend(run(&mut back, b));
    let same = got == want;
    let diverged = got.iter().zip(want.iter()).position(|(x, y)| x != y);
    check(
        same,
        &format!(
            "{label}: built here, {a} frames on another thread, {b} back here = {} frames here{}",
            a + b,
            match diverged {
                Some(f) => format!(" (first differs at frame {f})"),
                None => String::new(),
            }
        ),
    );
}

/// Two machines: one after the other on this thread, then both at once on
/// two threads.
fn side_by_side<M: Machine>(label: &str, make_a: &dyn Fn() -> M, make_b: &dyn Fn() -> M, frames: isize) {
    let (mut a, mut b) = (make_a(), make_b());
    let want_a = run(&mut a, frames);
    let want_b = run(&mut b, frames);
    let (a, b) = (make_a(), make_b());
    let (got_a, got_b) = std::thread::scope(|s| {
        let ta = s.spawn(move || {
            let mut a = a;
            run(&mut a, frames)
        });
        let tb = s.spawn(move || {
            let mut b = b;
            run(&mut b, frames)
        });
        (ta.join().expect("thread a"), tb.join().expect("thread b"))
    });
    check(
        got_a == want_a && got_b == want_b,
        &format!("{label}: two machines on two threads at once = one after the other ({frames} frames each)"),
    );
}

fn zone_hook(unix: i64) -> i64 {
    // any offset a host could give, distinct from UTC
    3600 + unix % 2
}

fn host_settings() {
    println!("host settings set here, read on another thread");
    set_unix_now_override(Some(1_234_567_890));
    set_local_zone_offset_hook(Some(zone_hook));
    gb::enable_deterministic_gb_rtc(1_111_111_111);
    let (now, zone, gb_now) =
        std::thread::spawn(|| (unix_now(), local_zone_offset(10), gb::gb_rtc_now())).join().unwrap();
    check(now == 1_234_567_890, "the pinned clock");
    check(zone == 3600, "the time zone hook");
    check(gb_now == 1_111_111_111, "the GB netplay clock");
    set_unix_now_override(None);
    set_local_zone_offset_hook(None);
    gb::gbRtcNowOverride.set(-1);
}

// ---- the rewind ring off the emulation thread

struct Xorshift(u32);

impl Xorshift {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n.max(1)
    }
}

/// Everything a ring gives back: sizes, IDs, every snapshot and picture.
fn ring_view(rw: &Rewind, whole: bool) -> Vec<u8> {
    let mut v = Vec::new();
    let b = rw.mem_breakdown();
    for x in [rw.len(), b.deltas, b.latest, b.thumbs, b.keyframes, rw.oldest_id(), rw.newest_id(), rw.thumb_count()] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.push(rw.push_next() as u8);
    if whole {
        for i in 0..=rw.len() {
            v.extend_from_slice(&fnv1a(&rw.snapshot_at(i).unwrap()).to_le_bytes());
            v.extend_from_slice(&rw.id_at_index(i).to_le_bytes());
        }
        for i in 0..rw.thumb_count() {
            let t = rw.thumb_at(i);
            v.extend_from_slice(&fnv1a(&t.pixels).to_le_bytes());
            v.extend_from_slice(&rw.thumb_id(i).to_le_bytes());
        }
    }
    v
}

/// One ring inline, one off the emulation thread, the same scripted run of
/// pushes (through maybe_push, with and without a thumbnail proc), pops,
/// commits to a moment, clears, a move back inline and out again, compared
/// after every step. A thumbnail every third push and a stretch of pushes
/// alone, so the cadence the two sides keep apart has to stay in step.
fn rewind_off_thread() {
    println!("rewind ring off the emulation thread");
    const INTERVAL: isize = 20; // thumbs_per_second(20) = 3
    let mut inline = new_rewind(96 * 1024, INTERVAL, 7);
    inline.set_background(false);
    let mut away = new_rewind(96 * 1024, INTERVAL, 7);
    away.set_background(true);
    check(away.background() && !inline.background(), "the ring has a worker");
    let mut mem = vec![0u8; 24 * 1024];
    let mut rng = Xorshift(0x1234_5678);
    for b in mem.iter_mut() {
        *b = rng.next() as u8;
    }
    let (mut calls_inline, mut calls_away) = (0, 0);
    let (mut same_steps, mut same_whole, mut same_results) = (true, true, true);
    let mut first_bad = -1isize;
    for step in 0..3000isize {
        for _ in 0..(mem.len() / 100) {
            let i = rng.below(mem.len() as u32) as usize;
            mem[i] = rng.next() as u8;
        }
        let picture = RewindThumb { w: 16, h: 8, pixels: mem[..256].to_vec() };
        let op = if (1500..2000).contains(&step) { 0 } else { rng.below(100) };
        if op < 80 {
            let with_thumb = op % 8 != 7;
            for (rw, calls) in [(&mut inline, &mut calls_inline), (&mut away, &mut calls_away)] {
                let mut payload = |m: &mut Vec<u8>| m.clone();
                let mut thumb = |_: &mut Vec<u8>| {
                    *calls += 1;
                    picture.clone()
                };
                // a push every INTERVAL frames, as a front end calls it
                for _ in 0..INTERVAL {
                    let thumb: Option<&mut dyn FnMut(&mut Vec<u8>) -> RewindThumb> =
                        if with_thumb { Some(&mut thumb) } else { None };
                    rw.maybe_push(&mut mem, &mut payload, thumb);
                }
            }
        } else if op < 88 {
            same_results &= inline.pop() == away.pop();
        } else if op < 94 {
            let k = rng.below(inline.thumb_count().max(1) as u32) as isize;
            let id = inline.thumb_id(k);
            same_results &= id == away.thumb_id(k);
            same_results &= inline.rewind_to_id(id) == away.rewind_to_id(id);
        } else if op < 96 {
            inline.clear();
            away.clear();
        } else {
            // inline and back out: the ring moves with its history
            away.set_background(false);
            same_results &= !away.background();
            away.set_background(true);
        }
        let ok = ring_view(&inline, false) == ring_view(&away, false);
        let whole_ok = step % 50 != 0 || ring_view(&inline, true) == ring_view(&away, true);
        if (!ok || !whole_ok) && first_bad < 0 {
            first_bad = step;
        }
        same_steps &= ok;
        same_whole &= whole_ok;
    }
    let tail = if first_bad >= 0 { format!(" (first differs at step {first_bad})") } else { String::new() };
    check(same_steps, &format!("sizes and IDs equal after each of 3000 steps{tail}"));
    check(same_whole, "every snapshot and picture equal every 50 steps");
    check(same_results, "pops and commits give the same payloads");
    check(calls_inline == calls_away && calls_inline > 0, "the thumbnail proc runs as often");
    check(away.clone().background() == false && ring_view(&away.clone(), true) == ring_view(&inline, true), "a copy");
    // dropped with work still queued: cancelled, nothing hangs
    let mut busy = new_rewind(64 * 1024 * 1024, 1, 1);
    busy.set_background(true);
    for i in 0..8u8 {
        busy.push(vec![i; 1 << 20], None);
    }
    drop(busy);
    check(true, "a ring dropped with work queued");
}

fn repo_roms() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/roms")
}

fn nds_roms() -> PathBuf {
    match std::env::var("DINGBAT_NDS_ROMS") {
        Ok(d) => PathBuf::from(d),
        Err(_) => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".cache/dingbat-nds/roms"),
    }
}

/// A private copy: the cores write saves beside the ROM.
fn copy_rom(src: &Path, tmp: &Path, i: usize) -> Option<String> {
    if !src.is_file() {
        println!("  (missing {}, skipped)", src.display());
        return None;
    }
    let dst = tmp.join(format!("{i}_{}", src.file_name().unwrap().to_string_lossy()));
    std::fs::copy(src, &dst).ok()?;
    Some(dst.to_string_lossy().into_owned())
}

fn gb_maker(path: String) -> impl Fn() -> Box<gb::Gb> {
    move || {
        let mut g = gb::new_gb("", &path, true, false, false, false).expect("new_gb");
        g.post_init();
        g.cartridge.sav_path = String::new();
        g
    }
}

fn gba_maker(path: String) -> impl Fn() -> Box<gba::Gba> {
    move || {
        let mut g = gba::new_gba("", &path, false, true, false).expect("new_gba");
        g.post_init().expect("post_init");
        g.enable_deterministic_rtc(1_700_000_000);
        g.storage.memory.fill(0xFF);
        g.storage.save_path = String::new();
        g
    }
}

fn nds_maker(path: String) -> impl Fn() -> Box<Nds> {
    let rom = std::fs::read(&path).expect("DS ROM");
    move || {
        let mut n = new_nds(rom.clone(), vec![], vec![], vec![], true, NdsBoot::nbDirect);
        n.set_fixed_clock(to_calendar_seconds(2004, 1, 1, 0, 0, 0));
        n
    }
}

fn air_maker(path: String) -> impl Fn() -> AirLink {
    let rom = std::fs::read(&path).expect("DS ROM");
    let fw = boot::synth_firmware();
    let mut mac2 = [0u8; 6];
    mac2.copy_from_slice(&fw[0x36..0x3C]);
    mac2[5] ^= 0x5A;
    let fw2 = firmware_with_mac(&fw, mac2);
    move || {
        let make = |fw: Vec<u8>| {
            let mut n = new_nds(rom.clone(), vec![], vec![], fw, false, NdsBoot::nbDirect);
            n.set_fixed_clock(to_calendar_seconds(2004, 1, 1, 0, 0, 0));
            n
        };
        let mut host = make(fw.clone());
        host.set_button(nds::nbA, true);
        new_air_link(vec![host, make(fw2.clone())])
    }
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let roms: Vec<PathBuf> = if !args.is_empty() {
        args
    } else {
        let r = repo_roms();
        let d = nds_roms();
        vec![
            r.join("gbhdmatest.gbc"),
            r.join("sgbtest.gb"),
            r.join("gbaedge.gba"),
            r.join("semiobjwin.gba"),
            d.join("3d/3d_sort.nds"),
            d.join("snd_suite.nds"),
        ]
    };
    let tmp = std::env::temp_dir().join(format!("dingbat_thread_move_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();

    host_settings();
    rewind_off_thread();

    let mut by_core: [Vec<String>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (i, r) in roms.iter().enumerate() {
        let core = match ext(r).as_str() {
            "gb" | "gbc" => 0,
            "gba" => 1,
            "nds" => 2,
            _ => continue,
        };
        if let Some(p) = copy_rom(r, &tmp, i) {
            by_core[core].push(p);
        }
    }

    println!("GB");
    for p in &by_core[0] {
        moved(&format!("gb {}", base(p)), &gb_maker(p.clone()), 300, 120);
    }
    if by_core[0].len() >= 2 {
        side_by_side("gb", &gb_maker(by_core[0][0].clone()), &gb_maker(by_core[0][1].clone()), 300);
    }
    println!("GBA");
    for p in &by_core[1] {
        moved(&format!("gba {}", base(p)), &gba_maker(p.clone()), 300, 120);
    }
    if by_core[1].len() >= 2 {
        side_by_side("gba", &gba_maker(by_core[1][0].clone()), &gba_maker(by_core[1][1].clone()), 300);
    }
    println!("DS");
    for p in &by_core[2] {
        moved(&format!("ds {}", base(p)), &nds_maker(p.clone()), 120, 60);
    }
    if by_core[2].len() >= 2 {
        side_by_side("ds", &nds_maker(by_core[2][0].clone()), &nds_maker(by_core[2][1].clone()), 120);
    }
    let link_rom = nds_roms().join("wifi_link.nds");
    if let Some(p) = copy_rom(&link_rom, &tmp, 99) {
        moved("ds wifi_link pair (AirLink)", &air_maker(p.clone()), 120, 60);
        side_by_side("ds wifi_link pairs", &air_maker(p.clone()), &air_maker(p), 120);
    }

    let _ = std::fs::remove_dir_all(&tmp);
    let failures = FAILURES.load(Ordering::Relaxed);
    if failures > 0 {
        println!("{failures} FAILED");
        std::process::exit(1);
    }
    println!("all passed");
}

fn base(p: &str) -> String {
    Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}
