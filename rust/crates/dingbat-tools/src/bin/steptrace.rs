//! Port of tools/biosdrv/steptrace.nim: step trace of a biosdrv probe ROM,
//! every instruction executed inside the probe's bracketed calls (marker
//! 0xF0 to 0xF1), with its cycles, its bus accesses and DMA bursts. The
//! output stays local: it names BIOS addresses.
//!
//! Build: cargo build --profile testrel -p dingbat-tools --features biosdrvtrace --bin steptrace
//! Usage: steptrace <rom> <out.txt> <frames> [bios.bin | hle] [first_call] [ncalls]
//!   (BD_ALLSTEPS=1, BD_SWIWIN=1, BD_IRQREGS=1, BD_WATCHREG=N: as the Nim)
//!
//! PORT: the core's hooks are fn pointers, so the closures' captured
//! variables are thread_locals here.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::test_output::TestOutput;
use dingbat_core::gba::*;
use dingbat_tools::nimstd::*;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{BufWriter, Write};

thread_local! {
    static F: RefCell<Option<BufWriter<File>>> = const { RefCell::new(None) };
    static INWIN: Cell<bool> = const { Cell::new(false) };
    static CALL: Cell<isize> = const { Cell::new(-1) };
    static ACC: RefCell<String> = const { RefCell::new(String::new()) };
    static STEP_T0: Cell<i64> = const { Cell::new(0) };
    static FIRST_CALL: Cell<isize> = const { Cell::new(0) };
    static NCALLS: Cell<isize> = const { Cell::new(0) };
    static SWIWIN: Cell<bool> = const { Cell::new(false) };
    static SWI_RET: Cell<u32> = const { Cell::new(0) };
}

fn write_line(s: &str) {
    F.with_borrow_mut(|f| {
        let f = f.as_mut().unwrap();
        let _ = f.write_all(s.as_bytes());
        let _ = f.write_all(b"\n");
    });
}

fn now(emu: &Gba) -> i64 {
    emu.rebased + emu.scheduler.cycles as i64 + emu.bus.cycles as i64
}

fn logging() -> bool {
    let call = CALL.with(|c| c.get());
    let first_call = FIRST_CALL.with(|c| c.get());
    INWIN.with(|c| c.get()) && call >= first_call && call < first_call + NCALLS.with(|c| c.get())
}

fn acc_add(s: String) {
    ACC.with_borrow_mut(|a| a.push_str(&s));
}

fn swi_hook(emu: &mut Gba, n: u32) {
    let th = emu.cpu.cpsr.thumb();
    let pc = emu.cpu.r[15].wrapping_sub(if th { 4u32 } else { 8u32 });
    if pc >= 0x4000u32 && !INWIN.with(|c| c.get()) {
        CALL.with(|c| c.set(c.get() + 1));
        INWIN.with(|c| c.set(true));
        SWI_RET.with(|c| c.set(pc.wrapping_add(if th { 2u32 } else { 4u32 })));
        if logging() {
            write_line(&format!(
                "CALL {} t={} swi {} r0={} r1={} r2={} r3={}",
                CALL.with(|c| c.get()),
                now(emu),
                to_hex(n as u64, 2),
                to_hex(emu.cpu.r[0] as u64, 8),
                to_hex(emu.cpu.r[1] as u64, 8),
                to_hex(emu.cpu.r[2] as u64, 8),
                to_hex(emu.cpu.r[3] as u64, 8)
            ));
        }
    }
}

fn io_hook(emu: &mut Gba, address: u32, value: u8) {
    let a = address & 0xFFFFFFu32;
    if SWIWIN.with(|c| c.get()) && a == 0xFF0u32 {
    } else if a == 0xFF0u32 {
        if value == 0xF0 {
            CALL.with(|c| c.set(c.get() + 1));
            INWIN.with(|c| c.set(true));
            if logging() {
                write_line(&format!("CALL {} t={}", CALL.with(|c| c.get()), now(emu)));
            }
        } else if value == 0xF1 {
            if logging() {
                write_line(&format!("END {} t={}", CALL.with(|c| c.get()), now(emu)));
            }
            INWIN.with(|c| c.set(false));
        }
    } else if logging() && !emu.bus.dma_active {
        acc_add(format!(
            " IO{}={}@{}",
            to_hex(a as u64, 3),
            to_hex(value as u64, 2),
            now(emu) - STEP_T0.with(|c| c.get())
        ));
    }
}

fn read_hook(emu: &mut Gba, address: u32, width: isize) {
    if logging() && (address >> 24) != 0 {
        acc_add(format!(
            "{}{}:{}@{}",
            if emu.bus.dma_active { " dR" } else { " R" },
            width,
            to_hex(address as u64, 8),
            now(emu) - STEP_T0.with(|c| c.get())
        ));
    }
}

fn mem_hook(emu: &mut Gba, address: u32, width: isize, value: u32) {
    if logging() {
        acc_add(format!(
            "{}{}:{}={}@{}",
            if emu.bus.dma_active { " dW" } else { " W" },
            width,
            to_hex(address as u64, 8),
            to_hex(value as u64, (width * 2) as usize),
            now(emu) - STEP_T0.with(|c| c.get())
        ));
    }
}

/// os `paramStr`: IndexDefect past the last argument
fn param_str(i: usize) -> String {
    let p: Vec<String> = std::env::args().collect();
    if i >= p.len() {
        unhandled(&format!("index {} not in 0 .. {}", i, p.len() as isize - 1), "IndexDefect");
    }
    p[i].clone()
}

fn main() {
    dingbat_tools::nimstd::install_local_zone_offset();
    let param_count = std::env::args().count() - 1;
    let rom_path = param_str(1);
    let outp = param_str(2);
    let frames = parse_int(&param_str(3));
    let bios = if param_count >= 4 && param_str(4) != "hle" { param_str(4) } else { String::new() };
    let first_call = if param_count >= 5 { parse_int(&param_str(5)) } else { 0 };
    let ncalls = if param_count >= 6 { parse_int(&param_str(6)) } else { 1_000_000 };
    let allsteps = get_env("BD_ALLSTEPS") == "1";
    let swiwin = get_env("BD_SWIWIN") == "1";
    let irqregs = get_env("BD_IRQREGS") == "1";
    let watchreg = if get_env("BD_WATCHREG").len() > 0 { parse_int(&get_env("BD_WATCHREG")) } else { -1 };
    let mut emu = or_die(new_gba(&bios, &rom_path, false, bios == "", false));
    emu.test_output = Some(Box::new(TestOutput::default()));
    or_die(emu.post_init());
    emu.mp2k_hle = false;
    emu.cpu.attempt_waitloop_detection = false;
    for i in 0..emu.storage.memory.len() {
        emu.storage.memory[i] = 0xFF;
    }
    emu.storage.save_path = String::new();
    let f = match File::create(&outp) {
        Ok(f) => f,
        Err(_) => unhandled(&format!("cannot open: {}", outp), "IOError"),
    };
    F.with_borrow_mut(|s| *s = Some(BufWriter::new(f)));
    FIRST_CALL.with(|c| c.set(first_call));
    NCALLS.with(|c| c.set(ncalls));
    SWIWIN.with(|c| c.set(swiwin));
    if swiwin {
        BD_SWI_HOOK.with(|c| c.set(Some(swi_hook)));
    }
    BD_IO_HOOK.with(|c| c.set(Some(io_hook)));
    BD_READ_HOOK.with(|c| c.set(Some(read_hook)));
    BD_MEM_HOOK.with(|c| c.set(Some(mem_hook)));
    let emu = &mut *emu;
    let mut frame = 0;
    while frame < frames {
        let pc = emu.cpu.r[15].wrapping_sub(if emu.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
        let th = emu.cpu.cpsr.thumb();
        STEP_T0.with(|c| c.set(now(emu)));
        ACC.with_borrow_mut(|a| a.clear());
        let was = logging();
        let mode0 = emu.cpu.cpsr.mode();
        let w0 = if watchreg >= 0 { emu.cpu.r[watchreg as usize] } else { 0u32 };
        emu.tick();
        if was && watchreg >= 0 && emu.cpu.r[watchreg as usize] != w0 {
            write_line(&format!(
                "REG r{} {} -> {} at {} mode {}",
                watchreg,
                to_hex(w0 as u64, 8),
                to_hex(emu.cpu.r[watchreg as usize] as u64, 8),
                to_hex(pc as u64, 8),
                to_hex(emu.cpu.cpsr.mode() as u64, 2)
            ));
        }
        if was && irqregs && emu.cpu.cpsr.mode() != mode0 && emu.cpu.cpsr.mode() == CpuMode::IRQ.0 as u32 {
            // an interrupt taken in this step: the registers it found
            let mut s = "IRQREGS".to_string();
            for k in 0..=12 {
                s.push_str(&format!(" {}", to_hex(emu.cpu.r[k] as u64, 8)));
            }
            s.push_str(&format!(
                " {} {}",
                to_hex(emu.cpu.reg_banks[0][5] as u64, 8),
                to_hex(emu.cpu.reg_banks[0][6] as u64, 8)
            ));
            write_line(&s);
        }
        let t1 = now(emu);
        let step_t0 = STEP_T0.with(|c| c.get());
        let acc = ACC.with_borrow(|a| a.clone());
        if was && (allsteps || pc < 0x4000u32 || acc.len() > 0) {
            write_line(&format!(
                "{}{}{} t={}{}",
                to_hex(pc as u64, 8),
                if th { " T " } else { " A " },
                t1 - step_t0,
                step_t0,
                acc
            ));
        }
        if swiwin
            && INWIN.with(|c| c.get())
            && emu.cpu.r[15].wrapping_sub(if emu.cpu.cpsr.thumb() { 4u32 } else { 8u32 }) == SWI_RET.with(|c| c.get())
        {
            if was {
                write_line(&format!("END {} t={}", CALL.with(|c| c.get()), now(emu)));
            }
            INWIN.with(|c| c.set(false));
        }
        if emu.ppu.frame != 0 {
            let _ = emu.end_frame();
            frame += 1;
            emu.frame_start_cycles = emu.scheduler.cycles;
        }
    }
    F.with_borrow_mut(|s| {
        if let Some(mut w) = s.take() {
            let _ = w.flush();
        }
    });
}
