//! Port of tools/ndsair.nim: headless runner for several DS in one process
//! on one radio (nds/air.rs): each machine its own ROM, inputs and save, all
//! stepped in lockstep so their wifi hardware hears each other.
//!
//!   cargo build --profile testrel -p dingbat-tools --bin ndsair
//!   ndsair --frames 600 --out /tmp/air.png [--bios DIR] [--shots 100,200]
//!       [--rtc 2004-01-01] [--trace-from F]
//!       --rom A.nds [--press A@0-20] [--save A.sav]
//!       --rom B.nds [--press ...] [--save B.sav]
//!
//! Options after a --rom apply to that machine; --press uses ndsrun's syntax
//! (KEY@F[+D] or KEY@F-L, TOUCH:x:y@...). Machine i > 0 gets the firmware's
//! MAC with its last byte xor i (CRC fixed up), so the consoles differ.
//! Writes <out>_m<i>.png per machine (and <out>_m<i>_<F>.png per shot), and
//! prints each console's wifi frame counts.
//! PORT: the -d:wifilog register trace is dropped with wifi.rs's.

#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::rtc_calendar::to_calendar_seconds;
use dingbat_core::nds::air::{firmware_with_mac, new_air_link};
use dingbat_core::nds::*;

// PORT: `import ndsrun` for write_png and screens_rgba: ndsrun.rs is another
// binary, so the five procs they need are copied here from tools/ndsrun.nim;
// zippy's compress -> miniz_oxide (same pixels, other IDAT bytes).

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for i in 0u32..=255 {
        let mut c = i;
        for _ in 0..=7 {
            c = if (c & 1) != 0 { 0xEDB88320u32 ^ (c >> 1) } else { c >> 1 };
        }
        table[i as usize] = c;
    }
    let mut result = 0xFFFFFFFFu32;
    for &b in data {
        result = table[((result ^ b as u32) & 0xFF) as usize] ^ (result >> 8);
    }
    !result
}

fn be32(s: &mut Vec<u8>, v: u32) {
    s.push((v >> 24) as u8);
    s.push((v >> 16) as u8);
    s.push((v >> 8) as u8);
    s.push(v as u8);
}

fn chunk(png: &mut Vec<u8>, kind: &str, data: &[u8]) {
    be32(png, data.len() as u32);
    let mut body: Vec<u8> = Vec::new();
    for c in kind.bytes() {
        body.push(c);
    }
    body.extend_from_slice(data);
    png.extend_from_slice(&body);
    be32(png, crc32(&body));
}

fn write_png(path: &str, w: isize, h: isize, rgba: &[u32]) {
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
    if let Err(e) = std::fs::write(path, &png) {
        quit(&format!("cannot write {}: {}", path, e));
    }
}

fn screens_rgba(n: &Nds) -> Vec<u32> {
    let mut result = vec![0u32; 256 * 384];
    for i in 0..256 * 192usize {
        result[i] = nds::bgr555_to_rgba(n.gpu.top[i]);
        result[256 * 192 + i] = nds::bgr555_to_rgba(n.gpu.bottom[i]);
    }
    result
}

#[derive(Clone, Default)]
struct Hold {
    button: NdsButton,
    touch: bool,
    x: isize,
    y: isize,
    first: isize,
    last: isize,
}

#[derive(Clone, Default)]
struct Machine {
    rom: String,
    save: String,
    holds: Vec<Hold>,
}

/// Nim `quit(msg)`: the message on stderr, exit code 1.
fn quit(msg: &str) -> ! {
    eprintln!("{}", msg);
    std::process::exit(1);
}

/// PORT: Nim's `parseInt` raises ValueError (an unhandled exception, exit 1).
fn parse_int(s: &str) -> isize {
    match s.parse::<isize>() {
        Ok(v) => v,
        Err(_) => quit(&format!("Error: unhandled exception: invalid integer: {} [ValueError]", s)),
    }
}

fn parse_holds(spec: &str) -> Vec<Hold> {
    let mut result: Vec<Hold> = Vec::new();
    for item in spec.split(',') {
        if item.len() == 0 {
            continue;
        }
        let at: Vec<&str> = item.split('@').collect();
        if at.len() != 2 {
            quit("--press wants KEY@FRAME[+DUR|-LAST]");
        }
        let mut h = Hold::default();
        if at[1].contains('+') {
            let fd: Vec<&str> = at[1].split('+').collect();
            h.first = parse_int(fd[0]);
            h.last = h.first + parse_int(fd[1]);
        } else {
            let fl: Vec<&str> = at[1].split('-').collect();
            h.first = parse_int(fl[0]);
            h.last = if fl.len() > 1 { parse_int(fl[1]) } else { h.first + 2 };
        }
        let what = at[0].to_ascii_uppercase();
        if what.starts_with("TOUCH:") {
            let xy: Vec<&str> = what.split(':').collect();
            h.touch = true;
            h.x = parse_int(xy[1]);
            h.y = parse_int(xy[2]);
        } else {
            const names: [&str; 12] = ["A", "B", "SELECT", "START", "RIGHT", "LEFT", "UP", "DOWN", "R", "L", "X", "Y"];
            let i = names.iter().position(|n| *n == what).map(|p| p as isize).unwrap_or(-1);
            if i < 0 {
                quit(&format!("unknown button {}", what));
            }
            h.button = NdsButton::from_ord(i).unwrap();
        }
        result.push(h);
    }
    result
}

fn readbytes(p: &str) -> Vec<u8> {
    if p.len() == 0 || !std::path::Path::new(p).is_file() {
        return vec![];
    }
    std::fs::read(p).unwrap_or_default()
}

/// Nim's `/` (joinPath) for `bios / "x.bin"`.
fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{}{}", a, b)
    } else {
        format!("{}/{}", a, b)
    }
}

/// Nim's `searchExtPos` (std/private/ospaths2).
fn search_ext_pos(path: &str) -> isize {
    let p = path.as_bytes();
    let mut result: isize = -1;
    let mut i = p.len() as isize - 1;
    while i >= 1 {
        if p[i as usize] == b'.' {
            break;
        } else if p[i as usize] == b'/' {
            return -1;
        }
        i -= 1;
    }
    let mut j = i - 1;
    while j >= 0 {
        if p[j as usize] == b'/' {
            return -1;
        } else if p[j as usize] != b'.' {
            result = i;
            break;
        }
        j -= 1;
    }
    result
}

/// Nim's `changeFileExt(path, "")`.
fn strip_ext(path: &str) -> String {
    let e = search_ext_pos(path);
    if e < 0 { path.to_string() } else { path[..e as usize].to_string() }
}

fn extract_filename(path: &str) -> String {
    match path.rfind('/') {
        Some(i) => path[i + 1..].to_string(),
        None => path.to_string(),
    }
}

/// PORT: std/parseopt's `getopt` with `longNoVal = @["help"]`, for the forms
/// this tool documents (`--key val`, `--key=val`, `--key:val`); a short
/// option yields its first letter as key, a bare word an argument.
fn getopt(args: &[String]) -> Vec<(bool, String, String)> {
    let mut result: Vec<(bool, String, String)> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if let Some(rest) = a.strip_prefix("--") {
            if let Some(k) = rest.find(|c| c == '=' || c == ':') {
                result.push((true, rest[..k].to_string(), rest[k + 1..].to_string()));
                i += 1;
            } else if rest != "help" && i + 1 < args.len() {
                result.push((true, rest.to_string(), args[i + 1].clone()));
                i += 2;
            } else {
                result.push((true, rest.to_string(), String::new()));
                i += 1;
            }
        } else if a.len() > 1 && a.starts_with('-') {
            result.push((true, a[1..2].to_string(), String::new()));
            i += 1;
        } else {
            result.push((false, a.clone(), String::new()));
            i += 1;
        }
    }
    result
}

fn main() {
    dingbat_tools::nimstd::install_local_zone_offset();
    let mut frames: isize = 60;
    let mut outp = "ndsair.png".to_string();
    let mut bios = std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default();
    let mut shots: Vec<isize> = Vec::new();
    let mut rtc_at = String::new();
    let mut ms: Vec<Machine> = Vec::new();
    let args: Vec<String> = std::env::args().skip(1).collect();
    for (is_opt, key, val) in getopt(&args) {
        if !is_opt {
            quit(&format!("unexpected argument {}", key));
        }
        match key.as_str() {
            "frames" => frames = parse_int(&val),
            "out" => outp = val,
            "bios" => bios = val,
            "rtc" => rtc_at = val,
            "shots" => {
                for f in val.split(',') {
                    shots.push(parse_int(f));
                }
            }
            "rom" => ms.push(Machine { rom: val, ..Machine::default() }),
            "press" | "save" => {
                if ms.len() == 0 {
                    quit(&format!("--{} before any --rom", key));
                }
                if key == "press" {
                    let h = parse_holds(&val);
                    ms.last_mut().unwrap().holds.extend(h);
                } else {
                    ms.last_mut().unwrap().save = val;
                }
            }
            _ => quit(&format!("unknown option --{}", key)),
        }
    }
    if ms.len() == 0 {
        quit("usage: ndsair --rom A.nds [--press ..] --rom B.nds .. [--frames N] [--out PNG]");
    }
    let b9 = readbytes(&if bios.len() > 0 { join(&bios, "bios9.bin") } else { String::new() });
    let b7 = readbytes(&if bios.len() > 0 { join(&bios, "bios7.bin") } else { String::new() });
    let mut fw = readbytes(&if bios.len() > 0 { join(&bios, "firmware.bin") } else { String::new() });
    if fw.len() == 0 {
        fw = boot::synth_firmware();
    }
    let mut machines: Vec<Box<Nds>> = Vec::new();
    for (i, m) in ms.iter().enumerate() {
        let mut mac = [0u8; 6];
        for k in 0..=5usize {
            mac[k] = fw[0x36 + k];
        }
        mac[5] = mac[5] ^ i as u8;
        let mut n = nds::new_nds(
            readbytes(&m.rom),
            b9.clone(),
            b7.clone(),
            firmware_with_mac(&fw, mac),
            false,
            NdsBoot::Direct,
        );
        if rtc_at.len() > 0 {
            let d: Vec<String> = rtc_at.replace('T', "-").replace(':', "-").split('-').map(|s| s.to_string()).collect();
            let mut f = [0isize; 6];
            for k in 0..6usize.min(d.len()) {
                f[k] = parse_int(&d[k]);
            }
            let secs = to_calendar_seconds(f[0], f[1], f[2], f[3], f[4], f[5]);
            let n = &mut *n;
            n.rtc.set_fixed_clock(&mut n.sched, secs);
        }
        if m.save.len() > 0 && std::path::Path::new(&m.save).is_file() {
            n.cart.backup.set_data(readbytes(&m.save));
        }
        machines.push(n);
    }
    // PORT: the link owns the machines; machines[i] -> link.machines[i]
    let mut link = new_air_link(machines);
    let base = strip_ext(&outp);
    for f in 0..frames {
        for (i, m) in ms.iter().enumerate() {
            for h in m.holds.iter() {
                if f == h.first || f == h.last {
                    if h.touch {
                        link.machines[i].set_touch(h.x, h.y, f == h.first);
                    } else {
                        link.machines[i].set_button(h.button, f == h.first);
                    }
                }
            }
        }
        link.run_frames(1);
        if shots.contains(&(f + 1)) {
            for (i, n) in link.machines.iter().enumerate() {
                write_png(&format!("{}_m{}_{}.png", base, i, f + 1), 256, 384, &screens_rgba(n));
            }
        }
    }
    for (i, n) in link.machines.iter().enumerate() {
        write_png(&format!("{}_m{}.png", base, i), 256, 384, &screens_rgba(n));
        println!(
            "m{} {}: channel {}, frames sent {}, received {}",
            i,
            extract_filename(&ms[i].rom),
            n.wifi.channel,
            n.wifi.tx_frames,
            n.wifi.rx_frames
        );
        if ms[i].save.len() > 0 && n.cart.backup.dirty {
            if let Err(e) = std::fs::write(&ms[i].save, &n.cart.backup.data) {
                quit(&format!("cannot write {}: {}", ms[i].save, e));
            }
        }
    }
    let air = wifi::lock_air(&link.air);
    println!("air: {} frames, {} late", air.frames, air.late);
}
