//! SingleStepTests/sm83 against dingbat's SM83 (singlestep_test drives it).
//! Each vector is one instruction from a register and RAM state, with the
//! final state and the bus as it stood on each M-cycle: `r-m` a read, `-wm` a
//! write, `---` no memory request.
//!
//! The CPU runs in a real GB built from a blank ROM-only cart, so it is
//! dingbat's own `tick` (fetch, execute, the instruction's padding M-cycles,
//! the interrupt check) that runs. Only the bus is replaced (feature
//! `cpu_testbus`: mem_read/mem_write still tick their M-cycle and then hand
//! the access to the flat 64 KB array here, gb.rs `GB_TESTBUS_READ`). The
//! interrupt controller is the real one with IE = 0, so nothing is
//! dispatched; the vectors do not test dispatch.
//!
//! Scored per case:
//! - state: A F B C D E H L SP PC, IME, and a pending EI (the vectors' `ei`
//!   key; dingbat books EI's delayed IME as an EventType::Ime event), and
//!   every RAM byte the vector lists.
//! - bus: the M-cycle sequence. Each M-cycle is a read, a write or neither;
//!   reads and writes compare address and data. A `---` cycle's address is
//!   not compared: dingbat does not drive an address on internal M-cycles
//!   (the OAM bug's IDU address is modelled apart, oam_bug_if).
//!
//! The hooks get the machine as their `gb` parameter (gb.rs).

use dingbat_core::gb::*;
use dingbat_util::json::Json;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Default)]
struct Access {
    m: isize, // M-cycle index within the instruction
    write: bool,
    address: isize,
    value: u8,
}

#[derive(Clone, Default)]
pub struct CaseResult {
    pub state_ok: bool,
    pub bus_ok: bool,
    pub why: String, // what differed, first difference per check
}

thread_local! {
    static mem: RefCell<Vec<u8>> = RefCell::new(vec![0u8; 0x10000]);
    static accesses: RefCell<Vec<Access>> = const { RefCell::new(Vec::new()) };
    static t0: Cell<CycleCount> = const { Cell::new(0) };
}

fn mcycle_now(gb: &mut Gb) -> isize {
    // The hooks run after their M-cycle has ticked.
    ((gb.scheduler.cycles - t0.get()) / 4) as isize - 1
}

fn tb_read(gb: &mut Gb, address: u16) -> u8 {
    let address = address as isize;
    let result = mem.with_borrow(|m| m[(address & 0xFFFF) as usize]);
    let a = Access { m: mcycle_now(gb), write: false, address: address & 0xFFFF, value: result };
    accesses.with_borrow_mut(|v| v.push(a));
    result
}

fn tb_write(gb: &mut Gb, address: u16, value: u8) {
    let address = address as isize;
    mem.with_borrow_mut(|m| m[(address & 0xFFFF) as usize] = value);
    let a = Access { m: mcycle_now(gb), write: true, address: address & 0xFFFF, value };
    accesses.with_borrow_mut(|v| v.push(a));
}

fn blank_rom(dir: &str) -> String {
    // A 32 KB ROM-only DMG cart: the GB the CPU runs in needs a cartridge.
    let result = std::path::Path::new(dir).join("singlestep-blank.gb").to_string_lossy().into_owned();
    if !std::path::Path::new(&result).is_file() {
        let rom = vec![0u8; 0x8000];
        std::fs::write(&result, rom).unwrap_or_else(|e| die(&e.to_string()));
    }
    result
}

fn die(msg: &str) -> ! {
    // The message, exit 1.
    eprintln!("Error: unhandled exception: {}", msg);
    std::process::exit(1)
}

pub fn new_test_gb(scratch: &str) -> Box<Gb> {
    GB_TESTBUS_READ.with(|h| h.set(Some(tb_read)));
    GB_TESTBUS_WRITE.with(|h| h.set(Some(tb_write)));
    let mut result = new_gb("", &blank_rom(scratch), true, false, false, false).unwrap_or_else(|e| die(&e.to_string()));
    result.test_output = Some(Box::new(TestOutput::default()));
    result.post_init();
    result
}

fn reg(j: &Json, k: &str) -> isize {
    j[k].get_int()
}

pub fn run_case(gb: &mut Gb, t: &Json) -> CaseResult {
    let mut result = CaseResult::default();
    let ini = &t["initial"];
    let fin = &t["final"];
    for cell in ini["ram"].items() {
        mem.with_borrow_mut(|m| m[cell[0].get_int() as usize] = cell[1].get_int() as u8);
    }
    // A fresh CPU: whatever the last case left (HALT, STOP, a lockup, a
    // pending EI, an idle-loop edge) must not leak into this one.
    gb.cpu.halted = false;
    gb.cpu.locked = false;
    gb.cpu.stopped = false;
    gb.cpu.halt_bug = false;
    gb.cpu.cached_hl = -1;
    gb.cpu.wl_edge = false;
    gb.scheduler.clear(EventType::Ime);
    gb.cpu.af = (reg(ini, "a") << 8 | reg(ini, "f")) as u16;
    gb.cpu.bc = (reg(ini, "b") << 8 | reg(ini, "c")) as u16;
    gb.cpu.de = (reg(ini, "d") << 8 | reg(ini, "e")) as u16;
    gb.cpu.hl = (reg(ini, "h") << 8 | reg(ini, "l")) as u16;
    gb.cpu.sp = reg(ini, "sp") as u16;
    gb.cpu.pc = reg(ini, "pc") as u16;
    gb.cpu.ime = reg(ini, "ime") != 0;
    accesses.with_borrow_mut(|v| v.clear());
    t0.set(gb.scheduler.cycles);
    gb.tick();
    let mcycles = ((gb.scheduler.cycles - t0.get()) / 4) as isize;

    // ---- state ----
    let mut diffs: Vec<String> = Vec::new();
    let mut chk = |label: &str, got: isize, want: isize| {
        if got != want {
            diffs.push(format!("{}={:02X}/{:02X}", label, got as u8, want as u8));
        }
    };
    chk("a", gb.cpu.a() as isize, reg(fin, "a"));
    chk("f", (gb.cpu.af & 0xFF) as isize, reg(fin, "f"));
    chk("b", (gb.cpu.bc >> 8) as isize, reg(fin, "b"));
    chk("c", (gb.cpu.bc & 0xFF) as isize, reg(fin, "c"));
    chk("d", (gb.cpu.de >> 8) as isize, reg(fin, "d"));
    chk("e", (gb.cpu.de & 0xFF) as isize, reg(fin, "e"));
    chk("h", (gb.cpu.hl >> 8) as isize, reg(fin, "h"));
    chk("l", (gb.cpu.hl & 0xFF) as isize, reg(fin, "l"));
    chk("sp", gb.cpu.sp as isize, reg(fin, "sp"));
    chk("pc", gb.cpu.pc as isize, reg(fin, "pc"));
    chk("ime", gb.cpu.ime as isize, reg(fin, "ime"));
    let ei_want = if fin.has_key("ei") { reg(fin, "ei") } else { 0 };
    chk("ei", gb.scheduler.has_event(EventType::Ime) as isize, ei_want);
    for cell in fin["ram"].items() {
        let got = mem.with_borrow(|m| m[cell[0].get_int() as usize]) as isize;
        chk(&format!("[{:04X}]", cell[0].get_int()), got, cell[1].get_int());
    }
    result.state_ok = diffs.len() == 0;
    if diffs.len() > 0 {
        result.why = format!("state {}", diffs.join(" "));
    }

    // ---- bus ----
    let mut mine: Vec<(&str, isize, isize)> = vec![("", 0, 0); mcycles as usize]; // kind, address, data
    for i in 0..mcycles {
        mine[i as usize] = ("---", -1, -1);
    }
    let mut bus_why = String::new();
    let accs = accesses.with_borrow(|v| v.clone());
    for a in &accs {
        if a.m < 0 || a.m >= mcycles {
            bus_why = format!("access outside the instruction at M{}", a.m);
        } else {
            mine[a.m as usize] = (if a.write { "-wm" } else { "r-m" }, a.address, a.value as isize);
        }
    }
    let want = &t["cycles"];
    if bus_why.len() == 0 && want.len() as isize != mcycles {
        bus_why = format!("M-cycles {}/{}", mcycles, want.len());
    }
    if bus_why.len() == 0 {
        for i in 0..mcycles {
            let w = &want[i as usize];
            let kind = w[2].get_str();
            let (k, ad, d) = mine[i as usize];
            if kind != k {
                bus_why = format!("M{} {}/{}", i, k, kind);
                break;
            }
            if kind != "---" && (ad != w[0].get_int() || d != w[1].get_int()) {
                bus_why = format!("M{} {} {:04X}={:02X}/{:04X}={:02X}", i, k, ad, d, w[0].get_int(), w[1].get_int());
                break;
            }
        }
    }
    result.bus_ok = bus_why.len() == 0;
    if bus_why.len() > 0 {
        if result.why.len() > 0 {
            result.why.push_str("; ");
        }
        result.why.push_str(&format!("bus {}", bus_why));
    }
    mem.with_borrow_mut(|m| {
        for cell in fin["ram"].items() {
            m[cell[0].get_int() as usize] = 0;
        }
        for cell in ini["ram"].items() {
            m[cell[0].get_int() as usize] = 0;
        }
        for a in &accs {
            m[a.address as usize] = 0;
        }
    });
    result
}

/// Failures that are a documented choice, not a bug (tests/README.md,
/// "SingleStepTests").
pub fn known_divergence(stem: &str, r: &CaseResult) -> String {
    match stem {
        // Pan Docs, "Reducing Power Consumption", STOP: with no interrupt
        // pending the byte after $10 is consumed (2 bytes) and the CPU enters
        // STOP mode. The vectors take it as one byte and three M-cycles.
        "10" => "documented: STOP is two bytes with no interrupt pending".to_string(),
        // The HALT's own M-cycle ends the instruction: the halted M-cycles are
        // the next ticks' (cpu.rs, tick's halted branch). The vectors count two
        // of them into the instruction; registers and PC agree.
        "76" => {
            if r.state_ok {
                "convention: HALT's halted M-cycles are not the instruction's".to_string()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

/// The vectors file; a failure ends the run.
pub fn parse_file(path: &str) -> Json {
    Json::read(path).unwrap_or_else(|e| die(&e))
}
