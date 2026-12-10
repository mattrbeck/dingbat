//! Rewind delta characterisation + codec bake-off. Port of
//! tests/rewind_codec_test.nim.
//!
//! Usage: rewind_codec_test <rom> [frames] [warmup] [state] [input_script]
//!
//! Runs a real game, snapshots every REWIND_INTERVAL frames as
//! common/rewind does, and for every consecutive pair reports the XOR
//! delta's shape (zero fraction, run lengths, dirty pages/blocks) and every
//! candidate codec's size and encode/decode time. A codec that does not
//! round-trip byte for byte aborts the run.
//!
//! PORT: zippy -> miniz_oxide (BestSpeed = level 1, NoCompression = level 0,
//! DefaultCompression = level 6), so the zlib rows' sizes differ from the
//! Nim's. The `-d:deltachar` section table is dropped with the core's
//! `payloadSections` (gba/savestate.rs): compare against a Nim build without
//! that define.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::path::Path;
use std::time::Instant;

use dingbat_core::common::input::Input;
use dingbat_core::common::lz4::{lz4_compress, lz4_decompress};
use dingbat_core::common::rewind::REWIND_INTERVAL;
use dingbat_core::common::test_output::new_test_output;
use dingbat_core::gb::Gb;
use dingbat_core::gba::Gba;

// ---------------------------------------------------------------- helpers

/// Exactly what rewind.encode_delta builds before it compresses.
fn xor_delta(prev: &[u8], cur: &[u8]) -> Vec<u8> {
    let mut result = prev.to_vec();
    let k = core::cmp::min(prev.len(), cur.len());
    let words = k / 8;
    if words > 0 {
        for i in 0..words {
            let d = u64::from_ne_bytes(result[i * 8..i * 8 + 8].try_into().unwrap());
            let s = u64::from_ne_bytes(cur[i * 8..i * 8 + 8].try_into().unwrap());
            result[i * 8..i * 8 + 8].copy_from_slice(&(d ^ s).to_ne_bytes());
        }
    }
    for i in (words * 8)..k {
        result[i] = result[i] ^ cur[i];
    }
    result
}

#[derive(Clone, Copy, Default)]
struct Stat {
    n: isize,
    total: f64,
    worst: f64,
}

fn add(s: &mut Stat, v: f64) {
    s.n += 1;
    s.total += v;
    if v > s.worst {
        s.worst = v;
    }
}

fn mean(s: &Stat) -> f64 {
    if s.n > 0 { s.total / s.n as f64 } else { 0.0 }
}

/// Nim's `formatFloat(x, ffDecimal, prec)`: precision 0 keeps the point.
fn format_float(x: f64, prec: usize) -> String {
    if prec == 0 { format!("{:.0}.", x) } else { format!("{:.*}", prec, x) }
}

/// Nim's `align(s, n)`.
fn align(s: &str, n: usize) -> String {
    format!("{:>1$}", s, n)
}

/// Nim's `alignLeft(s, n)`.
fn align_left(s: &str, n: usize) -> String {
    format!("{:<1$}", s, n)
}

// ---------------------------------------------------------------- codecs
// Every codec is (name, encode, decode); sizes are encoded bytes.
struct Codec {
    name: String,
    enc: fn(&[u8]) -> Vec<u8>,
    dec: fn(&[u8], usize) -> Result<Vec<u8>, String>,
}

const BestSpeed: u8 = 1;
const NoCompression: u8 = 0;
const DefaultCompression: u8 = 6;

fn compress_zlib(s: &[u8], level: u8) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(s, level)
}
fn uncompress_zlib(s: &[u8]) -> Result<Vec<u8>, String> {
    miniz_oxide::inflate::decompress_to_vec_zlib(s).map_err(|e| format!("zlib: {:?}", e.status))
}
fn compress_deflate(s: &[u8], level: u8) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec(s, level)
}
fn uncompress_deflate(s: &[u8]) -> Result<Vec<u8>, String> {
    miniz_oxide::inflate::decompress_to_vec(s).map_err(|e| format!("deflate: {:?}", e.status))
}
fn lz4_dec(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    lz4_decompress(s, hint).map_err(|e| e.message().to_string())
}

fn enc_zlib(src: &[u8]) -> Vec<u8> {
    compress_zlib(src, BestSpeed)
}
fn dec_zlib(src: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    uncompress_zlib(src)
}

fn enc_zlib_none(src: &[u8]) -> Vec<u8> {
    compress_zlib(src, NoCompression)
}
fn dec_zlib_none(src: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    uncompress_zlib(src)
}

fn enc_deflate(src: &[u8]) -> Vec<u8> {
    compress_deflate(src, BestSpeed)
}
fn dec_deflate(src: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    uncompress_deflate(src)
}

// --- sparse block codec -------------------------------------------------
// The delta is an XOR, so "unchanged" is a zero byte: a bitmap of which
// fixed-size blocks contain ANY non-zero byte, then those blocks raw.
// Format: u32 original length, u32 block size, ceil(nblocks/8) bitmap bytes,
// then the payload of each set block back to back (the final block may be
// short; its length falls out of the original length).
fn sparse_encode(src: &[u8], bs: isize) -> Vec<u8> {
    let n = src.len() as isize;
    let nblocks = (n + bs - 1) / bs;
    let bitmap_bytes = (nblocks + 7) / 8;
    let mut bitmap = vec![0u8; bitmap_bytes as usize];
    let mut body: Vec<u8> = Vec::with_capacity((n / 4 + 64) as usize);
    for b in 0..nblocks {
        let lo = b * bs;
        let hi = core::cmp::min(lo + bs, n);
        let mut any = false;
        // word-at-a-time scan: the whole point is not to touch zeros byte by byte
        let mut i = lo;
        while i + 8 <= hi {
            if u64::from_ne_bytes(src[i as usize..i as usize + 8].try_into().unwrap()) != 0 {
                any = true;
                break;
            }
            i += 8;
        }
        if !any {
            while i < hi {
                if src[i as usize] != 0 {
                    any = true;
                    break;
                }
                i += 1;
            }
        }
        if any {
            bitmap[(b / 8) as usize] = bitmap[(b / 8) as usize] | (1u8 << (b % 8));
            body.extend_from_slice(&src[lo as usize..hi as usize]);
        }
    }
    let mut result: Vec<u8> = Vec::with_capacity((8 + bitmap_bytes) as usize + body.len());
    let mut hdr = vec![0u8; 8];
    hdr[0..4].copy_from_slice(&(n as u32).to_ne_bytes());
    hdr[4..8].copy_from_slice(&(bs as u32).to_ne_bytes());
    result.extend_from_slice(&hdr);
    result.extend_from_slice(&bitmap);
    result.extend_from_slice(&body);
    result
}

fn sparse_decode(src: &[u8]) -> Vec<u8> {
    let n = u32::from_ne_bytes(src[0..4].try_into().unwrap()) as isize;
    let bs = u32::from_ne_bytes(src[4..8].try_into().unwrap()) as isize;
    let nblocks = (n + bs - 1) / bs;
    let bitmap_bytes = (nblocks + 7) / 8;
    let mut result = vec![0u8; n as usize]; // zero-filled: unset blocks are already right
    let mut p = 8 + bitmap_bytes;
    for b in 0..nblocks {
        if (src[(8 + b / 8) as usize] & (1u8 << (b % 8))) != 0 {
            let lo = b * bs;
            let hi = core::cmp::min(lo + bs, n);
            result[lo as usize..hi as usize].copy_from_slice(&src[p as usize..(p + hi - lo) as usize]);
            p += hi - lo;
        }
    }
    result
}

fn enc_sparse64(s: &[u8]) -> Vec<u8> {
    sparse_encode(s, 64)
}
fn dec_sparse64(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(s))
}
fn enc_sparse256(s: &[u8]) -> Vec<u8> {
    sparse_encode(s, 256)
}
fn dec_sparse256(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(s))
}
fn enc_sparse16(s: &[u8]) -> Vec<u8> {
    sparse_encode(s, 16)
}
fn dec_sparse16(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(s))
}
fn enc_sparse32(s: &[u8]) -> Vec<u8> {
    sparse_encode(s, 32)
}
fn dec_sparse32(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(s))
}
fn enc_sparse32_zlib(s: &[u8]) -> Vec<u8> {
    compress_zlib(&sparse_encode(s, 32), BestSpeed)
}
fn dec_sparse32_zlib(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&uncompress_zlib(s)?))
}
fn enc_sparse64_zlib_d(s: &[u8]) -> Vec<u8> {
    compress_zlib(&sparse_encode(s, 64), DefaultCompression)
}
fn dec_sparse64_zlib_d(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&uncompress_zlib(s)?))
}
fn enc_zlib_default(s: &[u8]) -> Vec<u8> {
    compress_zlib(s, DefaultCompression)
}
fn dec_zlib_default(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    uncompress_zlib(s)
}
fn enc_sparse4k(s: &[u8]) -> Vec<u8> {
    sparse_encode(s, 4096)
}
fn dec_sparse4k(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(s))
}

// --- sparse block, then zlib on the packed body -------------------------
fn enc_sparse64_zlib(s: &[u8]) -> Vec<u8> {
    compress_zlib(&sparse_encode(s, 64), BestSpeed)
}
fn dec_sparse64_zlib(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&uncompress_zlib(s)?))
}
fn enc_sparse256_zlib(s: &[u8]) -> Vec<u8> {
    compress_zlib(&sparse_encode(s, 256), BestSpeed)
}
fn dec_sparse256_zlib(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&uncompress_zlib(s)?))
}

// --- sparse block, then LZ4 on the packed body --------------------------
fn enc_sparse64_lz4(s: &[u8]) -> Vec<u8> {
    lz4_compress(&sparse_encode(s, 64))
}
fn dec_sparse64_lz4(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&lz4_dec(s, 0)?))
}
fn enc_sparse256_lz4(s: &[u8]) -> Vec<u8> {
    lz4_compress(&sparse_encode(s, 256))
}
fn dec_sparse256_lz4(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    Ok(sparse_decode(&lz4_dec(s, 0)?))
}

// --- plain LZ4 ----------------------------------------------------------
fn enc_lz4(s: &[u8]) -> Vec<u8> {
    lz4_compress(s)
}
fn dec_lz4(s: &[u8], hint: usize) -> Result<Vec<u8>, String> {
    lz4_dec(s, hint)
}

fn codecs() -> Vec<Codec> {
    vec![
        Codec { name: "zlib:BestSpeed (SHIPPED)".to_string(), enc: enc_zlib, dec: dec_zlib },
        Codec { name: "zlib:store".to_string(), enc: enc_zlib_none, dec: dec_zlib_none },
        Codec { name: "raw deflate:BestSpeed".to_string(), enc: enc_deflate, dec: dec_deflate },
        Codec { name: "lz4".to_string(), enc: enc_lz4, dec: dec_lz4 },
        Codec { name: "zlib:Default".to_string(), enc: enc_zlib_default, dec: dec_zlib_default },
        Codec { name: "sparse16".to_string(), enc: enc_sparse16, dec: dec_sparse16 },
        Codec { name: "sparse32".to_string(), enc: enc_sparse32, dec: dec_sparse32 },
        Codec { name: "sparse64".to_string(), enc: enc_sparse64, dec: dec_sparse64 },
        Codec { name: "sparse256".to_string(), enc: enc_sparse256, dec: dec_sparse256 },
        Codec { name: "sparse4k".to_string(), enc: enc_sparse4k, dec: dec_sparse4k },
        Codec { name: "sparse64+zlib".to_string(), enc: enc_sparse64_zlib, dec: dec_sparse64_zlib },
        Codec { name: "sparse256+zlib".to_string(), enc: enc_sparse256_zlib, dec: dec_sparse256_zlib },
        Codec { name: "sparse32+zlib".to_string(), enc: enc_sparse32_zlib, dec: dec_sparse32_zlib },
        Codec { name: "sparse64+zlibDef".to_string(), enc: enc_sparse64_zlib_d, dec: dec_sparse64_zlib_d },
        Codec { name: "sparse64+lz4".to_string(), enc: enc_sparse64_lz4, dec: dec_sparse64_lz4 },
        Codec { name: "sparse256+lz4".to_string(), enc: enc_sparse256_lz4, dec: dec_sparse256_lz4 },
    ]
}

// ---------------------------------------------------------------- main

type InputEvent = (isize, Input, bool);

/// Nim's `parseInt`: a raise (bad number) ends the program.
fn parse_int(s: &str) -> isize {
    match s.parse::<isize>() {
        Ok(v) => v,
        Err(_) => {
            eprintln!("Error: unhandled exception: invalid integer: {} [ValueError]", s);
            std::process::exit(1);
        }
    }
}

fn parse_script(script: &str) -> Vec<InputEvent> {
    let mut result: Vec<InputEvent> = Vec::new();
    for entry in script.split(',') {
        if entry.is_empty() {
            continue;
        }
        let parts: Vec<&str> = entry.split(':').collect();
        let frame = parse_int(parts[0]);
        // PORT: Nim's parseEnum on the upper-cased name (the names are all upper case).
        let name = parts[1].to_ascii_uppercase();
        let key = match Input::ALL.iter().copied().find(|k| format!("{:?}", k) == name) {
            Some(k) => k,
            None => {
                eprintln!("Error: unhandled exception: Invalid enum value: {} [ValueError]", name);
                std::process::exit(1);
            }
        };
        let hold = if parts.len() > 2 { parse_int(parts[2]) } else { 10 };
        result.push((frame, key, true));
        result.push((frame + hold, key, false));
    }
    result
}

/// Nim's `fastLog2` for a non-zero value.
fn fast_log2(x: u32) -> usize {
    (31 - x.leading_zeros()) as usize
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 1 {
        println!("usage: rewind_codec <rom> [frames] [warmup] [state] [script]");
        std::process::exit(1);
    }
    let rom = args[0].clone();
    let frames = if args.len() > 1 { parse_int(&args[1]) } else { 1200 };
    let warmup = if args.len() > 2 { parse_int(&args[2]) } else { 120 };
    let state_path = if args.len() > 3 { args[3].clone() } else { String::new() };
    let script = if args.len() > 4 { parse_script(&args[4]) } else { Vec::new() };

    let rom_p = Path::new(&rom);
    let ext = match rom_p.extension() {
        Some(e) => format!(".{}", e.to_string_lossy()),
        None => String::new(),
    };
    let rom_name = rom_p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let is_gb = [".gb", ".gbc"].contains(&ext.to_ascii_lowercase().as_str());
    let mut emu: Option<Box<Gba>> = None;
    let mut gb_emu: Option<Box<Gb>> = None;
    if is_gb {
        let mut g = dingbat_core::gb::new_gb("", &rom, true, false, false, false).unwrap();
        g.test_output = Some(Box::new(new_test_output()));
        dingbat_core::gb::post_init(&mut g);
        if state_path.len() > 0 && !dingbat_core::gb::load_state_bytes(&mut g, &std::fs::read(&state_path).unwrap()) {
            println!("state REJECTED: {}", state_path);
            std::process::exit(1);
        }
        gb_emu = Some(g);
    } else {
        let mut g = dingbat_core::gba::new_gba("", &rom, false, true, false).unwrap();
        g.test_output = Some(Box::new(new_test_output()));
        dingbat_core::gba::post_init(&mut g).unwrap();
        if state_path.len() > 0 && !dingbat_core::gba::load_state_bytes(&mut g, &std::fs::read(&state_path).unwrap()) {
            println!("state REJECTED: {}", state_path);
            std::process::exit(1);
        }
        emu = Some(g);
    }

    let mut step = |f: isize, emu: &mut Option<Box<Gba>>, gb_emu: &mut Option<Box<Gb>>| {
        if is_gb {
            let g = gb_emu.as_mut().unwrap();
            for ev in &script {
                if ev.0 == f {
                    dingbat_core::gb::handle_input(g, ev.1, ev.2);
                }
            }
            dingbat_core::gb::step_frame(g);
        } else {
            let g = emu.as_mut().unwrap();
            for ev in &script {
                if ev.0 == f {
                    dingbat_core::gba::handle_input(g, ev.1, ev.2);
                }
            }
            dingbat_core::gba::step_frame(g);
        }
    };

    let payload_now = |emu: &mut Option<Box<Gba>>, gb_emu: &mut Option<Box<Gb>>| -> Vec<u8> {
        if is_gb {
            dingbat_core::gb::state_payload(gb_emu.as_mut().unwrap())
        } else {
            dingbat_core::gba::state_payload(emu.as_mut().unwrap())
        }
    };

    for f in 0..warmup {
        step(f, &mut emu, &mut gb_emu);
    }

    let cs = codecs();
    let mut enc_t = vec![Stat::default(); cs.len()];
    let mut dec_t = vec![Stat::default(); cs.len()];
    let mut size = vec![Stat::default(); cs.len()];

    // delta shape
    let mut zero_frac = Stat::default();
    let mut dirty64 = Stat::default();
    let mut dirty256 = Stat::default();
    let mut dirty4k = Stat::default();
    let mut run_hist = [0isize; 24]; // log2 buckets of zero-run length
    let mut section_nz: Vec<Stat> = Vec::new();
    let mut section_names: Vec<String> = Vec::new();
    let mut section_spans: Vec<(isize, isize)> = Vec::new();
    let mut delta_len = Stat::default();
    let mut prev: Vec<u8> = Vec::new();
    let mut pushes: isize = 0;
    let mut len_min = isize::MAX;
    let mut len_max: isize = 0;
    let mut len_changes: isize = 0;
    let mut ser_t = Stat::default();

    for i in 0..frames {
        step(warmup + i, &mut emu, &mut gb_emu);
        if (i + 1) % REWIND_INTERVAL != 0 {
            continue;
        }
        let t0 = Instant::now();
        let cur = payload_now(&mut emu, &mut gb_emu);
        add(&mut ser_t, t0.elapsed().as_nanos() as i64 as f64 / 1e6);
        // PORT: dropped when defined(deltachar) (the section table).
        len_min = core::cmp::min(len_min, cur.len() as isize);
        len_max = core::cmp::max(len_max, cur.len() as isize);
        if prev.len() > 0 && prev.len() != cur.len() {
            len_changes += 1;
        }
        if prev.len() == 0 {
            prev = cur;
            continue;
        }
        let d = xor_delta(&prev, &cur);
        prev = cur;
        pushes += 1;
        add(&mut delta_len, d.len() as f64);

        // --- shape ---
        let mut nz: isize = 0;
        let mut run: isize = 0;
        for k in 0..d.len() {
            if d[k] == 0 {
                run += 1;
            } else {
                nz += 1;
                if run > 0 {
                    run_hist[core::cmp::min(23, fast_log2(core::cmp::max(1, run) as u32))] += 1;
                    run = 0;
                }
            }
        }
        if run > 0 {
            run_hist[core::cmp::min(23, fast_log2(core::cmp::max(1, run) as u32))] += 1;
        }
        add(&mut zero_frac, (d.len() as isize - nz) as f64 * 100.0 / d.len() as f64);

        let dirty_pct = |bs: usize| -> f64 {
            let nb = (d.len() + bs - 1) / bs;
            let mut hit: isize = 0;
            for b in 0..nb {
                let lo = b * bs;
                let hi = core::cmp::min(lo + bs, d.len());
                let mut any = false;
                let mut j = lo;
                while j + 8 <= hi {
                    if u64::from_ne_bytes(d[j..j + 8].try_into().unwrap()) != 0 {
                        any = true;
                        break;
                    }
                    j += 8;
                }
                if !any {
                    while j < hi {
                        if d[j] != 0 {
                            any = true;
                            break;
                        }
                        j += 1;
                    }
                }
                if any {
                    hit += 1;
                }
            }
            hit as f64 * 100.0 / nb as f64
        };
        add(&mut dirty64, dirty_pct(64));
        add(&mut dirty256, dirty_pct(256));
        add(&mut dirty4k, dirty_pct(4096));

        let mut per_push = String::new();
        for k in 0..section_spans.len() {
            let (lo, hi0) = section_spans[k];
            let hi = core::cmp::min(hi0, d.len() as isize);
            let mut c: isize = 0;
            for j in lo..hi {
                if d[j as usize] != 0 {
                    c += 1;
                }
            }
            add(&mut section_nz[k], c as f64);
            if std::env::var("DELTA_TRACE").unwrap_or_default() == "1" && (hi - lo) > 4096 {
                per_push.push_str(&format!(" {}={}", section_names[k].split(' ').next().unwrap(), c));
            }
        }
        if std::env::var("DELTA_TRACE").unwrap_or_default() == "1" {
            println!("  push {} len={} (dlen={}){}", align(&pushes.to_string(), 4), prev.len(), d.len(), per_push);
        }

        // --- codecs, with a bit-exactness gate on every delta ---
        for c in 0..cs.len() {
            let e0 = Instant::now();
            let packed = (cs[c].enc)(&d);
            add(&mut enc_t[c], e0.elapsed().as_nanos() as i64 as f64 / 1e6);
            add(&mut size[c], packed.len() as f64);
            let d0 = Instant::now();
            // PORT: a decoder's raise ends the run as Nim's uncaught exception would.
            let back = match (cs[c].dec)(&packed, d.len()) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("Error: unhandled exception: {} [ValueError]", e);
                    std::process::exit(1);
                }
            };
            add(&mut dec_t[c], d0.elapsed().as_nanos() as i64 as f64 / 1e6);
            if back != d {
                println!(
                    "ROUND-TRIP FAILURE in {} at push {} ({} vs {} bytes)",
                    cs[c].name,
                    pushes,
                    back.len(),
                    d.len()
                );
                std::process::exit(1);
            }
        }
    }

    println!(
        "ROM: {}   pushes: {}   payload: {} B   delta(raw): {} B",
        rom_name,
        pushes,
        prev.len() as isize,
        format_float(mean(&delta_len), 0)
    );
    println!("  serialize: {} ms/push", format_float(mean(&ser_t), 4));
    println!();
    println!(
        "  payload length: min {} max {}  (changed on {} of {} pushes{})",
        len_min,
        len_max,
        len_changes,
        pushes,
        if len_changes == 0 { " — FIXED LENGTH" } else { " — VARIABLE, deltas will misalign" }
    );
    println!("  --- delta shape (mean over pushes) ---");
    println!("    zero bytes:        {}%", format_float(mean(&zero_frac), 2));
    println!(
        "    dirty 64 B blocks: {}%   (worst push {}%)",
        format_float(mean(&dirty64), 2),
        format_float(dirty64.worst, 2)
    );
    println!(
        "    dirty 256 B blocks:{}%   (worst push {}%)",
        format_float(mean(&dirty256), 2),
        format_float(dirty256.worst, 2)
    );
    println!(
        "    dirty 4 KB pages:  {}%   (worst push {}%)",
        format_float(mean(&dirty4k), 2),
        format_float(dirty4k.worst, 2)
    );
    println!("    zero-run length histogram (log2 bucket: count over the whole run)");
    for b in 0..24 {
        if run_hist[b] > 0 {
            println!(
                "      2^{} ({} B): {}",
                align(&b.to_string(), 2),
                align(&(1isize << b).to_string(), 8),
                run_hist[b]
            );
        }
    }
    if section_names.len() > 0 {
        println!("  --- where the changed bytes are (mean non-zero bytes per push) ---");
        for k in 0..section_names.len() {
            if mean(&section_nz[k]) >= 1.0 {
                println!(
                    "    {}{} B",
                    align_left(&section_names[k], 30),
                    align(&format_float(mean(&section_nz[k]), 0), 9)
                );
            }
        }
    }
    println!();
    println!("  --- codecs (all round-trip verified on every delta) ---");
    println!(
        "    {}{}{}{}{}",
        align_left("codec", 26),
        align("bytes", 9),
        align("ratio", 8),
        align("enc ms", 9),
        align("dec ms", 9)
    );
    let base_size = mean(&size[0]);
    for c in 0..cs.len() {
        println!(
            "    {}{}{}{}{}",
            align_left(&cs[c].name, 26),
            align(&format_float(mean(&size[c]), 0), 9),
            align(&(format_float(mean(&size[c]) * 100.0 / base_size, 1) + "%"), 8),
            align(&format_float(mean(&enc_t[c]), 4), 9),
            align(&format_float(mean(&dec_t[c]), 4), 9)
        );
    }
}
