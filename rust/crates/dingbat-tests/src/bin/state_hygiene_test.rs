//! A state loaded into a running core leaves it as a state loaded into a new
//! one does. Port of tests/state_hygiene_test.nim; see there.
//!   ./state_hygiene_test [filter], DINGBAT_HYGIENE_ALL=1 to list every
//!   differing field, the allowed ones too.
//!
//! Every few frames of the state soak's cases (support/state_soak.rs), the
//! core's payload is loaded back into the core itself and into a core built
//! for it, and the two are compared field by field. A field that differs is
//! one the payload does not carry and the load does not reset.
//!
//! Build: `DINGBAT_GBA_QUIRKY=false cargo build --profile testrel
//! --target-dir target/quirky-off -p dingbat-tests --bin state_hygiene_test`
//! (Nim: -d:gba_quirky=false).
//!
//! PORT: Nim walks the objects with `fieldPairs`. Here every walked struct
//! has a `walk_struct!` line (bottom of the file) naming each of its fields
//! as `walk` (compared: numbers, flags, enums, strings, sets, arrays and seqs
//! whole, objects field by field), `flat` (Nim's inherited base) or `skip`
//! (a Nim ref, closure or pointer: the components themselves, walked under
//! their own label). The list destructures the struct exhaustively, so a
//! field added to a core struct fails this build until it is listed. The
//! register bitfields (PSR, DISPCNT, ...) are newtypes here and compare
//! whole: a difference is reported as `cpu.cpsr`, where Nim says
//! `cpu.cpsr.mode`; no LoadScratch entry reaches inside one.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../support/state_soak.rs"]
mod state_soak;
use state_soak::*;

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use dingbat_core::common::resampler::Resampler;
use dingbat_core::common::scheduler;
use dingbat_core::gb;
use dingbat_core::gba;

const HygieneEvery: [isize; 5] = [5, 11, 3, 17, 7]; // frames between checks, cycled
const HygieneRandomFrames: isize = 600;
const HygieneRomFrames: isize = 300;

// Fields a load may leave as they were, each with why the value is dead at
// a frame boundary (where every state is written): it is overwritten before
// it is next read. Paths are component.field (nested: .sub).
// A trailing `*` lists every field starting with the rest.
const WaitloopGba: &str = concat!(
    "the GBA idle-loop detector's memory (waitloop.nim): a skip ",
    "changes nothing (playtest dingbat-nowl), and the load sets ",
    "wl_unsafe / entered_waitloop false / wl_bound_addr 0 / dyn_key 0, so the ",
    "first verdict after it cannot skip and rewrites these first"
);
const WaitloopGb: &str = concat!(
    "the GB idle-loop skip (cpu.nim wl_*): it only jumps exact ",
    "repeats, and the load sets wl_head -1 / wl_edge false (no snapshot)"
);
const LoadScratch: &[(&str, &str)] = &[
    // ---- slack: slots outside a live range
    ("sched.evbuf", "event slots at or past nevents: every reader stays below it"),
    ("ppu.fifo.data", "GB pixel FIFO slots outside head..tail; cleared at mode-3 entry"),
    ("ppu.fifo_sprite.data", "as ppu.fifo.data, the object FIFO"),
    ("ppu.walk_bgs", "GBA: only [0, walk_n) is read, rewritten by every composite"),
    ("ppu.walk_prios", "GBA: as walk_bgs"),
    // ---- GB, dead at a frame boundary (overwritten before the next read)
    ("cpu.cur_opcode", "set before every exec; the latched op after HALT/STOP falls in the same arm as 0"),
    ("mem.deferred_val", "read only under deferred_reg, drained every M-cycle (0 at a boundary)"),
    ("mem.pipe_val", "read only under pipe_reg, 0 at a boundary"),
    ("mem.write_count", "compared only with its own copies (wl_writes; off_wc, -1 after a load)"),
    ("gb.lyc_land_val", "read only while lyc_land_left >= 0; the load sets it -1"),
    ("gb.lyc_stop_saved", "read only while lyc_stop_lent; the load clears it"),
    ("gb.m0_tail_dot", "reset to -1 at every mode-3 entry, read only in mode 3"),
    ("gb.we_on_dot", "reset at every mode-3 entry, read only by mode-3 fetches"),
    ("gb.hdma_wake_dot", "read only at an awake edge after a wake, and every wake writes it"),
    ("gb.wd_ds_ly", "WIN_REVOKE_DS_PUSH record: read only while wd_ds_push (false after a load)"),
    ("gb.wd_fifo*", "as gb.wd_ds_ly"),
    ("ppu.wd_*", "the window-defer undo's copies: read only while win_defer > 0 or wd_ds_push, both reset by the load"),
    ("ppu.hdma_due_deadline", "read only while hdma_block_due; every set writes both"),
    ("ppu.hdma_due_dot", "as hdma_due_deadline"),
    ("ppu.hdma_kill_from", "its read is compiled out (HDMA_HALT_REQ = 1)"),
    ("ppu.vdma_tail_dot0", "ANDed with vdma_tail_busy, 0 after a load and per line"),
    ("ppu.vdma_lost", "read only when vdma_lost_dot == the dot; the load sets that -1"),
    ("ppu.scx_latch_slot", "read only while scx_latch_until >= 0; the load sets it -1"),
    ("ppu.m3_lead", "written at every mode 2 -> 3, read only in mode 3"),
    ("ppu.m3_hold", "as m3_lead"),
    ("ppu.lazy_dot", "read only while lazy_end > 0; the load sets it 0"),
    ("ppu.mix_run", "set 0 at mode 2 -> 3; after a load its HBlank reader gets an empty span"),
    ("ppu.fetch_scy", "written by a fetch's map read before its tile reads"),
    ("ppu.obj_fix_*", "read only inside obj_fix_from..obj_hi_dot, both off after a load and per line"),
    ("ppu.map_old", "read only while the dot < map_dot, int32.low after a load and per line"),
    ("ppu.win_pad_lx", "read only while win_pad != 0; the load zeroes it"),
    (
        "ppu.win_bg_push",
        "int32.low at every mode-3 entry, written by a mid-line window start before its abort reads it",
    ),
    ("ppu.read_mode", "rewritten at the start of every PPU tick, before a CPU read samples it"),
    ("ppu.stat_wr_dot", "read only while a STAT write is parked (deferred_reg $FF41)"),
    ("ppu.stat_prev_mode", "read only within stat_chg_dot's window (-1024 after a load) or after a mode change"),
    ("serial.pre_*", "the pre-edge shifter: read only when edge_cycle is now; the load sets it high"),
    ("cpu.wl_*", WaitloopGb),
    ("gb.wl_mark", WaitloopGb),
    ("apu.dc_cap_left", "the output capacitor: shapes the presented stream only (mixed before it), settles in ~6 ms"),
    ("apu.dc_cap_right", "as dc_cap_left"),
    // ---- GBA, dead at a frame boundary
    ("bus.load_*", "every read is gated on load_size != 0; end_frame zeroes it, and a load writes them all with it"),
    ("bus.dma_bus_req", "set at every burst grant; read only while dma_active (false between instructions)"),
    ("bus.dma_bus_tail", "as dma_bus_req"),
    ("bus.dma_grant_now", "seeded and consumed within one burst"),
    ("bus.dma_bus_kept", "set per grant in run_pending before run_channel reads it"),
    ("dma.irq_was_set", "read only under irq_after_burst, cleared after the burst"),
    (
        "dma.fifo_rom_next",
        "read only with fifo_chain 1 or 3, which only a burst after the load arms (writing it first)",
    ),
    ("cpu.ldm_glitch_*", "matter only under ldm_glitch, which the load zeroes"),
    ("gba.frame_start_cycles", "rewritten at every step_frame; read by the debugger only"),
    ("ppu.line_bg_enables", "set for every drawn line before a renderer reads it"),
    ("ppu.layer_palettes", "enabled BGs' rows cleared per line; disabled rows never read"),
    ("ppu.sprite_pixels", "reset for every drawn line"),
    ("ppu.bitmap_direct", "set false for every line"),
    ("ppu.bg2_direct_opaque", "cleared by every render_bitmap; read only under bitmap_direct"),
    ("ppu.bg2_direct", "read only where bg2_direct_opaque was set this line"),
    ("ppu.walk_n", "set by compute_layer_walk at the top of composite"),
    ("ppu.line_enables", "all 240 columns written by compute_line_enables right before the reads"),
    ("ppu.line_effects", "as line_enables"),
    // ---- GBA caches
    ("cpu.dyn_*", WaitloopGba),
    ("bus.dyn_*", WaitloopGba),
    ("cpu.identified_*", WaitloopGba),
    ("cpu.last_*", WaitloopGba),
    ("cpu.waitloop_first_load*", WaitloopGba),
    ("cpu.never_keys", WaitloopGba),
    ("cpu.branch_dest", WaitloopGba),
    ("cpu.branch_dest2", WaitloopGba),
    ("cpu.swi_count", WaitloopGba),
    ("cpu.irq_count", WaitloopGba),
    ("gba.last_dispatch_pc", WaitloopGba),
    ("gba.dispatch_count", WaitloopGba),
    ("gba.dma_bursts", WaitloopGba),
    ("gba.verdict_kinds", WaitloopGba),
    ("gba.dyn_kinds", WaitloopGba),
    ("bus.io_read", WaitloopGba),
    ("bus.volatile_read", WaitloopGba),
    ("bus.volatile_pc", WaitloopGba),
    ("bus.contended_access", WaitloopGba),
    ("ppu.cont_*", "GBA contention tables keyed by register state; the load sets the keys stale, rebuilt before use"),
    ("ppu.obj_line_mask", "derived from OAM; the load marks the object list dirty, rebuilt before use"),
    ("bus.fetch_mask", "read only when the page is fetch_key, installed with it (the load reinstalls or clears it)"),
    ("bus.dma_stall_total", "used only as a difference within one routine segment"),
    ("dma.fifo_xfer_cycle", "read only by the MP2K audio HLE's latency estimate (host audio; its slots drop on load)"),
    ("gba.payload_len_hint", "the next payload buffer's capacity"),
    ("storage.dirty", "battery-file bookkeeping, never read by emulation"),
    ("storage.eeprom_file_tail", "as storage.dirty"),
];

// ---- the field walk (Nim: cmp_fields over fieldPairs) -----------------------

trait Walk {
    /// The whole value equals the other's (Nim's `==`).
    fn same(&self, o: &Self) -> bool;
    /// Add the path of every differing field to `acc` (Nim's cmp_fields).
    fn walk(&self, o: &Self, path: &str, acc: &mut Vec<String>) {
        if !self.same(o) {
            acc.push(path.to_string());
        }
    }
}

macro_rules! leaf {
    ($($t:ty),* $(,)?) => {
        $(impl Walk for $t {
            fn same(&self, o: &Self) -> bool { self == o }
        })*
    };
}

leaf!(bool, u8, u16, u32, u64, i8, i16, i32, i64, isize, usize, f32, f64, String);
leaf!(gb::CgbFlag, gb::GbDmaBus, gb::DmaDrive, gb::GbBootModel, gb::GbRevision, gb::GbUnusableRegion, gba::WLInstrKind);
leaf!(scheduler::Event, gba::SpritePixel);
leaf!(gba::PSR, gba::WAITCNT, gba::InterruptReg, gba::SoundcntL, gba::SoundcntH, gba::SOUNDBIAS);
leaf!(gba::DMACNT, gba::TMCNT, gba::DISPCNT, gba::DISPSTAT, gba::BGCNT, gba::BGOFS, gba::BGAFF, gba::BGREF);
leaf!(gba::WINH, gba::WINV, gba::WININ, gba::WINOUT, gba::MOSAIC, gba::BLDCNT, gba::BLDALPHA, gba::BLDY);
leaf!(gba::KEYINPUT, gba::KEYCNT);

// Nim's HashSet / Table are objects walked to their data seq; compared whole.
impl<T: Eq + Hash> Walk for HashSet<T> {
    fn same(&self, o: &Self) -> bool {
        self == o
    }
}
impl<K: Eq + Hash, V: PartialEq> Walk for HashMap<K, V> {
    fn same(&self, o: &Self) -> bool {
        self == o
    }
}

impl<T: Walk, const N: usize> Walk for [T; N] {
    fn same(&self, o: &Self) -> bool {
        self.iter().zip(o.iter()).all(|(x, y)| x.same(y))
    }
}

impl<T: Walk> Walk for Vec<T> {
    fn same(&self, o: &Self) -> bool {
        self.len() == o.len() && self.iter().zip(o.iter()).all(|(x, y)| x.same(y))
    }
}

impl Walk for Resampler<f32> {
    fn same(&self, o: &Self) -> bool {
        let Resampler { data, ratio, mu, output } = self;
        data.same(&o.data) && ratio.same(&o.ratio) && mu.same(&o.mu) && output.same(&o.output)
    }
    fn walk(&self, o: &Self, path: &str, acc: &mut Vec<String>) {
        self.data.walk(&o.data, &format!("{}.data", path), acc);
        self.ratio.walk(&o.ratio, &format!("{}.ratio", path), acc);
        self.mu.walk(&o.mu, &format!("{}.mu", path), acc);
        self.output.walk(&o.output, &format!("{}.output", path), acc);
    }
}

macro_rules! walk_field {
    (same walk $a:ident $o:ident $f:ident) => {
        $a.$f.same(&$o.$f)
    };
    (same flat $a:ident $o:ident $f:ident) => {
        $a.$f.same(&$o.$f)
    };
    (same skip $a:ident $o:ident $f:ident) => {
        true
    };
    (walk walk $a:ident $o:ident $f:ident $p:ident $acc:ident) => {
        $a.$f.walk(&$o.$f, &format!("{}.{}", $p, stringify!($f)), $acc)
    };
    (walk flat $a:ident $o:ident $f:ident $p:ident $acc:ident) => {
        $a.$f.walk(&$o.$f, $p, $acc)
    };
    (walk skip $a:ident $o:ident $f:ident $p:ident $acc:ident) => {
        ()
    };
}

macro_rules! walk_struct {
    ($($t:ident)::+ { $($mode:ident $f:ident),* $(,)? }) => {
        impl Walk for $($t)::+ {
            fn same(&self, o: &Self) -> bool {
                let a = self;
                // Exhaustive: a field added to the struct fails the build here.
                let $($t)::+ { $($f: _),* } = a;
                true $(&& walk_field!(same $mode a o $f))*
            }
            fn walk(&self, o: &Self, path: &str, acc: &mut Vec<String>) {
                let a = self;
                $( walk_field!(walk $mode a o $f path acc); )*
            }
        }
    };
}

fn state_diff_gb(a: &gb::Gb, b: &gb::Gb) -> Vec<String> {
    let mut result = Vec::new();
    a.walk(b, "gb", &mut result);
    a.ppu.walk(&b.ppu, "ppu", &mut result);
    a.cpu.walk(&b.cpu, "cpu", &mut result);
    a.memory.walk(&b.memory, "mem", &mut result);
    a.timer.walk(&b.timer, "timer", &mut result);
    a.interrupts.walk(&b.interrupts, "irq", &mut result);
    a.scheduler.walk(&b.scheduler, "sched", &mut result);
    a.serial.walk(&b.serial, "serial", &mut result);
    a.joypad.walk(&b.joypad, "joy", &mut result);
    a.apu.walk(&b.apu, "apu", &mut result);
    a.cartridge.walk(&b.cartridge, "cart", &mut result);
    result
}

fn state_diff_gba(a: &gba::Gba, b: &gba::Gba) -> Vec<String> {
    let mut result = Vec::new();
    a.walk(b, "gba", &mut result);
    a.cpu.walk(&b.cpu, "cpu", &mut result);
    a.bus.walk(&b.bus, "bus", &mut result);
    a.ppu.walk(&b.ppu, "ppu", &mut result);
    a.apu.walk(&b.apu, "apu", &mut result);
    a.dma.walk(&b.dma, "dma", &mut result);
    a.timer.walk(&b.timer, "timer", &mut result);
    a.interrupts.walk(&b.interrupts, "irq", &mut result);
    a.scheduler.walk(&b.scheduler, "sched", &mut result);
    a.mmio.walk(&b.mmio, "mmio", &mut result);
    a.keypad.walk(&b.keypad, "keypad", &mut result);
    a.serial.walk(&b.serial, "serial", &mut result);
    a.storage.walk(&b.storage, "storage", &mut result);
    a.cartridge.walk(&b.cartridge, "cart", &mut result);
    result
}

// PORT: Nim overloads state_diff on GB / GBA; here a trait over the two.
trait StateDiff: SoakCore {
    fn state_diff(&self, o: &Self) -> Vec<String>;
}
impl StateDiff for gb::Gb {
    fn state_diff(&self, o: &Self) -> Vec<String> {
        state_diff_gb(self, o)
    }
}
impl StateDiff for gba::Gba {
    fn state_diff(&self, o: &Self) -> Vec<String> {
        state_diff_gba(self, o)
    }
}

// PORT: Nim's module-level allowed_seen / all_seen (a CountTable); passed down.
struct Seen {
    allowed_seen: Vec<String>,
    all_seen: Vec<(String, isize)>, // insertion order, as CountTable's inc
}

fn listed(field: &str, entry: &str) -> bool {
    if entry.ends_with('*') {
        field.starts_with(&entry[..entry.len() - 1])
    } else {
        field == entry || field.starts_with(&format!("{}.", entry))
    }
}

fn allowed(field: &str) -> bool {
    for (f, _) in LoadScratch {
        if listed(field, f) {
            return true;
        }
    }
    false
}

fn hygiene<T: StateDiff, F: Fn() -> Box<T>>(
    label: &str,
    make: F,
    frames: isize,
    seed: u64,
    poke: Poke<T>,
    seen: &mut Seen,
) {
    let mut emu = make();
    let mut next = HygieneEvery[0];
    let mut checks: isize = 0;
    let mut bad: Vec<String> = Vec::new();
    // PORT: Nim catches CatchableError and Defect; a Rust panic aborts, so
    // only the loads' StateError is caught.
    for f in 0..frames {
        if let Some(poke) = poke {
            poke(&mut emu, seed, f);
        }
        emu.step_frame();
        if f + 1 < next {
            continue;
        }
        checks += 1;
        next = f + 1 + HygieneEvery[(checks % HygieneEvery.len() as isize) as usize];
        let p = emu.state_payload();
        let mut twin = make();
        if let Err(e) = twin.apply_state_payload(&p) {
            fail(&format!("{}: StateError: {}", label, e.msg));
            return;
        }
        if let Err(e) = emu.apply_state_payload(&p) {
            fail(&format!("{}: StateError: {}", label, e.msg));
            return;
        }
        for field in emu.state_diff(&twin) {
            match seen.all_seen.iter_mut().find(|(k, _)| *k == field) {
                Some((_, v)) => *v += 1,
                None => seen.all_seen.push((field.clone(), 1)),
            }
            if allowed(&field) {
                if !seen.allowed_seen.contains(&field) {
                    seen.allowed_seen.push(field.clone());
                }
            } else if !bad.contains(&field) {
                bad.push(field.clone());
                println!("    {}: after frame {}, {} differs from a new core's", label, f, field);
            }
        }
    }
    if bad.len() > 0 {
        fail(&format!("{}: {} field(s) a load leaves as they were: {}", label, bad.len(), bad.join(", ")));
    } else {
        println!("  [PASS] {}: {} loads", label, checks);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 {
        set_only(&args[1]);
    }
    let list_all = std::env::var_os("DINGBAT_HYGIENE_ALL").is_some();
    let mut seen = Seen { allowed_seen: Vec::new(), all_seen: Vec::new() };
    let tmp = std::env::temp_dir().join(format!("dingbat_state_hygiene_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let t_start = epoch_time();

    for (i, (path, rel)) in committed_roms().iter().enumerate() {
        let label = format!("rom {}", rel);
        if !wanted(&label) {
            continue;
        }
        let copy = tmp.join(format!("{}_{}", i, file_name(path)));
        std::fs::copy(path, &copy).unwrap();
        let copy = copy.to_string_lossy().into_owned();
        if ext_lower(path) == ".gba" {
            hygiene(&label, gba_maker(&copy), HygieneRomFrames, fnv(rel.as_bytes()), None, &mut seen);
        } else {
            hygiene(&label, gb_maker(&copy), HygieneRomFrames, fnv(rel.as_bytes()), None, &mut seen);
        }
    }

    for seed in [0x6B01u64, 0x6B02, 0x6B03] {
        for cgb in [false, true] {
            let label = format!("random gb {} {:#x}", if cgb { "cgb" } else { "dmg" }, seed);
            if !wanted(&label) {
                continue;
            }
            let path = tmp.join(format!("random_{:x}_{}.gb", seed, cgb as isize));
            std::fs::write(&path, gb_program(seed, cgb)).unwrap();
            let path = path.to_string_lossy().into_owned();
            hygiene(&label, gb_maker(&path), HygieneRandomFrames, seed, Some(gb_harness_poke), &mut seen);
        }
    }

    for seed in [0xA901u64, 0xA902, 0xA903] {
        let label = format!("random gba {:#x}", seed);
        if !wanted(&label) {
            continue;
        }
        let path = tmp.join(format!("random_{:x}.gba", seed));
        std::fs::write(&path, gba_program(seed)).unwrap();
        let path = path.to_string_lossy().into_owned();
        hygiene(&label, gba_maker(&path), HygieneRandomFrames, seed, Some(gba_harness_poke), &mut seen);
    }

    let _ = std::fs::remove_dir_all(&tmp);

    if list_all {
        println!("every field that differed (loads):");
        // CountTable.sort: by count, largest first. PORT: ties keep first-seen
        // order (Nim's follow its hash order); HashSet/Table count as one
        // field (Nim lists their .data and .counter).
        seen.all_seen.sort_by(|x, y| y.1.cmp(&x.1));
        for (k, v) in &seen.all_seen {
            println!("  {:5} {}", v, k);
        }
    }
    for (f, _) in LoadScratch {
        if !seen.allowed_seen.iter().any(|it| listed(it, f)) {
            println!("  note: {} is listed in LoadScratch but never differed", f);
        }
    }
    println!("state hygiene: {:.1}s", epoch_time() - t_start);
    if failures() == 0 {
        println!("ALL STATE HYGIENE CHECKS PASS");
    } else {
        println!("{} FAILURE(S)", failures());
        std::process::exit(1);
    }
}

// ---- the walked structs, in Nim's state_diff order ---------------------------
// Fields in declaration order (Nim's fieldPairs order).

walk_struct!(gb::Gb {
    skip trace_hook,
    walk wl_mark,
    walk bootrom_path,
    walk rom_path,
    walk cgb_enabled,
    walk cgb_native,
    walk cgb_ext_io,
    walk sgb_requested,
    walk headless,
    walk run_bios,
    skip cartridge,
    walk rom_size,
    walk ram_size,
    walk cgb_flag,
    walk boot_model,
    walk revision,
    walk quirks,
    walk rom_title,
    skip scheduler,
    skip cpu,
    skip interrupts,
    skip joypad,
    skip ppu,
    skip timer,
    skip serial,
    skip memory,
    skip apu,
    skip sgb,
    skip cheats,
    skip state_refusal, // the latest load's refusal, not the machine's state
    walk hdma_wake_dot,
    walk m1_early,
    walk vbl_early,
    walk m2_ly0_up,
    walk stat_hold,
    walk halt_start,
    walk m0_late_fire,
    walk dma_halt_grace,
    walk hdma_start_req,
    walk gdma_req,
    walk hdma_halt_open,
    walk hdma_halt_taken,
    walk hdma_latch,
    walk hdma_latch_run,
    walk hdma_absorb,
    walk hdma_switch_stall,
    walk vdma_residue,
    walk hdma_boundary_grant,
    walk we_off_dot,
    walk we_on_dot,
    walk wd_fifo,
    walk wd_ds_push,
    walk wd_ds_ly,
    walk lyc_sampled,
    walk lyc_land_val,
    walk lyc_land_left,
    walk lyc_bridge,
    walk lyc_park_open,
    walk m0_tail_dot,
    walk lyc_stop_lent,
    walk lyc_stop_saved,
    skip test_output,
    skip replay_mute, // PORT: the Rust front ends' replay mute; no Nim field
});
walk_struct!(gb::GbQuirks {
    walk length_clock_any_nrx4,
    walk mixer_write_immediate,
    walk wx_write_late,
    walk scy_fetch_latch,
    walk pcm_read_edge_zero,
    walk cgb_c_or_older,
    walk square_reload_halftick,
    walk lyc_compare_hold,
    walk oam_read_open_late,
    walk spsw_apu_rephase_2mhz,
    walk env_clock_ds_late,
    walk spsw_irq_leaf_hold_short,
    walk spsw_div_mid_taps_slow,
    walk m1_end_no_mode0,
    walk ly_read_edge_late,
    walk unusable_region,
});
walk_struct!(gb::GbPixelFifo {
    walk data,
    walk head,
    walk tail,
    walk size,
});
walk_struct!(gb::GbPixel {
    walk color,
    walk palette,
    walk oam_idx,
    walk obj_to_bg,
});
walk_struct!(gb::GbMixHold {
    walk bg,
    walk sp,
});
walk_struct!(gb::GbSprite {
    walk y,
    walk x,
    walk tile_num,
    walk attributes,
    walk oam_idx,
});
walk_struct!(gb::GbPpu {
    walk lcd_control,
    walk lcd_status,
    walk scy,
    walk scx,
    walk ly,
    walk lyc,
    walk bgp,
    walk obp0,
    walk obp1,
    walk wy,
    walk wx,
    walk vram_bank,
    walk pram,
    walk palette_index,
    walk auto_increment,
    walk obj_pram,
    walk obj_palette_index,
    walk obj_auto_increment,
    walk vram,
    walk sprite_table,
    walk hdma5,
    walk hdma_src,
    walk hdma_dst,
    walk hdma_active,
    walk hdma_copying,
    walk hdma_block_due,
    walk hdma_seen_mode,
    walk hdma_halt_dot,
    walk hdma_due_delay,
    walk hdma_due_deadline,
    walk hdma_due_dot,
    walk hdma_kill_from,
    walk hdma_bytes_held,
    walk hdma_hold_from,
    walk hdma_hold_until,
    walk hdma_held_dst,
    walk hdma_held,
    walk lcd_on_first_frame,
    walk panel_blank,
    walk window_trigger,
    walk current_window_line,
    walk old_stat_flag,
    walk win_check_dot,
    walk win_check_dot2,
    walk win_check_wr,
    walk wy_cmp,
    walk stat_drop_pending,
    walk stat_drop_level,
    walk stat_drop_dot,
    walk stat_write_pending,
    walk lcdc2_flip,
    walk first_line,
    walk lcdon_lines, // knob-gated in Nim (`when`): compared, as a build with the knob on does
    walk cycle_counter,
    walk read_mode,
    walk stat_chg_dot,
    walk stat_wr_dot,
    walk stat_prev_mode,
    walk irq_mode,
    walk irq_ly,
    walk irq_chg_dot,
    walk stat_if_dot,
    walk stat_if_ly,
    walk stat_if_m0,
    walk stat_if_m0_rise,
    walk dots_since_frame,
    skip sgb_pal,
    skip sgb_attr,
    walk framebuffer,
    walk frame,
    walk ran_bios,
});
walk_struct!(gb::GbFifoPpu {
    flat base,
    walk fifo,
    walk fifo_sprite,
    walk fetch_counter,
    walk fetcher_x,
    walk scx_fine,
    walk scx_tile,
    walk lx,
    walk win_lx,
    walk smooth_scroll_sampled,
    walk dropped_first_fetch,
    walk head_cycle,
    walk fetching_window,
    walk fetching_sprite,
    walk cgb,
    walk obj_last_px,
    walk win_tail_end,
    walk win_carry,
    walk win_carry_gap,
    walk win_hold,
    walk scx_latch_until,
    walk scx_live_fine,
    walk scx_latch_slot,
    walk scx_stall, // knob-gated in Nim (`when`): compared, as a build with the knob on does
    walk obj_penalty,
    walk obj_tile_fx,
    walk obj_dots_line, // knob-gated in Nim (`when`): compared, as a build with the knob on does
    walk obj_hi_dot,
    walk obj_abort_last,
    walk obj_fix_from,
    walk obj_fix_bank,
    walk obj_fix_lo,
    walk obj_fix_h,
    walk obj_fix_s,
    walk m3_delay,
    walk m3_hold,
    walk m3_lead,
    walk tdsel_dot,
    walk tdsel_addr,
    walk map_dot,
    walk map_old,
    walk tile_num,
    walk tile_attrs,
    walk fetch_scy,
    walk tile_data_low,
    walk tile_data_high,
    walk mix,
    walk lazy_dot,
    walk lazy_end,
    walk off_wc,
    walk tail_dot0,
    walk mix_run,
    walk sprites,
    walk scan_next,
    walk scan_line,
    walk scan_y_latch,
    walk scan_x_latch,
    walk win_defer,
    walk win_revoking,
    walk wd_dot,
    walk wd_win_hold,
    walk wd_head,
    walk wd_tail,
    walk wd_size,
    walk wd_fetcher_x,
    walk wd_fetch_counter,
    walk wd_obj_tile_fx,
    walk wd_lx,
    walk wd_head_cycle,
    walk wd_tail_dot0,
    walk wd_mix_run,
    walk vdma_lost,
    walk vdma_copying,
    walk vdma_held_lost,
    walk vdma_lost_dot,
    walk vdma_tail_dot0,
    walk vdma_tail_busy,
    walk win_pre_old,
    walk win_pad,
    walk win_pad_lx,
    walk win_bg_push,
    walk win_idx_residue,
});
walk_struct!(gb::GbCpu {
    walk af,
    walk bc,
    walk de,
    walk hl,
    walk pc,
    walk sp,
    walk ime,
    walk halted,
    walk halt_bug,
    walk locked,
    walk stopped,
    walk halt_ppu_debt,
    walk ime_set_cycle,
    walk cached_hl,
    walk wl_edge,
    walk wl_from,
    walk wl_head,
    walk wl_head_from,
    walk wl_snap,
    walk wl_stamp,
    walk wl_writes,
    walk wl_halt_fail,
    walk wl_halt_m3,
    walk cur_opcode,
});
walk_struct!(gb::GbMemory {
    walk wram,
    walk wram_bank,
    walk svbk,
    walk rp,
    walk opri,
    walk hram,
    walk unusable,
    walk bootrom,
    walk cycle_tick_count,
    walk ppu_mdot_shift,
    walk write_count,
    walk write_deferred,
    walk deferred_reg,
    walk deferred_val,
    walk lyc_edge_owed, // knob-gated in Nim (`when`): compared, as a build with the knob on does
    walk pipe_reg,
    walk pipe_val,
    walk ff72,
    walk ff73,
    walk ff74,
    walk ff75,
    walk dma,
    walk current_dma_source,
    walk internal_dma_timer,
    walk dma_position,
    walk requested_oam_dma,
    walk dma_was_halted,
    walk vdma_bus_hold,
    walk next_dma_counter,
    walk dma_busy,
    walk dma_bus,
    walk dma_latch,
    walk dma_drive,
    walk dma_openbus,
    walk requested_speed_switch,
    walk current_speed,
});
walk_struct!(gb::GbTimer {
    walk tdiv,
    walk tima,
    walk tma,
    walk enabled,
    walk clock_select,
    walk bit_for_tima,
    walk previous_bit,
    walk countdown,
    walk hold_t,
});
walk_struct!(gb::GbInterrupts {
    walk vblank_interrupt,
    walk lcd_stat_interrupt,
    walk timer_interrupt,
    walk timer_interrupt_early,
    walk clear_line,
    walk clear_until,
    walk serial_interrupt,
    walk joypad_interrupt,
    walk vblank_enabled,
    walk lcd_stat_enabled,
    walk timer_enabled,
    walk serial_enabled,
    walk joypad_enabled,
    walk top_3_ie_bits,
    walk if_prev,
});
walk_struct!(scheduler::Scheduler {
    walk evbuf,
    walk nevents,
    walk cycles,
    walk next_event,
    walk current_speed,
    walk dispatching,
    walk pump_requested,
    walk tick_left,
});
walk_struct!(gb::GbSerial {
    walk sb,
    walk sc,
    walk out_latch,
    walk bits_remaining,
    walk clock_history,
    walk master_clock,
    walk shifting,
    skip driver,
    walk edge_cycle,
    walk pre_master,
    walk pre_sb,
    walk pre_sc,
    walk pre_bits,
    walk pre_irq,
});
walk_struct!(gb::GbJoypad {
    walk button_keys,
    walk direction_keys,
    walk down,
    walk up,
    walk left,
    walk right,
    walk start,
    walk jselect,
    walk b,
    walk a,
    walk prev_lines,
});
walk_struct!(gb::GbApu {
    walk sound_enabled,
    walk buffer,
    walk buffer_pos,
    walk frame_sequencer_stage,
    walk tick_phase,
    walk noise_phase,
    walk div_skip,
    walk first_half_of_length_period,
    walk spsw_fs_lag,
    walk spsw_rephase_pending,
    walk env_late_pending,
    walk left_enable,
    walk left_volume,
    walk right_enable,
    walk right_volume,
    walk nr51,
    walk sync,
    walk channel_mask,
    walk master_volume_factor,
    walk master_muted,
    walk silent,
    walk lookahead,
    walk turbo,
    walk turbo_parity,
    walk pitch_correct_ff,
    skip stretch,
    walk stretch_engaged,
    walk owns_audio,
    skip channel1,
    skip channel2,
    skip channel3,
    skip channel4,
    walk dc_cap_left,
    walk dc_cap_right,
    walk probe_period,
    walk probe_armed,
    walk probe_left,
    walk probe_right,
    walk probe_constant,
    walk probe_samples,
    walk probe_skip,
    walk probe_limit,
    walk left_resampler,
    walk right_resampler,
    walk resample_freq,
    walk output_freq,
});
walk_struct!(gb::Mbc {
    walk rom_identity,
    walk rom_file_size,
    walk rom,
    walk ram,
    walk sav_path,
    walk has_battery,
    walk ram_dirty,
    walk save_error,
    walk save_error_new,
    walk flat_rom,
    walk rom_lo_base,
    walk rom_hi_base,
    skip kind, // PORT: the subtype's fields; Nim walks the declared base type only
});
walk_struct!(gba::Gba {
    skip trace_hook,
    walk dispatch_count,
    walk dma_bursts,
    walk dyn_kinds,
    walk verdict_kinds,
    walk last_dispatch_pc,
    walk wl_unsafe,
    walk bios_path,
    walk rom_path,
    walk run_bios,
    walk use_hle,
    walk hle_after_bios,
    skip scheduler,
    walk frame_start_cycles,
    walk rebased,
    walk payload_len_hint,
    skip cartridge,
    skip storage,
    skip mmio,
    skip timer,
    skip keypad,
    skip bus,
    skip interrupts,
    skip cpu,
    skip ppu,
    skip apu,
    skip mp2k,
    walk mp2k_hle,
    skip gs_bon,
    skip dma,
    skip serial,
    skip cheats,
    skip state_refusal, // the latest load's refusal, not the machine's state
    skip test_output,
    skip replay_mute, // PORT: the Rust front ends' replay mute; no Nim field
    skip sd_swi_t0,
    skip sd_owed,
});
walk_struct!(gba::CPU {
    walk r,
    walk cpsr,
    walk spsr,
    walk pipeline,
    walk refill_pending,
    walk reg_banks,
    walk spsr_banks,
    walk halted_v,
    walk stopped,
    walk irq_line_v,
    walk irq_line_at,
    walk halt_wake_v,
    walk intr_wait_active_v,
    walk intr_wait_mask,
    walk intr_wait_resume_addr,
    walk halt_resume_charge_v,
    walk halt_resume_addr,
    walk halt_resume_pop,
    walk cpu_slow,
    walk copy_cont_pc,
    walk copy_cont_regs,
    walk attempt_waitloop_detection,
    walk cache_waitloop_results,
    walk branch_dest,
    walk identified_waitloops,
    walk identified_non_waitloops,
    walk last_non_waitloop,
    walk last_waitloop,
    walk identified_dyn_loops,
    walk last_dyn_loop,
    walk never_keys,
    skip wlt,
    walk branch_dest2,
    walk wl_dyn,
    walk entered_waitloop,
    walk waitloop_first_load,
    walk last_waitloop_first_load,
    walk wl_addr,
    walk wl_time,
    walk wl_period,
    walk wl_dispatch_mark,
    walk wl_quiet,
    walk wl_skip_ok,
    walk wl_volatile_at,
    walk wl_volatile_rest,
    walk dyn_key,
    walk dyn_time,
    walk dyn_regs,
    walk dyn_mark_changes,
    walk dyn_mark_swi,
    walk dyn_mark_irq,
    walk dyn_mark_dma,
    walk dyn_mark_dispatch,
    walk swi_count,
    walk irq_count,
    walk wl_bound,
    walk wl_bound_addr,
    walk wl_sig_next,
    walk wl_sig_free,
    walk wl_sig_bits,
    walk wl_bound_dma,
    walk wl_verdict_dma,
    walk wl_cross_events,
    walk wl_reads_io,
    walk wl_contended,
    walk waitloop_instr_lut,
    walk ldm_glitch,
    walk ldm_glitch_instr,
    walk ldm_glitch_saved,
    walk ret_refilled_thumb,
    walk ret_refill_at,
});
walk_struct!(gba::Pipeline {
    walk buffer,
    walk pos,
    walk size,
});
walk_struct!(gba::Bus {
    walk cycles,
    walk synced,
    walk bios,
    walk stub_bios,
    walk snd_wbase,
    walk snd_wlen,
    walk byte_io_write,
    walk wram_board,
    walk wram_chip,
    walk ewram_off,
    walk ew_mask,
    skip gpio,
    walk tilt_present,
    walk tilt_armed,
    walk tilt_x,
    walk tilt_y,
    walk tilt_in_x,
    walk tilt_in_y,
    walk bios_latch,
    walk fetch_page,
    walk fetch_key,
    walk fetch_mask,
    walk fetch_c16,
    walk fetch_c32,
    skip fetch_buf, // PORT: Nim's fetch_ptr (a pointer, skipped there)
    walk rom_len,
    walk wait16_n,
    walk wait16_s,
    walk wait32_n,
    walk wait32_s,
    walk prefetch_on,
    walk pf_commit,
    walk rom_next_addr,
    walk rom_free_since,
    walk pf_paused,
    walk pf_running,
    walk pf_count,
    walk rom_ahead,
    walk volatile_read,
    walk volatile_pc,
    walk dyn_io,
    walk dyn_vol,
    walk dyn_cont,
    walk track_changes,
    walk dyn_changes,
    walk dyn_deadline,
    walk io_read,
    walk contended_access,
    walk rom_next_addr2,
    walk rom_skew,
    walk rom_skew2,
    walk dma_active,
    walk swp_lock,
    walk dma_grant_now,
    walk dma_first_rom,
    walk pf_wait_from,
    walk pf_wait_to,
    walk rom_hot,
    walk sync_bits,
    walk swap_fetching,
    walk lw_end,
    walk lw_waits,
    walk access_end,
    walk access_start,
    walk imm_post,
    walk imm_pre,
    walk access_rom,
    walk access_write,
    walk dma_deferred_from,
    walk dma_deferred,
    walk window_closing,
    walk dma_before_access,
    walk dma_idle_edge,
    walk idle_until,
    walk imm_idle_from,
    walk imm_idle_until,
    walk imm_at,
    walk in_catch_up,
    walk dma_end_at,
    walk dma_held,
    walk dma_stall_total,
    walk dma_open_bus,
    walk sd_tw_active,
    walk sd_tw_start,
    walk sd_tw_a0,
    walk sd_tw_n,
    walk sd_tw_pre,
    walk sd_tw_head,
    walk sd_tw_tail,
    walk sd_tw_next,
    walk sd_tw_t,
    walk sd_tw_v,
    walk load_addr,
    walk load_size,
    walk load_pc,
    walk load_start,
    walk load_end,
    walk dma_bus_req,
    walk ldrsh_odd,
    walk dma_bus_fresh,
    walk dma_bus_kept,
    walk dma_bus_left,
    walk load_io,
    walk load_io_ok,
    walk dma_bus_tail,
    walk iwram_latch,
    walk dma_request_at,
    walk dma_has_run,
    walk obus_latch,
    walk obus_half_at,
    walk obus_prev_at,
    walk contended,
});
walk_struct!(gba::PPU {
    walk framebuffer,
    walk frame,
    walk layer_palettes,
    walk sprite_pixels,
    walk bitmap_direct,
    walk bg2_direct,
    walk bg2_direct_opaque,
    walk pram,
    walk vram,
    walk oam,
    walk dispcnt,
    walk dispstat,
    walk vcount,
    walk bgcnt,
    walk bghofs,
    walk bgvofs,
    walk bgaff,
    walk bgref,
    walk bgref_int,
    walk mosaic_bgref_int,
    walk win0h,
    walk win1h,
    walk win0v,
    walk win1v,
    walk winin,
    walk winout,
    walk mosaic,
    walk bldcnt,
    walk bldalpha,
    walk bldy,
    walk bg_enable_hist,
    walk fb_hold,
    walk line_start_cycle,
    walk win0_inside,
    walk win1_inside,
    walk oam_view,
    walk oam_view_stale,
    walk frame_start_latches,
    walk line_bg_enables,
    walk line_start_bg_bits,
    walk bg_enable_cycle,
    walk walk_bgs,
    walk walk_prios,
    walk walk_n,
    walk line_enables,
    walk line_effects,
    walk line_sprite_blend,
    walk line_obj_window,
    walk obj_line_mask,
    walk obj_list_dirty,
    walk obj_list_rebuilds,
    walk render_dirty,
    walk skip_render,
    walk frame_static,
    walk debug_layer_mask,
    walk disable_uniform_window,
    walk cont_regs_stale,
    walk cont_bg_key,
    walk cont_bg,
    walk cont_pram_key,
    walk cont_pram,
    walk cont_obj_key,
    walk cont_objv,
    walk cont_oam,
});
walk_struct!(gba::APU {
    walk soundcnt_l,
    walk soundcnt_h,
    walk sound_enabled,
    walk soundbias,
    walk buffer,
    walk buffer_pos,
    walk frame_sequencer_stage,
    walk first_half_of_length_period,
    walk power_on_at,
    skip channel1,
    skip channel2,
    skip channel3,
    skip channel4,
    skip dma_channels,
    walk sync,
    walk channel_mask,
    walk master_volume_factor,
    walk master_muted,
    walk silent,
    walk lookahead,
    walk turbo,
    walk turbo_parity,
    walk pitch_correct_ff,
    skip stretch,
    walk stretch_engaged,
    walk owns_audio,
    walk audio_lowpass,
    walk lp_left,
    walk lp_right,
    walk left_resampler,
    walk right_resampler,
    walk resample_freq,
    walk output_freq,
});
walk_struct!(gba::DMA {
    walk dmasad,
    walk dmadad,
    walk src,
    walk dst,
    walk dmacnt_l,
    walk dmacnt_h,
    walk count,
    walk latch,
    walk fifo_xfer_cycle,
    walk pending,
    walk pending_at_grant,
    walk imm_due,
    walk imm_blocked,
    walk busy_until,
    walk fifo_word_at,
    walk fifo_chain,
    walk fifo_rom_next,
    walk chained,
    walk irq_after_burst,
    walk irq_was_set,
    walk current_priority,
    walk video_active,
});
walk_struct!(gba::Timer {
    walk tmcnt,
    walk tmd,
    walk tm,
    walk cycle_enabled,
    walk tm_pre,
    walk tmd_prev,
    walk tmd_write_cycle,
});
walk_struct!(gba::Interrupts {
    walk reg_ie,
    walk reg_if,
    walk ime,
    walk gate_open_at,
    walk pipe_raised,
    walk pipe_new,
    walk pipe_bits,
    walk pipe_sampled,
    walk pipe_at,
    walk pipe_due,
    walk pipe2_raised,
    walk pipe2_new,
    walk pipe2_at,
    walk pipe2_due,
    walk stall_from,
    walk stall_to,
    walk stall_pushed,
    walk win_open_at,
    walk win_close_at,
});
walk_struct!(gba::MMIO {
    walk waitcnt,
    walk postflg,
    walk memctrl,
});
walk_struct!(gba::Keypad {
    walk keyinput,
    walk keycnt,
    walk prev_irq_condition,
});
walk_struct!(gba::Serial {
    skip driver,
    walk multi_recv,
    walk siocnt,
    walk rcnt,
    walk siodata8,
    walk siodata32,
    walk siomulti2,
    walk siomulti3,
    walk joycnt,
    walk joy_recv,
    walk joy_trans,
    walk joystat,
    skip travel, // PORT: the Rust link carrier; no Nim field
});
walk_struct!(gba::Storage {
    walk memory,
    walk save_path,
    walk dirty,
    walk save_error,
    walk save_error_new,
    walk rtc_cart,
    walk has_trailer,
    walk trailer,
    skip rtc,
    walk eeprom_file_tail,
    walk candidates,
    walk no_save_library,
    skip kind, // PORT: the subtype's fields; Nim walks the declared base type only
});
walk_struct!(gba::Cartridge {
    walk rom_identity,
    walk rom_identity_whole,
    walk rom,
    walk rom_mask,
    walk rom_size,
});
