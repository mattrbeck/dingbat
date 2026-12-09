//! Unit tests for MBC3 / MBC30 banking (gb/mbc/mbc3). Pan Docs, "MBC3": the
//! MBC30 (Japanese Pokemon Crystal) drives 8 ROM-bank bits (256 banks, 4 MiB)
//! and 3 RAM-bank bits (8 banks, 64 KiB; header RAM-size code $05) where MBC3
//! drives 7 and 2. Synthetic carts, every bank stamped with its own number,
//! built through load_cartridge as a real file would be, and a 64 KiB battery
//! save and a save state that must keep the high banks.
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

/// 32 KiB << rom_code of ROM, byte $0000 of every 16 KiB bank = its number
/// (as both test ROMs lay it out), cart type and RAM code in the header.
fn make_rom(dir: &str, name: &str, rom_code: u8, ram_code: u8, cart_type: u8) -> String {
    let size = 0x8000usize << rom_code as usize;
    let mut rom = vec![0u8; size];
    for bank in 0..size / 0x4000 {
        rom[bank * 0x4000] = (bank & 0xFF) as u8;
        rom[bank * 0x4000 + 1] = (bank >> 8) as u8;
    }
    rom[0x0147] = cart_type;
    rom[0x0148] = rom_code;
    rom[0x0149] = ram_code;
    let result = format!("{}/{}.gb", dir, name);
    std::fs::write(&result, rom).unwrap();
    result
}

// PORT: Nim calls mbc_write on a bare cartridge (gb_ref nil); the Rust
// mbc_write takes the machine, so each bare cart sits in a default `Gb` that
// nothing else touches.
fn cart_host(c: Mbc) -> Box<Gb> {
    let mut h: Box<Gb> = Box::default();
    h.cartridge = c;
    h
}

/// Select `bank` through $2000-$3FFF and read the stamp at $4000, through
/// both the method and the flat-ROM fast path read_byte takes.
fn rom_bank_read(c: &mut Gb, bank: isize) -> isize {
    mbc_write(c, 0x2000, bank as u8);
    mbc_sync_rom_map(&mut c.cartridge);
    let slow = mbc_read(&mut c.cartridge, 0x4000) as isize | ((mbc_read(&mut c.cartridge, 0x4001) as isize) << 8);
    let fast =
        mbc_read_rom_hi(&mut c.cartridge, 0x4000) as isize | ((mbc_read_rom_hi(&mut c.cartridge, 0x4001) as isize) << 8);
    if slow != fast {
        return -1;
    }
    slow
}

fn fill_ram_banks(c: &mut Gb, n: isize) {
    mbc_write(c, 0x0000, 0x0A);
    for b in 0..n {
        mbc_write(c, 0x4000, b as u8);
        mbc_write(c, 0xA000, (0x40 + b) as u8);
        mbc_write(c, 0xBFFF, (0x80 + b) as u8);
    }
}

fn create_temp_dir(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let p = std::env::temp_dir().join(format!("{}{}_{}", prefix, std::process::id(), nanos));
    std::fs::create_dir_all(&p).unwrap();
    p.to_string_lossy().into_owned()
}

fn main() {
    let dir = create_temp_dir("dingbat_mbc3_");

    println!("=== MBC30: 4 MiB ROM, 64 KiB RAM ===");
    {
        let mut c = cart_host(load_cartridge(&make_rom(&dir, "mbc30", 0x07, 0x05, 0x13)).unwrap());
        check(matches!(c.cartridge.kind, MbcKind::Mbc3(_)), "cart type $13 loads as MBC3");
        check(c.cartridge.rom.len() == 0x400000, "4 MiB ROM image");
        check(c.cartridge.ram.len() == 0x10000, "header RAM code $05 = 64 KiB");
        let mut ok = true;
        for bank in 1..=255 {
            if rom_bank_read(&mut c, bank) != bank {
                ok = false;
            }
        }
        check(ok, "ROM banks $01-$FF each map their own bank (8-bit bank register)");
        check(rom_bank_read(&mut c, 0) == 1, "bank 0 written selects bank 1");
        check(rom_bank_read(&mut c, 0x80) == 0x80, "bank $80 is not folded onto bank 0");
        fill_ram_banks(&mut c, 8);
        ok = true;
        for b in 0..8 {
            mbc_write(&mut c, 0x4000, b as u8);
            if mbc_read(&mut c.cartridge, 0xA000) != (0x40 + b) as u8
                || mbc_read(&mut c.cartridge, 0xBFFF) != (0x80 + b) as u8
            {
                ok = false;
            }
        }
        check(ok, "RAM banks 0-7 are eight distinct 8 KiB banks");
        check(
            c.cartridge.ram[7 * 0x2000] == 0x47 && c.cartridge.ram[0xFFFF] == 0x87,
            "RAM bank 7 is the image's last 8 KiB (the .sav layout)",
        );
        mbc_write(&mut c, 0x4000, 0x0D);
        check(mbc_read(&mut c.cartridge, 0xA000) == 0xFF, "RAM bank $0D (no RTC register) reads open bus");
        mbc_write(&mut c, 0x4000, 0x08);
        check(mbc_read(&mut c.cartridge, 0xA000) == 0xFF, "no RTC on type $13: $08 reads open bus");
    }

    println!("=== MBC3: 2 MiB ROM, 32 KiB RAM ===");
    {
        let mut c = cart_host(load_cartridge(&make_rom(&dir, "mbc3", 0x06, 0x03, 0x13)).unwrap());
        check(c.cartridge.ram.len() == 0x8000, "header RAM code $03 = 32 KiB");
        let mut ok = true;
        for bank in 1..=127 {
            if rom_bank_read(&mut c, bank) != bank {
                ok = false;
            }
        }
        check(ok, "ROM banks $01-$7F each map their own bank");
        check(rom_bank_read(&mut c, 0x85) == 5, "bit 7 is not wired: $85 selects bank 5");
        fill_ram_banks(&mut c, 4);
        mbc_write(&mut c, 0x4000, 0x04);
        mbc_write(&mut c, 0xA000, 0x99);
        check(mbc_read(&mut c.cartridge, 0xA000) == 0xFF, "RAM bank 4 reads open bus on a 32 KiB MBC3");
        mbc_write(&mut c, 0x4000, 0x00);
        check(mbc_read(&mut c.cartridge, 0xA000) == 0x40, "and a write there does not reach bank 0");
    }

    println!("=== MBC30 64 KiB battery save ===");
    {
        let path = make_rom(&dir, "mbc30bat", 0x07, 0x05, 0x13);
        let mut c = cart_host(load_cartridge(&path).unwrap());
        fill_ram_banks(&mut c, 8);
        mbc_write(&mut c, 0x0000, 0x00); // RAM disable flushes the battery file
        let sav = change_file_ext(&path, ".sav");
        check(
            std::path::Path::new(&sav).is_file() && std::fs::metadata(&sav).map(|m| m.len()).unwrap_or(0) == 0x10000,
            "the .sav is the full 64 KiB",
        );
        let mut c2 = cart_host(load_cartridge(&path).unwrap());
        mbc_write(&mut c2, 0x0000, 0x0A);
        mbc_write(&mut c2, 0x4000, 0x07);
        check(
            mbc_read(&mut c2.cartridge, 0xA000) == 0x47 && mbc_read(&mut c2.cartridge, 0xBFFF) == 0x87,
            "bank 7 comes back from the .sav",
        );
    }

    println!("=== MBC30 save state ===");
    {
        let path = make_rom(&dir, "mbc30state", 0x07, 0x05, 0x13);
        let mut gb = new_gb("", &path, true, false, false, false).unwrap();
        post_init(&mut gb);
        gb.cartridge.sav_path = String::new();
        fill_ram_banks(&mut gb, 8);
        mbc_write(&mut gb, 0x2000, 0xC3);
        mbc_write(&mut gb, 0x4000, 0x06);
        mbc_sync_rom_map(&mut gb.cartridge);
        let state = state_bytes(&mut gb, false);
        let mut gb2 = new_gb("", &path, true, false, false, false).unwrap();
        post_init(&mut gb2);
        gb2.cartridge.sav_path = String::new();
        check(load_state_bytes(&mut gb2, &state), "state loads");
        check(mbc_read_rom_hi(&mut gb2.cartridge, 0x4000) == 0xC3, "ROM bank $C3 is mapped after the load (fast path)");
        check(mbc_read(&mut gb2.cartridge, 0xA000) == 0x46, "RAM bank 6 is selected after the load");
        mbc_write(&mut gb2, 0x4000, 0x07);
        check(mbc_read(&mut gb2.cartridge, 0xBFFF) == 0x87, "RAM bank 7's contents are in the state");
    }

    let _ = std::fs::remove_dir_all(&dir);
    if failures.get() > 0 {
        println!("{} failure(s)", failures.get());
        std::process::exit(1);
    }
    println!("all passed");
}
