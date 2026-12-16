//! SingleStepTests/ARM7TDMI against dingbat's GBA CPU (singlestep_test drives
//! it). Each vector is one ARM or Thumb instruction from a full register state
//! (every bank and SPSR), with the final state and the bus transactions it
//! made, in order: kind (opcode fetch, load, store), size, address, data and
//! the access type (nonsequential/sequential, lock).
//!
//! The CPU is the real one in a GBA built from a blank cart; dingbat's own
//! read_instr and arm_execute / thumb_execute run the instruction. With
//! feature `cpu_testbus` every bus accessor hands its access to this driver
//! instead of the memory map (types.rs, `GBA_TESTBUS_READ`), as the vectors'
//! flat 32-bit space needs. Loads are served from the vector's transaction
//! list, opcode fetches return the opcode at the instruction's address and the
//! address itself elsewhere, as the vectors were made.
//!
//! Scored per case:
//! - state: r0-r15 and every bank (the vectors' R is the User bank, R_fiq
//!   etc. the banked registers), CPSR and the five SPSRs. The pipeline words
//!   are not compared: dingbat's pipeline is lazy (below).
//! - bus: the transactions in order, each kind, size, address (to its size's
//!   alignment: the bus ignores the low address bits of a word or halfword
//!   access) and, for loads and stores, data (to its size). Then the access
//!   type (N/S) of each access but the instruction's own fetch, whose type the
//!   vectors set from the case's initial state: the refill is N then S
//!   (clear_pipeline's n + s), and a load or store is S when it continues the
//!   address of the load or store before it in the same instruction, an
//!   LDM/STM burst, N otherwise -- the address continuity dingbat's gamepak
//!   bus prices accesses by (bus.rom_access_cycles). And the lock flag:
//!   dingbat holds the bus for both of SWP's accesses (bus.swp_lock), the
//!   vectors mark the write that ends the locked pair, so an access marked
//!   locked must be one dingbat holds the bus for.
//!
//! Mapping dingbat's fetch model onto the vectors' bus: the console's fetch
//! during an instruction's first cycle is two instructions ahead, at r15.
//! dingbat fetches lazily at the executing address (cpu.read_instr), one fetch
//! per instruction either way, so that fetch is scored at r15. After a branch,
//! clear_pipeline charges the refill's two accesses without making them (the
//! next instructions fetch their own words); the driver scores them as the
//! refill the console makes: the destination and the word or halfword after
//! it, in the state the instruction leaves the CPU in. Internal cycles are not
//! scored: the vectors do not list them, and their `cycle` numbers are
//! documented as unreliable.
//!
//! The hooks get the machine as their `gba` parameter; `gbaref` is false until
//! new_test_gba returns. `cur` holds a copy of the running case.

use dingbat_core::gba::*;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Default)]
struct Ev {
    kind: isize, // 0 fetch, 1 load, 2 store, 4 refill
    size: isize,
    address: u32,
    data: u32,
    lock: bool,
    thumb: bool, // refill: the state it refilled in
    role: isize, // materialized: 0 the instruction's fetch, 1/2 refill
                 // first/second, 3 load or store, 4 another fetch
}

#[derive(Clone, Copy, Default)]
pub struct Txn {
    pub kind: isize,
    pub size: isize,
    pub address: u32,
    pub data: u32,
    pub access: u32,
}

#[derive(Clone, Copy, Default)]
pub struct ArmState {
    pub r: [u32; 16],
    pub fiq: [u32; 7],
    pub svc: [u32; 2],
    pub abt: [u32; 2],
    pub irq: [u32; 2],
    pub und: [u32; 2],
    pub cpsr: u32,
    pub spsr: [u32; 5], // fiq svc abt irq und
}

#[derive(Clone, Default)]
pub struct ArmCase {
    pub initial: ArmState,
    pub final_: ArmState,
    pub init_access: u32,
    pub txns: Vec<Txn>,
    pub opcode: u32,
    pub base: u32,
}

#[derive(Clone, Default)]
pub struct CaseResult {
    pub state_ok: bool,
    pub bus_ok: bool,
    pub access_ok: bool,
    pub why: String,
    pub sig: String,  // what differed, without values (for bucketing)
    pub psr_xor: u32, // CPSR/SPSR bits that differ, all PSRs together
    pub regs_differ: bool,
}

thread_local! {
    static gbaref: Cell<bool> = const { Cell::new(false) };
    static evs: RefCell<Vec<Ev>> = const { RefCell::new(Vec::new()) };
    static cur: RefCell<Option<ArmCase>> = const { RefCell::new(None) };
    static used: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    static fetches: Cell<isize> = const { Cell::new(0) };
}

fn code_value(address: u32) -> u32 {
    cur.with_borrow(|c| match c {
        Some(c) if address == c.base => c.opcode,
        _ => address,
    })
}

fn find_load(size: isize, address: u32) -> isize {
    cur.with_borrow(|c| {
        let Some(c) = c else { return -1 };
        used.with_borrow(|used_| {
            let mask = !((size - 1) as u32);
            for (i, t) in c.txns.iter().enumerate() {
                if t.kind == 1 && !used_[i] && t.size == size && t.address == address {
                    return i as isize;
                }
            }
            for (i, t) in c.txns.iter().enumerate() {
                if t.kind == 1 && !used_[i] && (t.address & mask) == (address & mask) {
                    return i as isize;
                }
            }
            -1
        })
    })
}

/// A load of `size` at `address` out of a transaction's data, taken as
/// the aligned unit of the transaction's size (byte lanes by address).
fn lane(t: &Txn, size: isize, address: u32) -> u32 {
    let mut result = t.data;
    if size < t.size {
        result = result >> ((address & ((t.size - 1) as u32)) * 8);
    }
    result
        & (if size == 1 {
            0xFFu32
        } else if size == 2 {
            0xFFFFu32
        } else {
            0xFFFFFFFFu32
        })
}

fn tb_read(gba: &mut Gba, kind: isize, size: isize, address: u32) -> u32 {
    // A misaligned LDRSH loads its byte over a halfword access (bus_access.rs,
    // read_half_signed): scored as the halfword access it is.
    let bus_size = if kind == 1 && size == 1 && gbaref.get() && gba.bus.ldrsh_odd { 2 } else { size };
    let lock = gbaref.get() && gba.bus.swp_lock;
    evs.with_borrow_mut(|v| v.push(Ev { kind, size: bus_size, address, lock, ..Default::default() }));
    let mut result: u32;
    if kind == 0 {
        fetches.set(fetches.get() + 1);
        result = if fetches.get() == 1 { cur.with_borrow(|c| c.as_ref().unwrap().opcode) } else { code_value(address) };
        if size == 2 {
            result = result & 0xFFFFu32;
        }
    } else {
        let i = find_load(bus_size, address);
        if i >= 0 {
            used.with_borrow_mut(|u| u[i as usize] = true);
            let t = cur.with_borrow(|c| c.as_ref().unwrap().txns[i as usize]);
            result = lane(&t, size, address);
            let d = lane(&t, bus_size, address);
            evs.with_borrow_mut(|v| v.last_mut().unwrap().data = d);
        } else {
            result = 0;
        }
        return result;
    }
    evs.with_borrow_mut(|v| v.last_mut().unwrap().data = result);
    result
}

/// An untimed read (MRC from the debug unit, the LDM^ glitch's look at the
/// next opcode, MSR T's pipeline): the code the vector put there.
fn tb_peek(_gba: &mut Gba, size: isize, address: u32) -> u32 {
    let mask = !((size - 1) as u32);
    let hit = cur.with_borrow(|c| {
        if let Some(c) = c {
            for t in &c.txns {
                if t.kind == 1 && (t.address & mask) == (address & mask) {
                    return Some(lane(t, size, address));
                }
            }
        }
        None
    });
    if let Some(v) = hit {
        return v;
    }
    let mut result = code_value(address);
    if size == 2 {
        result = result & 0xFFFFu32;
    } else if size == 1 {
        result = result & 0xFFu32;
    }
    result
}

fn tb_write(gba: &mut Gba, size: isize, address: u32, value: u32) {
    let lock = gbaref.get() && gba.bus.swp_lock;
    evs.with_borrow_mut(|v| v.push(Ev { kind: 2, size, address, data: value, lock, ..Default::default() }));
}

fn tb_idle(_gba: &mut Gba, _n: isize) {}

fn tb_refill(gba: &mut Gba) {
    if !gbaref.get() {
        return;
    }
    let e = Ev { kind: 4, address: gba.cpu.r[15], thumb: gba.cpu.cpsr.thumb(), ..Default::default() };
    evs.with_borrow_mut(|v| v.push(e));
}

fn blank_rom(dir: &str) -> String {
    let result = std::path::Path::new(dir).join("singlestep-blank.gba").to_string_lossy().into_owned();
    if !std::path::Path::new(&result).is_file() {
        std::fs::write(&result, vec![0u8; 0x200]).unwrap_or_else(|e| die(&e.to_string()));
    }
    result
}

fn die(msg: &str) -> ! {
    // The message, exit 1.
    eprintln!("Error: unhandled exception: {}", msg);
    std::process::exit(1)
}

pub fn new_test_gba(scratch: &str) -> Box<Gba> {
    GBA_TESTBUS_READ.with(|h| h.set(Some(tb_read)));
    GBA_TESTBUS_WRITE.with(|h| h.set(Some(tb_write)));
    GBA_TESTBUS_PEEK.with(|h| h.set(Some(tb_peek)));
    GBA_TESTBUS_IDLE.with(|h| h.set(Some(tb_idle)));
    GBA_TESTBUS_REFILL.with(|h| h.set(Some(tb_refill)));
    let mut result = new_gba("", &blank_rom(scratch), false, false, false).unwrap_or_else(|e| die(&e.to_string()));
    result.test_output = Some(Box::new(TestOutput::default()));
    result.post_init().unwrap_or_else(|e| die(&e.to_string()));
    result.cpu.attempt_waitloop_detection = false;
    gbaref.set(true);
    result
}

// ---- the vectors' binary format (v1/*.json.bin; transcode_json.py there) ----

#[inline]
fn u32_(buf: &[u8], p: isize) -> u32 {
    let p = p as usize;
    (buf[p] as u32) | ((buf[p + 1] as u32) << 8) | ((buf[p + 2] as u32) << 16) | ((buf[p + 3] as u32) << 24)
}

fn read_state(buf: &[u8], p: isize, s: &mut ArmState, access: &mut u32) -> isize {
    let result = u32_(buf, p) as i32 as isize;
    let mut q = p + 8;
    let mut nxt = || {
        let v = u32_(buf, q);
        q += 4;
        v
    };
    for i in 0..=15 {
        s.r[i] = nxt();
    }
    for i in 0..=6 {
        s.fiq[i] = nxt();
    }
    for i in 0..=1 {
        s.svc[i] = nxt();
    }
    for i in 0..=1 {
        s.abt[i] = nxt();
    }
    for i in 0..=1 {
        s.irq[i] = nxt();
    }
    for i in 0..=1 {
        s.und[i] = nxt();
    }
    s.cpsr = nxt();
    for i in 0..=4 {
        s.spsr[i] = nxt();
    }
    let _ = nxt();
    let _ = nxt(); // pipeline
    *access = nxt();
    result
}

/// A file that cannot be read or parsed is an Err with the message.
pub fn load_cases(path: &str) -> Result<Vec<ArmCase>, String> {
    let buf = std::fs::read(path).map_err(|e| format!("cannot read from file: {} ({})", path, e))?;
    if u32_(&buf, 0) != 0xD33DBAE0u32 {
        return Err(format!("{}: not a vector file", path));
    }
    // The runner fetches a prefix of each file (dingbat_test_runner,
    // Arm7tdmiPrefixBytes): the cases are read up to the last whole one.
    let n = u32_(&buf, 4) as isize;
    let mut p: isize = 8;
    let mut result: Vec<ArmCase> = Vec::with_capacity(n as usize);
    let len = buf.len() as isize;
    for _i in 0..n {
        if p + 4 > len {
            break;
        }
        let full = u32_(&buf, p) as i32 as isize;
        if full <= 0 || p + full > len {
            break;
        }
        let mut q = p + 4;
        let mut c = ArmCase::default();
        let mut fa: u32 = 0;
        q += read_state(&buf, q, &mut c.initial, &mut c.init_access);
        q += read_state(&buf, q, &mut c.final_, &mut fa);
        let tsz = u32_(&buf, q) as i32 as isize;
        let nt = u32_(&buf, q + 8) as isize;
        for k in 0..nt {
            let b = q + 12 + 24 * k;
            c.txns.push(Txn {
                kind: u32_(&buf, b) as isize,
                size: u32_(&buf, b + 4) as isize,
                address: u32_(&buf, b + 8),
                data: u32_(&buf, b + 12),
                access: u32_(&buf, b + 20),
            });
        }
        q += tsz;
        c.opcode = u32_(&buf, q + 8);
        c.base = u32_(&buf, q + 12);
        result.push(c);
        p += full;
    }
    Ok(result)
}

// ---- running a case ----

fn bank_of(mode: u32) -> isize {
    mode_bank(CpuMode((mode & 0x1F) as u8)) as isize
}

fn load_state(gba: &mut Gba, s: &ArmState) {
    let cpu = &mut gba.cpu;
    // Every bank first, then the current mode's registers into r[].
    for i in 0..=4 {
        cpu.reg_banks[0][i] = s.r[8 + i];
    }
    cpu.reg_banks[0][5] = s.r[13];
    cpu.reg_banks[0][6] = s.r[14];
    for i in 0..=6 {
        cpu.reg_banks[1][i] = s.fiq[i];
    }
    for (b, pair) in [(3usize, s.svc), (4, s.abt), (2, s.irq), (5, s.und)] {
        cpu.reg_banks[b][5] = pair[0];
        cpu.reg_banks[b][6] = pair[1];
    }
    for (b, k) in [(1usize, 0usize), (3, 1), (4, 2), (2, 3), (5, 4)] {
        cpu.spsr_banks[b] = s.spsr[k];
    }
    for i in 0..=15 {
        cpu.r[i] = s.r[i];
    }
    let b = bank_of(s.cpsr);
    if b == 1 {
        for i in 8..=14 {
            cpu.r[i] = s.fiq[i - 8];
        }
    } else if (2..=5).contains(&b) {
        cpu.r[13] = cpu.reg_banks[b as usize][5];
        cpu.r[14] = cpu.reg_banks[b as usize][6];
    }
    cpu.cpsr = PSR(s.cpsr);
    cpu.spsr = PSR(if (1..=5).contains(&b) { cpu.spsr_banks[b as usize] } else { s.cpsr });
}

/// dingbat's register file in the vectors' layout.
fn save_state(gba: &mut Gba) -> ArmState {
    let cpu = &gba.cpu;
    let mut result = ArmState::default();
    let b = bank_of(cpu.cpsr.0);
    for i in 0..=15 {
        result.r[i] = cpu.r[i];
    }
    if b == 1 {
        for i in 8..=12 {
            result.r[i] = cpu.reg_banks[0][i - 8];
        }
    }
    if b != 0 {
        result.r[13] = cpu.reg_banks[0][5];
        result.r[14] = cpu.reg_banks[0][6];
    }
    for i in 0..=6 {
        result.fiq[i] = if b == 1 { cpu.r[8 + i] } else { cpu.reg_banks[1][i] };
    }
    let pair = |bank: isize| -> [u32; 2] {
        if b == bank {
            [cpu.r[13], cpu.r[14]]
        } else {
            [cpu.reg_banks[bank as usize][5], cpu.reg_banks[bank as usize][6]]
        }
    };
    result.svc = pair(3);
    result.abt = pair(4);
    result.irq = pair(2);
    result.und = pair(5);
    result.cpsr = cpu.cpsr.0;
    for (bank, k) in [(1isize, 0usize), (3, 1), (4, 2), (2, 3), (5, 4)] {
        result.spsr[k] = if b == bank { cpu.spsr.0 } else { cpu.spsr_banks[bank as usize] };
    }
    result
}

fn reset_cpu(gba: &mut Gba) {
    gba.cpu.pipeline.clear();
    gba.cpu.refill_pending = false;
    gba.cpu.ret_refilled_thumb = false;
    gba.cpu.set_halted(false);
    gba.bus.cycles = 0;
    gba.bus.synced = 0;
    gba.scheduler.clear(EventType::LdmGlitch);
    gba.scheduler.clear(EventType::UndefMode);
    gba.scheduler.clear(EventType::Interrupts);
}

/// dingbat's events as the console's bus transactions (see the header).
fn materialize(_c: &ArmCase, final_r15: u32, final_thumb: bool) -> Vec<Ev> {
    let mut result: Vec<Ev> = Vec::new();
    let evs_ = evs.with_borrow(|v| v.clone());
    let mut refills = 0;
    for e in &evs_ {
        if e.kind == 4 {
            refills += 1;
        }
    }
    let mut seen_refills = 0;
    let mut first = true;
    for e in &evs_ {
        match e.kind {
            0 => {
                if first {
                    first = false;
                    let lead = if e.size == 2 { 4u32 } else { 8u32 };
                    result.push(Ev { kind: 0, size: e.size, address: e.address + lead, role: 0, ..Default::default() });
                } else {
                    let mut f = *e;
                    f.role = 4;
                    result.push(f);
                }
            }
            4 => {
                seen_refills += 1;
                let mut thumb = e.thumb;
                let mut target = e.address;
                if seen_refills == refills {
                    // The last refill is the one the CPU leaves with: an exception
                    // return's restore can still move r15 and T after clear_pipeline.
                    thumb = final_thumb;
                    target = final_r15 - (if thumb { 4u32 } else { 8u32 });
                }
                let step = if thumb { 2u32 } else { 4u32 };
                let a = target & !(step - 1);
                result.push(Ev { kind: 0, size: step as isize, address: a, role: 1, ..Default::default() });
                result.push(Ev { kind: 0, size: step as isize, address: a + step, role: 2, ..Default::default() });
            }
            _ => {
                let mut d = *e;
                d.role = 3;
                result.push(d);
            }
        }
    }
    result
}

fn size_mask(size: isize) -> u32 {
    match size {
        1 => 0xFFu32,
        2 => 0xFFFFu32,
        _ => 0xFFFFFFFFu32,
    }
}

fn to_hex8(x: u32) -> String {
    format!("{:08X}", x)
}

pub fn run_case(gba: &mut Gba, c: &mut ArmCase) -> CaseResult {
    let mut result = CaseResult::default();
    reset_cpu(gba);
    load_state(gba, &c.initial);
    cur.with_borrow_mut(|x| *x = Some(c.clone()));
    used.with_borrow_mut(|u| *u = vec![false; c.txns.len()]);
    evs.with_borrow_mut(|v| v.clear());
    fetches.set(0);
    gba.testbus_step();
    // The LDM^ glitch belongs to the instruction after; put the registers back.
    if gba.cpu.ldm_glitch != 0 {
        gba.ldm_glitch_restore(false);
    }

    // ---- state ----
    let mut got = save_state(gba);
    let thumb = (got.cpsr & 0x20u32) != 0;
    // A branch into Thumb leaves bit 0 in r15 until the next fetch clears it
    // (cpu.read_instr); the architectural value has it clear.
    if thumb {
        got.r[15] = got.r[15] & !1u32;
    }
    let final_r15 = got.r[15];
    let mut diffs: Vec<String> = Vec::new();
    let mut sigs: Vec<String> = Vec::new();
    macro_rules! chk {
        ($label:expr, $g:expr, $w:expr) => {{
            // The label is built only on a mismatch.
            let (g, w): (u32, u32) = ($g, $w);
            if g != w {
                let label: &str = &$label;
                diffs.push(format!("{}={}/{}", label, to_hex8(g), to_hex8(w)));
                sigs.push(label.to_string());
            }
        }};
    }
    let mut want = c.final_;
    if thumb {
        want.r[15] = want.r[15] & !1u32;
    }
    for i in 0..=15 {
        chk!(format!("r{}", i), got.r[i], want.r[i]);
    }
    for i in 0..=6 {
        chk!(format!("fiq{}", i + 8), got.fiq[i], want.fiq[i]);
    }
    for (n, g, w) in
        [("svc", got.svc, want.svc), ("abt", got.abt, want.abt), ("irq", got.irq, want.irq), ("und", got.und, want.und)]
    {
        chk!(format!("{}13", n), g[0], w[0]);
        chk!(format!("{}14", n), g[1], w[1]);
    }
    result.regs_differ = diffs.len() > 0;
    chk!("cpsr", got.cpsr, want.cpsr);
    for (k, n) in ["fiq", "svc", "abt", "irq", "und"].iter().enumerate() {
        chk!(format!("spsr_{}", n), got.spsr[k], want.spsr[k]);
    }
    result.psr_xor = got.cpsr ^ want.cpsr;
    for k in 0..=4 {
        result.psr_xor = result.psr_xor | (got.spsr[k] ^ want.spsr[k]);
    }
    result.state_ok = diffs.len() == 0;
    if diffs.len() > 0 {
        result.why = format!("state {}", diffs.join(" "));
    }
    result.sig = sigs.join(",");

    // ---- bus ----
    let mine = materialize(c, final_r15, thumb);
    let mut bus_why = String::new();
    let mut acc_why = String::new();
    if mine.len() != c.txns.len() {
        let mut a: Vec<String> = Vec::new();
        let mut b: Vec<String> = Vec::new();
        for e in &mine {
            a.push(format!("{}:{}:{:08X}", e.kind, e.size, e.address));
        }
        for t in &c.txns {
            b.push(format!("{}:{}:{:08X}", t.kind, t.size, t.address));
        }
        bus_why = format!("{}/{} [{}] / [{}]", mine.len(), c.txns.len(), a.join(" "), b.join(" "));
    } else {
        let mut prev_data_end = 1u32; // odd: no data access yet
        for (i, t) in c.txns.iter().enumerate() {
            let e = mine[i];
            let mask = !((t.size - 1) as u32);
            if e.kind != t.kind || e.size != t.size || (e.address & mask) != (t.address & mask) {
                bus_why =
                    format!("#{} {}:{}:{:08X}/{}:{}:{:08X}", i, e.kind, e.size, e.address, t.kind, t.size, t.address);
                break;
            }
            if t.kind != 0 && (e.data & size_mask(t.size)) != (t.data & size_mask(t.size)) {
                bus_why = format!("#{} data {:08X}/{:08X}", i, e.data, t.data);
                break;
            }
            let a = e.address & mask;
            // dingbat's access type (see the header): the refill is N then
            // S (clear_pipeline's n + s); a load or store is S when it
            // continues the one before it in the same instruction, as an
            // LDM/STM burst does. The instruction's own fetch is not scored.
            let mut seqd: isize = -1;
            match e.role {
                1 => seqd = 0,
                2 => seqd = 1,
                3 => seqd = (a == prev_data_end) as isize,
                _ => {}
            }
            if e.role == 3 {
                prev_data_end = a + t.size as u32;
            }
            if acc_why.len() == 0 && seqd >= 0 {
                let seqw = (t.access & 1u32) != 0;
                if (seqd == 1) != seqw {
                    acc_why = format!("#{}{}", i, if seqd == 1 { " S/N" } else { " N/S" });
                } else if !e.lock && (t.access & 8u32) != 0 {
                    acc_why = format!("#{} lock", i);
                }
            }
        }
    }
    result.bus_ok = bus_why.len() == 0;
    result.access_ok = bus_why.len() == 0 && acc_why.len() == 0;
    if bus_why.len() > 0 {
        if result.why.len() > 0 {
            result.why.push_str("; ");
        }
        result.why.push_str(&format!("bus {}", bus_why));
        let s = if mine.len() != c.txns.len() {
            " bus:count".to_string()
        } else {
            format!(" bus:{}", bus_why.split(' ').nth(1).unwrap().split(':').next().unwrap())
        };
        result.sig.push_str(&s);
    } else if acc_why.len() > 0 {
        if result.why.len() > 0 {
            result.why.push_str("; ");
        }
        result.why.push_str(&format!("access {}", acc_why));
        result.sig.push_str(&format!(" access:{}", acc_why.split(' ').nth(1).unwrap()));
    }
    result
}

// ---- known divergences ----
//
// Every failing case is put in one of these buckets or reported as
// unexplained. Each bucket is a place where dingbat follows the console and
// the vectors' model does something else (docs/dev/hwprobe-sst.md,
// docs/dev/hwprobe-results-agb.md), or an encoding the ARM7TDMI leaves
// UNPREDICTABLE that the probe did not reach. tests/README.md
// ("SingleStepTests") has the table.

pub fn known_divergence(stem: &str, c: &ArmCase, r: &CaseResult) -> String {
    let op = c.opcode;
    let mode = c.initial.cpsr & 0x1Fu32;
    let rd = ((op >> 12) & 15) as isize;
    let rn = ((op >> 16) & 15) as isize;
    let rs = ((op >> 8) & 15) as isize;
    let rm = (op & 15) as isize;
    let s_bit = ((op >> 20) & 1) != 0;
    let w_bit = ((op >> 21) & 1) != 0;
    let p_bit = ((op >> 24) & 1) != 0;
    if stem.starts_with("arm_data_proc") {
        let opc = (op >> 21) & 15;
        if rd == 15 && s_bit && [0x10u32, 0x1Fu32].contains(&mode) {
            if (8u32..=11u32).contains(&opc) {
                return "hardware (sst u.tstp.sys): test op with Rd = r15 in User/System keeps NZCV".to_string();
            }
            return "hardware (sst r.sysmovs, r.usermovs): S-bit write to r15 in User/System keeps NZCV".to_string();
        }
        // In the exception modes the vectors restore CPSR from SPSR for a test
        // op with Rd = r15 as dingbat does (and the console: sst u.tstp.svc,
        // u.tstp.irq). A register-specified shift by r15 reads PC+8 on both
        // sides since the console's u.rs15_lsr.
    } else if stem == "arm_ldm_stm" {
        if rn == 15 && w_bit {
            return "hardware (sst r.ldmia_pc!, r.stmia_pc!): no writeback to a base of r15".to_string();
        }
    } else if stem.starts_with("arm_ldr_str") {
        if rn == 15 && (w_bit || !p_bit) {
            return "hardware (sst r.ldr_pc_*, r.str_pc_*): r15 base writeback".to_string();
        }
    } else if stem == "arm_mcr_mrc" {
        if rs == 14 {
            return "hardware (sst x.mrc14_*, x.mcr14_c1): CP14 answers MRC/MCR".to_string();
        }
    } else if stem == "arm_mrs" {
        if rd == 15 {
            return "hardware (sst x.mrs_r15): MRS to r15 is a branch".to_string();
        }
    } else if stem.starts_with("arm_msr") {
        // Bits 8-27 do not latch; SPSR bit 4 is wired high.
        if !r.regs_differ && r.bus_ok && (r.psr_xor & !0x0FFFFF10u32) == 0 {
            return "hardware (sst r.cpsr_*, r.spsr_*): PSR bits 8-27 read 0, SPSR bit 4 reads 1".to_string();
        }
    } else if stem == "arm_mul_mla" {
        let rdm = ((op >> 16) & 15) as isize;
        let acc = ((op >> 21) & 1) != 0;
        if rdm == 15 {
            return "hardware (sst u.mul_rd15, u.mla_rd15): a multiply does not write r15".to_string();
        }
        if rs == 15 || rm == 15 || (acc && rd == 15) {
            return "hardware (sst u.mul_rm15, u.mul_rs15, u.mla_rn15): r15 as a multiply operand reads PC+8"
                .to_string();
        }
    } else if stem == "arm_mull_mlal" {
        let hi = ((op >> 16) & 15) as isize;
        if hi == 15 || rd == 15 {
            return "hardware (sst u.umull_rdlo15, u.umull_rdhi15): a multiply does not write r15".to_string();
        }
        if rs == 15 || rm == 15 {
            return "hardware (sst u.umull_rm15): r15 as a multiply operand reads PC+8".to_string();
        }
    } else if stem == "arm_swp" {
        // (r15 as Rm or Rd: the vectors, dingbat and the console agree, sst
        // u.swp_rm15 and u.swp_rd15)
        if rn == 15 {
            return "hardware (sst u.swp_rn15): SWP with a base of r15 uses PC+8".to_string();
        }
    } else if stem == "thumb_add_cmp_mov_hi" {
        if ((op >> 8) & 3) == 1 && (op & 0x80) != 0 && (op & 7) == 7 {
            return "hardware (sst r.thumb_cmp_pc.*): Thumb CMP r15 restores CPSR from SPSR".to_string();
        }
    } else if stem == "thumb_undefined_bcc" {
        return "hardware (sst x.thumb_dexx): Thumb Bcc with cond 1110 is undefined".to_string();
    }
    String::new()
}
