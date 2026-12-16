//! The parsing, formatting, path and exit helpers the tools under src/bin/
//! share. Their accepted inputs, output formats and fatal error lines
//! (`Error: unhandled exception: <msg> [<kind>]`, exit code 1) are pinned:
//! scripts and existing reference outputs read them.

use dingbat_core::common::input::Input;
pub use dingbat_util::num::{float_arg, hex_arg, int_arg, parse_float, parse_hex_int, parse_int};
pub use dingbat_util::unhandled;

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

/// The DMG palette's four greys as the C runners' shared ramp, anything else
/// as BGR555 (so an unknown colour shows as a difference).
pub fn dmg_grey_rgb(c: u16) -> [u8; 3] {
    const GREY4: [u8; 4] = [0xFF, 0xAD, 0x52, 0x00];
    match dingbat_core::gb::DMG_COLORS.iter().position(|&d| d == c) {
        Some(i) => [GREY4[i]; 3],
        None => dingbat_util::image::bgr555_rgb(c),
    }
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

/// `path` without its extension (a leading dot of the file name is not one).
pub fn strip_ext(path: &str) -> String {
    let b = path.as_bytes();
    let mut i = b.len() as isize - 1;
    while i >= 1 {
        if b[i as usize] == b'.' {
            break;
        } else if b[i as usize] == b'/' {
            return path.to_string();
        }
        i -= 1;
    }
    let mut ext_pos: isize = -1;
    let mut j = i - 1;
    while j >= 0 {
        if b[j as usize] == b'/' {
            ext_pos = -1;
            break;
        } else if b[j as usize] != b'.' {
            ext_pos = i;
            break;
        }
        j -= 1;
    }
    if ext_pos < 0 { path.to_string() } else { path[..ext_pos as usize].to_string() }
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
        let frame = int_arg(parts[0]);
        let key = parse_input(&parts[1].to_ascii_uppercase());
        let hold = if parts.len() > 2 { int_arg(parts[2]) } else { 10 };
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
    dingbat_core::common::calendar::set_local_zone_offset_hook(Some(host_local_zone_offset));
}
