//! The Nim standard-library procs the runner leans on (std/os paths and
//! directory walks, osproc's execCmdEx, strutils, std/sha1), with Nim's
//! semantics where they differ from Rust's std.

use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};

/// An exception Nim would let escape to the top: same message and exit code.
pub fn unhandled(msg: impl std::fmt::Display, kind: &str) -> ! {
    eprintln!("Error: unhandled exception: {} [{}]", msg, kind);
    std::process::exit(1);
}

// ---- strutils ----

const WHITESPACE: [char; 6] = [' ', '\t', '\x0b', '\r', '\n', '\x0c'];

pub fn strip(s: &str) -> String {
    s.trim_matches(&WHITESPACE[..]).to_string()
}

pub fn split_lines(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let mut result = Vec::new();
    let mut first = 0usize;
    let mut last = 0usize;
    loop {
        while last < b.len() && b[last] != b'\r' && b[last] != b'\n' {
            last += 1;
        }
        let eolpos = last;
        if last < b.len() {
            if b[last] == b'\n' {
                last += 1;
            } else if b[last] == b'\r' {
                last += 1;
                if last < b.len() && b[last] == b'\n' {
                    last += 1;
                }
            }
        }
        result.push(s[first..eolpos].to_string());
        if eolpos == last {
            break;
        }
        first = last;
    }
    result
}

pub fn split_whitespace(s: &str) -> Vec<String> {
    s.split(&WHITESPACE[..]).filter(|w| !w.is_empty()).map(|w| w.to_string()).collect()
}

pub fn to_lower_ascii(s: &str) -> String {
    s.to_ascii_lowercase()
}

pub fn to_upper_ascii(s: &str) -> String {
    s.to_ascii_uppercase()
}

/// strutils.parseInt: optional sign, decimal digits, `_` between digits.
pub fn parse_int(s: &str) -> Result<isize, String> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    if i >= b.len() || !b[i].is_ascii_digit() {
        return Err(format!("invalid integer: {}", s));
    }
    let mut v: i64 = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            v = v
                .checked_mul(10)
                .and_then(|x| x.checked_add((b[i] - b'0') as i64))
                .ok_or_else(|| format!("invalid integer: {}", s))?;
            i += 1;
        } else if b[i] == b'_' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            i += 1;
        } else {
            return Err(format!("invalid integer: {}", s));
        }
    }
    Ok((if neg { -v } else { v }) as isize)
}

/// strutils.parseHexInt: optional `0x`/`0X`/`#`, hex digits, `_` allowed.
pub fn parse_hex_int(s: &str) -> Result<isize, String> {
    let b = s.as_bytes();
    let mut i = 0usize;
    if i + 1 < b.len() && b[i] == b'0' && (b[i + 1] == b'x' || b[i + 1] == b'X') {
        i += 2;
    } else if i < b.len() && b[i] == b'#' {
        i += 1;
    }
    if i >= b.len() {
        return Err(format!("invalid hex integer: {}", s));
    }
    let mut v: u64 = 0;
    while i < b.len() {
        let d = match b[i] {
            b'0'..=b'9' => b[i] - b'0',
            b'a'..=b'f' => b[i] - b'a' + 10,
            b'A'..=b'F' => b[i] - b'A' + 10,
            b'_' => {
                i += 1;
                continue;
            }
            _ => return Err(format!("invalid hex integer: {}", s)),
        };
        v = (v << 4) | d as u64;
        i += 1;
    }
    Ok(v as isize)
}

/// strutils.toHex(x, len): the low `len` hex digits, upper case.
pub fn to_hex(x: u64, len: usize) -> String {
    let full = format!("{:016X}", x);
    if len >= 16 { format!("{:0>width$}", full, width = len) } else { full[16 - len..].to_string() }
}

// ---- std/os paths (posix) ----

/// `head / tail`: Nim's joinPath, which normalizes `.`, `..` and repeated
/// separators.
pub fn join(head: &str, tail: &str) -> String {
    let mut result = String::new();
    let mut state: isize = 0;
    let trailing_sep = tail.ends_with('/') || (tail.is_empty() && head.ends_with('/'));
    add_normalize_path(head, &mut result, &mut state);
    normalize_path_end(&mut result);
    add_normalize_path(tail, &mut result, &mut state);
    normalize_path_end(&mut result);
    if trailing_sep && !result.is_empty() && !result.ends_with('/') {
        result.push('/');
    }
    result
}

fn normalize_path_end(s: &mut String) {
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
}

fn add_normalize_path(x: &str, result: &mut String, state: &mut isize) {
    let b = x.as_bytes();
    let mut i = 0usize;
    let not_first = (*state >> 1) > 0;
    if not_first {
        while i < b.len() && b[i] == b'/' {
            i += 1;
        }
    }
    let mut first_comp = !not_first;
    while i < b.len() {
        if b[i] == b'/' {
            let start = i;
            while i < b.len() && b[i] == b'/' {
                i += 1;
            }
            if (*state >> 1) == 0 && first_comp && start == 0 {
                if result.is_empty() || !result.ends_with('/') {
                    result.push('/');
                }
                *state |= 1;
            }
            first_comp = false;
            continue;
        }
        first_comp = false;
        let start = i;
        while i < b.len() && b[i] != b'/' {
            i += 1;
        }
        let comp = &x[start..i];
        if comp == ".." {
            if (*state >> 1) >= 1 {
                let rb = result.as_bytes();
                let mut d = rb.len();
                while (d as isize - 1) > (*state & 1) && rb[d - 1] != b'/' {
                    d -= 1;
                }
                if d > 0 {
                    result.truncate(d - 1);
                    *state -= 2;
                }
            } else {
                if !result.is_empty() && !result.ends_with('/') {
                    result.push('/');
                }
                result.push_str(comp);
            }
        } else if comp == "." {
        } else {
            if !result.is_empty() && !result.ends_with('/') {
                result.push('/');
            }
            result.push_str(comp);
            *state += 2;
        }
    }
    if result.is_empty() && !x.is_empty() {
        result.push('.');
    }
}

/// os.splitFile -> (dir, name, ext).
pub fn split_file(path: &str) -> (String, String, String) {
    let b = path.as_bytes();
    let mut dir = String::new();
    let mut name = String::new();
    let mut ext = String::new();
    let mut name_pos = 0usize;
    let mut dot_pos = 0usize;
    let mut i = b.len() as isize - 1;
    while i >= 0 {
        let iu = i as usize;
        if b[iu] == b'/' || iu == 0 {
            if b[iu] == b'/' {
                dir = path[..std::cmp::max(iu, 1)].to_string();
                name_pos = iu + 1;
            }
            if dot_pos > iu {
                name = path[name_pos..dot_pos].to_string();
                ext = path[dot_pos..].to_string();
            } else {
                name = path[name_pos..].to_string();
            }
            break;
        } else if b[iu] == b'.' && iu > 0 && iu < b.len() - 1 && b[iu - 1] != b'/' && b[iu + 1] != b'.' && dot_pos == 0
        {
            dot_pos = iu;
        }
        i -= 1;
    }
    (dir, name, ext)
}

fn search_ext_pos(path: &str) -> isize {
    let b = path.as_bytes();
    let mut i = b.len() as isize - 1;
    while i >= 1 {
        if b[i as usize] == b'.' {
            break;
        } else if b[i as usize] == b'/' {
            return -1;
        }
        i -= 1;
    }
    // Unless there is a char other than '.' before the last '.' in the name,
    // it is not an extension.
    let mut j = i - 1;
    while j >= 0 {
        if b[j as usize] == b'/' {
            return -1;
        }
        if b[j as usize] != b'.' {
            return i;
        }
        j -= 1;
    }
    -1
}

pub fn change_file_ext(filename: &str, ext: &str) -> String {
    let norm = if ext.is_empty() || ext.starts_with('.') { ext.to_string() } else { format!(".{}", ext) };
    let ext_pos = search_ext_pos(filename);
    if ext_pos < 0 { format!("{}{}", filename, norm) } else { format!("{}{}", &filename[..ext_pos as usize], norm) }
}

/// os.splitPath(path).tail
pub fn split_path_tail(path: &str) -> String {
    match path.rfind('/') {
        Some(p) => path[p + 1..].to_string(),
        None => path.to_string(),
    }
}

pub fn extract_filename(path: &str) -> String {
    split_path_tail(path)
}

pub fn parent_dir(path: &str) -> String {
    let n = join("", path);
    let trimmed = n.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => "/".to_string(),
        Some(p) => n[..p].to_string(),
        None => {
            if n == ".." || n == "." || n.is_empty() || n.ends_with('/') {
                String::new()
            } else {
                ".".to_string()
            }
        }
    }
}

/// os.relativePath for two paths of the same kind (both absolute or both
/// relative), which is every use here. macOS compares case-insensitively.
pub fn relative_path(path: &str, base: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let base = if base == "." { "" } else { base };
    let pn = join("", path);
    let bn = join("", base);
    let pc: Vec<&str> = pn.split('/').filter(|c| !c.is_empty()).collect();
    let bc: Vec<&str> = bn.split('/').filter(|c| !c.is_empty()).collect();
    let same = |a: &str, b: &str| {
        if cfg!(target_os = "macos") { a.eq_ignore_ascii_case(b) } else { a == b }
    };
    let mut k = 0;
    while k < pc.len() && k < bc.len() && same(pc[k], bc[k]) {
        k += 1;
    }
    let mut parts: Vec<&str> = Vec::new();
    for _ in k..bc.len() {
        parts.push("..");
    }
    for c in &pc[k..] {
        parts.push(c);
    }
    parts.join("/")
}

pub fn get_current_dir() -> String {
    match std::env::current_dir() {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(e) => unhandled(e, "OSError"),
    }
}

pub fn get_temp_dir() -> String {
    let mut t = std::env::temp_dir().to_string_lossy().into_owned();
    if !t.ends_with('/') {
        t.push('/');
    }
    t
}

pub fn get_home_dir() -> String {
    let mut h = std::env::var("HOME").unwrap_or_default();
    if !h.ends_with('/') {
        h.push('/');
    }
    h
}

pub fn get_env(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

pub fn get_current_process_id() -> u32 {
    std::process::id()
}

pub fn count_processors() -> isize {
    std::thread::available_parallelism().map(|n| n.get() as isize).unwrap_or(0)
}

pub fn file_exists(p: &str) -> bool {
    std::path::Path::new(p).is_file()
}

pub fn dir_exists(p: &str) -> bool {
    std::path::Path::new(p).is_dir()
}

pub fn get_file_size(p: &str) -> i64 {
    match std::fs::metadata(p) {
        Ok(m) => m.len() as i64,
        Err(e) => unhandled(e, "OSError"),
    }
}

pub fn try_create_dir(p: &str) -> Result<(), String> {
    std::fs::create_dir_all(p).map_err(|e| format!("{}: {}", e, p))
}

pub fn create_dir(p: &str) {
    if let Err(e) = try_create_dir(p) {
        unhandled(e, "OSError");
    }
}

pub fn remove_dir(p: &str) {
    match std::fs::remove_dir_all(p) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => unhandled(format!("{}: {}", e, p), "OSError"),
    }
}

pub fn remove_file(p: &str) {
    match std::fs::remove_file(p) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => unhandled(format!("{}: {}", e, p), "OSError"),
    }
}

/// os.moveDir: an error (the destination exists) is the caller's to handle.
pub fn move_dir(src: &str, dst: &str) -> Result<(), String> {
    std::fs::rename(src, dst).map_err(|e| format!("{}: {}", e, dst))
}

pub fn move_file(src: &str, dst: &str) {
    if let Err(e) = std::fs::rename(src, dst) {
        unhandled(format!("{}: {}", e, dst), "OSError");
    }
}

pub fn read_file_bytes(p: &str) -> Vec<u8> {
    match std::fs::read(p) {
        Ok(b) => b,
        Err(_) => unhandled(format!("cannot open: {}", p), "IOError"),
    }
}

// PORT: text files are read as UTF-8 (lossy); Nim strings are raw bytes.
pub fn read_file(p: &str) -> String {
    String::from_utf8_lossy(&read_file_bytes(p)).into_owned()
}

pub fn try_write_file(p: &str, content: &[u8]) -> Result<(), String> {
    std::fs::write(p, content).map_err(|_| format!("cannot open: {}", p))
}

pub fn write_file(p: &str, content: &str) {
    if let Err(e) = try_write_file(p, content.as_bytes()) {
        unhandled(e, "IOError");
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathComponent {
    pcFile,
    pcLinkToFile,
    pcDir,
    pcLinkToDir,
}
pub use PathComponent::*;

/// os.walkDir(dir): (kind, dir / name) in readdir order; nothing if `dir`
/// cannot be opened.
pub fn walk_dir(dir: &str) -> Vec<(PathComponent, String)> {
    let mut out = Vec::new();
    let rd = match std::fs::read_dir(if dir.is_empty() { "." } else { dir }) {
        Ok(r) => r,
        Err(_) => return out,
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = join(dir, &name);
        let kind = match entry.file_type() {
            Ok(ft) if ft.is_dir() => pcDir,
            Ok(ft) if ft.is_symlink() => {
                if std::path::Path::new(&path).is_dir() {
                    pcLinkToDir
                } else {
                    pcLinkToFile
                }
            }
            _ => pcFile,
        };
        out.push((kind, path));
    }
    out
}

/// os.walkDirRec(dir, relative): files only, directories (not links to
/// them) followed, in Nim's stack order.
pub fn walk_dir_rec(dir: &str, relative: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack: Vec<String> = vec![String::new()];
    while let Some(d) = stack.pop() {
        for (k, p) in walk_dir(&join(dir, &d)) {
            let name = split_path_tail(&p);
            let rel = join(&d, &name);
            if k == pcDir {
                stack.push(rel.clone());
            }
            if k == pcFile {
                out.push(if relative { rel } else { join(dir, &rel) });
            }
        }
    }
    out
}

/// os.quoteShell (posix).
pub fn quote_shell(s: &str) -> String {
    let safe =
        |c: u8| matches!(c, b'%' | b'+' | b'-' | b'.' | b'/' | b'_' | b':' | b'=' | b'@') || c.is_ascii_alphanumeric();
    if s.is_empty() {
        "''".to_string()
    } else if s.bytes().all(safe) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

fn exit_code(status: std::process::ExitStatus) -> isize {
    match status.code() {
        Some(c) => c as isize,
        None => 128 + status.signal().unwrap_or(0) as isize,
    }
}

/// osproc.execCmdEx: `/bin/sh -c cmd`, stdout read line by line (each line
/// gets a "\n", "\r\n" becomes "\n"). `merge_stderr` = poStdErrToStdOut.
// PORT: without poStdErrToStdOut Nim leaves stderr an unread pipe; here it
// is /dev/null (the same output, minus the deadlock on a full pipe).
pub fn exec_cmd_ex(cmd: &str, merge_stderr: bool) -> (String, isize) {
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg(cmd).stdin(Stdio::null());
    let mut buf = Vec::new();
    let status;
    if merge_stderr {
        let (mut reader, writer) = match std::io::pipe() {
            Ok(p) => p,
            Err(e) => unhandled(e, "OSError"),
        };
        let writer2 = match writer.try_clone() {
            Ok(w) => w,
            Err(e) => unhandled(e, "OSError"),
        };
        c.stdout(writer).stderr(writer2);
        let mut child = match c.spawn() {
            Ok(ch) => ch,
            Err(e) => unhandled(e, "OSError"),
        };
        drop(c);
        let _ = reader.read_to_end(&mut buf);
        status = child.wait();
    } else {
        c.stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = match c.spawn() {
            Ok(ch) => ch,
            Err(e) => unhandled(e, "OSError"),
        };
        if let Some(mut out) = child.stdout.take() {
            let _ = out.read_to_end(&mut buf);
        }
        status = child.wait();
    }
    let code = match status {
        Ok(s) => exit_code(s),
        Err(e) => unhandled(e, "OSError"),
    };
    // PORT: output decoded as UTF-8 (lossy); Nim keeps the raw bytes.
    let text = String::from_utf8_lossy(&buf).into_owned();
    let mut result = String::new();
    let segs: Vec<&str> = text.split('\n').collect();
    for (i, seg) in segs.iter().enumerate() {
        if i == segs.len() - 1 && seg.is_empty() {
            break;
        }
        result.push_str(seg.strip_suffix('\r').unwrap_or(seg));
        result.push('\n');
    }
    (result, code)
}

// ---- std/times ----

/// now().format("yyyy-MM-dd HH:mm:ss"), local time.
// PORT: std has no local time zone; ask date(1).
pub fn now_formatted() -> String {
    let (out, _) = exec_cmd_ex("date '+%Y-%m-%d %H:%M:%S'", false);
    strip(&out)
}

// ---- std/sha1 ----

/// `$secureHashFile(path)`: SHA-1, upper-case hex.
pub fn secure_hash_file(path: &str) -> String {
    let data = read_file_bytes(path);
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data;
    let bit_len = (msg.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{:08X}", x)).collect()
}
