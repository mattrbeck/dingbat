//! Headless DS runner: boot a ROM, run N frames, write both screens to one
//! PNG (top above bottom, 256x384). Its shared functions are
//! dingbat-tests/src/support/ndsrun.rs, which the nds_2d_test bin also uses.
//!
//!   ndsrun ~/.cache/dingbat-nds/roms/fb_hello.nds --frames 10 --out /tmp/fb.png
//!       [--bios DIR] [--trace9 N] [--trace7 N] [--press START@30,DOWN@40+3]
//!       [--shots 60,120] [--wav OUT.wav]
//!
//! --bios defaults to $DINGBAT_NDS_BIOS (bios9.bin, bios7.bin, firmware.bin).
//! --boot firmware starts from power-on in the real BIOS and firmware (needs
//! all three dumps; the ROM may then be left out: an empty card slot, the
//! firmware menu); --boot direct (default) starts the card's binaries.
//! --traceN prints the first N instructions of that CPU (pc, opcode, regs) to
//! stderr, starting at frame --trace-at F (default 0).
//! --press KEY@F[+D] holds KEY from frame F for D frames (default 2), or
//! KEY@F-L from frame F to L; keys are A B SELECT START RIGHT LEFT UP DOWN R L
//! X Y, and TOUCH:x:y holds the stylus at bottom-screen pixel (x, y).
//! --shots also writes <out>_<frame>.png after each listed frame, plus
//! <out>_shots.png: the top screens of every shot side by side.
//! --peek9 / --peek7 A,B,... print 32-bit words read through that CPU's bus
//! at the end (I/O reads may have side effects).
//! --text B0[,A0..] prints a text BG's tile map as characters (tile index =
//! ASCII, as the libnds console font; --text-offset N); --text-shots prints
//! it at every --shots frame too.
//! --bgshot A0 draws that text BG straight from VRAM into the PNG's top half
//! (no scroll/priority/blending).
//! --ram-peek A1,.. prints those 32-bit main RAM words (the CPU's view, untimed)
//! after every frame: "peek F A=V ..", as ndsref --ram-peek does.
//! --ram-poke A=V@F,.. writes the 32-bit word V to main RAM at A (the CPU's
//! view) before frame F runs, e.g. to give a game the random-number state
//! another run had there (docs/nds/commercial.md).
//! --ram-shots F1,.. writes main RAM (4 MB, the CPU's view, untimed) to
//! <out>_ram_<F>.bin after frame F (to compare with ndsref --ram-shots).
//! --dump9/--dump7 ADDR:LEN:FILE writes LEN bytes read through that CPU's bus at the
//! end of the run to FILE (hex ADDR/LEN), for disassembly.
//! --wav writes the sound output of the whole run (16-bit stereo, 32728 Hz).
//! --mic FILE.wav[@F] feeds a 16-bit PCM WAV (mono, or stereo mixed down) to
//! the microphone from frame F (default 0), at the file's rate.
//! LID@F[+D|-L] in --press closes the hinge for those frames (opening it
//! raises the ARM7's lid IRQ; a game may sleep while it is shut).
//!
//! --save FILE loads the card's save chip from FILE (docs/nds/saves.md: an
//! EEPROM/FRAM size names the chip, other sizes are fitted to the chip the
//! game addresses, a text footer is stripped) and writes it back when the
//! run changed or fitted it.
//! --firmware-out FILE writes the firmware image there when the run wrote
//! the firmware flash (the DS menu's settings, a game's WFC setup); copied
//! as firmware.bin into a --bios directory it keeps those settings.
//! --slot2 gba:FILE[,SAVE] puts a GBA cartridge in the GBA slot (its .sav
//! loaded from SAVE and written back when the run changed it); --slot2
//! rumble / --slot2 expansion insert the Rumble Pak / Memory Expansion Pak.
//! --rumble-log prints each frame where the slot-2 rumble strength changes.
//! --rtc YYYY-MM-DD[THH:MM:SS] starts the RTC at that time and clocks it from
//! emulated time, so runs are reproducible (default: host local time).
//! --perf-from F times frames F..end (printed as fps; default the whole run).
//! --state-save FILE@F[,FILE@F...] writes a save state (packed, with a
//! thumbnail) after frame F. --state-load FILE[@F] starts from a state: the
//! run goes on from frame F (default: the V-blanks the state has counted,
//! which is its frame number when it came from --state-save), so --frames,
//! --press and --shots keep their frame numbers. --state-layout prints the
//! state's field layout (docs/nds/savestate.md) and exits.
//! --pcs prints both CPUs' pc / halted state after each frame.
//! --state-hash N prints a CRC-32 of the whole machine state (the save-state
//! payload) every N frames, for comparing two runs that should be identical
//! (DINGBAT_NDS_NO_SKIP=1 turns idle-loop skipping and 3D frame reuse off: docs/nds/perf.md).
//! --screen-hash N prints a CRC-32 of each screen every N frames (the 2D/3D
//! output itself, which the state leaves out).
//! --hd N draws the 3D scene at N times the resolution (2..4) and writes
//! the PNGs (main and --shots) at 256N x 384N (docs/nds/hd3d.md); the 1x
//! screens, --screen-hash and --state-hash are unaffected. --hd-hash K
//! prints a CRC-32 of each HD screen every K frames (the HD output itself).
//! --gpu exports each frame's 3D scene and composite planes for a host-GPU
//! renderer (docs/nds/gpu3d.md; for --perf-from costs). --gpu-dump DIR@F,..
//! writes them after frame F to DIR/fF_*.bin (scene, tex, pal, plane,
//! lines, the 1x screens and 3D frame, and with --hd the HD 3D frame and
//! screens), for tools/gpu3d's harness. --gpu-skip (with --gpu) leaves a
//! frame's 3D to the GPU when nothing on the machine reads its dots (no
//! display capture): the 1x screens then lack it; the state is the same.
//! --rewind keeps the apps' rewind ring (nds/rewinding.rs: a snapshot
//! every REWIND_INTERVAL frames, thumbnails, keyframes; the cap is the
//! apps' REWIND_CAP_BYTES), so its cost is in the speed.
//! --gpu-handback (with --gpu --gpu-skip) does not export the frames whose
//! 3D the CPU draws anyway (the GPU at 1x shows the 1x screens for them).
//! --iolog, --watch, --prof, --spilog and --cartlog parse but log nothing.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../../../dingbat-tests/src/support/ndsrun.rs"]
mod ndsrun;

use dingbat_core::common::rewind::REWIND_CAP_BYTES;
use dingbat_core::gba::rtc_calendar::to_calendar_seconds;
use dingbat_core::nds::rewinding::{nds_rewind_frame, nds_rewind_tick, new_nds_rewind};
use dingbat_core::nds::*;
use ndsrun::*;
use std::time::Instant;

/// The low `len` hex digits of x, upper case.
fn to_hex(x: u64, len: usize) -> String {
    let s = format!("{:016X}", x);
    s[16 - len..].to_string()
}

/// `path` without its extension (a leading dot of the file name is not one).
fn strip_ext(path: &str) -> String {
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

/// The part after the last `/` ("" for a path ending in `/`).
fn extract_filename(path: &str) -> String {
    if path.is_empty() || path.ends_with('/') {
        return String::new();
    }
    match path.rfind('/') {
        Some(k) => path[k + 1..].to_string(),
        None => path.to_string(),
    }
}

fn bytes_u16(s: &[u16]) -> Vec<u8> {
    let mut r = Vec::with_capacity(s.len() * 2);
    for &v in s {
        r.extend_from_slice(&v.to_le_bytes());
    }
    r
}

fn bytes_u32(s: &[u32]) -> Vec<u8> {
    let mut r = Vec::with_capacity(s.len() * 4);
    for &v in s {
        r.extend_from_slice(&v.to_le_bytes());
    }
    r
}

fn write_file(path: &str, data: &[u8]) {
    std::fs::write(path, data).unwrap_or_else(|e| panic!("{}: {}", path, e));
}

fn read_file(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {}", path, e))
}

fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

enum Opt {
    Argument(String),
    Option(String, String),
}

/// The command line as options:
/// `--key:val`, `--key=val`, or `--key val` for a long option not in
/// `long_no_val`; a short option is only ever an unknown one here.
fn getopt(args: &[String], long_no_val: &[&str]) -> Vec<Opt> {
    let mut result = Vec::new();
    let mut idx = 0usize;
    while idx < args.len() {
        let cmd = args[idx].trim_start_matches(|c| c == ' ' || c == '\t');
        if let Some(rest) = cmd.strip_prefix("--") {
            let end = rest.find(|c| c == ':' || c == '=' || c == ' ' || c == '\t').unwrap_or(rest.len());
            let key = rest[..end].to_string();
            let mut after = rest[end..].trim_start_matches(|c| c == ' ' || c == '\t');
            if after.starts_with(':') || after.starts_with('=') {
                after = after[1..].trim_start_matches(|c| c == ' ' || c == '\t');
                if after.is_empty() && idx + 1 < args.len() {
                    result.push(Opt::Option(key, args[idx + 1].clone()));
                    idx += 2;
                } else {
                    result.push(Opt::Option(key, after.to_string()));
                    idx += 1;
                }
            } else if !long_no_val.contains(&key.as_str()) && idx + 1 < args.len() {
                result.push(Opt::Option(key, args[idx + 1].clone()));
                idx += 2;
            } else {
                result.push(Opt::Option(key, String::new()));
                idx += 1;
            }
        } else if let Some(rest) = cmd.strip_prefix('-') {
            // every short option is unknown to ndsrun (it quits on the first)
            let key = rest.chars().next().map(|c| c.to_string()).unwrap_or_default();
            result.push(Opt::Option(key, String::new()));
            idx += 1;
        } else {
            result.push(Opt::Argument(cmd.to_string()));
            idx += 1;
        }
    }
    result
}

fn main() {
    dingbat_tools::nimstd::install_local_zone_offset();
    let mut rom = String::new();
    let mut frames: isize = 60;
    let mut outp = "nds_out.png".to_string();
    let mut bios = String::new();
    let mut boot = NdsBoot::Direct;
    let (mut trace9, mut trace7, mut trace_at): (isize, isize, isize) = (0, 0, 0);
    let mut iolog_from: isize = 0;
    let (mut iolog, mut pcs, mut spilog, mut cartlog) = (false, false, false, false);
    let (mut prof_from, mut prof_to): (isize, isize) = (-1, -1);
    let mut watch = 0u32;
    let mut text = String::new();
    let mut text_offset: isize = 0;
    let mut text_shots = false;
    let mut presses: Vec<Press> = Vec::new();
    let mut rewind_on = false;
    let mut shot = String::new();
    let mut shots: Vec<isize> = Vec::new();
    let mut ram_shots: Vec<isize> = Vec::new();
    let mut ram_peek: Vec<u32> = Vec::new();
    let mut ram_pokes: Vec<(u32, u32, isize)> = Vec::new();
    let mut tops: Vec<Vec<u32>> = Vec::new();
    let (mut peek9, mut peek7): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    let mut dumps: Vec<(bool, u32, isize, String)> = Vec::new();
    let mut wav = String::new();
    let mut save = String::new();
    let mut fw_out = String::new();
    let mut slot2 = String::new();
    let mut rumble_log = false;
    let mut rtc_at = String::new();
    let mut mic_path = String::new();
    let mut mic_at: isize = 0;
    let mut perf_from: isize = 0;
    let mut perf_i0 = 0u64;
    let mut state_saves: Vec<(String, isize)> = Vec::new();
    let mut state_load = String::new();
    let mut hd: isize = 1;
    let mut hd_hash: isize = 0;
    let mut gpu = false;
    let mut gpu_skip = false;
    let mut gpu_handback = false;
    let mut gpu_dir = String::new();
    let mut gpu_dumps: Vec<isize> = Vec::new();
    let mut state_load_frame: isize = -1;
    let mut state_layout = false;
    let mut state_hash: isize = 0;
    let mut screen_hash: isize = 0;
    let mut perf_t0 = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = getopt(
        &args,
        &[
            "help",
            "iolog",
            "pcs",
            "spilog",
            "rumble-log",
            "cartlog",
            "state-layout",
            "text-shots",
            "gpu",
            "gpu-skip",
            "gpu-handback",
            "rewind",
        ],
    );
    for o in opts {
        match o {
            Opt::Argument(key) => rom = key,
            Opt::Option(key, val) => match key.as_str() {
                "frames" => frames = parse_int(&val),
                "out" => outp = val,
                "bios" => bios = val,
                "boot" => {
                    boot = match val.as_str() {
                        "firmware" => NdsBoot::Firmware,
                        "direct" => NdsBoot::Direct,
                        _ => quit_msg("--boot firmware|direct"),
                    }
                }
                "trace9" => trace9 = parse_int(&val),
                "trace7" => trace7 = parse_int(&val),
                "trace-at" => trace_at = parse_int(&val),
                "wav" => wav = val,
                "save" => save = val,
                "firmware-out" => fw_out = val,
                "slot2" => slot2 = val,
                "rumble-log" => rumble_log = true,
                "rtc" => rtc_at = val,
                "hd" => hd = parse_int(&val),
                "hd-hash" => hd_hash = parse_int(&val),
                "gpu" => gpu = true,
                "gpu-skip" => gpu_skip = true,
                "gpu-handback" => gpu_handback = true,
                "rewind" => rewind_on = true,
                "gpu-dump" => {
                    let at: Vec<&str> = match val.rfind('@') {
                        Some(k) => vec![&val[..k], &val[k + 1..]],
                        None => vec![&val[..]],
                    };
                    gpu = true;
                    gpu_dir = at[0].to_string();
                    for f in at[1].split(',') {
                        gpu_dumps.push(parse_int(f));
                    }
                }
                "mic" => {
                    let m: Vec<&str> = val.split('@').collect();
                    mic_path = m[0].to_string();
                    if m.len() > 1 {
                        mic_at = parse_int(m[1]);
                    }
                }
                "perf-from" => perf_from = parse_int(&val),
                "state-save" => {
                    for item in val.split(',') {
                        let at: Vec<&str> = match item.rfind('@') {
                            Some(k) => vec![&item[..k], &item[k + 1..]],
                            None => vec![item],
                        };
                        if at.len() != 2 {
                            quit_msg("--state-save wants FILE@FRAME");
                        }
                        state_saves.push((at[0].to_string(), parse_int(at[1])));
                    }
                }
                "state-load" => {
                    let at: Vec<&str> = match val.rfind('@') {
                        Some(k) => vec![&val[..k], &val[k + 1..]],
                        None => vec![&val[..]],
                    };
                    if at.len() == 2 && at[1].chars().all(|c| c.is_ascii_digit()) {
                        state_load = at[0].to_string();
                        state_load_frame = parse_int(at[1]);
                    } else {
                        state_load = val.clone();
                    }
                }
                "state-layout" => state_layout = true,
                "press" => presses.extend(parse_presses(&val)),
                "peek9" => {
                    for a in val.split(',') {
                        peek9.push(parse_hex_int(a) as u32);
                    }
                }
                "dump9" | "dump7" => {
                    let d: Vec<&str> = val.split(':').collect();
                    dumps.push((key == "dump7", parse_hex_int(d[0]) as u32, parse_hex_int(d[1]), d[2].to_string()));
                }
                "peek7" => {
                    for a in val.split(',') {
                        peek7.push(parse_hex_int(a) as u32);
                    }
                }
                "shots" => {
                    for f in val.split(',') {
                        shots.push(parse_int(f));
                    }
                }
                "ram-poke" => {
                    for item in val.split(',') {
                        let at: Vec<&str> = item.split('@').collect();
                        let av: Vec<&str> = at[0].split('=').collect();
                        ram_pokes.push((parse_hex_int(av[0]) as u32, parse_hex_int(av[1]) as u32, parse_int(at[1])));
                    }
                }
                "ram-peek" => {
                    for a in val.split(',') {
                        ram_peek.push(parse_hex_int(a) as u32);
                    }
                }
                "ram-shots" => {
                    for f in val.split(',') {
                        ram_shots.push(parse_int(f));
                    }
                }
                "iolog" => iolog = true,
                "spilog" => spilog = true,
                "cartlog" => cartlog = true,
                "prof" => {
                    let r: Vec<&str> = val.split('-').collect();
                    prof_from = parse_int(r[0]);
                    prof_to = parse_int(r[1]);
                }
                "iolog-from" => iolog_from = parse_int(&val),
                "pcs" => pcs = true,
                "state-hash" => state_hash = parse_int(&val),
                "screen-hash" => screen_hash = parse_int(&val),
                "watch" => watch = parse_hex_int(&val) as u32,
                "text" => text = val,
                "text-offset" => text_offset = parse_int(&val),
                "text-shots" => text_shots = true,
                "bgshot" => shot = val,
                _ => quit_msg(&format!("unknown option --{}", key)),
            },
        }
    }
    if rom.len() == 0 && boot != NdsBoot::Firmware {
        quit_msg("usage: ndsrun ROM [--frames N] [--out PNG] [--bios DIR] [--boot firmware|direct]");
    }
    let mut n = nds::load_nds(&rom, &bios, boot);
    n.watch = watch;
    n.cart.spilog = spilog;
    n.cart.cartlog = cartlog;
    if rtc_at.len() > 0 {
        // --rtc YYYY-MM-DD[THH:MM:SS]: the RTC starts there and follows emulated time
        let d0 = rtc_at.replace('T', "-").replace(':', "-");
        let d: Vec<&str> = d0.split('-').collect();
        let mut f = [0isize; 6];
        for i in 0..core::cmp::min(6, d.len()) {
            f[i] = parse_int(d[i]);
        }
        let secs = to_calendar_seconds(f[0], f[1], f[2], f[3], f[4], f[5]);
        n.rtc.set_fixed_clock(&mut n.sched, secs);
    }
    if save.len() > 0 && file_exists(&save) {
        n.cart.backup.set_data(read_file(&save));
    }
    let mut slot2_save = String::new();
    if slot2.len() > 0 {
        if slot2 == "rumble" {
            n.insert_slot2(Slot2Kind::RumblePak, Vec::new(), Vec::new());
        } else if slot2 == "expansion" {
            n.insert_slot2(Slot2Kind::ExpansionPak, Vec::new(), Vec::new());
        } else if slot2.starts_with("gba:") {
            let parts: Vec<&str> = slot2[4..].split(',').collect();
            if parts.len() > 1 {
                slot2_save = parts[1].to_string();
            }
            let sav =
                if slot2_save.len() > 0 && file_exists(&slot2_save) { read_file(&slot2_save) } else { Vec::new() };
            n.insert_slot2(Slot2Kind::GbaCart, read_file(parts[0]), sav);
            let c = n.slot2.slot2_gba_cart_ref().unwrap();
            println!(
                "slot2: GBA cart {}, {:?}{}",
                extract_filename(parts[0]),
                c.save_type,
                if c.has_rtc { " + RTC" } else { "" }
            );
        } else {
            quit_msg("--slot2 wants gba:FILE[,SAVE], rumble or expansion");
        }
    }
    if state_layout {
        print!("{}", n.state_layout());
        std::process::exit(0);
    }
    let mut first_frame: isize = 0;
    if state_load.len() > 0 {
        if !n.load_state_bytes(&read_file(&state_load)) {
            quit_msg(&format!("--state-load {}: {:?}: {}", state_load, last_state_reject_kind(), last_state_error()));
        }
        first_frame = if state_load_frame >= 0 { state_load_frame } else { n.gpu.frame_count };
        // keys and stylus held at the state's frame are in the state (input)
        println!("state: {} -> frame {}", state_load, first_frame);
        perf_from = core::cmp::max(perf_from, first_frame);
    }
    if hd > 1 {
        n.set_hd_scale(hd);
    }
    if gpu {
        n.set_gpu_export(true);
    }
    if gpu_skip {
        n.set_gpu_skip(true);
    }
    if gpu_handback {
        n.set_gpu_handback(true);
    }
    if gpu_dir.len() > 0 {
        std::fs::create_dir_all(&gpu_dir).unwrap_or_else(|e| panic!("{}: {}", gpu_dir, e));
    }
    let mut last_rumble: u8 = 0;
    let mut was_off = false;
    let mut audio: Vec<f32> = Vec::new();
    let mut mic_rate: isize = 0;
    let mic_samples = if mic_path.len() > 0 { read_wav_mono(&mic_path, &mut mic_rate) } else { Vec::new() };
    // (the apps' ring: the iOS library's REWIND_CAP_BYTES, a snapshot every
    // REWIND_INTERVAL frames)
    let mut rw = if rewind_on { Some(new_nds_rewind(REWIND_CAP_BYTES)) } else { None };
    for f in first_frame..frames {
        if mic_path.len() > 0 && f == mic_at {
            n.push_mic(&mic_samples, mic_rate as u32);
        }
        if f == perf_from {
            perf_t0 = Instant::now();
            perf_i0 = host_instructions();
        }
        if f == trace_at {
            n.arm9.trace = trace9;
            n.arm7.trace = trace7;
        }
        if f == iolog_from {
            n.iolog = iolog;
        }
        for &(a, v, at) in &ram_pokes {
            if f == at {
                let i = (a & 0x3FFFFCu32) as usize;
                for k in 0..4usize {
                    n.main_ram[i + k] = (v >> (8 * k)) as u8;
                }
            }
        }
        for p in &presses {
            if f == p.first || f == p.last {
                if p.touch {
                    n.set_touch(p.x, p.y, f == p.first);
                } else if p.lid {
                    n.set_lid(f == p.first);
                } else {
                    n.set_button(p.button, f == p.first);
                }
            }
        }
        if rw.is_some() {
            nds_rewind_frame(rw.as_mut(), &mut n);
        }
        n.run_frame();
        if rw.is_some() {
            nds_rewind_tick(rw.as_mut(), &mut n);
        }
        if n.powered_off() && !was_off {
            was_off = true;
            println!("powered off in frame {}", f);
        }
        if rumble_log && n.slot2_rumble() != last_rumble {
            last_rumble = n.slot2_rumble();
            println!("rumble frame={} strength={}", f, last_rumble);
        }
        if pcs {
            println!(
                "frame {} arm9 pc={}{} arm7 pc={}{}",
                f,
                to_hex(n.arm9.next_pc as u64, 8),
                if n.arm9.halted { " H" } else { "  " },
                to_hex(n.arm7.next_pc as u64, 8),
                if n.sleeping {
                    " S"
                } else if n.arm7.halted {
                    " H"
                } else {
                    ""
                }
            );
        }
        if wav.len() > 0 {
            audio.extend(n.spu.take_samples());
        }
        if state_hash > 0 && (f + 1) % state_hash == 0 {
            let st = n.state_payload(false);
            println!("statehash {} {}", f + 1, to_hex(crc32(&st) as u64, 8));
        }
        if screen_hash > 0 && (f + 1) % screen_hash == 0 {
            let tb = bytes_u16(&n.gpu.top[..256 * 192]);
            let bb = bytes_u16(&n.gpu.bottom[..256 * 192]);
            println!("screenhash {} {} {}", f + 1, to_hex(crc32(&tb) as u64, 8), to_hex(crc32(&bb) as u64, 8));
        }
        if hd_hash > 0 && hd > 1 && (f + 1) % hd_hash == 0 {
            let tb = bytes_u16(&n.gpu.hd_top);
            let bb = bytes_u16(&n.gpu.hd_bottom);
            println!("hdhash {} {} {}", f + 1, to_hex(crc32(&tb) as u64, 8), to_hex(crc32(&bb) as u64, 8));
        }
        if gpu_dumps.contains(&(f + 1)) {
            // <gpu_dir>/f<frame>_
            let dir_f =
                if gpu_dir.is_empty() { "f".to_string() } else { format!("{}/f", gpu_dir.trim_end_matches('/')) };
            let pre = format!("{}{}_", dir_f, f + 1);
            let put = |name: &str, data: &[u8]| write_file(&format!("{}{}.bin", pre, name), data);
            put("scene", &bytes_u32(&n.gpu3d.gpu_scene));
            put("tex", &n.gpu3d.gpu_tex);
            put("pal", &n.gpu3d.gpu_pal);
            put("plane", &bytes_u32(&n.gpu.gpu_plane));
            put("plane2", &bytes_u32(&n.gpu.gpu_plane2));
            put("lines", &bytes_u32(&n.gpu.gpu_lines));
            put("top", &bytes_u16(&n.gpu.top));
            put("bottom", &bytes_u16(&n.gpu.bottom));
            put("frame3d", &bytes_u32(&n.gpu3d.frame));
            if hd > 1 {
                put("hd3d", &bytes_u32(&n.gpu3d.hd_frame));
                put("hdtop", &bytes_u16(&n.gpu.hd_top));
                put("hdbottom", &bytes_u16(&n.gpu.hd_bottom));
            }
            write_file(&format!("{}meta.json", pre), format!("{{\"frame\": {}, \"hd\": {}}}", f + 1, hd).as_bytes());
            println!(
                "gpu-dump: frame {} polys {} verts {} -> {}",
                f + 1,
                n.gpu3d.gpu_scene[1],
                n.gpu3d.gpu_scene[2],
                pre
            );
        }
        for (file, at) in &state_saves {
            if f + 1 == *at {
                let image = n.state_bytes(true);
                write_file(file, &pack_state(&image));
                println!("state: frame {} -> {} ({} bytes, {} packed)", at, file, image.len(), read_file(file).len());
            }
        }
        if ram_peek.len() > 0 {
            let mut line = format!("peek {}", f + 1);
            for &a in &ram_peek {
                let i = (a & 0x3FFFFCu32) as usize;
                let v = (n.main_ram[i] as u32)
                    | ((n.main_ram[i + 1] as u32) << 8)
                    | ((n.main_ram[i + 2] as u32) << 16)
                    | ((n.main_ram[i + 3] as u32) << 24);
                line.push_str(&format!(" {}={}", to_hex(a as u64, 8), to_hex(v as u64, 8)));
            }
            println!("{}", line);
        }
        if ram_shots.contains(&(f + 1)) {
            let bytes: Vec<u8> = n.main_ram[0..0x400000].to_vec(); // untimed: the CPU's view
            write_file(&format!("{}_ram_{}.bin", strip_ext(&outp), f + 1), &bytes);
        }
        if shots.contains(&(f + 1)) {
            let px = screens_rgba(&mut n);
            if hd > 1 {
                let hdpx = screens_rgba_hd(&mut n);
                write_png(&format!("{}_{}.png", strip_ext(&outp), f + 1), 256 * hd, 384 * hd, &hdpx);
            } else {
                write_png(&format!("{}_{}.png", strip_ext(&outp), f + 1), 256, 384, &px);
            }
            tops.push(px[0..256 * 192].to_vec());
            if text_shots {
                for spec in text.split(',') {
                    if spec.len() == 2 {
                        let sb = spec.as_bytes();
                        println!("--- frame {} engine {} BG{}", f + 1, sb[0] as char, sb[1] as char);
                        print!("{}", bg_text(&mut n, sb[0] == b'B', sb[1] as isize - b'0' as isize, text_offset));
                    }
                }
            }
        }
    }
    if frames > perf_from {
        let secs = perf_t0.elapsed().as_nanos() as f64 / 1e9;
        println!(
            "speed: frames {}-{} in {:.2} s = {:.1} fps",
            perf_from,
            frames,
            secs,
            (frames - perf_from) as f64 / secs
        );
        let ins = host_instructions();
        if ins > 0 {
            println!("host instructions: frames {}-{} {}", perf_from, frames, ins - perf_i0);
        }
    }
    if tops.len() > 0 {
        let cols = core::cmp::min(tops.len(), 4);
        let rows = (tops.len() + cols - 1) / cols;
        let w = cols * 258;
        let mut sheet = vec![0u32; w * rows * 194];
        for (i, t) in tops.iter().enumerate() {
            let x0 = (i % cols) * 258;
            let y0 = (i / cols) * 194;
            for y in 0..192usize {
                for x in 0..256usize {
                    sheet[(y0 + y) * w + x0 + x] = t[y * 256 + x];
                }
            }
        }
        write_png(&format!("{}_shots.png", strip_ext(&outp)), w as isize, (rows * 194) as isize, &sheet);
    }
    if wav.len() > 0 {
        write_file(&wav, &spu::wav_bytes(&audio));
        println!("audio: {} frames -> {}", audio.len() / 2, wav);
    }
    if save.len() > 0 {
        let b = &n.cart.backup;
        println!(
            "save chip: {:?} {} bytes{}{}",
            b.kind,
            b.data.len(),
            if b.dropped > 0 { format!(" ({} file bytes not kept)", b.dropped) } else { String::new() },
            if b.dirty { format!(" (written -> {})", save) } else { String::new() }
        );
        if n.cart.backup.dirty {
            write_file(&save, &n.cart.backup.data);
        }
    }
    if fw_out.len() > 0 && n.spi.firmware_dirty {
        write_file(&fw_out, &n.spi.firmware);
        println!("firmware: written by the run -> {}", fw_out);
    }
    if slot2_save.len() > 0 && n.slot2.slot2_save_dirty() {
        let bytes = n.slot2_save();
        write_file(&slot2_save, &bytes);
        println!("slot2 save: {} bytes written -> {}", bytes.len(), slot2_save);
    }
    if shot.len() == 2 {
        // --bgshot A0: that BG replaces the top half of the PNG
        let sb = shot.as_bytes();
        let px = bg_shot(&mut n, sb[0] == b'B', sb[1] as isize - b'0' as isize);
        for i in 0..256 * 192 {
            n.gpu.top[i] = px[i];
        }
    }
    if hd > 1 {
        let px = screens_rgba_hd(&mut n);
        write_png(&outp, 256 * hd, 384 * hd, &px);
    } else {
        let px = screens_rgba(&mut n);
        write_png(&outp, 256, 384, &px);
    }
    println!(
        "frames={} arm9 instrs={} pc=0x{} arm7 instrs={} pc=0x{} -> {}",
        frames,
        n.arm9.instr_count,
        to_hex(n.arm9.next_pc as u64, 8),
        n.arm7.instr_count,
        to_hex(n.arm7.next_pc as u64, 8),
        outp
    );
    // speed-up statistics (docs/nds/perf.md)
    println!(
        "skipped: arm9 {} arm7 {} cycles; reused: 3d frames {} (costs bounded {}), 2d lines A {} B {}",
        n.arm9.wl_skipped,
        n.arm7.wl_skipped,
        n.gpu3d.reused,
        n.gpu3d.cost_fits,
        n.gpu.engine_a.lc_reused,
        n.gpu.engine_b.lc_reused
    );
    for spec in text.split(',') {
        // A0..A3 / B0..B3: engine and BG number
        if spec.len() == 2 {
            let sb = spec.as_bytes();
            println!("--- engine {} BG{}", sb[0] as char, sb[1] as char);
            print!("{}", bg_text(&mut n, sb[0] == b'B', sb[1] as isize - b'0' as isize, text_offset));
        }
    }
    if pcs {
        let regions: Vec<String> = n.cp15.prot_regions.iter().map(|&it| to_hex(it as u64, 8)).collect();
        println!(
            "cp15 control={} icache={} dcache={} regions={} ic={} dc={} wb={} dc_lines_apart={}",
            to_hex(n.cp15.control as u64, 8),
            n.tm.ic_on,
            n.tm.dc_on,
            regions.join(","),
            to_hex(n.cp15.icache_cfg as u64, 2),
            to_hex(n.cp15.dcache_cfg as u64, 2),
            to_hex(n.cp15.wbuf_cfg as u64, 2),
            n.tm.shadows
        );
    }
    println!("arm9 {}", n.arm9.reg_dump());
    println!("arm7 {}", n.arm7.reg_dump());
    for (is7, a, len, file) in &dumps {
        let mut bytes = vec![0u8; *len as usize];
        for i in 0..*len {
            bytes[i as usize] = if *is7 {
                <Arm7Bus as ArmBus>::read8(&mut n, *a + i as u32)
            } else {
                <Arm9Bus as ArmBus>::read8(&mut n, *a + i as u32)
            } as u8;
        }
        write_file(file, &bytes);
    }
    for &a in &peek9 {
        println!("arm9 [{}] = {}", to_hex(a as u64, 8), to_hex(<Arm9Bus as ArmBus>::read32(&mut n, a) as u64, 8));
    }
    for &a in &peek7 {
        println!("arm7 [{}] = {}", to_hex(a as u64, 8), to_hex(<Arm7Bus as ArmBus>::read32(&mut n, a) as u64, 8));
    }
}
