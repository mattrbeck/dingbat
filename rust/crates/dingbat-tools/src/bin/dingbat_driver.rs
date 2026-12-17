//! The persistent headless dingbat driver for tools/playtest. Speaks the line protocol documented in
//! tools/playtest/README.md on stdin/stdout.
//!
//! Usage: dingbat_driver <rom.gba> <bios.bin|hle> [--run-bios] [--rtc EPOCH]
//!                       [--no-waitloop] [--audio PATH] [--mp2k-hle]
//!                       [--no-fifo-interp] [--hle]
//!
//! The trace commands (apulog, swilog, pcwatch, keyreads, rundigest) need this bin
//! built with `--features biosdrvtrace` (into its own --target-dir); without
//! it they answer "err build with --features biosdrvtrace".
//!
//! `--audio` cannot set an env var (unsafe in Rust 2024): the driver claims
//! the APU's dump itself (gba_audio_dump_claim's body, same file, same
//! DINGBAT_GBA_AUDIO_DUMP_FINE) before the core is created.
//! `pft` always answers its "err".
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use dingbat_tools::cli::*;
use dingbat_util::image;
use std::io::{BufRead, Write};

/// Protocol key bits, GBA KEYINPUT order
const KEY_ORDER: [Input; 10] = [
    Input::A,
    Input::B,
    Input::SELECT,
    Input::START,
    Input::RIGHT,
    Input::LEFT,
    Input::UP,
    Input::DOWN,
    Input::R,
    Input::L,
];

/// FNV-1a over BGR555 pixels; every driver hashes the same 15-bit values
fn fb_hash(buf: &[u16]) -> u64 {
    let mut result = 0xcbf29ce484222325u64;
    for &p in buf {
        result = (result ^ (p & 0x7FFF) as u64).wrapping_mul(0x100000001b3u64);
    }
    result
}

fn write_ppm(path: &str, buf: &[u16]) -> Result<(), String> {
    std::fs::write(path, image::ppm(240, 160, buf, image::bgr555_rgb)).map_err(|_| format!("cannot open: {}", path))
}

/// Cartridge RTC over the GPIO port, bit-banged the way a game's RTC driver
/// does it: commands MSB first, parameters LSB first, one SCK low->high per
/// bit. The same sequence in every driver.
fn rtc_xfer(emu: &mut Gba, cmd: u8, data: &[u8], nread: isize) -> Vec<u8> {
    let mut result = Vec::new();
    macro_rules! w {
        ($reg:expr, $v:expr) => {
            emu.gpio_write(0x08000000u32 + $reg, $v)
        };
    }
    w!(0xC8, 1);
    w!(0xC6, 7);
    w!(0xC4, 1);
    w!(0xC4, 5);
    for i in 0..=7 {
        let b = (cmd >> (7 - i)) & 1;
        w!(0xC4, 4u8 | (b << 1));
        w!(0xC4, 5u8 | (b << 1));
    }
    for &v in data {
        for i in 0..=7 {
            let b = (v >> i) & 1;
            w!(0xC4, 4u8 | (b << 1));
            w!(0xC4, 5u8 | (b << 1));
        }
    }
    if nread > 0 {
        w!(0xC6, 5);
        for _ in 0..nread {
            let mut v = 0u8;
            for i in 0..=7 {
                w!(0xC4, 4);
                w!(0xC4, 5);
                v = v | (((emu.gpio_read(0x080000C4u32) >> 1) & 1) << i);
            }
            result.push(v);
        }
    }
    w!(0xC6, 7);
    w!(0xC4, 1);
    result
}

fn reply(s: impl AsRef<[u8]>) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(s.as_ref());
    let _ = o.write_all(b"\n");
    let _ = o.flush();
}

/// `parts[i]`; out of range ends the driver with an IndexDefect line, where
/// a command's Err is only answered with "err".
fn at<'a>(parts: &'a [String], i: usize) -> &'a str {
    if i >= parts.len() {
        unhandled(&format!("index {} not in 0 .. {}", i, parts.len() as isize - 1), "IndexDefect");
    }
    &parts[i]
}

fn p_int(s: &str) -> Result<isize, String> {
    parse_int(s).map(|v| v as isize)
}

fn p_hex(s: &str) -> Result<i64, String> {
    parse_hex_int(s)
}

#[cfg(feature = "biosdrvtrace")]
#[path = "../driver_trace.rs"]
mod trace;

/// `frame += 1`. The trace hooks are fn pointers, not closures over
/// `frame`, so the trace build mirrors it into the trace module.
fn next_frame(frame: &mut isize) {
    *frame += 1;
    #[cfg(feature = "biosdrvtrace")]
    trace::set_frame(*frame);
}

fn main() {
    dingbat_tools::cli::install_local_zone_offset();
    let mut positional: Vec<String> = Vec::new();
    let mut run_bios = false;
    let mut rtc_epoch: i64 = -1;
    let mut waitloop = true;
    let mut mp2k_hle = false;
    let mut fifo_interp = true;
    let mut hle_over_image = false;
    let mut audio_path: Option<String> = None;
    let args = command_line_params();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--run-bios" => run_bios = true,
            "--rtc" => {
                i += 1;
                rtc_epoch = int_arg(at(&args, i)) as i64;
            }
            "--no-waitloop" => waitloop = false,
            "--mp2k-hle" => mp2k_hle = true,
            "--no-fifo-interp" => fifo_interp = false,
            "--hle" => hle_over_image = true,
            "--audio" => {
                // the APU's own dump, claimed when the core is created
                i += 1;
                audio_path = Some(at(&args, i).to_string());
            }
            _ => positional.push(args[i].clone()),
        }
        i += 1;
    }
    if positional.len() != 2 {
        eprintln!(
            "Usage: dingbat_driver <rom> <bios|hle> [--run-bios] [--rtc EPOCH] [--no-waitloop] [--audio PATH] [--mp2k-hle] [--no-fifo-interp] [--hle]"
        );
        std::process::exit(2);
    }
    let rom_path = positional[0].clone();
    let stub = positional[1] == "hle";
    let use_hle = stub || hle_over_image;
    if let Some(path) = &audio_path {
        // gba_audio_dump_claim with the path --audio gave (see the
        // header); `--audio ""` is an empty variable, which dumps nothing
        if gba_audio_dump_claim_path(path, get_env("DINGBAT_GBA_AUDIO_DUMP_FINE") == "1").is_err() {
            unhandled(&format!("cannot open: {}", path), "IOError");
        }
    }
    let mut emu =
        or_die(new_gba(if stub { "" } else { &positional[1] }, &rom_path, run_bios && !use_hle, use_hle, false));
    emu.test_output = Some(Box::new(TestOutput::default()));
    or_die(emu.post_init());
    emu.cpu.attempt_waitloop_detection = waitloop;
    emu.mp2k_hle = mp2k_hle;
    emu.set_fifo_interp(fifo_interp);
    if rtc_epoch >= 0 {
        emu.enable_deterministic_rtc(rtc_epoch);
    }

    let mut frame: isize = 0;
    let mut held: isize = 0;
    #[cfg(feature = "biosdrvtrace")]
    let tr = trace::Trace::new();
    reply(&format!("ready dingbat save={} size={}", emu.storage.save_path, emu.storage.memory.len()));
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut raw: Vec<u8> = Vec::new();
    loop {
        raw.clear();
        match input.read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if raw.last() == Some(&b'\n') {
            raw.pop();
            if raw.last() == Some(&b'\r') {
                raw.pop();
            }
        }
        // split on ASCII whitespace (\v included)
        let words: Vec<&[u8]> = raw
            .split(|c| matches!(*c, b' ' | b'\t' | b'\x0B' | b'\r' | b'\n' | b'\x0C'))
            .filter(|p| !p.is_empty())
            .collect();
        if words.len() == 0 {
            continue;
        }
        // a word that is not UTF-8 is read lossily (only the unknown
        // command's echo keeps its bytes)
        let parts: Vec<String> = words.iter().map(|p| String::from_utf8_lossy(p).into_owned()).collect();
        let emu = &mut *emu;
        let r: Result<(), String> = (|| {
            match parts[0].as_str() {
                "keys" => {
                    let mask = p_int(at(&parts, 1))?;
                    for (bit, &key) in KEY_ORDER.iter().enumerate() {
                        let now = (mask >> bit & 1) == 1;
                        if now != ((held >> bit & 1) == 1) {
                            emu.handle_input(key, now);
                        }
                    }
                    held = mask;
                    reply("ok");
                }
                "run" => {
                    for _ in 1..=p_int(at(&parts, 1))? {
                        emu.step_frame();
                        next_frame(&mut frame);
                    }
                    reply(&format!("ok {}", frame));
                }
                "runhash" => {
                    // run N frames, reporting the framebuffer hash after each
                    let mut hashes: Vec<String> = Vec::new();
                    for _ in 1..=p_int(at(&parts, 1))? {
                        emu.step_frame();
                        next_frame(&mut frame);
                        hashes.push(format!("{:016X}", fb_hash(&emu.ppu.framebuffer) as u64));
                    }
                    reply(&format!("ok {}", hashes.join(" ")));
                }
                "rundigest" => {
                    // rundigest N (biosdrvtrace feature): per frame
                    // FBHASH:COUNT:PCHASH:TIMEHASH over the instructions
                    // executed outside the BIOS region. (debug)
                    #[cfg(feature = "biosdrvtrace")]
                    {
                        let outs = tr.rundigest(emu, at(&parts, 1), &mut frame)?;
                        reply(&format!("ok {}", outs.join(" ")));
                    }
                    #[cfg(not(feature = "biosdrvtrace"))]
                    reply("err build with --features biosdrvtrace");
                }
                "hash" => {
                    reply(&format!("ok {:016X}", fb_hash(&emu.ppu.framebuffer) as u64));
                }
                "frame" => {
                    reply(&format!("ok {}", frame));
                }
                "shot" => {
                    write_ppm(at(&parts, 1), &emu.ppu.framebuffer)?;
                    reply("ok");
                }
                "savedata" => {
                    let p = at(&parts, 1);
                    std::fs::write(p, &emu.storage.memory).map_err(|_| format!("cannot open: {}", p))?;
                    reply(&format!("ok {}", emu.storage.memory.len()));
                }
                "flush" => {
                    emu.write_save();
                    reply("ok");
                }
                "motion" => {
                    // motion GYRO TILTX TILTY: the frontend's motion inputs,
                    // held until the next motion command
                    emu.bus.gpio.gyro_z = parse_float(at(&parts, 1))?;
                    emu.bus.tilt_in_x = parse_float(at(&parts, 2))?;
                    emu.bus.tilt_in_y = parse_float(at(&parts, 3))?;
                    reply("ok");
                }
                "state_save" => {
                    let p = at(&parts, 1).to_string();
                    reply(if emu.save_state(&p, false) { "ok" } else { "err state_save failed" });
                }
                "state_load" => {
                    let p = at(&parts, 1).to_string();
                    reply(if emu.load_state(&p) { "ok" } else { "err state_load failed" });
                }
                "chmask" => {
                    // chmask N: output mutes, APU.channel_mask. Bits 0-3 PSG
                    // 1-4, 4 FIFO A, 5 FIFO B; a set bit plays.
                    let m = p_int(at(&parts, 1))?;
                    for ch in 0..=5 {
                        emu.apu.channel_mask[ch] = (m >> ch & 1) == 1;
                    }
                    reply("ok");
                }
                "apulog" => {
                    // apulog PATH | apulog off (biosdrvtrace feature)
                    #[cfg(feature = "biosdrvtrace")]
                    {
                        tr.apulog(at(&parts, 1))?;
                        reply("ok");
                    }
                    #[cfg(not(feature = "biosdrvtrace"))]
                    reply("err build with --features biosdrvtrace");
                }
                "swilog" => {
                    // swilog PATH | swilog off (biosdrvtrace feature): one line per
                    // SWI from code outside the BIOS (debug)
                    #[cfg(feature = "biosdrvtrace")]
                    {
                        tr.swilog(at(&parts, 1))?;
                        reply("ok");
                    }
                    #[cfg(not(feature = "biosdrvtrace"))]
                    reply("err build with --features biosdrvtrace");
                }
                "pcwatch" => {
                    // pcwatch on | pcwatch -> "COUNT FIRST_PC FIRST_FRAME"
                    #[cfg(feature = "biosdrvtrace")]
                    {
                        if parts.len() > 1 && parts[1] == "on" {
                            tr.pcwatch_on();
                            reply("ok");
                        } else {
                            reply(&tr.pcwatch_report());
                        }
                    }
                    #[cfg(not(feature = "biosdrvtrace"))]
                    reply("err build with --features biosdrvtrace");
                }
                "keyreads" => {
                    // keyreads on | keyreads -> "READS FRAMES LAST_FRAME" since the
                    // last report (biosdrvtrace feature)
                    #[cfg(feature = "biosdrvtrace")]
                    {
                        if parts.len() > 1 && parts[1] == "on" {
                            tr.keyreads_on();
                            reply("ok");
                        } else {
                            reply(&tr.keyreads_report());
                        }
                    }
                    #[cfg(not(feature = "biosdrvtrace"))]
                    reply("err build with --features biosdrvtrace");
                }
                "cpu" => {
                    // cpu -> "HALTED STOPPED PC"
                    reply(&format!(
                        "ok {} {} {:08X}",
                        emu.cpu.halted() as isize,
                        emu.cpu.stopped as isize,
                        emu.cpu.r[15] as u32
                    ));
                }
                "layers" => {
                    // debug visibility: bits 0-3 BG0-3, bit 4 OBJ
                    emu.ppu.debug_layer_mask = p_hex(at(&parts, 1))? as u8 as u16;
                    reply("ok");
                }
                "ppuio" => {
                    // the PPU's register latches, write-only ones included, in
                    // the second reference driver's order, hex
                    let p = &emu.ppu;
                    let mut s = format!("ok {:04X}", p.dispcnt.0 as u16);
                    for i in 0..=3 {
                        s.push_str(&format!(" {:04X}", p.bgcnt[i].0 as u16));
                    }
                    for i in 0..=3 {
                        s.push_str(&format!(" {:04X}", p.bghofs[i].0 as u16));
                    }
                    for i in 0..=3 {
                        s.push_str(&format!(" {:04X}", p.bgvofs[i].0 as u16));
                    }
                    for b in 0..=1 {
                        for i in 0..=3 {
                            s.push_str(&format!(" {:04X}", p.bgaff[b][i].0 as u16));
                        }
                    }
                    for b in 0..=1 {
                        for i in 0..=1 {
                            s.push_str(&format!(" {:08X}", p.bgref[b][i].0 as u32));
                        }
                    }
                    for r in [
                        p.win0h.0,
                        p.win1h.0,
                        p.win0v.0,
                        p.win1v.0,
                        p.winin.0,
                        p.winout.0,
                        p.mosaic.0,
                        p.bldcnt.0,
                        p.bldalpha.0,
                        p.bldy.0,
                    ] {
                        s.push_str(&format!(" {:04X}", r as u16));
                    }
                    reply(&s);
                }
                "peek" => {
                    // untimed: a timed bus read charges wait states to the CPU
                    let a = p_hex(at(&parts, 1))? as u32;
                    let n = p_int(at(&parts, 2))? as u32;
                    let mut s = String::new();
                    for k in 0u32..n {
                        s.push_str(&format!("{:02X}", emu.read_byte_internal(a + k) as u8));
                    }
                    reply(&format!("ok {}", s));
                }
                "trace" => {
                    // trace N PATH: N instruction steps, "PC CYCLES VCOUNT T/A
                    // ABS [R]" per step to PATH (debug) (N <= 0: append to
                    // PATH until -N frames have ended)
                    let want = p_int(at(&parts, 1))?;
                    let path = at(&parts, 2);
                    let file = if want <= 0 {
                        std::fs::OpenOptions::new().append(true).create(true).open(path)
                    } else {
                        std::fs::File::create(path)
                    };
                    let mut f = std::io::BufWriter::new(file.map_err(|_| format!("cannot open: {}", path))?);
                    let mut prev = emu.scheduler.cycles as i64 + emu.bus.cycles as i64;
                    let mut ends = 0;
                    let mut steps = 0;
                    while if want > 0 { steps < want } else { ends < -want } {
                        steps += 1;
                        let pc = emu.cpu.r[15];
                        let th = emu.cpu.cpsr.thumb();
                        let start = emu.rebased + prev;
                        // a step that only pays an HLE routine's parked
                        // remainder at the instruction after its SWI: R
                        let parked = emu.cpu.halt_resume_charge() != 0
                            && pc - (if th { 4u32 } else { 8u32 }) == emu.cpu.halt_resume_addr;
                        emu.tick();
                        let now = emu.scheduler.cycles as i64 + emu.bus.cycles as i64;
                        let _ = writeln!(
                            f,
                            "{:08X} {} {}{}{}{}",
                            pc as u32,
                            now - prev,
                            emu.ppu.vcount,
                            if th { " T " } else { " A " },
                            start,
                            if parked { " R" } else { "" }
                        );
                        prev = now;
                        if emu.ppu.frame != 0 {
                            let _ = emu.end_frame();
                            next_frame(&mut frame);
                            prev = emu.scheduler.cycles as i64 + emu.bus.cycles as i64;
                            emu.frame_start_cycles = emu.scheduler.cycles;
                            let _ = writeln!(f, "FRAME");
                            ends += 1;
                        }
                    }
                    let _ = f.flush();
                    reply("ok");
                }
                "pft" => {
                    reply("err build with -d:pftrace");
                }
                "runto" => {
                    // runto PC: step until r15 == PC (debug), then print r0-r15
                    let target = p_hex(at(&parts, 1))? as u32;
                    while emu.cpu.r[15] != target {
                        emu.tick();
                        if emu.ppu.frame != 0 {
                            let _ = emu.end_frame();
                            next_frame(&mut frame);
                            emu.frame_start_cycles = emu.scheduler.cycles;
                        }
                    }
                    let mut s: Vec<String> = Vec::new();
                    for k in 0..=15 {
                        s.push(format!("{:08X}", emu.cpu.r[k] as u32));
                    }
                    reply(&format!("ok {}", s.join(" ")));
                }
                "runwild" | "watchw" | "runpc" | "runpct" => {
                    // runwild FRAMES: step until the CPU executes where no code
                    // lives or FRAMES frames pass; watchw FRAMES ADDR: until
                    // the word at ADDR changes; runpc FRAMES LO HI: until the
                    // PC is in [LO, HI); runpct the same in Thumb state only.
                    let limit = frame + p_int(at(&parts, 1))?;
                    let watch = parts[0] == "watchw";
                    let ranged = parts[0] == "runpc" || parts[0] == "runpct";
                    let thumb_only = parts[0] == "runpct";
                    let lo = if ranged { p_hex(at(&parts, 2))? as u32 } else { 0u32 };
                    let hi = if ranged { p_hex(at(&parts, 3))? as u32 } else { 0u32 };
                    let waddr = if watch { p_hex(at(&parts, 2))? as u32 } else { 0u32 };
                    let wold = if watch { emu.read_word_internal(waddr) } else { 0u32 };
                    let mut ring: Vec<String> = vec![String::new(); 48];
                    let mut prev = 0u32;
                    let mut n: usize = 0;
                    let mut hit = false;
                    while frame < limit {
                        let pc = emu.cpu.r[15] - (if emu.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
                        let region = pc >> 24;
                        if ranged {
                            if pc >= lo && pc < hi && (emu.cpu.cpsr.thumb() || !thumb_only) {
                                hit = true;
                                break;
                            }
                        } else if watch {
                            if emu.read_word_internal(waddr) != wold {
                                hit = true;
                                break;
                            }
                        } else if (pc >= 0x4000u32 && region <= 0x01u32) || region == 0x04u32 || region >= 0x0Eu32 {
                            hit = true;
                            break;
                        }
                        if pc != prev + 2 && pc != prev + 4 {
                            // jumps only: from>to, T = Thumb, and the stack pointer
                            let rl = ring.len();
                            ring[n % rl] = format!(
                                "{:08X}>{:08X}{}@{:08X}",
                                prev as u32,
                                pc as u32,
                                if emu.cpu.cpsr.thumb() { "T" } else { "A" },
                                emu.cpu.r[13] as u32
                            );
                            n += 1;
                        }
                        prev = pc;
                        emu.tick();
                        if emu.ppu.frame != 0 {
                            let _ = emu.end_frame();
                            next_frame(&mut frame);
                            emu.frame_start_cycles = emu.scheduler.cycles;
                        }
                    }
                    let mut s: Vec<String> = Vec::new();
                    for k in n.saturating_sub(ring.len())..n {
                        s.push(ring[k % ring.len()].clone());
                    }
                    let mut regs: Vec<String> = Vec::new();
                    for k in 0..=15 {
                        regs.push(format!("{:08X}", emu.cpu.r[k] as u32));
                    }
                    reply(&format!(
                        "ok {} frame={} vcount={} {} | {}",
                        if hit { "hit" } else { "none" },
                        frame,
                        emu.ppu.vcount,
                        s.join(","),
                        regs.join(" ")
                    ));
                }
                "rtc_get" => {
                    // DATE_TIME register bytes and the status register, hex
                    let dt = rtc_xfer(emu, 0x65, &[], 7);
                    let st = rtc_xfer(emu, 0x63, &[], 1);
                    let mut h = String::new();
                    for b in &dt {
                        h.push_str(&format!("{:02X}", (*b as u64) as u8));
                    }
                    reply(&format!("ok {} {:02X}", h, st[0] as u8));
                }
                "rtc_set" => {
                    // rtc_set YYMMDDWWHHMMSS: a DATE_TIME write of those bytes
                    let arg = at(&parts, 1).as_bytes();
                    let mut b: Vec<u8> = Vec::new();
                    for k in 0..=6 {
                        if 2 * k + 1 >= arg.len() {
                            unhandled(
                                &format!("index {} not in 0 .. {}", (2 * k).max(arg.len()), arg.len() as isize - 1),
                                "IndexDefect",
                            );
                        }
                        let sub = String::from_utf8_lossy(&arg[2 * k..=2 * k + 1]).to_string();
                        b.push(p_hex(&sub)? as u8);
                    }
                    let _ = rtc_xfer(emu, 0x64, &b, 0);
                    reply("ok");
                }
                "quit" => {
                    #[cfg(feature = "biosdrvtrace")]
                    tr.close_apulog();
                    emu.write_save();
                    reply("ok");
                    gba_audio_dump_flush();
                    std::process::exit(0);
                }
                _ => {
                    reply([&b"err unknown command "[..], words[0]].concat());
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            reply(&format!("err {}", e.replace("\n", " ")));
        }
    }
    gba_audio_dump_flush();
}
