//! The parts of the desktop's `load_rom` that need no window: building the
//! next core without touching the running one, writing battery RAM out before
//! a core is dropped, and where a zip's ROM is extracted to. No SDL, ImGui or
//! GL here, so desktop_lifecycle_test builds headless.
#![forbid(unsafe_code)]

use dingbat_core::common::inflate_bound::{InflateError, deflate_inflate_capped};
use dingbat_core::common::linkproto::crc32;
use dingbat_core::gb::{self, Gb};
use dingbat_core::gba::{self, Gba};

pub use dingbat_core::common::rom_exts::*;

use nimos::*;

// The Open ROM dialog's filter: what `is_rom_file` takes, without the dots.
pub const ROM_DIALOG_EXTS: [&str; ROM_EXTS.len() + 1] = {
    let mut exts = [""; ROM_EXTS.len() + 1];
    let mut i = 0;
    while i < ROM_EXTS.len() {
        exts[i] = ROM_EXTS[i].split_at(1).1;
        i += 1;
    }
    exts[ROM_EXTS.len()] = "zip";
    exts
};

// With DS beta on: DS games too (`.nds`, alone or inside a zip).
pub const NDS_ROM_EXT: &str = ".nds";
pub const ROM_EXTS_DS: [&str; ROM_EXTS.len() + 1] = {
    let mut exts = [""; ROM_EXTS.len() + 1];
    let mut i = 0;
    while i < ROM_EXTS.len() {
        exts[i] = ROM_EXTS[i];
        i += 1;
    }
    exts[ROM_EXTS.len()] = NDS_ROM_EXT;
    exts
};
pub const ROM_DIALOG_EXTS_DS: [&str; ROM_DIALOG_EXTS.len() + 1] = {
    let mut exts = [""; ROM_DIALOG_EXTS.len() + 1];
    let mut i = 0;
    while i < ROM_DIALOG_EXTS.len() {
        exts[i] = ROM_DIALOG_EXTS[i];
        i += 1;
    }
    exts[ROM_DIALOG_EXTS.len()] = NDS_ROM_EXT.split_at(1).1;
    exts
};

// The smallest file taken as a ROM. Both cores run any length (GB pads with
// $FF, GBA reads open bus past the file), so this only rejects a GB file
// that cannot hold the header ($0100-$014F), or an empty file. GBA test ROMs
// as short as 56 bytes exist.
const GB_MIN_ROM: i64 = 0x150;
const GBA_MIN_ROM: i64 = 1;

/// What `build_core` hands the constructors, from the config.
#[derive(Clone, Default)]
pub struct CoreOptions {
    pub gb_bootrom: String,
    pub headless: bool,
    pub gb_run_bios: bool,
    pub sgb: bool,
    pub bios_path: String,
    pub run_bios: bool,
    pub use_hle: bool,
    pub hle_after_bios: bool,
}

/// Exactly one of `gba`/`gb` is set, or neither and `error` says why.
#[derive(Default)]
pub struct BuiltCore {
    pub gba: Option<Box<Gba>>,
    pub gb: Option<Box<Gb>>,
    pub error: String,  // one sentence for the player
    pub detail: String, // the underlying message, for the log / a hint line
}

pub fn is_gb_rom(rom_path: &str) -> bool {
    GB_ROM_EXTS.contains(&split_file(rom_path).2.to_ascii_lowercase().as_str())
}

/// A file dingbat opens by its name: a ROM of either core, or a zip.
pub fn is_rom_file(path: &str) -> bool {
    let ext = split_file(path).2.to_ascii_lowercase();
    ROM_EXTS.contains(&ext.as_str()) || ext == ".zip"
}

/// Builds and post-inits the core for `rom_path` apart from the running
/// game, which a bad file leaves as it was. A file under GB_MIN_ROM /
/// GBA_MIN_ROM fails before a constructor runs.
// `detail` is the io::Error's text.
pub fn build_core(rom_path: &str, o: &CoreOptions) -> BuiltCore {
    let name = extract_filename(rom_path);
    let gb = is_gb_rom(rom_path);
    let mut size = 0i64;
    match get_file_size(rom_path) {
        Ok(n) => size = n,
        Err(e) => {
            return BuiltCore { error: format!("Couldn't read {name}."), detail: e.to_string(), ..Default::default() };
        }
    }
    if size < (if gb { GB_MIN_ROM } else { GBA_MIN_ROM }) {
        let what = if gb { "Game Boy" } else { "Game Boy Advance" };
        return BuiltCore {
            error: format!("{name} isn't a {what} ROM: the file is too short."),
            detail: format!("{size} bytes"),
            ..Default::default()
        };
    }
    let mut result = BuiltCore::default();
    let r: std::io::Result<()> = (|| {
        if gb {
            let mut g = gb::new_gb(&o.gb_bootrom, rom_path, o.headless, o.gb_run_bios, false, false)?;
            // Super Game Boy is opt-in from config but header-gated in the core: a
            // cart without the SGB flag, or one that is CGB-capable, gets nothing.
            g.sgb_requested = o.sgb;
            g.post_init();
            result.gb = Some(g);
        } else {
            let mut g = gba::new_gba(&o.bios_path, rom_path, o.run_bios, o.use_hle, o.hle_after_bios)?;
            g.post_init()?;
            result.gba = Some(g);
        }
        Ok(())
    })();
    if let Err(e) = r {
        result = BuiltCore { error: format!("Couldn't load {name}."), detail: e.to_string(), ..Default::default() };
    }
    result
}

/// Writes the core's battery RAM if dirty. The core writes once a frame
/// while running; this covers what no frame will: before the core is
/// dropped (game switch, quit) and after a state loaded while paused
/// (which marks the battery dirty). A failed write leaves the RAM dirty;
/// returns `save_error`, "" when it landed or nothing was dirty.
// A GBA's storage always exists once built.
pub fn flush_batteries(gba: Option<&mut Gba>, gb: Option<&mut Gb>) -> String {
    if let Some(gb) = gb {
        gb.cartridge.mbc_save();
        if gb.cartridge.save_error.len() > 0 {
            return gb.cartridge.save_error.clone();
        }
    }
    if let Some(gba) = gba {
        gba.write_save();
        return gba.storage.save_error.clone();
    }
    String::new()
}

/// The file's one absolute name: relative parts and symlinks resolved.
fn canonical_path(path: &str) -> String {
    match expand_filename(path) {
        Ok(p) => p,
        Err(_) => absolute_path(path),
    }
}

/// One folder per zip however its path is written (relative, absolute),
/// so the .sav beside the extracted ROM is found again. crc32 of the
/// canonical path.
pub fn zip_cache_dir(cache_root: &str, zip_path: &str) -> String {
    let canon = canonical_path(zip_path);
    join_path(cache_root, &format!("{}-{:08x}", split_file(&canon).1, crc32(canon.as_bytes())))
}

/// Where earlier builds put it: keyed by `hash` (farmhash) of the path as given.
fn legacy_zip_cache_dir(cache_root: &str, zip_path: &str) -> String {
    join_path(cache_root, &format!("{}-{:08x}", split_file(zip_path).1, hash(zip_path) as u32))
}

/// The most a zip's ROM may unpack to: the largest DS cartridge. Deflate
/// can turn a megabyte into a gigabyte, and the size a zip gives for an
/// entry is the zip's word for it.
pub const ZIP_ENTRY_MAX: isize = 512 * 1024 * 1024;

// A bad zip, or (from the inflate) a bad deflate stream.
#[derive(Clone, Debug)]
pub struct ZipError {
    pub msg: String,
}

impl From<InflateError> for ZipError {
    fn from(e: InflateError) -> Self {
        ZipError { msg: e.msg }
    }
}

fn zip_error(msg: &str) -> ZipError {
    ZipError { msg: msg.to_string() }
}

/// The first entry of `zip` (a zip file's bytes) named with one of `exts`,
/// unpacked: at most ZIP_ENTRY_MAX, and the size its directory entry gives.
/// ("", "") when there is none. Stored and deflated entries; zip64 sizes
/// and offsets are read (zippy writes every archive that way).
// The entry name is read as UTF-8 (lossy), as zip writers flag it.
pub fn zip_first_rom(zip: &[u8], exts: &[&str]) -> Result<(String, Vec<u8>), ZipError> {
    let u16 = |p: isize| -> Result<isize, ZipError> {
        if p < 0 || p + 2 > zip.len() as isize {
            return Err(zip_error("the zip is cut short"));
        }
        Ok(zip[p as usize] as isize | ((zip[(p + 1) as usize] as isize) << 8))
    };
    let u32 = |p: isize| -> Result<isize, ZipError> { Ok(u16(p)? | (u16(p + 2)? << 16)) };
    let u64 = |p: isize| -> Result<isize, ZipError> {
        // Nothing here is past 2^31; a larger value is damage.
        if u32(p + 4)? != 0 || u32(p)? < 0 {
            return Err(zip_error("the zip is too large to read"));
        }
        u32(p)
    };
    let len = zip.len() as isize;
    let mut eocd: isize = -1;
    let mut i = len - 22;
    while i >= core::cmp::max(0, len - 65557) {
        if u32(i)? == 0x06054b50 {
            eocd = i;
            break;
        }
        i -= 1;
    }
    if eocd < 0 {
        return Err(zip_error("not a zip file"));
    }
    let mut p = u32(eocd + 16)?;
    let mut count = u16(eocd + 10)?;
    if eocd >= 20 && u32(eocd - 20)? == 0x07064b50 {
        // A zip64 end record, found through its locator.
        let z = u64(eocd - 20 + 8)?;
        if u32(z)? != 0x06064b50 {
            return Err(zip_error("the zip's directory is damaged"));
        }
        count = u64(z + 32)?;
        p = u64(z + 48)?;
    }
    for _ in 0..count {
        if u32(p)? != 0x02014b50 {
            break;
        }
        let name_len = u16(p + 28)?;
        if p + 46 + name_len > len {
            return Err(zip_error("the zip is cut short"));
        }
        let name = String::from_utf8_lossy(&zip[(p + 46) as usize..(p + 46 + name_len) as usize]).into_owned();
        if !name.ends_with('/') && exts.contains(&split_file(&name).2.to_ascii_lowercase().as_str()) {
            let (method_id, mut comp, mut size, mut lo) = (u16(p + 10)?, u32(p + 20)?, u32(p + 24)?, u32(p + 42)?);
            // Fields left at all ones are in the zip64 extra, in this order.
            let mut x = p + 46 + name_len;
            let x_end = x + u16(p + 30)?;
            while x + 4 <= x_end {
                let (id, n) = (u16(x)?, u16(x + 2)?);
                if id == 1 {
                    let mut q = x + 4;
                    if size == 0xFFFFFFFF {
                        size = u64(q)?;
                        q += 8;
                    }
                    if comp == 0xFFFFFFFF {
                        comp = u64(q)?;
                        q += 8;
                    }
                    if lo == 0xFFFFFFFF {
                        lo = u64(q)?;
                    }
                    break;
                }
                x += 4 + n;
            }
            if size > ZIP_ENTRY_MAX {
                return Err(zip_error("the game in the zip is too large"));
            }
            if u32(lo)? != 0x04034b50 {
                return Err(zip_error("the zip's entry is damaged"));
            }
            let start = lo + 30 + u16(lo + 26)? + u16(lo + 28)?;
            if comp < 0 || start + comp > len {
                return Err(zip_error("the zip is cut short"));
            }
            let data: Vec<u8>;
            match method_id {
                0 => data = zip[start as usize..(start + comp) as usize].to_vec(),
                8 => {
                    if comp == 0 {
                        return Err(zip_error("the zip's entry is empty"));
                    }
                    // To the size the entry gives and no further: a longer one stops there.
                    data = deflate_inflate_capped(&zip[start as usize..(start + comp) as usize], size, size)?;
                }
                _ => return Err(zip_error("the zip uses a compression this cannot read")),
            }
            if data.len() as isize != size {
                return Err(zip_error("the game in the zip is not the size the zip gives"));
            }
            if crc32(&data) != u32(p + 16)? as u32 {
                return Err(zip_error("the game in the zip is damaged"));
            }
            return Ok((name, data));
        }
        p += 46 + name_len + u16(p + 30)? + u16(p + 32)?;
    }
    Ok((String::new(), Vec::new()))
}

/// Extract the zip's first ROM (`exts`: `ROM_EXTS`, or `ROM_EXTS_DS` with
/// DS beta on) into its cache folder; returns its path ("" if none or
/// unreadable). The folder is reused, so the .sav beside the ROM persists.
// The messages go to stderr; an I/O failure's text is the io::Error's.
pub fn extract_zip_rom(cache_root: &str, zip_path: &str, exts: &[&str]) -> String {
    let r: Result<String, String> = (|| {
        let bytes = std::fs::read(zip_path).map_err(|e| e.to_string())?;
        let (entry, rom) = zip_first_rom(&bytes, exts).map_err(|e| e.msg)?;
        if entry == "" {
            eprintln!("No ROM found in zip: {}", zip_path);
            return Ok(String::new());
        }
        let dest_dir = zip_cache_dir(cache_root, zip_path);
        if !dir_exists(&dest_dir) {
            // Earlier builds keyed the folder by `hash` of the path as given;
            // adopt one, since it holds this zip's save.
            for spelling in [absolute_path(zip_path), canonical_path(zip_path), zip_path.to_string()] {
                let old = legacy_zip_cache_dir(cache_root, &spelling);
                if dir_exists(&old) {
                    match std::fs::rename(&old, &dest_dir) {
                        Ok(()) => break,
                        Err(_) => {}
                    }
                }
            }
        }
        std::fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
        let dest = join_path(&dest_dir, &extract_filename(&entry));
        std::fs::write(&dest, &rom).map_err(|e| e.to_string())?;
        Ok(dest)
    })();
    match r {
        Ok(dest) => dest,
        Err(msg) => {
            eprintln!("Failed to read zip: {}", msg);
            String::new()
        }
    }
}

/// The front end's path functions (POSIX separators; `\` too on Windows),
/// and `hash`, the string hash that keyed earlier builds' zip cache folders.
pub mod nimos {
    #[inline]
    fn is_sep(c: u8) -> bool {
        c == b'/' || (cfg!(windows) && c == b'\\')
    }

    const DIR_SEP: u8 = if cfg!(windows) { b'\\' } else { b'/' };

    /// Appends `x` to `result`, normalized: `.` dropped, `..` folded where a
    /// component precedes it, separators collapsed (no Windows drives).
    /// `state`: bit 0 rooted, the rest the component count.
    fn add_normalize_path(x: &str, result: &mut Vec<u8>, state: &mut isize) {
        let x = x.as_bytes();
        let mut i: usize = 0;
        let mut not_first = (*state >> 1) > 0;
        if not_first {
            while i < x.len() && is_sep(x[i]) {
                i += 1;
            }
        }
        while i < x.len() {
            // the next component: b = its first and last byte
            let mut b: (isize, isize) = (0, 0);
            loop {
                let prev = i;
                if !not_first && is_sep(x[i]) {
                    i += 1;
                } else {
                    while i < x.len() && !is_sep(x[i]) {
                        i += 1;
                    }
                }
                if i > prev {
                    b = (prev as isize, i as isize - 1);
                    while i < x.len() && is_sep(x[i]) {
                        i += 1;
                    }
                    not_first = true;
                    break;
                }
                while i < x.len() && is_sep(x[i]) {
                    i += 1;
                }
                not_first = true;
                if i >= x.len() {
                    break;
                }
            }
            let (b0, b1) = (b.0 as usize, b.1 as usize);
            let is_slash = b.1 == b.0 && is_sep(x[b0]);
            let is_dot_dot = b.1 == b.0 + 1 && x[b0] == b'.' && x[b0 + 1] == b'.';
            let is_dot = b.1 == b.0 && x[b0] == b'.';
            if (*state >> 1 == 0) && is_slash {
                if result.is_empty() || !is_sep(result[result.len() - 1]) {
                    result.push(DIR_SEP);
                }
                *state |= 1;
            } else if is_dot_dot {
                if (*state >> 1) >= 1 {
                    let mut d = result.len() as isize;
                    while (d - 1) > (*state & 1) && !is_sep(result[(d - 1) as usize]) {
                        d -= 1;
                    }
                    if d > 0 {
                        result.truncate((d - 1) as usize);
                        *state -= 2;
                    }
                } else {
                    if !result.is_empty() && !is_sep(result[result.len() - 1]) {
                        result.push(DIR_SEP);
                    }
                    result.extend_from_slice(&x[b0..=b1]);
                }
            } else if is_dot {
                // discard the dot
            } else if b.1 >= b.0 {
                if !result.is_empty() && !is_sep(result[result.len() - 1]) {
                    result.push(DIR_SEP);
                }
                result.extend_from_slice(&x[b0..=b1]);
                *state += 2;
            }
        }
        if result.is_empty() && !x.is_empty() {
            result.push(b'.');
        }
    }

    /// `path` normalized as add_normalize_path does.
    pub fn normalize_path(path: &str) -> String {
        let mut result = Vec::with_capacity(path.len());
        let mut state = 0;
        add_normalize_path(path, &mut result, &mut state);
        String::from_utf8_lossy(&result).into_owned()
    }

    /// Trailing separators and `/.` dropped, then one separator added back if
    /// `trailing_sep`; a root stays a separator.
    fn normalize_path_end(path: &mut Vec<u8>, trailing_sep: bool) {
        if path.is_empty() {
            return;
        }
        let mut i = path.len();
        while i >= 1 {
            if is_sep(path[i - 1]) {
                i -= 1;
            } else if path[i - 1] == b'.' && i >= 2 && is_sep(path[i - 2]) {
                i -= 1;
            } else {
                break;
            }
        }
        if trailing_sep {
            path.truncate(i);
            path.push(DIR_SEP);
        } else if i > 0 {
            path.truncate(i);
        } else {
            *path = vec![DIR_SEP];
        }
    }

    /// `head` and `tail` joined and normalized; a trailing separator is kept.
    pub fn join_path(head: &str, tail: &str) -> String {
        let mut result: Vec<u8> = Vec::with_capacity(head.len() + tail.len());
        let mut state = 0;
        for t in [head, tail] {
            let ends = |s: &[u8]| !s.is_empty() && is_sep(s[s.len() - 1]);
            let trailing_sep = ends(t.as_bytes()) || (t.is_empty() && ends(&result));
            normalize_path_end(&mut result, false);
            add_normalize_path(t, &mut result, &mut state);
            normalize_path_end(&mut result, trailing_sep);
        }
        String::from_utf8_lossy(&result).into_owned()
    }

    /// (dir, name, ext); ext keeps its dot.
    pub fn split_file(path: &str) -> (String, String, String) {
        let p = path.as_bytes();
        let (mut dir, mut name, mut ext) = (String::new(), String::new(), String::new());
        let mut name_pos = 0usize;
        let mut dot_pos = 0usize;
        let mut i = p.len() as isize - 1;
        while i >= 0 {
            let iu = i as usize;
            if is_sep(p[iu]) || iu == 0 {
                if is_sep(p[iu]) {
                    dir = path[0..if iu >= 1 { iu } else { 1 }].to_string();
                    name_pos = iu + 1;
                }
                if dot_pos > iu {
                    name = path[name_pos..dot_pos].to_string();
                    ext = path[dot_pos..].to_string();
                } else {
                    name = path[name_pos..].to_string();
                }
                break;
            } else if p[iu] == b'.'
                && iu > 0
                && iu < p.len() - 1
                && !is_sep(p[iu - 1])
                && p[iu + 1] != b'.'
                && dot_pos == 0
            {
                dot_pos = iu;
            }
            i -= 1;
        }
        (dir, name, ext)
    }

    /// What follows the last separator ("" when the path ends in one).
    pub fn extract_filename(path: &str) -> String {
        let p = path.as_bytes();
        if p.is_empty() || is_sep(p[p.len() - 1]) {
            return String::new();
        }
        match p.iter().rposition(|&c| is_sep(c)) {
            Some(k) => path[k + 1..].to_string(),
            None => path.to_string(),
        }
    }

    /// The name with its extension replaced by `ext`.
    pub fn change_file_ext(filename: &str, ext: &str) -> String {
        dingbat_core::gb::change_file_ext(filename, ext)
    }

    /// The normalized path's parent: "" for `.`, `..` or a root, `.` for a
    /// bare name.
    pub fn parent_dir(path: &str) -> String {
        let mut result = normalize_path(path).into_bytes();
        let q = if !result.is_empty() && is_sep(result[result.len() - 1]) { 2 } else { 1 };
        let mut sep_pos: isize = -1;
        let mut i = result.len() as isize - q;
        while i >= 0 {
            if is_sep(result[i as usize]) {
                sep_pos = i;
                break;
            }
            i -= 1;
        }
        if sep_pos >= 0 {
            result.truncate(sep_pos as usize + 1);
            normalize_path_end(&mut result, false);
        } else if result == b".." || result == b"." || result.is_empty() || is_sep(result[result.len() - 1]) {
            result.clear();
        } else {
            result = b".".to_vec();
        }
        String::from_utf8_lossy(&result).into_owned()
    }

    /// Rooted (a leading `/` counts on Windows too).
    pub fn is_absolute(path: &str) -> bool {
        std::path::Path::new(path).is_absolute() || path.starts_with('/')
    }

    /// The current directory ("" if it can't be read).
    pub fn get_current_dir() -> String {
        std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// `path`, rooted at the current directory if relative.
    pub fn absolute_path(path: &str) -> String {
        if is_absolute(path) { path.to_string() } else { join_path(&get_current_dir(), path) }
    }

    /// realpath; Err when it does not exist.
    pub fn expand_filename(path: &str) -> std::io::Result<String> {
        std::fs::canonicalize(path).map(|p| p.to_string_lossy().into_owned())
    }

    /// A file, or a link to one.
    pub fn file_exists(path: &str) -> bool {
        std::path::Path::new(path).is_file()
    }

    /// A directory, or a link to one.
    pub fn dir_exists(path: &str) -> bool {
        std::path::Path::new(path).is_dir()
    }

    /// The file's size in bytes.
    pub fn get_file_size(path: &str) -> std::io::Result<i64> {
        std::fs::File::open(path)?.metadata().map(|m| m.len() as i64)
    }

    // ---- hash(string): farmhash ----

    const K0: u64 = 0xc3a5c85c97cb3127u64;
    const K1: u64 = 0xb492b66fbe98f273u64;
    const K2: u64 = 0x9ae16a3b2f90404fu64;

    fn load4(s: &[u8], o: usize) -> u32 {
        u32::from_le_bytes([s[o], s[o + 1], s[o + 2], s[o + 3]])
    }
    fn load8(s: &[u8], o: usize) -> u64 {
        u64::from_le_bytes([s[o], s[o + 1], s[o + 2], s[o + 3], s[o + 4], s[o + 5], s[o + 6], s[o + 7]])
    }
    fn shift_mix(v: u64) -> u64 {
        v ^ (v >> 47)
    }
    fn rot_r(v: u64, bits: u32) -> u64 {
        (v >> bits) | (v << (64 - bits))
    }
    fn len16(u: u64, v: u64, mul: u64) -> u64 {
        let mut a = (u ^ v) * mul;
        a = a ^ (a >> 47);
        let mut b = (v ^ a) * mul;
        b = b ^ (b >> 47);
        b * mul
    }
    fn len0_16(s: &[u8]) -> u64 {
        let n = s.len();
        if n >= 8 {
            let mul = K2 + 2 * n as u64;
            let a = load8(s, 0) + K2;
            let b = load8(s, n - 8);
            let c = rot_r(b, 37) * mul + a;
            let d = (rot_r(a, 25) + b) * mul;
            len16(c, d, mul)
        } else if n >= 4 {
            let mul = K2 + 2 * n as u64;
            let a = load4(s, 0) as u64;
            len16(n as u64 + (a << 3), load4(s, n - 4) as u64, mul)
        } else if n > 0 {
            let a = s[0] as u32;
            let b = s[n >> 1] as u32;
            let c = s[n - 1] as u32;
            let y = a + (b << 8);
            let z = n as u64 + (c << 2) as u64;
            shift_mix((y as u64) * K2 ^ z * K0) * K2
        } else {
            K2
        }
    }
    fn len17_32(s: &[u8]) -> u64 {
        let n = s.len();
        let mul = K2 + 2 * n as u64;
        let a = load8(s, 0) * K1;
        let b = load8(s, 8);
        let c = load8(s, n - 8) * mul;
        let d = load8(s, n - 16) * K2;
        len16(rot_r(a + b, 43) + rot_r(c, 30) + d, a + rot_r(b + K2, 18) + c, mul)
    }
    fn len33_64(s: &[u8]) -> u64 {
        let n = s.len();
        let mul = K2 + 2 * n as u64;
        let a = load8(s, 0) * K2;
        let b = load8(s, 8);
        let c = load8(s, n - 8) * mul;
        let d = load8(s, n - 16) * K2;
        let y = rot_r(a + b, 43) + rot_r(c, 30) + d;
        let z = len16(y, a + rot_r(b + K2, 18) + c, mul);
        let e = load8(s, 16) * mul;
        let f = load8(s, 24);
        let g = (y + load8(s, n - 32)) * mul;
        let h = (z + load8(s, n - 24)) * mul;
        len16(rot_r(e + f, 43) + rot_r(g, 30) + h, e + rot_r(f + a, 18) + g, mul)
    }
    fn weak_len32_with_seeds2(w: u64, x: u64, y: u64, z: u64, a: u64, b: u64) -> (u64, u64) {
        let mut a = a + w;
        let mut b = rot_r(b + a + z, 21);
        let c = a;
        a += x;
        a += y;
        b += rot_r(a, 44);
        (a + z, b + c)
    }
    fn weak_len32_with_seeds(s: &[u8], o: usize, a: u64, b: u64) -> (u64, u64) {
        weak_len32_with_seeds2(load8(s, o), load8(s, o + 8), load8(s, o + 16), load8(s, o + 24), a, b)
    }
    fn hash_farm(s: &[u8]) -> u64 {
        if s.len() <= 16 {
            return len0_16(s);
        }
        if s.len() <= 32 {
            return len17_32(s);
        }
        if s.len() <= 64 {
            return len33_64(s);
        }
        const SEED: u64 = 81;
        let mut o: usize = 0;
        let mut x = SEED;
        let mut y = SEED.wrapping_mul(K1) + 113; // (wrapping_: a constant the lint folds)
        let mut z = shift_mix(y * K2 + 113) * K2;
        let (mut v, mut w): ((u64, u64), (u64, u64)) = ((0, 0), (0, 0));
        x = x * K2 + load8(s, 0);
        let eos = ((s.len() - 1) / 64) * 64;
        let last64 = eos + ((s.len() - 1) & 63) - 63;
        loop {
            x = rot_r(x + y + v.0 + load8(s, o + 8), 37) * K1;
            y = rot_r(y + v.1 + load8(s, o + 48), 42) * K1;
            x = x ^ w.1;
            y += v.0 + load8(s, o + 40);
            z = rot_r(z + w.0, 33) * K1;
            v = weak_len32_with_seeds(s, o, v.1 * K1, x + w.0);
            w = weak_len32_with_seeds(s, o + 32, z + w.1, y + load8(s, o + 16));
            core::mem::swap(&mut z, &mut x);
            o += 64;
            if o == eos {
                break;
            }
        }
        let mul = K1 + ((z & 0xff) << 1);
        o = last64;
        w.0 += (s.len() as u64 - 1) & 63;
        v.0 += w.0;
        w.0 += v.0;
        x = rot_r(x + y + v.0 + load8(s, o + 8), 37) * mul;
        y = rot_r(y + v.1 + load8(s, o + 48), 42) * mul;
        x = x ^ w.1 * 9;
        y += v.0 * 9 + load8(s, o + 40);
        z = rot_r(z + w.0, 33) * mul;
        v = weak_len32_with_seeds(s, o, v.1 * mul, x + w.0);
        w = weak_len32_with_seeds(s, o + 32, z + w.1, y + load8(s, o + 16));
        core::mem::swap(&mut z, &mut x);
        len16(len16(v.0, w.0, mul) + shift_mix(y) * K0 + z, len16(v.1, w.1, mul) + x, mul)
    }

    /// Farmhash of the string's bytes.
    pub fn hash(x: &str) -> isize {
        hash_farm(x.as_bytes()) as isize
    }
}
