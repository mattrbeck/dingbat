//! Port of tests/dingbat_test_runner.nim: fetches and caches the ROM sets,
//! runs each ROM through the single-ROM harness, writes tests/results*.md
//! and exits non-zero on a regression against the committed results.
//!   cargo build --profile testrel -p dingbat-tests --bin dingbat_test_runner
//! Nim order: this file is lines 1-560 and main(); builders.rs 560-2212,
//! results.rs 2214-2630, suites.rs 2630-3578.
// PORT: two environment overrides the Nim lacks. DINGBAT_TEST_HARNESS names
// the harness (default `dingbat_test` beside this executable; Nim: in the
// current directory); DINGBAT_RESULTS_DIR is where results*.md are read and
// written (default `tests/` under the current directory, as Nim).
// PORT: posix only; the `when defined(windows)` branches (`.exe` names, the
// Windows temp-dir cache default) are dropped.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, non_camel_case_types, unused)]

mod builders;
mod json;
mod nimlib;
#[path = "../../support/png_reader.rs"]
mod png_reader;
mod results;
mod suites;
mod zip;

pub use builders::*;
pub use json::*;
pub use nimlib::*;
pub use png_reader::*;
pub use results::*;
pub use suites::*;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::LazyLock;

pub static RomCacheDir: LazyLock<String> = LazyLock::new(|| {
    // CI points DINGBAT_ROM_CACHE at an actions/cache-backed dir so the ROMs
    // survive between runs; locally a temp dir.
    let env = get_env("DINGBAT_ROM_CACHE");
    if env.len() > 0 { env } else { "/tmp/dingbat-test-roms".to_string() }
});

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TestMode {
    #[default]
    tmSerial,
    tmSram,
    tmMooneye,
    tmMgba,
    tmMgbaSuite,
    tmScreenshot,
    tmJsmolka,
    tmFuzzArm,
    tmMagenGreen,
    tmMagenNoRed,
    tmMicrotest,
    tmMbc30Test,
}
pub use TestMode::*;

#[derive(Clone, Debug, Default)]
pub struct TestDef {
    pub name: String,
    pub rom_path: String,
    pub mode: TestMode,
    pub timeout: isize,
    pub expected_png: String,
    pub alt_pngs: Vec<String>,
    pub expected_hash: String,
    pub grey_tolerance: isize,
    pub color: bool,
    pub cgb: bool,
    pub dmg: bool,
    pub sgb: bool,
    pub model: String,
    pub no_save: bool,
    pub press: String,
    pub input: String,
    pub pass_rgb: String,
    pub verdict_glyphs: String,
    pub agbeeg_check: String,
    pub console_verdict: bool,
    pub console_checks: isize,
    pub ed_breakpoint: bool,
    pub bb_breakpoint: bool,
    pub mbc30_screen: String,
    pub serial_pass: String,
    pub serial_fail: String,
    pub screen_check: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TestResult {
    pub name: String,
    pub passed: bool,
    pub output: String,
    pub timed_out: bool,
    pub always_detail: bool,
    pub device: String,
}

#[derive(Clone, Debug, Default)]
pub struct SuiteResults {
    pub suite_name: String,
    pub results: Vec<TestResult>,
}

#[derive(Clone, Debug, Default)]
pub struct MgbaTestDetail {
    pub name: String,
    pub passed: bool,
    pub actual: String,
    pub expected: String,
}

#[derive(Clone, Debug, Default)]
pub struct MgbaSuiteDetail {
    pub name: String,
    pub passes: isize,
    pub total: isize,
    pub tests: Vec<MgbaTestDetail>,
    pub timed_out: bool,
}

pub const TreeStamp: &str = ".dingbat-files";

pub fn stamp_tree(dir: &str) {
    let mut files: Vec<String> = Vec::new();
    for path in walk_dir_rec(dir, true) {
        files.push(path);
    }
    write_file(&join(dir, TreeStamp), &files.join("\n"));
}

pub fn tree_intact(dir: &str) -> bool {
    let stamp = join(dir, TreeStamp);
    if !file_exists(&stamp) {
        return false;
    }
    for rel in split_lines(&read_file(&stamp)) {
        if rel.len() > 0 && !file_exists(&join(dir, &rel)) {
            return false;
        }
    }
    true
}

pub fn download_file(url: &str, path: &str, first_bytes: isize) {
    let range = if first_bytes > 0 { format!("-r 0-{} ", first_bytes - 1) } else { String::new() };
    let cmd = format!(
        "{}{}{}{}",
        "curl -L --fail --show-error --silent ",
        "--retry 5 --retry-all-errors --retry-delay 3 ",
        "--connect-timeout 30 --max-time 600 ",
        range
    ) + &format!("-o {} {}", quote_shell(path), quote_shell(url));
    // execCmdEx's default options merge stderr.
    let (output, code) = exec_cmd_ex(&cmd, true);
    if code != 0 {
        println!("Failed to download {} (curl exit {}): {}", url, code, output);
        std::process::exit(1);
    }
}

pub const GbBundleVersion: &str = "v7.0";

pub fn ensure_gameboy_test_roms() -> String {
    let dir = join(&RomCacheDir, "game-boy-test-roms");
    if dir_exists(&dir) && tree_intact(&dir) {
        return dir;
    }
    if dir_exists(&dir) {
        println!("Cached game-boy-test-roms directory is incomplete, re-downloading...");
        remove_dir(&dir);
    }
    println!("Downloading game-boy-test-roms release...");
    create_dir(&RomCacheDir);
    let url = format!(
        "https://github.com/c-sp/game-boy-test-roms/releases/download/{}/game-boy-test-roms-{}.zip",
        GbBundleVersion, GbBundleVersion
    );
    let pid = get_current_process_id().to_string();
    let zipfile = join(&RomCacheDir, "gb-roms-") + &pid + ".zip";
    let staging = join(&RomCacheDir, "game-boy-test-roms-") + &pid;
    download_file(&url, &zipfile, 0);
    if let Err(e) = zip::extract_all(&zipfile, &staging) {
        println!("Failed to extract: {}", e);
        if dir_exists(&staging) {
            remove_dir(&staging);
        }
        remove_file(&zipfile);
        std::process::exit(1);
    }
    remove_file(&zipfile);
    stamp_tree(&staging);
    if move_dir(&staging, &dir).is_err() {
        // Another runner put its copy in place first
        remove_dir(&staging);
    }
    dir
}

pub fn find_roms(dir: &str, ext: &str) -> Vec<String> {
    let mut roms: Vec<String> = Vec::new();
    for (kind, path) in walk_dir(dir) {
        if kind == pcFile && path.ends_with(ext) {
            roms.push(path);
        }
    }
    roms.sort();
    roms
}

pub fn find_roms_recursive(dir: &str, ext: &str) -> Vec<String> {
    let mut roms: Vec<String> = Vec::new();
    for path in walk_dir_rec(dir, false) {
        if path.ends_with(ext) {
            roms.push(path);
        }
    }
    roms.sort();
    roms
}

pub fn skip_ppm_header(data: &[u8]) -> usize {
    let mut pos = 0usize;
    for _ in 0..3 {
        while pos < data.len() && data[pos] != b'\n' {
            pos += 1;
        }
        pos += 1;
    }
    pos
}

pub fn read_ppm_greyscale(path: &str) -> Vec<u8> {
    let data = read_file_bytes(path);
    let mut pos = skip_ppm_header(&data);
    let mut pixels: Vec<u8> = Vec::new();
    while pos + 2 < data.len() {
        pixels.push(data[pos]);
        pos += 3;
    }
    pixels
}

pub fn read_ppm_rgb(path: &str) -> Vec<u8> {
    let data = read_file_bytes(path);
    let mut pos = skip_ppm_header(&data);
    let mut pixels: Vec<u8> = Vec::new();
    while pos < data.len() {
        pixels.push(data[pos]);
        pos += 1;
    }
    pixels
}

pub fn ensure_rom_download(url: &str, filename: &str, expect_sha: &str) -> String {
    let path = join(&RomCacheDir, filename);
    if !file_exists(&path) {
        println!("Downloading {}...", filename);
        create_dir(&RomCacheDir);
        download_file(url, &path, 0);
    }
    if expect_sha.len() > 0 {
        let got = to_lower_ascii(&secure_hash_file(&path));
        if got != expect_sha {
            println!("  !! {} is not the build these results were baselined on", filename);
            println!("     expected sha1 {}", expect_sha);
            println!("     got             {}", got);
            println!("     scoring it anyway; rebaseline and update the constant if this is intended");
        }
    }
    path
}

pub fn ensure_png_download(url: &str, filename: &str) -> String {
    let path = join(&RomCacheDir, filename);
    if file_exists(&path) {
        return path;
    }
    create_dir(&RomCacheDir);
    download_file(url, &path, 0);
    path
}

pub fn load_verdict_glyphs(asm_path: &str) -> Vec<(u8, [u8; 8])> {
    let mut result: Vec<(u8, [u8; 8])> = Vec::new();
    let mut words: Vec<u32> = Vec::new();
    // PORT: lines(file) -> the file's lines (no trailing empty line).
    let text = read_file(asm_path);
    let mut all = split_lines(&text);
    if all.last().map(|l| l.is_empty()).unwrap_or(false) {
        all.pop();
    }
    for line in all {
        let mut rest = line.clone();
        loop {
            let i = match rest.find("0x") {
                Some(i) => i,
                None => break,
            };
            if i + 10 > rest.len() {
                unhandled(format!("index {} not in 0 .. {}", i + 9, rest.len() as isize - 1), "IndexDefect");
            }
            let v = match parse_hex_int(&rest[i + 2..i + 10]) {
                Ok(v) => v,
                Err(e) => unhandled(e, "ValueError"),
            };
            words.push(v as u32);
            rest = rest[i + 10..].to_string();
        }
    }
    for g in 0..words.len() / 2 {
        let mut rows = [0u8; 8];
        for r in 0..8 {
            let w = words[2 * g + r / 4];
            rows[r] = ((w >> (8 * (r % 4))) & 0xFF) as u8;
        }
        result.push(((32 + g) as u8, rows));
    }
    result
}

pub fn read_verdict_text(ppm: &[u8], glyphs: &[(u8, [u8; 8])]) -> String {
    const w: isize = 240;
    const y0: isize = 76;
    let px = |x: isize, y: isize| -> (u8, u8, u8) {
        let b = (3 * (y * w + x)) as usize;
        (ppm[b], ppm[b + 1], ppm[b + 2])
    };
    let bg = px(0, 0);
    let mut best = String::new();
    let mut best_unknown = isize::MAX;
    for x0 in [56isize, 60] {
        let mut text: Vec<u8> = Vec::new();
        let mut unknown = 0isize;
        let mut cx = x0;
        while cx + 8 <= w {
            let mut cell = [0u8; 8];
            for r in 0..8isize {
                for c in 0..8isize {
                    if px(cx + c, y0 + r) != bg {
                        cell[r as usize] = cell[r as usize] | (1u8 << c);
                    }
                }
            }
            let mut ch = b'?';
            for (k, g) in glyphs {
                if *g == cell {
                    ch = *k;
                    break;
                }
            }
            if ch == b'?' {
                unknown += 1;
            }
            text.push(ch);
            cx += 8;
        }
        if unknown < best_unknown {
            best_unknown = unknown;
            best = strip(&String::from_utf8_lossy(&text));
        }
    }
    best
}

pub fn console_verdict_of(lines: &[String], checks: isize) -> (bool, String) {
    let mut failed: Vec<String> = Vec::new();
    let mut passes = 0isize;
    let mut pass_n = String::new();
    let mut total_n = String::new();
    for l in lines {
        if l == "congratulations!" {
            return (true, String::new());
        }
        if l.starts_with("pass:") {
            pass_n = strip(&l[5..]);
        } else if l.starts_with("total:") {
            total_n = strip(&l[6..]);
        } else if l.contains(": FAIL") {
            failed.push(l[..l.find(": FAIL").unwrap()].to_string());
        } else if l.contains(": PASS") {
            passes += 1;
        }
    }
    let names = failed.join(", ");
    if pass_n.len() > 0 && total_n.len() > 0 {
        return (false, pass_n + "/" + &total_n + " checks; failing: " + &names);
    }
    if checks > 0 {
        if passes == checks && failed.len() == 0 {
            return (true, String::new());
        }
        return (false, "failing on screen: ".to_string() + &names);
    }
    (false, "no verdict on screen".to_string())
}

thread_local! {
    // --bios: GBA screenshot tests run on this BIOS image instead of the HLE.
    pub static screenshot_bios: RefCell<String> = RefCell::new(String::new());
}

fn fmt_f1(x: f64) -> String {
    format!("{:.1}", x)
}

pub fn run_test(test: &TestDef, harness_path: &str) -> TestResult {
    let mode_str = match test.mode {
        tmSerial => "serial",
        tmSram => "sram",
        tmMooneye => "mooneye",
        tmMgba => "mgba",
        tmMgbaSuite => "mgba-suite",
        tmScreenshot => "screenshot",
        tmJsmolka => "jsmolka",
        tmFuzzArm => "fuzzarm",
        tmMagenGreen => "magen-green",
        tmMagenNoRed => "magen-nored",
        tmMicrotest => "microtest",
        tmMbc30Test => "mbc30test",
    };
    if test.mode == tmScreenshot {
        let tmp_ppm = join(&get_temp_dir(), "dingbat_test_")
            + &split_file(&test.rom_path).1
            + "-"
            + &get_current_process_id().to_string()
            + ".ppm";
        let mut cmd = format!(
            "{} {} --mode=screenshot --timeout={} --screenshot={}",
            quote_shell(harness_path),
            quote_shell(&test.rom_path),
            test.timeout,
            quote_shell(&tmp_ppm)
        );
        if test.color {
            cmd.push_str(" --color");
        }
        if test.cgb {
            cmd.push_str(" --cgb");
        }
        if test.dmg {
            cmd.push_str(" --dmg");
        }
        if test.sgb {
            cmd.push_str(" --sgb");
        }
        if test.model.len() > 0 {
            cmd.push_str(&(" --model=".to_string() + &test.model));
        }
        if test.no_save {
            cmd.push_str(" --nosave");
        }
        if test.press.len() > 0 {
            cmd.push_str(&(" --press=".to_string() + &test.press));
        }
        if test.input.len() > 0 {
            cmd.push_str(&(" --input=".to_string() + &quote_shell(&test.input)));
        }
        let bios = screenshot_bios.with(|b| b.borrow().clone());
        if bios.len() > 0 && test.rom_path.ends_with(".gba") {
            cmd.push_str(&(" --bios=".to_string() + &quote_shell(&bios)));
        }
        if test.console_verdict {
            cmd.push_str(" --console");
        }
        let (run_output, run_code) = exec_cmd_ex(&cmd, false);
        if run_code != 0 {
            return TestResult {
                name: test.name.clone(),
                passed: false,
                output: strip(&run_output),
                ..Default::default()
            };
        }
        if test.console_verdict {
            remove_file(&tmp_ppm);
            let mut text: Vec<String> = Vec::new();
            for l in split_lines(&run_output) {
                if l.starts_with("CONSOLE ") {
                    text.push(l[8..].to_string());
                }
            }
            let (passed, detail) = console_verdict_of(&text, test.console_checks);
            return TestResult { name: test.name.clone(), passed, output: detail, ..Default::default() };
        }
        if test.agbeeg_check.len() > 0 {
            remove_file(&tmp_ppm);
            let line = "AGBEEG ".to_string() + &test.agbeeg_check + " ";
            for l in split_lines(&run_output) {
                if l.starts_with(&line) {
                    let verdict = strip(&l[line.len()..]);
                    return TestResult {
                        name: test.name.clone(),
                        passed: verdict == "PASS",
                        output: verdict,
                        ..Default::default()
                    };
                }
            }
            return TestResult {
                name: test.name.clone(),
                passed: false,
                output: "not reported".into(),
                ..Default::default()
            };
        }
        if test.verdict_glyphs.len() > 0 {
            let text = read_verdict_text(&read_ppm_rgb(&tmp_ppm), &load_verdict_glyphs(&test.verdict_glyphs));
            remove_file(&tmp_ppm);
            return TestResult {
                name: test.name.clone(),
                passed: text == "All tests passed",
                output: if text.len() > 0 { text } else { "no verdict on screen".into() },
                ..Default::default()
            };
        }
        if test.pass_rgb.len() > 0 {
            let px = read_ppm_rgb(&tmp_ppm);
            remove_file(&tmp_ppm);
            let n = px.len();
            let got = format!("{:02X}{:02X}{:02X}", px[n - 3], px[n - 2], px[n - 1]);
            return TestResult {
                name: test.name.clone(),
                passed: got == to_upper_ascii(&test.pass_rgb),
                output: format!("bottom-right pixel #{}, pass is #{}", got, to_upper_ascii(&test.pass_rgb)),
                ..Default::default()
            };
        }
        if test.expected_hash.len() > 0 {
            // No reference image ships with these ROMs; the gate is a pinned frame
            // hash (build_jsmolka_tests).
            let mut h = 0xCBF29CE484222325u64;
            for c in read_file_bytes(&tmp_ppm) {
                h = (h ^ (c as u64)).wrapping_mul(0x100000001B3u64);
            }
            remove_file(&tmp_ppm);
            let got = to_hex(h, 16);
            if test.expected_hash == "unpinned" {
                return TestResult {
                    name: test.name.clone(),
                    passed: false,
                    output: format!("no all-pass frame pinned yet (frame hash {})", got),
                    ..Default::default()
                };
            }
            return TestResult {
                name: test.name.clone(),
                passed: got == test.expected_hash,
                output: if got == test.expected_hash {
                    "frame hash ".to_string() + &got
                } else {
                    format!("frame hash {}, expected {}", got, test.expected_hash)
                },
                ..Default::default()
            };
        }
        let actual = if test.color { read_ppm_rgb(&tmp_ppm) } else { read_ppm_greyscale(&tmp_ppm) };
        remove_file(&tmp_ppm);
        let score_against = |png_path: &str| -> (isize, isize, String) {
            let mut expected = match read_png(png_path) {
                Ok(p) => p,
                Err(e) => unhandled(e, "IOError"),
            };
            if !test.color && expected.channels == 3 {
                let mut grey = vec![0u8; expected.pixels.len() / 3];
                for i in 0..grey.len() {
                    grey[i] = expected.pixels[i * 3];
                }
                expected.pixels = grey;
                expected.channels = 1;
            } else if test.color && expected.channels == 1 {
                let mut rgb = vec![0u8; expected.pixels.len() * 3];
                for i in 0..expected.pixels.len() {
                    rgb[i * 3] = expected.pixels[i];
                    rgb[i * 3 + 1] = expected.pixels[i];
                    rgb[i * 3 + 2] = expected.pixels[i];
                }
                expected.pixels = rgb;
                expected.channels = 3;
            }
            if actual.len() != expected.pixels.len() {
                return (0, 0, format!("size mismatch: {} vs {}", actual.len(), expected.pixels.len()));
            }
            let bytes_per_pixel: usize = if expected.channels == 3 { 3 } else { 1 };
            let total_pixels = actual.len() / bytes_per_pixel;
            let mut diff_count = 0isize;
            if test.grey_tolerance > 0 {
                // The shootout's own rule (util.py `compareImage`): 8-bit luma per
                // pixel within a tolerance. See `grey_tolerance` on TestDef.
                let luma = |p: &[u8], base: usize, n: usize| -> isize {
                    if n == 1 {
                        p[base] as isize
                    } else {
                        (299 * p[base] as isize + 587 * p[base + 1] as isize + 114 * p[base + 2] as isize) / 1000
                    }
                };
                for px in 0..total_pixels {
                    let base = px * bytes_per_pixel;
                    if (luma(&actual, base, bytes_per_pixel) - luma(&expected.pixels, base, bytes_per_pixel)).abs()
                        > test.grey_tolerance
                    {
                        diff_count += 1;
                    }
                }
            } else {
                for px in 0..total_pixels {
                    let base = px * bytes_per_pixel;
                    let mut differs = false;
                    for c in 0..bytes_per_pixel {
                        if actual[base + c] != expected.pixels[base + c] {
                            differs = true;
                            break;
                        }
                    }
                    if differs {
                        diff_count += 1;
                    }
                }
            }
            (total_pixels as isize - diff_count, total_pixels as isize, String::new())
        };

        // A test passes if the frame matches ANY of its references; when none match,
        // report the closest one, since that is the reference worth diffing against.
        let mut best_matched: isize = -1;
        let mut best_total: isize = 0;
        let mut best_name = String::new();
        let mut last_err = String::new();
        let mut refs: Vec<String> = vec![test.expected_png.clone()];
        refs.extend(test.alt_pngs.iter().cloned());
        for png_path in &refs {
            let (matched, total, err) = score_against(png_path);
            if err.len() > 0 {
                last_err = err;
                continue;
            }
            if matched == total {
                best_matched = matched;
                best_total = total;
                best_name = png_path.clone();
                break;
            }
            if matched > best_matched {
                best_matched = matched;
                best_total = total;
                best_name = png_path.clone();
            }
        }
        if best_matched < 0 {
            return TestResult { name: test.name.clone(), passed: false, output: last_err, ..Default::default() };
        }
        let pct = 100.0 * best_matched as f64 / best_total as f64;
        let passed = best_matched == best_total;
        let which =
            if test.alt_pngs.len() > 0 { " vs ".to_string() + &extract_filename(&best_name) } else { String::new() };
        TestResult {
            name: test.name.clone(),
            passed,
            output: format!("{}% correct ({}/{} pixels match){}", fmt_f1(pct), best_matched, best_total, which),
            ..Default::default()
        }
    } else {
        let mut cmd = format!(
            "{} {} --mode={} --timeout={}",
            quote_shell(harness_path),
            quote_shell(&test.rom_path),
            mode_str,
            test.timeout
        );
        if test.cgb {
            cmd.push_str(" --cgb");
        }
        if test.dmg {
            cmd.push_str(" --dmg");
        }
        if test.sgb {
            cmd.push_str(" --sgb");
        }
        if test.model.len() > 0 {
            cmd.push_str(&(" --model=".to_string() + &test.model));
        }
        if test.no_save {
            cmd.push_str(" --nosave");
        }
        if test.ed_breakpoint {
            cmd.push_str(" --ed-breakpoint");
        }
        if test.bb_breakpoint {
            cmd.push_str(" --bb-breakpoint");
        }
        if test.screen_check {
            cmd.push_str(" --screen-check");
        }
        if test.mbc30_screen.len() > 0 {
            cmd.push_str(&(" --mbc30-screen=".to_string() + &test.mbc30_screen));
        }
        if test.serial_pass.len() > 0 {
            cmd.push_str(&(" --serial-pass=".to_string() + &quote_shell(&test.serial_pass)));
        }
        if test.serial_fail.len() > 0 {
            cmd.push_str(&(" --serial-fail=".to_string() + &quote_shell(&test.serial_fail)));
        }
        if test.input.len() > 0 {
            cmd.push_str(&(" --input=".to_string() + &quote_shell(&test.input)));
        }
        // fuzzarm writes its triage to stderr. execCmdEx reads only stdout, so
        // stderr must be merged: unread, it is lost and deadlocks once the triage
        // outgrows the pipe buffer (500 failures is ~100 KB).
        let merge = test.mode == tmFuzzArm;
        let (output, code) = exec_cmd_ex(&cmd, merge);
        let mut text = strip(&output);
        if test.mode == tmFuzzArm {
            // Keep only the "FUZZARM: " verdict for results.md. Match on the marker,
            // not position: the merged streams interleave unpredictably. Echo the
            // rest on failure so the triage lands in the runner's log.
            const Marker: &str = "FUZZARM: ";
            let mut verdict = String::new();
            for line in split_lines(&text) {
                let s = strip(&line);
                if s.starts_with(Marker) {
                    verdict = s[Marker.len()..].to_string();
                }
            }
            if code != 0 {
                for line in split_lines(&text) {
                    let s = strip(&line);
                    if s.len() > 0 && !s.starts_with(Marker) {
                        println!("{}", line);
                    }
                }
            }
            if verdict.len() > 0 {
                text = verdict;
            }
        }
        if test.mode == tmMicrotest {
            // Keep only the $FF80/$FF81/$FF82 line: a verdict of 0x00 (never
            // written) reads very differently from 0xFF (ran and mismatched).
            for line in split_lines(&text) {
                if line.starts_with("MICROTEST actual") {
                    text = line["MICROTEST ".len()..].to_string();
                    break;
                }
            }
        }
        if test.mode == tmMbc30Test {
            // The one verdict line (the harness's screen dump goes to stderr).
            for line in split_lines(&text) {
                if line.starts_with("MBC30TEST: ") {
                    text = line["MBC30TEST: ".len()..].to_string();
                    break;
                }
            }
        }
        let timed_out = output.contains("TIMEOUT") || text.contains("timed out");
        TestResult { name: test.name.clone(), passed: code == 0, output: text, timed_out, ..Default::default() }
    }
}

/// std/parseopt, as far as main() reads it: `--key[=|:]val` long options,
/// `-abc` short ones (one per character), everything else an argument.
#[derive(PartialEq)]
enum CmdLineKind {
    cmdEnd,
    cmdArgument,
    cmdLongOption,
    cmdShortOption,
}
use CmdLineKind::*;

struct OptParser {
    cmds: Vec<String>,
    idx: usize,
    short_rest: String,
    kind: CmdLineKind,
    key: String,
    val: String,
}

impl OptParser {
    fn next(&mut self) {
        if self.short_rest.len() > 0 {
            let rest = std::mem::take(&mut self.short_rest);
            self.short(&rest);
            return;
        }
        if self.idx >= self.cmds.len() {
            self.kind = cmdEnd;
            return;
        }
        let cmd = self.cmds[self.idx].clone();
        self.idx += 1;
        self.key.clear();
        self.val.clear();
        if let Some(body) = cmd.strip_prefix("--") {
            self.kind = cmdLongOption;
            match body.find(|c| c == ':' || c == '=') {
                Some(p) => {
                    self.key = body[..p].to_string();
                    self.val = body[p + 1..].to_string();
                }
                None => self.key = body.to_string(),
            }
        } else if cmd.len() > 1 && cmd.starts_with('-') {
            self.short(&cmd[1..]);
        } else {
            self.kind = cmdArgument;
            self.key = cmd;
        }
    }

    fn short(&mut self, s: &str) {
        self.kind = cmdShortOption;
        self.key.clear();
        self.val.clear();
        let mut chars = s.chars();
        if let Some(c) = chars.next() {
            self.key.push(c);
        }
        let rest = chars.as_str();
        if rest.starts_with(':') || rest.starts_with('=') {
            self.val = rest[1..].to_string();
        } else {
            self.short_rest = rest.to_string();
        }
    }
}

fn main() {
    let harness_name = "dingbat_test";
    // PORT: DINGBAT_TEST_HARNESS, else the harness beside this executable.
    let harness = {
        let env = get_env("DINGBAT_TEST_HARNESS");
        if env.len() > 0 {
            env
        } else {
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            join(&parent_dir(&exe), harness_name)
        }
    };
    if !file_exists(&harness) {
        println!("Error: dingbat_test not found. Run 'nimble test_build' first.");
        std::process::exit(1);
    }

    let mut bios_path = String::new();
    let mut apu_only = false;
    let mut gba_only = false;
    let mut sst_only = false;
    let mut docboy_only = false;
    let mut p = OptParser {
        cmds: std::env::args().skip(1).collect(),
        idx: 0,
        short_rest: String::new(),
        kind: cmdEnd,
        key: String::new(),
        val: String::new(),
    };
    loop {
        p.next();
        match p.kind {
            cmdEnd => break,
            cmdArgument => {}
            cmdLongOption | cmdShortOption => match p.key.as_str() {
                "bios" => {
                    let mut v = p.val.clone();
                    if v.len() == 0 {
                        p.next();
                        v = p.key.clone();
                    }
                    bios_path = v.clone();
                    screenshot_bios.with(|b| *b.borrow_mut() = v);
                }
                "apu" => apu_only = true,
                "suite" => {
                    let mut v = p.val.clone();
                    if v.len() == 0 {
                        p.next();
                        v = p.key.clone();
                    }
                    if v == "apu" {
                        apu_only = true;
                    } else if v == "gba" {
                        gba_only = true;
                    } else if v == "singlestep" {
                        sst_only = true;
                    } else if v == "docboy" {
                        docboy_only = true;
                    } else {
                        println!("Unknown suite: {} (only 'apu', 'gba', 'singlestep' or 'docboy' can be selected)", v);
                        std::process::exit(1);
                    }
                }
                _ => {}
            },
        }
    }

    // --apu (or --suite=apu): run ONLY the GB APU suites and print tallies
    // without touching any results file. They are also in the default run.
    if apu_only {
        let gb_roms = ensure_gameboy_test_roms();
        let no_previous: HashMap<String, bool> = HashMap::new();
        let mut apu_suites: Vec<SuiteResults> = Vec::new();
        let mut apu_regressions: Vec<String> = Vec::new();
        apu_suites.push(run_suite(
            "Game Boy - Blargg dmg_sound",
            &build_blargg_sound_tests(&join(&join(&gb_roms, "blargg"), "dmg_sound"), "dmg_sound", false),
            &harness,
            &no_previous,
            &mut apu_regressions,
        ));
        apu_suites.push(run_suite(
            "Game Boy - Blargg cgb_sound",
            &build_blargg_sound_tests(&join(&join(&gb_roms, "blargg"), "cgb_sound"), "cgb_sound", true),
            &harness,
            &no_previous,
            &mut apu_regressions,
        ));
        apu_suites.push(run_suite(
            "Game Boy - SameSuite APU",
            &build_samesuite_apu_tests(&join(&gb_roms, "same-suite")),
            &harness,
            &no_previous,
            &mut apu_regressions,
        ));
        let mut apu_total = 0usize;
        let mut apu_pass = 0usize;
        println!();
        for suite in &apu_suites {
            let passes = suite.results.iter().filter(|r| r.passed).count();
            println!("{}: {}/{} pass", suite.suite_name, passes, suite.results.len());
            apu_total += suite.results.len();
            apu_pass += passes;
        }
        println!("\nAPU total: {}, Pass: {}, Fail: {}", apu_total, apu_pass, apu_total - apu_pass);
        std::process::exit(0);
    }

    // --suite=singlestep: run ONLY the SingleStepTests CPU vectors (both
    // cores) and print tallies without touching any results file.
    if sst_only {
        let no_previous: HashMap<String, bool> = HashMap::new();
        let mut sst_regressions: Vec<String> = Vec::new();
        let mut sst_detail: Vec<(String, Vec<SstRow>)> = Vec::new();
        let mut sst_suites: Vec<SuiteResults> = Vec::new();
        let v = ensure_sm83_vectors();
        sst_suites.push(run_singlestep_suite(
            "sm83",
            "Game Boy - SingleStepTests SM83",
            &v,
            &no_previous,
            &HashMap::new(),
            &mut sst_regressions,
            &mut sst_detail,
        ));
        let v = ensure_arm7tdmi_vectors();
        sst_suites.push(run_singlestep_suite(
            "arm7tdmi",
            "GBA - SingleStepTests ARM7TDMI",
            &v,
            &no_previous,
            &HashMap::new(),
            &mut sst_regressions,
            &mut sst_detail,
        ));
        println!();
        for suite in &sst_suites {
            println!(
                "{}: {}/{} pass",
                suite.suite_name,
                suite.results.iter().filter(|r| r.passed).count(),
                suite.results.len()
            );
        }
        std::process::exit(0);
    }

    // --suite=docboy: run ONLY the DocBoy suite and print its tallies without
    // touching any results file.
    if docboy_only {
        let mut docboy_regressions: Vec<String> = Vec::new();
        let mut docboy_groups: Vec<DocboyGroup> = Vec::new();
        let r =
            run_docboy_suite(&harness, &HashMap::new(), &HashMap::new(), &mut docboy_regressions, &mut docboy_groups);
        let mut p = 0isize;
        let mut t = 0isize;
        for g in &docboy_groups {
            p += g.passes;
            t += g.total;
        }
        println!(
            "\n{}: {}/{} pass ({}/{} sections green)",
            r.suite_name,
            p,
            t,
            r.results.iter().filter(|x| x.passed).count(),
            r.results.len()
        );
        std::process::exit(0);
    }

    // --suite=gba: run ONLY the GBA suites and print tallies without touching
    // any results file.
    if gba_only {
        let no_previous: HashMap<String, bool> = HashMap::new();
        let mut gba_regressions: Vec<String> = Vec::new();
        let mut gba_suites: Vec<SuiteResults> = Vec::new();
        let mut mgba_detail: Vec<MgbaSuiteDetail> = Vec::new();
        gba_suites.push(run_mgba_suite(&harness, &no_previous, &mut gba_regressions, &mut mgba_detail, &bios_path));
        let t = build_jsmolka_tests(&ensure_jsmolka_test_roms());
        gba_suites.push(run_suite("GBA - jsmolka gba-tests", &t, &harness, &no_previous, &mut gba_regressions));
        let t = build_fuzzarm_tests(&ensure_fuzzarm_test_roms());
        gba_suites.push(run_suite("GBA - FuzzARM", &t, &harness, &no_previous, &mut gba_regressions));
        let a = ensure_github_tree("alyosha-tas/gba-tests", AlyoshaRev, "alyosha-gba-tests", &RomCacheDir);
        let b = ensure_github_tree("png183/gba-tests", Png183Rev, "png183-gba-tests", &RomCacheDir);
        let c = ensure_jsmolka_test_roms();
        let t = build_alyosha_tests(&a, &b, &c);
        gba_suites.push(run_suite("GBA - alyosha gba-tests", &t, &harness, &no_previous, &mut gba_regressions));
        let t = build_peterlemon_bios_tests();
        gba_suites.push(run_suite("GBA - PeterLemon BIOS", &t, &harness, &no_previous, &mut gba_regressions));
        let t = build_gba_misc_tests();
        gba_suites.push(run_suite("GBA - Other test ROMs", &t, &harness, &no_previous, &mut gba_regressions));
        let t = build_nba_hwtest_tests();
        gba_suites.push(run_suite("GBA - NBA hw-test", &t, &harness, &no_previous, &mut gba_regressions));
        let t = build_hwverified_tests();
        gba_suites.push(run_suite("GBA - hwverified (AGS-001)", &t, &harness, &no_previous, &mut gba_regressions));
        let mut dbsuite_groups: Vec<DbsuiteGroup> = Vec::new();
        gba_suites.push(run_dbsuite(
            &harness,
            &no_previous,
            &HashMap::new(),
            &mut gba_regressions,
            &mut dbsuite_groups,
            &bios_path,
        ));
        let mut sst_detail: Vec<(String, Vec<SstRow>)> = Vec::new();
        let v = ensure_arm7tdmi_vectors();
        gba_suites.push(run_singlestep_suite(
            "arm7tdmi",
            "GBA - SingleStepTests ARM7TDMI",
            &v,
            &no_previous,
            &HashMap::new(),
            &mut gba_regressions,
            &mut sst_detail,
        ));
        println!();
        for suite in &gba_suites {
            println!(
                "{}: {}/{} pass",
                suite.suite_name,
                suite.results.iter().filter(|r| r.passed).count(),
                suite.results.len()
            );
        }
        std::process::exit(0);
    }

    // PORT: DINGBAT_RESULTS_DIR, else tests/ under the current directory.
    let results_dir = {
        let env = get_env("DINGBAT_RESULTS_DIR");
        if env.len() > 0 { env } else { join(&get_current_dir(), "tests") }
    };
    let results_path = join(&results_dir, "results.md");
    let previous = load_previous_results(&results_path);
    let mut previous_counts = load_previous_counts(&results_path);
    load_singlestep_counts(&join(&results_dir, "results_singlestep.md"), &mut previous_counts);

    let mut all_suites: Vec<SuiteResults> = Vec::new();
    let mut regressions: Vec<String> = Vec::new();

    let gb_test_roms_dir = ensure_gameboy_test_roms();

    let blargg_tests = build_blargg_tests(&join(&gb_test_roms_dir, "blargg"));
    all_suites.push(run_suite("Game Boy - Blargg", &blargg_tests, &harness, &previous, &mut regressions));

    let t = build_blargg_sound_tests(&join(&join(&gb_test_roms_dir, "blargg"), "dmg_sound"), "dmg_sound", false);
    all_suites.push(run_suite("Game Boy - Blargg dmg_sound", &t, &harness, &previous, &mut regressions));
    let t = build_blargg_sound_tests(&join(&join(&gb_test_roms_dir, "blargg"), "cgb_sound"), "cgb_sound", true);
    all_suites.push(run_suite("Game Boy - Blargg cgb_sound", &t, &harness, &previous, &mut regressions));

    let mooneye_tests = build_mooneye_tests(&gb_test_roms_dir);
    all_suites.push(run_suite("Game Boy - Mooneye", &mooneye_tests, &harness, &previous, &mut regressions));

    let mut mgba_detail: Vec<MgbaSuiteDetail> = Vec::new();
    let mgba_results = run_mgba_suite(&harness, &previous, &mut regressions, &mut mgba_detail, &bios_path);
    all_suites.push(mgba_results);

    let jsmolka_tests = build_jsmolka_tests(&ensure_jsmolka_test_roms());
    all_suites.push(run_suite("GBA - jsmolka gba-tests", &jsmolka_tests, &harness, &previous, &mut regressions));

    let a = ensure_github_tree("alyosha-tas/gba-tests", AlyoshaRev, "alyosha-gba-tests", &RomCacheDir);
    let b = ensure_github_tree("png183/gba-tests", Png183Rev, "png183-gba-tests", &RomCacheDir);
    let c = ensure_jsmolka_test_roms();
    let alyosha_tests = build_alyosha_tests(&a, &b, &c);
    all_suites.push(run_suite("GBA - alyosha gba-tests", &alyosha_tests, &harness, &previous, &mut regressions));

    let t = build_peterlemon_bios_tests();
    all_suites.push(run_suite("GBA - PeterLemon BIOS", &t, &harness, &previous, &mut regressions));

    let t = build_gba_misc_tests();
    all_suites.push(run_suite("GBA - Other test ROMs", &t, &harness, &previous, &mut regressions));

    let t = build_nba_hwtest_tests();
    all_suites.push(run_suite("GBA - NBA hw-test", &t, &harness, &previous, &mut regressions));

    let t = build_hwverified_tests();
    all_suites.push(run_suite("GBA - hwverified (AGS-001)", &t, &harness, &previous, &mut regressions));

    let mut dbsuite_groups: Vec<DbsuiteGroup> = Vec::new();
    all_suites.push(run_dbsuite(
        &harness,
        &previous,
        &previous_counts,
        &mut regressions,
        &mut dbsuite_groups,
        &bios_path,
    ));

    let fuzzarm_tests = build_fuzzarm_tests(&ensure_fuzzarm_test_roms());
    all_suites.push(run_suite("GBA - FuzzARM", &fuzzarm_tests, &harness, &previous, &mut regressions));

    let acid2_tests = build_acid2_tests();
    all_suites.push(run_suite("Game Boy - Acid2", &acid2_tests, &harness, &previous, &mut regressions));

    let t = build_magen_tests();
    all_suites.push(run_suite("Game Boy - MagenTests", &t, &harness, &previous, &mut regressions));

    let mealybug_tests = build_mealybug_tests(&join(&gb_test_roms_dir, "mealybug-tearoom-tests"));
    all_suites.push(run_suite("Game Boy - Mealybug Tearoom", &mealybug_tests, &harness, &previous, &mut regressions));

    let t = build_mbc_tests();
    all_suites.push(run_suite("Game Boy - MBC", &t, &harness, &previous, &mut regressions));

    let t = build_gbmicrotest_tests(&join(&gb_test_roms_dir, "gbmicrotest"));
    all_suites.push(run_microtest_suite("Game Boy - GBMicrotest", &t, &harness, &previous, &mut regressions));

    let t = build_age_tests(&join(&gb_test_roms_dir, "age-test-roms"));
    all_suites.push(run_suite("Game Boy - AGE", &t, &harness, &previous, &mut regressions));

    let t = build_small_screenshot_tests(&gb_test_roms_dir);
    all_suites.push(run_suite("Game Boy - Screenshot suites", &t, &harness, &previous, &mut regressions));

    let t = build_samesuite_core_tests(&join(&gb_test_roms_dir, "same-suite"));
    all_suites.push(run_suite("Game Boy - SameSuite", &t, &harness, &previous, &mut regressions));

    let t = build_samesuite_apu_tests(&join(&gb_test_roms_dir, "same-suite"));
    all_suites.push(run_suite("Game Boy - SameSuite APU", &t, &harness, &previous, &mut regressions));

    let t = build_shootout_tests();
    all_suites.push(run_suite("Game Boy - Shootout ROMs", &t, &harness, &previous, &mut regressions));

    let t = build_wilbertpol_tests(&gb_test_roms_dir);
    all_suites.push(run_suite("Game Boy - Mooneye (wilbertpol)", &t, &harness, &previous, &mut regressions));

    let mut gambatte_groups: Vec<GambatteGroup> = Vec::new();
    all_suites.push(run_gambatte_suite(
        &harness,
        &previous,
        &previous_counts,
        &mut regressions,
        &mut gambatte_groups,
        &gb_test_roms_dir,
    ));

    let mut docboy_groups: Vec<DocboyGroup> = Vec::new();
    all_suites.push(run_docboy_suite(&harness, &previous, &previous_counts, &mut regressions, &mut docboy_groups));

    let mut sst_detail: Vec<(String, Vec<SstRow>)> = Vec::new();
    let v = ensure_sm83_vectors();
    all_suites.push(run_singlestep_suite(
        "sm83",
        "Game Boy - SingleStepTests SM83",
        &v,
        &previous,
        &previous_counts,
        &mut regressions,
        &mut sst_detail,
    ));
    let v = ensure_arm7tdmi_vectors();
    all_suites.push(run_singlestep_suite(
        "arm7tdmi",
        "GBA - SingleStepTests ARM7TDMI",
        &v,
        &previous,
        &previous_counts,
        &mut regressions,
        &mut sst_detail,
    ));

    create_dir(&results_dir);
    let mut docboy_pass = 0isize;
    let mut docboy_roms = 0isize;
    for g in &docboy_groups {
        docboy_pass += g.passes;
        docboy_roms += g.total;
    }
    write_file(&results_path, &generate_results_md(&all_suites, docboy_roms - docboy_pass, docboy_roms));
    let mgba_detail_path = join(&results_dir, "results_mgba_suite.md");
    write_file(&mgba_detail_path, &generate_mgba_detail_md(&mgba_detail));
    let dbsuite_detail_path = join(&results_dir, "results_dbsuite.md");
    write_file(&dbsuite_detail_path, &generate_dbsuite_detail_md(&dbsuite_groups));
    let gambatte_detail_path = join(&results_dir, "results_gambatte.md");
    let sst_detail_path = join(&results_dir, "results_singlestep.md");
    write_file(&sst_detail_path, &generate_singlestep_detail_md(&sst_detail));
    if gambatte_groups.len() > 0 {
        write_file(&gambatte_detail_path, &generate_gambatte_detail_md(&gambatte_groups));
    }
    let docboy_detail_path = join(&results_dir, "results_docboy.md");
    if docboy_groups.len() > 0 {
        write_file(&docboy_detail_path, &generate_docboy_detail_md(&docboy_groups));
    }
    println!("\nResults written to {}", results_path);
    println!("mGBA detail written to {}", mgba_detail_path);
    println!("dbsuite detail written to {}", dbsuite_detail_path);
    if gambatte_groups.len() > 0 {
        println!("gambatte detail written to {}", gambatte_detail_path);
    }

    let mut total = 0isize;
    let mut pass_count = 0isize;
    for suite in &all_suites {
        for r in &suite.results {
            total += 1;
            if r.passed {
                pass_count += 1;
            }
        }
    }
    println!("\nTotal: {}, Pass: {}, Fail: {}", total, pass_count, total - pass_count);

    if regressions.len() > 0 {
        println!("\n!!! REGRESSIONS DETECTED !!!");
        for r in &regressions {
            println!("  - {}", r);
        }
        std::process::exit(1);
    }
}
