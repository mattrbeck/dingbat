//! The cheat-code engine shared by the GBA and GB cores. Codes parse into a
//! flat list of `CheatOp`s applied through `MemHooks`.
//!
//! Formats, auto-detected from the code's shape:
//! - GB/GBC Game Genie `AAA-BBB[-CCC]`: ROM patch. GameShark `TTDDAAAA`: RAM
//!   write per frame.
//! - GBA Pro Action Replay v3 / GameShark v3 `XXXXXXXX YYYYYYYY`, encrypted with
//!   the device's TEA seeds or already decrypted. Writes, fills, adds, indirect
//!   writes, conditionals, the AR_BUTTON activator, slides and ROM patches
//!   apply; hook, ID, reseed, slowdown and ELSE/ENDIF lines are inert.
//! - GBA CodeBreaker / Xploder `82XXXXXX YYYY` (unencrypted; the common Pokemon
//!   item/money form): writes, OR/AND/ADD, conditionals, the joypad gate.
//!
//! Not supported: encrypted CodeBreaker (type 9), the DEADFACE reseed (its
//! translation tables live inside the cartridge), CodeBreaker slides and byte
//! lists, nested if-blocks, and code hooks (they inject ARM code, which a
//! per-frame poke engine cannot run).
//!
//! Sources: Pan Docs "Game Genie/Shark Cheats" (GB); Jeff Frohwein, "Game
//! Genie for GameBoy Technical Page" (devrs.com/gb/files/gg.html, the
//! compare-byte encoding); GBATEK "GBA Cheat Codes" (CodeBreaker and PARv3
//! tables, cipher, seeds). Quoted code forms below are GBATEK's.

use std::collections::HashMap;

ord_enum! {
    pub enum CheatPlatform { Gb, Gba }
}
ord_enum! {
    pub enum CheatFormat {
        Auto,        // detect from the code shape
        GbGameGenie,
        GbGameShark,
        GbaPar3,     // encrypted Action Replay v3 / GameShark v3, 8+8 (PARv3)
        GbaRaw,      // already-decrypted PARv3 words, 8+8
        GbaCbRaw,    // raw (unencrypted) CodeBreaker / short GameShark, 8+4
    }
}
ord_enum! {
    pub enum CheatCmp { Eq, Ne, LtS, GtS, LtU, GtU, And }
}
ord_enum! {
    pub enum CheatAction {
        Write8, Write16, Write32, // per-frame RAM writes
        Or, And, Add,             // read-modify-write (width in op.width)
        Indirect,                     // write value to *[address] + offset
        Cond,                         // gate the next `skip` ops on a compare
        IfButtons,                    // gate the next `skip` ops unless buttons held
        RomPatch,                     // one-shot ROM byte patch
        Unsupported,
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct CheatOp {
    pub action: CheatAction,
    pub address: u32,
    pub value: u32,
    /// CheatAction::RomPatch: the byte the ROM must hold for the patch to apply
    pub compare: Option<u8>,
    /// CheatAction::Cond/CheatAction::Indirect: width in bytes (1/2/4)
    pub width: u8,
    pub cmp: CheatCmp,
    /// CheatAction::Cond/CheatAction::IfButtons: how many following ops to gate
    pub skip: u8,
    /// CheatAction::Indirect: added to the dereferenced pointer
    pub offset: u32,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Cheat {
    pub name: String,
    pub codes: String,
    pub format: CheatFormat,
    pub enabled: bool,
    pub ops: Vec<CheatOp>,
    /// non-empty => parse failed, shown in the UI
    pub error: String,
}

#[derive(Clone, Default, Debug)]
pub struct CheatEngine {
    pub platform: CheatPlatform,
    pub cheats: Vec<Cheat>,
    /// Original ROM bytes displaced by an applied ROM patch, keyed by offset.
    // revert_rom's iteration order is not observable (one write per distinct offset).
    pub rom_backup: HashMap<usize, u8>,
}

/// Memory access the cores hand to `apply_ram`. Only the widths cheats need.
/// The memory the engine reads and writes; the core implements it.
pub trait MemHooks {
    fn read8(&mut self, a: u32) -> u8;
    fn read16(&mut self, a: u32) -> u16;
    fn read32(&mut self, a: u32) -> u32;
    fn write8(&mut self, a: u32, v: u8);
    fn write16(&mut self, a: u32, v: u16);
    fn write32(&mut self, a: u32, v: u32);
}

impl CheatEngine {
    pub fn new(platform: CheatPlatform) -> Self {
        CheatEngine { platform, cheats: Vec::new(), rom_backup: HashMap::new() }
    }

    /// "name: error" per refused cheat, one a line ("" when all parse).
    pub fn errors(&self) -> String {
        let mut result = String::new();
        for c in &self.cheats {
            if !c.error.is_empty() {
                if !result.is_empty() {
                    result.push('\n');
                }
                result.push_str(&format!("{}: {}", if c.name.is_empty() { "?" } else { c.name.as_str() }, c.error));
            }
        }
        result
    }
}

// ---------------------------------------------------------------------------
// String helpers
// ---------------------------------------------------------------------------

/// Trims space, tab, VT, CR, LF and FF from both ends.
pub(crate) fn strip_ws(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\x0B' | '\r' | '\n' | '\x0C'))
}

/// Lines split at CR, LF and CRLF; a trailing newline yields a last "".
pub(crate) fn split_lines(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut result = Vec::new();
    let mut first = 0usize;
    let mut last = 0usize;
    loop {
        while last < b.len() && b[last] != b'\r' && b[last] != b'\n' {
            last += 1;
        }
        let eolpos = last;
        if last < b.len() {
            if b[last] == b'\n' {
                last += 1;
            } else if b[last] == b'\r' {
                last += 1;
                if last < b.len() && b[last] == b'\n' {
                    last += 1;
                }
            }
        }
        result.push(&s[first..eolpos]);
        if eolpos == last {
            break;
        }
        first = last;
    }
    result
}

// ---------------------------------------------------------------------------
// Small hex helpers
// ---------------------------------------------------------------------------

/// Exactly `want` hex digits (no more, no less), or None.
pub fn parse_hex_exact(s: &[u8], want: usize) -> Option<u32> {
    if s.len() != want {
        return None;
    }
    s.iter().try_fold(0u32, |acc, &c| Some((acc << 4) | (c as char).to_digit(16)?))
}

/// Drop whitespace so "1234 5678" and "12345678" tokenise the same.
fn strip_code(s: &str) -> String {
    let mut result = String::new();
    for c in s.chars() {
        if c != ' ' && c != '\t' {
            result.push(c);
        }
    }
    result
}

// ---------------------------------------------------------------------------
// GB Game Genie (ROM patch)
// ---------------------------------------------------------------------------

/// "AAA-BBB" or "AAA-BBB-CCC" (ABC-DEF-GHI): AB = replacement byte, CDE =
/// address bits 11..0, F = address bits 15..12 complemented, GI = the compare
/// byte encoded as ((x xor $FF) ror 2) xor $45, H = check digit (Frohwein).
fn parse_gb_game_genie(code: &str) -> Result<CheatOp, String> {
    let parts: Vec<&str> = code.split('-').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return Err("Game Genie code needs 2 or 3 groups (AAA-BBB[-CCC])".to_string());
    }
    let group = |g: usize| parse_hex_exact(parts[g].as_bytes(), 3).ok_or(format!("bad hex in group {}", g + 1));
    let abc = group(0)?;
    let def = group(1)?;
    let nib_c = abc & 0xF;
    let nib_f = def & 0xF;
    let compare = if parts.len() == 3 {
        let ghi = group(2)?;
        let enc = ((ghi >> 8) << 4) | (ghi & 0xF);
        let inv = (enc ^ 0xFF) & 0xFF;
        let rot = ((inv >> 2) | (inv << 6)) & 0xFF;
        Some((rot ^ 0x45) as u8)
    } else {
        None
    };
    Ok(CheatOp {
        action: CheatAction::RomPatch,
        address: ((nib_f ^ 0xF) << 12) | (nib_c << 8) | (def >> 4),
        value: abc >> 4,
        compare,
        ..CheatOp::default()
    })
}

// ---------------------------------------------------------------------------
// GB GameShark (per-frame RAM write)
// ---------------------------------------------------------------------------

/// BBVVLLHH: bank, value, address low, address high (Pan Docs: "010238CD"
/// writes $02 at $CD38); the bank rides in address bits 16-23 and the GB core
/// consults it only for an $A000-BFFF target.
fn parse_gb_gameshark(code: &str) -> Result<CheatOp, String> {
    let digits = parse_hex_exact(code.as_bytes(), 8)
        .ok_or_else(|| "GameShark code needs 8 hex digits (BBVVLLHH)".to_string())?;
    let bank = digits >> 24;
    let new_value = (digits >> 16) & 0xFF;
    let addr_low = (digits >> 8) & 0xFF;
    let addr_high = digits & 0xFF;
    Ok(CheatOp {
        action: CheatAction::Write8,
        value: new_value,
        address: (bank << 16) | (addr_high << 8) | addr_low,
        ..CheatOp::default()
    })
}

// ---------------------------------------------------------------------------
// GBA cipher (TEA with the device's seeds as the key)
// ---------------------------------------------------------------------------
// GBATEK "Gameshark Encryption": 32 rounds over the two code halves, which is
// TEA (Wheeler & Needham) keyed by the four seeds; Pro Action Replay V3 is the
// same with different initial seeds.

pub const PROAR3_INITIAL_SEEDS: [u32; 4] = [0x7AA9648F, 0x7FAE6994, 0xC0EFAAD5, 0x42712C57];

/// TEA decryption (32 rounds), reversing the cheat-device encryption.
pub fn gba_gs_decrypt(op1: &mut u32, op2: &mut u32, seeds: [u32; 4]) {
    let mut sum = 0xC6EF3720u32;
    for _ in 0..32 {
        *op2 -= ((*op1 << 4) + seeds[2]) ^ (*op1 + sum) ^ ((*op1 >> 5) + seeds[3]);
        *op1 -= ((*op2 << 4) + seeds[0]) ^ (*op2 + sum) ^ ((*op2 >> 5) + seeds[1]);
        sum -= 0x9E3779B9u32;
    }
}

/// Forward TEA, the exact inverse of `gba_gs_decrypt` (tests only).
pub fn gba_gs_encrypt(op1: &mut u32, op2: &mut u32, seeds: [u32; 4]) {
    let mut sum = 0u32;
    for _ in 0..32 {
        sum += 0x9E3779B9u32;
        *op1 += ((*op2 << 4) + seeds[0]) ^ (*op2 + sum) ^ ((*op2 >> 5) + seeds[1]);
        *op2 += ((*op1 << 4) + seeds[2]) ^ (*op1 + sum) ^ ((*op1 >> 5) + seeds[3]);
    }
}

// ---------------------------------------------------------------------------
// GBA Pro Action Replay V3 / GameShark V3, decrypted form (GBATEK)
// ---------------------------------------------------------------------------
// "ttaaaaaa xxxxyyzz". RAM operands are written [a0aaaaa]: the field's top
// digit is the region digit of a 28-bit address (2 = EWRAM, 3 = IWRAM), of
// which only bits 21-20 survive the adr mask. A first word of 00000000 selects
// the special second-word table (ELSE, ENDIF, slowdown, end of list, and the
// four-word AR_BUTTON / ROM patch / slide codes); a second word of 001DC0DE is
// the ID code; a first word of DEADFACE changes the seeds.

/// "xxxxxxxx 001DC0DE  Enable Code - ID Code [080000AC]"
const ARV3_ID_CODE: u32 = 0x001DC0DE;
/// "DEADFACE 0000xxxx  Enable Code - Change Encryption Seeds"
const ARV3_RESEED: u32 = 0xDEADFACE;
/// "00000000 60000000  ELSE (?)"
const ARV3_ELSE: u32 = 0x60000000;
/// "00000000 40000000  ENDIF (?)"
const ARV3_ENDIF: u32 = 0x40000000;
const KEYINPUT_ADDRESS: u32 = 0x04000130;
/// "IF AR_BUTTON": GBATEK does not say which button; this engine gates on L+R
/// held together (KEYINPUT bits 9 and 8, active low).
const AR_BUTTON_MASK: u32 = 0x0300;
/// The longest fill expanded into ops (one op per element); a longer count
/// fails. Assumed: no real code fills more than a few KB.
const FILL_LIMIT: u32 = 0x1000;

/// the masked fields of a decrypted first word
#[derive(Clone, Copy, Default, Debug)]
struct Arv3Fields {
    sub: u32,  // bits 31-30: action / base
    typ: u32,  // bits 29-27: 0 normal, else the condition
    siz: u32,  // bits 26-25: 0/1/2 = 8/16/32-bit, 3 = special
    xtr: bool, // bit 24
    adr: u32,  // bits 21-0
}

fn arv3_fields(left: u32) -> Arv3Fields {
    Arv3Fields {
        sub: left >> 30,
        typ: (left >> 27) & 7,
        siz: (left >> 25) & 3,
        xtr: ((left >> 24) & 1) != 0,
        adr: left & 0x003FFFFFu32,
    }
}

/// [a0aaaaa]: region bits 21-20 of the field move up to address bits 25-24.
#[inline]
fn ram_operand(adr: u32) -> u32 {
    ((adr & 0x300000u32) << 4) | (adr & 0x0FFFFFu32)
}

#[inline]
fn siz_bytes(siz: u32) -> u32 {
    1 << siz // 0/1/2 -> 1/2/4
}

#[inline]
fn siz_mask(siz: u32) -> u32 {
    if siz >= 2 { 0xFFFFFFFFu32 } else { (1u32 << (8 * siz_bytes(siz))) - 1 }
}

#[inline]
fn plain_write(nbytes: u32) -> CheatAction {
    match nbytes {
        1 => CheatAction::Write8,
        2 => CheatAction::Write16,
        _ => CheatAction::Write32,
    }
}

impl Arv3Fields {
    /// "iiaaaaaa yyyyyyyy  IF [a0aaaaa] <cond> <value> THEN <action>": cond =
    /// typ (08 =, 10 <>, 18 signed <, 20 signed >, 28 unsigned <, 30 unsigned
    /// >, 38 AND), value = siz (00/02/04 width, 06 "always false"), action = sub
    /// (00 next code, 40 next two, 80 all until ELSE/ENDIF, C0 turn off all).
    fn arv3_condition(&self, right: u32) -> CheatOp {
        let cmp = match self.typ {
            1 => CheatCmp::Eq,
            2 => CheatCmp::Ne,
            3 => CheatCmp::LtS,
            4 => CheatCmp::GtS,
            5 => CheatCmp::LtU,
            6 => CheatCmp::GtU,
            _ => CheatCmp::And,
        };
        let (width, cmp, value) = if self.siz == 3 {
            // "always false": a logical AND against zero can never pass.
            (1, CheatCmp::And, 0)
        } else {
            (siz_bytes(self.siz) as u8, cmp, right & siz_mask(self.siz))
        };
        let skip = match self.sub {
            1 => 2,
            // 0, and (assumed: no block nesting) "until ELSE/ENDIF" and "turn
            // off all codes": the single next op.
            _ => 1,
        };
        CheatOp {
            action: CheatAction::Cond,
            address: ram_operand(self.adr),
            cmp,
            width,
            value,
            skip,
            ..CheatOp::default()
        }
    }

    /// typ = 0. sub selects: 0 fill/write, 1 indirect, 2 add, 3 hook or I/O.
    fn arv3_normal(&self, right: u32, ops: &mut Vec<CheatOp>) -> Result<(), String> {
        let mut op = CheatOp::default();
        if self.sub == 3 {
            if self.siz == 2 {
                // "C4aaaaaa 0000yyyy  Enable Code - Hook Routine at [8aaaaaa]":
                // the device injects its handler there; nothing to inject here.
                op.action = CheatAction::Unsupported;
                ops.push(op);
                return Ok(());
            }
            if self.siz == 3 {
                // "C6aaaaaa 0000yyyy  [4aaaaaa]=yyyy" / "C7aaaaaa yyyyyyyy  [4aaaaaa]=yyyyyyyy"
                op.address = 0x04000000u32 | self.adr;
                if self.xtr {
                    op.action = CheatAction::Write32;
                    op.value = right;
                    op.width = 4;
                } else {
                    op.action = CheatAction::Write16;
                    op.value = right & 0xFFFF;
                    op.width = 2;
                }
                ops.push(op);
                return Ok(());
            }
        }
        if self.sub == 3 || self.siz == 3 {
            // Combinations the RAW table does not list (C0/C2/C3, 06/46/86).
            // Assumed: inert, so one odd line in a published list does not
            // disable the whole cheat.
            op.action = CheatAction::Unsupported;
            ops.push(op);
            return Ok(());
        }
        let nbytes = siz_bytes(self.siz);
        let mask = siz_mask(self.siz);
        op.address = ram_operand(self.adr);
        op.value = right & mask;
        match self.sub {
            0 => {
                // "00aaaaaa xxxxxxyy  [a0aaaaa..a0aaaaa+xxxxxx]=yy"
                // "02aaaaaa xxxxyyyy  [a0aaaaa..a0aaaaa+xxxx*2]=yyyy"
                // "04aaaaaa yyyyyyyy  [a0aaaaa]=yyyyyyyy"
                let count = if self.siz == 2 { 0u32 } else { right >> (8 * nbytes) };
                if count > FILL_LIMIT {
                    return Err(format!("fill of {count} elements is too long"));
                }
                op.action = plain_write(nbytes);
                op.width = nbytes as u8;
                for k in 0u32..=count {
                    op.address = ram_operand(self.adr) + k * nbytes;
                    ops.push(op);
                }
            }
            1 => {
                // "40aaaaaa xxxxxxyy  [ [a0aaaaa] + xxxxxx ]=yy"
                // "42aaaaaa xxxxyyyy  [ [a0aaaaa] + xxxx*2 ]=yyyy"
                // "44aaaaaa yyyyyyyy  [ [a0aaaaa] ]=yyyyyyyy"
                op.action = CheatAction::Indirect;
                op.width = nbytes as u8;
                op.offset = if self.siz == 2 { 0u32 } else { (right >> (8 * nbytes)) * nbytes };
                ops.push(op);
            }
            _ => {
                // "80aaaaaa 000000yy  [a0aaaaa]=[a0aaaaa]+yy" (and 82/84 wider)
                op.action = CheatAction::Add;
                op.width = nbytes as u8;
                ops.push(op);
            }
        }
        Ok(())
    }
}

/// The four-word codes of the special table: AR_BUTTON 10/12/14, ROM patch
/// 18/1A/1C/1E, slide 80/82/84.
#[inline]
fn arv3_special_needs_pair(right: u32) -> bool {
    matches!(right >> 24, 0x10 | 0x12 | 0x14 | 0x18 | 0x1A | 0x1C | 0x1E | 0x80 | 0x82 | 0x84)
}

/// First word 00000000. `third`/`fourth` are the following pair when
/// `have_pair`.
fn arv3_special(right: u32, have_pair: bool, third: u32, fourth: u32, ops: &mut Vec<CheatOp>) -> Result<(), String> {
    let mut op = CheatOp::default();
    let kind = right >> 24;
    if right == 0 || right == ARV3_ELSE || right == ARV3_ENDIF || (right & 0xFFFF00FFu32) == 0x08000000u32 {
        // end of list, ELSE, ENDIF, slowdown: no per-frame effect here.
        op.action = CheatAction::Unsupported;
        ops.push(op);
        return Ok(());
    }
    if !arv3_special_needs_pair(right) {
        // A second word the special table does not list. Assumed: inert.
        op.action = CheatAction::Unsupported;
        ops.push(op);
        return Ok(());
    }
    if !have_pair {
        return Err(format!("code 00000000 {right:08X} needs a second line"));
    }
    match kind {
        0x10 | 0x12 | 0x14 => {
            // "00000000 1Saaaaaa 000000zz 00000000  IF AR_BUTTON THEN [a0aaaaa]=zz"
            let nbytes = 1u32 << ((kind >> 1) & 3); // 10 -> 1, 12 -> 2, 14 -> 4
            op.action = CheatAction::IfButtons;
            op.value = AR_BUTTON_MASK;
            op.skip = 1;
            ops.push(op);
            op = CheatOp {
                action: plain_write(nbytes),
                address: ram_operand(right & 0x3FFFFF),
                value: third & siz_mask(nbytes >> 1),
                width: nbytes as u8,
                ..CheatOp::default()
            };
            ops.push(op);
        }
        0x18 | 0x1A | 0x1C | 0x1E => {
            // "00000000 18aaaaaa 0000zzzz 00000000  [8000000+aaaaaa*2]=zzzz"
            op.action = CheatAction::RomPatch;
            op.address = 0x08000000u32 + (right & 0xFFFFFFu32) * 2;
            op.value = third & 0xFFFF;
            op.width = 2;
            op.compare = None;
            ops.push(op);
        }
        _ => {
            // "00000000 80aaaaaa 000000yy ssccssss  repeat cc times [a0aaaaa]=yy"
            let nbytes = 1u32 << ((kind >> 1) & 3);
            let repeat = (fourth >> 16) & 0xFF;
            let value_step = fourth >> 24;
            let addr_step = (fourth & 0xFFFF) * nbytes;
            op.action = plain_write(nbytes);
            op.width = nbytes as u8;
            let mut value = third & siz_mask(nbytes >> 1);
            let mut address = ram_operand(right & 0x3FFFFF);
            for _ in 0u32..repeat {
                op.address = address;
                op.value = value & siz_mask(nbytes >> 1);
                ops.push(op);
                value += value_step;
                address += addr_step;
            }
        }
    }
    Ok(())
}

/// Does a (candidate) decrypted list read as RAW-table codes throughout?
fn arv3_reads_as_plaintext(pairs: &[(u32, u32)]) -> bool {
    let mut i = 0usize;
    while i < pairs.len() {
        let (left, right) = pairs[i];
        i += 1;
        if left == 0 {
            if arv3_special_needs_pair(right) {
                if i >= pairs.len() {
                    return false;
                }
                let (_, pad) = pairs[i];
                i += 1;
                // The fourth word is a zero pad except for the slide's "ssccssss".
                if pad != 0 && (right >> 24) < 0x80 {
                    return false;
                }
                if (right & 0x00C00000u32) != 0 && (right >> 24) < 0x18 {
                    return false;
                }
            } else if !(right == 0
                || right == ARV3_ELSE
                || right == ARV3_ENDIF
                || (right & 0xFFFF00FFu32) == 0x08000000u32)
            {
                return false;
            }
            continue;
        }
        if right == ARV3_ID_CODE {
            continue;
        }
        if left == ARV3_RESEED {
            if (right >> 16) != 0 {
                return false;
            }
            continue;
        }
        let f = arv3_fields(left);
        if (left & 0x00C00000u32) != 0 {
            return false;
        }
        if f.typ == 0 && f.sub == 3 {
            if f.siz == 2 {
                if (right >> 16) != 0 {
                    return false; // hook pad
                }
            } else if f.siz == 3 {
                if f.adr >= 0x400 {
                    return false; // I/O area only
                }
            } else {
                return false;
            }
            continue;
        }
        if f.typ == 0 && f.siz == 3 {
            return false;
        }
        if f.xtr {
            return false;
        }
        if ((f.adr >> 20) & 3) < 2 {
            return false; // EWRAM / IWRAM only
        }
    }
    true
}

// ---------------------------------------------------------------------------
// GBA CodeBreaker / Xploder, unencrypted "Taaaaaaa yyyy"
// ---------------------------------------------------------------------------
// Type nibble T, 28-bit address, 16-bit operand (GBATEK "Codebreaker Codes").

fn codebreaker_line(first: u32, operand: u32, ops: &mut Vec<CheatOp>) -> Result<(), String> {
    let mut op = CheatOp::default();
    let kind = first >> 28;
    op.address = first & 0x0FFFFFFFu32;
    op.value = operand & 0xFFFF;
    op.width = 2;
    match kind {
        0x0 | 0x1 => {
            // "0000xxxx 000y Enable Code 1 - Game ID", "1aaaaaaa 000z Enable
            // Code 2 - Hook Address": verification and hook, nothing to poke
            op.action = CheatAction::Unsupported;
        }
        0x2 => op.action = CheatAction::Or,
        0x3 => {
            op.action = CheatAction::Write8;
            op.value = operand & 0xFF;
            op.width = 1;
        }
        0x4 | 0x5 => {
            // Slide "4aaaaaaa yyyy / iiiicccc ssss" and byte list "5aaaaaaa cccc
            // / 11223344 5566 ...": need their parameter lines. Assumed: inert.
            op.action = CheatAction::Unsupported;
        }
        0x6 => op.action = CheatAction::And,
        0x7 => {
            op.action = CheatAction::Cond;
            op.cmp = CheatCmp::Eq;
            op.skip = 1;
        }
        0x8 => op.action = CheatAction::Write16,
        0x9 => {
            // "Encrypt all following codes": the CodeBreaker cipher is not
            // implemented, so everything after would apply as garbage.
            return Err("encrypted CodeBreaker codes are not supported".to_string());
        }
        0xA => {
            op.action = CheatAction::Cond;
            op.cmp = CheatCmp::Ne;
            op.skip = 1;
        }
        0xB => {
            op.action = CheatAction::Cond;
            op.cmp = CheatCmp::GtS;
            op.skip = 1;
        }
        0xC => {
            op.action = CheatAction::Cond;
            op.cmp = CheatCmp::LtS;
            op.skip = 1;
        }
        0xD => {
            // "D0000020 yyyy  IF [joypad] AND yyyy = 0 THEN (next code)":
            // KEYINPUT is active low, so it passes when every button in yyyy is
            // held.
            op.action = CheatAction::IfButtons;
            op.address = KEYINPUT_ADDRESS;
            op.skip = 1;
        }
        0xE => op.action = CheatAction::Add,
        _ => {
            op.action = CheatAction::Cond;
            op.cmp = CheatCmp::And;
            op.skip = 1;
        }
    }
    ops.push(op);
    Ok(())
}

// ---------------------------------------------------------------------------
// GBA code lists
// ---------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
struct GbaCodeLine {
    text: String,      // as typed, for error messages
    codebreaker: bool, // 8+4 form
    left: u32,
    right: u32,
}

fn tokenise_gba(codes: &str, forced: CheatFormat) -> Result<Vec<GbaCodeLine>, String> {
    let mut lines = Vec::new();
    for raw_line in split_lines(codes) {
        let text = strip_ws(raw_line);
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let hex = strip_code(text);
        let hexb = hex.as_bytes();
        let codebreaker = match forced {
            CheatFormat::GbaCbRaw => true,
            CheatFormat::GbaPar3 | CheatFormat::GbaRaw => false,
            CheatFormat::Auto | CheatFormat::GbGameGenie | CheatFormat::GbGameShark => hexb.len() == 12,
        };
        let right_digits = if codebreaker { 4 } else { 8 };
        if hexb.len() != 8 + right_digits {
            return Err(if codebreaker {
                format!("\"{text}\": CodeBreaker code needs 8+4 hex digits")
            } else {
                format!("\"{text}\": Action Replay code needs 8+8 hex digits")
            });
        }
        let (Some(left), Some(right)) = (parse_hex_exact(&hexb[..8], 8), parse_hex_exact(&hexb[8..], right_digits))
        else {
            return Err(format!("\"{text}\": bad hex"));
        };
        lines.push(GbaCodeLine { text: text.to_string(), codebreaker, left, right });
    }
    Ok(lines)
}

fn parse_gba_codes(codes: &str, forced: CheatFormat) -> Result<Vec<CheatOp>, String> {
    let mut result_ops: Vec<CheatOp> = Vec::new();
    let mut lines = tokenise_gba(codes, forced)?;
    // Encrypted or plain? A forced format decides; otherwise the list is
    // encrypted when its decryption reads entirely as RAW-table codes
    // (published lists usually are). A plain line decrypts to a plausible code
    // about 1% of the time, and every extra line shrinks that.
    let mut trial: Vec<(u32, u32)> = Vec::new();
    for l in &lines {
        if l.codebreaker {
            continue;
        }
        let (mut a, mut b) = (l.left, l.right);
        gba_gs_decrypt(&mut a, &mut b, PROAR3_INITIAL_SEEDS);
        trial.push((a, b));
    }
    let encrypted = match forced {
        CheatFormat::GbaPar3 => true,
        CheatFormat::GbaRaw | CheatFormat::GbaCbRaw => false,
        CheatFormat::Auto | CheatFormat::GbGameGenie | CheatFormat::GbGameShark => {
            !trial.is_empty() && arv3_reads_as_plaintext(&trial)
        }
    };
    if encrypted {
        for l in lines.iter_mut() {
            if !l.codebreaker {
                gba_gs_decrypt(&mut l.left, &mut l.right, PROAR3_INITIAL_SEEDS);
            }
        }
    }
    let mut i = 0usize;
    while i < lines.len() {
        let l = lines[i].clone();
        i += 1;
        let res = if l.codebreaker {
            codebreaker_line(l.left, l.right, &mut result_ops)
        } else if l.left == 0 {
            let mut have_pair = false;
            let mut third = 0u32;
            let mut fourth = 0u32;
            if arv3_special_needs_pair(l.right) && i < lines.len() && !lines[i].codebreaker {
                have_pair = true;
                third = lines[i].left;
                fourth = lines[i].right;
                i += 1;
            }
            arv3_special(l.right, have_pair, third, fourth, &mut result_ops)
        } else if l.right == ARV3_ID_CODE || l.left == ARV3_RESEED {
            // ID code: a verification. Reseed: tables unpublished; later codes
            // keep the initial seeds.
            result_ops.push(CheatOp { action: CheatAction::Unsupported, ..CheatOp::default() });
            Ok(())
        } else {
            let f = arv3_fields(l.left);
            if f.typ == 0 {
                f.arv3_normal(l.right, &mut result_ops)
            } else {
                result_ops.push(f.arv3_condition(l.right));
                Ok(())
            }
        };
        res.map_err(|err| format!("\"{}\": {}", l.text, err))?;
    }
    Ok(result_ops)
}

fn detect_format(platform: CheatPlatform, line: &str) -> CheatFormat {
    match platform {
        CheatPlatform::Gb => {
            if line.contains('-') {
                CheatFormat::GbGameGenie
            } else {
                CheatFormat::GbGameShark
            }
        }
        CheatPlatform::Gba => {
            // 8+8 hex = Action Replay pair; 8+4 hex = CodeBreaker.
            if strip_code(line).len() == 12 { CheatFormat::GbaCbRaw } else { CheatFormat::GbaPar3 }
        }
    }
}

fn parse_line(platform: CheatPlatform, fmt: CheatFormat, line: &str) -> Result<CheatOp, String> {
    match fmt {
        CheatFormat::GbGameGenie => parse_gb_game_genie(strip_ws(line)),
        CheatFormat::GbGameShark => parse_gb_gameshark(&strip_code(line)),
        CheatFormat::GbaPar3 | CheatFormat::GbaRaw | CheatFormat::GbaCbRaw => {
            Ok(parse_gba_codes(line, fmt)?.first().copied().unwrap_or_default())
        }
        CheatFormat::Auto => parse_line(platform, detect_format(platform, line), line),
    }
}

/// Parse the full (possibly multi-line) code blob for one cheat. Blank lines
/// and `#` comments are ignored.
pub fn parse_cheat(platform: CheatPlatform, codes: &str, fmt: CheatFormat) -> Result<Vec<CheatOp>, String> {
    if platform == CheatPlatform::Gba {
        return parse_gba_codes(codes, fmt);
    }
    let mut result_ops: Vec<CheatOp> = Vec::new();
    for raw_line in split_lines(codes) {
        let line = strip_ws(raw_line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let use_fmt = if fmt == CheatFormat::Auto { detect_format(platform, line) } else { fmt };
        result_ops.push(parse_line(platform, use_fmt, line).map_err(|err| format!("\"{line}\": {err}"))?);
    }
    Ok(result_ops)
}

impl CheatEngine {
    pub fn reparse(&self, cheat: &mut Cheat) {
        (cheat.ops, cheat.error) = match parse_cheat(self.platform, &cheat.codes, cheat.format) {
            Ok(ops) => (ops, String::new()),
            Err(e) => (Vec::new(), e),
        };
    }
}

// ---------------------------------------------------------------------------
// Applying RAM-write cheats (called once per emulated frame)
// ---------------------------------------------------------------------------

#[inline]
fn cond_read<H: MemHooks>(mem: &mut H, address: u32, width: u8) -> u32 {
    match width {
        1 => mem.read8(address) as u32,
        2 => mem.read16(address) as u32,
        _ => mem.read32(address),
    }
}

#[inline]
fn width_write<H: MemHooks>(mem: &mut H, address: u32, value: u32, width: u8) {
    match width {
        1 => mem.write8(address, value as u8),
        2 => mem.write16(address, value as u16),
        _ => mem.write32(address, value),
    }
}

#[inline]
fn cond_passes(cur: u32, want: u32, cmp: CheatCmp) -> bool {
    match cmp {
        CheatCmp::Eq => cur == want,
        CheatCmp::Ne => cur != want,
        CheatCmp::LtU => cur < want,
        CheatCmp::GtU => cur > want,
        CheatCmp::LtS => (cur as i32) < (want as i32),
        CheatCmp::GtS => (cur as i32) > (want as i32),
        CheatCmp::And => (cur & want) != 0,
    }
}

impl CheatEngine {
    /// Apply every enabled cheat's per-frame RAM writes. A conditional op gates
    /// the `skip` ops that follow it within the same cheat when its compare fails.
    pub fn apply_ram<H: MemHooks>(&self, mem: &mut H) {
        for cheat in &self.cheats {
            if !cheat.enabled || !cheat.error.is_empty() {
                continue;
            }
            let mut skip = 0u8;
            for op in &cheat.ops {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                match op.action {
                    CheatAction::Write8 => mem.write8(op.address, op.value as u8),
                    CheatAction::Write16 => mem.write16(op.address, op.value as u16),
                    CheatAction::Write32 => mem.write32(op.address, op.value),
                    CheatAction::Or => {
                        let v = cond_read(mem, op.address, op.width) | op.value;
                        width_write(mem, op.address, v, op.width)
                    }
                    CheatAction::And => {
                        let v = cond_read(mem, op.address, op.width) & op.value;
                        width_write(mem, op.address, v, op.width)
                    }
                    CheatAction::Add => {
                        let v = cond_read(mem, op.address, op.width) + op.value;
                        width_write(mem, op.address, v, op.width)
                    }
                    CheatAction::Indirect => {
                        let target = mem.read32(op.address) + op.offset;
                        width_write(mem, target, op.value, op.width);
                    }
                    CheatAction::Cond => {
                        if !cond_passes(cond_read(mem, op.address, op.width), op.value, op.cmp) {
                            skip = op.skip;
                        }
                    }
                    CheatAction::IfButtons => {
                        // Active-low: gate unless every button in the mask is held.
                        if (mem.read16(KEYINPUT_ADDRESS) as u32 & op.value) != 0 {
                            skip = op.skip;
                        }
                    }
                    CheatAction::RomPatch | CheatAction::Unsupported => {}
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Applying ROM patches, reversible for live toggling
// ---------------------------------------------------------------------------

/// CPU addresses map to one or more ROM offsets.
fn rom_patch_offsets(rom_len: usize, op: &CheatOp) -> Vec<usize> {
    let mut result = Vec::new();
    if op.address >= 0x08000000u32 {
        let off = (op.address - 0x08000000u32) as usize;
        if off < rom_len {
            result.push(off);
        }
        return result;
    }
    // GB Game Genie.
    let addr16 = (op.address & 0xFFFF) as usize;
    if addr16 >= 0x8000 {
        return result; // not ROM
    }
    if addr16 < 0x4000 {
        if addr16 < rom_len {
            result.push(addr16); // fixed bank 0
        }
    } else {
        let in_bank = addr16 - 0x4000;
        let mut base = 0;
        while base < rom_len {
            let o = base + in_bank;
            if o < rom_len {
                result.push(o);
            }
            base += 0x4000;
        }
    }
    result
}

impl CheatEngine {
    /// Restore any bytes a previous `apply_rom` displaced.
    pub fn revert_rom(&mut self, rom: &mut [u8]) {
        for (&off, &orig) in &self.rom_backup {
            if off < rom.len() {
                rom[off] = orig;
            }
        }
        self.rom_backup.clear();
    }

    /// Revert previous patches, then apply all enabled ROM-patch cheats.
    pub fn apply_rom(&mut self, rom: &mut [u8]) {
        self.revert_rom(rom);
        for cheat in &self.cheats {
            if !cheat.enabled || !cheat.error.is_empty() {
                continue;
            }
            for op in &cheat.ops {
                if op.action != CheatAction::RomPatch {
                    continue;
                }
                let nbytes = op.width.max(1) as usize; // GB Game Genie = 1, GBA patch = 2
                for base in rom_patch_offsets(rom.len(), op) {
                    if op.compare.is_some_and(|c| rom[base] != c) {
                        continue; // Game Genie compare byte doesn't match this bank
                    }
                    for i in 0..nbytes {
                        let off = base + i;
                        if off >= rom.len() {
                            break;
                        }
                        self.rom_backup.entry(off).or_insert(rom[off]);
                        rom[off] = (op.value >> (i * 8)) as u8;
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------------------
    // Persistence: a tiny sidecar text format (.cht), one cheat per block
    // ---------------------------------------------------------------------------

    /// Write the cheat list as a simple, human-editable text file.
    pub fn serialize(&self) -> String {
        let mut result = String::new();
        for cheat in &self.cheats {
            result.push_str(&format!("[{}] {}\n", if cheat.enabled { "x" } else { " " }, cheat.name));
            for line in split_lines(&cheat.codes) {
                let l = strip_ws(line);
                if !l.is_empty() {
                    result.push_str(l);
                    result.push('\n');
                }
            }
            result.push('\n');
        }
        result
    }
}

/// Inverse of `serialize`. Each `[x] name` header starts a new cheat; the
/// non-blank lines after it are its codes until the next header.
pub fn deserialize(engine: &mut CheatEngine, text: &str) {
    engine.cheats.clear();
    let mut cur = Cheat::default();
    let mut have = false;
    fn flush(engine: &mut CheatEngine, cur: &mut Cheat, have: &mut bool) {
        if *have {
            cur.codes = strip_ws(&cur.codes).to_string();
            engine.reparse(cur);
            engine.cheats.push(cur.clone());
        }
        *have = false;
        *cur = Cheat::default();
    }
    for raw_line in split_lines(text) {
        let line = strip_ws(raw_line);
        let lb = line.as_bytes();
        if line.is_empty() {
            continue;
        }
        if lb.len() >= 3 && lb[0] == b'[' && lb[2] == b']' {
            flush(engine, &mut cur, &mut have);
            have = true;
            cur.enabled = lb[1] == b'x' || lb[1] == b'X';
            cur.name = if lb.len() > 3 { strip_ws(&line[3..]).to_string() } else { String::new() };
            cur.format = CheatFormat::Auto;
        } else if have {
            if !cur.codes.is_empty() {
                cur.codes.push('\n');
            }
            cur.codes.push_str(line);
        }
    }
    flush(engine, &mut cur, &mut have);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_cheat(platform: CheatPlatform, codes: &str, fmt: CheatFormat) -> (Vec<CheatOp>, String) {
        super::parse_cheat(platform, codes, fmt).map_or_else(|e| (Vec::new(), e), |ops| (ops, String::new()))
    }

    /// 256 bytes of RAM, address-masked.
    struct VecMem(Vec<u8>);
    impl VecMem {
        fn rd(&self, a: u32) -> u32 {
            self.0[(a & 0xFF) as usize] as u32 | ((self.0[((a + 1) & 0xFF) as usize] as u32) << 8)
        }
    }
    impl MemHooks for VecMem {
        fn read8(&mut self, a: u32) -> u8 {
            self.0[(a & 0xFF) as usize]
        }
        fn read16(&mut self, a: u32) -> u16 {
            self.rd(a) as u16
        }
        fn read32(&mut self, a: u32) -> u32 {
            self.rd(a) | (self.rd(a + 2) << 16)
        }
        fn write8(&mut self, a: u32, v: u8) {
            self.0[(a & 0xFF) as usize] = v;
        }
        fn write16(&mut self, a: u32, v: u16) {
            self.0[(a & 0xFF) as usize] = v as u8;
            self.0[((a + 1) & 0xFF) as usize] = (v >> 8) as u8;
        }
        fn write32(&mut self, a: u32, v: u32) {
            for i in 0..4u32 {
                self.0[((a + i) & 0xFF) as usize] = (v >> (i * 8)) as u8;
            }
        }
    }

    /// Address-keyed sparse memory.
    #[derive(Default)]
    struct MapMem(HashMap<u32, u8>);
    impl MemHooks for MapMem {
        fn read8(&mut self, a: u32) -> u8 {
            *self.0.get(&a).unwrap_or(&0)
        }
        fn read16(&mut self, a: u32) -> u16 {
            self.read8(a) as u16 | ((self.read8(a + 1) as u16) << 8)
        }
        fn read32(&mut self, a: u32) -> u32 {
            let mut v = 0u32;
            for i in 0..4u32 {
                v |= (self.read8(a + i) as u32) << (i * 8);
            }
            v
        }
        fn write8(&mut self, a: u32, v: u8) {
            self.0.insert(a, v);
        }
        fn write16(&mut self, a: u32, v: u16) {
            self.0.insert(a, v as u8);
            self.0.insert(a + 1, (v >> 8) as u8);
        }
        fn write32(&mut self, a: u32, v: u32) {
            for i in 0..4u32 {
                self.0.insert(a + i, (v >> (i * 8)) as u8);
            }
        }
    }

    fn one(platform: CheatPlatform, code: &str, fmt: CheatFormat) -> CheatOp {
        let (ops, err) = parse_cheat(platform, code, fmt);
        assert_eq!(err, "", "{code}");
        assert_eq!(ops.len(), 1, "{code}");
        ops[0]
    }

    #[test]
    fn gb_formats() {
        let op = one(CheatPlatform::Gb, "019947D3", CheatFormat::Auto);
        assert_eq!((op.action, op.address, op.value), (CheatAction::Write8, 0x01D347, 0x99));
        let op = one(CheatPlatform::Gb, "068-5FF-E66", CheatFormat::Auto);
        assert_eq!((op.action, op.address, op.value, op.compare), (CheatAction::RomPatch, 0x085F, 0x06, Some(0x03)));
        let op = one(CheatPlatform::Gb, "068-5FF", CheatFormat::Auto);
        assert_eq!((op.address, op.compare), (0x085F, None));
        let (ops, err) = parse_cheat(CheatPlatform::Gb, "068-5GF", CheatFormat::Auto);
        assert_eq!((ops.len(), err.as_str()), (0, "\"068-5GF\": bad hex in group 2"));
    }

    #[test]
    fn gba_formats() {
        // cipher
        let (mut a, mut b) = (0xA47FB2DCu32, 0x1AF3CA86u32);
        gba_gs_decrypt(&mut a, &mut b, PROAR3_INITIAL_SEEDS);
        assert_eq!((a, b), (0x45525042, 0x001DC0DE));
        gba_gs_encrypt(&mut a, &mut b, PROAR3_INITIAL_SEEDS);
        assert_eq!((a, b), (0xA47FB2DC, 0x1AF3CA86));
        // encrypted PARv3, auto-detected
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "72BC6DFB E9CA5465\nA47FB2DC 1AF3CA86", CheatFormat::Auto);
        assert!(err.is_empty() && ops.len() == 2 && ops.iter().all(|o| o.action == CheatAction::Unsupported));
        let op = one(CheatPlatform::Gba, "C051CCF6 975E8DA1", CheatFormat::Auto);
        assert_eq!((op.action, op.address, op.value), (CheatAction::Write32, 0x02025E90, 999_999));
        let op = one(CheatPlatform::Gba, "C746328A 2787B50A", CheatFormat::Auto);
        assert_eq!((op.action, op.address), (CheatAction::Write16, 0x03001310));
        // ROM patch (two lines)
        let op = one(CheatPlatform::Gba, "7881A409 E2026E0C\n8E883EFF 92E9660D", CheatFormat::Auto);
        assert_eq!((op.action, op.address, op.value, op.width), (CheatAction::RomPatch, 0x08092C06, 0x2000, 2));
        // raw PARv3
        let op = one(CheatPlatform::Gba, "00201234 00000063", CheatFormat::Auto);
        assert_eq!((op.action, op.address, op.value), (CheatAction::Write8, 0x02001234, 0x63));
        let op = one(CheatPlatform::Gba, "5A201000 00000064", CheatFormat::GbaRaw);
        assert_eq!(
            (op.action, op.cmp, op.width, op.skip, op.address, op.value),
            (CheatAction::Cond, CheatCmp::LtS, 2, 2, 0x02001000, 0x64)
        );
        // CodeBreaker
        let op = one(CheatPlatform::Gba, "82025840 0044", CheatFormat::Auto);
        assert_eq!((op.action, op.address, op.value), (CheatAction::Write16, 0x02025840, 0x44));
        let op = one(CheatPlatform::Gba, "3202584C 0001", CheatFormat::Auto);
        assert_eq!((op.action, op.address, op.value), (CheatAction::Write8, 0x0202584C, 0x01));
        let op = one(CheatPlatform::Gba, "D0000020 0300", CheatFormat::Auto);
        assert_eq!((op.action, op.value, op.skip), (CheatAction::IfButtons, 0x0300, 1));
        let (_, err) = parse_cheat(CheatPlatform::Gba, "92025840 0044", CheatFormat::Auto);
        assert_eq!(err, "\"92025840 0044\": encrypted CodeBreaker codes are not supported");
    }

    #[test]
    fn apply_against_memory() {
        let mut ram = VecMem(vec![0u8; 0x100]);
        let mut eng = CheatEngine::new(CheatPlatform::Gba);
        ram.0[0x10] = 0x0F;
        eng.cheats.push(Cheat {
            enabled: true,
            ops: vec![CheatOp { action: CheatAction::Or, address: 0x10, value: 0xF0, width: 2, ..CheatOp::default() }],
            ..Cheat::default()
        });
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x10], 0xFF);
        eng.cheats[0].ops[0] =
            CheatOp { action: CheatAction::And, address: 0x10, value: 0x0F, width: 2, ..CheatOp::default() };
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x10], 0x0F);
        eng.cheats[0].ops[0] =
            CheatOp { action: CheatAction::Add, address: 0x10, value: 0x01, width: 1, ..CheatOp::default() };
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x10], 0x10);
        ram.0[0x20] = 0x05;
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
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x21], 0x99);
        ram.0[0x20] = 0;
        ram.0[0x21] = 0;
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x21], 0);

        // indirect
        let (ops, _) = parse_cheat(CheatPlatform::Gba, "42305008 00000063", CheatFormat::GbaRaw);
        assert_eq!((ops[0].action, ops[0].address, ops[0].width), (CheatAction::Indirect, 0x03005008, 2));
        let mut m = MapMem::default();
        m.write32(0x03005008, 0x02001000);
        let mut eng = CheatEngine::new(CheatPlatform::Gba);
        eng.cheats.push(Cheat { enabled: true, ops, ..Cheat::default() });
        eng.apply_ram(&mut m);
        assert_eq!(m.read8(0x02001000), 0x63);

        // button activator
        let (ops, err) = parse_cheat(CheatPlatform::Gba, "00000000 12201000\n00000063 00000000", CheatFormat::GbaRaw);
        assert!(
            err.is_empty()
                && ops.len() == 2
                && ops[0].action == CheatAction::IfButtons
                && ops[1].action == CheatAction::Write16
        );
        let mut eng = CheatEngine::new(CheatPlatform::Gba);
        eng.cheats.push(Cheat { enabled: true, ops, ..Cheat::default() });
        let mut m = MapMem::default();
        m.write16(0x04000130, 0x03FF);
        eng.apply_ram(&mut m);
        assert_eq!(m.read8(0x02001000), 0);
        m.write16(0x04000130, 0x00FF);
        eng.apply_ram(&mut m);
        assert_eq!(m.read8(0x02001000), 0x63);
    }

    #[test]
    fn rom_patches_and_text() {
        let mut eng = CheatEngine::new(CheatPlatform::Gba);
        let mut c = Cheat {
            name: "wtw".into(),
            codes: "509197D3 542975F4\n78DA95DF 44018CB4".into(),
            enabled: true,
            ..Cheat::default()
        };
        eng.reparse(&mut c);
        eng.cheats.push(c);
        let mut rom = vec![0u8; 0x100000];
        eng.apply_rom(&mut rom);
        assert_eq!((rom[0x58E2E], rom[0x58E2F]), (0x00, 0x21));
        eng.revert_rom(&mut rom);
        assert_eq!(rom[0x58E2F], 0);

        let mut eng = CheatEngine::new(CheatPlatform::Gb);
        eng.cheats.push(Cheat { name: "Money".into(), codes: "019947D3".into(), enabled: true, ..Cheat::default() });
        eng.cheats.push(Cheat { name: "GG lives".into(), codes: "010-178-CE1".into(), ..Cheat::default() });
        let text = eng.serialize();
        assert_eq!(text, "[x] Money\n019947D3\n\n[ ] GG lives\n010-178-CE1\n\n");
        let mut eng2 = CheatEngine::new(CheatPlatform::Gb);
        deserialize(&mut eng2, &text);
        assert_eq!(eng2.cheats.len(), 2);
        assert_eq!((eng2.cheats[0].name.as_str(), eng2.cheats[0].enabled), ("Money", true));
        assert!(!eng2.cheats[1].enabled);
        assert!(eng2.cheats[0].error.is_empty() && eng2.cheats[0].ops.len() == 1);
    }
}
