//! Port of `tests/dingbat_test.nim`: the single-ROM harness every ROM suite
//! runs through (`tests/README.md` lists the modes). Same CLI, stdout and exit
//! codes as the Nim binary: `tests/dingbat_test_runner.nim` parses them.
//!
//! Split by what each part needs: `gb_modes.rs` / `gba_modes.rs` drive one
//! core; `link_modes.rs` holds every mode that needs link play, rollback or
//! rewind (`gb/link.rs`, `gba/link.rs`, `gba/netcore.rs`, `gba/netlink.rs`,
//! `gba/rollback.rs`, `common/linkproto.rs`, `common/linksync.rs`,
//! `common/rewind.rs`).
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, non_camel_case_types, unused)]

/// The test output a machine was given (Nim shares one `ref` between the
/// harness and the core; here the core owns it).
macro_rules! tout {
    ($emu:expr) => {
        $emu.test_output.as_mut().unwrap()
    };
}

#[path = "../../src/support/png_reader.rs"]
mod png_reader;
#[path = "../../src/support/gb_timed_input.rs"]
mod gb_timed_input;

mod gb_modes;
mod gba_modes;
mod link_modes;
// PENDING: netlink / speclink / speclinkbench / rollbacknet / rollbacksync
// need gba/netcore.rs, gba/netlink.rs and gba/rollback.rs (bucket L2). Until
// they land the real modes build only with `--features link_net`; without it
// those five modes say so and exit 1.
#[cfg(feature = "link_net")]
mod link_net_modes;
#[cfg(not(feature = "link_net"))]
#[path = "link_net_pending.rs"]
mod link_net_modes;

use std::io::Write;

use dingbat_core::common::input::Input;
use dingbat_core::common::test_output::{new_test_output, TestOutput};
use dingbat_core::gb as gbcore;
use dingbat_core::gba as gbacore;

use gb_modes::*;
use gba_modes::*;
use gb_timed_input::{arm_timed_inputs, parse_timed_inputs, timed_inputs_left, TimedInput, TimedInputSyntax};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TestMode {
    tmSerial,
    tmSram,
    tmMooneye,
    tmMgba,
    tmMgbaSuite,
    tmScreenshot,
    tmStateRoundtrip,
    tmRewindTest,
    tmLinkTest,
    tmNormLinkTest,
    tmNorm32LinkTest,
    tmAttachTest,
    tmNetLink,
    tmSpecLink,
    tmSpecLinkBench,
    tmRollback,
    tmRollbackNet,
    tmRollbackSync,
    tmGbLinkTest,
    tmJsmolka,
    tmFuzzArm,
    tmMagenGreen,
    tmMagenNoRed,
    tmGambatte,
    tmMicrotest,
    tmMbc30Test,
    tmDocboy,
}
use TestMode::*;

// ==================== Nim runtime stand-ins ====================

/// `quit(n)`: stdout is flushed first (a LineWriter holds nothing after a
/// newline, but a partial line must not be lost).
pub fn nim_quit(code: i32) -> ! {
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(code)
}

/// An exception nothing catches: Nim prints it to stderr and exits 1.
pub fn die(msg: &str) -> ! {
    let _ = std::io::stdout().flush();
    eprintln!("Error: unhandled exception: {msg}");
    nim_quit(1)
}

/// `echo` of a string holding arbitrary bytes.
pub fn echo_bytes(b: &[u8]) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(b);
    let _ = o.write_all(b"\n");
    let _ = o.flush();
}

/// `stderr.writeLine` of a string holding arbitrary bytes.
pub fn stderr_line(b: &[u8]) {
    let mut o = std::io::stderr().lock();
    let _ = o.write_all(b);
    let _ = o.write_all(b"\n");
}

/// `toHex(x, len)`: the low `len` hex digits, upper case.
pub fn nim_to_hex(v: u64, len: usize) -> String {
    let mut s = String::with_capacity(len);
    let mut n = v;
    let mut digits = vec![b'0'; len];
    for j in (0..len).rev() {
        digits[j] = b"0123456789ABCDEF"[(n & 0xF) as usize];
        n >>= 4;
    }
    s.push_str(std::str::from_utf8(&digits).unwrap());
    s
}

/// strutils.Whitespace
fn nim_is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | 0x0B | b'\r' | b'\n' | 0x0C)
}

/// `s.strip()`
pub fn nim_strip(b: &[u8]) -> &[u8] {
    let mut a = 0;
    let mut e = b.len();
    while a < e && nim_is_ws(b[a]) {
        a += 1;
    }
    while e > a && nim_is_ws(b[e - 1]) {
        e -= 1;
    }
    &b[a..e]
}

pub fn nim_strip_str(s: &str) -> String {
    String::from_utf8_lossy(nim_strip(s.as_bytes())).into_owned()
}

/// `s.strip(leading = false)`
pub fn nim_strip_trailing(b: &[u8]) -> &[u8] {
    let mut e = b.len();
    while e > 0 && nim_is_ws(b[e - 1]) {
        e -= 1;
    }
    &b[..e]
}

/// `haystack.contains(needle)` on byte strings.
pub fn bytes_contains(h: &[u8], n: &[u8]) -> bool {
    if n.is_empty() {
        return true;
    }
    h.windows(n.len()).any(|w| w == n)
}

/// strutils.parseBiggestInt: sign, digits, `_` after a digit, whole string.
pub fn nim_parse_biggest_int(s: &str) -> Result<i64, String> {
    let b = s.as_bytes();
    let mut sign: i64 = -1;
    let mut i = 0;
    let mut v: i64 = 0;
    if i < b.len() {
        if b[i] == b'+' {
            i += 1;
        } else if b[i] == b'-' {
            i += 1;
            sign = 1;
        }
    }
    let mut l = 0;
    if i < b.len() && b[i].is_ascii_digit() {
        while i < b.len() && b[i].is_ascii_digit() {
            let c = (b[i] - b'0') as i64;
            if v >= (i64::MIN + c) / 10 {
                v = v * 10 - c;
            } else {
                return Err("Parsed integer outside of valid range".to_string());
            }
            i += 1;
            while i < b.len() && b[i] == b'_' {
                i += 1;
            }
        }
        if sign == -1 && v == i64::MIN {
            return Err("Parsed integer outside of valid range".to_string());
        }
        v *= sign;
        l = i;
    }
    if l != b.len() || l == 0 {
        return Err(format!("invalid integer: {s}"));
    }
    Ok(v)
}

/// strutils.parseInt
pub fn nim_parse_int(s: &str) -> Result<isize, String> {
    nim_parse_biggest_int(s).map(|v| v as isize)
}

/// strutils.parseHexInt: optional `0x`/`#`, hex digits and `_`, whole string.
pub fn nim_parse_hex_int(s: &str) -> Result<isize, String> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut output: isize = 0;
    let mut found = false;
    if i + 1 < b.len() && b[i] == b'0' && (b[i + 1] == b'x' || b[i + 1] == b'X') {
        i += 2;
    } else if i < b.len() && b[i] == b'#' {
        i += 1;
    }
    while i < b.len() {
        let d = match b[i] {
            b'_' => {
                i += 1;
                continue;
            }
            b'0'..=b'9' => b[i] - b'0',
            b'a'..=b'f' => b[i] - b'a' + 10,
            b'A'..=b'F' => b[i] - b'A' + 10,
            _ => break,
        };
        output = (output << 4) | d as isize;
        found = true;
        i += 1;
    }
    let l = if found { i } else { 0 };
    if l != b.len() || l == 0 {
        return Err(format!("invalid hex integer: {s}"));
    }
    Ok(output)
}

/// `parseInt(x)` where nothing catches the ValueError.
pub fn parse_int_or_die(s: &str) -> isize {
    match nim_parse_int(s) {
        Ok(v) => v,
        Err(e) => die(&format!("{e} [ValueError]")),
    }
}

/// `getEnv(name)`: "" when unset.
pub fn get_env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

/// `path.splitFile().ext`
pub fn split_file_ext(path: &str) -> String {
    let b = path.as_bytes();
    let mut dot_pos = 0usize;
    let mut i = b.len();
    while i > 0 {
        i -= 1;
        if b[i] == b'/' || i == 0 {
            if dot_pos > i {
                return path[dot_pos..].to_string();
            }
            return String::new();
        } else if b[i] == b'.' && i > 0 && i < b.len() - 1 && b[i - 1] != b'/' && b[i + 1] != b'.' && dot_pos == 0 {
            dot_pos = i;
        }
    }
    String::new()
}

/// `path.changeFileExt(ext)` (ext with its dot)
pub fn change_file_ext(path: &str, ext: &str) -> String {
    let b = path.as_bytes();
    let mut ext_pos: isize = -1;
    let mut i = b.len() as isize - 1;
    while i >= 1 {
        if b[i as usize] == b'.' {
            ext_pos = i;
            break;
        } else if b[i as usize] == b'/' {
            break;
        }
        i -= 1;
    }
    if ext_pos < 0 {
        format!("{path}{ext}")
    } else {
        format!("{}{ext}", &path[..ext_pos as usize])
    }
}

/// `path.extractFilename`
pub fn extract_filename(path: &str) -> String {
    match path.rfind('/') {
        Some(p) => path[p + 1..].to_string(),
        None => path.to_string(),
    }
}

/// `a / b` on paths
pub fn path_join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// A constructor's `IOError` that nothing catches.
pub fn ok_or_die<T>(r: std::io::Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => die(&format!("{e} [IOError]")),
    }
}

// ==================== Nim's std/parseopt (NimMode) ====================

#[derive(Clone, Copy, PartialEq, Eq)]
enum CmdLineKind {
    cmdEnd,
    cmdArgument,
    cmdLongOption,
    cmdShortOption,
}
use CmdLineKind::*;

/// `initOptParser(commandLineParams())` with Nim 2.4's default rules
/// (NimMode, no shortNoVal/longNoVal, separators `=` and `:`).
struct OptParser {
    pos: usize,
    in_short_state: bool,
    cmds: Vec<String>,
    idx: usize,
    kind: CmdLineKind,
    key: String,
    val: String,
}

fn is_delim(c: u8) -> bool {
    c == b'\t' || c == b' '
}

fn is_sep(c: u8) -> bool {
    c == b'=' || c == b':'
}

fn parse_word(s: &[u8], i: usize, w: &mut Vec<u8>, long: bool) -> usize {
    let mut result = i;
    if result < s.len() && s[result] == b'"' {
        result += 1;
        while result < s.len() {
            if s[result] == b'"' {
                result += 1;
                break;
            }
            w.push(s[result]);
            result += 1;
        }
    } else {
        while result < s.len() && !(is_delim(s[result]) || (long && is_sep(s[result]))) {
            w.push(s[result]);
            result += 1;
        }
    }
    result
}

impl OptParser {
    fn new(cmds: Vec<String>) -> OptParser {
        OptParser { pos: 0, in_short_state: false, cmds, idx: 0, kind: cmdEnd, key: String::new(), val: String::new() }
    }

    fn advance(&mut self, n: usize) {
        self.pos = 0;
        self.idx += n;
    }

    fn handle_short_option(&mut self, cmd: &[u8]) {
        let mut i = self.pos;
        self.kind = cmdShortOption;
        let mut key = Vec::new();
        if i < cmd.len() {
            key.push(cmd[i]);
            i += 1;
        }
        self.key = String::from_utf8_lossy(&key).into_owned();
        self.in_short_state = true;
        while i < cmd.len() && is_delim(cmd[i]) {
            i += 1;
            self.in_short_state = false;
        }
        if i < cmd.len() && is_sep(cmd[i]) {
            i += 1;
            while i < cmd.len() && is_delim(cmd[i]) {
                i += 1;
            }
            self.val = String::from_utf8_lossy(&cmd[i..]).into_owned();
            self.in_short_state = false;
            self.advance(1);
            return;
        }
        self.pos = i;
        if i >= cmd.len() {
            self.in_short_state = false;
            self.advance(1);
        }
    }

    fn next(&mut self) {
        if self.idx >= self.cmds.len() {
            self.kind = cmdEnd;
            return;
        }
        let mut i = self.pos;
        {
            let cmd = self.cmds[self.idx].as_bytes();
            while i < cmd.len() && is_delim(cmd[i]) {
                i += 1;
            }
        }
        self.pos = i;
        self.key.clear();
        self.val.clear();
        if self.in_short_state {
            self.in_short_state = false;
            if i < self.cmds[self.idx].len() {
                let cmd = self.cmds[self.idx].clone().into_bytes();
                self.handle_short_option(&cmd);
                return;
            } else {
                self.advance(1);
                if self.idx >= self.cmds.len() {
                    self.kind = cmdEnd;
                    return;
                }
            }
        }
        let cmd = self.cmds[self.idx].clone().into_bytes();
        if i < cmd.len() && cmd[i] == b'-' {
            i += 1;
            if i < cmd.len() && cmd[i] == b'-' {
                self.kind = cmdLongOption;
                i += 1;
                let mut key = Vec::new();
                i = parse_word(&cmd, i, &mut key, true);
                self.key = String::from_utf8_lossy(&key).into_owned();
                while i < cmd.len() && is_delim(cmd[i]) {
                    i += 1;
                }
                if i < cmd.len() && is_sep(cmd[i]) {
                    i += 1;
                    while i < cmd.len() && is_delim(cmd[i]) {
                        i += 1;
                    }
                    if i >= cmd.len() && self.idx + 1 < self.cmds.len() {
                        self.val = self.cmds[self.idx + 1].clone();
                        self.advance(2);
                    } else {
                        self.val = String::from_utf8_lossy(&cmd[i..]).into_owned();
                        self.advance(1);
                    }
                } else if i < cmd.len() {
                    // Leave remainder of the current token to be parsed as an argument.
                    while i < cmd.len() && is_delim(cmd[i]) {
                        i += 1;
                    }
                    self.cmds[self.idx] = String::from_utf8_lossy(&cmd[i..]).into_owned();
                } else {
                    self.advance(1);
                }
            } else {
                self.pos = i;
                self.handle_short_option(&cmd);
            }
        } else {
            self.kind = cmdArgument;
            self.key = self.cmds[self.idx].clone();
            self.advance(1);
        }
    }

    /// The harness's `var v = p.val; if v.len == 0: p.next(); v = p.key`.
    fn value(&mut self) -> String {
        let mut v = self.val.clone();
        if v.len() == 0 {
            self.next();
            v = self.key.clone();
        }
        v
    }
}

// ==================== shared helpers ====================

// BGR555 -> 8-bit greyscale, mapping DMG_COLORS to the mealybug expected values.
// DMG_COLORS (four greys, lightest first) -> greyscale [0xFF, 0xAA, 0x55, 0x00]
pub fn bgr555_to_grey(c: u16) -> u8 {
    const greys: [u8; 4] = [0xFFu8, 0xAA, 0x55, 0x00];
    let shade = gbcore::dmg_shade(c);
    if shade >= 0 {
        greys[shade as usize]
    } else {
        // Fallback for non-DMG colors: generic BGR555 to greyscale
        let r = (c & 0x1F) as isize * 255 / 31;
        let g = ((c >> 5) & 0x1F) as isize * 255 / 31;
        let b = ((c >> 10) & 0x1F) as isize * 255 / 31;
        ((r + g + b) / 3) as u8
    }
}

// BGR555 -> RGB using CGB-acid2 convention: (c << 3) | (c >> 2)
pub fn bgr555_to_rgb(c: u16) -> [u8; 3] {
    let r5 = (c & 0x1F) as isize;
    let g5 = ((c >> 5) & 0x1F) as isize;
    let b5 = ((c >> 10) & 0x1F) as isize;
    [((r5 << 3) | (r5 >> 2)) as u8, ((g5 << 3) | (g5 >> 2)) as u8, ((b5 << 3) | (b5 >> 2)) as u8]
}

pub fn write_ppm(path: &str, buf: &[u16], w: isize, h: isize, color: bool) {
    let mut f: Vec<u8> = Vec::with_capacity(buf.len() * 3 + 32);
    f.extend_from_slice(format!("P6\n{w} {h}\n255\n").as_bytes());
    for &pixel in buf {
        if color {
            let rgb = bgr555_to_rgb(pixel);
            f.push(rgb[0]);
            f.push(rgb[1]);
            f.push(rgb[2]);
        } else {
            let grey = bgr555_to_grey(pixel);
            f.push(grey);
            f.push(grey);
            f.push(grey);
        }
    }
    // PORT: Nim's open(fmWrite) raises IOError when the file cannot be made.
    if let Err(e) = std::fs::write(path, &f) {
        die(&format!("cannot open: {path} ({e}) [IOError]"));
    }
}

/// FNV-1a over the framebuffer bytes
pub fn fb_hash(fb: &[u16]) -> u32 {
    let mut result = 0x811C9DC5u32;
    for &v in fb {
        result = (result ^ (v & 0xFF) as u32) * 0x01000193u32;
        result = (result ^ (v >> 8) as u32) * 0x01000193u32;
    }
    result
}

/// `new_gba(actual_bios, rom, run_bios = false, use_hle = is_hle)` with a
/// fresh test output, then post_init: the `make_gba` every GBA mode repeats.
pub fn make_test_gba(bios_path: &str, rom: &str) -> Box<gbacore::Gba> {
    let is_hle = bios_path == "hle" || bios_path == "";
    let actual_bios = if is_hle { "" } else { bios_path };
    let mut result = ok_or_die(gbacore::new_gba(actual_bios, rom, false, is_hle, false));
    result.test_output = Some(Box::new(new_test_output()));
    ok_or_die(gbacore::post_init(&mut result));
    result
}

/// `new_gb("", rom, headless = true, run_bios = false)` with a fresh test
/// output, then post_init.
pub fn make_test_gb(rom: &str) -> Box<gbcore::Gb> {
    let mut result = ok_or_die(gbcore::new_gb("", rom, true, false, false, false));
    result.test_output = Some(Box::new(new_test_output()));
    gbcore::post_init(&mut result);
    result
}

// ==================== main ====================

fn main() {
    let mut rom_path = String::new();
    let mut rom_path2 = String::new();
    let mut bios_path = String::new();
    let mut mode = tmSerial;
    let mut timeout_frames: isize = 1800;
    let mut warmup_frames: isize = 600;
    let mut screenshot_path = String::new();
    let mut color_mode = false;
    let mut sio_driver = "null".to_string();
    let mut listen_port: isize = 0;
    let mut connect_to = String::new();
    let mut netlink_delay: isize = 0;
    let mut link_contract = lcMulti;
    let mut attach_after: isize = 10;
    let mut force_cgb = false;
    let mut force_dmg = false; // --dmg: run a CGB-flagged cart on DMG hardware
    let mut force_sgb = false; // --sgb: run the cart in a Super Game Boy
    let mut no_save = false; // --nosave: blank cart RAM and detach the .sav file
    let mut screen_check = false; // --screen-check: panel settled + not blank (see below)
    let mut console_text = false; // --console: print the text of libgba's console (GBA)
    let mut ed_breakpoint = false; // --ed-breakpoint: 0xED ends a run (wilbertpol mooneye)
    let mut bb_breakpoint = false; // --bb-breakpoint: LD B,B always ends a run (AGE)
    let mut model_override = String::new(); // mooneye per-model boot table (--model=dmg0|mgb|sgb|sgb2|cgb0|agb...)
    let mut max_fails: isize = 500; // fuzzarm mode: cap on reported failures per ROM
    let mut list_path = String::new(); // gambatte mode: batch list file
    let mut out_path = String::new(); // gambatte mode: verdict file (see gambatte_batch)
    let mut gambatte_frames: isize = GambatteFrames;
    let mut dump_tiles: isize = 0; // gambatte mode: dump the first N top-row tiles
    let mut presses: Vec<(isize, Input, bool)> = Vec::new(); // --press: (frame, button, down) on the GB frame loop
    let mut mbc30_screen = "rom".to_string(); // mbc30test mode: which of the ROM's two screens (rom|sram)
    let mut serial_pass = String::new(); // serial mode: the ROM's own pass text (default blargg's "Passed")
    let mut serial_fail = String::new(); // serial mode: the ROM's own failure text, ends the run early
    let mut timed_inputs: Vec<TimedInput> = Vec::new(); // --input: exact-time key changes (gb_timed_input.rs)

    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let mut p = OptParser::new(args);
    let mut positional = 0;
    loop {
        p.next();
        match p.kind {
            cmdEnd => break,
            cmdArgument => {
                if positional == 0 {
                    rom_path = p.key.clone();
                    positional += 1;
                } else if positional == 1 {
                    rom_path2 = p.key.clone();
                    positional += 1;
                }
            }
            cmdLongOption | cmdShortOption => match p.key.as_str() {
                "mode" => {
                    let v = p.value();
                    match v.to_ascii_lowercase().as_str() {
                        "serial" => mode = tmSerial,
                        "sram" => mode = tmSram,
                        "mooneye" => mode = tmMooneye,
                        "mgba" => mode = tmMgba,
                        "mgba-suite" => mode = tmMgbaSuite,
                        "screenshot" => mode = tmScreenshot,
                        "stateroundtrip" => mode = tmStateRoundtrip,
                        "rewindtest" => mode = tmRewindTest,
                        "linktest" => mode = tmLinkTest,
                        "normlinktest" => mode = tmNormLinkTest,
                        "norm32linktest" => mode = tmNorm32LinkTest,
                        "attachtest" => mode = tmAttachTest,
                        "netlink" => mode = tmNetLink,
                        "speclink" => mode = tmSpecLink,
                        "speclinkbench" => mode = tmSpecLinkBench,
                        "rollback" => mode = tmRollback,
                        "rollbacknet" => mode = tmRollbackNet,
                        "rollbacksync" => mode = tmRollbackSync,
                        "gblinktest" => mode = tmGbLinkTest,
                        "jsmolka" => mode = tmJsmolka,
                        "fuzzarm" => mode = tmFuzzArm,
                        "magen-green" => mode = tmMagenGreen,
                        "magen-nored" => mode = tmMagenNoRed,
                        "gambatte" => mode = tmGambatte,
                        "microtest" => mode = tmMicrotest,
                        "mbc30test" => mode = tmMbc30Test,
                        "docboy" => mode = tmDocboy,
                        _ => {
                            println!("Unknown mode: {v}");
                            nim_quit(1);
                        }
                    }
                }
                "timeout" => {
                    let v = p.value();
                    timeout_frames = parse_int_or_die(&v);
                }
                "frames" => {
                    let v = p.value();
                    warmup_frames = parse_int_or_die(&v);
                }
                "screenshot" => {
                    let v = p.value();
                    screenshot_path = v;
                }
                "color" => color_mode = true,
                "cgb" => force_cgb = true,
                "dmg" => force_dmg = true,
                "sgb" => force_sgb = true,
                "nosave" => no_save = true,
                "screen-check" => screen_check = true,
                "console" => console_text = true,
                "ed-breakpoint" => ed_breakpoint = true,
                "bb-breakpoint" => bb_breakpoint = true,
                "model" => {
                    let v = p.value();
                    model_override = v.to_ascii_lowercase();
                }
                "cgb-rev" => {
                    // Sugar over --model for the CGB axis: --cgb-rev=D is --model=cgbd.
                    // Same variable, so the two cannot disagree.
                    let mut v = p.value();
                    v = v.to_ascii_lowercase();
                    let vb = v.as_bytes();
                    if vb.len() == 1 && (vb[0] == b'0' || (b'a'..=b'e').contains(&vb[0])) {
                        model_override = format!("cgb{v}");
                    } else {
                        model_override = v;
                    }
                }
                "bios" => {
                    let v = p.value();
                    bios_path = v;
                }
                "sio" => {
                    let v = p.value();
                    match v.to_ascii_lowercase().as_str() {
                        "null" => sio_driver = "null".to_string(),
                        "loopback" => sio_driver = "loopback".to_string(),
                        _ => {
                            println!("Unknown sio driver: {v}");
                            nim_quit(1);
                        }
                    }
                }
                "listen" => {
                    let v = p.value();
                    listen_port = parse_int_or_die(&v);
                }
                "connect" => {
                    let v = p.value();
                    connect_to = v;
                }
                "netlink-delay-ms" => {
                    let v = p.value();
                    netlink_delay = parse_int_or_die(&v);
                }
                "link-contract" => {
                    let v = p.value();
                    match v.to_ascii_lowercase().as_str() {
                        "multi" => link_contract = lcMulti,
                        "normal" => link_contract = lcNormal,
                        "normal32" => link_contract = lcNormal32,
                        _ => {
                            println!("Unknown link contract: {v} (use multi, normal, or normal32)");
                            nim_quit(1);
                        }
                    }
                }
                "attach-after" => {
                    let v = p.value();
                    attach_after = parse_int_or_die(&v);
                }
                "max-fails" => {
                    // fuzzarm: cap on reported failures; each costs two frames of
                    // button-ack.
                    let v = p.value();
                    max_fails = parse_int_or_die(&v);
                }
                "list" => {
                    let v = p.value();
                    list_path = v;
                }
                "out" => {
                    let v = p.value();
                    out_path = v;
                }
                "gambatte-frames" => {
                    let v = p.value();
                    gambatte_frames = parse_int_or_die(&v);
                }
                "press" => {
                    // --press=F:BTN[+BTN],... holds the buttons from frame F for 6 frames
                    // (a ROM's menu or "press every key" prompt; the bundle's rtc3test and
                    // tellinglys howtos). Buttons: a b select start up down left right.
                    let v = p.value();
                    for item in v.split(',') {
                        let parts: Vec<&str> = item.split(':').collect();
                        let f = parse_int_or_die(parts[0]);
                        // PORT: Nim's IndexDefect on a missing `:BTN` part exits 1.
                        let Some(btns) = parts.get(1) else { die("index 1 not in 0 .. 0 [IndexDefect]") };
                        for b in btns.split('+') {
                            let inp = match b.to_ascii_lowercase().as_str() {
                                "a" => Input::A,
                                "b" => Input::B,
                                "select" => Input::SELECT,
                                "start" => Input::START,
                                "up" => Input::UP,
                                "down" => Input::DOWN,
                                "left" => Input::LEFT,
                                "right" => Input::RIGHT,
                                _ => {
                                    println!("Unknown button: {b}");
                                    nim_quit(1);
                                }
                            };
                            presses.push((f, inp, true));
                            presses.push((f + 6, inp, false));
                        }
                    }
                }
                "mbc30-screen" => {
                    let v = p.value();
                    mbc30_screen = v.to_ascii_lowercase();
                }
                "serial-pass" => {
                    let v = p.value();
                    serial_pass = v;
                }
                "serial-fail" => {
                    let v = p.value();
                    serial_fail = v;
                }
                "input" => {
                    // --input=WHEN:KEY[+KEY]:press|release,... places each key change at
                    // an exact machine time (tests/gb_timed_input.nim; README "Timed
                    // joypad input"). GB only; --press stays the between-frames form.
                    let v = p.value();
                    match parse_timed_inputs(&v) {
                        Ok(evs) => timed_inputs.extend(evs),
                        Err(e) => {
                            println!("Bad --input: {e} ({TimedInputSyntax})");
                            nim_quit(1);
                        }
                    }
                }
                "dump-tiles" => {
                    let v = p.value();
                    dump_tiles = parse_int_or_die(&v);
                }
                _ => {}
            },
        }
    }

    if mode == tmGambatte {
        if list_path.len() == 0 {
            println!("gambatte mode wants --list=<file> (see gambatte_batch)");
            nim_quit(1);
        }
        nim_quit(gambatte_batch(&list_path, &out_path, gambatte_frames, dump_tiles));
    }

    if mode == tmDocboy {
        if list_path.len() == 0 {
            println!("docboy mode wants --list=<file> (see docboy_batch)");
            nim_quit(1);
        }
        nim_quit(docboy_batch(&list_path, &out_path));
    }

    // microtest takes EITHER one ROM (the original path, still used by hand) or
    // --list for the batched sweep the runner drives.
    if mode == tmMicrotest && list_path.len() > 0 {
        nim_quit(microtest_batch(&list_path, &out_path));
    }

    if rom_path.len() == 0 {
        println!("Usage: dingbat_test <rom_path> --mode <serial|sram|mooneye|mgba|mgba-suite|jsmolka|fuzzarm|microtest|screenshot|stateroundtrip> [--timeout <frames>] [--frames <warmup>] [--screenshot <path.ppm>] [--max-fails <n>] [--nosave] [--screen-check] [--cgb|--dmg|--sgb] [--cgb-rev <0|A|B|C|D|E>] [--model <token>]");
        nim_quit(1);
    }

    if mode == tmMbc30Test {
        nim_quit(mbc30test_run(&rom_path, &mbc30_screen, force_dmg, timeout_frames));
    }
    if mode == tmStateRoundtrip {
        nim_quit(state_roundtrip(&rom_path, &bios_path, warmup_frames));
    }
    if mode == tmRewindTest {
        nim_quit(link_modes::rewind_test(&rom_path, &bios_path));
    }
    if mode == tmJsmolka {
        nim_quit(jsmolka_test(&rom_path, &bios_path, timeout_frames));
    }
    if mode == tmFuzzArm {
        nim_quit(fuzzarm_test(&rom_path, &bios_path, timeout_frames, max_fails));
    }
    if mode == tmMagenGreen || mode == tmMagenNoRed {
        nim_quit(magen_test(&rom_path, timeout_frames, mode == tmMagenGreen));
    }
    if mode == tmLinkTest || mode == tmNormLinkTest || mode == tmNorm32LinkTest {
        // Second positional arg is core 2's ROM; defaults to running the same
        // ROM on both cores. The normal-mode variants run the same coordinator
        // with their own EWRAM contract.
        let rom2 = if rom_path2.len() > 0 { rom_path2.clone() } else { rom_path.clone() };
        let contract = match mode {
            tmNormLinkTest => lcNormal,
            tmNorm32LinkTest => lcNormal32,
            _ => lcMulti,
        };
        nim_quit(link_modes::link_test(&rom_path, &rom2, &bios_path, timeout_frames, contract));
    }
    if mode == tmGbLinkTest {
        let rom2 = if rom_path2.len() > 0 { rom_path2.clone() } else { rom_path.clone() };
        nim_quit(link_modes::gb_link_test(&rom_path, &rom2, timeout_frames));
    }
    if mode == tmAttachTest {
        nim_quit(link_modes::attach_test(&rom_path, &bios_path, timeout_frames, attach_after));
    }
    if mode == tmSpecLink {
        let delay = if netlink_delay > 0 { netlink_delay } else { 20 };
        nim_quit(link_modes::spec_link_test(&rom_path, &bios_path, link_contract, delay, timeout_frames));
    }
    if mode == tmSpecLinkBench {
        let delay = if netlink_delay > 0 { netlink_delay } else { 50 };
        nim_quit(link_modes::spec_link_bench(&rom_path, &bios_path, link_contract, delay, timeout_frames));
    }
    if mode == tmRollback {
        nim_quit(link_modes::rollback_test(&rom_path, &bios_path));
    }
    if mode == tmRollbackNet {
        nim_quit(link_modes::rollback_net_test(&rom_path, &bios_path));
    }
    if mode == tmRollbackSync {
        nim_quit(link_modes::rollback_sync_test(&rom_path, &bios_path));
    }
    if mode == tmNetLink {
        if (listen_port > 0) == (connect_to.len() > 0) {
            println!("netlink mode needs exactly one of --listen PORT or --connect HOST:PORT");
            nim_quit(1);
        }
        nim_quit(link_modes::netlink_test(
            &rom_path,
            &bios_path,
            listen_port,
            &connect_to,
            timeout_frames,
            netlink_delay,
            link_contract,
        ));
    }

    let ext = split_file_ext(&rom_path).to_ascii_lowercase();
    let is_gba = ext == ".gba" || ext == ".bin";
    let mut test_out = new_test_output();
    test_out.ed_breakpoint = ed_breakpoint;
    test_out.bb_breakpoint = bb_breakpoint;

    if is_gba && timed_inputs.len() > 0 {
        println!("--input is Game Boy only");
        nim_quit(1);
    }
    let test_out: TestOutput = if is_gba {
        let is_hle = bios_path == "hle" || bios_path == "";
        let actual_bios = if is_hle { "" } else { bios_path.as_str() };
        let mut emu = ok_or_die(gbacore::new_gba(actual_bios, &rom_path, false, is_hle, false));
        emu.test_output = Some(Box::new(test_out));
        ok_or_die(gbacore::post_init(&mut emu));
        if no_save {
            // new_gba loads <rom>.sav when one exists, so a ROM sitting in a shared
            // library boots from whatever save is beside it and a run leaves one
            // behind; a GBA run would then diverge from the frame the game first reads
            // its save.
            // Blank means a fresh chip, as new_storage builds one with no .sav: every
            // backup type starts erased at $FF (jsmolka/alyosha save/* read 0 as
            // written data and fail their first check).
            for i in 0..emu.storage.memory.len() {
                emu.storage.memory[i] = 0xFF;
            }
            emu.storage.save_path = String::new();
        }
        // Same knob as dingbat_bench: idle-loop fast-forward snaps scheduler.cycles
        // to the next event, so a spin loop's exit cycle depends on what is
        // queued. Off, a real timing error is separable from sampling resolution.
        if get_env("DINGBAT_NO_WAITLOOP") == "1" {
            emu.cpu.attempt_waitloop_detection = false;
        }
        // DINGBAT_LAYER_MASK=<hex>: composite only these layers (bits 0-3 = BG0-3,
        // bit 4 = OBJ), the debug panel's per-layer toggle reached headlessly.
        let layer_mask = get_env("DINGBAT_LAYER_MASK");
        if layer_mask.len() > 0 {
            let m = match nim_parse_hex_int(&layer_mask) {
                Ok(v) => v,
                Err(e) => die(&format!("{e} [ValueError]")),
            };
            emu.ppu.debug_layer_mask = m as u16;
            emu.ppu.render_dirty = true;
        }
        if sio_driver == "loopback" {
            gbacore::set_sio_driver(&mut emu, gbacore::SioDriver { kind: gbacore::SioDriverKind::Loopback });
        }
        for frame in 0..timeout_frames {
            if tout!(emu).finished {
                break;
            }
            // PORT: Nim catches an exception or Defect out of step_frame and
            // reports "Emulator exception at frame N"; the Rust core has no
            // exceptions, and a panic aborts.
            gbacore::step_frame(&mut emu);
            if mode == tmMgba && tout!(emu).mgba_debug_output.len() > 0 {
                let output = &tout!(emu).mgba_debug_output;
                if bytes_contains(output, b"FAIL")
                    || bytes_contains(output, b"PASS")
                    || bytes_contains(output, b"fail")
                    || bytes_contains(output, b"pass")
                {
                    tout!(emu).finished = true;
                }
            }
            if mode == tmMgbaSuite && bytes_contains(&tout!(emu).mgba_debug_output, b"ALL DONE") {
                tout!(emu).finished = true;
            }
            if tout!(emu).agbeeg_log.ends_with(b"DONE\0") {
                tout!(emu).finished = true;
            }
        }
        if tout!(emu).agbeeg_log.len() > 0 {
            // One `AGBEEG <name> <verdict>` line per test the cartridge reported
            let fields: Vec<Vec<u8>> = tout!(emu).agbeeg_log.split(|&c| c == 0).map(|s| s.to_vec()).collect();
            let mut i = 0;
            while i + 1 < fields.len() && fields[i] != b"DONE" {
                let mut line = b"AGBEEG ".to_vec();
                line.extend(fields[i].iter().map(|&c| if c == b' ' { b'_' } else { c }));
                line.push(b' ');
                line.extend_from_slice(&fields[i + 1]);
                echo_bytes(&line);
                i += 2;
            }
        }
        if console_text {
            for line in gba_console_text(&mut emu) {
                println!("CONSOLE {line}");
            }
        }
        if mode == tmScreenshot && screenshot_path.len() > 0 {
            // Always colour on GBA: greyscale is a Game Boy notion (the DMG
            // screenshot suites compare against grey references), and a
            // greyscaled GBA frame differs from any colour reference in every
            // lit pixel, which reads as a state divergence that grows as a
            // scene fades in.
            write_ppm(&screenshot_path, &emu.ppu.framebuffer, 240, 160, true);
            println!("{screenshot_path}");
            nim_quit(0);
        }
        *emu.test_output.take().unwrap()
    } else {
        // External screenshot suites name the DEVICE per test, so in
        // --mode=screenshot the absence of --cgb means "run on a DMG", or a cart
        // with $0143 = $80 is silently scored on the wrong hardware (the same
        // contract as --mode=gambatte). Other modes let the header pick.
        let dmg = force_dmg || (mode == tmScreenshot && !force_cgb);
        let mut emu = ok_or_die(gbcore::new_gb("", &rom_path, true, false, force_cgb, dmg));
        if force_sgb {
            // --sgb names the device the way --cgb does; the core still header-gates
            // it (src/dingbat.nim's load_rom sets this from cfg.sgb_enable), so a
            // cart without the SGB flag pair runs as a plain DMG.
            emu.sgb_requested = true;
        }
        if model_override.len() > 0 {
            // One token selects the whole machine: gb_revision_from_name -> GbRevision,
            // and gb_set_revision derives the boot table and quirk set from it.
            let (rev, ok) = gbcore::gb_revision_from_name(&model_override);
            if !ok {
                println!("Unknown model: {model_override}");
                nim_quit(1);
            }
            gbcore::gb_set_revision(&mut emu, rev);
        }
        emu.test_output = Some(Box::new(test_out));
        gbcore::post_init(&mut emu);
        if no_save {
            // A battery-backed suite ROM otherwise drops a .sav next to the ROM in
            // the shared cache dir and the next run loads it as power-on state.
            // Blank the RAM (mbc_load already ran in new_gb) and detach the file.
            for i in 0..emu.cartridge.ram.len() {
                emu.cartridge.ram[i] = 0;
            }
            emu.cartridge.sav_path = String::new();
        }
        if mode == tmSram {
            // blargg's SRAM-reporting ROMs must run against a blank battery: a .sav
            // from an earlier run is loaded at construction and its finished status
            // byte would be read as this run's verdict.
            for i in 0..emu.cartridge.ram.len() {
                emu.cartridge.ram[i] = 0;
            }
            emu.cartridge.sav_path = String::new();
        }
        if timed_inputs.len() > 0 {
            arm_timed_inputs(&mut emu, &timed_inputs);
        }
        for frame in 0..timeout_frames {
            if tout!(emu).finished {
                break;
            }
            for &(f, inp, down) in &presses {
                if f == frame {
                    gbcore::handle_input(&mut emu, inp, down);
                }
            }
            gbcore::step_frame(&mut emu);
            if mode == tmSerial && serial_pass.len() > 0 {
                // A ROM with its own verdict text (deltabeard's simple-mbc3O-test:
                // "All banks OK" / "Bank check fail").
                let t = tout!(emu);
                if bytes_contains(&t.serial_buffer, serial_pass.as_bytes())
                    || (serial_fail.len() > 0 && bytes_contains(&t.serial_buffer, serial_fail.as_bytes()))
                {
                    t.finished = true;
                }
            } else if mode == tmSerial && tout!(emu).serial_buffer.len() > 0 {
                let t = tout!(emu);
                if bytes_contains(&t.serial_buffer, b"Passed") || bytes_contains(&t.serial_buffer, b"Failed") {
                    t.finished = true;
                }
            }
            if mode == tmSram && emu.cartridge.ram.len() >= 4 {
                // Signature "DEB061" at $A001..$A003 marks the result block valid, but
                // blargg's framework writes it up front with status $80 = "still
                // running" and only replaces that byte with the verdict (0 = pass) when
                // the test ends. Latching $80 scores every test as a failure.
                if emu.cartridge.ram[1] == 0xDEu8
                    && emu.cartridge.ram[2] == 0xB0u8
                    && emu.cartridge.ram[3] == 0x61u8
                    && emu.cartridge.ram[0] != 0x80u8
                {
                    let status = emu.cartridge.ram[0];
                    let mut text: Vec<u8> = Vec::new();
                    for i in 4..emu.cartridge.ram.len() {
                        let b = emu.cartridge.ram[i];
                        if b == 0 {
                            break;
                        }
                        text.push(b);
                    }
                    let t = tout!(emu);
                    t.sram_status = status;
                    t.sram_text = text;
                    t.finished = true;
                }
            }
        }
        if timed_inputs.len() > 0 && timed_inputs_left() > 0 {
            stderr_line(
                format!(
                    "INPUT: {} of {} --input event(s) never applied",
                    timed_inputs_left(),
                    timed_inputs.len()
                )
                .as_bytes(),
            );
        }
        // --screen-check: the panel settles and shows more than one shade. No
        // glyph comparison: which of blargg's console cells land depends on
        // sub-scanline phase (tests/README.md, "blargg's on-screen text is NOT
        // an oracle").
        if screen_check {
            // The serial verdict arrives before the console has finished drawing it,
            // so give the panel a bounded settling budget rather than sampling
            // immediately: 10 identical frames in a row, within 240 frames.
            let mut prev = emu.ppu.framebuffer.clone();
            let mut run = 0;
            let mut stable = false;
            for _ in 0..240 {
                gbcore::step_frame(&mut emu);
                if emu.ppu.framebuffer == prev {
                    run += 1;
                } else {
                    run = 0;
                }
                prev = emu.ppu.framebuffer.clone();
                if run >= 10 {
                    stable = true;
                    break;
                }
            }
            let mut shades = 0;
            let mut seen: Vec<u16> = Vec::new();
            for &px in &emu.ppu.framebuffer {
                if !seen.contains(&px) {
                    seen.push(px);
                    shades += 1;
                    if shades > 1 {
                        break;
                    }
                }
            }
            if !stable {
                println!("SCREENCHECK: FAIL (framebuffer never settled within 240 frames of the verdict)");
                nim_quit(1);
            }
            if shades < 2 {
                println!("SCREENCHECK: FAIL (framebuffer is one flat colour)");
                nim_quit(1);
            }
            // Silent on success: this line would otherwise land in every cpu_instrs
            // row's output column in results.md.
        }

        if mode == tmScreenshot && screenshot_path.len() > 0 {
            write_ppm(&screenshot_path, &emu.ppu.framebuffer, gbcore::GB_WIDTH, gbcore::GB_HEIGHT, color_mode);
            println!("{screenshot_path}");
            nim_quit(0);
        }
        if mode == tmMicrotest {
            let actual = emu.memory.hram[0]; // $FF80
            let expected = emu.memory.hram[1]; // $FF81
            let verdict = emu.memory.hram[2]; // $FF82
            println!(
                "MICROTEST actual=0x{} expected=0x{} verdict=0x{}",
                nim_to_hex(actual as u64, 2),
                nim_to_hex(expected as u64, 2),
                nim_to_hex(verdict as u64, 2)
            );
            if verdict == 0x01u8 {
                println!("MICROTEST: PASS");
                nim_quit(0);
            }
            println!("MICROTEST: FAIL");
            nim_quit(1);
        }
        *emu.test_output.take().unwrap()
    };

    let mut passed = false;
    let mut output: Vec<u8> = Vec::new();

    match mode {
        tmSerial => {
            output = test_out.serial_buffer.clone();
            passed = if serial_pass.len() > 0 {
                bytes_contains(&output, serial_pass.as_bytes())
                    && !(serial_fail.len() > 0 && bytes_contains(&output, serial_fail.as_bytes()))
            } else {
                bytes_contains(&output, b"Passed")
            };
        }
        tmSram => {
            output = test_out.sram_text.clone();
            // `finished` says the ROM actually reported: sram_status is only latched
            // out of a valid "DEB061" block and its 0 initializer is blargg's PASS
            // code, so a ROM that hangs or outruns its budget (blargg's standalone
            // 7-timing_effect) would otherwise score a pass on saying nothing.
            passed = test_out.finished && test_out.sram_status == 0;
        }
        tmMooneye => {
            passed = test_out.mooneye_result == 0;
            output = if passed { b"Mooneye: PASS".to_vec() } else { b"Mooneye: FAIL".to_vec() };
        }
        tmMgba => {
            output = test_out.mgba_debug_output.clone();
            passed = bytes_contains(&output, b"PASS") || bytes_contains(&output, b"pass");
        }
        tmMgbaSuite => {
            output = test_out.mgba_debug_output.clone();
            passed = bytes_contains(&output, b"ALL DONE");
        }
        tmScreenshot => {
            println!("Screenshot mode requires --screenshot path");
            nim_quit(1);
        }
        tmMicrotest => {
            println!("microtest mode is Game Boy only");
            nim_quit(1);
        }
        tmStateRoundtrip | tmRewindTest | tmLinkTest | tmNormLinkTest | tmNorm32LinkTest | tmAttachTest
        | tmNetLink | tmSpecLink | tmSpecLinkBench | tmRollback | tmRollbackNet | tmRollbackSync
        | tmGbLinkTest | tmJsmolka | tmFuzzArm | tmMagenGreen | tmMagenNoRed | tmGambatte | tmMbc30Test
        | tmDocboy => {} // handled (and exited) above
    }

    if output.len() > 0 {
        echo_bytes(&output);
    }
    if !test_out.finished {
        println!("TIMEOUT after {timeout_frames} frames");
    }
    if passed {
        nim_quit(0);
    } else {
        nim_quit(1);
    }
}
