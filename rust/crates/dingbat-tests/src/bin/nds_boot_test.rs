//! Port of tests/nds_boot_test.nim: DS boot and card encryption
//! (nds/io/cartcrypt, cart, boot): KEY2 against GBATEK's documented stream,
//! KEY1 round trips, the secure-area forms, the card's whole boot handshake
//! driven through its registers as the BIOS drives it (both protocol
//! variants), and direct boot's secure-area handling.
//!
//! The KEY1 checks run on a made-up table. With the user's dumps
//! ($DINGBAT_NDS_BIOS, and SoulSilver at $DINGBAT_NDS_GAME) the real table is
//! also checked against a game header's secure-area CRC.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::nds::boot::synth_firmware;
use dingbat_core::nds::cart::{
    chip_id_for, new_cart, power_on, read_data, read_reg, set_key1_table, word_ready, write_reg,
};
use dingbat_core::nds::cartcrypt::*;
use dingbat_core::nds::nds::new_nds;
use dingbat_core::nds::sched::{new_nds_scheduler, next_at, pop_due};
use dingbat_core::nds::spi::{new_spi, user_settings};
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

const ALL: u32 = 0xFFFF_FFFFu32;

/// A stand-in KEY1 table: xorshift bytes.
fn fake_table() -> Vec<u8> {
    let mut result = vec![0u8; KEY1_TABLE_SIZE as usize];
    let mut x = 0x2545F491u32;
    for i in 0..result.len() {
        x = x ^ (x << 13);
        x = x ^ (x >> 17);
        x = x ^ (x << 5);
        result[i] = (x >> 24) as u8;
    }
    result
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc = crc ^ b as u16;
        for _ in 0..=7 {
            crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u16 } else { crc >> 1 };
        }
    }
    crc
}

fn w32(s: &mut [u8], i: isize, v: u32) {
    for k in 0..=3 {
        s[(i + k) as usize] = (v >> (8 * k)) as u8;
    }
}

/// A ROM with an ARM9 binary at 0x4000 (-> 0x02000000, entry 0x02000800)
/// and an ARM7 one at 0x8000, its secure area in `form`.
fn fake_rom(size: isize, form: SecureAreaForm, table: &[u8]) -> Vec<u8> {
    let mut result = vec![0u8; size as usize];
    for i in 0..size {
        result[i as usize] = ((i * 7 + (i >> 8)) & 0xFF) as u8;
    }
    for i in 0..0x200 {
        result[i] = 0;
    }
    for (i, ch) in "DINGBATTEST".bytes().enumerate() {
        result[i] = ch;
    }
    for (i, ch) in "ADBE".bytes().enumerate() {
        result[0x0C + i] = ch;
    }
    w32(&mut result, 0x20, 0x4000);
    w32(&mut result, 0x24, 0x02000800);
    w32(&mut result, 0x28, 0x02000000);
    w32(&mut result, 0x2C, 0x4000);
    w32(&mut result, 0x30, 0x8000);
    w32(&mut result, 0x34, 0x02380000);
    w32(&mut result, 0x38, 0x02380000);
    w32(&mut result, 0x3C, 0x1000);
    result[0x13] = 2;
    match form {
        saDecrypted | saEncrypted => {
            for (i, &ch) in SECURE_AREA_ID.iter().enumerate() {
                result[0x4000 + i] = ch;
            }
            if form == saEncrypted {
                let mut area = result[0x4000..0x8000].to_vec();
                let gc = gamecode(&result);
                encrypt_secure_area(table, gc, &mut area);
                for i in 0..0x4000 {
                    result[0x4000 + i] = area[i];
                }
            }
        }
        saDestroyed => {
            w32(&mut result, 0x4000, SECURE_DESTROYED);
            w32(&mut result, 0x4004, SECURE_DESTROYED);
        }
        _ => {
            for i in 0..0x800 {
                result[0x4000 + i] = 0;
            }
        }
    }
    w32(&mut result, 0x15C, 0); // CRCs unused here
    result
}

// ---------------------------------------------------------------------------
// The card handshake, driven as the BIOS does (GBATEK "DS Cartridge
// Protocol"): raw 9F/00/90/3C, KEY1 4/1/2/A, then KEY2 B7/B8.

/// PORT: Nim's cart holds cursors to its two IRQ controllers and the
/// scheduler (`new_cart(rom, IrqCtl(), IrqCtl(), s)`); here the test owns
/// them beside the cart and passes them in.
struct Card {
    c: Cart,
    irq9: IrqCtl,
    irq7: IrqCtl,
}

/// One transfer: command, ROMCTRL with start, then every word as it
/// arrives.
fn xfer(c: &mut Card, s: &mut NdsScheduler, cmd: [u8; 8], romctrl: u32) -> Vec<u8> {
    let mut result: Vec<u8> = Vec::new();
    let mut lo = 0u32;
    let mut hi = 0u32;
    for i in 0..=3 {
        lo = lo | ((cmd[i] as u32) << (8 * i));
        hi = hi | ((cmd[4 + i] as u32) << (8 * i));
    }
    write_reg(&mut c.c, &mut c.irq9, &mut c.irq7, s, 0x1A8, lo, ALL, 0, false);
    write_reg(&mut c.c, &mut c.irq9, &mut c.irq7, s, 0x1AC, hi, ALL, 0, false);
    write_reg(&mut c.c, &mut c.irq9, &mut c.irq7, s, 0x1A4, romctrl | 0x8000_0000u32 | 0x2000_0000u32, ALL, 0, false);
    let mut ev = NdsEvent::default();
    let mut at: i64 = 0;
    while (read_reg(&mut c.c, s, 0x1A4) & 0x8000_0000u32) != 0 {
        s.now = next_at(s);
        let _ = pop_due(s, &mut ev, &mut at);
        word_ready(&mut c.c);
        let w = read_data(&mut c.c, &mut c.irq9, &mut c.irq7, s);
        for k in 0..=3 {
            result.push((w >> (8 * k)) as u8);
        }
    }
    result
}

/// A KEY1 command as the BIOS sends it: encrypt_64bit with the first
/// command byte as the MSB, sent MSB first.
fn key1_cmd(k: &Key1, v: u64) -> [u8; 8] {
    let mut result = [0u8; 8];
    let mut lo = (v & 0xFFFF_FFFFu64) as u32;
    let mut hi = (v >> 32) as u32;
    encrypt64(k, &mut lo, &mut hi);
    for i in 0..=3 {
        result[i] = (hi >> (24 - 8 * i)) as u8;
        result[4 + i] = (lo >> (24 - 8 * i)) as u8;
    }
    result
}

fn handshake(variant_new: bool) {
    let t = fake_table();
    let rom = fake_rom(0x20000, saDecrypted, &t);
    let mut s = new_nds_scheduler();
    let mut c = Card { c: new_cart(rom.clone()), irq9: IrqCtl::default(), irq7: IrqCtl::default() };
    set_key1_table(&mut c.c, t.clone());
    if variant_new {
        c.c.chip_id = c.c.chip_id | 0x8000_0000u32;
    }
    power_on(&mut c.c);
    write_reg(&mut c.c, &mut c.irq9, &mut c.irq7, &mut s, 0x1A0, 0x8000, 0xFFFF, 0, false);
    const BS4: u32 = 7u32 << 24;
    const BS200: u32 = 1u32 << 24;
    const BS1000: u32 = 4u32 << 24;
    let mut z = [0u8; 8];
    check(xfer(&mut c, &mut s, z, BS200) == rom[0..0x200], "raw 00: the header", "");
    z[0] = 0x90;
    let id = xfer(&mut c, &mut s, z, BS4);
    check(
        id == vec![c.c.chip_id as u8, (c.c.chip_id >> 8) as u8, (c.c.chip_id >> 16) as u8, (c.c.chip_id >> 24) as u8],
        "raw 90: the chip ID",
        "",
    );
    z[0] = 0x3C;
    let _ = xfer(&mut c, &mut s, z, 0);
    check(c.c.mode == cmKey1, "3C enters KEY1 mode", "");
    let k = init_key1(&t, gamecode(&rom), 2, 8);
    // KEY1 timing: the old protocol clocks its gaps (ROMCTRL.28), the new one
    // does not and sends each command twice, the first time with no data
    let gaps = if variant_new { 0x001808F8u32 } else { 0x101808F8u32 };
    // PORT: Nim's nested `send` closure over c, s, k; a macro over the same
    // locals.
    macro_rules! send {
        ($v:expr, $ctl:expr) => {
            send!($v, $ctl, 1)
        };
        ($v:expr, $ctl:expr, $parts:expr) => {{
            let mut result: Vec<u8> = Vec::new();
            let cmd = key1_cmd(&k, $v);
            if variant_new {
                let _ = xfer(&mut c, &mut s, cmd, gaps);
                for p in 0..$parts {
                    result.extend(xfer(&mut c, &mut s, cmd, $ctl));
                }
            } else {
                result = xfer(&mut c, &mut s, cmd, $ctl);
            }
            result
        }};
    }
    let mmmnnn = 0x5A5A5Au64;
    let mut kk = 0x10000u64;
    let _ = send!((0x4u64 << 60) | (0x1234u64 << 44) | (mmmnnn << 20) | kk, gaps);
    kk += 1;
    // the console's KEY2: same seed via the SEED registers, ROMCTRL.15
    let s0 = card_seed0(mmmnnn as u32, rom[0x13]);
    write_reg(&mut c.c, &mut c.irq9, &mut c.irq7, &mut s, 0x1B0, (s0 & 0xFFFF_FFFFu64) as u32, ALL, 0, false);
    write_reg(&mut c.c, &mut c.irq9, &mut c.irq7, &mut s, 0x1B4, (KEY2_SEED1 & 0xFFFF_FFFFu64) as u32, ALL, 0, false);
    write_reg(
        &mut c.c,
        &mut c.irq9,
        &mut c.irq7,
        &mut s,
        0x1B8,
        (s0 >> 32) as u32 | (((KEY2_SEED1 >> 32) as u32) << 16),
        ALL,
        0,
        false,
    );
    write_reg(&mut c.c, &mut c.irq9, &mut c.irq7, &mut s, 0x1A4, 0x2000_8000u32, ALL, 0, false);
    check((read_reg(&mut c.c, &mut s, 0x1A4) & 0x8000u32) == 0, "ROMCTRL.15 reads back zero", "");
    let data = gaps | 0x6000u32; // KEY2 data decryption on
    let id2 = send!((0x1u64 << 60) | (0x1234u64 << 44) | kk, data | BS4);
    kk += 1;
    check(id2 == id, "KEY1 1: the chip ID through both KEY2 streams", "");
    let mut secure: Vec<u8> = Vec::new();
    for blk in [5u64, 4, 7, 6] {
        let part = if variant_new {
            send!((0x2u64 << 60) | (blk << 44) | kk, data | BS200, 8)
        } else {
            send!((0x2u64 << 60) | (blk << 44) | kk, data | BS1000)
        };
        kk += 1;
        if part.len() != 0x1000 {
            check(false, "4 KB secure block", &format!("{}", part.len()));
        }
        secure.resize(0x4000, 0);
        for i in 0..0x1000 {
            secure[(blk - 4) as usize * 0x1000 + i] = part[i];
        }
    }
    check(secure == card_secure_area(&rom, &t), "KEY1 2: secure blocks 4..7 in card form", "");
    let mut area = secure.clone();
    decrypt_secure_area(&t, gamecode(&rom), &mut area);
    check(
        area[0..8] == [b'e', b'n', b'c', b'r', b'y', b'O', b'b', b'j'] && area[8..0x4000] == rom[0x4008..0x8000],
        "the BIOS's decryption gives back \"encryObj\" and the dump",
        "",
    );
    let _ = send!((0xAu64 << 60) | (0x1234u64 << 44) | kk, data);
    check(c.c.mode == cmMain, "KEY1 A: main data mode", "");
    let main = 0x00406000u32 | 0x18_0000u32; // KEY2 commands and data
    let mut b7: [u8; 8] = [0xB7u8, 0, 0, 0x90, 0x10, 0, 0, 0];
    check(xfer(&mut c, &mut s, b7, main | BS200) == rom[0x9010..0x9210], "B7 0x9010: plaintext", "");
    b7[3] = 0x10;
    b7[4] = 0;
    check(
        xfer(&mut c, &mut s, b7, main | BS200) == rom[0x8000..0x8200],
        "B7 below 0x8000 reads 0x8000 + (addr and 0x1FF)",
        "",
    );
    let b8: [u8; 8] = [0xB8u8, 0, 0, 0, 0, 0, 0, 0];
    check(xfer(&mut c, &mut s, b8, main | BS4) == id, "B8: the chip ID", "");
    b7[3] = 0x90;
    b7[4] = 0;
    let raw = xfer(&mut c, &mut s, b7, 0x00400000u32 | BS200);
    check(raw != rom[0x9000..0x9200], "without ROMCTRL.13 the CPU reads ciphertext", "");
}

/// CRC16 with initial value 0 (the wifi and access-point sections).
fn crc16_0(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc = crc ^ b as u16;
        for _ in 0..=7 {
            crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u16 } else { crc >> 1 };
        }
    }
    crc
}

fn fw16(fw: &[u8], o: isize) -> isize {
    fw[o as usize] as isize | ((fw[(o + 1) as usize] as isize) << 8)
}
fn fw24(fw: &[u8], o: isize) -> isize {
    fw16(fw, o) | ((fw[(o + 2) as usize] as isize) << 16)
}

/// Nim `toHex` of an `int`: 16 digits.
fn to_hex_int(v: isize) -> String {
    format!("{:016X}", v)
}

fn main() {
    // key2_unit
    {
        println!("KEY2");
        // GBATEK "Activate KEY2": before initialisation the 910h dummy bytes read
        // HIGH-Z, C5h, 3Ah, 81h, ... -- the card's pre-init stream XOR 00 (the
        // first byte is driven HIGH-Z but still advances the stream).
        let mut k = init_key2(KEY2_PRE_SEED0, KEY2_SEED1);
        let _ = next(&mut k);
        let b = [next(&mut k), next(&mut k), next(&mut k)];
        check(
            b == [0xC5u8, 0x3A, 0x81],
            "pre-init stream after the HIGH-Z byte: C5 3A 81",
            &format!("{:02X} {:02X} {:02X}", b[0], b[1], b[2]),
        );
        check(
            card_seed0(0x123456, 2) == (0x123456u64 << 15) + 0x6000 + 0x5A,
            "seed0 = mmmnnn<<15 + 6000h + seedbyte[hdr.13]",
            "",
        );
        let mut a1 = init_key2(card_seed0(0xABCDEF, 5), KEY2_SEED1);
        let mut a2 = a1.clone();
        let mut plain = vec![0u8; 64];
        for i in 0..64 {
            plain[i] = (i * 3) as u8;
        }
        let mut wire = plain.clone();
        for i in 0..64 {
            wire[i] = wire[i] ^ next(&mut a1);
        }
        let mut back = wire.clone();
        for i in 0..64 {
            back[i] = back[i] ^ next(&mut a2);
        }
        check(back == plain && wire != plain, "the same seed on both ends cancels", "");
        check((a1.x >> 39) == 0 && (a1.y >> 39) == 0, "registers stay 39-bit", "");
    }

    // key1_unit
    {
        println!("KEY1 (made-up table)");
        let t = fake_table();
        let k2 = init_key1(&t, 0x45424441u32, 2, 8);
        let mut ok = true;
        for i in 0u32..200 {
            let mut lo = i * 0x9E3779B9u32;
            let mut hi = !(i * 0x85EBCA6Bu32);
            let (l0, h0) = (lo, hi);
            encrypt64(&k2, &mut lo, &mut hi);
            if lo == l0 && hi == h0 {
                ok = false;
            }
            decrypt64(&k2, &mut lo, &mut hi);
            if lo != l0 || hi != h0 {
                ok = false;
            }
        }
        check(ok, "decrypt64(encrypt64(v)) = v, and encryption changes v", "");
        let k1 = init_key1(&t, 0x45424441u32, 1, 8);
        let k3 = init_key1(&t, 0x45424441u32, 3, 8);
        check(k1.buf != k2.buf && k2.buf != k3.buf, "each level reschedules the key", "");
        let m12 = init_key1(&t, 0x5043414Du32, 2, 12);
        let m8 = init_key1(&t, 0x5043414Du32, 2, 8);
        check(m12.buf != m8.buf, "modulo 12 (firmware) and 8 (cards) differ", "");
        check(
            key1_table_from_bios7(&vec![0u8; 0x4000]).len() == 0,
            "a BIOS7 image with a zero-filled table has no KEY1 table",
            "",
        );
    }

    // secure_area_unit
    {
        println!("secure area forms");
        let t = fake_table();
        let dec = fake_rom(0x20000, saDecrypted, &t);
        let enc = fake_rom(0x20000, saEncrypted, &t);
        let des = fake_rom(0x20000, saDestroyed, &t);
        let hb = fake_rom(0x20000, saUnknown, &t);
        check(secure_area_form(&dec, &t) == saDecrypted, "\"encryObj\" = decrypted", "");
        check(secure_area_form(&enc, &t) == saEncrypted, "decrypts to \"encryObj\" = encrypted", "");
        check(secure_area_form(&des, &t) == saDestroyed, "E7FFDEFF x2 = decrypted, ID overwritten", "");
        check(secure_area_form(&hb, &t) == saUnknown, "zero fill (homebrew) = unknown", "");
        check(secure_area_form(&enc, &[]) == saUnknown, "encrypted without the table = unknown", "");
        check(
            card_secure_area(&dec, &t) == enc[0x4000..0x8000] && card_secure_area(&des, &t) == enc[0x4000..0x8000],
            "decrypted dumps re-encrypt to the card's form",
            "",
        );
        check(card_secure_area(&enc, &t) == enc[0x4000..0x8000], "encrypted dumps serve as dumped", "");
        let mut area = enc[0x4000..0x4800].to_vec();
        check(
            boot_secure_area(&enc, &t, &mut area)
                && area[0..8] == [0xFFu8, 0xDE, 0xFF, 0xE7, 0xFF, 0xDE, 0xFF, 0xE7]
                && area[8..0x800] == dec[0x4008..0x4800],
            "boot form of an encrypted dump: decrypted, ID -> E7FFDEFF",
            "",
        );
        area = dec[0x4000..0x4800].to_vec();
        check(
            boot_secure_area(&dec, &t, &mut area) && area == des[0x4000..0x4800],
            "boot form of a decrypted dump: ID -> E7FFDEFF",
            "",
        );
        area = enc[0x4000..0x4800].to_vec();
        check(
            !boot_secure_area(&enc, &[], &mut area) && area == enc[0x4000..0x4800],
            "no table: an encrypted dump stays as dumped",
            "",
        );
    }

    // handshake_old
    {
        println!("card handshake, older protocol (chip ID bit 31 clear)");
        handshake(false);
    }

    // handshake_new
    {
        println!("card handshake, newer protocol (chip ID bit 31 set)");
        handshake(true);
    }

    // chip_id_unit
    {
        println!("chip ID");
        check(new_cart(vec![0u8; 16 << 20]).chip_id == 0x00000FC2u32, "16 MB: C2 0F 00 00", "");
        check(
            chip_id_for(128 << 20, true) == 0x80017FC2u32,
            "128 MB IR card: C2 7F 01 80 (bit 31 = newer protocol)",
            "",
        );
        check(
            chip_id_for(256 << 20, false) == 0x8000FFC2u32 && chip_id_for(512 << 20, false) == 0x8000FEC2u32,
            "256 / 512 MB: size bytes FF / FE",
            "",
        );
        check(new_cart(Vec::new()).chip_id == 0xFFFFFFFFu32, "no card: FF FF FF FF", "");
    }

    // ---------------------------------------------------------------------------
    // Direct boot: the ARM9 binary's first 2 KB as the BIOS would leave them

    // direct_boot_unit
    {
        println!("direct boot secure area");
        let t = fake_table();
        let mut bios7 = vec![0u8; 0x4000];
        for i in 0..KEY1_TABLE_SIZE as usize {
            bios7[KEY1_TABLE_OFFSET as usize + i] = t[i];
        }
        let want = fake_rom(0x20000, saDestroyed, &t);
        for form in [saEncrypted, saDecrypted, saDestroyed] {
            let rom = fake_rom(0x20000, form, &t);
            let n = new_nds(rom, Vec::new(), bios7.clone(), Vec::new(), false, nbDirect);
            let mut got = vec![0u8; 0x800];
            for i in 0..0x800 {
                got[i] = n.main_ram[i];
            }
            check(got == want[0x4000..0x4800], &format!("ARM9 binary from a {:?} dump", form), "");
            check(n.arm9.next_pc == 0x02000800u32, &format!("ARM9 at the header's entry ({:?})", form), "");
        }
        let hb = fake_rom(0x20000, saUnknown, &t);
        let n = new_nds(hb.clone(), Vec::new(), bios7.clone(), Vec::new(), false, nbDirect);
        check(n.main_ram[0..0x800] == hb[0x4000..0x4800], "homebrew zero fill kept as is", "");
        let fb = new_nds(hb.clone(), Vec::new(), Vec::new(), Vec::new(), false, nbFirmware);
        check(
            fb.arm9.next_pc == 0x02000800u32 && fb.cart.mode == cmMain,
            "firmware boot without dumps falls back to direct boot",
            "",
        );
    }

    // firmware_settings_unit
    {
        println!("firmware user settings");
        let mut fw = synth_firmware();
        check(
            user_settings(&new_spi(fw.clone())) == 0x3FF00,
            "two valid copies: the one whose counter is one more",
            "",
        );
        fw[0x3FF00 + 0x10] = fw[0x3FF00 + 0x10] ^ 1;
        check(user_settings(&new_spi(fw.clone())) == 0x3FE00, "a copy with a bad CRC is skipped", "");
        let n =
            new_nds(fake_rom(0x20000, saDestroyed, &fake_table()), Vec::new(), Vec::new(), Vec::new(), false, nbDirect);
        check(
            n.main_ram[0x3FFC80..0x3FFCF0] == synth_firmware()[0x3FF00..0x3FF70],
            "direct boot copies the current copy to 0x27FFC80",
            "",
        );
    }

    // synth_firmware_structure
    {
        // GBATEK "DS Firmware Header", "Wifi Calibration Data", "Wifi Internet
        // Access Points", "User Settings": every field a game may validate.
        println!("synthesized firmware structure");
        let fw = synth_firmware();
        check(fw.len() == 256 * 1024, "256 KB, as the DS's flash", "");
        check(fw[0x08..=0x0A] == [b'M', b'A', b'C'], "identifier \"MAC\"", "");
        check(
            fw[0x1D] == 0xFF && fw[0x1E] == 0xFF && fw[0x1F] == 0xFF && fw[0x28] == 0xFF && fw[0x29] == 0xFF,
            "console type DS, unused bytes FFh",
            "",
        );
        check(fw16(&fw, 0x20) * 8 == 0x3FE00, "user settings at 3FE00h", "");
        let n = fw16(&fw, 0x2C);
        check(n == 0x138, "wifi config length 0138h", &to_hex_int(n));
        check(
            crc16_0(&fw[0x2C..=(0x2C + n - 1) as usize]) == fw16(&fw, 0x2A) as u16,
            "wifi CRC16 (initial 0) over 2Ch..163h",
            "",
        );
        check(fw[0x36..=0x38] == [0x00u8, 0x09, 0xBF], "MAC in the v1-v5 form 0009BFxxxxxx", "");
        let mask = fw16(&fw, 0x3C);
        check(
            (mask & 0x7FFE) == mask && (mask & 0x2082) == 0x2082,
            "channel mask: bits 1..14 only, Nintendo's 1, 7, 13 enabled",
            &to_hex_int(mask),
        );
        check(fw[0x40] == 2 && fw[0x41] == 0x18 && fw[0x42] == 12, "type-2 RF, 12 24-bit entries", "");
        let mut idx: Vec<isize> = Vec::new();
        for i in 0..12 {
            idx.push(fw24(&fw, 0xCE + i * 3) >> 18);
        }
        check(idx == vec![0, 4, 5, 6, 7, 8, 9, 10, 11, 1, 2, 3], "RF init order 0,4..0Bh,1,2,3", "");
        check(
            fw24(&fw, 0xF2) == 0x141728 && fw24(&fw, 0xF5) == 0x1AE8BA,
            "channel 1 = GBATEK's example RF[05h]/RF[06h]",
            "",
        );
        let mut ok = true;
        let mut last = 0isize;
        for ch in 1..=14 {
            let a = fw24(&fw, 0xF2 + (ch - 1) * 6);
            let b = fw24(&fw, 0xF5 + (ch - 1) * 6);
            let lo = ((a & 0x3FFFF) << 18) | (b & 0x3FFFF); // N.frac in 1/2^24 steps
            if a >> 18 != 5 || b >> 18 != 6 || lo <= last {
                ok = false;
            }
            last = lo;
        }
        check(ok, "channels 1..14: RF[05h], RF[06h] pairs, LO rising", "");
        check(
            fw16(&fw, 0x44) == 0x0002 && fw16(&fw, 0x4C) == 0x0048 && fw16(&fw, 0x62) == 0x0101,
            "W_CONFIG initial values (GBATEK Configuration Ports)",
            "",
        );
        check(
            fw[0x64 + 1] == 0x9E && fw[0x64 + 0x1E] == 0xBB && fw[0x64 + 0x35] == 0x1F,
            "BB[01h], BB[1Eh], BB[35h] as GBATEK",
            "",
        );
        for ap in 0..=2isize {
            let b = 0x3FA00 + ap * 0x100;
            check(
                fw[(b + 0xE7) as usize] == 0xFF
                    && crc16_0(&fw[b as usize..=(b + 0xFD) as usize]) == fw16(&fw, b + 0xFE) as u16,
                &format!("access point {}: not configured, CRC valid", ap + 1),
                "",
            );
        }
        let mut counts: Vec<isize> = Vec::new();
        for c in 0..=1isize {
            let b = 0x3FE00 + c * 0x100;
            counts.push(fw16(&fw, b + 0x70));
            let flags = fw16(&fw, b + 0x64);
            check(
                fw16(&fw, b) == 5 && crc16(&fw[b as usize..=(b + 0x6F) as usize]) == fw16(&fw, b + 0x72) as u16,
                &format!("user settings {}: version 5, CRC16 (initial FFFFh) valid", c),
                "",
            );
            check(
                (flags & 7) < 6 && (flags & 0x200) == 0 && (flags & 0xEC00) == 0xEC00,
                &format!("user settings {}: a language, no settings-lost/prompt bits", c),
                &to_hex_int(flags),
            );
            check(
                (1..=10).contains(&fw16(&fw, b + 0x1A))
                    && (1u8..=12u8).contains(&fw[(b + 3) as usize])
                    && (1u8..=31u8).contains(&fw[(b + 4) as usize]),
                &format!("user settings {}: nickname length, birthday in range", c),
                "",
            );
            check(
                fw16(&fw, b + 0x58) != fw16(&fw, b + 0x5E) && fw[(b + 0x5C) as usize] != fw[(b + 0x62) as usize],
                &format!("user settings {}: two distinct touch calibration points", c),
                "",
            );
            check(
                fw[(b + 0x74) as usize..(b + 0x100) as usize].iter().all(|&it| it == 0xFF),
                &format!("user settings {}: 74h..FFh FFh", c),
                "",
            );
        }
        check(counts[1] == ((counts[0] + 1) & 0x7F), "copy 2 is the newer (counter + 1)", "");
    }

    // real_firmware_structure
    {
        // Local only: the user's dump read at run time to check the synthesized
        // layout against a real one (never copied: synth_firmware's values come
        // from GBATEK).
        let dir = std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default();
        if dir.len() == 0 || !Path::new(&dir).join("firmware.bin").is_file() {
            println!("real firmware structure: skipped (set DINGBAT_NDS_BIOS)");
        } else {
            println!("real firmware structure");
            // PORT: Nim's readFile raises on failure; read errors abort here.
            let real = std::fs::read(Path::new(&dir).join("firmware.bin")).expect("firmware.bin");
            let fw = synth_firmware();
            let n = fw16(&real, 0x2C);
            check(n == fw16(&fw, 0x2C), "same wifi config length", &to_hex_int(n));
            check(
                crc16_0(&real[0x2C..=(0x2C + n - 1) as usize]) == fw16(&real, 0x2A) as u16,
                "the dump's wifi CRC uses initial value 0, as synthesized",
                "",
            );
            let us = fw16(&real, 0x20) * 8;
            check(
                crc16(&real[us as usize..=(us + 0x6F) as usize]) == fw16(&real, us + 0x72) as u16,
                "the dump's user-settings CRC uses initial value FFFFh, as synthesized",
                "",
            );
            if real[0x40] == 2 {
                let mut same = 0isize;
                for i in 0..14 * 6 {
                    if real[0xF2 + i] == fw[0xF2 + i] {
                        same += 1;
                    }
                }
                check(same == 14 * 6, "the derived channel table equals the dump's", "");
                let mut cfg = 0isize;
                for i in 0..16isize {
                    if i != 12 && fw16(&real, 0x44 + i * 2) == fw16(&fw, 0x44 + i * 2) {
                        cfg += 1;
                    }
                }
                check(cfg == 15, "GBATEK's W_CONFIG values equal the dump's", "");
            }
        }
    }

    // ---------------------------------------------------------------------------
    // The real KEY1 table (local only: needs the user's dumps)

    // real_table
    {
        let dir = std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default();
        let game = std::env::var("DINGBAT_NDS_GAME").unwrap_or_default();
        if dir.len() == 0
            || !Path::new(&dir).join("bios7.bin").is_file()
            || game.len() == 0
            || !Path::new(&game).is_file()
        {
            println!("real KEY1 table: skipped (set DINGBAT_NDS_BIOS and DINGBAT_NDS_GAME)");
        } else {
            println!("real KEY1 table");
            // PORT: Nim's readFile raises on failure; read errors abort here.
            fn rf(p: &Path) -> Vec<u8> {
                std::fs::read(p).expect("read")
            }
            let t = key1_table_from_bios7(&rf(&Path::new(&dir).join("bios7.bin")));
            let rom = rf(Path::new(&game));
            check(t.len() as isize == KEY1_TABLE_SIZE, "the table reads from bios7.bin", "");
            if has_secure_area(&rom) {
                let card = card_secure_area(&rom, &t);
                let hdr = rom[0x6C] as u16 | ((rom[0x6D] as u16) << 8);
                check(
                    crc16(&card) == hdr,
                    "the card-form secure area matches header CRC 06Ch",
                    &format!("{:04X} vs {:04X}", crc16(&card), hdr),
                );
            }
        }
    }

    if failures.get() > 0 {
        println!("{} failure(s)", failures.get());
        std::process::exit(1);
    }
    println!("all passed");
}
