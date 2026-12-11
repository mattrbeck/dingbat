//! Unit tests for the cheat-code engine (port of tests/cheats_test.nim).
//!   cargo build --profile testrel -p dingbat-tests --bin cheats_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::collections::HashMap;

use dingbat_core::common::cheats::*;

/// (ops, error) as the checks below read them; error "" when it parsed.
fn parse_cheat(platform: CheatPlatform, codes: &str, fmt: CheatFormat) -> (Vec<CheatOp>, String) {
    dingbat_core::common::cheats::parse_cheat(platform, codes, fmt)
        .map_or_else(|e| (Vec::new(), e), |ops| (ops, String::new()))
}

/// Address-keyed mock memory + hooks, for exercising apply_ram with arbitrary
/// addresses (indirect pointers, KEYINPUT, etc.).
// PORT: Nim's closures over a `ref Table` -> a struct borrowing the map.
struct MockMem<'a> {
    store: &'a mut HashMap<u32, u8>,
}

fn mock_mem(store: &mut HashMap<u32, u8>) -> MockMem<'_> {
    MockMem { store }
}

impl MockMem<'_> {
    fn r8(&self, a: u32) -> u8 {
        *self.store.get(&a).unwrap_or(&0)
    }
}

impl MemHooks for MockMem<'_> {
    fn read8(&mut self, a: u32) -> u8 {
        self.r8(a)
    }
    fn read16(&mut self, a: u32) -> u16 {
        self.r8(a) as u16 | ((self.r8(a + 1) as u16) << 8)
    }
    fn read32(&mut self, a: u32) -> u32 {
        let mut v = 0u32;
        for i in 0u32..4u32 {
            v |= (self.r8(a + i) as u32) << (i * 8);
        }
        v
    }
    fn write8(&mut self, a: u32, v: u8) {
        self.store.insert(a, v);
    }
    fn write16(&mut self, a: u32, v: u16) {
        self.store.insert(a, v as u8);
        self.store.insert(a + 1, (v >> 8) as u8);
    }
    fn write32(&mut self, a: u32, v: u32) {
        for i in 0u32..4u32 {
            self.store.insert(a + i, (v >> (i * 8)) as u8);
        }
    }
}

/// The 256-byte array mock of the "apply OR / AND / ADD / cond" block.
// PORT: Nim's closures over a local array -> a struct borrowing it.
struct ArrayMem<'a> {
    ram: &'a mut [u8; 0x100],
}

impl ArrayMem<'_> {
    fn rd(&self, a: u32) -> u32 {
        self.ram[(a & 0xFF) as usize] as u32 | ((self.ram[((a + 1) & 0xFF) as usize] as u32) << 8)
    }
}

impl MemHooks for ArrayMem<'_> {
    fn read8(&mut self, a: u32) -> u8 {
        self.ram[(a & 0xFF) as usize]
    }
    fn read16(&mut self, a: u32) -> u16 {
        self.rd(a) as u16
    }
    fn read32(&mut self, a: u32) -> u32 {
        self.rd(a) | (self.rd(a + 2) << 16)
    }
    fn write8(&mut self, a: u32, v: u8) {
        self.ram[(a & 0xFF) as usize] = v;
    }
    fn write16(&mut self, a: u32, v: u16) {
        self.ram[(a & 0xFF) as usize] = v as u8;
        self.ram[((a + 1) & 0xFF) as usize] = (v >> 8) as u8;
    }
    fn write32(&mut self, a: u32, v: u32) {
        for i in 0u32..4u32 {
            self.ram[((a + i) & 0xFF) as usize] = (v >> (i * 8)) as u8;
        }
    }
}

macro_rules! check {
    ($failures:ident, $label:expr, $cond:expr) => {
        if $cond {
            println!("  ok  {}", $label);
        } else {
            println!("  FAIL {}", $label);
            $failures += 1;
        }
    };
}

fn main() {
    let mut failures = 0;

    println!("== GB GameShark ==");
    {
        // Pokemon Red/Blue money: write 0x99 to 0xD347. Verified vector. The
        // leading digits are the SRAM bank (Pan Docs), carried in address bits
        // 16-23; only an $A000-BFFF target consults them (gb.nim apply_cheats).
        let (ops, err) = parse_cheat(CheatPlatform::Gb, "019947D3", CheatFormat::Auto);
        check!(failures, "parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "action write8", ops[0].action == CheatAction::Write8);
        check!(
            failures,
            format!("address 0xD347 (got {:04X})", ops[0].address & 0xFFFF),
            (ops[0].address & 0xFFFF) == 0xD347
        );
        check!(failures, format!("bank 0x01 (got {:02X})", ops[0].address >> 16), (ops[0].address >> 16) == 0x01);
        check!(failures, format!("value 0x99 (got {:02X})", ops[0].value), ops[0].value == 0x99);
    }

    println!("== GB Game Genie ==");
    {
        // Jeff Frohwein's published worked example (devrs.com/gb/files/gg.html):
        // 068-5FF-E66 patches $085F from $03 to $06 ("start with 7 lives").
        let (ops, err) = parse_cheat(CheatPlatform::Gb, "068-5FF-E66", CheatFormat::Auto);
        check!(failures, "parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "action rompatch", ops[0].action == CheatAction::RomPatch);
        check!(failures, format!("value 0x06 (got {:02X})", ops[0].value), ops[0].value == 0x06);
        check!(failures, format!("address 0x085F (got {:04X})", ops[0].address), ops[0].address == 0x085F);
        check!(failures, format!("compare 0x03 (got {:?})", ops[0].compare), ops[0].compare == Some(0x03));
    }

    {
        // 6-digit (no compare) form still parses.
        let (ops, err) = parse_cheat(CheatPlatform::Gb, "068-5FF", CheatFormat::Auto);
        check!(failures, "6-digit parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "no compare", ops[0].compare.is_none());
        check!(failures, "same address", ops[0].address == 0x085F);
    }

    println!("== GBA cipher round-trips (PARv3 seeds) ==");
    {
        const seeds: [u32; 4] = [0x7AA9648Fu32, 0x7FAE6994u32, 0xC0EFAAD5u32, 0x42712C57u32];
        let mut ok = true;
        for a in [0x02000000u32, 0x03001234u32, 0xDEADBEEFu32, 0x00000000u32] {
            for b in [0x00000063u32, 0xFFFFFFFFu32, 0x12345678u32] {
                let mut e1 = a;
                let mut e2 = b;
                gba_gs_encrypt(&mut e1, &mut e2, seeds);
                let mut d1 = e1;
                let mut d2 = e2;
                gba_gs_decrypt(&mut d1, &mut d2, seeds);
                if d1 != a || d2 != b {
                    ok = false;
                }
            }
        }
        check!(failures, "decrypt(encrypt(x)) == x for all samples", ok);
    }

    println!("== GBA PARv3: real FireRed master decrypts to game id + marker ==");
    {
        // The authentic Pokémon FireRed (USA) master code. Its second word must
        // decrypt to op1=0x45525042 ('BPRE' = FireRed game id) + op2=0x001DC0DE.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "72BC6DFB E9CA5465\nA47FB2DC 1AF3CA86", CheatFormat::Auto);
        check!(failures, "master parses with no error", err.len() == 0);
        // Both lines are verification/game-id -> recognised, no-op (not a write).
        check!(failures, "master is inert (no writes)", ops.iter().all(|it| it.action == CheatAction::Unsupported));
        const seeds: [u32; 4] = [0x7AA9648Fu32, 0x7FAE6994u32, 0xC0EFAAD5u32, 0x42712C57u32];
        let mut a = 0xA47FB2DCu32;
        let mut b = 0x1AF3CA86u32;
        gba_gs_decrypt(&mut a, &mut b, seeds);
        check!(
            failures,
            format!("ID line decrypts to 'BPRE' 001DC0DE (got {:08X} {:08X})", a, b),
            a == 0x45525042u32 && b == 0x001DC0DEu32
        );
        a = 0x72BC6DFBu32;
        b = 0xE9CA5465u32;
        gba_gs_decrypt(&mut a, &mut b, seeds);
        check!(
            failures,
            format!("hook line decrypts to C40005F0 00008401 (got {:08X} {:08X})", a, b),
            a == 0xC40005F0u32 && b == 0x00008401u32
        );
    }

    println!("== Real published codes (documented effect -> decoded op) ==");
    {
        // Pokémon Emerald (U) master code, as published everywhere: decrypts to a
        // hook at 080005EC + the 'BPEE' game ID, so it must parse as two inert
        // lines with no error.
        const seeds: [u32; 4] = [0x7AA9648Fu32, 0x7FAE6994u32, 0xC0EFAAD5u32, 0x42712C57u32];
        let mut a = 0xA86CDBA5u32;
        let mut b = 0x19BA49B3u32;
        gba_gs_decrypt(&mut a, &mut b, seeds);
        check!(
            failures,
            format!("Emerald ID line = 'BPEE' 001DC0DE (got {:08X} {:08X})", a, b),
            a == 0x45455042u32 && b == 0x001DC0DEu32
        );
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "D8BAE4D9 4864DCE5\nA86CDBA5 19BA49B3", CheatFormat::Auto);
        check!(
            failures,
            "Emerald master parses, inert",
            err.len() == 0 && ops.len() == 2 && ops.iter().all(|it| it.action == CheatAction::Unsupported)
        );
    }
    {
        // Pokémon Emerald walk-through-walls (published two-liner): a ROM patch
        // "00000000 18049603 / 00002000 00000000" = [8000000+049603*2] = 2000.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "7881A409 E2026E0C\n8E883EFF 92E9660D", CheatFormat::Auto);
        check!(failures, "Emerald WTW parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "is a ROM patch", ops.len() == 1 && ops[0].action == CheatAction::RomPatch);
        check!(
            failures,
            format!("patch addr 0x08092C06 (got {:08X})", ops[0].address),
            ops[0].address == 0x08092C06u32
        );
        check!(
            failures,
            format!("patch value 0x2000 width 2 (got {:04X}/{})", ops[0].value, ops[0].width),
            ops[0].value == 0x2000 && ops[0].width == 2
        );
    }
    {
        // Pokémon Emerald "max money" (published): 32-bit write of 999999 (0F423F)
        // to 02025E90, the money field of the save block.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "C051CCF6 975E8DA1", CheatFormat::Auto);
        check!(failures, "Emerald money parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "write32", ops[0].action == CheatAction::Write32);
        check!(failures, format!("addr 0x02025E90 (got {:08X})", ops[0].address), ops[0].address == 0x02025E90u32);
        check!(failures, format!("value 999999 (got {})", ops[0].value), ops[0].value == 999_999);
    }
    {
        // Pokémon FireRed "max money" (published): 999999 to 020257BC.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "29C78059 96542194", CheatFormat::Auto);
        check!(failures, "FireRed money parses", err.len() == 0 && ops.len() == 1);
        check!(
            failures,
            "write32 @ 0x020257BC = 999999",
            ops[0].action == CheatAction::Write32 && ops[0].address == 0x020257BCu32 && ops[0].value == 999_999
        );
    }
    {
        // GBATEK's own worked example: "ii=18h+02h+40h=5Ah, produces
        // IF [a0aaaaa]<zzzz THEN next 2 codes" (signed <, 16-bit, next two).
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "5A201000 00000064", CheatFormat::GbaRaw);
        check!(failures, "GBATEK 5A example parses", err.len() == 0 && ops.len() == 1);
        check!(
            failures,
            "IF [02001000] <s 0064 THEN next 2",
            ops[0].action == CheatAction::Cond
                && ops[0].cmp == CheatCmp::LtS
                && ops[0].width == 2
                && ops[0].skip == 2
                && ops[0].address == 0x02001000u32
                && ops[0].value == 0x64
        );
    }
    {
        // GBATEK CodeBreaker "D0000020 yyyy  IF [joypad] AND yyyy = 0 THEN (next
        // code)": a KEYINPUT gate on the buttons in yyyy (active low).
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "D0000020 0300", CheatFormat::Auto);
        check!(failures, "CB joypad gate parses", err.len() == 0 && ops.len() == 1);
        check!(
            failures,
            "gate on L+R",
            ops[0].action == CheatAction::IfButtons && ops[0].value == 0x0300 && ops[0].skip == 1
        );
    }
    {
        // Pokémon Emerald 99 Rare Candies in PC (published CodeBreaker):
        // "82005274 0044" = 16-bit write of item id 0044 to 02005274.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "82005274 0044", CheatFormat::Auto);
        check!(failures, "Emerald rare candy parses", err.len() == 0 && ops.len() == 1);
        check!(
            failures,
            "write16 @ 0x02005274 = 0x44",
            ops[0].action == CheatAction::Write16 && ops[0].address == 0x02005274u32 && ops[0].value == 0x44
        );
    }
    {
        // Pan Docs' own example: "010238CD switches to SRAM bank $01, and writes
        // $02 at address $CD38".
        let (ops, err) = parse_cheat(CheatPlatform::Gb, "010238CD", CheatFormat::Auto);
        check!(failures, "Pan Docs example parses", err.len() == 0 && ops.len() == 1);
        check!(
            failures,
            "bank 01, value 02, address CD38",
            ops[0].action == CheatAction::Write8
                && (ops[0].address >> 16) == 0x01
                && (ops[0].address & 0xFFFF) == 0xCD38
                && ops[0].value == 0x02
        );
    }

    println!("== GBA PARv3 raw opcode interpretation ==");
    {
        // 8-bit assign to 0x02001234 = 0x63: the first word's top digit of the
        // 24-bit field is the region digit of the 28-bit address ([a0aaaaa]).
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "00201234 00000063", CheatFormat::GbaRaw);
        check!(failures, "8-bit parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "action write8", ops[0].action == CheatAction::Write8);
        check!(failures, format!("addr 0x02001234 (got {:08X})", ops[0].address), ops[0].address == 0x02001234u32);
        check!(failures, format!("value 0x63 (got {:02X})", ops[0].value), ops[0].value == 0x63);
    }

    {
        // 16-bit assign to 0x03001000 = 0x1234 (width bits = 01).
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "02301000 00001234", CheatFormat::GbaRaw);
        check!(failures, "16-bit parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "action write16", ops[0].action == CheatAction::Write16);
        check!(failures, format!("addr 0x03001000 (got {:08X})", ops[0].address), ops[0].address == 0x03001000u32);
        check!(failures, format!("value 0x1234 (got {:04X})", ops[0].value), ops[0].value == 0x1234);
    }

    {
        // 32-bit assign to 0x02002000 = 0xDEADBEEF (width bits = 10).
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "04202000 DEADBEEF", CheatFormat::GbaRaw);
        check!(failures, "32-bit parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "action write32", ops[0].action == CheatAction::Write32);
        check!(failures, format!("addr 0x02002000 (got {:08X})", ops[0].address), ops[0].address == 0x02002000u32);
        check!(failures, format!("value 0xDEADBEEF (got {:08X})", ops[0].value), ops[0].value == 0xDEADBEEFu32);
    }

    {
        // Conditional: IF [0x02000000](16-bit) == 0x0005 then next op (NEXT), else skip.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "0A200000 00000005", CheatFormat::GbaRaw);
        check!(failures, "cond parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "action cond", ops[0].action == CheatAction::Cond);
        check!(failures, "cmp eq", ops[0].cmp == CheatCmp::Eq);
        check!(failures, "width 2", ops[0].width == 2);
        check!(failures, "skip 1", ops[0].skip == 1);
        check!(failures, format!("addr 0x02000000 (got {:08X})", ops[0].address), ops[0].address == 0x02000000u32);
    }

    println!("== GBA auto-detect raw vs encrypted (no format hint) ==");
    {
        // Encrypted PARv3 (real Metroid Fusion infinite-health) via plain CheatFormat::Auto:
        // must auto-decrypt to a 16-bit IWRAM write, no 'raw' flag needed.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "C746328A 2787B50A", CheatFormat::Auto);
        check!(failures, "encrypted auto-parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "auto -> write16", ops[0].action == CheatAction::Write16);
        check!(failures, format!("auto addr 0x03001310 (got {:08X})", ops[0].address), ops[0].address == 0x03001310u32);
    }
    {
        // A raw (unencrypted) PARv3 assign via plain CheatFormat::Auto: must be detected as raw
        // (decrypting it would give garbage) and decode directly.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "00201234 00000063", CheatFormat::Auto);
        check!(failures, "raw auto-parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "auto -> write8", ops[0].action == CheatAction::Write8);
        check!(
            failures,
            format!("raw auto addr 0x02001234 (got {:08X})", ops[0].address),
            ops[0].address == 0x02001234u32
        );
    }

    println!("== GBA raw CodeBreaker (short GameShark) ==");
    {
        // Real FireRed code: 99x Rare Candy in PC = write16 0x0044 to 0x02025840.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "82025840 0044", CheatFormat::Auto);
        check!(failures, "rare-candy parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "action write16", ops[0].action == CheatAction::Write16);
        check!(failures, format!("addr 0x02025840 (got {:08X})", ops[0].address), ops[0].address == 0x02025840u32);
        check!(failures, format!("value 0x0044 (got {:04X})", ops[0].value), ops[0].value == 0x0044);
    }
    {
        // 8-bit CodeBreaker assign (type 3).
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "3202584C 0001", CheatFormat::Auto);
        check!(failures, "8-bit CB parses", err.len() == 0 && ops[0].action == CheatAction::Write8);
        check!(failures, format!("CB addr 0x0202584C (got {:08X})", ops[0].address), ops[0].address == 0x0202584Cu32);
        check!(failures, "CB value 0x01", ops[0].value == 0x01);
    }

    println!("== GBA PARv3 ROM patch (walk-through-walls, two-line) ==");
    {
        // Real Pokémon FireRed WTW: an op1==0 PATCH line + a value line. Together they
        // patch 16-bit 0x2100 at ROM 0x08058E2E.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "509197D3 542975F4\n78DA95DF 44018CB4", CheatFormat::Auto);
        check!(failures, "WTW parses", err.len() == 0);
        let patches: Vec<CheatOp> = ops.iter().filter(|it| it.action == CheatAction::RomPatch).copied().collect();
        check!(failures, "produces a ROM patch", patches.len() == 1);
        if patches.len() == 1 {
            check!(
                failures,
                format!("patch addr 0x08058E2E (got {:08X})", patches[0].address),
                patches[0].address == 0x08058E2Eu32
            );
            check!(failures, format!("patch value 0x2100 (got {:04X})", patches[0].value), patches[0].value == 0x2100);
            check!(failures, "patch width 2", patches[0].width == 2);
        }
    }
    {
        // Applying that patch to a ROM image writes the two little-endian bytes.
        let mut eng = CheatEngine::new(CheatPlatform::Gba);
        let mut c = Cheat {
            name: "wtw".to_string(),
            codes: "509197D3 542975F4\n78DA95DF 44018CB4".to_string(),
            enabled: true,
            ..Cheat::default()
        };
        eng.reparse(&mut c);
        eng.cheats.push(c);
        let mut rom = vec![0u8; 0x0100000];
        eng.apply_rom(&mut rom);
        check!(failures, "byte@0x58E2E == 0x00", rom[0x58E2E] == 0x00u8);
        check!(failures, "byte@0x58E2F == 0x21", rom[0x58E2F] == 0x21u8);
        eng.revert_rom(&mut rom);
        check!(failures, "reverted", rom[0x58E2E] == 0x00u8 && rom[0x58E2F] == 0x00u8);
    }

    println!("== GBA CodeBreaker OR / AND / ADD parse ==");
    {
        let (o1, _) = parse_cheat(CheatPlatform::Gba, "22025840 0001", CheatFormat::Auto);
        check!(failures, "OR type", o1.len() == 1 && o1[0].action == CheatAction::Or && o1[0].value == 0x0001);
        let (o2, _) = parse_cheat(CheatPlatform::Gba, "62025840 00FE", CheatFormat::Auto);
        check!(failures, "AND type", o2.len() == 1 && o2[0].action == CheatAction::And && o2[0].value == 0x00FE);
        let (o3, _) = parse_cheat(CheatPlatform::Gba, "E2025840 0001", CheatFormat::Auto);
        check!(failures, "ADD type", o3.len() == 1 && o3[0].action == CheatAction::Add && o3[0].value == 0x0001);
    }

    println!("== apply OR / AND / ADD / cond against a mock memory ==");
    {
        let mut ram = [0u8; 0x100];
        let mut eng = CheatEngine::new(CheatPlatform::Gba);
        // OR sets bits, AND clears bits, ADD increments (all 16-bit @ 0x10).
        ram[0x10] = 0x0F;
        eng.cheats.push(Cheat {
            enabled: true,
            ops: vec![CheatOp { action: CheatAction::Or, address: 0x10, value: 0xF0, width: 2, ..CheatOp::default() }],
            ..Cheat::default()
        });
        eng.apply_ram(&mut ArrayMem { ram: &mut ram });
        check!(failures, "OR: 0x0F | 0xF0 = 0xFF", ram[0x10] == 0xFF);
        eng.cheats[0].ops[0] =
            CheatOp { action: CheatAction::And, address: 0x10, value: 0x0F, width: 2, ..CheatOp::default() };
        eng.apply_ram(&mut ArrayMem { ram: &mut ram });
        check!(failures, "AND: 0xFF & 0x0F = 0x0F", ram[0x10] == 0x0F);
        eng.cheats[0].ops[0] =
            CheatOp { action: CheatAction::Add, address: 0x10, value: 0x01, width: 1, ..CheatOp::default() };
        eng.apply_ram(&mut ArrayMem { ram: &mut ram });
        check!(failures, "ADD: 0x0F + 1 = 0x10", ram[0x10] == 0x10);
        // Conditional gates the following write.
        ram[0x20] = 0x05;
        eng.cheats[0].ops = vec![
            CheatOp {
                action: CheatAction::Cond,
                address: 0x20,
                value: 0x05,
                width: 1,
                cmp: CheatCmp::Eq,
                skip: 1,
                ..CheatOp::default()
            },
            CheatOp { action: CheatAction::Write8, address: 0x21, value: 0x99, ..CheatOp::default() },
        ];
        ram[0x21] = 0;
        eng.apply_ram(&mut ArrayMem { ram: &mut ram });
        check!(failures, "cond true -> write applied", ram[0x21] == 0x99);
        ram[0x20] = 0x00;
        ram[0x21] = 0;
        eng.apply_ram(&mut ArrayMem { ram: &mut ram });
        check!(failures, "cond false -> write skipped", ram[0x21] == 0x00);
    }

    println!("== GBA PARv3 indirect (pointer) write ==");
    {
        // Raw PARv3 indirect: write16 0x0063 to *[0x03005008] + 0.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "42305008 00000063", CheatFormat::GbaRaw);
        check!(failures, "indirect parses", err.len() == 0 && ops.len() == 1);
        check!(failures, "action indirect", ops[0].action == CheatAction::Indirect);
        check!(
            failures,
            format!("pointer addr 0x03005008 (got {:08X})", ops[0].address),
            ops[0].address == 0x03005008u32
        );
        check!(failures, "width 2", ops[0].width == 2);
        check!(failures, "value 0x63", ops[0].value == 0x63);
        // Apply: pointer at 0x03005008 -> 0x02001000; the write must land there.
        let mut store: HashMap<u32, u8> = HashMap::new();
        store.insert(0x03005008u32, 0x00); // little-endian 0x02001000
        store.insert(0x03005009u32, 0x10);
        store.insert(0x0300500Au32, 0x00);
        store.insert(0x0300500Bu32, 0x02);
        let mut eng = CheatEngine::new(CheatPlatform::Gba);
        eng.cheats.push(Cheat { enabled: true, ops, ..Cheat::default() });
        eng.apply_ram(&mut mock_mem(&mut store));
        check!(failures, "wrote to *ptr = 0x02001000", *store.get(&0x02001000u32).unwrap_or(&0) == 0x63);
    }

    println!("== GBA PARv3 button activator (hold L+R) ==");
    {
        // Raw PARv3 BUTTON_2 (16-bit) writing 0x0063 to 0x02001000, gated on a combo.
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "00000000 12201000\n00000063 00000000", CheatFormat::GbaRaw);
        check!(failures, "button parses", err.len() == 0);
        check!(
            failures,
            "emits gate + write",
            ops.len() == 2 && ops[0].action == CheatAction::IfButtons && ops[1].action == CheatAction::Write16
        );
        check!(
            failures,
            format!("write addr 0x02001000 (got {:08X})", ops[1].address),
            ops[1].address == 0x02001000u32
        );
        let mut eng = CheatEngine::new(CheatPlatform::Gba);
        eng.cheats.push(Cheat { enabled: true, ops, ..Cheat::default() });
        // KEYINPUT 0x04000130 is active-low. L=bit9(0x200), R=bit8(0x100).
        let mut store: HashMap<u32, u8> = HashMap::new();
        // Nothing held (0x03FF): write must be gated out.
        store.insert(0x04000130u32, 0xFF);
        store.insert(0x04000131u32, 0x03);
        eng.apply_ram(&mut mock_mem(&mut store));
        check!(failures, "not held -> no write", *store.get(&0x02001000u32).unwrap_or(&0) == 0x00);
        // L+R held: clear bits 8 and 9 -> 0x00FF.
        store.insert(0x04000130u32, 0xFF);
        store.insert(0x04000131u32, 0x00);
        eng.apply_ram(&mut mock_mem(&mut store));
        check!(failures, "L+R held -> write applied", *store.get(&0x02001000u32).unwrap_or(&0) == 0x63);
    }

    println!("== ROM patch apply / revert (Game Genie) ==");
    {
        let mut eng = CheatEngine::new(CheatPlatform::Gb);
        // Build a fake 64 KB ROM (4 banks) with a marker byte we can patch.
        let mut rom = vec![0u8; 0x10000];
        for i in 0..rom.len() {
            rom[i] = (i & 0xFF) as u8;
        }
        let before0150 = rom[0x0150];
        // A bank-0 ROM patch with a matching compare byte (mirrors what Game Genie
        // decode produces; decode itself is covered by the Game Genie block above).
        let mut c = Cheat { name: "patch".to_string(), enabled: true, ..Cheat::default() };
        c.ops = vec![CheatOp {
            action: CheatAction::RomPatch,
            address: 0x0150u32,
            value: 0xABu32,
            compare: Some(before0150),
            ..CheatOp::default()
        }];
        eng.cheats.push(c);
        eng.apply_rom(&mut rom);
        check!(failures, "0x0150 patched to 0xAB", rom[0x0150] == 0xABu8);
        // A non-matching compare must leave the byte alone.
        eng.cheats.push(Cheat {
            name: "nomatch".to_string(),
            enabled: true,
            ops: vec![CheatOp {
                action: CheatAction::RomPatch,
                address: 0x0151u32,
                value: 0xEEu32,
                compare: Some(rom[0x0151] ^ 0xFF),
                ..CheatOp::default()
            }],
            ..Cheat::default()
        });
        eng.apply_rom(&mut rom);
        check!(failures, "0x0151 untouched (compare mismatch)", rom[0x0151] == (0x0151 & 0xFF) as u8);
        eng.revert_rom(&mut rom);
        let mut reverted = true;
        for i in 0..rom.len() {
            if rom[i] != (i & 0xFF) as u8 {
                reverted = false;
            }
        }
        check!(failures, "fully reverted after revert", reverted);
        check!(failures, "0x0150 restored", rom[0x0150] == before0150);
    }

    println!("== serialize / deserialize round-trip ==");
    {
        let mut eng = CheatEngine::new(CheatPlatform::Gb);
        eng.cheats.push(Cheat {
            name: "Money".to_string(),
            codes: "019947D3".to_string(),
            enabled: true,
            ..Cheat::default()
        });
        eng.cheats.push(Cheat {
            name: "GG lives".to_string(),
            codes: "010-178-CE1".to_string(),
            enabled: false,
            ..Cheat::default()
        });
        let text = eng.serialize();
        let mut eng2 = CheatEngine::new(CheatPlatform::Gb);
        deserialize(&mut eng2, &text);
        check!(failures, "count preserved", eng2.cheats.len() == 2);
        check!(failures, "name preserved", eng2.cheats[0].name == "Money");
        check!(failures, "enabled preserved", eng2.cheats[0].enabled == true);
        check!(failures, "disabled preserved", eng2.cheats[1].enabled == false);
        check!(failures, "codes reparse ok", eng2.cheats[0].error.len() == 0 && eng2.cheats[0].ops.len() == 1);
    }

    println!();
    if failures == 0 {
        println!("ALL CHEAT TESTS PASSED");
    } else {
        println!("{} FAILURES", failures);
        std::process::exit(1);
    }
}
