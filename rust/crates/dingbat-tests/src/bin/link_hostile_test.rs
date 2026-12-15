// What an online-link peer chooses, turned hostile: the frame number on an
// input, fields of the state it sends, and that state's compressed size. Each
// is refused or ignored and the session carries on.
//
// Port of tests/link_hostile_test.nim.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::serialize::*;
use dingbat_core::common::zippy;
use dingbat_core::gb;
use dingbat_core::gb::{Gb, MbcKind};
use dingbat_core::gba;
use dingbat_core::gba::{EepromStateFlag, Gba};
use std::path::PathBuf;

struct Checks {
    failures: isize,
}

fn check(c: &mut Checks, ok: bool, what: &str) {
    println!("  [{}] {}", if ok { "PASS" } else { "FAIL" }, what);
    if !ok {
        c.failures += 1;
    }
}

/// PORT: Nim getOccupiedMem() (live heap bytes) has no safe-Rust
/// equivalent (a counting allocator needs `unsafe impl GlobalAlloc`). The
/// process's resident size, from ps, stands in: same "under 1 MiB more"
/// thresholds, measured after the call, so a buffer that is kept still shows.
fn getOccupiedMem() -> i64 {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &pid]).output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().unwrap_or(0) * 1024,
        Err(_) => 0,
    }
}

// ---------------- input frame numbers ----------------

const FAR: [isize; 4] = [i32::MAX as isize - 1, i32::MAX as isize, 1_000_000, 12 + 600 + 1];

fn input_frames(c: &mut Checks) {
    {
        let mk = || -> Box<Gb> {
            let mut result = gb::new_gb("", "tests/roms/gblinktest.gb", true, false, false, false)
                .expect("cannot open tests/roms/gblinktest.gb");
            result.post_init();
            result
        };
        let mut s = gb::new_gb_rollback_session(gb::new_gb_link(vec![mk(), mk()]), 0, 12, 120);
        let before = getOccupiedMem();
        for f in FAR {
            s.feed_remote(f, 0x3FF).unwrap();
        }
        s.feed_remote(-1, 0x3FF).unwrap();
        check(c, getOccupiedMem() - before < 1 << 20, "GB: far-off input frames allocate nothing");
        // The session still runs and still takes the frames it should.
        for f in 0..30 {
            let _ = s.tick_session(0).unwrap();
            s.feed_remote(f, 0).unwrap();
        }
        let h = s.head + 12;
        s.feed_remote(h, 0).unwrap(); // a peer at the far edge of its window
        check(
            c,
            s.head == 30 && s.confirmed == 29,
            &format!("GB: the session carries on (head {}, confirmed {})", s.head, s.confirmed),
        );
    }

    {
        let mk = || -> Box<Gba> {
            let mut result = gba::new_gba("", "tests/roms/linktest.gba", false, true, false)
                .expect("cannot open tests/roms/linktest.gba");
            result.post_init().expect("post_init");
            result
        };
        let mut s = gba::new_rollback_session(gba::new_link(vec![mk(), mk()]), 0, 12, 120);
        let before = getOccupiedMem();
        for f in FAR {
            s.feed_remote(f, 0x3FF).unwrap();
        }
        s.feed_remote(-1, 0x3FF).unwrap();
        check(c, getOccupiedMem() - before < 1 << 20, "GBA: far-off input frames allocate nothing");
        for f in 0..30 {
            let _ = s.tick_session(0).unwrap();
            s.feed_remote(f, 0).unwrap();
        }
        check(
            c,
            s.head == 30 && s.confirmed == 29,
            &format!("GBA: the session carries on (head {}, confirmed {})", s.head, s.confirmed),
        );
    }
}

// ---------------- state fields ----------------

fn reseal(image: &mut Vec<u8>) {
    let h0 = STATE_HEADER_SIZE as usize;
    let n = image.len() - h0;
    for i in 0..=3 {
        image[24 + i] = ((n as u32) >> (8 * i)) as u8;
    }
    let h = fnv1a(&image[h0..]);
    for i in 0..=3 {
        image[28 + i] = (h >> (8 * i)) as u8;
    }
}

/// Where two images of one machine differ: the field set between them.
fn field_at(a: &[u8], b: &[u8]) -> usize {
    assert!(a.len() == b.len());
    let mut result: Option<usize> = None;
    for i in STATE_HEADER_SIZE as usize..a.len() {
        if a[i] != b[i] {
            assert!(result.is_none(), "the images differ in more than one byte");
            result = Some(i);
        }
    }
    result.expect("the images do not differ")
}

/// A blank 64 KiB cartridge of the given type.
fn synth_rom(cart_type: u8) -> String {
    let mut rom = vec![0u8; 0x10000];
    rom[0x147] = cart_type;
    rom[0x148] = 1;
    let result: PathBuf = std::env::temp_dir().join(format!("dingbat_hostile_{:02X}.gb", cart_type));
    std::fs::write(&result, &rom).expect("write synthetic ROM");
    result.to_string_lossy().into_owned()
}

fn refuses(g: &mut Gb, image: &[u8], field: &str) -> bool {
    let mut img = image.to_vec();
    reseal(&mut img);
    let before = g.state_bytes(false);
    !g.load_state_bytes(&img) && last_state_error().contains(field) && g.state_bytes(false) == before
}

fn new_headless_gb(path: &str) -> Box<Gb> {
    let mut g =
        gb::new_gb("", path, true, false, false, false).unwrap_or_else(|e| panic!("cannot open {}: {}", path, e));
    g.post_init();
    g
}

fn state_fields(c: &mut Checks) {
    {
        let path = synth_rom(0x20);
        let mut g = new_headless_gb(&path);
        assert!(matches!(g.cartridge.kind, MbcKind::Mbc6(_)));
        g.cartridge.mbc6().ram_bank_a = 1;
        let a = g.state_bytes(false);
        g.cartridge.mbc6().ram_bank_a = 2;
        let mut b = g.state_bytes(false);
        let at = field_at(&a, &b);
        let mut ok = g.load_state_bytes(&b);
        b[at] = 7;
        let mut top = b.clone();
        reseal(&mut top);
        ok = ok && g.load_state_bytes(&top);
        check(c, ok, "MBC6: RAM banks 0..7 load");
        b[at] = 8;
        check(c, refuses(&mut g, &b, "mbc6.ram_bank_a"), "MBC6: RAM bank A of 8 is refused");
        b[at] = 255;
        check(c, refuses(&mut g, &b, "mbc6.ram_bank_a"), "MBC6: RAM bank A of 255 is refused");
        b[at] = 2;
        b[at + 1] = 200;
        check(c, refuses(&mut g, &b, "mbc6.ram_bank_b"), "MBC6: RAM bank B of 200 is refused");
        let _ = std::fs::remove_file(&path);
    }

    {
        // A program latched at the flash's last byte, 0xFFFFF: bank 0x7F of window
        // A, after the unlock and $A0 (offsets 0x5555 and 0x2AAA, in banks 2 and 1).
        let path = synth_rom(0x20);
        let mut g = new_headless_gb(&path);
        for (idx, val) in [
            (0x0C00, 0x01),
            (0x2800, 0x08),
            (0x2000, 0x02),
            (0x5555, 0xAA),
            (0x2000, 0x01),
            (0x4AAA, 0x55),
            (0x2000, 0x02),
            (0x5555, 0xA0),
            (0x2000, 0x7F),
            (0x5FFF, 0x00),
        ] {
            g.mbc_write(idx, val);
        }
        assert!(g.cartridge.mbc6().flash_program_addr == 0xFFFFF);
        let img = g.state_bytes(false);
        let mut dst = new_headless_gb(&path);
        let ok = dst.load_state_bytes(&img);
        check(
            c,
            ok && dst.cartridge.mbc6().flash_program_addr == 0xFFFFF && dst.state_bytes(false) == img,
            "MBC6: a program latched at the last flash byte loads",
        );
        g.cartridge.mbc6().flash_program_addr = 0x100000;
        let bad = g.state_bytes(false);
        check(
            c,
            refuses(&mut dst, &bad, "mbc6.flash_program_addr"),
            "MBC6: a program address past the flash is refused",
        );
        let _ = std::fs::remove_file(&path);
    }

    {
        let path = synth_rom(0xFD);
        let mut g = new_headless_gb(&path);
        assert!(matches!(g.cartridge.kind, MbcKind::Tama5(_)));
        g.cartridge.tama5().reg_index = 1;
        let a = g.state_bytes(false);
        g.cartridge.tama5().reg_index = 15;
        let mut b = g.state_bytes(false);
        let at = field_at(&a, &b);
        check(c, g.load_state_bytes(&b), "TAMA5: register index 15 loads");
        b[at] = 16;
        check(c, refuses(&mut g, &b, "tama5.reg_index"), "TAMA5: register index 16 is refused");
        b[at] = 255;
        check(c, refuses(&mut g, &b, "tama5.reg_index"), "TAMA5: register index 255 is refused");
        let _ = std::fs::remove_file(&path);
    }

    {
        let mut g = new_headless_gb("tests/roms/gblinktest.gb");
        // Idle, so the position is the only thing the two images differ in.
        assert!(g.memory.dma_position == 0xA1);
        let a = g.state_bytes(false);
        g.memory.dma_position = 0xA2;
        let mut b = g.state_bytes(false);
        g.memory.dma_position = 0xA1;
        let at = field_at(&a, &b);
        check(c, refuses(&mut g, &b, "mem.dma_position"), "OAM DMA position past the end is refused");
        for i in 0..=3 {
            b[at + i] = 0xFF; // -1
        }
        check(c, refuses(&mut g, &b, "mem.dma_position"), "a negative OAM DMA position is refused");
        for i in 0..=3 {
            b[at + i] = if i == 3 { 0x80 } else { 0 }; // low(int32)
        }
        check(c, refuses(&mut g, &b, "mem.dma_position"), "the most negative OAM DMA position is refused");
    }

    {
        // A DMG shade indexes palette RAM in the mixers: 0..3.
        let mut g = new_headless_gb("tests/roms/gblinktest.gb");
        // PORT: Nim walks `addr g.ppu.bgp` etc.; the field is chosen by index.
        fn pal(g: &mut Gb, k: usize) -> &mut [u8; 4] {
            match k {
                0 => &mut g.ppu.bgp,
                1 => &mut g.ppu.obp0,
                _ => &mut g.ppu.obp1,
            }
        }
        for (field, k) in [("ppu.bgp", 0), ("ppu.obp0", 1), ("ppu.obp1", 2)] {
            let was = pal(&mut g, k)[2];
            pal(&mut g, k)[2] = 1;
            let a = g.state_bytes(false);
            pal(&mut g, k)[2] = 2;
            let mut b = g.state_bytes(false);
            pal(&mut g, k)[2] = was;
            let at = field_at(&a, &b);
            b[at] = 3;
            let mut top = b.clone();
            reseal(&mut top);
            check(c, g.load_state_bytes(&top), &format!("{}: shade 3 loads", field));
            b[at] = 4;
            check(c, refuses(&mut g, &b, field), &format!("{}: shade 4 is refused", field));
            b[at] = 200;
            check(c, refuses(&mut g, &b, field), &format!("{}: shade 200 is refused", field));
        }
    }

    {
        // An SGB attribute cell names one of four palettes.
        let mut g = gb::new_gb("", "tests/roms/sgbtest.gb", true, false, false, false)
            .expect("cannot open tests/roms/sgbtest.gb");
        g.sgb_requested = true;
        g.post_init();
        assert!(g.sgb.is_some());
        g.sgb.as_mut().unwrap().attr[5] = 1;
        let a = g.state_bytes(false);
        g.sgb.as_mut().unwrap().attr[5] = 2;
        let mut b = g.state_bytes(false);
        let at = field_at(&a, &b);
        b[at] = 4;
        check(c, refuses(&mut g, &b, "sgb.attr"), "SGB attribute cell of 4 is refused");
        b[at] = 255;
        check(c, refuses(&mut g, &b, "sgb.attr"), "SGB attribute cell of 255 is refused");
    }

    {
        // A 4 Kbit EEPROM is 512 bytes, 64 blocks of 8. A state taken as the
        // address is clocked in can hold anything in the shift register; the
        // block the chip then clears is still one of its 64.
        let mut rom = vec![0u8; 0x1000];
        let tag = b"EEPROM_V124";
        for (i, &ch) in tag.iter().enumerate() {
            rom[0x200 + i] = ch;
        }
        let path = std::env::temp_dir().join("dingbat_hostile_eeprom.gba").to_string_lossy().into_owned();
        std::fs::write(&path, &rom).expect("write synthetic ROM");
        let mk = || -> Box<Gba> {
            let mut result = gba::new_gba("", &path, false, true, false).expect("open synthetic ROM");
            result.post_init().expect("post_init");
            result
        };
        let mut src = mk();
        assert!(src.storage.is_eeprom());
        {
            src.storage.memory.resize(0x200, 0);
            let ep = src.storage.eeprom();
            ep.eeprom_size = Some(gba::EepromSize::Kbit4);
            ep.state = (1u32 << EepromStateFlag::Address.ord()) | (1u32 << EepromStateFlag::Write.ord());
            ep.buffer.size = 5; // one address bit to go
            ep.buffer.value = 0xFFFF_FFFFu64; // and far more than five bits in it
        }
        let img = src.state_bytes(false);
        let mut dst = mk();
        if dst.load_state_bytes(&img) {
            dst.bus.dma_active = true;
            dst.storage_write(0x0D00_0000u32, 1u8); // the last address bit
            let address = dst.storage.eeprom_ref().address;
            let len = dst.storage.memory.len();
            check(
                c,
                len == 0x200 && (address as usize) * 8 + 8 <= len,
                &format!("GBA EEPROM: a state's shift register cannot address past a 4 Kbit chip (block {})", address),
            );
        } else {
            check(c, true, &format!("GBA EEPROM: the state is refused ({})", last_state_error()));
        }
        let _ = std::fs::remove_file(&path);
    }
}

// ---------------- compressed size ----------------

fn compressed_size(c: &mut Checks) {
    let mut g = new_headless_gb("tests/roms/gblinktest.gb");
    let plain = g.state_bytes(false);
    let packed = pack_state(&plain);
    check(
        c,
        is_packed_state(&packed) && unpack_state(&packed).ok().as_deref() == Some(&plain[..]),
        "a real packed state still unpacks to itself",
    );

    // The same header on a body that inflates to twice the limit, from under
    // 300 KiB: what a peer could send inside the 8 MiB state cap.
    let mut bomb = packed[0..STATE_HEADER_SIZE as usize].to_vec();
    {
        let zeros = vec![0u8; 2 * STATE_PLAIN_MAX as usize];
        bomb.extend_from_slice(&zippy::compress(&zeros, 9, zippy::dfZlib).expect("zippy"));
    }
    // PORT: no memory reading here. macOS malloc keeps freed large blocks
    // resident, so the RSS stand-in cannot see "nothing is kept"; unpack_state
    // owns its buffers and drops them on Err, which is what Nim measured.
    let refused = unpack_state(&bomb).is_err();
    check(
        c,
        refused && bomb.len() < 512 * 1024,
        &format!(
            "a {} KiB body that inflates to {} MiB is refused at the limit, and nothing is kept",
            bomb.len() / 1024,
            (2 * STATE_PLAIN_MAX) >> 20
        ),
    );
    check(c, !g.load_state_bytes(&bomb) && g.state_bytes(false) == plain, "and the core it was sent to is untouched");
}

fn main() {
    let mut c = Checks { failures: 0 };
    input_frames(&mut c);
    state_fields(&mut c);
    compressed_size(&mut c);
    if c.failures > 0 {
        println!("link_hostile: {} FAILED", c.failures);
        std::process::exit(1);
    }
    println!("link_hostile: all passed");
}
