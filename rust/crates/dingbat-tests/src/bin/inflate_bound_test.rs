//! zlib_inflate_capped (inflate under a limit) against a reference inflater:
//! the same bytes for every stream the reference inflates, the limit honoured
//! before the bytes past it are made, and damaged streams refused.
//!   cargo build --profile testrel -p dingbat-tests --bin inflate_bound_test
//!
//! The streams come from the core's zippy compress; the reference inflater is
//! miniz_oxide's (decompress_to_vec_zlib). The printed lines call the
//! reference "zippy".
#![deny(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/heap.rs"]
mod heap;
#[global_allocator]
static HEAP: heap::Counting = heap::Counting;

use dingbat_core::common::inflate_bound::*;
use dingbat_core::common::zippy;
use dingbat_util::rng::Rand;

// A failed assertion prints the condition and exits 1.
macro_rules! do_assert {
    ($cond:expr) => {
        if !($cond) {
            eprintln!("Error: unhandled exception: `{}`  [AssertionDefect]", stringify!($cond));
            std::process::exit(1);
        }
    };
    ($cond:expr, $msg:expr) => {
        if !($cond) {
            eprintln!("Error: unhandled exception: `{}` {} [AssertionDefect]", stringify!($cond), $msg);
            std::process::exit(1);
        }
    };
}

/// zippy `compress(s, level, dfZlib)`.
fn compress_zlib(plain: &[u8], level: isize) -> Vec<u8> {
    zippy::compress(plain, level, zippy::dfZlib).expect("zippy")
}

/// zippy `compress(s, level, dfDeflate)`.
fn compress_deflate(plain: &[u8], level: isize) -> Vec<u8> {
    zippy::compress(plain, level, zippy::dfDeflate).expect("zippy")
}

/// zippy `uncompress(s, dfZlib)`; Err stands for ZippyError.
fn uncompress(z: &[u8]) -> Result<Vec<u8>, ()> {
    miniz_oxide::inflate::decompress_to_vec_zlib(z).map_err(|_| ())
}

fn capped(z: &[u8], limit: isize, hint: isize) -> Result<Vec<u8>, InflateError> {
    zlib_inflate_capped(z, limit, hint)
}

fn too_big(z: &[u8], limit: isize) -> bool {
    match capped(z, limit, 0) {
        Ok(_) => false,
        Err(e) => e.too_big,
    }
}

/// `capped(...) == plain`, an error counting as unequal.
fn eq(r: Result<Vec<u8>, InflateError>, plain: &[u8]) -> bool {
    match r {
        Ok(v) => v == plain,
        Err(_) => false,
    }
}

fn agree(checked: &mut isize, plain: &[u8], level: isize) {
    let z = compress_zlib(plain, level);
    do_assert!(eq(capped(&z, 1 << 30, 0), plain), format!("level {}, {} bytes", level, plain.len()));
    // The size it will be, a size too small and one far too large as the hint.
    do_assert!(eq(capped(&z, 1 << 30, plain.len() as isize), plain));
    do_assert!(eq(capped(&z, 1 << 30, 1), plain));
    do_assert!(eq(capped(&z, 1 << 30, 1 << 29), plain));
    do_assert!(eq(capped(&z, plain.len() as isize, 0), plain), "the limit is the size itself");
    if plain.len() > 0 {
        do_assert!(too_big(&z, plain.len() as isize - 1));
    }
    // The same blocks without the zlib wrapper: a zip entry's stream.
    let raw = compress_deflate(plain, level);
    if raw.len() > 0 {
        do_assert!(eq(deflate_inflate_capped(&raw, 1 << 30, 0), plain));
    }
    *checked += 1;
}

fn main() {
    let mut checked: isize = 0;

    let mut rng = Rand::new(0x51A7E);
    for level in [0isize, 1, 6, 9] {
        // 0 = stored blocks, 1 = fixed-table heavy
        agree(&mut checked, b"", level);
        agree(&mut checked, b"a", level);
        for size in [1usize, 100, 65535, 65536, 300_000] {
            let mut noise = vec![0u8; size];
            for c in noise.iter_mut() {
                *c = rng.rand(255) as u8;
            }
            agree(&mut checked, &noise, level);
            let mut runs = vec![0u8; size]; // long matches: the bomb's shape
            for i in 0..size {
                runs[i] = ((i / 4000) & 0xFF) as u8;
            }
            agree(&mut checked, &runs, level);
            let mut mixed = vec![0u8; size];
            for i in 0..size {
                mixed[i] = if (i >> 9) % 3 == 0 { rng.rand(255) as u8 } else { (i & 7) as u8 };
            }
            agree(&mut checked, &mixed, level);
            let mut near = vec![0u8; size]; // short distances: matches that overlap
            for i in 0..size {
                near[i] = (if rng.rand(40) == 0 { rng.rand(255) as usize } else { i % 3 }) as u8;
            }
            agree(&mut checked, &near, level);
        }
    }

    // The packed state fixtures: bodies a real build wrote.
    const HEADER: usize = 32;
    let mut fixtures = 0;
    // tests/states/*.state.
    let states_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/states");
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(states_dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with('.') && name.ends_with(".state") && p.is_file() {
                paths.push(p);
            }
        }
    }
    for path in paths {
        let data = std::fs::read(&path).expect("readFile");
        if data.len() <= HEADER || (data[15] & 0x80) == 0 {
            continue;
        }
        let body = match uncompress(&data[HEADER..]) {
            Ok(b) => b,
            Err(_) => continue,
        };
        do_assert!(eq(zlib_inflate_capped(&data[HEADER..], 1 << 30, 0), &body), path.display().to_string());
        fixtures += 1;
    }
    do_assert!(fixtures > 0, "no packed state fixture was read");

    // A 64 MiB run packs to about 64 KiB; it stops at the limit, having held no
    // more than the limit.
    {
        let bomb = compress_zlib(&vec![0u8; 64 * 1024 * 1024], 9);
        do_assert!(bomb.len() < 100_000);
        let before = heap::mark();
        do_assert!(too_big(&bomb, 1 << 20));
        // At most: the buffer at the limit, its doubled successor and the copy
        // between them.
        let held = heap::peak() - before;
        println!("1 MiB limit on a 64 MiB bomb: held {} KiB at once", held >> 10);
        do_assert!(held < 4 << 20, format!("held {} bytes at once under a 1 MiB limit", held));
        do_assert!(too_big(&bomb, 64 * 1024 * 1024 - 1));
        do_assert!(heap::live() < before + (1 << 20));
    }

    // Damage: no fault, and wherever the reference reads the stream through, the
    // same bytes (both check the header and the Adler-32).
    {
        let mut plain = vec![0u8; 20_000];
        for i in 0..plain.len() {
            plain[i] = if i % 5 == 0 { rng.rand(255) as u8 } else { (i & 31) as u8 };
        }
        for level in [1isize, 6] {
            let z = compress_zlib(&plain, level);
            let (mut both, mut neither) = (0, 0);
            for trial in 0..20_000 {
                let mut m = z.clone();
                if trial % 4 == 0 {
                    let n = rng.rand(z.len() as isize) as usize;
                    m.truncate(n);
                } else {
                    let k = rng.rand(3);
                    for _ in 0..=k {
                        // The index is drawn before the value.
                        let idx = rng.rand(m.len() as isize - 1) as usize;
                        m[idx] = rng.rand(255) as u8;
                    }
                }
                if m.len() == 0 {
                    continue;
                }
                let mut ours: Vec<u8> = Vec::new();
                let mut theirs: Vec<u8> = Vec::new();
                let (mut ours_ok, mut theirs_ok) = (true, true);
                match capped(&m, 1 << 24, 0) {
                    Ok(v) => ours = v,
                    Err(_) => ours_ok = false,
                }
                match uncompress(&m) {
                    Ok(v) => theirs = v,
                    Err(_) => theirs_ok = false,
                }
                do_assert!(
                    ours_ok == theirs_ok,
                    format!("level {} trial {}: ours {}, zippy {}", level, trial, ours_ok, theirs_ok)
                );
                if ours_ok {
                    do_assert!(ours == theirs, format!("trial {}", trial));
                    both += 1;
                } else {
                    neither += 1;
                }
            }
            do_assert!(both > 0 && neither > 0);
        }
    }

    {
        let mut plain = vec![0u8; 8 * 1024 * 1024];
        for i in 0..plain.len() {
            plain[i] = if (i >> 8) % 4 == 0 { rng.rand(255) as u8 } else { (i & 15) as u8 };
        }
        let z = compress_zlib(&plain, 6);
        // Wall-clock time (std has no CPU clock).
        let t0 = std::time::Instant::now();
        do_assert!(eq(capped(&z, 1 << 30, plain.len() as isize), &plain));
        let t1 = std::time::Instant::now();
        let _ = uncompress(&z);
        let t2 = std::time::Instant::now();
        println!(
            "8 MiB ({} KiB packed): capped {} ms, zippy {} ms",
            z.len() / 1024,
            (t1 - t0).as_millis(),
            (t2 - t1).as_millis()
        );
    }

    println!("inflate_bound: {} streams and {} state fixtures inflate to zippy's bytes", checked, fixtures);
}
