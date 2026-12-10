//! Port of tests/nds_slot2_test.nim: the GBA slot (slot 2): the device models
//! in nds/io/slot2 driven directly (open bus, Rumble Pak, Expansion Pak, a GBA
//! cart's SRAM / FLASH / EEPROM / GPIO), then our probe ROM
//! (tests/nds/src/slot2_probe, built by tests/nds/tools/build_slot2.sh) run
//! under each device with its 82 result words checked. docs/nds/slot2.md
//! lists the words and which of them the reference runs agree with.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::types::StorageType::*;
use dingbat_core::nds::nds::{insert_slot2, new_nds, run_frame};
use dingbat_core::nds::slot2::*;
use dingbat_core::nds::types::*;
use std::cell::Cell;
use std::path::Path;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}{}", msg, if detail.len() > 0 { format!("  ({})", detail) } else { String::new() });
        failures.set(failures.get() + 1);
    }
}

fn hex(v: u32) -> String {
    format!("0x{:08X}", v)
}

/// A synthetic GBA ROM: halfword i holds i xor 0x5A5A, a header with game
/// code "TEST", maker "01", 96h, and `lib` (a backup library ID) at 1000h.
fn gba_rom(size: isize, lib: &str) -> Vec<u8> {
    let mut result = vec![0u8; size as usize];
    for i in 0..(size / 2) as usize {
        let v = (i as u16) ^ 0x5A5A;
        result[2 * i] = v as u8;
        result[2 * i + 1] = (v >> 8) as u8;
    }
    for i in 0xA0..0xC0 {
        result[i] = 0;
    }
    for (i, c) in "TEST".bytes().enumerate() {
        result[0xAC + i] = c;
    }
    result[0xB0] = b'0';
    result[0xB1] = b'1';
    result[0xB2] = 0x96;
    for (i, c) in lib.bytes().enumerate() {
        result[0x1000 + i] = c;
    }
    result
}

fn rom16(r: &[u8], off: isize) -> u32 {
    (r[off as usize] as u32) | ((r[(off + 1) as usize] as u32) << 8)
}

fn cart(s: &mut Slot2) -> &mut GbaCart {
    // PORT: Nim's `s.gba_cart` is a ptr (nil without a cart); here every use
    // has a cart inserted.
    gba_cart(s).unwrap()
}

// ---------------------------------------------------------------------------
// Device level

fn open_bus() {
    println!("empty slot");
    let mut s = new_slot2();
    let s = &mut s;
    check(
        rom_read16(s, 0x0800_ABCEu32, 6) == 0x55E7 && rom_read16(s, 0x0800_ABCEu32, 8) == 0x55E7,
        "6 / 8 cycles: address/2",
        "",
    );
    check(rom_read16(s, 0x0800_ABCEu32, 10) == 0xFFEF, "10 cycles: address/2 OR FE08h", "");
    check(rom_read16(s, 0x0800_ABCEu32, 18) == 0xFFFF, "18 cycles: FFFFh", "");
    check(ram_read8(s, 0x0A00_1234u32) == 0xFF, "SRAM region FFh", "");
    check(
        gba_header_info(s) == [0xFFu8, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
        "boot info for no cart: FFh, the flags byte 00h (the real firmware's)",
        "",
    );
}

fn rumble_pak() {
    println!("Rumble Pak");
    let mut s = new_slot2();
    let s = &mut s;
    insert_rumble_pak(s);
    let mut ok = 0;
    for i in 0u32..0x1000 {
        if rom_read16(s, 0x0800_0000u32 + i * 2, 6) == (i & 0xFFFD) {
            ok += 1;
        }
    }
    check(ok == 0x1000, "GBATEK detection loop at 6 cycles: every halfword reads (i AND FFFDh)", &format!("{}", ok));
    check(
        rom_read16(s, 0x0800_0000u32, 18) == 0xFFFD,
        "18 cycles (the libnds detection setting): 0x08000000 reads FFFDh",
        "",
    );
    check((rom_read16(s, 0x0800_00B2u32, 18) & 0xFF) != 0x96, "no GBA header (B2h is not 96h)", "");
    check(rumble(s) == 0, "still before any write", "");
    rom_write(s, 0x0800_1000u32, 2, 16);
    end_frame(s);
    check(rumble(s) == 64, "one latch change in a frame: light", &format!("{}", rumble(s)));
    for i in 0..6 {
        rom_write(s, 0x0800_1000u32, ((i & 1) * 2) as u32, 16);
    }
    end_frame(s);
    check(rumble(s) == 255, "many changes: full strength", &format!("{}", rumble(s)));
    rom_write(s, 0x0800_1000u32, 2, 16); // the latch is already 1: no change
    end_frame(s);
    check(rumble(s) == 0, "no change in a frame: still", "");
}

fn expansion_pak() {
    println!("Memory Expansion Pak");
    let mut s = new_slot2();
    let s = &mut s;
    insert_expansion_pak(s);
    check(
        rom_read16(s, 0x0800_00B2u32, 10) == 0x0000
            && rom_read16(s, 0x0800_00B6u32, 10) == 0x2424
            && rom_read16(s, 0x0800_00BEu32, 10) == 0x7FFF,
        "header ID bytes B0h-BFh",
        "",
    );
    check(rom_read16(s, 0x0800_0000u32, 10) == 0xFFFF, "rest of the ROM region FFFFh", "");
    rom_write(s, 0x0900_0000u32, 0x1234, 16);
    check(rom_read16(s, 0x0900_0000u32, 10) == 0x1234, "starts unlocked: a write sticks", "");
    rom_write(s, 0x0824_0000u32, 0, 16);
    check(rom_read16(s, 0x0900_0000u32, 10) == 0xFFFF, "locked: RAM reads FFFFh", "");
    rom_write(s, 0x0900_0000u32, 0x9999, 16);
    rom_write(s, 0x0824_0000u32, 1, 16);
    check(rom_read16(s, 0x0900_0000u32, 10) == 0x1234, "a locked write is dropped", "");
    rom_write(s, 0x0900_0001u32, 0xAB, 8);
    check(rom_read16(s, 0x0900_0000u32, 10) == 0x1234, "byte stores do nothing", "");
    rom_write(s, 0x097F_FFFEu32, 0xBEEF, 16);
    check(
        rom_read16(s, 0x097F_FFFEu32, 10) == 0xBEEF && rom_read16(s, 0x0980_0000u32, 10) == 0xFFFF,
        "8 MB at 0x09000000, nothing past it",
        "",
    );
}

fn cmd(s: &mut Slot2, c: u8) {
    ram_write8(s, 0x0A00_5555u32, 0xAA);
    ram_write8(s, 0x0A00_2AAAu32, 0x55);
    ram_write8(s, 0x0A00_5555u32, c);
}

fn gba_flash() {
    println!("GBA cart: FLASH 128K");
    let mut s = new_slot2();
    let s = &mut s;
    let rom = gba_rom(0x10_0000, "FLASH1M_V103");
    let mut sav = vec![0u8; 0x20000];
    for b in sav.iter_mut() {
        *b = 0xFF;
    }
    sav[0x12345] = 0x42;
    insert_gba(s, rom.clone(), sav);
    check(
        cart(s).save_type == stFLASH1M && cart(s).save.len() == 0x20000,
        "FLASH1M_V -> 128 KB FLASH",
        &format!("{:?}", cart(s).save_type),
    );
    check(rom_read16(s, 0x0800_0100u32, 10) == rom16(&rom, 0x100), "ROM halfword", "");
    check(
        rom_read16(s, 0x0810_0002u32, 6) == 0x0001 && rom_read16(s, 0x0810_0002u32, 10) == 0xFE09,
        "past the ROM: open bus as for an empty slot",
        "",
    );
    cmd(s, 0x90);
    check((ram_read8(s, 0x0A00_0000u32) | (ram_read8(s, 0x0A00_0001u32) << 8)) == 0x1362, "ID mode: Sanyo 1362h", "");
    cmd(s, 0xF0);
    cmd(s, 0xB0);
    ram_write8(s, 0x0A00_0000u32, 1);
    check(ram_read8(s, 0x0A00_2345u32) == 0x42, "bank 1 reads the second 64 KB", "");
    cmd(s, 0xA0);
    ram_write8(s, 0x0A00_0010u32, 0x5A);
    check(cart(s).save[0x10010] == 0x5A && cart(s).dirty, "byte program into bank 1", "");
    cmd(s, 0x80);
    ram_write8(s, 0x0A00_5555u32, 0xAA);
    ram_write8(s, 0x0A00_2AAAu32, 0x55);
    ram_write8(s, 0x0A00_0000u32, 0x30);
    check(cart(s).save[0x10010] == 0xFF && cart(s).save[0x12345] == 0x42, "4 KB sector erase", "");
    check(
        gba_header_info(s) == [0u8, 0, 0, 0, 0, 0, b'0', b'1', b'T', b'E', b'S', b'T'],
        "boot info: header BEh, B5h-B7h, flags, maker, game code",
        "",
    );
}

fn gba_sram() {
    println!("GBA cart: SRAM");
    let mut s = new_slot2();
    let s = &mut s;
    insert_gba(s, gba_rom(0x8_0000, "SRAM_V113"), Vec::new());
    check(cart(s).save_type == stSRAM && cart(s).save.len() == 0x8000, "SRAM_V -> 32 KB SRAM", "");
    ram_write8(s, 0x0A00_7FFFu32, 0x77);
    check(
        ram_read8(s, 0x0A00_7FFFu32) == 0x77 && ram_read8(s, 0x0A01_7FFFu32) == 0x77,
        "write / read back, repeating every 64 KB",
        "",
    );
}

fn send(s: &mut Slot2, bits: &[isize]) {
    for &b in bits {
        rom_write(s, 0x0900_0000u32, b as u32, 16);
    }
}

fn bits_of(v: u64, n: isize) -> Vec<isize> {
    let mut result = Vec::new();
    for i in (0..=n - 1).rev() {
        result.push(((v >> i) & 1) as isize);
    }
    result
}

fn gba_eeprom() {
    println!("GBA cart: EEPROM");
    let mut s = new_slot2();
    let s = &mut s;
    insert_gba(s, gba_rom(0x10_0000, "EEPROM_V124"), Vec::new());
    check(cart(s).save_type == stEEPROM, "EEPROM_V -> EEPROM", "");
    // 64 Kbit: write block 5 (10, 14-bit address, 64 data bits, 0)
    let data = 0x0123_4567_89AB_CDEFu64;
    send(s, &[vec![1, 0], bits_of(5, 14), bits_of(data, 64), vec![0]].concat());
    check(rom_read16(s, 0x0900_0000u32, 10) == 1, "ready after the write", "");
    check(
        cart(s).save.len() == 0x2000 && cart(s).save[40] == 0x01 && cart(s).save[47] == 0xEF,
        "81-bit write: 64 Kbit chip, block 5 stored MSB first",
        "",
    );
    send(s, &[vec![1, 1], bits_of(5, 14), vec![0]].concat());
    let mut got = 0u64;
    for i in 0..68 {
        let b = rom_read16(s, 0x0900_0000u32, 10) & 1;
        if i >= 4 {
            got = (got << 1) | (b as u64);
        }
    }
    check(got == data, "read back: 4 dummy bits then the 64 data bits", &format!("{:016X}", got));
    check(rom_read16(s, 0x0800_0000u32, 10) == 0x5A5A, "the ROM below 0x09000000 is unaffected", "");
}

fn gba_gpio() {
    println!("GBA cart: GPIO rumble");
    let mut s = new_slot2();
    let s = &mut s;
    insert_gba(s, gba_rom(0x40_0000, "SRAM_V113"), Vec::new());
    let want = rom16(&cart(s).rom, 0xC4);
    check(rom_read16(s, 0x0800_00C4u32, 10) == want, "port write-only: ROM data", "");
    rom_write(s, 0x0800_00C8u32, 1, 16);
    rom_write(s, 0x0800_00C6u32, 8, 16);
    rom_write(s, 0x0800_00C4u32, 8, 16);
    check(rom_read16(s, 0x0800_00C4u32, 10) == 8 && rumble(s) == 255, "bit 3 an output driven high: motor on", "");
    rom_write(s, 0x0800_00C4u32, 0, 16);
    check(rumble(s) == 0, "driven low: off", "");
}

// ---------------------------------------------------------------------------
// The probe ROM

const ROM_DIR: &str = "~/.cache/dingbat-nds/roms";

fn timing(i: usize) -> bool {
    (39..=52).contains(&i) || i == 80 || i == 81
}

// Empty slot. Every word except the timing ones (checked as differences
// below) and 65-67 (boot info: GBATEK's FFh; the reference leaves 0000FFFF,
// 0, 0) agrees with the reference runs.
const EMPTY: [u32; 82] = [
    0x0000FE08u32,
    0x0000FFEF,
    0x0000FFFF,
    0xFE89FE88u32, // 0-3   10 cycles
    0x00000000,
    0x000055E7,
    0x0000FFFF,
    0x00810080, // 4-7   8
    0x00000000,
    0x000055E7,
    0x0000FFFF,
    0x00810080, // 8-11  6
    0x0000FFFF,
    0x0000FFFF,
    0x0000FFFF,
    0xFFFFFFFFu32, // 12-15 18
    0x0000FE08,
    0x0000FFEF,
    0x0000FFFF,
    0xFE89FE88u32, // 16-19 10 + 4
    0x000000FF,
    0x0000FFFF,
    0xFFFFFFFFu32,
    0x000000FF, // 20-23 SRAM
    0x00000000,
    0x00000000,
    0x00000000, // 24-26 ARM9 not owner
    0x0000FE08,
    0x0000FFEF,
    0x00000000,
    0x000055E7, // 27-34 ARM7 owner
    0x00000000,
    0x000055E7,
    0x0000FFFF,
    0x0000FFFF, //
    0x000000FF,
    0x0000608C,
    0x00006080,
    0x00000000, // 35-38
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,          // 39-52 timing
    0x00000800, // 53 rumble loop
    0x00590058,
    0x005B005A,
    0x005D005C,
    0x005F005E, // 54-57 header
    0x00000000,
    0x00000000,
    0x00000000,
    0x00000000,
    0x00000000, // 58-62
    0xFE5FFE5Eu32,
    0x0000FFFF, // 63-64
    0xFFFFFFFFu32,
    0xFFFF00FFu32,
    0xFFFFFFFFu32, // 65-67 boot info (flags 00h)
    0x0000E8FF,
    0x0000607F,
    0x000000FF,
    0x0000FE09, // 68-71
    0x0000FE08,
    0x0000FE09,
    0x0000FE08,
    0x0000FE08,
    0xFE09FE08u32, // 72-76
    0x0000FE6A,
    0xFE6BFE6Au32,
    0xFE6BFE6Au32, // 77-79 GPIO
    0,
    0, // 80-81 timing
];

/// The empty slot with AD1 pulled low: every ROM-region halfword AND FFFDh
/// (the reference instead reads FFFDh everywhere; GBATEK's detection loop
/// only works on this model).
fn rumble_expect() -> [u32; 82] {
    let mut result = EMPTY;
    for i in [
        0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 16, 17, 18, 27, 28, 29, 30, 31, 32, 33, 34, 58, 59, 60, 61, 62, 71, 72,
        73, 74, 75, 77,
    ] {
        result[i] = result[i] & 0xFFFD;
    }
    for i in [3, 7, 11, 15, 19, 54, 55, 56, 57, 63, 76, 78, 79] {
        result[i] = result[i] & 0xFFFDFFFDu32;
    }
    result[53] = 0x1000;
    result
}

/// Every word agrees with the reference runs except the SRAM-region bytes
/// (FFh here, 00h there), the timing and boot info, and 75 (the lock
/// register's address: FFFFh here, 0 there).
fn expansion_expect() -> [u32; 82] {
    let mut result = EMPTY;
    for i in
        [0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 16, 17, 18, 27, 28, 29, 30, 31, 32, 33, 34, 58, 62, 71, 73, 74, 75, 77]
    {
        result[i] = 0xFFFF;
    }
    for i in [3, 7, 11, 15, 19, 56, 63, 78, 79] {
        result[i] = 0xFFFFFFFFu32;
    }
    result[53] = 0;
    result[54] = 0x0000FFFF;
    result[55] = 0x24242400;
    result[57] = 0x7FFFFFFF;
    result[59] = 0x1234;
    result[60] = 0x5678;
    result[61] = 0x5678;
    result[72] = 0x5678;
    result[76] = 0x89ABCDEFu32;
    result
}

fn run_probe(rom: &[u8], kind: Slot2Kind, cart: Vec<u8>) -> Vec<u32> {
    let mut result = Vec::new();
    let mut n = new_nds(rom.to_vec(), Vec::new(), Vec::new(), Vec::new(), false, nbDirect);
    insert_slot2(&mut n, kind, cart, Vec::new());
    for f in 0..30 {
        run_frame(&mut n);
    }
    for i in 0..=82 {
        let o = 0x200100 + 4 * i;
        result.push(
            (n.main_ram[o] as u32)
                | ((n.main_ram[o + 1] as u32) << 8)
                | ((n.main_ram[o + 2] as u32) << 16)
                | ((n.main_ram[o + 3] as u32) << 24),
        );
    }
    result
}

fn check_words(name: &str, got: &[u32], want: &[u32; 82]) {
    let mut bad: Vec<String> = Vec::new();
    for i in 0..82 {
        if !timing(i) && got[i] != want[i] {
            bad.push(format!("{}={} want {}", i, hex(got[i]), hex(want[i])));
        }
    }
    check(bad.len() == 0, &format!("{}: result words", name), &bad.join(", "));
}

/// Bus cycles for 16 loads: each step of the first access time (10, 8, 6,
/// 18) moves 16 loads by 2 cycles each; the second access time does not
/// touch a nonsequential load; SRAM follows its own setting the same way.
fn check_timing(name: &str, r: &[u32]) {
    let d = |a: usize, b: usize| -> isize { r[a] as isize - r[b] as isize };
    check(
        d(39, 40) == 32 && d(40, 41) == 32 && d(42, 39) == 128 && r[43] == r[39] && r[44] == r[41],
        &format!("{}: ARM9 ROM first access 10/8/6/18, second access no effect", name),
        "",
    );
    check(d(45, 46) == 32 && d(46, 47) == 32 && d(48, 45) == 128, &format!("{}: ARM9 SRAM 10/8/6/18", name), "");
    check(
        d(49, 50) == 32 && d(50, 51) == 32 && d(52, 49) == 128,
        &format!("{}: ARM7 ROM first access from its own EXMEMSTAT", name),
        "",
    );
}

fn expand_tilde(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => format!("{}/{}", std::env::var("HOME").unwrap_or_default(), rest),
        None => p.to_string(),
    }
}

fn probe() {
    let path = format!("{}/{}", expand_tilde(ROM_DIR), "slot2_probe.nds");
    if !Path::new(&path).is_file() {
        println!("slot2_probe.nds not built (tests/nds/tools/build_slot2.sh): skipped");
    } else {
        let rom = std::fs::read(&path).unwrap();
        println!("probe: empty slot");
        let e = run_probe(&rom, s2Empty, Vec::new());
        check(e[82] == 0x32544F53u32, "probe ran to the end", "");
        check_words("empty", &e, &EMPTY);
        check_timing("empty", &e);
        println!("probe: Rumble Pak");
        check_words("Rumble Pak", &run_probe(&rom, s2RumblePak, Vec::new()), &rumble_expect());
        println!("probe: Expansion Pak");
        check_words("Expansion Pak", &run_probe(&rom, s2ExpansionPak, Vec::new()), &expansion_expect());
        println!("probe: GBA cart (synthetic 1 MB, FLASH 128K)");
        let cart = gba_rom(0x10_0000, "FLASH1M_V103");
        let g = run_probe(&rom, s2GbaCart, cart.clone());
        check(
            g[0] == rom16(&cart, 0)
                && g[1] == rom16(&cart, 0xABCE)
                && g[3] == (rom16(&cart, 0x100) | (rom16(&cart, 0x102) << 16)),
            "ROM halfwords and words from the image",
            "",
        );
        check(g[2] == 0xFFFF && g[71] == 0xFE09, "past the 1 MB image: open bus", "");
        check(g[20] == 0xFF && g[22] == 0xFFFFFFFFu32, "erased FLASH reads FFh, repeated across a word", "");
        check(g[63] == 0x54534554u32 && g[64] == 0x1362, "game code 'TEST'; FLASH ID 1362h", "");
        check(
            g[65] == 0 && g[66] == 0x31300000u32 && g[67] == 0x54534554u32,
            "boot info at 0x027FFC30 from the header",
            "",
        );
        check(
            g[77] == rom16(&cart, 0xC4) && g[78] == 0 && g[79] == 0x000F0005u32,
            "GPIO: ROM data until readable, then direction/data read back",
            "",
        );
    }
}

fn main() {
    open_bus();
    rumble_pak();
    expansion_pak();
    gba_flash();
    gba_sram();
    gba_eeprom();
    gba_gpio();
    probe();

    if failures.get() > 0 {
        println!("{} FAILED", failures.get());
        std::process::exit(1);
    }
    println!("all slot-2 tests passed");
}
