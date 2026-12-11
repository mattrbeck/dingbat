//! dingbat_driver's -d:biosdrvtrace commands (apulog, swilog, pcwatch,
//! rundigest). PORT: the core's hooks are fn pointers, so the closures'
//! captured variables are thread_locals here.

use dingbat_core::gba::*;
use dingbat_tools::nimstd::*;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::Write;

thread_local! {
    static FRAME: Cell<isize> = const { Cell::new(0) };
    // PORT: unbuffered (a Nim File is flushed at exit; a Rust thread_local
    // is not dropped at exit), one write per line
    static APULOG: RefCell<Option<File>> = const { RefCell::new(None) };
    static SWILOG: RefCell<Option<File>> = const { RefCell::new(None) };
    static WILD_COUNT: Cell<isize> = const { Cell::new(0) };
    static WILD_FIRST: Cell<u32> = const { Cell::new(0) };
    static WILD_FRAME: Cell<isize> = const { Cell::new(-1) };
    static CNT: Cell<isize> = const { Cell::new(0) };
    static PH: Cell<u64> = const { Cell::new(0) };
    static TH: Cell<u64> = const { Cell::new(0) };
    static RET: Cell<u32> = const { Cell::new(0) };
    static T0: Cell<i64> = const { Cell::new(0) };
    static NUM: Cell<u32> = const { Cell::new(0) };
    static REGS: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn set_frame(f: isize) {
    FRAME.with(|c| c.set(f));
}

fn write_line(log: &'static std::thread::LocalKey<RefCell<Option<File>>>, s: String) {
    log.with_borrow_mut(|f| {
        if let Some(f) = f {
            let _ = f.write_all(format!("{}\n", s).as_bytes());
        }
    });
}

fn open_log(path: &str) -> Result<File, String> {
    File::create(path).map_err(|_| format!("cannot open: {}", path))
}

/// apulog: every byte the CPU or DMA writes to the sound registers
/// 0x04000060-0x0400008F, one line each: FRAME CYCLE_IN_FRAME ADDR VALUE
fn log_io(emu: &mut Gba, address: u32, value: u8) {
    let a = address & 0xFFFFFFu32;
    if APULOG.with_borrow(|f| f.is_some()) && a >= 0x60u32 && a <= 0x8Fu32 {
        let now = emu.scheduler.cycles as i64 + emu.bus.cycles as i64;
        write_line(
            &APULOG,
            format!(
                "{} {} {} {}",
                FRAME.with(|c| c.get()),
                now - emu.frame_start_cycles as i64,
                to_hex((0x04000000u32 | a) as u64, 8),
                to_hex(value as u64, 2)
            ),
        );
    }
}

/// pcwatch: instructions executed where no game keeps code
fn watch_pc(_emu: &mut Gba, pc: u32) {
    let region = pc >> 24;
    if (pc >= 0x4000u32 && region <= 0x01u32) || region == 0x04u32 || region >= 0x0Eu32 {
        if WILD_COUNT.with(|c| c.get()) == 0 {
            WILD_FIRST.with(|c| c.set(pc));
            WILD_FRAME.with(|c| c.set(FRAME.with(|c| c.get())));
        }
        WILD_COUNT.with(|c| c.set(c.get() + 1));
    }
}

fn digest_pc(emu: &mut Gba, pc: u32) {
    if pc >= 0x4000u32 {
        CNT.with(|c| c.set(c.get() + 1));
        PH.with(|c| c.set((c.get() ^ pc as u64).wrapping_mul(0x100000001b3u64)));
        let t = emu.scheduler.cycles as i64 + emu.bus.cycles as i64 - emu.frame_start_cycles as i64;
        TH.with(|c| c.set((c.get() ^ ((pc as u64) << 24) ^ t as u64).wrapping_mul(0x100000001b3u64)));
    }
}

fn absnow(emu: &Gba) -> i64 {
    emu.rebased + emu.scheduler.cycles as i64 + emu.bus.cycles as i64
}

fn swilog_swi(emu: &mut Gba, n: u32) {
    let th = emu.cpu.cpsr.thumb();
    let pc = emu.cpu.r[15].wrapping_sub(if th { 4u32 } else { 8u32 });
    if pc >= 0x4000u32 && RET.with(|c| c.get()) == 0 {
        RET.with(|c| c.set(pc.wrapping_add(if th { 2u32 } else { 4u32 })));
        T0.with(|c| c.set(absnow(emu)));
        NUM.with(|c| c.set(n));
        let mut regs = String::new();
        for k in 0..=3 {
            regs.push_str(&format!(" {}", to_hex(emu.cpu.r[k] as u64, 8)));
        }
        REGS.with_borrow_mut(|r| *r = regs);
    }
}

fn swilog_pc(emu: &mut Gba, pc: u32) {
    let ret = RET.with(|c| c.get());
    if ret != 0 && pc == ret {
        let t0 = T0.with(|c| c.get());
        write_line(
            &SWILOG,
            format!(
                "{} {} {} {} {}{}",
                FRAME.with(|c| c.get()),
                to_hex(NUM.with(|c| c.get()) as u64, 2),
                to_hex(ret as u64, 8),
                t0,
                absnow(emu) - t0,
                REGS.with_borrow(|r| r.clone())
            ),
        );
        RET.with(|c| c.set(0));
    }
}

pub struct Trace;

impl Trace {
    pub fn new() -> Trace {
        BD_IO_HOOK.with(|c| c.set(Some(log_io)));
        Trace
    }

    /// rundigest N: per frame FBHASH:COUNT:PCHASH:TIMEHASH
    pub fn rundigest(&self, emu: &mut Gba, arg: &str, frame: &mut isize) -> Result<Vec<String>, String> {
        BD_PC_HOOK.with(|c| c.set(Some(digest_pc)));
        // parsed after the hook goes in: a bad count leaves it in, as Nim's does
        let n = try_parse_int(arg)? as isize;
        let mut outs: Vec<String> = Vec::new();
        for _ in 1..=n {
            CNT.with(|c| c.set(0));
            PH.with(|c| c.set(0xcbf29ce484222325u64));
            TH.with(|c| c.set(PH.with(|c| c.get())));
            emu.step_frame();
            super::next_frame(frame);
            outs.push(format!(
                "{}:{}:{}:{}",
                to_hex(super::fb_hash(&emu.ppu.framebuffer), 16),
                CNT.with(|c| c.get()),
                to_hex(PH.with(|c| c.get()), 16),
                to_hex(TH.with(|c| c.get()), 16)
            ));
        }
        BD_PC_HOOK.with(|c| c.set(None));
        Ok(outs)
    }

    /// apulog PATH | apulog off
    pub fn apulog(&self, path: &str) -> Result<(), String> {
        APULOG.with_borrow_mut(|f| *f = None);
        if path != "off" {
            let f = open_log(path)?;
            APULOG.with_borrow_mut(|a| *a = Some(f));
        }
        Ok(())
    }

    /// swilog PATH | swilog off: FRAME NUM RETURN_ADDR ABS_START CYCLES R0-R3
    pub fn swilog(&self, path: &str) -> Result<(), String> {
        SWILOG.with_borrow_mut(|f| *f = None);
        BD_SWI_HOOK.with(|c| c.set(None));
        BD_PC_HOOK.with(|c| c.set(None));
        if path != "off" {
            let f = open_log(path)?;
            SWILOG.with_borrow_mut(|a| *a = Some(f));
            RET.with(|c| c.set(0));
            T0.with(|c| c.set(0));
            NUM.with(|c| c.set(0));
            REGS.with_borrow_mut(|r| r.clear());
            BD_SWI_HOOK.with(|c| c.set(Some(swilog_swi)));
            BD_PC_HOOK.with(|c| c.set(Some(swilog_pc)));
        }
        Ok(())
    }

    pub fn pcwatch_on(&self) {
        BD_PC_HOOK.with(|c| c.set(Some(watch_pc)));
    }

    /// "ok COUNT FIRST_PC FIRST_FRAME"
    pub fn pcwatch_report(&self) -> String {
        format!(
            "ok {} {} {}",
            WILD_COUNT.with(|c| c.get()),
            to_hex(WILD_FIRST.with(|c| c.get()) as u64, 8),
            WILD_FRAME.with(|c| c.get())
        )
    }

    pub fn close_apulog(&self) {
        APULOG.with_borrow_mut(|f| *f = None);
    }
}
