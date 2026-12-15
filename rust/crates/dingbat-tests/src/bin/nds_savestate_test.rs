//! Port of tests/nds_savestate_test.nim: DS save states (nds/savestate): a
//! state taken at an awkward moment -- mid-frame, with a DMA channel running,
//! GX FIFO entries queued, a card transfer in flight, sound channels playing
//! -- loaded into a fresh machine runs on to the same screens and sound as
//! the machine it was taken from, and saving it again gives the same bytes.
//! Plus the refusals: another game, damage, another layout, another BIOS,
//! and hostile values in the fields the core indexes or runs its clocks by.
//!
//! Test ROMs come from ${DINGBAT_NDS_ROMS:-~/.cache/dingbat-nds/roms}
//! (tests/nds/README.md); BIOS dumps from $DINGBAT_NDS_BIOS when set (the HLE
//! BIOS otherwise).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::serialize::{
    CoreKind, STATE_HEADER_SIZE, StateRejectKind, WholeRom, fnv1a_more, last_state_error, last_state_reject_kind,
    make_state_bytes_plain, pack_state, parse_state_thumbnail,
};
use dingbat_core::gba::rtc_calendar::to_calendar_seconds;
use dingbat_core::gba::types::StorageType::*;
use dingbat_core::nds::air::{firmware_with_mac, new_air_link};
use dingbat_core::nds::boot::synth_firmware;
use dingbat_core::nds::dma;
use dingbat_core::nds::gpu;
use dingbat_core::nds::gpu3d;
use dingbat_core::nds::nds::new_nds;
use dingbat_core::nds::savestate::{THUMB_H, THUMB_W, rom_identity};
use dingbat_core::nds::sched::{self, FRAME_CYCLES, MASTER_HZ};
use dingbat_core::nds::slot2;
use dingbat_core::nds::types::*;
use std::cell::Cell;
use std::path::Path;
use std::time::Instant;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        failures.set(failures.get() + 1);
    }
}

/// A ROM that is not there fails, or skips its case where only some of them
/// are built (CI: `DINGBAT_NDS_ROMS_PARTIAL=1`).
fn missing(rom: &str) {
    if std::env::var("DINGBAT_NDS_ROMS_PARTIAL").is_ok_and(|v| v == "1") {
        println!("  (no {rom}: skipped)");
    } else {
        check(false, &format!("missing {rom}"), "");
    }
}

/// Nim's `a / b` on paths: an empty head gives the tail alone.
fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{}{}", a, b)
    } else {
        format!("{}/{}", a, b)
    }
}

fn rom_dir() -> String {
    std::env::var("DINGBAT_NDS_ROMS")
        .unwrap_or_else(|_| join(&std::env::var("HOME").unwrap_or_default(), ".cache/dingbat-nds/roms"))
}

fn bios_dir() -> String {
    std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default()
}

fn file(p: &str) -> Vec<u8> {
    if p.len() == 0 || !Path::new(p).is_file() { Vec::new() } else { std::fs::read(p).unwrap() }
}

fn exists(p: &str) -> bool {
    Path::new(p).is_file()
}

fn machine(rom: &str, force_hle: bool, boot: NdsBoot, firmware: Vec<u8>) -> Box<Nds> {
    let bd = bios_dir();
    let b = if bd.len() > 0 { bd } else { String::new() };
    let fw = if firmware.len() > 0 { firmware } else { file(&join(&b, "firmware.bin")) };
    let mut result =
        new_nds(file(rom), file(&join(&b, "bios9.bin")), file(&join(&b, "bios7.bin")), fw, force_hle, boot);
    // the RTC on emulated time (as ndsrun --rtc): on the host clock two runs
    // read different times, and the clock's last-update time is saved
    let r = &mut *result;
    r.rtc.set_fixed_clock(&mut r.sched, to_calendar_seconds(2004, 1, 1, 0, 0, 0));
    // DINGBAT_RASTER_THREADS: the 3D rasteriser's threads (the results must
    // not change)
    r.gpu3d.set_raster_threads(std::env::var("DINGBAT_RASTER_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(1));
    result
}

fn m(rom: &str) -> Box<Nds> {
    machine(rom, false, NdsBoot::Direct, Vec::new())
}

fn u16_bytes(v: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 2);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

/// Both screens after every frame and all the sound, hashed together.
fn run_hash(n: &mut Nds, frames: isize) -> u32 {
    let mut result = 0x811C9DC5u32;
    for _ in 0..frames {
        n.run_frame();
        result = fnv1a_more(result, &u16_bytes(&n.gpu.top[..256 * 192]));
        result = fnv1a_more(result, &u16_bytes(&n.gpu.bottom[..256 * 192]));
        let s = n.spu.take_samples();
        if s.len() > 0 {
            let mut b = Vec::with_capacity(s.len() * 4);
            for x in &s {
                b.extend_from_slice(&x.to_le_bytes());
            }
            result = fnv1a_more(result, &b);
        }
    }
    result
}

/// Run in 64-cycle slices until `cond` holds between two of them.
fn step_until(n: &mut Nds, cond: fn(&mut Nds) -> bool, limit_frames: isize) -> bool {
    let limit = n.sched.now + limit_frames as i64 * FRAME_CYCLES as i64;
    while n.sched.now < limit {
        if cond(n) {
            return true;
        }
        let t = n.sched.now + 61;
        n.run_until(t); // odd steps: land anywhere in a slice
    }
    false
}

struct Case {
    name: &'static str,
    rom: &'static str,
    /// whole frames before the awkward part
    frames: isize,
    /// what the state catches
    moment: &'static str,
    /// step until this holds (None: mid-frame)
    cond: Option<fn(&mut Nds) -> bool>,
    /// pokes the machine first (None: none)
    setup: Option<fn(&mut Nds)>,
    /// supplies both machines (a slot-2 cart...)
    prep: Option<fn(&mut Nds)>,
    /// NdsBoot::Firmware: needs the dumps
    boot: NdsBoot,
}

impl Default for Case {
    fn default() -> Self {
        Case { name: "", rom: "", frames: 0, moment: "", cond: None, setup: None, prep: None, boot: NdsBoot::Direct }
    }
}

/// A geometry-FIFO DMA (mode 7) of 1000 words behind a pending
/// SWAP_BUFFERS: the FIFO fills past half and the channel stops
/// mid-block until the V-blank swap drains it.
fn gx_dma_setup(n: &mut Nds) {
    <Arm9Bus as ArmBus>::write32(n, 0x0400_0304u32, 0x820F); // fb_both powers 2D only
    for i in 0u32..1000 {
        <Arm9Bus as ArmBus>::write32(n, 0x0220_0000u32 + 4 * i, 0x1515_1515u32); // MTX_IDENTITY x4
    }
    <Arm9Bus as ArmBus>::write32(n, 0x0400_0540u32, 0); // SWAP_BUFFERS
    <Arm9Bus as ArmBus>::write32(n, 0x0400_00D4u32, 0x0220_0000u32); // DMA3 source
    <Arm9Bus as ArmBus>::write32(n, 0x0400_00D8u32, 0x0400_0400u32); // GXFIFO
    <Arm9Bus as ArmBus>::write32(n, 0x0400_00DCu32, 0xBC40_0000u32 | 1000); // on, GX mode, 32-bit, fixed dest
    let t = n.sched.now + 100_003;
    n.run_until(t);
}

fn dma_running(n: &mut Nds) -> bool {
    for d in [&n.dma9, &n.dma7] {
        for i in 0..=3 {
            if d.ch[i].enabled && d.ch[i].cur_count > 0 && d.timing(i) != DmaTiming::Immediate {
                return true;
            }
        }
    }
    false
}

fn gx_queued(n: &mut Nds) -> bool {
    let st = n.gpu3d.read_reg(&mut n.sched, 0x600u32);
    ((st >> 16) & 0x1FF) > 0 || ((st & (1u32 << 27)) != 0 && n.gpu3d.swap_pending)
}

fn card_busy(n: &mut Nds) -> bool {
    (n.cart.romctrl & 0x8000_0000u32) != 0
}

fn sound_playing(n: &mut Nds) -> bool {
    let mut k = 0;
    for c in n.spu.ch.iter() {
        if c.active {
            k += 1;
        }
    }
    k >= 2
}

/// The BIOS talking to the card in KEY1 mode, a command in flight.
fn key1_transfer(n: &mut Nds) -> bool {
    n.cart.mode == cmKey1 && card_busy(n)
}

/// A synthetic 1 MB GBA cart with a FLASH 128K save (its ID string).
fn gba_cart() -> Vec<u8> {
    let mut result = vec![0u8; 0x10_0000];
    for i in 0..result.len() {
        result[i] = ((i * 7 + (i >> 8)) & 0xFF) as u8;
    }
    for (i, ch) in "TEST".bytes().enumerate() {
        result[0xAC + i] = ch;
    }
    for (i, ch) in "FLASH1M_V103".bytes().enumerate() {
        result[0x1000 + i] = ch;
    }
    result
}

fn mic_setup(n: &mut Nds) {
    let mut tone = vec![0i16; 8000];
    for i in 0..tone.len() {
        tone[i] = (((i * 37) % 2000) as isize - 1000) as i16;
    }
    n.push_mic(&tone, 16000);
}

fn sleep_setup(n: &mut Nds) {
    n.sleeping = true; // ARM7 HALTCNT sleep: only the RTC runs
}

fn round_trip(c: &Case) {
    let path = join(&rom_dir(), c.rom);
    println!("{} ({})", c.name, c.moment);
    if !exists(&path) {
        missing(&path);
        return;
    }
    if c.boot == NdsBoot::Firmware && bios_dir().len() == 0 {
        println!("  (no BIOS/firmware dumps: skipped)");
        return;
    }
    let mk = |path: &str| -> Box<Nds> {
        let mut result = machine(path, false, c.boot, Vec::new());
        if let Some(p) = c.prep {
            p(&mut result);
        }
        result
    };
    let mut ab = mk(&path);
    let a = &mut *ab;
    for _ in 0..c.frames {
        a.run_frame();
    }
    if let Some(s) = c.setup {
        s(a);
    }
    match c.cond {
        None => {
            let t = a.sched.now + 517_331;
            a.run_until(t); // part-way down the screen
        }
        Some(cond) => {
            if !step_until(a, cond, 600) {
                check(false, &format!("{}: never reached {}", c.name, c.moment), "");
                return;
            }
        }
    }
    let t0 = Instant::now();
    let image = a.state_bytes(false);
    let t_save = t0.elapsed().as_micros();
    a.spu.clear_samples();
    let want = run_hash(a, 90);

    let mut bb = mk(&path);
    let b = &mut *bb;
    b.run_frame(); // a machine with a past of its own
    let t1 = Instant::now();
    let ok = b.load_state_bytes(&image);
    let t_load = t1.elapsed().as_micros();
    check(ok, &format!("{}: loads into a fresh machine", c.name), &last_state_error());
    if !ok {
        return;
    }
    check(b.state_bytes(false) == image, &format!("{}: save -> load -> save gives the same bytes", c.name), "");
    let got = run_hash(b, 90);
    check(
        got == want,
        &format!("{}: 90 frames on, screens and sound match the original", c.name),
        &format!("{:08X} vs {:08X}", got, want),
    );
    check(
        b.state_payload(false) == a.state_payload(false),
        &format!("{}: and so does every saved field of the two machines", c.name),
        "",
    );

    let packed = pack_state(&image);
    let mut pb = mk(&path);
    let p = &mut *pb;
    check(
        p.load_state_bytes(&packed) && run_hash(p, 90) == want,
        &format!("{}: the packed state does the same", c.name),
        "",
    );
    println!("    state {} bytes, packed {}; save {} us, load {} us", image.len(), packed.len(), t_save, t_load);
}

/// Nim's `$` on a `seq[int]`.
fn seq_str(v: &[isize]) -> String {
    format!("@[{}]", v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", "))
}

/// The in-memory payloads of rewind (aligned: each run-time-length seq
/// padded to its room) load back to the same machine as the plain ones;
/// their length holds while the 3D lists change length; and at a frame
/// boundary the 3D frame buffers, redrawn before they are read, are saved
/// as zeros without changing what the machine does next.
fn rewind_payloads() {
    println!("rewind payloads");
    let path = join(&rom_dir(), "homebrew-ex/dual_screen.nds");
    if !exists(&path) {
        missing(&path);
        return;
    }
    let mut ab = m(&path);
    let a = &mut *ab;
    for _ in 0..40 {
        a.run_frame();
    }
    let mut plain_lens: Vec<isize> = Vec::new();
    let mut aligned_lens: Vec<isize> = Vec::new();
    for _ in 0..30 {
        a.run_frame();
        plain_lens.push(a.state_payload(false).len() as isize);
        aligned_lens.push(a.state_payload(true).len() as isize);
    }
    let pmin = *plain_lens.iter().min().unwrap();
    let pmax = *plain_lens.iter().max().unwrap();
    check(pmin != pmax, "the plain payload's length moves (the 3D lists)", "");
    check(
        aligned_lens[10..].iter().all(|&it| it == aligned_lens[10]),
        "an aligned payload keeps its length while the game runs",
        &seq_str(&aligned_lens[10..]),
    );
    println!("    plain lengths {}..{}, aligned {}", pmin, pmax, aligned_lens[10]);

    // at a frame boundary: the 3D frame buffers are zeros in the payload
    let plain = a.state_payload(false);
    let mut zeros = 0;
    let mut sized = 0;
    for (name, lo, hi) in a.state_blocks(1, false) {
        if ["color", "frame", "line_cost"].contains(&name.as_str()) {
            sized += 1;
            if plain[lo as usize..hi as usize].iter().all(|&it| it == 0) {
                zeros += 1;
            }
        }
    }
    check(
        sized == 3 && zeros == 3,
        "at V-blank the 3D frame buffers are saved as zeros",
        &format!("{} of {}", zeros, sized),
    );
    let aligned = a.state_payload(true);
    a.spu.clear_samples();
    let want = run_hash(a, 60);
    let want_after = a.state_payload(false);

    for (label, own) in [("load_own_payload", true), ("load_state_payload", false)] {
        let mut bb = m(&path);
        let b = &mut *bb;
        b.run_frame();
        let ok = if own { b.load_own_payload(&aligned, true) } else { b.load_state_payload(&aligned) };
        check(ok, &format!("an aligned payload loads ({})", label), &last_state_error());
        if !ok {
            continue;
        }
        check(b.state_payload(false) == plain, &format!("into the same machine as the plain one ({})", label), "");
        b.spu.clear_samples();
        check(
            run_hash(b, 60) == want && b.state_payload(false) == want_after,
            &format!("and 60 frames on, screens, sound and every field match ({})", label),
            "",
        );
    }

    // mid-frame the 3D buffers are live and saved as they are
    let mut cb = m(&path);
    let c = &mut *cb;
    for _ in 0..40 {
        c.run_frame();
    }
    let t = c.sched.now + 517_331;
    c.run_until(t);
    let mid = c.state_payload(false);
    let mut live = 0;
    for (name, lo, hi) in c.state_blocks(1, false) {
        if name == "frame" && !mid[lo as usize..hi as usize].iter().all(|&it| it == 0) {
            live += 1;
        }
    }
    check(live == 1, "mid-frame the 3D frame handed to the display is saved", "");
}

fn hd(n: &Nds) -> u32 {
    let result = fnv1a_more(0x811C9DC5u32, &u16_bytes(&n.gpu.hd_top));
    fnv1a_more(result, &u16_bytes(&n.gpu.hd_bottom))
}

/// HD 3D (docs/nds/hd3d.md) keeps pictures and positions the state leaves
/// out. A state applied over a running HD machine (a load, a rewind) draws
/// from then on what turning HD on at that state draws; run-ahead keeps
/// HD's history across its look ahead (hd_side), so its own HD frames and
/// the ones it shows are a plain run's; and reusing an unchanged 3D frame
/// draws what drawing it again would, a vertex moving within its dot
/// included.
fn hd_history() {
    println!("HD 3D history");
    for name in ["homebrew-ex/2Dplus3D.nds", "built/Simple_Quad.nds"] {
        let path = join(&rom_dir(), name);
        if !exists(&path) {
            missing(&path);
            continue;
        }
        for k in [2isize, 4] {
            const N: isize = 90;
            let mut plain: Vec<u32> = Vec::new();
            let mut fresh: Vec<u32> = Vec::new();
            let mut img: Vec<u8> = Vec::new();
            {
                let mut nb = m(&path);
                let n = &mut *nb;
                n.set_hd_scale(k);
                n.gpu3d.reuse_on = false;
                for f in 0..N {
                    if f == 40 {
                        img = n.state_bytes(false);
                    }
                    n.run_frame();
                    plain.push(hd(n));
                }
            }
            {
                let mut nb = m(&path);
                let n = &mut *nb;
                n.set_hd_scale(k);
                let mut reused: Vec<u32> = Vec::new();
                for f in 0..N {
                    n.run_frame();
                    reused.push(hd(n));
                }
                check(reused == plain, &format!("{} {}x: a reused 3D frame is the one drawn again", name, k), "");
            }
            {
                let mut nb = m(&path);
                let n = &mut *nb;
                check(n.load_state_bytes(&img), "load", "");
                n.set_hd_scale(k);
                for f in 40..N {
                    n.run_frame();
                    fresh.push(hd(n));
                }
            }
            {
                let mut nb = m(&path);
                let n = &mut *nb;
                n.set_hd_scale(k);
                for f in 0..60 {
                    n.run_frame();
                }
                check(n.load_state_bytes(&img), "load", "");
                let mut got: Vec<u32> = Vec::new();
                for f in 40..N {
                    n.run_frame();
                    got.push(hd(n));
                }
                check(got == fresh, &format!("{} {}x: after a load, HD is HD turned on there", name, k), "");
            }
            {
                let mut nb = m(&path);
                let n = &mut *nb;
                n.set_hd_scale(k);
                let mut own: Vec<u32> = Vec::new();
                let mut shown: Vec<u32> = Vec::new();
                for f in 0..N - 2 {
                    n.run_frame();
                    own.push(hd(n));
                    let snap = n.state_payload(false);
                    let side = n.hd_side();
                    n.run_frame();
                    n.run_frame();
                    shown.push(hd(n));
                    check(n.load_own_payload(&snap, false), "run-ahead load", "");
                    n.set_hd_side(side);
                }
                check(
                    own[..] == plain[0..(N - 2) as usize] && shown[..] == plain[2..N as usize],
                    &format!("{} {}x: run-ahead's own and shown HD frames are a plain run's", name, k),
                    "",
                );
            }
        }
    }
}

/// Two machines on one Air with the wifi_link ROM, saved while frames are
/// in flight; the pair rebuilt from the two states and linked again runs on
/// as the original pair did. (The Air holds no frames of its own: each
/// machine's transmitter and receiver keep theirs, in its state.)
///
/// PORT: the AirLink owns its machines (nds/air.rs): `host` is
/// `link.machines[0]`, `client` `link.machines[1]`.
fn wifi_pair() {
    println!("wifi_link pair (frames in flight between two machines)");
    let path = join(&rom_dir(), "wifi_link.nds");
    if !exists(&path) {
        missing(&path);
        return;
    }
    let bd = bios_dir();
    let mut fw = file(&if bd.len() > 0 { join(&bd, "firmware.bin") } else { String::new() });
    if fw.len() == 0 {
        fw = synth_firmware();
    }
    let mut mac2 = [0u8; 6];
    for i in 0..=5 {
        mac2[i] = fw[0x36 + i];
    }
    mac2[5] = mac2[5] ^ 0x5A;
    let fw2 = firmware_with_mac(&fw, mac2);
    let mut host = machine(&path, false, NdsBoot::Direct, fw.clone());
    let client = machine(&path, false, NdsBoot::Direct, fw2.clone());
    host.set_button(nbA, true);
    let mut link = new_air_link(vec![host, client]);
    link.run_frames(10);
    link.machines[0].set_button(nbA, false);
    let mut steps = 0;
    while steps < 600 * 300 && link.machines[0].wifi.tx_frame.is_none() && link.machines[1].wifi.rx.len() == 0 {
        link.step(1001);
        steps += 1;
    }
    check(link.machines[0].wifi.tx_frame.is_some() || link.machines[1].wifi.rx.len() > 0, "a frame is in flight", "");
    let sh = link.machines[0].state_bytes(false);
    let sc = link.machines[1].state_bytes(false);
    link.run_frames(120);
    let mut h2 = machine(&path, false, NdsBoot::Direct, fw.clone());
    let mut c2 = machine(&path, false, NdsBoot::Direct, fw2.clone());
    check(h2.load_state_bytes(&sh) && c2.load_state_bytes(&sc), "both states load", &last_state_error());
    let mut link2 = new_air_link(vec![h2, c2]);
    link2.run_frames(120);
    let (h2p, hostp) = (link2.machines[0].state_payload(false), link.machines[0].state_payload(false));
    let ok = h2p == hostp && link2.machines[1].state_payload(false) == link.machines[1].state_payload(false);
    check(ok, "120 frames on, both machines match the original pair in every saved field", "");
}

fn refusals() {
    println!("refusals");
    let path = join(&join(&rom_dir(), "3d"), "3d_sort.nds");
    let other = join(&join(&rom_dir(), "3d"), "3d_fog.nds");
    if !exists(&path) || !exists(&other) {
        missing(&format!("{} / {}", path, other));
        return;
    }
    let mut ab = m(&path);
    let a = &mut *ab;
    for _ in 0..20 {
        a.run_frame();
    }
    let image = a.state_bytes(true);
    let before = a.state_payload(false);
    check(
        parse_state_thumbnail(&image).w == THUMB_W && parse_state_thumbnail(&image).h == THUMB_H,
        "the thumbnail trailer reads back",
        "",
    );
    check(a.state_is_for(&image) && a.state_is_for(&pack_state(&image)), "names its game", "");

    let mut ob = m(&other);
    let o = &mut *ob;
    check(!o.state_is_for(&image), "another game's machine does not claim it", "");
    check(
        !o.load_state_bytes(&image) && last_state_reject_kind() == StateRejectKind::WrongRom,
        "another game refuses it (srkWrongRom)",
        &last_state_error(),
    );

    let mut damaged = image.clone();
    let k = (STATE_HEADER_SIZE + 4000) as usize;
    damaged[k] = damaged[k] ^ 0x5A;
    check(
        !a.load_state_bytes(&damaged)
            && last_state_reject_kind() == StateRejectKind::Corrupt
            && a.state_payload(false) == before,
        "a damaged payload is refused, machine untouched",
        "",
    );
    check(
        !a.load_state_bytes(&image[0..image.len() / 3])
            && last_state_reject_kind() == StateRejectKind::Truncated
            && a.state_payload(false) == before,
        "a cut-off state is refused (srkTruncated)",
        "",
    );
    check(
        !a.load_state_bytes(b"not a state") && last_state_reject_kind() == StateRejectKind::NotAState,
        "garbage is not a state",
        "",
    );

    // the payload's preamble: magic, layout hash, BIOS kind, BIOS hashes
    let rom_id = rom_identity(&a.cart.rom);
    let rom_len = a.cart.rom.len() as u32;
    let remade = |payload: &[u8]| -> Vec<u8> {
        make_state_bytes_plain(CoreKind::Nds, rom_id, rom_len, payload, WholeRom::default())
    };
    let mut other_layout = before.clone();
    other_layout[4] = other_layout[4] ^ 1;
    check(
        !a.load_state_bytes(&remade(&other_layout))
            && last_state_reject_kind() == StateRejectKind::Incompatible
            && a.state_payload(false) == before,
        "another build's layout is refused (srkIncompatible)",
        &last_state_error(),
    );
    let mut other_bios = before.clone();
    other_bios[12] = other_bios[12] ^ 1;
    check(
        !a.load_state_bytes(&remade(&other_bios))
            && last_state_reject_kind() == StateRejectKind::Incompatible
            && a.state_payload(false) == before,
        "another BIOS's state is refused (srkIncompatible)",
        &last_state_error(),
    );
    let bad_field = before.clone();
    // first byte of the scheduler section after its marker: an event count
    // past any machine's
    let sched_at = before[20..].iter().position(|&x| x == 2).map(|p| (p + 20) as isize).unwrap_or(-1);
    let _ = sched_at;
    let mut wrong_end = before.clone();
    let last = wrong_end.len() - 1;
    wrong_end[last] = 0x7E;
    check(
        !a.load_state_bytes(&remade(&wrong_end)) && a.state_payload(false) == before,
        "a section marker out of place is refused, machine untouched",
        &last_state_error(),
    );
    let _ = bad_field;
    if !a.hle_bios9 {
        // with dumps: the HLE BIOS's state does not load on the real BIOS (a
        // CPU caught inside one BIOS's IRQ or SWI code would resume in the
        // other's), nor the reverse
        let mut hb = machine(&path, true, NdsBoot::Direct, Vec::new());
        let h = &mut *hb;
        for _ in 0..20 {
            h.run_frame();
        }
        let hs = h.state_bytes(false);
        check(
            !a.load_state_bytes(&hs)
                && last_state_reject_kind() == StateRejectKind::Incompatible
                && a.state_payload(false) == before,
            "an HLE-BIOS state is refused on the real BIOS (srkIncompatible)",
            &last_state_error(),
        );
        check(
            !h.load_state_bytes(&image) && last_state_reject_kind() == StateRejectKind::Incompatible,
            "and a real-BIOS state on the HLE BIOS",
            &last_state_error(),
        );
    }
    let mut gb = m(&path);
    let g = &mut *gb;
    g.insert_slot2(Slot2Kind::GbaCart, gba_cart(), Vec::new());
    let gs = g.state_bytes(false);
    check(
        !a.load_state_bytes(&gs)
            && last_state_reject_kind() == StateRejectKind::Incompatible
            && a.state_payload(false) == before,
        "a state with a GBA cart in the slot is refused by a machine without it",
        &last_state_error(),
    );
    check(a.load_state_bytes(&image) && a.state_payload(false) == before, "and the good one loads", "");
    // A state from a build before a field was added (savestate.nim
    // ADDED_FIELDS) still loads: the field keeps the machine's value.
    let older = a.state_payload_older(1);
    check(older.len() < before.len(), "an older build's payload lacks the newest added field", "");
    let mut bb = m(&path);
    let b = &mut *bb;
    check(
        b.load_state_bytes(&remade(&older)) && b.state_payload(false) == before,
        "an older build's state loads, and the machine is as the newer state leaves it",
        &last_state_error(),
    );
}

/// A file is outside input: the payload hash is an integrity check, so a
/// state can say anything. Every field the core later indexes, shifts or
/// divides with, or runs its clocks by, is refused at load, never handed
/// on, because the core is quirky (nds/quirky.nim): past a failed check it
/// goes on, and a wild index is a SIGSEGV, not an IndexDefect. Each value
/// is written by the real saver from a machine holding it, then offered to
/// another one, which has to refuse it and stay as it was.
/// tools/statefuzz.nim finds these; each is one it found, or the audit
/// that followed.
fn offer(what: &str, poke: fn(&mut Nds), rom: &str, prep: Option<fn(&mut Nds)>) {
    let made = || -> Box<Nds> {
        let mut result = m(rom);
        if let Some(p) = prep {
            p(&mut result);
        }
        for _ in 0..30 {
            result.run_frame();
        }
        result
    };
    let mut src = made();
    poke(&mut src);
    let img = src.state_bytes(false);
    let mut dst = made();
    let before = dst.state_payload(false);
    check(
        !dst.load_state_bytes(&img) && dst.state_payload(false) == before,
        &format!("{} is refused, machine untouched", what),
        &last_state_error(),
    );
}

fn hostile_fields() {
    println!("hostile fields: a state's indexes and clocks are checked at load");
    let path = join(&rom_dir(), "fb_both.nds");
    let path3d = join(&join(&rom_dir(), "3d"), "3d_texfmt.nds");
    if !exists(&path) || !exists(&path3d) {
        missing(&format!("{} / {}", path, path3d));
        return;
    }
    offer("an ARM9 clock far behind the master clock", |n| n.arm9.cycles -= 1i64 << 56, &path, None);
    offer("an ARM7 clock far ahead of it", |n| n.arm7.cycles += 1i64 << 50, &path, None);
    offer(
        "a master clock past 2^55 cycles",
        |n| {
            n.sched.now += 1i64 << 56;
            n.arm9.cycles += 1i64 << 56;
            n.arm7.cycles += 1i64 << 56;
        },
        &path,
        None,
    );
    offer(
        "an event booked a second in the past",
        |n| {
            let at = n.sched.now - MASTER_HZ as i64;
            n.sched.schedule(at, evRtc)
        },
        &path,
        None,
    );
    offer("the sound mixer's tick far in the past", |n| n.spu.next_tick -= 1i64 << 56, &path, None);
    offer("a line that began a second ago", |n| n.line_start -= MASTER_HZ as i64, &path, None);
    offer(
        "a sound capture writing at an address that is not a word's",
        |n| n.spu.cap[0].addr_cur = 0x023F_FFFFu32,
        &path,
        None,
    );
    offer("a sound capture set to start at one", |n| n.spu.cap[1].dad = 0x0380_FFFEu32, &path, None);
    offer("an ARM7 instruction that turns its clock back", |n| n.arm7.base_cycles = -1, &path, None);
    offer("a timer unit booking another unit's events", |n| n.timers9.first_event = evRtc, &path, None);
    offer("a data-cache line past main RAM", |n| n.tm.dline[5].line1 = 0x0040_0000, &path, None);
    offer("a data-cache line outside its set", |n| n.tm.dline[5].line1 = 1, &path, None);
    offer(
        "a main RAM line in two data-cache slots",
        |n| {
            n.tm.dline[4].line1 = 2;
            n.tm.dline[5].line1 = 2;
        },
        &path,
        None,
    );
    offer(
        "an empty data-cache slot holding a dirty line",
        |n| {
            n.tm.dline[5].line1 = 0;
            n.tm.dline[5].dirty = true;
        },
        &path,
        None,
    );
    offer("a cache round-robin pointer past its set", |n| n.tm.icache.rr[3] = 7, &path, None);
    offer("a cache victim past the cache", |n| n.tm.dcache.victim = 4096, &path, None);
    offer(
        "a polygon past the end of its vertices",
        |n| {
            let first = n.gpu3d.verts.len() as i32;
            n.gpu3d.polys.push(Polygon { first, count: 3, ..Default::default() })
        },
        &path3d,
        None,
    );
    offer("a 3D frame drawn to line -16777216", |n| n.gpu3d.done_lines = -16777216isize as usize, &path3d, None);
    offer("an ARM7 instruction with 2^62 internal cycles to charge", |n| n.arm7.icycles = 1i64 << 62, &path, None);
    offer("a sound channel 2^32 - 84 words long", |n| n.spu.ch[3].len = 0xFFFF_FFACu32, &path, None);
    offer("an ADPCM decoder sample of 2^31 - 2^24", |n| n.spu.ch[3].adpcm_pcm = 0x7F00_0000, &path, None);
    offer("a sound channel that has read 2^31 words ahead", |n| n.spu.ch[3].fetched = i32::MAX, &path, None);
    offer("a DMA block of 2^32 - 1 words", |n| n.dma9.ch[1].cur_count = 0xFFFF_FFFFu32, &path, None);
    offer("a viewport 2^31 dots wide", |n| n.gpu3d.geo.vp_x2 = i32::MAX, &path3d, None);
    offer(
        "a second FLASH bank on a 64 KB GBA-slot FLASH",
        |n| {
            let c = n.slot2.gba_cart().unwrap();
            c.save_type = stFLASH;
            c.save.resize(0x10000, 0);
            c.flash_bank = 1;
        },
        &join(&rom_dir(), "slot2_probe.nds"),
        Some(|n| n.insert_slot2(Slot2Kind::GbaCart, gba_cart(), Vec::new())),
    );

    // `next` (the earliest booking) is rebuilt, not trusted: one later than
    // the first event would stop the clock there for good
    let mut ab = m(&path);
    let a = &mut *ab;
    for _ in 0..30 {
        a.run_frame();
    }
    let want = a.state_payload(false);
    a.sched.next = i64::MAX;
    let img = a.state_bytes(false);
    let mut bb = m(&path);
    let b = &mut *bb;
    check(
        b.load_state_bytes(&img) && b.state_payload(false) == want,
        "a state's stale earliest booking is put right at load",
        &last_state_error(),
    );
    let f = b.gpu.frame_count;
    b.run_frame();
    check(b.gpu.frame_count == f + 1, "and the machine runs on", "");
}

/// The fetch paths read a block of host memory on the strength of a PC
/// aligned to its opcode size, which every branch keeps. Neither a ROM's
/// header nor a state gets to start one in between.
fn aligned_pc() {
    println!("the PC is aligned however the machine is started");
    let path = join(&rom_dir(), "fb_both.nds");
    if !exists(&path) {
        missing(&path);
        return;
    }
    let mut rom = file(&path);
    rom[0x24] = rom[0x24] | 2; // ARM9 entry
    rom[0x34] = rom[0x34] | 3; // ARM7 entry
    let mut nb = new_nds(rom, Vec::new(), Vec::new(), Vec::new(), true, NdsBoot::Direct);
    let n = &mut *nb;
    check(
        (n.arm9.next_pc & 3) == 0 && (n.arm7.next_pc & 3) == 0,
        "a header's entry points between words boot on the word",
        "",
    );
    for _ in 0..3 {
        n.run_frame();
    }
    check(n.gpu.frame_count == 3, "and the machine runs", "");

    let mut ab = m(&path);
    let a = &mut *ab;
    for _ in 0..5 {
        a.run_frame();
    }
    let want9 = a.arm9.next_pc;
    let want7 = a.arm7.next_pc;
    a.arm9.next_pc = want9 | 2;
    a.arm7.next_pc = want7 | 1;
    let img = a.state_bytes(false);
    let mut bb = m(&path);
    let b = &mut *bb;
    check(b.load_state_bytes(&img), "a state with the PCs between opcodes loads", &last_state_error());
    let ok9 = (b.arm9.next_pc & (if b.arm9.thumb() { 1u32 } else { 3u32 })) == 0;
    let ok7 = (b.arm7.next_pc & (if b.arm7.thumb() { 1u32 } else { 3u32 })) == 0;
    check(ok9 && ok7, "on the opcode each was in", "");
    let f = b.gpu.frame_count;
    b.run_frame();
    check(b.gpu.frame_count == f + 1, "and the machine runs on", "");
}

fn main() {
    let cases = [
        Case { name: "3d_sort", rom: "3d/3d_sort.nds", frames: 10, moment: "mid-frame", ..Default::default() },
        Case {
            name: "3d_timing_fifo",
            rom: "3d/3d_timing_fifo.nds",
            frames: 2,
            moment: "GX FIFO entries queued",
            cond: Some(gx_queued),
            ..Default::default()
        },
        Case {
            name: "fb_both + GX DMA",
            rom: "fb_both.nds",
            frames: 5,
            moment: "a GX FIFO DMA stopped mid-block",
            setup: Some(gx_dma_setup),
            cond: Some(dma_running),
            ..Default::default()
        },
        Case {
            name: "snd_suite",
            rom: "snd_suite.nds",
            frames: 30,
            moment: "sound channels playing, mid-frame",
            cond: Some(sound_playing),
            ..Default::default()
        },
        Case {
            name: "cardread",
            rom: "built/cardread.nds",
            frames: 0,
            moment: "a card transfer in flight",
            cond: Some(card_busy),
            ..Default::default()
        },
        Case {
            name: "Simple_Quad",
            rom: "built/Simple_Quad.nds",
            frames: 25,
            moment: "mid-frame",
            ..Default::default()
        },
        Case {
            name: "2Dplus3D",
            rom: "homebrew-ex/2Dplus3D.nds",
            frames: 40,
            moment: "mid-frame",
            ..Default::default()
        },
        Case {
            name: "slot2_probe + GBA cart",
            rom: "slot2_probe.nds",
            frames: 3,
            moment: "mid-frame, a GBA cart with FLASH in the slot",
            prep: Some(|n| n.insert_slot2(Slot2Kind::GbaCart, gba_cart(), Vec::new())),
            ..Default::default()
        },
        Case {
            name: "slot2_probe + Expansion Pak",
            rom: "slot2_probe.nds",
            frames: 3,
            moment: "mid-frame, 8 MB of pak RAM",
            prep: Some(|n| n.insert_slot2(Slot2Kind::ExpansionPak, Vec::new(), Vec::new())),
            ..Default::default()
        },
        Case {
            name: "periph_suite + mic",
            rom: "periph_suite.nds",
            frames: 20,
            moment: "microphone samples queued, mid-frame",
            setup: Some(mic_setup),
            ..Default::default()
        },
        Case {
            name: "fb_both asleep",
            rom: "fb_both.nds",
            frames: 5,
            moment: "the ARM7 in sleep mode",
            setup: Some(sleep_setup),
            ..Default::default()
        },
        Case {
            name: "firmware boot",
            rom: "built/hello_world.nds",
            frames: 0,
            moment: "the BIOS's KEY1 card handshake in flight",
            cond: Some(key1_transfer),
            boot: NdsBoot::Firmware,
            ..Default::default()
        },
    ];
    for c in cases.iter() {
        round_trip(c);
    }
    rewind_payloads();
    hd_history();
    wifi_pair();
    refusals();
    aligned_pc();
    hostile_fields();
    if failures.get() > 0 {
        println!("{} check(s) failed", failures.get());
        std::process::exit(1);
    }
    println!("all DS save-state checks passed");
}
