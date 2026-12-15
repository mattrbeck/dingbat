//! BIOS sound-driver probe harness: run a ROM headless on the HLE BIOS or on
//! a real BIOS image and record what the BIOS-resident MP2K driver does to
//! the machine, so the two can be diffed (tools/biosdrv/). The oracle is the
//! real BIOS executing inside dingbat; nothing here reads BIOS code. The BD_*
//! switches are described where main reads them.
//!
//! Build: cargo build --profile testrel --target-dir target/probes
//!          -p dingbat-tests --bin biosdrv_probe --features biosdrvtrace
//! Usage: biosdrv_probe <rom> <out_prefix> <frames> [bios.bin | hle]
//!
//! Outputs (<out_prefix>.*):
//!   io.txt     every I/O write outside the sound FIFOs to 0x060-0x0DF,
//!              0x100-0x10F and 0x200-0x20B (with BD_IOALL=1 to any I/O
//!              register): frame, absolute cycle, PC, DMA flag, address, byte
//!   fifoA.bin / fifoB.bin  every byte that reached FIFO A / B, in order
//!   fifo.txt   one line per FIFO word burst: frame, cycle, channel, 4 bytes
//!   marks.bin  at every byte write to 0x04000FF0 (a probe ROM's marker), and
//!              at every frame's end with BD_SNAPEVERY=1 (marker 0xFF):
//!              u32 marker, u32 frame, u64 cycle, then the snapshot regions
//!              (BD_SNAP="addr:len,addr:len", hex) back to back
//!   frames.txt one framebuffer hash per frame
//!   iwram.bin / ewram.bin  work RAM after the last frame
//!
//! The hooks are fns handed the machine; the locals they share live in the
//! thread-local `P`.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;
use std::cell::RefCell;
use std::fs::File;
use std::io::{BufWriter, Write};

/// The low n hex digits of x, upper case.
fn hexn(v: u64, n: usize) -> String {
    let s = format!("{:016X}", v);
    s[16 - n..].to_string()
}

/// The 64-bit frame hash frames.txt records: each u16 Wang-Yi mixed and
/// combined one-at-a-time, then finished.
fn nim_hash_u16(x: &[u16]) -> u64 {
    fn hi_xor_lo(a: u64, b: u64) -> u64 {
        let r = (a as u128) * (b as u128);
        ((r >> 64) as u64) ^ (r as u64)
    }
    fn wang_yi1(x: u64) -> u64 {
        const P0: u64 = 0xa0761d6478bd642f;
        const P1: u64 = 0xe7037ed1a0b428db;
        const P58: u64 = 0xeb44accab455d165 ^ 8;
        hi_xor_lo(hi_xor_lo(P0, x ^ P1), P58)
    }
    let mut h: u64 = 0;
    for &a in x {
        // combine
        let mut res = h.wrapping_add(wang_yi1(a as u64));
        res = res.wrapping_add(res << 10);
        res = res ^ (res >> 6);
        h = res;
    }
    // finish
    let mut res = h.wrapping_add(h << 3);
    res = res ^ (res >> 11);
    res = res.wrapping_add(res << 15);
    res
}

type Stream = BufWriter<File>;

fn stream(path: &str) -> Stream {
    BufWriter::new(File::create(path).unwrap_or_else(|e| panic!("{}: {}", path, e)))
}

#[derive(Default)]
struct Probe {
    frame: isize,
    word: [u8; 4],
    regions: Vec<(u32, isize)>,
    ioall: bool,
    mtall: bool,
    mrbios: bool,
    mrlo: u32,
    mrhi: u32,
    slall: bool,
    prev_pc: u32,
    io: Option<Stream>,
    fa: Option<Stream>,
    fb: Option<Stream>,
    ft: Option<Stream>,
    mk: Option<Stream>,
    mt: Option<Stream>,
    ir: Option<Stream>,
    mr: Option<Stream>,
    sl: Option<Stream>,
    cl: Option<Stream>,
}

thread_local! {
    static P: RefCell<Probe> = RefCell::new(Probe::default());
}

fn now(emu: &Gba) -> i64 {
    emu.rebased + emu.scheduler.cycles as i64 + emu.bus.cycles as i64
}

fn snapshot(emu: &mut Gba, m: u32) {
    let (frame, regions) = P.with(|p| {
        let p = p.borrow();
        (p.frame, p.regions.clone())
    });
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(&m.to_le_bytes());
    out.extend_from_slice(&(frame as u32).to_le_bytes());
    out.extend_from_slice(&now(emu).to_le_bytes());
    for (ad, ln) in regions {
        for i in 0..ln {
            out.push(emu.read_byte_internal(ad + i as u32));
        }
    }
    P.with(|p| p.borrow_mut().mk.as_mut().unwrap().write_all(&out).unwrap());
}

fn io_hook(emu: &mut Gba, address: u32, value: u8) {
    let a = address & 0xFFFFFFu32;
    if a >= 0xA0u32 && a <= 0xA7u32 {
        let t = now(emu);
        P.with(|p| {
            let p = &mut *p.borrow_mut();
            let ch = ((a - 0xA0) >> 2) as isize;
            if ch == 0 {
                p.fa.as_mut().unwrap().write_all(&[value]).unwrap();
            } else {
                p.fb.as_mut().unwrap().write_all(&[value]).unwrap();
            }
            p.word[(a & 3) as usize] = value;
            if (a & 3) == 3 {
                let line = format!(
                    "{} {} {} {:02X}{:02X}{:02X}{:02X}\n",
                    p.frame, t, ch, p.word[0], p.word[1], p.word[2], p.word[3]
                );
                p.ft.as_mut().unwrap().write_all(line.as_bytes()).unwrap();
            }
        });
    } else if (P.with(|p| p.borrow().ioall) && a != 0xFF0u32)
        || (a >= 0x60u32 && a <= 0xDFu32)
        || (a >= 0x100u32 && a <= 0x10Fu32)
        || (a >= 0x200u32 && a <= 0x20Bu32)
    {
        let line = format!(
            "{} {} pc={}{}{}={}\n",
            P.with(|p| p.borrow().frame),
            now(emu),
            hexn(emu.cpu.r[15] as u64, 8),
            if emu.bus.dma_active { " D " } else { " - " },
            hexn(a as u64, 3),
            hexn(value as u64, 2)
        );
        P.with(|p| p.borrow_mut().io.as_mut().unwrap().write_all(line.as_bytes()).unwrap());
    } else if a == 0xFF0u32 {
        snapshot(emu, value as u32);
    }
}

fn mem_hook(emu: &mut Gba, address: u32, width: isize, value: u32) {
    let mtall = P.with(|p| p.borrow().mtall);
    if (mtall || emu.cpu.r[15] < 0x4000u32) && !emu.bus.dma_active && (address >> 24) != 4 {
        let line = format!(
            "{} {} pc={} {}:{}={}\n",
            P.with(|p| p.borrow().frame),
            now(emu),
            hexn((emu.cpu.r[15] & 0xFFFFu32) as u64, 4),
            hexn(address as u64, 8),
            width,
            hexn(value as u64, (width * 2) as usize)
        );
        P.with(|p| p.borrow_mut().mt.as_mut().unwrap().write_all(line.as_bytes()).unwrap());
    }
}

fn io_read_hook(emu: &mut Gba, address: u32) {
    if emu.cpu.r[15] < 0x4000u32 && !emu.bus.dma_active {
        let line = format!(
            "{} {} pc={} {} vc={}\n",
            P.with(|p| p.borrow().frame),
            now(emu),
            hexn(emu.cpu.r[15] as u64, 4),
            hexn(address as u64, 8),
            emu.ppu.vcount
        );
        P.with(|p| p.borrow_mut().ir.as_mut().unwrap().write_all(line.as_bytes()).unwrap());
    }
}

fn read_hook(emu: &mut Gba, address: u32, width: isize) {
    let (mrlo, mrhi, mrbios, frame) = P.with(|p| {
        let p = p.borrow();
        (p.mrlo, p.mrhi, p.mrbios, p.frame)
    });
    let mut line: Option<String> = None;
    if mrhi != 0 {
        let pc = emu.cpu.r[15];
        if pc >= mrlo && pc < mrhi && !emu.bus.dma_active {
            line = Some(format!(
                "{} {} pc={} {}:{}\n",
                frame,
                now(emu),
                hexn(pc as u64, 8),
                hexn(address as u64, 8),
                width
            ));
        }
    } else if mrbios {
        if emu.cpu.r[15] >= 0x4000u32 && address < 0x4000u32 && !emu.bus.dma_active {
            line = Some(format!(
                "{} {} pc={} {}:{} latch={}\n",
                frame,
                now(emu),
                hexn(emu.cpu.r[15] as u64, 8),
                hexn(address as u64, 8),
                width,
                hexn(emu.bus.bios_latch as u64, 8)
            ));
        }
    } else if emu.cpu.r[15] < 0x4000u32 && !emu.bus.dma_active && (address >> 24) != 4 {
        line = Some(format!(
            "{} {} pc={} {}:{}\n",
            frame,
            now(emu),
            hexn(emu.cpu.r[15] as u64, 4),
            hexn(address as u64, 8),
            width
        ));
    }
    if let Some(l) = line {
        P.with(|p| p.borrow_mut().mr.as_mut().unwrap().write_all(l.as_bytes()).unwrap());
    }
}

fn swi_hook(emu: &mut Gba, n: u32) {
    let slall = P.with(|p| p.borrow().slall);
    if slall || (n >= 0x19u32 && n <= 0x2Au32) {
        let pc = emu.cpu.r[15] - (if emu.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
        let line = format!(
            "{} {} swi {} pc={} r0={} r1={} r2={} r3={} cpsr={} ime={}\n",
            P.with(|p| p.borrow().frame),
            now(emu),
            hexn(n as u64, 2),
            hexn(pc as u64, 8),
            hexn(emu.cpu.r[0] as u64, 8),
            hexn(emu.cpu.r[1] as u64, 8),
            hexn(emu.cpu.r[2] as u64, 8),
            hexn(emu.cpu.r[3] as u64, 8),
            hexn(emu.cpu.cpsr.0 as u64, 8),
            emu.interrupts.ime
        );
        P.with(|p| p.borrow_mut().sl.as_mut().unwrap().write_all(line.as_bytes()).unwrap());
    }
}

fn pc_hook(emu: &mut Gba, pc: u32) {
    let (prev_pc, frame) = P.with(|p| {
        let p = p.borrow();
        (p.prev_pc, p.frame)
    });
    let mut line: Option<String> = None;
    if pc < 0x4000u32 && prev_pc >= 0x4000u32 && pc >= 0x40u32 {
        line = Some(format!(
            "{} {} call {} from={} lr={} r0={} r1={} r2={} r3={}\n",
            frame,
            now(emu),
            hexn(pc as u64, 4),
            hexn(prev_pc as u64, 8),
            hexn(emu.cpu.r[14] as u64, 8),
            hexn(emu.cpu.r[0] as u64, 8),
            hexn(emu.cpu.r[1] as u64, 8),
            hexn(emu.cpu.r[2] as u64, 8),
            hexn(emu.cpu.r[3] as u64, 8)
        ));
    } else if pc >= 0x4000u32 && prev_pc < 0x4000u32 && prev_pc >= 0x40u32 {
        // back out of BIOS code (a return, or an IRQ handler's entry)
        line = Some(format!("{} {} exit {} from={}\n", frame, now(emu), hexn(pc as u64, 8), hexn(prev_pc as u64, 4)));
    }
    P.with(|p| {
        let p = &mut *p.borrow_mut();
        if let Some(l) = line {
            p.cl.as_mut().unwrap().write_all(l.as_bytes()).unwrap();
        }
        p.prev_pc = pc;
    });
}

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

fn parse_hex_int(s: &str) -> isize {
    let t = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    isize::from_str_radix(t, 16).expect("parseHexInt")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let param_count = args.len() - 1;
    if param_count < 3 {
        eprintln!("usage: biosdrv_probe <rom> <out_prefix> <frames> [bios.bin|hle]");
        std::process::exit(1);
    }
    let rom_path = &args[1];
    let prefix = &args[2];
    let frames: isize = args[3].parse().expect("frames");
    let bios = if param_count >= 4 && args[4] != "hle" { args[4].clone() } else { String::new() };
    let mut emu = new_gba(&bios, rom_path, false, bios == "", false).expect("new_gba");
    emu.test_output = Some(Box::new(TestOutput::default()));
    emu.post_init().expect("post_init");
    emu.mp2k_hle = false;
    // BD_NOWAITLOOP=1: no idle-loop fast-forward (it snaps the scheduler)
    if env("BD_NOWAITLOOP") == "1" {
        emu.cpu.attempt_waitloop_detection = false;
    }
    // No saves: a fresh chip (erased, as with no .sav), and nothing written
    // back, so a symlinked library ROM runs the same way every time
    for i in 0..emu.storage.memory.len() {
        emu.storage.memory[i] = 0xFF;
    }
    emu.storage.save_path = String::new();
    let mut regions: Vec<(u32, isize)> = Vec::new();
    for part in env("BD_SNAP").split(',') {
        if part.len() == 0 {
            continue;
        }
        let kv: Vec<&str> = part.split(':').collect();
        regions.push((parse_hex_int(kv[0]) as u32, parse_hex_int(kv[1])));
    }
    P.with(|p| {
        let p = &mut *p.borrow_mut();
        p.regions = regions;
        p.io = Some(stream(&format!("{}.io.txt", prefix)));
        p.fa = Some(stream(&format!("{}.fifoA.bin", prefix)));
        p.fb = Some(stream(&format!("{}.fifoB.bin", prefix)));
        p.ft = Some(stream(&format!("{}.fifo.txt", prefix)));
        p.mk = Some(stream(&format!("{}.marks.bin", prefix)));
        // BD_IOALL=1: io.txt logs every I/O write (FIFO data and the marker aside)
        p.ioall = env("BD_IOALL") == "1";
    });
    // BD_SNAPEVERY=1: also snapshot (marker 0xFF) at the end of every frame
    let snapevery = env("BD_SNAPEVERY") == "1";
    BD_IO_HOOK.with(|c| c.set(Some(io_hook)));
    // BD_MEMTRACE=1: every store the BIOS makes (PC below 0x4000), DMA excluded;
    // BD_MEMTRACE=all: every CPU store
    let mtall = env("BD_MEMTRACE") == "all";
    let mt = env("BD_MEMTRACE").len() > 0;
    P.with(|p| {
        let p = &mut *p.borrow_mut();
        p.mtall = mtall;
        if mt {
            p.mt = Some(stream(&format!("{}.mem.txt", prefix)));
        }
    });
    if mt {
        BD_MEM_HOOK.with(|c| c.set(Some(mem_hook)));
    }
    // BD_IOREAD=1: every I/O read the BIOS makes
    let ir = env("BD_IOREAD") == "1";
    if ir {
        P.with(|p| p.borrow_mut().ir = Some(stream(&format!("{}.ioread.txt", prefix))));
        BD_IO_READ_HOOK.with(|c| c.set(Some(io_read_hook)));
    }
    // BD_MEMREAD=1: every data read the BIOS makes outside I/O
    // BD_MEMREAD=bios: every read of the BIOS region from outside it (the
    // open-bus latch a game sees) with the value read
    let mr = env("BD_MEMREAD").len() > 0;
    let mrbios = env("BD_MEMREAD") == "bios";
    // BD_MEMREAD=range:LO:HI (hex): every read by code between LO and HI
    let mut mrlo = 0u32;
    let mut mrhi = 0u32;
    if env("BD_MEMREAD").starts_with("range:") {
        let v = env("BD_MEMREAD");
        let parts: Vec<&str> = v.split(':').collect();
        mrlo = parse_hex_int(parts[1]) as u32;
        mrhi = parse_hex_int(parts[2]) as u32;
    }
    P.with(|p| {
        let p = &mut *p.borrow_mut();
        if mr {
            p.mr = Some(stream(&format!("{}.memread.txt", prefix)));
        }
        p.mrbios = mrbios;
        p.mrlo = mrlo;
        p.mrhi = mrhi;
    });
    if mr {
        BD_READ_HOOK.with(|c| c.set(Some(read_hook)));
    }
    // BD_SWILOG=1: every SWI with its caller PC and r0-r3 (driver SWIs and the
    // BIOS-region traps only unless BD_SWILOG=all)
    let sl = env("BD_SWILOG").len() > 0;
    let slall = env("BD_SWILOG") == "all";
    P.with(|p| {
        let p = &mut *p.borrow_mut();
        if sl {
            p.sl = Some(stream(&format!("{}.swi.txt", prefix)));
        }
        p.slall = slall;
    });
    if sl {
        BD_SWI_HOOK.with(|c| c.set(Some(swi_hook)));
    }
    // BD_CALLS=1: every entry into BIOS code from outside it other than a SWI
    // or IRQ vector (a call through a BIOS function pointer): target, lr, r0-r3
    let cl = env("BD_CALLS") == "1";
    if cl {
        P.with(|p| {
            let p = &mut *p.borrow_mut();
            p.cl = Some(stream(&format!("{}.calls.txt", prefix)));
            p.prev_pc = 0x08000000u32;
        });
        BD_PC_HOOK.with(|c| c.set(Some(pc_hook)));
    }
    let mut fr = stream(&format!("{}.frames.txt", prefix));
    for f in 0..frames {
        P.with(|p| p.borrow_mut().frame = f);
        emu.step_frame();
        writeln!(fr, "{} {}", f, hexn(nim_hash_u16(&emu.ppu.framebuffer), 16)).unwrap();
        if snapevery {
            snapshot(&mut emu, 0xFF);
        }
    }
    BD_IO_HOOK.with(|c| c.set(None));
    BD_MEM_HOOK.with(|c| c.set(None));
    BD_IO_READ_HOOK.with(|c| c.set(None));
    BD_SWI_HOOK.with(|c| c.set(None));
    BD_PC_HOOK.with(|c| c.set(None));
    BD_READ_HOOK.with(|c| c.set(None));
    // close every stream
    P.with(|p| *p.borrow_mut() = Probe::default());
    fr.flush().unwrap();
    drop(fr);
    let mut iw = vec![0u8; 0x8000];
    for i in 0..iw.len() {
        iw[i] = emu.read_byte_internal(0x03000000u32 + i as u32);
    }
    std::fs::write(format!("{}.iwram.bin", prefix), &iw).unwrap();
    let mut ew = vec![0u8; 0x40000];
    for i in 0..ew.len() {
        ew[i] = emu.read_byte_internal(0x02000000u32 + i as u32);
    }
    std::fs::write(format!("{}.ewram.bin", prefix), &ew).unwrap();
}
