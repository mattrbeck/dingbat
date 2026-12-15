//! Every range check a GB or GBA state load makes, each failed on its own.
//! For each checked field the machine is saved holding two in-range values;
//! the byte where the two payloads differ is the field, and an out-of-range
//! value written there must be refused with that field's name. A field the
//! loader stops checking (a dropped `check_range`) fails here, and a
//! `check_range` this table does not name fails too, so a new check gets its
//! row. Run from the repository root.
#![forbid(unsafe_code)]

use dingbat_core::gb::{self, Gb, GbRevision};
use dingbat_core::gba::{self, Gba};
use std::cell::Cell;
use std::collections::BTreeSet;

thread_local! {
    static FAILURES: Cell<usize> = const { Cell::new(0) };
}

fn check(ok: bool, what: &str) {
    println!("  [{}] {}", if ok { "PASS" } else { "FAIL" }, what);
    if !ok {
        FAILURES.set(FAILURES.get() + 1);
    }
}

/// A field: its name in the loader's check, its width in the payload, two
/// in-range values that differ in the low byte, a value past the range,
/// and how to put a value into the machine.
struct Row<M: ?Sized> {
    name: &'static str,
    cart: &'static str,
    width: usize,
    a: i64,
    b: i64,
    bad: i64,
    set: fn(&mut M, i64),
}

trait Machine {
    fn boot(cart: &str) -> Box<Self>;
    fn payload(&mut self) -> Vec<u8>;
    fn apply(&mut self, p: &[u8]) -> Result<(), String>;
}

impl Machine for Gb {
    fn boot(cart: &str) -> Box<Gb> {
        let mut g = gb::new_gb("", cart, true, false, false, false).expect("new_gb");
        g.post_init();
        g.cartridge.sav_path = String::new();
        for _ in 0..30 {
            g.step_frame();
        }
        g
    }
    fn payload(&mut self) -> Vec<u8> {
        self.state_payload()
    }
    fn apply(&mut self, p: &[u8]) -> Result<(), String> {
        self.apply_state_payload(p).map_err(|e| e.msg)
    }
}

impl Machine for Gba {
    fn boot(cart: &str) -> Box<Gba> {
        let mut g = gba::new_gba("", cart, false, true, false).expect("new_gba");
        g.post_init().expect("post_init");
        g.storage.save_path = String::new();
        for _ in 0..30 {
            g.step_frame();
        }
        g
    }
    fn payload(&mut self) -> Vec<u8> {
        self.state_payload()
    }
    fn apply(&mut self, p: &[u8]) -> Result<(), String> {
        self.apply_state_payload(p).map_err(|e| e.msg)
    }
}

fn poke<M: Machine + ?Sized>(rows: &[Row<M>], carts: &dyn Fn(&str) -> String) -> BTreeSet<&'static str> {
    let mut seen = BTreeSet::new();
    for row in rows {
        let cart = carts(row.cart);
        let mut m = M::boot(&cart);
        (row.set)(&mut m, row.a);
        let pa = m.payload();
        (row.set)(&mut m, row.b);
        let pb = m.payload();
        let what = format!("{} past its range ({}) is refused by name", row.name, row.bad);
        if pa.len() != pb.len() {
            check(false, &format!("{what}: the payload changes length with the field"));
            continue;
        }
        let diff: Vec<usize> = (0..pa.len()).filter(|&i| pa[i] != pb[i]).collect();
        if diff.is_empty() || diff[diff.len() - 1] - diff[0] >= row.width {
            check(false, &format!("{what}: {} bytes move with the field, not one field's", diff.len()));
            continue;
        }
        let mut bad = pa.clone();
        let at = diff[0];
        bad[at..at + row.width].copy_from_slice(&row.bad.to_le_bytes()[..row.width]);
        let mut fresh = M::boot(&cart);
        let before = fresh.payload();
        let r = fresh.apply(&bad);
        let named = matches!(&r, Err(msg) if msg.contains(&format!("'{}'", row.name)));
        check(named, &format!("{what}{}", match &r {
            Ok(()) => " (it loaded)".to_string(),
            Err(m) if !named => format!(" (refused for: {m})"),
            _ => String::new(),
        }));
        // the same payload with the field in range loads
        let mut again = M::boot(&cart);
        check(again.apply(&pa).is_ok(), &format!("{} in range ({}) loads", row.name, row.a));
        let _ = before;
        seen.insert(row.name);
    }
    seen
}

/// The literal names of every `check_range(..., "name")` in a loader source.
fn checked_names(path: &str) -> BTreeSet<String> {
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut out = BTreeSet::new();
    for (i, _) in src.match_indices("check_range(") {
        let call = &src[i..src[i..].find(";").map_or(src.len(), |e| i + e)];
        if let Some(q) = call.rfind('"') {
            if let Some(p) = call[..q].rfind('"') {
                out.insert(call[p + 1..q].to_string());
            }
        }
    }
    out
}

const CORE: &str = "rust/crates/dingbat-core/src";

/// A GB cartridge of `kind` (its header's type byte): tests/roms' own
/// cartridge with the type, RAM size and header checksum rewritten.
fn gb_cart(kind: &str) -> String {
    let base = "tests/roms/gblinktest.gb";
    let (ty, ram, rom_banks) = match kind {
        "" => return base.to_string(),
        "mbc3" => (0x10u8, 0x03u8, 2usize),
        "mbc6" => (0x20, 0x00, 64),
        "camera" => (0xFC, 0x04, 64),
        "tama5" => (0xFD, 0x00, 32),
        _ => panic!("{kind}"),
    };
    let mut img = std::fs::read(base).unwrap();
    img.resize(rom_banks * 0x4000, 0xFF);
    img[0x147] = ty;
    img[0x148] = (rom_banks / 2).trailing_zeros() as u8;
    img[0x149] = ram;
    let mut sum = 0u8;
    for &b in &img[0x134..0x14D] {
        sum = sum.wrapping_sub(b).wrapping_sub(1);
    }
    img[0x14D] = sum;
    let p = std::env::temp_dir().join(format!("dingbat_state_fields_{kind}.gb"));
    std::fs::write(&p, &img).unwrap();
    p.to_string_lossy().into_owned()
}

/// A GBA cartridge with the save library string `marker` ("": none, a save
/// chip not yet chosen).
fn gba_cart(marker: &str) -> String {
    let base = "tests/roms/inputrec.gba";
    if marker.is_empty() {
        return base.to_string();
    }
    let mut img = std::fs::read(base).unwrap();
    img.extend_from_slice(marker.as_bytes());
    img.push(0);
    let p = std::env::temp_dir().join(format!("dingbat_state_fields_{marker}.gba"));
    std::fs::write(&p, &img).unwrap();
    p.to_string_lossy().into_owned()
}

fn gb_rows() -> Vec<Row<Gb>> {
    vec![
        Row { name: "timer.hold_t", cart: "", width: 4, a: 1, b: 2, bad: 65, set: |g, v| g.timer.hold_t = v as isize },
        Row {
            name: "gb.revision",
            cart: "",
            width: 1,
            a: 0,
            b: 1,
            bad: GbRevision::COUNT as i64,
            set: |g, v| g.revision = GbRevision::from_ord(v as isize).unwrap(),
        },
        Row {
            name: "mem.dma_position",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: 0xA2,
            set: |g, v| g.memory.dma_position = v as isize,
        },
        Row {
            name: "mem.current_speed",
            cart: "",
            width: 1,
            a: 0,
            b: 1,
            bad: 2,
            set: |g, v| g.memory.current_speed = v as u8,
        },
        Row { name: "ppu.ly", cart: "", width: 1, a: 1, b: 2, bad: 154, set: |g, v| g.ppu.ly = v as u8 },
        Row { name: "ppu.bgp", cart: "", width: 1, a: 1, b: 2, bad: 4, set: |g, v| g.ppu.bgp[1] = v as u8 },
        Row { name: "ppu.obp0", cart: "", width: 1, a: 1, b: 2, bad: 4, set: |g, v| g.ppu.obp0[2] = v as u8 },
        Row { name: "ppu.obp1", cart: "", width: 1, a: 1, b: 2, bad: 4, set: |g, v| g.ppu.obp1[3] = v as u8 },
        Row { name: "ppu.vram_bank", cart: "", width: 1, a: 0, b: 1, bad: 2, set: |g, v| g.ppu.vram_bank = v as u8 },
        Row {
            name: "ppu.dots_since_frame",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: 70225,
            set: |g, v| g.ppu.dots_since_frame = v as i32,
        },
        Row {
            name: "ppu.cycle_counter",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: 457,
            set: |g, v| g.ppu.cycle_counter = v as i32,
        },
        Row {
            name: "ppu.stat_drop_dot",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: 1025,
            set: |g, v| g.ppu.stat_drop_dot = v as i32,
        },
        Row {
            name: "ppu.tdsel_addr",
            cart: "",
            width: 4,
            a: 0x1001,
            b: 0x1002,
            bad: (1 << 26) + 1,
            set: |g, v| g.ppu.tdsel_addr = v as i32,
        },
        Row { name: "apu.tick_phase", cart: "", width: 1, a: 0, b: 1, bad: 200, set: |g, v| g.apu.tick_phase = v as _ },
        Row { name: "apu.noise_phase", cart: "", width: 1, a: 0, b: 1, bad: 200, set: |g, v| g.apu.noise_phase = v as _ },
        Row {
            name: "ch1.sweep_load_kind",
            cart: "",
            width: 1,
            a: 1,
            b: 2,
            bad: 6,
            set: |g, v| g.apu.channel1.sweep_load_kind = v as u8,
        },
        Row {
            name: "scheduler.current_speed",
            cart: "",
            width: 1,
            a: 0,
            b: 1,
            bad: 2,
            set: |g, v| g.scheduler.current_speed = v as u8,
        },
        Row {
            name: "mbc3.rtc_halt_remaining",
            cart: "mbc3",
            width: 8,
            a: 1,
            b: 2,
            bad: gb::RTC_SECOND_CYCLES as i64 + 1,
            set: |g, v| g.cartridge.mbc3().rtc_halt_remaining = v as isize,
        },
        Row { name: "mbc6.ram_bank_a", cart: "mbc6", width: 1, a: 1, b: 2, bad: 8, set: |g, v| g.cartridge.mbc6().ram_bank_a = v as u8 },
        Row { name: "mbc6.ram_bank_b", cart: "mbc6", width: 1, a: 1, b: 2, bad: 8, set: |g, v| g.cartridge.mbc6().ram_bank_b = v as u8 },
        Row {
            name: "mbc6.flash_cmd_step",
            cart: "mbc6",
            width: 8,
            a: 1,
            b: 2,
            bad: 6,
            set: |g, v| g.cartridge.mbc6().flash_cmd_step = v as isize,
        },
        Row {
            name: "mbc6.flash_program_addr",
            cart: "mbc6",
            width: 8,
            a: 1,
            b: 2,
            bad: gb::MBC6_FLASH_LEN as i64,
            set: |g, v| g.cartridge.mbc6().flash_program_addr = v as isize,
        },
        Row {
            name: "camera.capture_cycles_left",
            cart: "camera",
            width: 8,
            a: 1,
            b: 2,
            bad: (1 << 24) + 1,
            set: |g, v| g.cartridge.camera().capture_cycles_left = v as isize,
        },
        Row { name: "tama5.reg_index", cart: "tama5", width: 1, a: 1, b: 2, bad: 16, set: |g, v| g.cartridge.tama5().reg_index = v as u8 },
        Row {
            name: "sgb.attr",
            cart: "",
            width: 1,
            a: 1,
            b: 2,
            bad: 4,
            set: |g, v| {
                if g.sgb.is_none() {
                    g.sgb = Some(Box::new(gb::new_sgb_state()));
                }
                g.sgb.as_mut().unwrap().attr[7] = v as u8
            },
        },
    ]
}

fn gba_rows() -> Vec<Row<Gba>> {
    vec![
        Row { name: "pipeline.pos", cart: "", width: 1, a: 0, b: 1, bad: 2, set: |g, v| g.cpu.pipeline.pos = v as usize },
        Row { name: "pipeline.size", cart: "", width: 1, a: 1, b: 2, bad: 3, set: |g, v| g.cpu.pipeline.size = v as usize },
        Row { name: "bus.cycles", cart: "", width: 4, a: 1, b: 2, bad: 1233, set: |g, v| g.bus.cycles = v as isize },
        Row { name: "bus.pf_count", cart: "", width: 1, a: 1, b: 2, bad: 9, set: |g, v| g.bus.pf_count = v as i8 },
        Row {
            name: "rtc.buffer.size",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: 65,
            set: |g, v| g.bus.gpio.rtc.buffer.size = v as _,
        },
        Row { name: "rtc.wday_bias", cart: "", width: 1, a: 1, b: 2, bad: 7, set: |g, v| g.bus.gpio.rtc.wday_bias = v as _ },
        Row {
            name: "ppu.bgref_int",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: (1 << 28) + 1,
            set: |g, v| g.ppu.bgref_int[1][1] = v as i32,
        },
        Row {
            name: "ppu.mosaic_bgref_int",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: (1 << 28) + 1,
            set: |g, v| g.ppu.mosaic_bgref_int[1][0] = v as i32,
        },
        Row { name: "channel1.shift", cart: "", width: 1, a: 1, b: 2, bad: 8, set: |g, v| g.apu.channel1.shift = v as u8 },
        Row { name: "channel1.duty", cart: "", width: 1, a: 1, b: 2, bad: 4, set: |g, v| g.apu.channel1.duty = v as u8 },
        Row {
            name: "channel1.frequency",
            cart: "",
            width: 2,
            a: 1,
            b: 2,
            bad: 0x800,
            set: |g, v| g.apu.channel1.frequency = v as u16,
        },
        Row { name: "channel2.duty", cart: "", width: 1, a: 1, b: 2, bad: 4, set: |g, v| g.apu.channel2.duty = v as u8 },
        Row {
            name: "channel2.frequency",
            cart: "",
            width: 2,
            a: 1,
            b: 2,
            bad: 0x800,
            set: |g, v| g.apu.channel2.frequency = v as u16,
        },
        Row {
            name: "channel3.wave_ram_bank",
            cart: "",
            width: 1,
            a: 0,
            b: 1,
            bad: 2,
            set: |g, v| g.apu.channel3.wave_ram_bank = v as u8,
        },
        Row {
            name: "channel3.frequency",
            cart: "",
            width: 2,
            a: 1,
            b: 2,
            bad: 0x800,
            set: |g, v| g.apu.channel3.frequency = v as u16,
        },
        Row {
            name: "channel4.clock_shift",
            cart: "",
            width: 1,
            a: 1,
            b: 2,
            bad: 16,
            set: |g, v| g.apu.channel4.clock_shift = v as u8,
        },
        Row {
            name: "fifo.position",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: 32,
            set: |g, v| g.apu.dma_channels.positions[1] = v as _,
        },
        Row { name: "fifo.size", cart: "", width: 4, a: 1, b: 2, bad: 33, set: |g, v| g.apu.dma_channels.sizes[0] = v as _ },
        Row { name: "flash.bank", cart: "FLASH_V", width: 1, a: 0, b: 1, bad: 1, set: |g, v| g.storage.flash().bank = v as u8 },
        Row {
            name: "eeprom.size",
            cart: "EEPROM_V",
            width: 1,
            a: 2,
            b: 1,
            bad: 3,
            set: |g, v| {
                g.storage.eeprom().eeprom_size =
                    if v == 1 { Some(gba::EepromSize::Kbit4) } else { Some(gba::EepromSize::Kbit64) }
            },
        },
        Row {
            name: "eeprom.buffer.size",
            cart: "EEPROM_V",
            width: 4,
            a: 1,
            b: 2,
            bad: 65,
            set: |g, v| g.storage.eeprom().buffer.size = v as usize,
        },
        Row {
            name: "eeprom.address",
            cart: "EEPROM_V",
            width: 4,
            a: 1,
            b: 2,
            bad: 0x400,
            set: |g, v| g.storage.eeprom().address = v as u32,
        },
        Row {
            name: "eeprom.ignored_reads",
            cart: "EEPROM_V",
            width: 4,
            a: 1,
            b: 2,
            bad: 5,
            set: |g, v| g.storage.eeprom().ignored_reads = v as _,
        },
        Row {
            name: "eeprom.read_bits",
            cart: "EEPROM_V",
            width: 4,
            a: 1,
            b: 2,
            bad: 64,
            set: |g, v| g.storage.eeprom().read_bits = v as _,
        },
        Row {
            name: "eeprom.wrote_bits",
            cart: "EEPROM_V",
            width: 4,
            a: 1,
            b: 2,
            bad: 64,
            set: |g, v| g.storage.eeprom().wrote_bits = v as _,
        },
        Row {
            name: "pending.sram_reads",
            cart: "",
            width: 4,
            a: 1,
            b: 2,
            bad: gba::SRAM_LOAD_READS as i64 + 1,
            set: |g, v| g.storage.pending().sram_reads = v as isize,
        },
        Row { name: "bus.dma_held", cart: "", width: 4, a: 1, b: 2, bad: (1 << 26) + 1, set: |g, v| g.bus.dma_held = v as isize },
        Row { name: "bus.lw_waits", cart: "", width: 4, a: 1, b: 2, bad: 1024, set: |g, v| g.bus.lw_waits = v as isize },
        Row { name: "mmio.postflg", cart: "", width: 1, a: 0, b: 1, bad: 2, set: |g, v| g.mmio.postflg = v as u8 },
        Row { name: "ppu.frame", cart: "", width: 4, a: 1, b: 2, bad: (1 << 20) + 1, set: |g, v| g.ppu.frame = v as _ },
    ]
}

fn coverage(core: &str, path: &str, seen: &BTreeSet<&'static str>, elsewhere: &[&str]) {
    let names = checked_names(path);
    let missing: Vec<&String> =
        names.iter().filter(|n| !seen.contains(n.as_str()) && !elsewhere.contains(&n.as_str())).collect();
    check(missing.is_empty(), &format!("every {core} check_range has a row here (missing: {missing:?})"));
}

fn main() {
    println!("GB: each range-checked state field, past its range");
    let seen_gb = poke::<Gb>(&gb_rows(), &gb_cart);
    println!("GBA: each range-checked state field, past its range");
    let seen_gba = poke::<Gba>(&gba_rows(), &gba_cart);
    coverage("GB", &format!("{CORE}/gb/savestate.rs"), &seen_gb, &[]);
    coverage("GBA", &format!("{CORE}/gba/savestate.rs"), &seen_gba, &[]);
    // the scheduler's check is shared; the GB rows reach it
    coverage("scheduler", &format!("{CORE}/common/scheduler.rs"), &seen_gb, &[]);
    for k in ["mbc3", "mbc6", "camera", "tama5"] {
        let _ = std::fs::remove_file(std::env::temp_dir().join(format!("dingbat_state_fields_{k}.gb")));
    }
    for m in ["FLASH_V", "EEPROM_V"] {
        let _ = std::fs::remove_file(std::env::temp_dir().join(format!("dingbat_state_fields_{m}.gba")));
    }
    let n = FAILURES.get();
    if n > 0 {
        println!("{n} check(s) FAILED");
        std::process::exit(1);
    }
    println!("all passed");
}
