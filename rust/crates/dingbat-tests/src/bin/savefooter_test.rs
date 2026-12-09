//! Unit tests for GB battery-save RTC/mapper footers (gb/gb). A footer in the
//! MBC3 layout dingbat writes (shared with the VBA/BGB save format) must
//! round-trip exactly and catch up by the wall time since the dump; anything
//! after the RAM that is NOT a known footer (a save padded to a power of two,
//! a foreign layout) must be ignored, because parsing padding as a clock
//! walks the RTC through five decades of catch-up and sets the sticky
//! day-overflow flag.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::gb::*;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}", msg);
        failures.set(failures.get() + 1);
    }
}

const NOW: i64 = 1_755_000_000i64; // a fixed "today" for the frozen deterministic clock

/// Minimal 32 KiB cartridge: only the header bytes the loader reads matter.
fn make_rom(dir: &str, name: &str, cart_type: u8) -> String {
    let mut rom = vec![0u8; 0x8000];
    rom[0x0147] = cart_type;
    rom[0x0149] = 0x03; // 32 KiB RAM
    let result = format!("{}/{}.gb", dir, name);
    std::fs::write(&result, rom).unwrap();
    result
}

fn boot(rom_path: &str) -> Box<Gb> {
    new_gb("", rom_path, true, false, false, false).unwrap()
}

fn add_u32(s: &mut Vec<u8>, v: u32) {
    for i in 0..=3 {
        s.push(((v >> (8 * i)) & 0xFF) as u8);
    }
}

fn ram_image() -> Vec<u8> {
    let mut result = vec![0u8; 0x8000];
    for i in 0..result.len() {
        result[i] = ((i * 3 + 7) & 0xFF) as u8;
    }
    result
}

fn mbc3_footer(live: [u8; 5], latched: [u8; 5], ts: i64, ts_bytes: isize) -> Vec<u8> {
    let mut result = Vec::new();
    for v in live {
        add_u32(&mut result, v as u32);
    }
    for v in latched {
        add_u32(&mut result, v as u32);
    }
    for i in 0..ts_bytes {
        result.push((((ts as u64) >> (8 * i)) & 0xFF) as u8);
    }
    result
}

fn create_temp_dir(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let p = std::env::temp_dir().join(format!("{}{}_{}", prefix, std::process::id(), nanos));
    std::fs::create_dir_all(&p).unwrap();
    p.to_string_lossy().into_owned()
}

fn cat(a: Vec<u8>, b: Vec<u8>) -> Vec<u8> {
    let mut r = a;
    r.extend_from_slice(&b);
    r
}

fn main() {
    let dir = create_temp_dir("dingbat_savefooter_");

    println!("=== MBC3 RTC footer ===");

    enable_deterministic_gb_rtc(NOW);

    {
        // dingbat's own save -> load round-trips exactly (48-byte footer)
        let rom = make_rom(&dir, "roundtrip", 0x10); // MBC3+TIMER+RAM+BATTERY
        let mut gb1 = boot(&rom);
        let cart1 = &mut gb1.cartridge;
        cart1.mbc3().rtc_live = [7u8, 8, 9, 10, 0];
        cart1.mbc3().rtc_latched = [1u8, 2, 3, 4, 0];
        cart1.ram_dirty = true;
        mbc_save(cart1);
        let mut gb2 = boot(&rom);
        let cart2 = gb2.cartridge.mbc3_ref();
        check(
            cart2.rtc_live == [7u8, 8, 9, 10, 0] && cart2.rtc_latched == [1u8, 2, 3, 4, 0],
            "own 48-byte footer round-trips with no drift at the same instant",
        );
    }

    {
        // a 48-byte footer dumped 1d 1h 1m 1s ago catches up by exactly that
        let rom = make_rom(&dir, "catchup48", 0x10);
        std::fs::write(
            change_file_ext(&rom, "sav"),
            cat(ram_image(), mbc3_footer([5u8, 10, 3, 100, 0], [1u8, 2, 3, 4, 5], NOW - 90061, 8)),
        )
        .unwrap();
        let gb = boot(&rom);
        let cart = &gb.cartridge;
        check(
            cart.mbc3_ref().rtc_live == [6u8, 11, 4, 101, 0],
            &format!(
                "48-byte footer: 90061 s of catch-up lands on 6/11/4/101 (got {:?})",
                cart.mbc3_ref().rtc_live
            ),
        );
        check(cart.mbc3_ref().rtc_latched == [1u8, 2, 3, 4, 5], "latched registers load as stated, un-caught-up");
        check(cart.ram[100] == ((100 * 3 + 7) & 0xFF) as u8, "RAM loads alongside the footer");
    }

    {
        // the old 32-bit-VBA 44-byte variant parses too
        let rom = make_rom(&dir, "catchup44", 0x10);
        std::fs::write(
            change_file_ext(&rom, "sav"),
            cat(ram_image(), mbc3_footer([5u8, 10, 3, 100, 0], [0u8, 0, 0, 0, 0], NOW - 90061, 4)),
        )
        .unwrap();
        let gb = boot(&rom);
        let cart = &gb.cartridge;
        check(
            cart.mbc3_ref().rtc_live == [6u8, 11, 4, 101, 0],
            &format!("44-byte footer: same catch-up (got {:?})", cart.mbc3_ref().rtc_live),
        );
    }

    {
        // a save padded to 64 KiB is NOT a footer: clock stays at power-on
        let rom = make_rom(&dir, "padded", 0x10);
        std::fs::write(change_file_ext(&rom, "sav"), cat(ram_image(), vec![0u8; 0x8000])).unwrap();
        let gb = boot(&rom);
        let cart = &gb.cartridge;
        check(
            cart.mbc3_ref().rtc_live == [0u8, 0, 0, 0, 0],
            &format!("zero-padded tail leaves the RTC at power-on (got {:?})", cart.mbc3_ref().rtc_live),
        );
        check(
            (cart.mbc3_ref().rtc_live[4] & 0x80) == 0,
            "…and the sticky day-overflow flag is NOT set by a 1970 'catch-up'",
        );
        check(cart.ram[100] == ((100 * 3 + 7) & 0xFF) as u8, "RAM still loads from a padded file");
    }

    {
        // an exactly-48-byte ZEROED footer: registers load, but no 1970 catch-up
        let rom = make_rom(&dir, "zerofooter", 0x10);
        std::fs::write(
            change_file_ext(&rom, "sav"),
            cat(ram_image(), mbc3_footer([0u8, 0, 0, 0, 0], [0u8, 0, 0, 0, 0], 0, 8)),
        )
        .unwrap();
        let gb = boot(&rom);
        let cart = &gb.cartridge;
        check(
            cart.mbc3_ref().rtc_live == [0u8, 0, 0, 0, 0] && (cart.mbc3_ref().rtc_live[4] & 0x80) == 0,
            "zeroed timestamp keeps the stated registers and skips five decades of catch-up",
        );
    }

    {
        // a foreign-length tail (neither 44 nor 48) is ignored
        let rom = make_rom(&dir, "foreign", 0x10);
        std::fs::write(change_file_ext(&rom, "sav"), cat(ram_image(), vec![0u8; 30])).unwrap();
        let gb = boot(&rom);
        let cart = &gb.cartridge;
        check(cart.mbc3_ref().rtc_live == [0u8, 0, 0, 0, 0], "a 30-byte tail is not parsed as a footer");
    }

    println!("=== HuC3 footer ===");

    {
        // a HuC3 save padded with 0xFF must not be misread as dingbat's layout
        let rom = make_rom(&dir, "huc3pad", 0xFE);
        let mut pad = vec![0u8; 0x8000];
        for i in 0..pad.len() {
            pad[i] = 0xFF;
        }
        std::fs::write(change_file_ext(&rom, "sav"), cat(ram_image(), pad)).unwrap();
        let gb = boot(&rom);
        let cart = &gb.cartridge;
        check(
            nyb3(cart, HUC3_CLOCK) < 1440,
            &format!("padded tail leaves a valid minute-of-day (got {})", nyb3(cart, HUC3_CLOCK)),
        );
    }

    let _ = std::fs::remove_dir_all(&dir);

    if failures.get() > 0 {
        println!("{} check(s) FAILED", failures.get());
        std::process::exit(1);
    }
    println!("all checks passed");
}
