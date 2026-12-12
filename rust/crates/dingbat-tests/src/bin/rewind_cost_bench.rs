//! What a rewind snapshot costs the emulation thread, split into its parts:
//! serialising the machine, capturing the thumbnail, and the ring's push
//! (XOR delta + pack, thumbnail pack, keyframe pack, eviction). No Nim
//! counterpart. The cadence is each front end's: every REWIND_INTERVAL
//! frames, a thumbnail; keyframes on GB/GBA, none on the DS.
//!   rewind_cost_bench <rom> [frames] [warmup]
//! DINGBAT_REWIND_THREAD=1 records through the off-thread ring instead, and
//! the "push" column is then the hand-over alone. The ring digest (every
//! snapshot and thumbnail it gives back, and its sizes) must not change.
//! The thumbnail is taken at every capture here (the ring keeps one in six).
//! Build: cargo build --release -p dingbat-tests --bin rewind_cost_bench
#![forbid(unsafe_code)]

use dingbat_core::common::rewind::*;
use dingbat_core::common::serialize::{bgr555_bytes, fnv1a};
use dingbat_core::gb;
use dingbat_core::gba;
use dingbat_core::gba::rtc_calendar::to_calendar_seconds;
use dingbat_core::nds::nds::new_nds;
use dingbat_core::nds::rewinding::new_nds_rewind;
use dingbat_core::nds::{Nds, NdsBoot};
use std::time::Instant;

trait Core {
    fn frame(&mut self);
    fn payload(&mut self) -> Vec<u8>;
    fn thumb(&mut self) -> RewindThumb;
    fn ring() -> Rewind;
}

impl Core for Box<gb::Gb> {
    fn frame(&mut self) {
        self.step_frame();
    }
    fn payload(&mut self) -> Vec<u8> {
        self.state_payload()
    }
    fn thumb(&mut self) -> RewindThumb {
        RewindThumb { w: 160, h: 144, pixels: bgr555_bytes(&self.ppu.framebuffer) }
    }
    fn ring() -> Rewind {
        new_rewind(REWIND_CAP_BYTES, REWIND_INTERVAL, REWIND_KEY_EVERY)
    }
}

impl Core for Box<gba::Gba> {
    fn frame(&mut self) {
        self.step_frame();
    }
    fn payload(&mut self) -> Vec<u8> {
        self.state_payload()
    }
    fn thumb(&mut self) -> RewindThumb {
        RewindThumb { w: 240, h: 160, pixels: bgr555_bytes(&self.ppu.framebuffer) }
    }
    fn ring() -> Rewind {
        new_rewind(REWIND_CAP_BYTES, REWIND_INTERVAL, REWIND_KEY_EVERY)
    }
}

impl Core for Box<Nds> {
    fn frame(&mut self) {
        // nds_rewind_frame: a frame that will be captured is drawn whole
        self.gpu.want_dots = true;
        self.run_frame();
    }
    fn payload(&mut self) -> Vec<u8> {
        self.state_payload(true)
    }
    fn thumb(&mut self) -> RewindThumb {
        self.nds_rewind_thumb()
    }
    fn ring() -> Rewind {
        new_nds_rewind(REWIND_CAP_BYTES)
    }
}

fn secs(t: Instant) -> f64 {
    t.elapsed().as_secs_f64()
}

fn bench<C: Core>(mut c: C, frames: usize, warmup: usize) {
    for _ in 0..warmup {
        c.frame();
    }
    let mut rw = C::ring();
    let threaded = rw.background();
    let (mut t_frame, mut t_ser, mut t_thumb, mut t_push) = (0.0, 0.0, 0.0, 0.0);
    let (mut worst_ser, mut worst_push) = (0.0f64, 0.0f64);
    let mut captures = 0usize;
    let mut bytes = 0usize;
    let t_all = Instant::now();
    for i in 0..frames {
        let t = Instant::now();
        c.frame();
        t_frame += secs(t);
        if (i + 1) % REWIND_INTERVAL as usize != 0 {
            continue;
        }
        captures += 1;
        let t = Instant::now();
        let p = c.payload();
        let s = secs(t);
        t_ser += s;
        worst_ser = worst_ser.max(s);
        bytes = p.len();
        let t = Instant::now();
        let th = c.thumb();
        t_thumb += secs(t);
        let t = Instant::now();
        let mut th = Some(th);
        let mut give = || th.take().unwrap_or_default();
        rw.push(p, Some(&mut give));
        let s = secs(t);
        t_push += s;
        worst_push = worst_push.max(s);
    }
    let t = Instant::now();
    let used = rw.mem_used();
    let t_wait = secs(t);
    let wall = secs(t_all);
    // what the ring gives back, to compare inline with off-thread
    let mut digest = Vec::new();
    for i in 0..rw.len() {
        digest.extend_from_slice(&fnv1a(&rw.snapshot_at(i).unwrap()).to_le_bytes());
    }
    for i in 0..rw.thumb_count() {
        digest.extend_from_slice(&fnv1a(&rw.thumb_at(i).pixels).to_le_bytes());
    }
    let b = rw.mem_breakdown();
    for v in [b.deltas, b.latest, b.thumbs, b.keyframes, rw.oldest_id(), rw.newest_id()] {
        digest.extend_from_slice(&v.to_le_bytes());
    }
    let ms = |x: f64, n: usize| x * 1000.0 / n.max(1) as f64;
    println!(
        "frames={frames} captures={captures} payload={bytes} B ring={:.2} MB ({} snapshots){}",
        used as f64 / 1048576.0,
        rw.len(),
        if threaded { "  [off-thread]" } else { "" }
    );
    println!("  frame         {:8.4} ms/frame", ms(t_frame, frames));
    println!(
        "  serialise     {:8.4} ms/capture (worst {:.4})  {:8.4} ms/frame",
        ms(t_ser, captures),
        worst_ser * 1000.0,
        ms(t_ser, frames)
    );
    println!(
        "  thumbnail     {:8.4} ms/capture               {:8.4} ms/frame",
        ms(t_thumb, captures),
        ms(t_thumb, frames)
    );
    println!(
        "  push          {:8.4} ms/capture (worst {:.4})  {:8.4} ms/frame",
        ms(t_push, captures),
        worst_push * 1000.0,
        ms(t_push, frames)
    );
    println!("  final wait    {:8.4} ms", t_wait * 1000.0);
    println!("  wall          {:8.4} ms/frame", ms(wall, frames));
    println!("  ring digest   {:08X}", fnv1a(&digest));
}

fn main() {
    // DINGBAT_FASTPACK_ZLIB=1: the ring on zlib, to compare with Apple's LZ4.
    if std::env::var_os("DINGBAT_FASTPACK_ZLIB").is_none() {
        dingbat_applepack::install();
    }
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: rewind_cost_bench <rom> [frames] [warmup]");
        std::process::exit(2);
    }
    let rom = &args[1];
    let frames: usize = args.get(2).map_or(2400, |s| s.parse().unwrap());
    let warmup: usize = args.get(3).map_or(300, |s| s.parse().unwrap());
    let lower = rom.to_ascii_lowercase();
    if lower.ends_with(".nds") {
        let mut n = new_nds(std::fs::read(rom).unwrap(), vec![], vec![], vec![], true, NdsBoot::Direct);
        n.set_fixed_clock(to_calendar_seconds(2004, 1, 1, 0, 0, 0));
        bench(n, frames, warmup);
    } else if lower.ends_with(".gba") {
        let mut g = gba::new_gba("", rom, false, true, false).expect("new_gba");
        g.post_init().expect("post_init");
        g.enable_deterministic_rtc(1_700_000_000);
        g.storage.save_path = String::new();
        bench(g, frames, warmup);
    } else {
        gb::enable_deterministic_gb_rtc(1_700_000_000);
        let mut g = gb::new_gb("", rom, true, false, false, false).expect("new_gb");
        g.post_init();
        g.cartridge.sav_path = String::new();
        bench(g, frames, warmup);
    }
}
