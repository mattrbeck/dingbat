//! Port of tools/statefuzz.nim: hostile-input fuzzer for the save-state
//! loader. Mutants are re-sealed (payload_len/payload_hash rewritten) to get
//! past parse_state_payload into the per-subsystem readers; each is loaded
//! and run N frames. Modes and arguments as the Nim header says:
//!
//!   statefuzz <rom> <iterations|sweep|poke|reject|dump|blocks|where>
//!             [seed|byteval|path] [post_frames] [lo|K/N] [hi]
//!
//! The Rust core has no quirky mode (gba_quirky / nds_quirky /
//! nds_render_checks are dropped: every index is checked), so no special
//! build is needed.
//!
//! PORT: a Rust panic aborts the process, so every mutant Nim loads in
//! process inside `try ... except Defect` (GB/GBA sweep and iterations)
//! runs in a child process (this binary, hidden `--child` mode) that prints
//! the same "[...]: message" line from a panic hook; the messages are Rust's
//! panic texts, not Nim's Defect texts. A child that dies of a signal is
//! counted as uncontained with "[FAULT] ...: signal N" (in Nim the whole
//! run would have died). The DS's fork() of the machine in the base state is
//! a child that loads the base image and then the mutant.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::serialize::{
    Reader, STATE_HEADER_SIZE, StateRejectKind, fnv1a, last_state_error, last_state_reject_kind, set_last_state_error,
    set_last_state_reject_kind,
};
use dingbat_core::common::test_output::new_test_output;
use dingbat_core::gba::rtc_calendar::to_calendar_seconds;
use dingbat_core::nds::types::Nds;
use dingbat_core::nim::nim_float_str;
use dingbat_core::{gb, gba, nds};
use dingbat_tools::nimstd::*;
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// std/random (xoroshiro128+), as Nim 2.4 computes it

#[derive(Clone, Copy)]
struct Rand {
    a0: u64,
    a1: u64,
}

fn rotl(x: u64, k: u64) -> u64 {
    (x << k) | (x >> (64 - k))
}

impl Rand {
    fn next(&mut self) -> u64 {
        let s0 = self.a0;
        let mut s1 = self.a1;
        let result = s0.wrapping_add(s1);
        s1 = s1 ^ s0;
        self.a0 = rotl(s0, 55) ^ s1 ^ (s1 << 14);
        self.a1 = rotl(s1, 36);
        result
    }

    fn skip_random_numbers(&mut self) {
        const helper: [u64; 2] = [0xbeac0467eba5facbu64, 0xd86b048b86aa9922u64];
        let (mut s0, mut s1) = (0u64, 0u64);
        for i in 0..helper.len() {
            for b in 0..64 {
                if (helper[i] & (1u64 << b)) != 0 {
                    s0 = s0 ^ self.a0;
                    s1 = s1 ^ self.a1;
                }
                self.next();
            }
        }
        self.a0 = s0;
        self.a1 = s1;
    }

    /// `rand[uint64](r, max)`
    fn rand_u64(&mut self, max: u64) -> u64 {
        if max == 0 {
            return 0;
        }
        if max == u64::MAX {
            return self.next();
        }
        let rand_max = u64::MAX;
        let mut iters = 0;
        loop {
            let x = self.next();
            // avoid `mod` bias
            if x <= rand_max - (rand_max % max) || iters > 20 {
                return x % (max + 1);
            } else {
                iters += 1;
            }
        }
    }

    /// `rand(r, max: Natural)`
    fn rand_max(&mut self, max: isize) -> isize {
        self.rand_u64(max as u64) as isize
    }

    /// `rand(r, a .. b)`
    fn rand_range(&mut self, a: isize, b: isize) -> isize {
        assert!(a <= b);
        (self.rand_u64((b as u64).wrapping_sub(a as u64)).wrapping_add(a as u64)) as isize
    }
}

fn init_rand(seed: i64) -> Rand {
    let seed = if seed != 0 { seed } else { i32::MAX as i64 };
    let mut result = Rand { a0: (seed >> 16) as u64, a1: (seed & 0xffff) as u64 };
    result.skip_random_numbers();
    result.next();
    result
}

// ---------------------------------------------------------------------------

fn patch_le32(s: &mut [u8], pos: usize, v: u32) {
    for i in 0..=3 {
        s[pos + i] = (v >> (8 * i)) as u8;
    }
}

/// Recompute payload_len/payload_hash over the mutated payload.
fn reseal(image: &mut Vec<u8>) {
    let hs = STATE_HEADER_SIZE as usize;
    let payload_len = image.len() - hs;
    patch_le32(image, 24, payload_len as u32);
    let h = fnv1a(&image[hs..]);
    patch_le32(image, 28, h);
}

/// Header and payload only: the base every mutant starts from.
fn strip_trailers(image: &[u8]) -> Vec<u8> {
    let mut r = Reader { buf: image.to_vec(), pos: 24 };
    let n = r.read_u32().unwrap_or_else(|e| unhandled(&e.msg, "StateError"));
    let mut result = image[0..STATE_HEADER_SIZE as usize + n as usize].to_vec();
    result[14] = 0;
    result[15] = 0;
    result
}

/// `fields`: the payload offsets to choose from (all of them when empty)
fn mutate(base: &[u8], rng: &mut Rand, aggressive: bool, fields: &[isize]) -> Vec<u8> {
    let mut result = base.to_vec();
    let payload_lo = STATE_HEADER_SIZE;
    let n = if aggressive { rng.rand_range(1, 64) } else { rng.rand_range(1, 4) };
    for _ in 0..n {
        let i = if fields.len() > 0 {
            payload_lo + fields[rng.rand_max(fields.len() as isize - 1) as usize]
        } else {
            rng.rand_range(payload_lo, result.len() as isize - 1)
        } as usize;
        match rng.rand_range(0, 3) {
            0 => result[i] = rng.rand_range(0, 255) as u8,
            1 => result[i] = 0xFF,
            2 => result[i] = 0x00,
            _ => {
                // flip one bit
                result[i] = result[i] ^ (1u8 << rng.rand_range(0, 7));
            }
        }
    }
    if aggressive && rng.rand_range(0, 9) == 0 {
        // truncate: exercises the reader's `need()` guards
        let l = (STATE_HEADER_SIZE + 1).max(rng.rand_range(payload_lo, result.len() as isize - 1));
        result.resize(l as usize, 0);
    }
    reseal(&mut result);
    result
}

// ---------------------------------------------------------------------------
// Child processes (the PORT note in the header)

thread_local! {
    static PHASE_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
}

fn flush_stdout() {
    let _ = std::io::stdout().flush();
}

/// A panic in a child: print `<label>: <message>` and exit `code_cell`.
fn install_child_hook(code: &'static std::thread::LocalKey<Cell<i32>>) {
    std::panic::set_hook(Box::new(move |info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            String::new()
        };
        let label = PHASE_LABEL.with_borrow(|l| l.clone());
        println!("{}: {}", label, msg);
        flush_stdout();
        std::process::exit(code.with(|c| c.get()));
    }));
}

thread_local! {
    static CHILD_CODE: Cell<i32> = const { Cell::new(2) };
}

fn temp_path(tag: &str) -> String {
    let p = std::env::temp_dir().join(format!(
        "statefuzz_{}_{}_{}",
        std::process::id(),
        tag,
        NEXT_TMP.with(|c| {
            c.set(c.get() + 1);
            c.get()
        })
    ));
    p.to_string_lossy().into_owned()
}

thread_local! {
    static NEXT_TMP: Cell<u64> = const { Cell::new(0) };
}

/// `statefuzz --child core <rom> <mutant> <post> <load-label> <run-label>`:
/// a fresh GB/GBA machine as the Nim loop builds it, the mutant loaded and
/// run. Exit 0 ran, 1 refused, 2 a fault loading, 3 a fault running.
fn child_core(args: &[String]) -> ! {
    let rom = &args[0];
    let mutant = read_file(&args[1]);
    let post = parse_int(&args[2]);
    let (load_label, run_label) = (args[3].clone(), args[4].clone());
    let ext = split_file(rom).2.to_ascii_lowercase();
    let is_gba = ext == ".gba" || ext == ".bin";
    install_child_hook(&CHILD_CODE);
    PHASE_LABEL.with_borrow_mut(|l| *l = load_label);
    CHILD_CODE.with(|c| c.set(2));
    if is_gba {
        let mut e = or_die(gba::new_gba("", rom, false, true, false));
        e.test_output = Some(Box::new(new_test_output()));
        or_die(gba::post_init(&mut e));
        if gba::load_state_bytes(&mut e, &mutant) {
            PHASE_LABEL.with_borrow_mut(|l| *l = run_label);
            CHILD_CODE.with(|c| c.set(3));
            for _ in 0..post {
                gba::step_frame(&mut e);
            }
            flush_stdout();
            std::process::exit(0);
        }
    } else {
        let mut e = or_die(gb::new_gb("", rom, true, false, false, false));
        e.test_output = Some(Box::new(new_test_output()));
        gb::post_init(&mut e);
        if gb::load_state_bytes(&mut e, &mutant) {
            PHASE_LABEL.with_borrow_mut(|l| *l = run_label);
            CHILD_CODE.with(|c| c.set(3));
            for _ in 0..post {
                gb::step_frame(&mut e);
            }
            flush_stdout();
            std::process::exit(0);
        }
    }
    flush_stdout();
    std::process::exit(1);
}

/// Run one GB/GBA mutant in a child; its exit code (see child_core), or
/// None when a signal ended it (the line is printed here).
fn run_core_child(rom: &str, mutant: &[u8], post: isize, load_label: &str, run_label: &str) -> Option<i32> {
    let path = temp_path("mutant");
    write_file(&path, mutant);
    flush_stdout();
    let exe = std::env::current_exe().unwrap();
    let st = std::process::Command::new(exe)
        .args(["--child", "core", rom, &path, &post.to_string(), load_label, run_label])
        .status();
    let _ = std::fs::remove_file(&path);
    match st {
        Ok(s) => match s.code() {
            Some(c) => Some(c),
            None => {
                println!("[FAULT] {}: signal {}", load_label, s.signal().unwrap_or(0));
                None
            }
        },
        Err(e) => unhandled(&e.to_string(), "OSError"),
    }
}

// ---------------------------------------------------------------------------
// DS

/// A numeric array or seq this long is memory or a table (`blocks`)
const NDS_BLOCK_MIN: isize = 256;
/// The blocks a sweep leaves alone (see the Nim).
const NDS_NOT_FUZZED: [&str; 24] = [
    "main_ram",
    "shared_wram",
    "arm7_wram",
    "itcm",
    "dtcm",
    "palette",
    "oam",
    "mem",
    "data",
    "save",
    "exp_ram",
    "ram",
    "mmem_line",
    "top",
    "bottom",
    "color",
    "frame",
    "line",
    "slot_of",
    "page_apart",
    "dperm",
    "cperm",
    "mdperm",
    "mcperm",
];
/// A mutant whose load and frames take longer has hung the machine
const HANG_SECONDS: f64 = 20.0;

fn nds_machine(rom: Vec<u8>) -> Box<Nds> {
    let b = get_env("DINGBAT_NDS_BIOS");
    let file = |name: &str| -> Vec<u8> {
        let p = join_path(&b, name);
        if b.len() == 0 || !std::path::Path::new(&p).is_file() { Vec::new() } else { read_file(&p) }
    };
    let mut result =
        nds::nds::new_nds(rom, file("bios9.bin"), file("bios7.bin"), file("firmware.bin"), false, nds::types::nbDirect);
    let secs = to_calendar_seconds(2004, 1, 1, 0, 0, 0);
    let r = &mut *result;
    nds::rtc::set_fixed_clock(&mut r.rtc, &mut r.sched, secs);
    result
}

/// `statefuzz --child nds <rom> <base-image> <mutant> <post> <what>`: the
/// machine in the base state (loaded), the mutant loaded and run; prints
/// the Nim child's "[PHASE DEFECT]" line on a panic. Exit 0/1/2 as Nim's.
fn child_nds(args: &[String]) -> ! {
    let rom = read_file(&args[0]);
    let base_image = read_file(&args[1]);
    let mutant = read_file(&args[2]);
    let post = parse_int(&args[3]);
    let what = args[4].clone();
    let mut m = nds_machine(rom);
    if !nds::savestate::load_state_bytes(&mut m, &base_image) {
        println!("child: the base image does not load: {}", last_state_error());
        std::process::exit(4);
    }
    install_child_hook(&CHILD_CODE);
    CHILD_CODE.with(|c| c.set(2));
    PHASE_LABEL.with_borrow_mut(|l| *l = format!("[LOAD DEFECT] {}", what));
    let mut code = 0;
    if nds::savestate::load_state_bytes(&mut m, &mutant) {
        PHASE_LABEL.with_borrow_mut(|l| *l = format!("[RUN DEFECT] {}", what));
        for _ in 0..post {
            nds::nds::run_frame(&mut m);
        }
    } else {
        code = 1;
    }
    flush_stdout();
    std::process::exit(code);
}

fn nds_main(args: &[String]) -> ! {
    let rom = read_file(&args[0]);
    let mut m = nds_machine(rom.clone());

    if args[1] == "reject" {
        if args.len() < 3 {
            println!("usage: statefuzz <rom> reject <state-file>");
            std::process::exit(2);
        }
        let ok = nds::savestate::load_state_bytes(&mut m, &read_file(&args[2]));
        println!("{}: {}", extract_filename(&args[2]), if ok { "ACCEPTED" } else { "refused" });
        if !ok {
            println!("  kind   {:?}", last_state_reject_kind());
            println!("  detail {}", last_state_error());
        }
        std::process::exit(if ok { 0 } else { 1 });
    }

    // The base state: a frame count or a state file (STATEFUZZ_BASE)
    let base_arg = std::env::var("STATEFUZZ_BASE").unwrap_or("120".to_string());
    if base_arg.bytes().all(|c| c.is_ascii_digit()) {
        for _ in 0..parse_int(&base_arg) {
            nds::nds::run_frame(&mut m);
        }
    } else if !nds::savestate::load_state_bytes(&mut m, &read_file(&base_arg)) {
        println!("{}: {:?}: {}", base_arg, last_state_reject_kind(), last_state_error());
        std::process::exit(2);
    }

    if args[1] == "dump" {
        if args.len() < 3 {
            println!("usage: statefuzz <rom> dump <out.state>");
            std::process::exit(2);
        }
        write_file(&args[2], &nds::savestate::state_bytes(&mut m, false));
        println!("wrote {} (frame {})", args[2], m.gpu.frame_count);
        std::process::exit(0);
    }

    let hs = STATE_HEADER_SIZE;
    let full_image = nds::savestate::state_bytes(&mut m, false);
    let base = strip_trailers(&full_image);
    let blocks = nds::savestate::state_blocks(&mut m, NDS_BLOCK_MIN, false);
    let mut fields: Vec<isize> = Vec::new();
    {
        let mut at: isize = 0;
        for b in &blocks {
            if !NDS_NOT_FUZZED.contains(&b.0.as_str()) {
                continue;
            }
            for o in at..b.1 {
                fields.push(o);
            }
            at = b.2;
        }
        for o in at..base.len() as isize - hs {
            fields.push(o);
        }
    }
    println!(
        "base: frame {}, payload {} B, {} bytes to fuzz",
        m.gpu.frame_count,
        base.len() as isize - hs,
        fields.len()
    );

    if args[1] == "where" {
        // Name the field at each payload offset (a sweep's finding)
        let all = nds::savestate::state_blocks(&mut m, 1, false);
        for a in &args[2..] {
            let off = parse_int(a);
            let mut section = String::new();
            for b in &all {
                if b.1 == b.2 {
                    if b.1 <= off {
                        section = b.0.clone();
                    }
                } else if off >= b.1 && off < b.2 {
                    println!("  {}: {} {} (+{} of {} B)", off, section, b.0, off - b.1, b.2 - b.1);
                    break;
                }
            }
        }
        std::process::exit(0);
    }

    if args[1] == "blocks" {
        for b in &blocks {
            println!(
                "  {:>8} {:>8}  {}{}",
                b.1,
                b.2 - b.1,
                b.0,
                if NDS_NOT_FUZZED.contains(&b.0.as_str()) { "  (not fuzzed)" } else { "" }
            );
        }
        std::process::exit(0);
    }

    let sweep_mode = args[1] == "sweep";
    let iters = if sweep_mode || args[1] == "poke" { 0 } else { parse_int(&args[1]) };
    let seed = if args.len() > 2 { parse_int(&args[2]) } else { 12345 };
    let post = if args.len() > 3 { parse_int(&args[3]) } else { 4 };

    if args[1] == "poke" {
        let off = (hs + seed) as usize;
        let mut mutant = base.clone();
        mutant[off] = (post & 0xFF) as u8;
        reseal(&mut mutant);
        println!("poking payload offset {} := 0x{}", seed, to_hex((post & 0xFF) as u64, 2));
        let loaded = nds::savestate::load_state_bytes(&mut m, &mutant);
        println!("  load -> {} {}", loaded, last_state_error());
        for i in 0..8 {
            println!("  frame {}", i);
            nds::nds::run_frame(&mut m);
        }
        println!("  survived");
        std::process::exit(0);
    }

    // The machine in the base state, for the children (see the header)
    let base_path = temp_path("base");
    write_file(&base_path, &full_image);
    let rom_path = args[0].clone();

    /// Load and run `post` frames in a child process, so that a fault no
    /// check saw (a signal) or a hang ends the child, not the sweep.
    let try_one = |mutant: &[u8], what: &str, refused: &mut isize, bad: &mut isize| {
        flush_stdout();
        let mpath = temp_path("mutant");
        write_file(&mpath, mutant);
        let exe = std::env::current_exe().unwrap();
        let mut child = match std::process::Command::new(exe)
            .args(["--child", "nds", &rom_path, &base_path, &mpath, &post.to_string(), what])
            .spawn()
        {
            Ok(c) => c,
            Err(e) => unhandled(&e.to_string(), "OSError"),
        };
        let t0 = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) => {}
                Err(e) => unhandled(&e.to_string(), "OSError"),
            }
            if t0.elapsed().as_secs_f64() > HANG_SECONDS {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&mpath);
                println!("[HANG] {}: no end after {} s", what, nim_float_str(HANG_SECONDS));
                *bad += 1;
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let _ = std::fs::remove_file(&mpath);
        if let Some(sig) = status.signal() {
            println!("[FAULT] {}: signal {}", what, sig);
            *bad += 1;
        } else if status.code() == Some(1) {
            *refused += 1;
        } else if status.code() != Some(0) {
            *bad += 1;
        }
    };

    if sweep_mode {
        let bval = (seed & 0xFF) as u8;
        let total = base.len() as isize - hs;
        // A payload offset range [lo, hi), or `K/N`: the Kth of N equal
        // shares of the bytes to fuzz
        let mut lo: isize = 0;
        let mut hi: isize = total;
        if args.len() > 4 && args[4].contains('/') {
            let kn: Vec<&str> = args[4].split('/').collect();
            let (k, nn) = (parse_int(kn[0]), parse_int(kn[1]));
            let a = fields.len() as isize * k / nn;
            let b = fields.len() as isize * (k + 1) / nn;
            lo = if a < fields.len() as isize { fields[a as usize] } else { total };
            hi = if b < fields.len() as isize { fields[b as usize] } else { total };
        } else if args.len() > 4 {
            lo = parse_int(&args[4]);
            if args.len() > 5 {
                hi = parse_int(&args[5]).min(total);
            }
        }
        let (mut bad, mut refused, mut tried) = (0isize, 0isize, 0isize);
        for &poff in &fields {
            if poff < lo || poff >= hi {
                continue;
            }
            let off = (hs + poff) as usize;
            if base[off] == bval {
                continue;
            }
            let mut mutant = base.clone();
            mutant[off] = bval;
            reseal(&mut mutant);
            tried += 1;
            try_one(
                &mutant,
                &format!("payload offset {} (0x{}) := 0x{}", poff, to_hex(poff as u64, 6), to_hex(bval as u64, 2)),
                &mut refused,
                &mut bad,
            );
            if tried % 2000 == 0 {
                println!("  ... {} tried, at offset {}", tried, poff);
            }
        }
        println!(
            "\nSWEEP {} byte=0x{} offsets {}..<{} of {}: {} bytes tried, refused {}, UNCONTAINED {}",
            args[0],
            to_hex(bval as u64, 2),
            lo,
            hi,
            total,
            tried,
            refused,
            bad
        );
        let _ = std::fs::remove_file(&base_path);
        std::process::exit(if bad > 0 { 1 } else { 0 });
    }

    let mut rng = init_rand(seed as i64);
    let (mut bad, mut refused) = (0isize, 0isize);
    for it in 0..iters {
        let mutant = mutate(&base, &mut rng, it % 3 == 0, &fields);
        let was = bad;
        try_one(&mutant, &format!("iter {}", it), &mut refused, &mut bad);
        if bad > was {
            // the bytes it changed, for `where` and `poke`
            let mut changed: Vec<String> = Vec::new();
            for i in hs as usize..base.len().min(mutant.len()) {
                if base[i] != mutant[i] {
                    changed.push(format!("{}:=0x{}", i as isize - hs, to_hex(mutant[i] as u64, 2)));
                }
            }
            println!(
                "  changed {}{}",
                changed.join(" "),
                if mutant.len() < base.len() {
                    format!(" (cut to {})", mutant.len() as isize - hs)
                } else {
                    String::new()
                }
            );
        }
    }
    println!("\n{}  {} mutants (seed {}, {} post-frames)", args[0], iters, seed, post);
    println!("  refused cleanly    {}", refused);
    println!("  accepted           {}", iters - refused - bad);
    println!("  UNCONTAINED        {}", bad);
    let _ = std::fs::remove_file(&base_path);
    std::process::exit(if bad > 0 { 1 } else { 0 });
}

/// The machine a GB/GBA mode builds (Nim: one `if is_gba` branch each).
enum Core {
    Gb(Box<gb::Gb>),
    Gba(Box<gba::Gba>),
}

fn new_core(rom: &str, is_gba: bool) -> Core {
    if is_gba {
        let mut e = or_die(gba::new_gba("", rom, false, true, false));
        e.test_output = Some(Box::new(new_test_output()));
        or_die(gba::post_init(&mut e));
        Core::Gba(e)
    } else {
        let mut e = or_die(gb::new_gb("", rom, true, false, false, false));
        e.test_output = Some(Box::new(new_test_output()));
        gb::post_init(&mut e);
        Core::Gb(e)
    }
}

impl Core {
    fn load_state_bytes(&mut self, data: &[u8]) -> bool {
        match self {
            Core::Gb(e) => gb::load_state_bytes(e, data),
            Core::Gba(e) => gba::load_state_bytes(e, data),
        }
    }
    fn step_frame(&mut self) {
        match self {
            Core::Gb(e) => gb::step_frame(e),
            Core::Gba(e) => gba::step_frame(e),
        }
    }
    fn state_bytes(&mut self) -> Vec<u8> {
        match self {
            Core::Gb(e) => gb::state_bytes(e, false),
            Core::Gba(e) => gba::state_bytes(e, false),
        }
    }
}

fn main() {
    let args = command_line_params();
    if args.len() > 1 && args[0] == "--child" {
        if args[1] == "nds" {
            child_nds(&args[2..]);
        }
        child_core(&args[2..]);
    }
    if args.len() < 2 {
        println!(
            "usage: statefuzz <rom> <iterations|sweep|poke|reject|dump|blocks|where> [seed|byteval|path] [post_frames]"
        );
        std::process::exit(2);
    }
    let rom = args[0].clone();
    if split_file(&rom).2.to_ascii_lowercase() == ".nds" {
        nds_main(&args);
    }
    let ext = split_file(&rom).2.to_ascii_lowercase();
    let is_gba = ext == ".gba" || ext == ".bin";

    if args[1] == "reject" {
        // Offer a file to the core and report which refusal came back.
        if args.len() < 3 {
            println!("usage: statefuzz <rom> reject <state-file>");
            std::process::exit(2);
        }
        let data = read_file(&args[2]);
        set_last_state_error("");
        set_last_state_reject_kind(StateRejectKind::srkNone);
        let ok = new_core(&rom, is_gba).load_state_bytes(&data);
        println!("{}: {}", extract_filename(&args[2]), if ok { "ACCEPTED" } else { "refused" });
        if !ok {
            println!("  kind   {:?}", last_state_reject_kind());
            println!("  detail {}", last_state_error());
        }
        std::process::exit(if ok { 0 } else { 1 });
    }

    if args[1] == "dump" {
        // A pristine .state for this ROM, for tools/make_bad_states.py.
        if args.len() < 3 {
            println!("usage: statefuzz <rom> dump <out.state> [frames]");
            std::process::exit(2);
        }
        let frames = if args.len() > 3 { parse_int(&args[3]) } else { 120 };
        let mut e = new_core(&rom, is_gba);
        for _ in 0..frames {
            e.step_frame();
        }
        let good = e.state_bytes();
        write_file(&args[2], &good);
        println!("wrote {} ({} B, frame {})", args[2], good.len(), frames);
        std::process::exit(0);
    }

    let sweep_mode = args[1] == "sweep";
    let iters = if sweep_mode || args[1] == "poke" { 0 } else { parse_int(&args[1]) };
    let seed = if args.len() > 2 { parse_int(&args[2]) } else { 12345 };
    let post = if args.len() > 3 { parse_int(&args[3]) } else { 4 };
    let mut rng = init_rand(seed as i64);
    let hs = STATE_HEADER_SIZE;

    // A pristine state to mutate.
    let base = {
        let mut e = new_core(&rom, is_gba);
        for _ in 0..120 {
            e.step_frame();
        }
        strip_trailers(&e.state_bytes())
    };

    if args[1] == "poke" {
        // Reproduce one sweep finding: set payload byte `seed` to `post`.
        let off = (hs + seed) as usize;
        let mut mutant = base.clone();
        mutant[off] = (post & 0xFF) as u8;
        reseal(&mut mutant);
        println!("poking payload offset {} := 0x{}", seed, to_hex((post & 0xFF) as u64, 2));
        let mut e = new_core(&rom, is_gba);
        println!("  load -> {}", e.load_state_bytes(&mutant));
        for i in 0..8 {
            println!("  frame {}", i);
            e.step_frame();
        }
        println!("  survived");
        std::process::exit(0);
    }

    if sweep_mode {
        // Single-byte sweep: set every payload byte in turn to `seed` and
        // check the loader and `post` frames of emulation survive.
        let bval = (seed & 0xFF) as u8;
        let mut bad = 0;
        let mut refused = 0;
        let total = base.len() as isize - hs;
        // Optional payload offset range [lo, hi), to shard a sweep
        let lo = if args.len() > 4 { parse_int(&args[4]) } else { 0 };
        let hi = if args.len() > 5 { parse_int(&args[5]).min(total) } else { total };
        for off in hs + lo..hs + hi {
            if base[off as usize] == bval {
                continue;
            }
            let mut mutant = base.clone();
            mutant[off as usize] = bval;
            reseal(&mut mutant);
            let poff = off - hs;
            let label = format!(
                "[UNCONTAINED] payload offset {} (0x{}) := 0x{}",
                poff,
                to_hex(poff as u64, 6),
                to_hex(bval as u64, 2)
            );
            match run_core_child(&rom, &mutant, post, &label, &label) {
                Some(0) => {}
                Some(1) => refused += 1,
                _ => bad += 1,
            }
            if (off - hs) % 20000 == 0 {
                println!("  ... {}/{}", poff, total);
            }
        }
        println!(
            "\nSWEEP {} byte=0x{} offsets {}..<{} of {}, refused {}, UNCONTAINED {}",
            rom,
            to_hex(bval as u64, 2),
            lo,
            hi,
            total,
            refused,
            bad
        );
        std::process::exit(if bad > 0 { 1 } else { 0 });
    }

    let mut accepted = 0; // loaded without raising
    let mut rejected = 0; // refused with a StateError (the good path)
    let mut crashed = 0; // a defect the loader did NOT convert into a rejection
    let mut ran_ok = 0; // accepted AND survived `post` frames
    let mut run_crash = 0; // accepted then faulted while running

    for it in 0..iters {
        let mutant = mutate(&base, &mut rng, it % 3 == 0, &[]);
        let load_label = format!("[LOAD DEFECT] iter {}", it);
        let run_label = format!("[RUN CRASH] iter {}", it);
        match run_core_child(&rom, &mutant, post, &load_label, &run_label) {
            Some(0) => {
                accepted += 1;
                ran_ok += 1;
            }
            Some(1) => rejected += 1,
            Some(3) => {
                accepted += 1;
                run_crash += 1;
            }
            _ => crashed += 1,
        }
    }

    println!("\n{}  {} mutants (seed {}, {} post-frames)", rom, iters, seed, post);
    println!("  refused cleanly    {}", rejected);
    println!("  accepted           {}  (ran {} frames OK: {})", accepted, post, ran_ok);
    println!("  DEFECT/ESCAPE      {}   <- loader failed to contain it", crashed);
    println!("  RUN CRASH          {} <- loaded, then faulted while running", run_crash);
    std::process::exit(if crashed + run_crash > 0 { 1 } else { 0 });
}
