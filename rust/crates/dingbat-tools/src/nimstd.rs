//! The parsing, formatting, path and exit helpers the tools under src/bin/
//! share. Their accepted inputs, output formats and fatal error lines
//! (`Error: unhandled exception: <msg> [<kind>]`, exit code 1) are pinned:
//! scripts and existing reference outputs read them.

use dingbat_core::common::input::Input;

/// A fatal error: `Error: unhandled exception: <msg> [<kind>]` on stderr,
/// exit code 1.
pub fn unhandled(msg: &str, kind: &str) -> ! {
    eprintln!("Error: unhandled exception: {} [{}]", msg, kind);
    std::process::exit(1)
}

/// The message on stderr, exit code 1.
pub fn quit_msg(msg: &str) -> ! {
    eprintln!("{}", msg);
    std::process::exit(1)
}

/// A core constructor's `io::Result`; an error is fatal (IOError).
pub fn or_die<T>(r: std::io::Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => unhandled(&e.to_string(), "IOError"),
    }
}

/// A decimal integer: an optional sign, digits, `_` between digits; the
/// whole string must be used.
pub fn try_parse_int(s: &str) -> Result<i64, String> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut sign: i64 = -1;
    if i < b.len() {
        if b[i] == b'+' {
            i += 1;
        } else if b[i] == b'-' {
            i += 1;
            sign = 1;
        }
    }
    if i < b.len() && b[i].is_ascii_digit() {
        let mut v: i64 = 0;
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
        if i == b.len() {
            return Ok(v * sign);
        }
    }
    Err(format!("invalid integer: {}", s))
}

/// `try_parse_int`; an error is fatal (ValueError).
pub fn parse_int(s: &str) -> isize {
    match try_parse_int(s) {
        Ok(v) => v as isize,
        Err(e) => unhandled(&e, "ValueError"),
    }
}

/// A hex integer: an optional `0x`/`#`, `_` ignored, wraps past 64 bits.
pub fn try_parse_hex_int(s: &str) -> Result<i64, String> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut out: i64 = 0;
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
        out = (out << 4) | d as i64;
        found = true;
        i += 1;
    }
    if found && i == b.len() { Ok(out) } else { Err(format!("invalid hex integer: {}", s)) }
}

pub fn parse_hex_int(s: &str) -> isize {
    match try_parse_hex_int(s) {
        Ok(v) => v as isize,
        Err(e) => unhandled(&e, "ValueError"),
    }
}

/// A float: decimal, or `inf`, `infinity`, `nan` in any case and signed;
/// `_` ignored.
pub fn try_parse_float(s: &str) -> Result<f64, String> {
    let t: String = s.chars().filter(|c| *c != '_').collect();
    let l = t.to_ascii_lowercase();
    let r = match l.trim_start_matches(['+', '-']) {
        "inf" | "infinity" | "nan" => l.replace("infinity", "inf").parse::<f64>().ok(),
        x if x.starts_with(|c: char| c.is_ascii_digit() || c == '.') => t.parse::<f64>().ok(),
        _ => None,
    };
    match r {
        Some(v) if !s.is_empty() => Ok(v),
        _ => Err(format!("invalid float: {}", s)),
    }
}

pub fn parse_float(s: &str) -> f64 {
    match try_parse_float(s) {
        Ok(v) => v,
        Err(e) => unhandled(&e, "ValueError"),
    }
}

/// The low `len` hex digits of x, upper case.
pub fn to_hex(x: u64, len: usize) -> String {
    let s = format!("{:016X}", x);
    if len <= 16 { s[16 - len..].to_string() } else { format!("{:0>w$}", s, w = len) }
}

/// The first character as is, the rest lower case without `_`: two names
/// match when these match.
pub fn ident_normalize(s: &str) -> String {
    let mut r = String::new();
    for (i, c) in s.chars().enumerate() {
        if i == 0 {
            r.push(c);
        } else if c != '_' {
            r.push(c.to_ascii_lowercase());
        }
    }
    r
}

/// The Input named `s`, compared under `ident_normalize`; no match is fatal
/// (ValueError).
pub fn parse_input(s: &str) -> Input {
    let names = ["UP", "DOWN", "LEFT", "RIGHT", "A", "B", "SELECT", "START", "L", "R"];
    let n = ident_normalize(s);
    for (k, name) in names.iter().enumerate() {
        if ident_normalize(name) == n {
            return Input::from_ord(k as isize).unwrap();
        }
    }
    unhandled(&format!("Invalid enum value: {}", s), "ValueError")
}

/// `x` with `prec` decimals (C's `%.Nf`); `nan`, `inf`, `-inf` when not
/// finite.
pub fn fmt_dec(x: f64, prec: usize) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf".to_string() } else { "inf".to_string() };
    }
    format!("{:.*}", prec, x)
}

/// The part after the last `/` ("" for a path ending in `/`).
pub fn extract_filename(path: &str) -> String {
    if path.is_empty() || path.ends_with('/') {
        return String::new();
    }
    match path.rfind('/') {
        Some(k) => path[k + 1..].to_string(),
        None => path.to_string(),
    }
}

/// (dir, name, ext) of a path; ext keeps its dot, a leading dot is part of
/// the name.
pub fn split_file(path: &str) -> (String, String, String) {
    let (dir, file) = match path.rfind('/') {
        Some(k) => (path[..k].to_string(), &path[k + 1..]),
        None => (String::new(), path),
    };
    let mut dot: Option<usize> = None;
    let fb = file.as_bytes();
    let mut i = fb.len();
    while i > 0 {
        i -= 1;
        if fb[i] == b'.' {
            if i > 0 && fb[..i].iter().any(|&c| c != b'.') {
                dot = Some(i);
            }
            break;
        }
    }
    match dot {
        Some(d) => (dir, file[..d].to_string(), file[d..].to_string()),
        None => (dir, file.to_string(), String::new()),
    }
}

/// `a/b` with one `/` between, for the plain cases the tools use.
pub fn join_path(a: &str, b: &str) -> String {
    if a.is_empty() {
        return b.to_string();
    }
    if b.is_empty() {
        return a.to_string();
    }
    let a2 = a.trim_end_matches('/');
    let b2 = b.trim_start_matches('/');
    format!("{}/{}", a2, b2)
}

/// An env var ("" when unset).
pub fn get_env(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

/// The arguments after the program name.
pub fn command_line_params() -> Vec<String> {
    std::env::args().skip(1).collect()
}

/// A BGR555 frame widened to 8-bit RGB as every PPM writer here does
/// (`(c << 3) | (c >> 2)` per channel).
pub fn bgr555_rgb(pixel: u16, out: &mut Vec<u8>) {
    let r5 = pixel & 0x1F;
    let g5 = (pixel >> 5) & 0x1F;
    let b5 = (pixel >> 10) & 0x1F;
    out.push(((r5 << 3) | (r5 >> 2)) as u8);
    out.push(((g5 << 3) | (g5 >> 2)) as u8);
    out.push(((b5 << 3) | (b5 >> 2)) as u8);
}

/// Writes `data` to `path`; failure is fatal (IOError "cannot open: path").
pub fn write_file(path: &str, data: &[u8]) {
    if std::fs::write(path, data).is_err() {
        unhandled(&format!("cannot open: {}", path), "IOError");
    }
}

/// Reads `path`; failure is fatal (IOError "cannot open: path").
pub fn read_file(path: &str) -> Vec<u8> {
    match std::fs::read(path) {
        Ok(d) => d,
        Err(_) => unhandled(&format!("cannot open: {}", path), "IOError"),
    }
}

/// A script `FRAME:KEY[:HOLD]` list as the nav runners parse it.
pub fn parse_script(script: &str) -> Vec<(isize, Input, bool)> {
    let mut result = Vec::new();
    for entry in script.split(',') {
        if entry.is_empty() {
            continue;
        }
        let parts: Vec<&str> = entry.split(':').collect();
        let frame = parse_int(parts[0]);
        let key = parse_input(&parts[1].to_ascii_uppercase());
        let hold = if parts.len() > 2 { parse_int(parts[2]) } else { 10 };
        result.push((frame, key, true));
        result.push((frame + hold, key, false));
    }
    result
}

thread_local! {
    static ZONE_CACHE: std::cell::RefCell<std::collections::HashMap<i64, i64>> = Default::default();
}

/// `date +%z` at `unix` as seconds east of UTC; None if date(1) cannot say.
fn date_zone_offset(unix: i64) -> Option<i64> {
    let at = |args: &[String]| {
        let o = std::process::Command::new("date").args(args).output().ok()?;
        if !o.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
        let b = s.as_bytes();
        if b.len() != 5 || (b[0] != b'+' && b[0] != b'-') || !b[1..].iter().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let v = s[1..3].parse::<i64>().ok()? * 3600 + s[3..5].parse::<i64>().ok()? * 60;
        Some(if b[0] == b'-' { -v } else { v })
    };
    if cfg!(any(target_os = "macos", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")) {
        at(&["-r".to_string(), unix.to_string(), "+%z".to_string()])
    } else {
        at(&[format!("-d@{}", unix), "+%z".to_string()])
    }
}

/// The host's zone offset at `unix` (seconds east of UTC), for the cores' RTCs.
// Safe Rust cannot call localtime; ask date(1), once per quarter hour
// of unix time (zone changes fall on quarter hours). 0 (UTC) if it fails.
pub fn host_local_zone_offset(unix: i64) -> i64 {
    let key = unix.div_euclid(900);
    if let Some(v) = ZONE_CACHE.with_borrow(|c| c.get(&key).copied()) {
        return v;
    }
    let v = date_zone_offset(unix).unwrap_or(0);
    ZONE_CACHE.with_borrow_mut(|c| c.insert(key, v));
    v
}

/// Gives this thread's cores the host's local time zone.
pub fn install_local_zone_offset() {
    dingbat_core::gba::rtc_calendar::set_local_zone_offset_hook(Some(host_local_zone_offset));
}
