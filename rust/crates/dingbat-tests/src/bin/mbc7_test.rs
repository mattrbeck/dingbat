//! Unit tests for the MBC7 mapper (gb/mbc/mbc7): the 93LC56 EEPROM
//! instruction set bit-banged through the Ax8x pin register exactly as a game
//! does it (Pan Docs, "MBC7"; Microchip DS21794F Table 1-3), the Ready/Busy
//! status after a programming cycle, the EWEN/EWDS gate, the little-endian
//! word layout of the 256-byte save image, the two RAM-enable gates and the
//! $55/$AA accelerometer latch protocol.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::gb::*;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
    static dummy_bit_missing: Cell<bool> = const { Cell::new(false) }; // any READ whose dummy 0 bit did not appear
}

fn check(cond: bool, msg: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!("  [FAIL] {}", msg);
        failures.set(failures.get() + 1);
    }
}

// PORT: Nim builds a bare `Mbc7` and calls mbc_write on it; the Rust
// mbc_write takes the machine, so the cart sits in a default `Gb` that nothing
// else touches. `c` below is that host.

/// Mirrors the power-on state load_cartridge gives a type-$22 cart: erased
/// EEPROM (all ones), unlatched accelerometer, idle port.
fn make_cart() -> Box<Gb> {
    let mut result: Box<Gb> = Box::default();
    result.cartridge = Mbc {
        rom: vec![0u8; 0x8000],
        ram: vec![0u8; 0x100],
        kind: MbcKind::Mbc7(Mbc7 {
            x_sample: 0x8000,
            y_sample: 0x8000,
            latch_armed: true,
            data_reg: 0xFFFF,
            pin_do: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    for i in 0..result.cartridge.ram.len() {
        result.cartridge.ram[i] = 0xFF;
    }
    mbc_write(&mut result, 0x0000, 0x0A); // RAM enable 1
    mbc_write(&mut result, 0x4000, 0x40); // RAM enable 2
    result
}

const PORT: isize = 0xA080;
const CS: u8 = 0x80u8;
const CLK: u8 = 0x40u8;
const DI: u8 = 0x02u8;
const OP_EXT: isize = 0;
const OP_WRITE: isize = 1;
const OP_READ: isize = 2;
const OP_ERASE: isize = 3;
const EXT_EWDS: isize = 0x00;
const EXT_WRAL: isize = 0x40;
const EXT_ERAL: isize = 0x80;
const EXT_EWEN: isize = 0xC0;

fn port(c: &mut Gb, v: u8) {
    mbc_write(c, PORT, v);
}
fn do_pin(c: &mut Gb) -> bool {
    (mbc_read(&mut c.cartridge, PORT) & 1) != 0
}

/// CS high: present DI with CLK low, then raise CLK.
fn clock_bit(c: &mut Gb, b: bool) {
    let di = if b { DI } else { 0u8 };
    port(c, CS | di);
    port(c, CS | CLK | di);
}

fn send(c: &mut Gb, bits: u32, n: isize) {
    for i in (0..=n - 1).rev() {
        clock_bit(c, ((bits >> i) & 1) != 0);
    }
}

/// The Pan Docs preamble: $00, $80, $C0 (a 0 bit), $82, $C2 (the Start bit).
fn start(c: &mut Gb) {
    port(c, 0x00);
    port(c, 0x80);
    port(c, 0xC0);
    port(c, 0x82);
    port(c, 0xC2);
}

fn instruction(c: &mut Gb, op: isize, address: isize) {
    start(c);
    send(c, ((op << 8) | address) as u32, 10);
}

fn finish(c: &mut Gb) {
    port(c, 0x00); // CS low: reset, or begin programming
}

/// Raise CS and count the reads until DO reports Ready (1); -1 if never.
fn poll_ready(c: &mut Gb, limit: isize) -> isize {
    port(c, CS);
    for n in 0..limit {
        if do_pin(c) {
            return n;
        }
    }
    -1
}

/// READ, then stream `count` sequential words while CS stays high.
fn read_words(c: &mut Gb, address: isize, count: isize) -> Vec<u16> {
    let mut result: Vec<u16> = Vec::new();
    instruction(c, OP_READ, address);
    if do_pin(c) {
        dummy_bit_missing.set(true);
    }
    for w in 0..count {
        let mut v = 0u16;
        for i in 0..16 {
            clock_bit(c, false);
            v = (v << 1) | (if do_pin(c) { 1u16 } else { 0u16 });
        }
        result.push(v);
    }
    finish(c);
    result
}

/// WRITE and return the number of busy polls before Ready.
fn write_word(c: &mut Gb, address: isize, val: u16) -> isize {
    instruction(c, OP_WRITE, address);
    send(c, val as u32, 16);
    finish(c);
    let result = poll_ready(c, 64);
    finish(c);
    result
}

fn simple(c: &mut Gb, op: isize, address: isize) -> isize {
    instruction(c, op, address);
    finish(c);
    let result = poll_ready(c, 64);
    finish(c);
    result
}

fn x(c: &mut Gb) -> isize {
    mbc_read(&mut c.cartridge, 0xA020) as isize | ((mbc_read(&mut c.cartridge, 0xA030) as isize) << 8)
}
fn y(c: &mut Gb) -> isize {
    mbc_read(&mut c.cartridge, 0xA040) as isize | ((mbc_read(&mut c.cartridge, 0xA050) as isize) << 8)
}

fn main() {
    println!("=== 93LC56 EEPROM ===");

    {
        let mut cb = make_cart();
        let c = &mut *cb;
        check(read_words(c, 5, 1) == vec![0xFFFFu16], "erased EEPROM reads all ones");
        check(do_pin(c), "idle port reads DO high");

        // Power-up is EWDS (datasheet 2.6): a WRITE must be refused.
        let polls = write_word(c, 5, 0x1234);
        check(polls == 0, "WRITE while disabled: no programming cycle, DO ready at once");
        check(read_words(c, 5, 1) == vec![0xFFFFu16], "WRITE while disabled leaves the word erased");
        check(!c.cartridge.ram_dirty, "refused WRITE does not dirty the save");

        let _ = simple(c, OP_EXT, EXT_EWEN);
        check(c.cartridge.mbc7_ref().write_enabled, "EWEN enables programming");
        let busy = write_word(c, 5, 0x1234);
        check(busy > 0, &format!("WRITE: DO reads Busy (0) before Ready, polls = {}", busy));
        check(read_words(c, 5, 1) == vec![0x1234u16], "WRITE then READ returns the word");
        check(
            c.cartridge.ram[10] == 0x34 && c.cartridge.ram[11] == 0x12,
            "word 5 is little-endian at ram[10..11]",
        );
        check(c.cartridge.ram_dirty, "programming dirties the save");

        let _ = write_word(c, 6, 0xBEEF);
        check(read_words(c, 5, 2) == vec![0x1234u16, 0xBEEFu16], "sequential READ streams the next word");
        let _ = write_word(c, 0, 0x0001);
        check(read_words(c, 127, 2) == vec![0xFFFFu16, 0x0001u16], "sequential READ wraps from word 127 to word 0");

        check(simple(c, OP_ERASE, 5) > 0, "ERASE: busy cycle");
        check(
            read_words(c, 5, 2) == vec![0xFFFFu16, 0xBEEFu16],
            "ERASE fills only the addressed word with ones",
        );

        instruction(c, OP_EXT, EXT_WRAL);
        send(c, 0xA5C3, 16);
        finish(c);
        check(poll_ready(c, 64) > 0, "WRAL: busy cycle");
        finish(c);
        let mut all_wral = true;
        for w in 0..128 {
            if read_words(c, w, 1)[0] != 0xA5C3u16 {
                all_wral = false;
            }
        }
        check(all_wral, "WRAL fills every word");

        check(simple(c, OP_EXT, EXT_ERAL) > 0, "ERAL: busy cycle");
        let mut all_erased = true;
        for i in 0..c.cartridge.ram.len() {
            if c.cartridge.ram[i] != 0xFF {
                all_erased = false;
            }
        }
        check(all_erased, "ERAL erases the whole array");

        let _ = simple(c, OP_EXT, EXT_EWDS);
        check(!c.cartridge.mbc7_ref().write_enabled, "EWDS disables programming");
        let _ = write_word(c, 9, 0x5555);
        check(read_words(c, 9, 1) == vec![0xFFFFu16], "WRITE after EWDS is refused");
        let _ = simple(c, OP_EXT, EXT_EWEN);
        let _ = write_word(c, 9, 0x5555);
        check(read_words(c, 9, 1) == vec![0x5555u16], "WRITE after a second EWEN works");

        // A command abandoned by dropping CS mid-way must not program anything.
        instruction(c, OP_WRITE, 9);
        send(c, 0xAAAA, 7);
        finish(c);
        check(
            poll_ready(c, 64) == 0 && read_words(c, 9, 1) == vec![0x5555u16],
            "CS low mid-instruction resets the chip without programming",
        );
        check(!dummy_bit_missing.get(), "READ: a dummy 0 bit followed the last address bit every time");
    }

    println!("=== RAM enable gates ===");

    {
        let mut cb = make_cart();
        let c = &mut *cb;
        let _ = simple(c, OP_EXT, EXT_EWEN);
        mbc_write(c, 0x4000, 0x00); // drop gate 2 only
        check(
            mbc_read(&mut c.cartridge, 0xA020) == 0xFF && mbc_read(&mut c.cartridge, PORT) == 0xFF,
            "registers read $FF with only gate 1 set",
        );
        port(c, CS);
        check(!c.cartridge.mbc7_ref().pin_cs, "port writes are ignored with only gate 1 set");
        mbc_write(c, 0x4000, 0x40);
        mbc_write(c, 0x0000, 0x00); // drop gate 1 only
        check(mbc_read(&mut c.cartridge, PORT) == 0xFF, "registers read $FF with only gate 2 set");
        mbc_write(c, 0x0000, 0x0A);
        check(
            mbc_read(&mut c.cartridge, 0xA060) == 0x00
                && mbc_read(&mut c.cartridge, 0xA070) == 0xFF
                && mbc_read(&mut c.cartridge, 0xA090) == 0xFF
                && mbc_read(&mut c.cartridge, 0xB000) == 0xFF,
            "Ax6x = $00, Ax7x/Ax9x/$B000 = $FF",
        );
        check(
            mbc_read(&mut c.cartridge, 0xAF25) == mbc_read(&mut c.cartridge, 0xA020),
            "address bits 0-3 and 8-11 are ignored",
        );
        mbc_write(c, 0x2000, 0x83);
        check(
            mbc_rom_map(&c.cartridge) == (0, mbc_rom_bank_offset(&c.cartridge, 3)),
            "ROM bank register keeps 7 bits",
        );
    }

    println!("=== accelerometer latch ===");

    {
        let mut cb = make_cart();
        let c = &mut *cb;
        check(x(c) == 0x8000 && y(c) == 0x8000, "reads $8000 before the first latch");
        set_accelerometer(&mut c.cartridge, 0.0, 0.0);
        mbc_write(c, 0xA000, 0x55);
        mbc_write(c, 0xA010, 0xAA);
        check(x(c) == 0x81D0 && y(c) == 0x81D0, "flat at rest latches the $81D0 centre");
        set_accelerometer(&mut c.cartridge, 1.0, -1.0);
        mbc_write(c, 0xA010, 0xAA);
        check(x(c) == 0x81D0 && y(c) == 0x81D0, "re-latch without a $55 erase yields no change");
        mbc_write(c, 0xA000, 0x55);
        check(x(c) == 0x8000 && y(c) == 0x8000, "$55 resets both axes to $8000");
        mbc_write(c, 0xA010, 0xAA);
        check(x(c) == 0x81D0 + 0x70 && y(c) == 0x81D0 - 0x70, "one g moves an axis by $70");
        mbc_write(c, 0xA000, 0x56);
        mbc_write(c, 0xA010, 0xAB);
        check(x(c) == 0x81D0 + 0x70, "other values written to the latch registers do nothing");
        check(
            mbc_read(&mut c.cartridge, 0xA000) == 0xFF && mbc_read(&mut c.cartridge, 0xA010) == 0xFF,
            "latch registers read $FF",
        );
    }

    println!();
    if failures.get() == 0 {
        println!("All MBC7 tests passed");
    } else {
        println!("{} MBC7 test(s) FAILED", failures.get());
        std::process::exit(1);
    }
}
