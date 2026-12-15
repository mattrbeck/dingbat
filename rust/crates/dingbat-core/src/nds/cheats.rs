//! Port of src/dingbat/nds/cheats.nim.
//!
//! `DsCheatMem` (six closures) is a trait (types.rs); the procs take
//! `m: &mut dyn DsCheatMem`. A nil `DsCheats` ref is `None`. Nim's
//! `strip` / `splitLines` / `toHex` are reproduced byte for byte
//! (`nim_strip`, `nim_split_lines`, `{:0NX}`).
//!
//! Action Replay DS and unencrypted CodeBreaker DS lists (GBATEK "DS Cart
//! Cheat Action Replay DS" and "DS Cart Cheat Codebreaker DS"), run once a
//! frame at the start of V-blank through `Nds::cheat_read` / `cheat_write`.
//! AR follows the v1.54 rules (a condition with address 0 reads [offset]; DB
//! leaves the offset alone). AR hook lines (`00000000 XXXXXXXX`) are word
//! writes to address 0, which ignores stores: harmless. AR C4 is refused: its
//! offset is the C4 line's own address inside the device's code list, not in
//! the DS's memory. A list headed `8000CR16 GAMECODE` runs as CodeBreaker,
//! code 6's conditional form keeping the skip GBATEK calls a bug; encrypted CB
//! lists (`0000CR16`), BEEFC0DE key changes and the hooks (A, F) are refused.
//! Each cheat is its own list, its registers fresh every frame; only the AR C5
//! counter carries over. STEP_LIMIT bounds a runaway loop's cost.

use crate::nds::*;

/// steps (lines, copied words) a cheat may take a frame
pub const STEP_LIMIT: isize = 1 << 18;

/// Nim's `strutils.Whitespace`: ' ', '\t', '\v', '\r', '\n', '\f'.
#[inline]
pub fn nim_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\x0B' | '\r' | '\n' | '\x0C')
}

/// Nim's `strip` (leading and trailing `Whitespace`).
pub fn nim_strip(s: &str) -> &str {
    s.trim_matches(nim_ws)
}

/// Nim's `splitLines`: "\r\n", "\n" and "\r" end a line; a trailing
/// separator yields a final empty line.
pub fn nim_split_lines(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'\r' || b[i] == b'\n' {
            out.push(&s[start..i]);
            if b[i] == b'\r' && i + 1 < b.len() && b[i + 1] == b'\n' {
                i += 1;
            }
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&s[start..]);
    out
}

// --- Parsing ------------------------------------------------------------

/// Eight hex digits as a word.
pub fn hex_word(s: &[u8]) -> Option<u32> {
    if s.len() != 8 {
        return None;
    }
    s.iter().try_fold(0u32, |r, &ch| Some((r << 4) | (ch as char).to_digit(16)?))
}

/// Every non-blank line two 8-digit hex words (spaces between them or
/// not). A game-ID line (`ABCD-NNNNNNNN`) is skipped.
pub fn parse_lines(codes: &str) -> Result<Vec<(u32, u32)>, String> {
    let mut lines = Vec::new();
    for raw in nim_split_lines(codes) {
        let mut t: Vec<u8> = Vec::new();
        for &ch in raw.as_bytes() {
            if ch != b' ' && ch != b'\t' {
                t.push(ch);
            }
        }
        if t.is_empty() {
            continue;
        }
        if t.len() == 13 && t[4] == b'-' {
            continue;
        }
        if t.len() != 16 {
            return Err(format!("\"{}\" is not two 8-digit hex words", nim_strip(raw)));
        }
        let (Some(l), Some(r)) = (hex_word(&t[0..8]), hex_word(&t[8..16])) else {
            return Err(format!("\"{}\" is not hex", nim_strip(raw)));
        };
        lines.push((l, r));
    }
    if lines.is_empty() {
        return Err("no codes".to_string());
    }
    Ok(lines)
}

pub fn check_ar(lines: &[(u32, u32)]) -> Result<(), String> {
    let mut i = 0;
    while i < lines.len() {
        let (l, r) = lines[i];
        i += 1;
        match l >> 28 {
            0xC => match (l >> 24) & 0xF {
                0 | 5 | 6 => {}
                4 => return Err("C4 (the code's own address) is not supported".to_string()),
                _ => return Err(format!("unknown code type {:02X}", l >> 24)),
            },
            0xD => {
                if ((l >> 24) & 0xF) > 0xC {
                    return Err(format!("unknown code type {:02X}", l >> 24));
                }
            }
            0xE => {
                let extra = r.div_ceil(8) as usize;
                if r > STEP_LIMIT as u32 || i + extra > lines.len() {
                    return Err(format!("the E code's {} bytes need {} lines after it", r, extra));
                }
                i += extra;
            }
            _ => {}
        }
    }
    Ok(())
}

/// 5-bit code number
#[inline]
pub fn cb_code(l: u32) -> u32 {
    l >> 27
}

#[inline]
pub fn cb_addr(l: u32) -> u32 {
    l & 0x07FF_FFFFu32
}

pub fn check_cb(lines: &[(u32, u32)]) -> Result<(), String> {
    let mut i = 1; // line 0 is the header
    while i < lines.len() {
        let (l, _) = lines[i];
        i += 1;
        match cb_code(l) {
            0x00 | 0x02 | 0x04 | 0x06 | 0x07 | 0x0E | 0x1A => {}
            0x08 | 0x0A | 0x0C => {
                if i >= lines.len() {
                    return Err(format!("code {:02X} needs its second line", l >> 24));
                }
                i += 1;
            }
            0x14 | 0x15 | 0x1E | 0x1F => return Err("hook codes (A0, A8, F0, F8) are not supported".to_string()),
            _ if l == 0xBEEF_C0DEu32 => return Err("BEEFC0DE (new encryption keys) is not supported".to_string()),
            _ => return Err(format!("unknown code type {:02X}", l >> 24)),
        }
    }
    Ok(())
}

impl DsCheats {
    /// Fill `c.lines`, `c.kind` and `c.error` from `c.codes`.
    pub fn parse(&self, c: &mut DsCheat) {
        c.kind = DsCheatKind::ActionReplay;
        c.counter = 0;
        c.lines = Vec::new();
        let checked = parse_lines(&c.codes).and_then(|lines| {
            let (l0, r0) = lines[0];
            let game = r0 == self.gamecode.swap_bytes() || r0 == self.gamecode;
            if (l0 >> 16) == 0x8000 {
                c.kind = DsCheatKind::CodeBreaker;
                if self.gamecode != 0 && !game {
                    return Err(format!("a CodeBreaker list for another game (its header names {:08X})", r0));
                }
                check_cb(&lines)?;
            } else if (l0 >> 16) == 0 && game && self.gamecode != 0 {
                return Err(format!("encrypted CodeBreaker codes are not supported (header 0000{:04X})", l0 & 0xFFFF));
            } else {
                check_ar(&lines)?;
            }
            Ok(lines)
        });
        match checked {
            Ok(lines) => {
                c.lines = lines;
                c.error = String::new();
            }
            Err(e) => c.error = e,
        }
    }

    fn finish(&mut self, mut c: DsCheat) {
        c.codes = nim_strip(&c.codes).to_string();
        self.parse(&mut c);
        self.cheats.push(c);
    }

    /// Replace the list from `.cht` text: `[x] name` (x: on) then its lines.
    pub fn load(&mut self, text: &str) {
        self.cheats.clear();
        let mut cur: Option<DsCheat> = None;
        for raw in nim_split_lines(text) {
            let line = nim_strip(raw);
            let lb = line.as_bytes();
            if lb.is_empty() {
                continue;
            }
            if lb.len() >= 3 && lb[0] == b'[' && lb[2] == b']' {
                if let Some(c) = cur.take() {
                    self.finish(c);
                }
                cur = Some(DsCheat {
                    enabled: lb[1] == b'x' || lb[1] == b'X',
                    name: if lb.len() > 3 { nim_strip(&line[3..]).to_string() } else { String::new() },
                    ..DsCheat::default()
                });
            } else if let Some(c) = cur.as_mut() {
                if !c.codes.is_empty() {
                    c.codes.push('\n');
                }
                c.codes.push_str(line);
            }
        }
        if let Some(c) = cur {
            self.finish(c);
        }
    }

    /// "name: error" per refused cheat, one a line ("" when all parse).
    pub fn errors(&self) -> String {
        let mut result = String::new();
        for c in &self.cheats {
            if !c.error.is_empty() {
                if !result.is_empty() {
                    result.push('\n');
                }
                result.push_str(&format!("{}: {}", if !c.name.is_empty() { c.name.as_str() } else { "?" }, c.error));
            }
        }
        result
    }
}

// --- Running: Action Replay DS ----------------------------------------------

impl DsCheat {
    pub fn run_ar(&mut self, m: &mut dyn DsCheatMem) {
        let lines = &self.lines;
        let mut offset: u32 = 0;
        let mut datareg: u32 = 0;
        let mut exec = true; // every condition so far held
        let mut conds: Vec<bool> = Vec::new(); // exec before each open IF
        let mut loop_at: isize = -1; // the line after C0 (-1: no loop running)
        let mut loop_left: u32 = 0;
        let mut loop_exec = true;
        let mut loop_conds: Vec<bool> = Vec::new();
        let mut steps: isize = 0;
        let mut i: isize = 0;
        macro_rules! open_if {
            ($cond:expr) => {
                conds.push(exec);
                if exec {
                    exec = $cond;
                }
            };
        }
        while i < lines.len() as isize && steps < STEP_LIMIT {
            let (l, r) = lines[i as usize];
            i += 1;
            steps += 1;
            let a = l & 0x0FFF_FFFFu32;
            let ca = if a == 0 { offset } else { a }; // v1.54: a condition on address 0 reads [offset]
            match l >> 28 {
                0x0 => {
                    if exec {
                        m.write32(a + offset, r);
                    }
                }
                0x1 => {
                    if exec {
                        m.write16(a + offset, r & 0xFFFF);
                    }
                }
                0x2 => {
                    if exec {
                        m.write8(a + offset, r & 0xFF);
                    }
                }
                0x3 => {
                    open_if!(r > m.read32(ca));
                }
                0x4 => {
                    open_if!(r < m.read32(ca));
                }
                0x5 => {
                    open_if!(r == m.read32(ca));
                }
                0x6 => {
                    open_if!(r != m.read32(ca));
                }
                0x7..=0xA => {
                    let want = r & 0xFFFF;
                    let got = if exec { (!(r >> 16)) & m.read16(ca) & 0xFFFF } else { 0u32 };
                    match l >> 28 {
                        0x7 => {
                            open_if!(want > got);
                        }
                        0x8 => {
                            open_if!(want < got);
                        }
                        0x9 => {
                            open_if!(want == got);
                        }
                        _ => {
                            open_if!(want != got);
                        }
                    }
                }
                0xB => {
                    if exec {
                        offset = m.read32(a + offset);
                    }
                }
                0xC => match (l >> 24) & 0xF {
                    0 => {
                        // FOR: Y+1 passes; it keeps the condition flags for NEXT, and
                        // replaces any loop running
                        if exec {
                            loop_at = i;
                            loop_left = r;
                            loop_exec = exec;
                            loop_conds = conds.clone();
                        }
                    }
                    5 => {
                        self.counter += 1; // counted whether or not the list is running here
                        open_if!((self.counter & (r & 0xFFFF)) == (r >> 16));
                    }
                    6 if exec => {
                        m.write32(r, offset);
                    }
                    _ => {} // C4: refused at parse
                },
                0xD => match (l >> 24) & 0xF {
                    0 => {
                        if !conds.is_empty() {
                            exec = conds.pop().unwrap();
                        } else {
                            exec = true;
                        }
                    }
                    1 | 2 => {
                        if loop_at >= 0 && loop_left > 0 {
                            loop_left -= 1;
                            i = loop_at;
                        } else {
                            if loop_at >= 0 {
                                exec = loop_exec;
                                conds = loop_conds.clone();
                            }
                            loop_at = -1;
                            if ((l >> 24) & 0xF) == 2 {
                                offset = 0;
                                datareg = 0;
                                exec = true;
                                conds.clear();
                            }
                        }
                    }
                    3 => {
                        if exec {
                            offset = r;
                        }
                    }
                    4 => {
                        if exec {
                            datareg += r;
                        }
                    }
                    5 => {
                        if exec {
                            datareg = r;
                        }
                    }
                    6 => {
                        if exec {
                            m.write32(r + offset, datareg);
                            offset += 4;
                        }
                    }
                    7 => {
                        if exec {
                            m.write16(r + offset, datareg & 0xFFFF);
                            offset += 2;
                        }
                    }
                    8 => {
                        if exec {
                            m.write8(r + offset, datareg & 0xFF);
                            offset += 1;
                        }
                    }
                    9 => {
                        if exec {
                            datareg = m.read32(r + offset);
                        }
                    }
                    0xA => {
                        if exec {
                            datareg = m.read16(r + offset);
                        }
                    }
                    0xB => {
                        if exec {
                            datareg = m.read8(r + offset);
                        }
                    }
                    0xC if exec => {
                        offset += r;
                    }
                    _ => {}
                },
                0xE => {
                    // Y parameter bytes in the lines that follow, low byte of the left
                    // word first
                    let n = r as isize;
                    let extra = (n + 7) / 8;
                    if exec {
                        let dst = a + offset;
                        for k in 0..n {
                            let (pl, pr) = lines[(i + k / 8) as usize];
                            let w = if (k & 7) < 4 { pl } else { pr };
                            m.write8(dst + k as u32, (w >> ((k & 3) * 8)) & 0xFF);
                        }
                        steps += n / 4;
                    }
                    i += extra;
                }
                0xF if exec => {
                    let n = core::cmp::min(r, STEP_LIMIT as u32) as isize;
                    let mut k: isize = 0;
                    while k + 4 <= n {
                        let v = m.read32(offset + k as u32);
                        m.write32(a + k as u32, v);
                        k += 4;
                    }
                    while k < n {
                        let v = m.read8(offset + k as u32);
                        m.write8(a + k as u32, v);
                        k += 1;
                    }
                    steps += n / 4;
                }
                _ => {}
            }
        }
        let _ = (datareg, loop_exec, &loop_conds);
    }
}

// --- Running: CodeBreaker DS --------------------------------------------------

pub fn cb_cond(c: u32, mem: u32, imm: u32) -> bool {
    match c & 7 {
        0 => mem == imm,
        1 => mem != imm,
        2 => mem < imm,
        3 => mem > imm,
        4 => (mem & imm) == 0,
        5 => (mem & imm) != 0,
        6 => (mem & imm) == imm,
        _ => (mem & imm) != imm,
    }
}

impl DsCheat {
    pub fn run_cb(&self, m: &mut dyn DsCheatMem) {
        let lines = &self.lines;
        let mut steps: isize = 0;
        let mut i: isize = 1;
        while i < lines.len() as isize && steps < STEP_LIMIT {
            let (l, r) = lines[i as usize];
            i += 1;
            steps += 1;
            let a = cb_addr(l);
            match cb_code(l) {
                0x00 => m.write8(a, r & 0xFF),
                0x02 => m.write16(a, r & 0xFFFF),
                0x04 => m.write32(a, r),
                0x06 => {
                    if ((r >> 16) & 0xF) == 1 {
                        let v = (m.read16(a) + (r & 0xFFFF)) & 0xFFFF;
                        m.write16(a, v);
                    } else {
                        let v = (m.read8(a) + (r & 0xFF)) & 0xFF;
                        m.write8(a, v);
                    }
                }
                0x07 => {
                    let v = m.read32(a) + r;
                    m.write32(a, v);
                }
                0x0E => {
                    let half = ((r >> 16) & 0xF) == 1;
                    let v = if half { r & 0xFFFF } else { r & 0xFF };
                    let cur = if half { m.read16(a) } else { m.read8(a) };
                    let nv = match (r >> 20) & 0xF {
                        1 => cur & v,
                        2 => cur ^ v,
                        _ => cur | v,
                    };
                    if half {
                        m.write16(a, nv);
                    } else {
                        m.write8(a, nv);
                    }
                }
                0x08 => {
                    // fill: NUM items STEP units apart, the value growing by Z each
                    let (y, z) = lines[i as usize];
                    i += 1;
                    let size = r >> 28;
                    let num = ((r >> 16) & 0xFFF) as isize;
                    let step = r & 0xFFFF;
                    let unit = match size {
                        2 => 1u32,
                        1 => 2u32,
                        _ => 4u32,
                    };
                    for k in 0..num {
                        let at = a + k as u32 * step * unit;
                        let v = y + k as u32 * z;
                        match size {
                            2 => m.write8(at, v & 0xFF),
                            1 => m.write16(at, v & 0xFFFF),
                            _ => m.write32(at, v),
                        }
                    }
                    steps += num;
                }
                0x0A => {
                    let (z, _) = lines[i as usize];
                    i += 1;
                    let n = core::cmp::min(r, STEP_LIMIT as u32) as isize;
                    for k in 0..n {
                        let v = m.read8(a + k as u32);
                        m.write8(z + k as u32, v);
                    }
                    steps += n / 4;
                }
                0x0C => {
                    let (z, last) = lines[i as usize];
                    i += 1;
                    let at = m.read32(a) + z;
                    let size = last >> 28;
                    macro_rules! put {
                        () => {
                            match size {
                                0 => m.write8(at, r & 0xFF),
                                1 => m.write16(at, r & 0xFFFF),
                                _ => m.write32(at, r),
                            }
                        };
                    }
                    if ((last >> 24) & 0xF) == 1 {
                        let byte_cmp = ((last >> 16) & 0xF) == 1;
                        let mem = if byte_cmp { m.read8(at) } else { m.read16(at) };
                        let imm = if byte_cmp { last & 0xFF } else { last & 0xFFFF };
                        if cb_cond(last >> 20, mem, imm) {
                            put!();
                        } else {
                            i += (last >> 24) as isize; // GBATEK: skips NN lines when false
                        }
                    } else {
                        put!();
                    }
                }
                0x1A => {
                    let byte_cmp = ((r >> 16) & 0xF) == 1;
                    let mem = if byte_cmp { m.read8(a) } else { m.read16(a) };
                    let imm = if byte_cmp { r & 0xFF } else { r & 0xFFFF };
                    if !cb_cond(r >> 20, mem, imm) {
                        i += core::cmp::max(1, (r >> 24) as isize);
                    }
                }
                _ => {}
            }
        }
    }
}

impl DsCheats {
    /// Any cheat enabled and parsed.
    pub fn active(&self) -> bool {
        self.cheats.iter().any(|c| c.enabled && c.error.is_empty())
    }

    /// One frame of every enabled cheat, in list order.
    pub fn run(&mut self, m: &mut dyn DsCheatMem) {
        for c in self.cheats.iter_mut() {
            if !c.enabled || !c.error.is_empty() {
                continue;
            }
            match c.kind {
                DsCheatKind::ActionReplay => c.run_ar(m),
                DsCheatKind::CodeBreaker => c.run_cb(m),
            }
        }
    }
}
