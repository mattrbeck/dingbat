//! Port of `src/dingbat/common/cheats.nim`: the cheat-code engine shared by
//! the GBA and GB cores. Codes parse into a flat list of `CheatOp`s applied
//! through `MemHooks`; formats and references are in cheats.nim.

use std::collections::HashMap;

nim_enum! {
    pub enum CheatPlatform { cpGB, cpGBA }
}
pub use CheatPlatform::*;

nim_enum! {
    pub enum CheatFormat {
        cfAuto,        // detect from the code shape
        cfGbGameGenie,
        cfGbGameShark,
        cfGbaPar3,     // encrypted Action Replay v3 / GameShark v3, 8+8 (PARv3)
        cfGbaRaw,      // already-decrypted PARv3 words, 8+8
        cfGbaCbRaw,    // raw (unencrypted) CodeBreaker / short GameShark, 8+4
    }
}
pub use CheatFormat::*;

nim_enum! {
    pub enum CheatCmp { ccEq, ccNe, ccLtS, ccGtS, ccLtU, ccGtU, ccAnd }
}
pub use CheatCmp::*;

nim_enum! {
    pub enum CheatAction {
        caWrite8, caWrite16, caWrite32, // per-frame RAM writes
        caOr, caAnd, caAdd,             // read-modify-write (width in op.width)
        caIndirect,                     // write value to *[address] + offset
        caCond,                         // gate the next `skip` ops on a compare
        caIfButtons,                    // gate the next `skip` ops unless buttons held
        caRomPatch,                     // one-shot ROM byte patch
        caUnsupported,
    }
}
pub use CheatAction::*;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct CheatOp {
    pub action: CheatAction,
    pub address: u32,
    pub value: u32,
    /// caRomPatch: expected byte, or -1 for "no compare"
    pub compare: isize,
    /// caCond/caIndirect: width in bytes (1/2/4)
    pub width: u8,
    pub cmp: CheatCmp,
    /// caCond/caIfButtons: how many following ops to gate
    pub skip: u8,
    /// caIndirect: added to the dereferenced pointer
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
    // PORT: Nim Table -> HashMap; revert_rom's iteration order is not
    // observable (one write per distinct offset).
    pub rom_backup: HashMap<isize, u8>,
}

/// Memory access the cores hand to `apply_ram`. Only the widths cheats need.
// PORT: Nim's object of six closures; a trait the core implements.
pub trait MemHooks {
    fn read8(&mut self, a: u32) -> u8;
    fn read16(&mut self, a: u32) -> u16;
    fn read32(&mut self, a: u32) -> u32;
    fn write8(&mut self, a: u32, v: u8);
    fn write16(&mut self, a: u32, v: u16);
    fn write32(&mut self, a: u32, v: u32);
}

pub fn new_cheat_engine(platform: CheatPlatform) -> CheatEngine {
    CheatEngine { platform, cheats: Vec::new(), rom_backup: HashMap::new() }
}

// ---------------------------------------------------------------------------
// Nim string helpers
// ---------------------------------------------------------------------------

/// Nim's `strip()`: its Whitespace set, both ends.
fn nim_strip(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\x0B' | '\r' | '\n' | '\x0C'))
}

/// Nim's `splitLines` (CR, LF and CRLF; a trailing newline yields a last "").
fn nim_split_lines(s: &str) -> Vec<&str> {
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

/// Parse exactly `want` hex digits (no more, no less). Sets ok=false on any
/// non-hex character or wrong length.
fn parse_hex_exact(s: &[u8], want: isize, ok: &mut bool) -> u32 {
    let mut result = 0u32;
    *ok = s.len() as isize == want;
    if !*ok {
        return 0;
    }
    for &c in s {
        let d: isize = match c {
            b'0'..=b'9' => (c - b'0') as isize,
            b'a'..=b'f' => (c - b'a') as isize + 10,
            b'A'..=b'F' => (c - b'A') as isize + 10,
            _ => -1,
        };
        if d < 0 {
            *ok = false;
            return 0;
        }
        result = (result << 4) | d as u32;
    }
    result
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

/// "AAA-BBB" or "AAA-BBB-CCC"; returns "" on success.
fn parse_gb_game_genie(code: &str, op: &mut CheatOp) -> String {
    let parts: Vec<&str> = code.split('-').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return "Game Genie code needs 2 or 3 groups (AAA-BBB[-CCC])".to_string();
    }
    let mut ok = false;
    let abc = parse_hex_exact(parts[0].as_bytes(), 3, &mut ok);
    if !ok {
        return "bad hex in group 1".to_string();
    }
    let def = parse_hex_exact(parts[1].as_bytes(), 3, &mut ok);
    if !ok {
        return "bad hex in group 2".to_string();
    }
    let nib_c = abc & 0xF;
    let nib_f = def & 0xF;
    op.action = caRomPatch;
    op.address = ((nib_f ^ 0xF) << 12) | (nib_c << 8) | (def >> 4);
    op.value = abc >> 4;
    op.compare = -1;
    if parts.len() == 3 {
        let ghi = parse_hex_exact(parts[2].as_bytes(), 3, &mut ok);
        if !ok {
            return "bad hex in group 3".to_string();
        }
        let enc = ((ghi >> 8) << 4) | (ghi & 0xF);
        let inv = (enc ^ 0xFF) & 0xFF;
        let rot = ((inv >> 2) | (inv << 6)) & 0xFF;
        op.compare = (rot ^ 0x45) as isize;
    }
    String::new()
}

// ---------------------------------------------------------------------------
// GB GameShark (per-frame RAM write)
// ---------------------------------------------------------------------------

/// BBVVLLHH: bank, value, address low, address high; the bank rides in
/// address bits 16-23.
fn parse_gb_gameshark(code: &str, op: &mut CheatOp) -> String {
    let mut ok = false;
    let digits = parse_hex_exact(code.as_bytes(), 8, &mut ok);
    if !ok {
        return "GameShark code needs 8 hex digits (BBVVLLHH)".to_string();
    }
    let bank = digits >> 24;
    let new_value = (digits >> 16) & 0xFF;
    let addr_low = (digits >> 8) & 0xFF;
    let addr_high = digits & 0xFF;
    op.action = caWrite8;
    op.value = new_value;
    op.address = (bank << 16) | (addr_high << 8) | addr_low;
    String::new()
}

// ---------------------------------------------------------------------------
// GBA cipher (TEA with the device's seeds as the key)
// ---------------------------------------------------------------------------

pub const PROAR3_INITIAL_SEEDS: [u32; 4] = [0x7AA9648F, 0x7FAE6994, 0xC0EFAAD5, 0x42712C57];

/// TEA decryption (32 rounds), reversing the cheat-device encryption.
pub fn gba_gs_decrypt(op1: &mut u32, op2: &mut u32, seeds: [u32; 4]) {
    let mut sum = 0xC6EF3720u32;
    for _ in 0..32 {
        *op2 = *op2 - (((*op1 << 4) + seeds[2]) ^ (*op1 + sum) ^ ((*op1 >> 5) + seeds[3]));
        *op1 = *op1 - (((*op2 << 4) + seeds[0]) ^ (*op2 + sum) ^ ((*op2 >> 5) + seeds[1]));
        sum = sum - 0x9E3779B9u32;
    }
}

/// Forward TEA, the exact inverse of `gba_gs_decrypt` (tests only).
pub fn gba_gs_encrypt(op1: &mut u32, op2: &mut u32, seeds: [u32; 4]) {
    let mut sum = 0u32;
    for _ in 0..32 {
        sum = sum + 0x9E3779B9u32;
        *op1 = *op1 + (((*op2 << 4) + seeds[0]) ^ (*op2 + sum) ^ ((*op2 >> 5) + seeds[1]));
        *op2 = *op2 + (((*op1 << 4) + seeds[2]) ^ (*op1 + sum) ^ ((*op1 >> 5) + seeds[3]));
    }
}

// ---------------------------------------------------------------------------
// GBA Pro Action Replay V3 / GameShark V3, decrypted form (GBATEK)
// ---------------------------------------------------------------------------

const ARV3_ID_CODE: u32 = 0x001DC0DE;
const ARV3_RESEED: u32 = 0xDEADFACE;
const ARV3_ELSE: u32 = 0x60000000;
const ARV3_ENDIF: u32 = 0x40000000;
const KEYINPUT_ADDRESS: u32 = 0x04000130;
/// "IF AR_BUTTON": this engine gates on L+R held together.
const AR_BUTTON_MASK: u32 = 0x0300;
/// The longest fill expanded into ops.
const FILL_LIMIT: isize = 0x1000;

/// the masked fields of a decrypted first word
#[derive(Clone, Copy, Default, Debug)]
struct Arv3Fields {
    sub: isize, // bits 31-30: action / base
    typ: isize, // bits 29-27: 0 normal, else the condition
    siz: isize, // bits 26-25: 0/1/2 = 8/16/32-bit, 3 = special
    xtr: bool,  // bit 24
    adr: u32,   // bits 21-0
}

fn arv3_fields(left: u32) -> Arv3Fields {
    Arv3Fields {
        sub: (left >> 30) as isize,
        typ: ((left >> 27) & 7) as isize,
        siz: ((left >> 25) & 3) as isize,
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
fn siz_bytes(siz: isize) -> isize {
    1 << siz // 0/1/2 -> 1/2/4
}

#[inline]
fn siz_mask(siz: isize) -> u32 {
    if siz >= 2 { 0xFFFFFFFFu32 } else { (1u32 << (8 * siz_bytes(siz))) - 1 }
}

#[inline]
fn plain_write(nbytes: isize) -> CheatAction {
    match nbytes {
        1 => caWrite8,
        2 => caWrite16,
        _ => caWrite32,
    }
}

impl Arv3Fields {
    /// "iiaaaaaa yyyyyyyy  IF [a0aaaaa] <cond> <value> THEN <action>".
    fn arv3_condition(&self, right: u32, op: &mut CheatOp) -> String {
        op.action = caCond;
        op.address = ram_operand(self.adr);
        op.cmp = match self.typ {
            1 => ccEq,
            2 => ccNe,
            3 => ccLtS,
            4 => ccGtS,
            5 => ccLtU,
            6 => ccGtU,
            _ => ccAnd,
        };
        if self.siz == 3 {
            // "always false": a logical AND against zero can never pass.
            op.width = 1;
            op.cmp = ccAnd;
            op.value = 0;
        } else {
            op.width = siz_bytes(self.siz) as u8;
            op.value = right & siz_mask(self.siz);
        }
        op.skip = match self.sub {
            0 => 1,
            1 => 2,
            // Assumed: no block nesting; "until ELSE/ENDIF" and "turn off all
            // codes" gate the single next op.
            _ => 1,
        };
        String::new()
    }

    /// typ = 0. sub selects: 0 fill/write, 1 indirect, 2 add, 3 hook or I/O.
    fn arv3_normal(&self, left: u32, right: u32, ops: &mut Vec<CheatOp>) -> String {
        let mut op = CheatOp::default();
        match self.sub {
            3 => {
                if self.siz == 2 {
                    // Hook routine: recognised and left inert.
                    op.action = caUnsupported;
                    ops.push(op);
                    return String::new();
                }
                if self.siz == 3 {
                    // "C6aaaaaa 0000yyyy  [4aaaaaa]=yyyy" / "C7aaaaaa yyyyyyyy  [4aaaaaa]=yyyyyyyy"
                    op.address = 0x04000000u32 | self.adr;
                    if self.xtr {
                        op.action = caWrite32;
                        op.value = right;
                        op.width = 4;
                    } else {
                        op.action = caWrite16;
                        op.value = right & 0xFFFF;
                        op.width = 2;
                    }
                    ops.push(op);
                    return String::new();
                }
            }
            _ => {}
        }
        if self.sub == 3 || self.siz == 3 {
            // Combinations the RAW table does not list: inert.
            op.action = caUnsupported;
            ops.push(op);
            return String::new();
        }
        let nbytes = siz_bytes(self.siz);
        let mask = siz_mask(self.siz);
        op.address = ram_operand(self.adr);
        op.value = right & mask;
        match self.sub {
            0 => {
                // fill / write
                let count = if self.siz == 2 { 0u32 } else { right >> (8 * nbytes) };
                if count > FILL_LIMIT as u32 {
                    return format!("fill of {count} elements is too long");
                }
                op.action = plain_write(nbytes);
                op.width = nbytes as u8;
                for k in 0u32..=count {
                    op.address = ram_operand(self.adr) + k * nbytes as u32;
                    ops.push(op);
                }
            }
            1 => {
                // indirect
                op.action = caIndirect;
                op.width = nbytes as u8;
                op.offset = if self.siz == 2 { 0u32 } else { (right >> (8 * nbytes)) * nbytes as u32 };
                ops.push(op);
            }
            _ => {
                // "80aaaaaa 000000yy  [a0aaaaa]=[a0aaaaa]+yy" (and 82/84 wider)
                op.action = caAdd;
                op.width = nbytes as u8;
                ops.push(op);
            }
        }
        String::new()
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
fn arv3_special(right: u32, have_pair: bool, third: u32, fourth: u32, ops: &mut Vec<CheatOp>) -> String {
    let mut op = CheatOp::default();
    let kind = right >> 24;
    if right == 0 || right == ARV3_ELSE || right == ARV3_ENDIF || (right & 0xFFFF00FFu32) == 0x08000000u32 {
        // end of list, ELSE, ENDIF, slowdown: no per-frame effect here.
        op.action = caUnsupported;
        ops.push(op);
        return String::new();
    }
    if !arv3_special_needs_pair(right) {
        // A second word the special table does not list. Assumed: inert.
        op.action = caUnsupported;
        ops.push(op);
        return String::new();
    }
    if !have_pair {
        return format!("code 00000000 {right:08X} needs a second line");
    }
    match kind {
        0x10 | 0x12 | 0x14 => {
            // "00000000 1Saaaaaa 000000zz 00000000  IF AR_BUTTON THEN [a0aaaaa]=zz"
            let nbytes: isize = 1 << ((kind >> 1) & 3) as isize; // 10 -> 1, 12 -> 2, 14 -> 4
            op.action = caIfButtons;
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
            op.action = caRomPatch;
            op.address = 0x08000000u32 + (right & 0xFFFFFFu32) * 2;
            op.value = third & 0xFFFF;
            op.width = 2;
            op.compare = -1;
            ops.push(op);
        }
        _ => {
            // "00000000 80aaaaaa 000000yy ssccssss  repeat cc times [a0aaaaa]=yy"
            let nbytes: isize = 1 << ((kind >> 1) & 3) as isize;
            let repeat = (fourth >> 16) & 0xFF;
            let value_step = fourth >> 24;
            let addr_step = (fourth & 0xFFFF) * nbytes as u32;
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
    String::new()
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

fn codebreaker_line(first: u32, operand: u32, ops: &mut Vec<CheatOp>) -> String {
    let mut op = CheatOp::default();
    let kind = first >> 28;
    op.address = first & 0x0FFFFFFFu32;
    op.value = operand & 0xFFFF;
    op.width = 2;
    match kind {
        0x0 | 0x1 => {
            // game ID and hook address: nothing to poke
            op.action = caUnsupported;
        }
        0x2 => op.action = caOr,
        0x3 => {
            op.action = caWrite8;
            op.value = operand & 0xFF;
            op.width = 1;
        }
        0x4 | 0x5 => {
            // slide / byte list need their parameter lines: inert
            op.action = caUnsupported;
        }
        0x6 => op.action = caAnd,
        0x7 => {
            op.action = caCond;
            op.cmp = ccEq;
            op.skip = 1;
        }
        0x8 => op.action = caWrite16,
        0x9 => {
            return "encrypted CodeBreaker codes are not supported".to_string();
        }
        0xA => {
            op.action = caCond;
            op.cmp = ccNe;
            op.skip = 1;
        }
        0xB => {
            op.action = caCond;
            op.cmp = ccGtS;
            op.skip = 1;
        }
        0xC => {
            op.action = caCond;
            op.cmp = ccLtS;
            op.skip = 1;
        }
        0xD => {
            // "D0000020 yyyy  IF [joypad] AND yyyy = 0 THEN (next code)"
            op.action = caIfButtons;
            op.address = KEYINPUT_ADDRESS;
            op.skip = 1;
        }
        0xE => op.action = caAdd,
        _ => {
            op.action = caCond;
            op.cmp = ccAnd;
            op.skip = 1;
        }
    }
    ops.push(op);
    String::new()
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

fn tokenise_gba(codes: &str, forced: CheatFormat, lines: &mut Vec<GbaCodeLine>) -> String {
    for raw_line in nim_split_lines(codes) {
        let text = nim_strip(raw_line);
        if text.len() == 0 || text.starts_with('#') {
            continue;
        }
        let hex = strip_code(text);
        let hexb = hex.as_bytes();
        let mut line = GbaCodeLine { text: text.to_string(), ..GbaCodeLine::default() };
        let mut ok1 = false;
        let mut ok2 = false;
        match forced {
            cfGbaCbRaw => line.codebreaker = true,
            cfGbaPar3 | cfGbaRaw => line.codebreaker = false,
            _ => line.codebreaker = hexb.len() == 12,
        }
        if line.codebreaker {
            if hexb.len() != 12 {
                return format!("\"{text}\": CodeBreaker code needs 8+4 hex digits");
            }
            line.left = parse_hex_exact(&hexb[0..8], 8, &mut ok1);
            line.right = parse_hex_exact(&hexb[8..12], 4, &mut ok2);
        } else {
            if hexb.len() != 16 {
                return format!("\"{text}\": Action Replay code needs 8+8 hex digits");
            }
            line.left = parse_hex_exact(&hexb[0..8], 8, &mut ok1);
            line.right = parse_hex_exact(&hexb[8..16], 8, &mut ok2);
        }
        if !(ok1 && ok2) {
            return format!("\"{text}\": bad hex");
        }
        lines.push(line);
    }
    String::new()
}

fn parse_gba_codes(codes: &str, forced: CheatFormat) -> (Vec<CheatOp>, String) {
    let mut result_ops: Vec<CheatOp> = Vec::new();
    let mut lines: Vec<GbaCodeLine> = Vec::new();
    let tok_err = tokenise_gba(codes, forced, &mut lines);
    if tok_err.len() > 0 {
        return (Vec::new(), tok_err);
    }
    // Encrypted or plain? A forced format decides; otherwise the list is
    // encrypted when its decryption reads entirely as RAW-table codes.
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
        cfGbaPar3 => true,
        cfGbaRaw | cfGbaCbRaw => false,
        _ => trial.len() > 0 && arv3_reads_as_plaintext(&trial),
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
        let mut err = String::new();
        if l.codebreaker {
            err = codebreaker_line(l.left, l.right, &mut result_ops);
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
            err = arv3_special(l.right, have_pair, third, fourth, &mut result_ops);
        } else if l.right == ARV3_ID_CODE || l.left == ARV3_RESEED {
            // ID code: a verification. Reseed: tables unpublished; later codes
            // keep the initial seeds.
            result_ops.push(CheatOp { action: caUnsupported, ..CheatOp::default() });
        } else {
            let f = arv3_fields(l.left);
            if f.typ == 0 {
                err = f.arv3_normal(l.left, l.right, &mut result_ops);
            } else {
                let mut op = CheatOp::default();
                err = f.arv3_condition(l.right, &mut op);
                if err.len() == 0 {
                    result_ops.push(op);
                }
            }
        }
        if err.len() > 0 {
            return (Vec::new(), format!("\"{}\": {}", l.text, err));
        }
    }
    (result_ops, String::new())
}

fn detect_format(platform: CheatPlatform, line: &str) -> CheatFormat {
    match platform {
        cpGB => {
            if line.contains('-') {
                cfGbGameGenie
            } else {
                cfGbGameShark
            }
        }
        cpGBA => {
            // 8+8 hex = Action Replay pair; 8+4 hex = CodeBreaker.
            if strip_code(line).len() == 12 { cfGbaCbRaw } else { cfGbaPar3 }
        }
    }
}

fn parse_line(platform: CheatPlatform, fmt: CheatFormat, line: &str, op: &mut CheatOp) -> String {
    match fmt {
        cfGbGameGenie => parse_gb_game_genie(nim_strip(line), op),
        cfGbGameShark => parse_gb_gameshark(&strip_code(line), op),
        cfGbaPar3 | cfGbaRaw | cfGbaCbRaw => {
            let (ops, err) = parse_gba_codes(line, fmt);
            if err.len() == 0 && ops.len() > 0 {
                *op = ops[0];
            }
            err
        }
        cfAuto => parse_line(platform, detect_format(platform, line), line, op),
    }
}

/// Parse the full (possibly multi-line) code blob for one cheat: (ops,
/// error). Blank lines and `#` comments are ignored. (Nim default fmt cfAuto.)
pub fn parse_cheat(platform: CheatPlatform, codes: &str, fmt: CheatFormat) -> (Vec<CheatOp>, String) {
    if platform == cpGBA {
        return parse_gba_codes(codes, fmt);
    }
    let mut result_ops: Vec<CheatOp> = Vec::new();
    for raw_line in nim_split_lines(codes) {
        let line = nim_strip(raw_line);
        if line.len() == 0 || line.starts_with('#') {
            continue;
        }
        let use_fmt = if fmt == cfAuto { detect_format(platform, line) } else { fmt };
        let mut op = CheatOp::default();
        let err = parse_line(platform, use_fmt, line, &mut op);
        if err.len() > 0 {
            return (Vec::new(), format!("\"{line}\": {err}"));
        }
        result_ops.push(op);
    }
    (result_ops, String::new())
}

impl CheatEngine {
    pub fn reparse(&self, cheat: &mut Cheat) {
        let (ops, err) = parse_cheat(self.platform, &cheat.codes, cheat.format);
        cheat.ops = ops;
        cheat.error = err;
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
        ccEq => cur == want,
        ccNe => cur != want,
        ccLtU => cur < want,
        ccGtU => cur > want,
        ccLtS => (cur as i32) < (want as i32),
        ccGtS => (cur as i32) > (want as i32),
        ccAnd => (cur & want) != 0,
    }
}

impl CheatEngine {
    /// Apply every enabled cheat's per-frame RAM writes. A conditional op gates
    /// the `skip` ops that follow it within the same cheat when its compare fails.
    pub fn apply_ram<H: MemHooks>(&self, mem: &mut H) {
        for cheat in &self.cheats {
            if !cheat.enabled || cheat.error.len() > 0 {
                continue;
            }
            let mut skip: isize = 0;
            for op in &cheat.ops {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                match op.action {
                    caWrite8 => mem.write8(op.address, op.value as u8),
                    caWrite16 => mem.write16(op.address, op.value as u16),
                    caWrite32 => mem.write32(op.address, op.value),
                    caOr => {
                        let v = cond_read(mem, op.address, op.width) | op.value;
                        width_write(mem, op.address, v, op.width)
                    }
                    caAnd => {
                        let v = cond_read(mem, op.address, op.width) & op.value;
                        width_write(mem, op.address, v, op.width)
                    }
                    caAdd => {
                        let v = cond_read(mem, op.address, op.width) + op.value;
                        width_write(mem, op.address, v, op.width)
                    }
                    caIndirect => {
                        let target = mem.read32(op.address) + op.offset;
                        width_write(mem, target, op.value, op.width);
                    }
                    caCond => {
                        if !cond_passes(cond_read(mem, op.address, op.width), op.value, op.cmp) {
                            skip = op.skip as isize;
                        }
                    }
                    caIfButtons => {
                        // Active-low: gate unless every button in the mask is held.
                        if (mem.read16(KEYINPUT_ADDRESS) as u32 & op.value) != 0 {
                            skip = op.skip as isize;
                        }
                    }
                    caRomPatch | caUnsupported => {}
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Applying ROM patches, reversible for live toggling
// ---------------------------------------------------------------------------

/// CPU addresses map to one or more ROM offsets.
fn rom_patch_offsets(rom_len: isize, op: &CheatOp) -> Vec<isize> {
    let mut result = Vec::new();
    if op.address >= 0x08000000u32 {
        let off = (op.address - 0x08000000u32) as isize;
        if off < rom_len {
            result.push(off);
        }
        return result;
    }
    // GB Game Genie.
    let addr16 = (op.address & 0xFFFF) as isize;
    if addr16 >= 0x8000 {
        return result; // not ROM
    }
    if addr16 < 0x4000 {
        if addr16 < rom_len {
            result.push(addr16); // fixed bank 0
        }
    } else {
        let in_bank = addr16 - 0x4000;
        let mut base: isize = 0;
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
            if off < rom.len() as isize {
                rom[off as usize] = orig;
            }
        }
        self.rom_backup.clear();
    }

    /// Revert previous patches, then apply all enabled ROM-patch cheats.
    pub fn apply_rom(&mut self, rom: &mut [u8]) {
        self.revert_rom(rom);
        for cheat in &self.cheats {
            if !cheat.enabled || cheat.error.len() > 0 {
                continue;
            }
            for op in &cheat.ops {
                if op.action != caRomPatch {
                    continue;
                }
                let nbytes = 1isize.max(op.width as isize); // GB Game Genie = 1, GBA patch = 2
                for base in rom_patch_offsets(rom.len() as isize, op) {
                    if op.compare >= 0 && rom[base as usize] as isize != op.compare {
                        continue; // Game Genie compare byte doesn't match this bank
                    }
                    for i in 0..nbytes {
                        let off = base + i;
                        if off >= rom.len() as isize {
                            break;
                        }
                        if !self.rom_backup.contains_key(&off) {
                            self.rom_backup.insert(off, rom[off as usize]);
                        }
                        rom[off as usize] = (op.value >> (i * 8)) as u8;
                    }
                }
            }
        }
    }

    pub fn has_rom_patches(&self) -> bool {
        for cheat in &self.cheats {
            if cheat.enabled && cheat.error.len() == 0 {
                for op in &cheat.ops {
                    if op.action == caRomPatch {
                        return true;
                    }
                }
            }
        }
        false
    }

    // ---------------------------------------------------------------------------
    // Persistence: a tiny sidecar text format (.cht), one cheat per block
    // ---------------------------------------------------------------------------

    /// Write the cheat list as a simple, human-editable text file.
    pub fn serialize(&self) -> String {
        let mut result = String::new();
        for cheat in &self.cheats {
            result.push_str(&format!("[{}] {}\n", if cheat.enabled { "x" } else { " " }, cheat.name));
            for line in nim_split_lines(&cheat.codes) {
                let l = nim_strip(line);
                if l.len() > 0 {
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
    engine.cheats.truncate(0);
    let mut cur = Cheat::default();
    let mut have = false;
    // PORT: the Nim nested proc `flush` closes over these; a local fn here.
    fn flush(engine: &mut CheatEngine, cur: &mut Cheat, have: &mut bool) {
        if *have {
            cur.codes = nim_strip(&cur.codes).to_string();
            engine.reparse(cur);
            engine.cheats.push(cur.clone());
        }
        *have = false;
        *cur = Cheat::default();
    }
    for raw_line in nim_split_lines(text) {
        let line = nim_strip(raw_line);
        let lb = line.as_bytes();
        if line.len() == 0 {
            continue;
        }
        if lb.len() >= 3 && lb[0] == b'[' && lb[2] == b']' {
            flush(engine, &mut cur, &mut have);
            have = true;
            cur.enabled = lb[1] == b'x' || lb[1] == b'X';
            cur.name = if lb.len() > 3 { nim_strip(&line[3..]).to_string() } else { String::new() };
            cur.format = cfAuto;
        } else if have {
            if cur.codes.len() > 0 {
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

    /// 256 bytes of RAM, address-masked (cheats_test.nim's array mock).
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

    /// Address-keyed sparse memory (cheats_test.nim's mock_mem).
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
        let op = one(cpGB, "019947D3", cfAuto);
        assert_eq!((op.action, op.address, op.value), (caWrite8, 0x01D347, 0x99));
        let op = one(cpGB, "068-5FF-E66", cfAuto);
        assert_eq!((op.action, op.address, op.value, op.compare), (caRomPatch, 0x085F, 0x06, 0x03));
        let op = one(cpGB, "068-5FF", cfAuto);
        assert_eq!((op.address, op.compare), (0x085F, -1));
        let (ops, err) = parse_cheat(cpGB, "068-5GF", cfAuto);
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
        let (ops, err) = parse_cheat(cpGBA, "72BC6DFB E9CA5465\nA47FB2DC 1AF3CA86", cfAuto);
        assert!(err.is_empty() && ops.len() == 2 && ops.iter().all(|o| o.action == caUnsupported));
        let op = one(cpGBA, "C051CCF6 975E8DA1", cfAuto);
        assert_eq!((op.action, op.address, op.value), (caWrite32, 0x02025E90, 999_999));
        let op = one(cpGBA, "C746328A 2787B50A", cfAuto);
        assert_eq!((op.action, op.address), (caWrite16, 0x03001310));
        // ROM patch (two lines)
        let op = one(cpGBA, "7881A409 E2026E0C\n8E883EFF 92E9660D", cfAuto);
        assert_eq!((op.action, op.address, op.value, op.width), (caRomPatch, 0x08092C06, 0x2000, 2));
        // raw PARv3
        let op = one(cpGBA, "00201234 00000063", cfAuto);
        assert_eq!((op.action, op.address, op.value), (caWrite8, 0x02001234, 0x63));
        let op = one(cpGBA, "5A201000 00000064", cfGbaRaw);
        assert_eq!(
            (op.action, op.cmp, op.width, op.skip, op.address, op.value),
            (caCond, ccLtS, 2, 2, 0x02001000, 0x64)
        );
        // CodeBreaker
        let op = one(cpGBA, "82025840 0044", cfAuto);
        assert_eq!((op.action, op.address, op.value), (caWrite16, 0x02025840, 0x44));
        let op = one(cpGBA, "3202584C 0001", cfAuto);
        assert_eq!((op.action, op.address, op.value), (caWrite8, 0x0202584C, 0x01));
        let op = one(cpGBA, "D0000020 0300", cfAuto);
        assert_eq!((op.action, op.value, op.skip), (caIfButtons, 0x0300, 1));
        let (_, err) = parse_cheat(cpGBA, "92025840 0044", cfAuto);
        assert_eq!(err, "\"92025840 0044\": encrypted CodeBreaker codes are not supported");
    }

    #[test]
    fn apply_against_memory() {
        let mut ram = VecMem(vec![0u8; 0x100]);
        let mut eng = new_cheat_engine(cpGBA);
        ram.0[0x10] = 0x0F;
        eng.cheats.push(Cheat {
            enabled: true,
            ops: vec![CheatOp { action: caOr, address: 0x10, value: 0xF0, width: 2, ..CheatOp::default() }],
            ..Cheat::default()
        });
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x10], 0xFF);
        eng.cheats[0].ops[0] = CheatOp { action: caAnd, address: 0x10, value: 0x0F, width: 2, ..CheatOp::default() };
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x10], 0x0F);
        eng.cheats[0].ops[0] = CheatOp { action: caAdd, address: 0x10, value: 0x01, width: 1, ..CheatOp::default() };
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x10], 0x10);
        ram.0[0x20] = 0x05;
        eng.cheats[0].ops = vec![
            CheatOp { action: caCond, address: 0x20, value: 0x05, width: 1, cmp: ccEq, skip: 1, ..CheatOp::default() },
            CheatOp { action: caWrite8, address: 0x21, value: 0x99, ..CheatOp::default() },
        ];
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x21], 0x99);
        ram.0[0x20] = 0;
        ram.0[0x21] = 0;
        eng.apply_ram(&mut ram);
        assert_eq!(ram.0[0x21], 0);

        // indirect
        let (ops, _) = parse_cheat(cpGBA, "42305008 00000063", cfGbaRaw);
        assert_eq!((ops[0].action, ops[0].address, ops[0].width), (caIndirect, 0x03005008, 2));
        let mut m = MapMem::default();
        m.write32(0x03005008, 0x02001000);
        let mut eng = new_cheat_engine(cpGBA);
        eng.cheats.push(Cheat { enabled: true, ops, ..Cheat::default() });
        eng.apply_ram(&mut m);
        assert_eq!(m.read8(0x02001000), 0x63);

        // button activator
        let (ops, err) = parse_cheat(cpGBA, "00000000 12201000\n00000063 00000000", cfGbaRaw);
        assert!(err.is_empty() && ops.len() == 2 && ops[0].action == caIfButtons && ops[1].action == caWrite16);
        let mut eng = new_cheat_engine(cpGBA);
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
        let mut eng = new_cheat_engine(cpGBA);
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
        assert!(eng.has_rom_patches());
        eng.revert_rom(&mut rom);
        assert_eq!(rom[0x58E2F], 0);

        let mut eng = new_cheat_engine(cpGB);
        eng.cheats.push(Cheat { name: "Money".into(), codes: "019947D3".into(), enabled: true, ..Cheat::default() });
        eng.cheats.push(Cheat { name: "GG lives".into(), codes: "010-178-CE1".into(), ..Cheat::default() });
        let text = eng.serialize();
        assert_eq!(text, "[x] Money\n019947D3\n\n[ ] GG lives\n010-178-CE1\n\n");
        let mut eng2 = new_cheat_engine(cpGB);
        deserialize(&mut eng2, &text);
        assert_eq!(eng2.cheats.len(), 2);
        assert_eq!((eng2.cheats[0].name.as_str(), eng2.cheats[0].enabled), ("Money", true));
        assert!(!eng2.cheats[1].enabled);
        assert!(eng2.cheats[0].error.is_empty() && eng2.cheats[0].ops.len() == 1);
    }
}
