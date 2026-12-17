//! dingbat_driver's biosdrvtrace commands (apulog, swilog, pcwatch,
//! keyreads, rundigest). The core's hooks are fn pointers, so their captured
//! variables are thread_locals.

use dingbat_core::gba::*;
use dingbat_tools::cli::*;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::Write;

thread_local! {
    static FRAME: Cell<isize> = const { Cell::new(0) };
    // unbuffered (a thread_local is not dropped at exit), one write per line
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
    static KEY_READS: Cell<isize> = const { Cell::new(0) };
    static KEY_FRAMES: Cell<isize> = const { Cell::new(0) };
    static KEY_LAST: Cell<isize> = const { Cell::new(-1) };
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
                "{} {} {:08X} {:02X}",
                FRAME.with(|c| c.get()),
                now - emu.frame_start_cycles as i64,
                (0x04000000u32 | a) as u32,
                value as u8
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

/// keyreads: CPU reads of KEYINPUT, and the frames they fell in
fn key_read(_emu: &mut Gba, address: u32) {
    if address & 0xFFFFFEu32 == 0x130u32 {
        let f = FRAME.with(|c| c.get());
        KEY_READS.with(|c| c.set(c.get() + 1));
        if KEY_LAST.with(|c| c.get()) != f {
            KEY_LAST.with(|c| c.set(f));
            KEY_FRAMES.with(|c| c.set(c.get() + 1));
        }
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
            regs.push_str(&format!(" {:08X}", emu.cpu.r[k] as u32));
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
                "{} {:02X} {:08X} {} {}{}",
                FRAME.with(|c| c.get()),
                NUM.with(|c| c.get()) as u8,
                ret as u32,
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
        // parsed after the hook goes in: a bad count leaves it in
        let n = parse_int(arg)? as isize;
        let mut outs: Vec<String> = Vec::new();
        for _ in 1..=n {
            CNT.with(|c| c.set(0));
            PH.with(|c| c.set(0xcbf29ce484222325u64));
            TH.with(|c| c.set(PH.with(|c| c.get())));
            emu.step_frame();
            super::next_frame(frame);
            outs.push(format!(
                "{:016X}:{}:{:016X}:{:016X}",
                super::fb_hash(&emu.ppu.framebuffer) as u64,
                CNT.with(|c| c.get()),
                PH.with(|c| c.get()) as u64,
                TH.with(|c| c.get()) as u64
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
            "ok {} {:08X} {}",
            WILD_COUNT.with(|c| c.get()),
            WILD_FIRST.with(|c| c.get()) as u32,
            WILD_FRAME.with(|c| c.get())
        )
    }

    pub fn keyreads_on(&self) {
        BD_IO_READ_HOOK.with(|c| c.set(Some(key_read)));
    }

    /// "ok READS FRAMES LAST_FRAME" since the last report: reads of
    /// KEYINPUT, frames with at least one, the last such frame (-1: none yet)
    pub fn keyreads_report(&self) -> String {
        let out = format!(
            "ok {} {} {}",
            KEY_READS.with(|c| c.get()),
            KEY_FRAMES.with(|c| c.get()),
            KEY_LAST.with(|c| c.get())
        );
        KEY_READS.with(|c| c.set(0));
        KEY_FRAMES.with(|c| c.set(0));
        out
    }

    pub fn close_apulog(&self) {
        APULOG.with_borrow_mut(|f| *f = None);
    }
}
