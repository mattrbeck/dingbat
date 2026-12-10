//! Port of tools/ndsrun.nim, its procs (everything but `when isMainModule`,
//! which is dingbat-tools/src/bin/ndsrun.rs): the PNG writer
//! tests/nds_2d_test.nim imports, the screens, the --press and --mic
//! parsers, the text-BG readers.
//!
//! zippy's `compress(dfZlib)` -> miniz_oxide (level 6): the PNG bytes differ
//! from the Nim tool's, the pixels do not.

use dingbat_core::nds::*;
use std::cell::RefCell;

/// PORT: macOS proc_pid_rusage needs an FFI call (unsafe, not allowed in
/// this crate): the non-macOS branch, 0 (the "host instructions" line is
/// not printed).
pub fn host_instructions() -> u64 {
    0
}

thread_local! {
    static CRC_TABLE: RefCell<[u32; 256]> = const { RefCell::new([0u32; 256]) };
}

pub fn crc32(data: &[u8]) -> u32 {
    CRC_TABLE.with(|t| {
        let mut table = t.borrow_mut();
        if table[1] == 0 {
            for i in 0u32..=255 {
                let mut c = i;
                for _ in 0..=7 {
                    c = if (c & 1) != 0 { 0xEDB88320u32 ^ (c >> 1) } else { c >> 1 };
                }
                table[i as usize] = c;
            }
        }
        let mut result = 0xFFFFFFFFu32;
        for &b in data {
            result = table[((result ^ b as u32) & 0xFF) as usize] ^ (result >> 8);
        }
        !result
    })
}

pub fn be32(s: &mut Vec<u8>, v: u32) {
    s.push((v >> 24) as u8);
    s.push((v >> 16) as u8);
    s.push((v >> 8) as u8);
    s.push(v as u8);
}

pub fn chunk(png: &mut Vec<u8>, kind: &str, data: &[u8]) {
    be32(png, data.len() as u32);
    let mut body: Vec<u8> = Vec::new();
    for c in kind.bytes() {
        body.push(c);
    }
    body.extend_from_slice(data);
    png.extend_from_slice(&body);
    be32(png, crc32(&body));
}

pub fn write_png(path: &str, w: isize, h: isize, rgba: &[u32]) {
    let mut raw: Vec<u8> = Vec::new();
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let p = rgba[(y * w + x) as usize];
            raw.push(p as u8);
            raw.push((p >> 8) as u8);
            raw.push((p >> 16) as u8);
        }
    }
    let mut png = vec![0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr: Vec<u8> = Vec::new();
    be32(&mut ihdr, w as u32);
    be32(&mut ihdr, h as u32);
    ihdr.extend_from_slice(&[8u8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut png, "IHDR", &ihdr);
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    chunk(&mut png, "IDAT", &z);
    chunk(&mut png, "IEND", &[]);
    // PORT: Nim's writeFile raises on failure; here it panics.
    std::fs::write(path, &png).unwrap_or_else(|e| panic!("{}: {}", path, e));
}

/// Both HD screens (n.gpu.hd x the size), top above bottom.
pub fn screens_rgba_hd(n: &mut Nds) -> Vec<u32> {
    let k = n.gpu.hd;
    let half = (256 * k * 192 * k) as usize;
    let mut result = vec![0u32; 2 * half];
    for i in 0..half {
        result[i] = nds::bgr555_to_rgba(n.gpu.hd_top[i]);
        result[half + i] = nds::bgr555_to_rgba(n.gpu.hd_bottom[i]);
    }
    result
}

pub fn screens_rgba(n: &mut Nds) -> Vec<u32> {
    let mut result = vec![0u32; 256 * 384];
    for i in 0..256 * 192 {
        result[i] = nds::bgr555_to_rgba(n.gpu.top[i]);
        result[256 * 192 + i] = nds::bgr555_to_rgba(n.gpu.bottom[i]);
    }
    result
}

/// Nim `quit(msg)`: the message to stderr, exit code 1.
pub fn quit_msg(msg: &str) -> ! {
    eprintln!("{}", msg);
    std::process::exit(1)
}

/// Nim `parseInt` (PORT: an invalid number quits instead of raising).
pub fn parse_int(s: &str) -> isize {
    let t = s.strip_prefix('+').unwrap_or(s);
    t.replace('_', "").parse::<isize>().unwrap_or_else(|_| quit_msg(&format!("invalid integer: {}", s)))
}

/// Nim `parseHexInt` (an optional 0x/# prefix, underscores skipped; PORT: an
/// invalid number quits instead of raising).
pub fn parse_hex_int(s: &str) -> isize {
    let mut t = s;
    if let Some(r) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).or_else(|| t.strip_prefix('#')) {
        t = r;
    }
    let mut result: isize = 0;
    let mut any = false;
    for c in t.chars() {
        if c == '_' {
            continue;
        }
        let d = c.to_digit(16).unwrap_or_else(|| quit_msg(&format!("invalid hex integer: {}", s)));
        result = (result << 4) | d as isize;
        any = true;
    }
    if !any {
        quit_msg(&format!("invalid hex integer: {}", s));
    }
    result
}

#[derive(Clone, Default)]
pub struct Press {
    pub button: NdsButton,
    pub touch: bool,
    pub lid: bool,
    pub x: isize,
    pub y: isize,
    pub first: isize,
    pub last: isize,
}

/// "A@10,DOWN@20+3,B@30-35,TOUCH:128:96@40-60": released at frame `last`.
pub fn parse_presses(spec: &str) -> Vec<Press> {
    let mut result: Vec<Press> = Vec::new();
    for item in spec.split(',') {
        if item.len() == 0 {
            continue;
        }
        let at: Vec<&str> = item.split('@').collect();
        if at.len() != 2 {
            quit_msg("--press wants KEY@FRAME[+DUR|-LAST]");
        }
        let mut p = Press::default();
        if at[1].contains('+') {
            let fd: Vec<&str> = at[1].split('+').collect();
            p.first = parse_int(fd[0]);
            p.last = p.first + parse_int(fd[1]);
        } else {
            let fl: Vec<&str> = at[1].split('-').collect();
            p.first = parse_int(fl[0]);
            p.last = if fl.len() > 1 { parse_int(fl[1]) } else { p.first + 2 };
        }
        let what = at[0].to_ascii_uppercase();
        if what.starts_with("TOUCH:") {
            let xy: Vec<&str> = what.split(':').collect();
            p.touch = true;
            p.x = parse_int(xy[1]);
            p.y = parse_int(xy[2]);
        } else if what == "LID" {
            p.lid = true;
        } else {
            p.button = match what.as_str() {
                "A" => nbA,
                "B" => nbB,
                "SELECT" => nbSelect,
                "START" => nbStart,
                "RIGHT" => nbRight,
                "LEFT" => nbLeft,
                "UP" => nbUp,
                "DOWN" => nbDown,
                "R" => nbR,
                "L" => nbL,
                "X" => nbX,
                "Y" => nbY,
                _ => quit_msg(&format!("unknown button {}", what)),
            };
        }
        result.push(p);
    }
    result
}

/// 16-bit PCM WAV -> mono samples (channels averaged).
pub fn read_wav_mono(path: &str, rate: &mut isize) -> Vec<i16> {
    // PORT: Nim's readFile raises on failure; here it panics.
    let d = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {}", path, e));
    let u16_ = |o: isize| -> isize { (d[o as usize] as isize) | ((d[o as usize + 1] as isize) << 8) };
    let u32_ = |o: isize| -> isize { u16_(o) | (u16_(o + 2) << 16) };
    let mut result: Vec<i16> = Vec::new();
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        quit_msg("--mic: not a WAV file");
    }
    let mut o: isize = 12;
    let mut channels: isize = 0;
    let mut bits: isize = 0;
    while o + 8 <= d.len() as isize {
        let id = &d[o as usize..o as usize + 4];
        let size = u32_(o + 4);
        if id == b"fmt " {
            channels = u16_(o + 10);
            *rate = u32_(o + 12);
            bits = u16_(o + 22);
        } else if id == b"data" {
            if bits != 16 || channels < 1 {
                quit_msg("--mic: needs 16-bit PCM");
            }
            let frames = core::cmp::min(size, d.len() as isize - o - 8) / (2 * channels);
            for f in 0..frames {
                let mut acc: isize = 0;
                for c in 0..channels {
                    acc += u16_(o + 8 + (f * channels + c) * 2) as u16 as i16 as isize;
                }
                result.push((acc / channels) as i16);
            }
            return result;
        }
        o += 8 + size + (size & 1);
    }
    quit_msg("--mic: no data chunk")
}

/// A text BG's 32x24 tile map as characters (tile index + `offset`): the
/// libnds console maps tile n to character n, so offset 0 reads it back.
pub fn bg_text(n: &mut Nds, engine_b: bool, bg: isize, offset: isize) -> String {
    let mut result = String::new();
    let io = if engine_b { 0x0400_1000u32 } else { 0x0400_0000u32 };
    let vram = if engine_b { 0x0620_0000u32 } else { 0x0600_0000u32 };
    let dispcnt = <Arm9Bus as ArmBus>::read32(n, io);
    let bgcnt = <Arm9Bus as ArmBus>::read16(n, io + 8 + (bg as u32) * 2);
    let mut base = vram + ((bgcnt >> 8) & 0x1F) * 0x800;
    if !engine_b {
        base += ((dispcnt >> 27) & 7) * 0x10000;
    }
    for y in 0..24isize {
        let mut line = String::new();
        for x in 0..32isize {
            let t = ((<Arm9Bus as ArmBus>::read16(n, base + ((y * 32 + x) as u32) * 2) & 0x3FF) as isize) + offset;
            line.push(if t >= 32 && t < 127 { t as u8 as char } else { '.' });
        }
        result.push_str(
            line.trim_end_matches(|c: char| {
                c == ' ' || c == '\t' || c == '\x0B' || c == '\r' || c == '\n' || c == '\x0C'
            }),
        );
        result.push('\n');
    }
    result
}

/// A text BG drawn straight from VRAM (no scroll, priority or blending):
/// lets a ROM's text be read before the 2D engine renders it.
pub fn bg_shot(n: &mut Nds, engine_b: bool, bg: isize) -> Vec<u16> {
    let io = if engine_b { 0x0400_1000u32 } else { 0x0400_0000u32 };
    let vram = if engine_b { 0x0620_0000u32 } else { 0x0600_0000u32 };
    let pal = if engine_b { 0x0500_0400u32 } else { 0x0500_0000u32 };
    let dispcnt = <Arm9Bus as ArmBus>::read32(n, io);
    let bgcnt = <Arm9Bus as ArmBus>::read16(n, io + 8 + (bg as u32) * 2);
    let mut map = vram + ((bgcnt >> 8) & 0x1F) * 0x800;
    let mut chars = vram + ((bgcnt >> 2) & 0xF) * 0x4000;
    if !engine_b {
        map += ((dispcnt >> 27) & 7) * 0x10000;
        chars += ((dispcnt >> 24) & 7) * 0x10000;
    }
    let bpp8 = (bgcnt & 0x80) != 0;
    let mut result = vec![0u16; 256 * 192];
    for y in 0..192isize {
        for x in 0..256isize {
            let e = <Arm9Bus as ArmBus>::read16(n, map + (((y / 8) * 32 + x / 8) as u32) * 2);
            let mut tx = x & 7;
            let mut ty = y & 7;
            if (e & 0x400) != 0 {
                tx = 7 - tx;
            }
            if (e & 0x800) != 0 {
                ty = 7 - ty;
            }
            let t = e & 0x3FF;
            let mut c: u32;
            if bpp8 {
                c = <Arm9Bus as ArmBus>::read8(n, chars + t * 64 + (ty * 8 + tx) as u32);
            } else {
                let b = <Arm9Bus as ArmBus>::read8(n, chars + t * 32 + (ty * 4 + tx / 2) as u32);
                c = if (tx & 1) != 0 { b >> 4 } else { b & 0xF };
                if c != 0 {
                    c += (e >> 12) * 16;
                }
            }
            result[(y * 256 + x) as usize] = <Arm9Bus as ArmBus>::read16(n, pal + c * 2) as u16;
        }
    }
    result
}
