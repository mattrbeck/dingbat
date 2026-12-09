//! Port of tests/nds_cheats_test.nim: DS cheat codes (nds/cheats.nim)
//! against a flat test memory, every Action Replay DS and CodeBreaker DS code
//! type the engine runs, and the refusals.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::nds::cheats::{errors, load, run};
use dingbat_core::nds::types::{DsCheatMem, DsCheats};
use std::cell::Cell;
use std::collections::HashMap;

#[derive(Default)]
struct Mem {
    b: HashMap<u32, u8>,
}

fn rd(m: &Mem, a: u32, n: isize) -> u32 {
    let mut result = 0u32;
    for i in 0..n {
        result = result | ((*m.b.get(&(a + i as u32)).unwrap_or(&0) as u32) << (8 * i));
    }
    result
}
fn wr(m: &mut Mem, a: u32, v: u32, n: isize) {
    for i in 0..n {
        m.b.insert(a + i as u32, ((v >> (8 * i)) & 0xFF) as u8);
    }
}

/// PORT: Nim's `hooks(m)` builds six closures over `m`; here the trait
/// `DsCheatMem` over a borrow of it.
struct Hooks<'a>(&'a mut Mem);

impl DsCheatMem for Hooks<'_> {
    fn read8(&mut self, a: u32) -> u32 {
        rd(self.0, a, 1)
    }
    fn read16(&mut self, a: u32) -> u32 {
        rd(self.0, a & !1u32, 2)
    }
    fn read32(&mut self, a: u32) -> u32 {
        rd(self.0, a & !3u32, 4)
    }
    fn write8(&mut self, a: u32, v: u32) {
        wr(self.0, a, v, 1)
    }
    fn write16(&mut self, a: u32, v: u32) {
        wr(self.0, a & !1u32, v, 2)
    }
    fn write32(&mut self, a: u32, v: u32) {
        wr(self.0, a & !3u32, v, 4)
    }
}

fn hooks(m: &mut Mem) -> Hooks<'_> {
    Hooks(m)
}

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, what: &str) {
    if !cond {
        failures.set(failures.get() + 1);
        println!("FAIL: {}", what);
    }
}

fn run1(codes: &str, m: &mut Mem, frames: isize, gamecode: u32) -> DsCheats {
    let mut result = DsCheats { gamecode: gamecode, ..Default::default() };
    load(&mut result, &(String::from("[x] t\n") + codes + "\n"));
    check(errors(&result) == "", &(String::from("parses: ") + &errors(&result)));
    for _ in 0..frames {
        run(Some(&mut result), &mut hooks(m));
    }
    result
}

fn refused(codes: &str, gamecode: u32) -> String {
    let mut e = DsCheats { gamecode: gamecode, ..Default::default() };
    load(&mut e, &(String::from("[x] t\n") + codes + "\n"));
    errors(&e)
}

const GAME: u32 = 0x4B504945u32; // "EIPK" as the header's bytes read little-endian

fn main() {
    // writes
    {
        let mut m = Mem::default();
        let _ = run1("02000000 11223344\n12000010 0000AABB\n22000020 000000CC", &mut m, 1, 0);
        check(rd(&m, 0x02000000, 4) == 0x11223344, "AR 0: word");
        check(rd(&m, 0x02000010, 2) == 0xAABB, "AR 1: half");
        check(rd(&m, 0x02000020, 1) == 0xCC && rd(&m, 0x02000021, 1) == 0, "AR 2: byte only");
    }

    // conditions
    {
        let mut m = Mem::default();
        wr(&mut m, 0x02000100, 5, 4);
        // 3: IF Y > word; 4: Y < word; 5: =; 6: <>; each guarding a byte write
        let _ = run1(
            "32000100 00000006
22000200 00000001
D0000000 00000000
42000100 00000006
22000201 00000001
D0000000 00000000
52000100 00000005
22000202 00000001
D0000000 00000000
62000100 00000005
22000203 00000001
D0000000 00000000",
            &mut m,
            1,
            0,
        );
        check(rd(&m, 0x02000200, 1) == 1, "AR 3: 6 > 5");
        check(rd(&m, 0x02000201, 1) == 0, "AR 4: not 6 < 5");
        check(rd(&m, 0x02000202, 1) == 1, "AR 5: 5 = 5");
        check(rd(&m, 0x02000203, 1) == 0, "AR 6: not 5 <> 5");
        // 7-A: masked halfword, (not ZZZZ) and half
        wr(&mut m, 0x02000300, 0xFF34, 2);
        let _ = run1(
            "92000300 FF000034
22000210 00000001
D0000000 00000000
A2000300 FF000034
22000211 00000001
D0000000 00000000
72000300 FF000035
22000212 00000001
D0000000 00000000
82000300 FF000033
22000213 00000001
D0000000 00000000",
            &mut m,
            1,
            0,
        );
        check(rd(&m, 0x02000210, 1) == 1, "AR 9: masked equal");
        check(rd(&m, 0x02000211, 1) == 0, "AR A: not unequal");
        check(rd(&m, 0x02000212, 1) == 1, "AR 7: 35 > 34");
        check(rd(&m, 0x02000213, 1) == 1, "AR 8: 33 < 34");
    }

    // nesting
    {
        // a false outer IF keeps an inner true one from running; ENDIF restores
        let mut m = Mem::default();
        wr(&mut m, 0x02000000, 1, 4);
        let _ = run1(
            "52000000 00000002
52000000 00000001
22000400 00000001
D0000000 00000000
22000401 00000001
D0000000 00000000
22000402 00000001",
            &mut m,
            1,
            0,
        );
        check(rd(&m, 0x02000400, 1) == 0, "inner true IF under a false one");
        check(rd(&m, 0x02000401, 1) == 0, "after the inner ENDIF, still the outer false");
        check(rd(&m, 0x02000402, 1) == 1, "after both ENDIFs");
    }

    // registers
    {
        let mut m = Mem::default();
        wr(&mut m, 0x02000500, 0x02000600, 4); // a pointer
        wr(&mut m, 0x02000710, 0xDEAD0001u32, 4);
        let _ = run1(
            "B2000500 00000000
00000010 CAFEBABE
D2000000 00000000
D3000000 02000700
D5000000 12345678
D6000000 00000000
D4000000 00000001
D6000000 00000000
D7000000 00000000
D8000000 00000000
DC000000 00000005
D9000000 00000000
D3000000 00000000
D6000000 02000720",
            &mut m,
            1,
            0,
        );
        check(rd(&m, 0x02000610, 4) == 0xCAFEBABEu32, "B: offset from a pointer, then a write at it");
        check(rd(&m, 0x02000700, 4) == 0x12345678, "D6 then offset + 4");
        check(rd(&m, 0x02000704, 4) == 0x12345679, "D4 add, D6 at the moved offset");
        check(rd(&m, 0x02000708, 2) == 0x5679, "D7 then offset + 2");
        check(rd(&m, 0x0200070A, 1) == 0x79, "D8 then offset + 1");
        check(rd(&m, 0x02000720, 4) == 0xDEAD0001u32, "DC 70Bh + 5, D9 reads [710h], D6 writes it");
    }

    // loop
    {
        // FOR 4 passes of: datareg += 1; byte at offset; offset + 1 (D8)
        let mut m = Mem::default();
        let _ = run1(
            "D3000000 02000800
D5000000 00000000
C0000000 00000003
D4000000 00000001
D8000000 00000000
D1000000 00000000
D3000000 00000000
22000900 000000EE",
            &mut m,
            1,
            0,
        );
        for i in 0..=3 {
            check(rd(&m, 0x02000800 + i as u32, 1) == (i + 1) as u32, &format!("loop pass {}", i));
        }
        check(rd(&m, 0x02000804, 1) == 0, "four passes, not five");
        check(rd(&m, 0x02000900, 1) == 0xEE, "after NEXT the list goes on");
        // D2: NEXT, then FLUSH clears offset and datareg
        let mut m2 = Mem::default();
        wr(&mut m2, 0x02000A00, 0xFFFF, 2);
        let _ = run1(
            "D3000000 02000000
C0000000 00000001
D1000000 00000000
D5000000 00000077
C0000000 00000000
D2000000 00000000
D7000000 02000A00",
            &mut m2,
            1,
            0,
        );
        check(rd(&m2, 0x02000A00, 2) == 0, "D2 flushed datareg and offset");
    }

    // counter
    {
        // C5: counter + 1, IF (counter and 3) = 0 -> every fourth frame
        let mut m = Mem::default();
        let mut e = DsCheats::default();
        load(&mut e, "[x] c\nC5000000 00000003\nD4000000 00000000\n12000B00 00000001\nD0000000 00000000\n");
        let mut hits = 0isize;
        for f in 0..12 {
            wr(&mut m, 0x02000B00, 0, 2);
            run(Some(&mut e), &mut hooks(&mut m));
            if rd(&m, 0x02000B00, 2) == 1 {
                hits += 1;
            }
        }
        check(hits == 3, &format!("C5 every fourth of 12 frames: {}", hits));
    }

    // copies
    {
        let mut m = Mem::default();
        // E: 10 parameter bytes to 0x02000C00; then F copies 8 bytes from offset
        let _ = run1(
            "E2000C00 0000000A
44332211 88776655
0000AA99 00000000
D3000000 02000C00
F2000D00 00000008",
            &mut m,
            1,
            0,
        );
        for (i, b) in [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA].iter().enumerate() {
            check(rd(&m, 0x02000C00 + i as u32, 1) == *b as u32, &format!("E byte {}", i));
        }
        check(rd(&m, 0x02000C0A, 1) == 0, "E wrote 10 bytes only");
        check(rd(&m, 0x02000D00, 4) == 0x44332211 && rd(&m, 0x02000D04, 4) == 0x88776655u32, "F copy");
    }

    // runaway
    {
        // A loop of 2^32 passes stops at the step limit
        let mut m = Mem::default();
        let _ = run1("C0000000 FFFFFFFF\nD4000000 00000001\nD1000000 00000000", &mut m, 1, 0);
        check(true, "returns");
    }

    // refusals
    {
        check(refused("C4000000 00000000", 0).contains("C4"), "C4 refused");
        check(refused("0200000G 00000000", 0).contains("hex"), "not hex");
        check(refused("0200000 00000000", 0).contains("two 8-digit"), "short word");
        check(refused("E2000000 00000010\n00000000 00000000", 0).contains("E code"), "E short of parameter lines");
        check(refused("C1000000 00000000", 0).contains("unknown"), "C1 unknown");
        check(refused("ABCD-12345678\n02000000 00000001", 0) == "", "a game ID line is skipped");
    }

    // codebreaker
    {
        let be = (GAME >> 24) | ((GAME >> 8) & 0xFF00) | ((GAME << 8) & 0xFF0000) | (GAME << 24);
        let hdr = format!("8000ABCD {:08X}\n", be);
        let mut m = Mem::default();
        wr(&mut m, 0x02000010, 10, 2);
        wr(&mut m, 0x02000020, 0x0F, 1);
        wr(&mut m, 0x02000030, 0x02000100, 4);
        wr(&mut m, 0x02000040, 0x1234, 2);
        let _ = run1(
            &(hdr.clone()
                + "02000000 000000AB
12000002 0000CDEF
22000004 01234567
32000010 00010005
3A000014 00000003
72000020 000000F0
72000021 001000FF
62000030 000000EE
00000004 00000000
42000200 20030002
00000001 00000002
D2000040 0100ABCD
02000300 00000001
D2000040 01001234
02000301 00000001"),
            &mut m,
            1,
            GAME,
        );
        check(rd(&m, 0x02000000, 1) == 0xAB, "CB 0: byte");
        check(rd(&m, 0x02000002, 2) == 0xCDEF, "CB 1: half");
        check(rd(&m, 0x02000004, 4) == 0x01234567, "CB 2: word");
        check(rd(&m, 0x02000010, 2) == 15, "CB 3: half add");
        check(rd(&m, 0x02000014, 4) == 3, "CB 38: word add");
        check(rd(&m, 0x02000020, 1) == 0xFF, "CB 7: OR");
        check(rd(&m, 0x02000021, 1) == 0, "CB 7: AND");
        check(rd(&m, 0x02000104, 1) == 0xEE, "CB 6: [[X]+Z] = YY");
        check(
            rd(&m, 0x02000200, 1) == 1 && rd(&m, 0x02000202, 1) == 3 && rd(&m, 0x02000204, 1) == 5,
            "CB 4: byte fill, step 2, value + 2",
        );
        check(rd(&m, 0x02000300, 1) == 0, "CB D: false skips its line");
        check(rd(&m, 0x02000301, 1) == 1, "CB D: true runs it");
        check(refused("8000ABCD 11111111\n02000000 00000001", GAME).contains("another game"), "CB other game");
        check(
            refused(&format!("0000ABCD {:08X}\n02000000 00000001", be), GAME).contains("encrypted"),
            "CB encrypted refused",
        );
        check(refused(&(hdr.clone() + "A0000000 00000000"), GAME).contains("hook"), "CB hooks refused");
        check(refused(&(hdr.clone() + "BEEFC0DE 00000000"), GAME).contains("BEEFC0DE"), "CB key change refused");
    }

    if failures.get() > 0 {
        println!("{} failed", failures.get());
        std::process::exit(1);
    }
    println!("nds_cheats_test: all passed");
}
