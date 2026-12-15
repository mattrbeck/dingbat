//! Waitloop detection: a short backward loop that cannot change its own state
//! is judged at its branch, and tick then fast-forwards to the next event.
//! docs/dev/research_waitloop_tracer.md surveys the limits.

// Hot path: clippy's rewrites of these shapes cost GBA 2-2.7% more
// instructions retired (measured 2026-12-10), so they stay as tuned.
#![allow(clippy::assign_op_pattern, clippy::manual_range_contains)]

use super::*;

pub fn build_waitloop_lut() -> Vec<WLInstrKind> {
    let mut result = vec![WLInstrKind::LongBranchLink; 256];
    for idx in 0..256usize {
        result[idx] = if (idx & 0b11110000) == 0b11110000 {
            WLInstrKind::LongBranchLink
        } else if (idx & 0b11111000) == 0b11100000 {
            WLInstrKind::UnconditionalBranch
        } else if (idx & 0b11111111) == 0b11011111 {
            WLInstrKind::SoftwareInterrupt
        } else if (idx & 0b11110000) == 0b11010000 {
            WLInstrKind::ConditionalBranch
        } else if (idx & 0b11110000) == 0b11000000 {
            WLInstrKind::MultipleLoadStore
        } else if (idx & 0b11110110) == 0b10110100 {
            WLInstrKind::PushPopRegisters
        } else if (idx & 0b11111111) == 0b10110000 {
            WLInstrKind::AddOffsetToStackPointer
        } else if (idx & 0b11110000) == 0b10100000 {
            WLInstrKind::LoadAddress
        } else if (idx & 0b11110000) == 0b10010000 {
            WLInstrKind::SpRelativeLoadStore
        } else if (idx & 0b11110000) == 0b10000000 {
            WLInstrKind::LoadStoreHalfword
        } else if (idx & 0b11100000) == 0b01100000 {
            WLInstrKind::LoadStoreImmediateOffset
        } else if (idx & 0b11110010) == 0b01010010 {
            WLInstrKind::LoadStoreSignExtended
        } else if (idx & 0b11110010) == 0b01010000 {
            WLInstrKind::LoadStoreRegisterOffset
        } else if (idx & 0b11111000) == 0b01001000 {
            WLInstrKind::PcRelativeLoad
        } else if (idx & 0b11111100) == 0b01000100 {
            WLInstrKind::HighRegBranchExchange
        } else if (idx & 0b11111100) == 0b01000000 {
            WLInstrKind::AluOperations
        } else if (idx & 0b11100000) == 0b00100000 {
            WLInstrKind::MoveCompareAddSubtract
        } else if (idx & 0b11111000) == 0b00011000 {
            WLInstrKind::AddSubtract
        } else if (idx & 0b11100000) == 0b00000000 {
            WLInstrKind::MoveShiftedRegister
        } else {
            WLInstrKind::Unimplemented
        };
    }
    result
}

pub fn parse_wl_instr(kind: WLInstrKind, instr: u16) -> Option<WLParsed> {
    match kind {
        WLInstrKind::PcRelativeLoad => {
            let rd = bits_range(instr, 8, 10);
            Some(WLParsed { read_only: true, read_bits: 0, write_bits: 1u16 << rd })
        }
        WLInstrKind::ConditionalBranch => {
            Some(WLParsed { read_only: true, read_bits: 1u16 << 15, write_bits: 1u16 << 15 })
        }
        WLInstrKind::MultipleLoadStore => {
            let load = bit(instr, 11);
            let rb = bits_range(instr, 8, 10);
            let list = bits_range(instr, 0, 7);
            let mut read_b: u16 = 1u16 << rb;
            let mut write_b: u16 = 1u16 << rb;
            if load {
                if list == 0 {
                    write_b = write_b | (1u16 << 15);
                } else {
                    write_b = write_b | list;
                }
            } else {
                if list == 0 {
                    read_b = read_b | (1u16 << 15);
                } else {
                    read_b = read_b | list;
                }
            }
            Some(WLParsed { read_only: load, read_bits: read_b, write_bits: write_b })
        }
        WLInstrKind::LoadStoreHalfword => {
            let load = bit(instr, 11);
            let rb = bits_range(instr, 3, 5);
            let rd = bits_range(instr, 0, 2);
            let mut read_b: u16 = 1u16 << rb;
            if !load {
                read_b = read_b | (1u16 << rd);
            }
            let write_b: u16 = if load { 1u16 << rd } else { 0u16 };
            Some(WLParsed { read_only: load, read_bits: read_b, write_bits: write_b })
        }
        WLInstrKind::LoadStoreImmediateOffset => {
            let load = bit(instr, 11);
            let rb = bits_range(instr, 3, 5);
            let rd = bits_range(instr, 0, 2);
            let mut read_b: u16 = 1u16 << rb;
            if !load {
                read_b = read_b | (1u16 << rd);
            }
            let write_b: u16 = if load { 1u16 << rd } else { 0u16 };
            Some(WLParsed { read_only: load, read_bits: read_b, write_bits: write_b })
        }
        WLInstrKind::AluOperations => {
            let op = bits_range(instr, 6, 9);
            let rs = bits_range(instr, 3, 5);
            let rd = bits_range(instr, 0, 2);
            let write_b: u16 = if op == 0b1000 || op == 0b1010 || op == 0b1011 { 0u16 } else { 1u16 << rd };
            Some(WLParsed { read_only: true, read_bits: (1u16 << rs) | (1u16 << rd), write_bits: write_b })
        }
        WLInstrKind::MoveCompareAddSubtract => {
            let op = bits_range(instr, 11, 12);
            let rd = bits_range(instr, 8, 10);
            let read_b: u16 = if op == 0 { 0u16 } else { 1u16 << rd };
            let write_b: u16 = if op == 1 { 0u16 } else { 1u16 << rd };
            Some(WLParsed { read_only: true, read_bits: read_b, write_bits: write_b })
        }
        WLInstrKind::AddSubtract => {
            let imm_flag = bit(instr, 10);
            let imm_or_rn = bits_range(instr, 6, 8);
            let rs = bits_range(instr, 3, 5);
            let rd = bits_range(instr, 0, 2);
            let mut read_b: u16 = 1u16 << rs;
            if !imm_flag {
                read_b = read_b | (1u16 << imm_or_rn);
            }
            Some(WLParsed { read_only: true, read_bits: read_b, write_bits: 1u16 << rd })
        }
        WLInstrKind::MoveShiftedRegister => {
            let rs = bits_range(instr, 3, 5);
            let rd = bits_range(instr, 0, 2);
            Some(WLParsed { read_only: true, read_bits: 1u16 << rs, write_bits: 1u16 << rd })
        }
        WLInstrKind::LoadStoreRegisterOffset | WLInstrKind::LoadStoreSignExtended => {
            // Register-offset loads count as reads (Oshare Princess 3's `ldrsh`);
            // the stores do not
            let load = if kind == WLInstrKind::LoadStoreRegisterOffset {
                bit(instr, 11)
            } else {
                bit(instr, 10) || bit(instr, 11)
            };
            let ro = bits_range(instr, 6, 8);
            let rb = bits_range(instr, 3, 5);
            let rd = bits_range(instr, 0, 2);
            if load {
                Some(WLParsed { read_only: true, read_bits: (1u16 << ro) | (1u16 << rb), write_bits: 1u16 << rd })
            } else {
                Some(WLParsed {
                    read_only: false,
                    read_bits: (1u16 << ro) | (1u16 << rb) | (1u16 << rd),
                    write_bits: 0u16,
                })
            }
        }
        WLInstrKind::SpRelativeLoadStore => {
            let rd = bits_range(instr, 8, 10);
            if bit(instr, 11) {
                Some(WLParsed { read_only: true, read_bits: 1u16 << 13, write_bits: 1u16 << rd })
            } else {
                Some(WLParsed { read_only: false, read_bits: (1u16 << 13) | (1u16 << rd), write_bits: 0u16 })
            }
        }
        WLInstrKind::HighRegBranchExchange => {
            // ADD / CMP / MOV with a high register (Crash Nitro Kart's VCOUNT
            // poll); BX / BLX leave the analysis
            let op = bits_range(instr, 8, 9);
            let rd = bits_range(instr, 0, 2) | (bits_range(instr, 7, 7) << 3);
            let rs = bits_range(instr, 3, 6);
            if op == 3 || rd == 15 {
                return None;
            }
            // `mov r8, r8` is the Thumb NOP (Horse & Pony: Let's Ride 2)
            if op == 2 && rd == rs {
                return Some(WLParsed { read_only: true, read_bits: 0u16, write_bits: 0u16 });
            }
            // r15 as an operand is this instruction's address + 4: loop-invariant
            let rs_b: u16 = if rs == 15 { 0u16 } else { 1u16 << rs };
            match op {
                0 => Some(WLParsed { read_only: true, read_bits: rs_b | (1u16 << rd), write_bits: 1u16 << rd }),
                1 => Some(WLParsed { read_only: true, read_bits: rs_b | (1u16 << rd), write_bits: 0u16 }),
                _ => Some(WLParsed { read_only: true, read_bits: rs_b, write_bits: 1u16 << rd }),
            }
        }
        _ => None,
    }
}

pub const WL_NO_LOAD: u32 = 0xFFFFFFFFu32;

#[inline(always)]
pub const fn kind_bit(k: EventType) -> u64 {
    1u64 << k.ord()
}

/// Events that change neither memory, a cartridge's storage or clock, nor a
/// CPU register.
pub const WL_MEMORY_QUIET_KINDS: u64 = kind_bit(EventType::ApuSample)
    | kind_bit(EventType::ApuFrameSeq)
    | kind_bit(EventType::PpuStartLine)
    | kind_bit(EventType::PpuStartHBlank)
    | kind_bit(EventType::PpuSetHBlankFlag)
    | kind_bit(EventType::PpuEndHBlank)
    | kind_bit(EventType::Timer0)
    | kind_bit(EventType::Timer1)
    | kind_bit(EventType::Timer2)
    | kind_bit(EventType::Timer3)
    | kind_bit(EventType::Interrupts)
    | kind_bit(EventType::IrqWindowOpen)
    | kind_bit(EventType::IrqWindowClose)
    | kind_bit(EventType::FifoWindow)
    | kind_bit(EventType::HdmaRequest)
    | kind_bit(EventType::VdmaRequest)
    | kind_bit(EventType::FifoARequest)
    | kind_bit(EventType::FifoBRequest)
    | kind_bit(EventType::Dma);

/// A loop's verdict, from the scan or the verdict cache.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum WlVerdict {
    /// a waitloop by the scan
    #[default]
    Accept,
    /// not by the scan, but it might be by what it does (dyn_loop)
    Dyn,
    /// carries a register from one iteration to the next: never
    Never,
}

impl Gba {
    /// Whether the Thumb body [start_addr, end_addr) reads only and carries no
    /// register between iterations (WlVerdict::Accept); else WlVerdict::Never or WlVerdict::Dyn.
    pub fn scan_thumb_loop(&mut self, start_addr: u32, end_addr: u32, first_load: &mut u32) -> WlVerdict {
        let mut written_bits: u16 = 0;
        let mut never_write: u16 = 0;
        let mut flags_set = false;
        let mut stores = false; // stores something: WlVerdict::Dyn at best
        let mut cur_addr = start_addr;
        while cur_addr < end_addr {
            let instr = self.read_half_internal(cur_addr) as u16;
            let kind = self.cpu.waitloop_instr_lut[(instr >> 8) as usize];
            if kind == WLInstrKind::ConditionalBranch {
                // A second way out (Salt Lake 2002 polls two flags), on flags
                // this iteration set
                let target = cur_addr + 4 + (((instr & 0xFF) as u8 as i8 as i32) * 2) as u32;
                if !flags_set || (target >= start_addr && target <= end_addr) || bits_range(instr, 8, 11) >= 0xE {
                    return WlVerdict::Dyn;
                }
                cur_addr += 2;
                continue;
            }
            if matches!(
                kind,
                WLInstrKind::MoveShiftedRegister
                    | WLInstrKind::AddSubtract
                    | WLInstrKind::MoveCompareAddSubtract
                    | WLInstrKind::AluOperations
            ) || (kind == WLInstrKind::HighRegBranchExchange && bits_range(instr, 8, 9) == 1)
            {
                flags_set = true;
            }
            let parsed = parse_wl_instr(kind, instr);
            // Something the scan cannot follow (a call, bx, push/pop)
            if parsed.is_none() {
                return WlVerdict::Dyn;
            }
            let p = parsed.unwrap();
            if !p.read_only {
                stores = true;
            }
            if *first_load == WL_NO_LOAD
                && matches!(
                    kind,
                    WLInstrKind::MultipleLoadStore
                        | WLInstrKind::LoadStoreHalfword
                        | WLInstrKind::LoadStoreImmediateOffset
                        | WLInstrKind::LoadStoreRegisterOffset
                        | WLInstrKind::LoadStoreSignExtended
                )
            {
                *first_load = cur_addr;
            }
            never_write = never_write | (p.read_bits & !written_bits);
            // Fold in this instruction's writes before checking (subs r2, #1)
            written_bits = written_bits | p.write_bits;
            if (written_bits & never_write) > 0 {
                return WlVerdict::Never;
            }
            if (p.write_bits & (1u16 << 15)) > 0 {
                return WlVerdict::Never;
            }
            cur_addr += 2;
        }
        if stores { WlVerdict::Dyn } else { WlVerdict::Accept }
    }

    /// The ARM counterpart of scan_thumb_loop (Digimon Battle Spirit's
    /// `ldrb r9, [r8]; cmp r9, #0; beq`).
    pub fn scan_arm_loop(&mut self, start_addr: u32, end_addr: u32, first_load: &mut u32) -> WlVerdict {
        let mut written_bits: u16 = 0;
        let mut never_write: u16 = 0;
        let mut flags_set = false;
        let mut stores = false;
        let mut cur_addr = start_addr;
        #[inline(always)]
        fn reg_bit(r: u32) -> u16 {
            if r == 15 { 0u16 } else { 1u16 << r }
        }
        while cur_addr < end_addr {
            let i = self.read_word_internal(cur_addr);
            if (i & 0x0F000000u32) == 0x0A000000u32 && (i >> 28) < 0xEu32 {
                // B<cond> out of the loop, on flags this iteration set
                let target = (cur_addr as isize + 8 + ((((bits_range(i, 0, 23) << 8) as i32) >> 6) as isize)) as u32;
                if !flags_set || (target >= start_addr && target <= end_addr) {
                    return WlVerdict::Dyn;
                }
                cur_addr += 4;
                continue;
            }
            if (i >> 28) != 0xEu32 {
                return WlVerdict::Dyn;
            }
            let rd = bits_range(i, 12, 15);
            let rn = bits_range(i, 16, 19);
            let mut reads: u16 = 0;
            let mut writes: u16 = 0;
            if (i & 0x0C000000u32) == 0u32 {
                if (i & 0x0FC000F0u32) == 0x00000090u32 {
                    // MUL / MLA (rd is bits 16-19 here)
                    let mrd = bits_range(i, 16, 19);
                    if mrd == 15 {
                        return WlVerdict::Dyn;
                    }
                    reads = reg_bit(bits_range(i, 0, 3)) | reg_bit(bits_range(i, 8, 11));
                    if bit(i, 21) {
                        reads = reads | reg_bit(bits_range(i, 12, 15));
                    }
                    writes = 1u16 << mrd;
                    if bit(i, 20) {
                        flags_set = true;
                    }
                } else if (i & 0x0E000090u32) == 0x00000090u32 {
                    // Halfword and signed transfers (long multiplies and swaps: DYN)
                    if (i & 0x60u32) == 0 {
                        return WlVerdict::Dyn;
                    }
                    let load = bit(i, 20);
                    if rd == 15 && load {
                        return WlVerdict::Dyn;
                    }
                    reads = reg_bit(rn);
                    if !bit(i, 22) {
                        reads = reads | reg_bit(bits_range(i, 0, 3));
                    }
                    if load {
                        writes = 1u16 << rd;
                    } else {
                        reads = reads | reg_bit(rd);
                        stores = true;
                    }
                    if !bit(i, 24) || bit(i, 21) {
                        if rn == 15 {
                            return WlVerdict::Dyn;
                        }
                        writes = writes | (1u16 << rn);
                    }
                    if load && *first_load == WL_NO_LOAD {
                        *first_load = cur_addr;
                    }
                } else {
                    let op = bits_range(i, 21, 24);
                    let s = bit(i, 20);
                    let test = op >= 8 && op <= 11;
                    if test && !s {
                        return WlVerdict::Dyn; // MRS / MSR / BX
                    }
                    if rd == 15 && !test {
                        return WlVerdict::Dyn;
                    }
                    if [5u32, 6, 7].contains(&op) && !flags_set {
                        return WlVerdict::Dyn; // ADC SBC RSC
                    }
                    if !(op == 13 || op == 15) {
                        reads = reg_bit(rn);
                    }
                    if !bit(i, 25) {
                        let rm = bits_range(i, 0, 3);
                        if bit(i, 4) {
                            if bit(i, 7) || rm == 15 {
                                return WlVerdict::Dyn;
                            }
                            reads = reads | reg_bit(rm) | reg_bit(bits_range(i, 8, 11));
                        } else {
                            reads = reads | reg_bit(rm);
                            // RRX reads the carry
                            if bits_range(i, 5, 6) == 3 && bits_range(i, 7, 11) == 0 && !flags_set {
                                return WlVerdict::Dyn;
                            }
                        }
                    }
                    if !test {
                        writes = 1u16 << rd;
                    }
                    if s {
                        flags_set = true;
                    }
                }
            } else if (i & 0x0C000000u32) == 0x04000000u32 {
                // LDR / LDRB / STR / STRB
                let load = bit(i, 20);
                if rd == 15 && load {
                    return WlVerdict::Dyn;
                }
                reads = reg_bit(rn);
                if bit(i, 25) {
                    if bit(i, 4) {
                        return WlVerdict::Dyn;
                    }
                    reads = reads | reg_bit(bits_range(i, 0, 3));
                }
                if load {
                    writes = 1u16 << rd;
                } else {
                    reads = reads | reg_bit(rd);
                    stores = true;
                }
                if !bit(i, 24) || bit(i, 21) {
                    if rn == 15 {
                        return WlVerdict::Dyn;
                    }
                    writes = writes | (1u16 << rn);
                }
                if load && *first_load == WL_NO_LOAD {
                    *first_load = cur_addr;
                }
            } else if (i & 0x0E000000u32) == 0x08000000u32 {
                // LDM / STM
                let list = (i & 0xFFFFu32) as u16;
                if bit(i, 22) || rn == 15 {
                    return WlVerdict::Dyn;
                }
                reads = reg_bit(rn);
                if bit(i, 20) {
                    if (list & 0x8000u16) != 0 {
                        return WlVerdict::Dyn;
                    }
                    writes = list;
                } else {
                    reads = reads | (list & 0x7FFFu16);
                    stores = true;
                }
                if bit(i, 21) {
                    writes = writes | (1u16 << rn);
                }
            } else {
                return WlVerdict::Dyn;
            }
            never_write = never_write | (reads & !written_bits);
            written_bits = written_bits | writes;
            if (written_bits & never_write) > 0 {
                return WlVerdict::Never;
            }
            cur_addr += 4;
        }
        if stores { WlVerdict::Dyn } else { WlVerdict::Accept }
    }
}

/// A loop's identity in the verdict caches: its start, bit 0 for ARM, and
/// its length in bits 28-31 (15 = longer than the scan accepts; addresses
/// there are open bus, never judged). Two loops can share a start (Rockman
/// Zero 4).
#[inline]
pub fn wl_key<const ARM: bool>(start_addr: u32, end_addr: u32) -> u32 {
    if ARM {
        let n = (end_addr - start_addr) >> 2;
        start_addr | 1 | ((if n > 8 { 15u32 } else { n }) << 28)
    } else {
        let n = (end_addr - start_addr - 2) >> 1;
        start_addr | ((if n > 14 { 15u32 } else { n }) << 28)
    }
}

impl Gba {
    /// The branch sites skip analyze_loop for the last four loops judged never.
    #[inline]
    pub fn note_never(&mut self, key: u32) {
        let cpu = &mut self.cpu;
        if key != cpu.never_keys[0] && key != cpu.never_keys[1] && key != cpu.never_keys[2] && key != cpu.never_keys[3]
        {
            cpu.never_keys[3] = cpu.never_keys[2];
            cpu.never_keys[2] = cpu.never_keys[1];
            cpu.never_keys[1] = cpu.never_keys[0];
            cpu.never_keys[0] = key;
        }
    }

    /// Whether a taken backward branch is worth analyze_loop's time.
    #[inline]
    pub fn loop_worth<const ARM: bool>(&self, start_addr: u32, end_addr: u32) -> bool {
        let key = wl_key::<{ ARM }>(start_addr, end_addr);
        let cpu = &self.cpu;
        key != cpu.never_keys[0] && key != cpu.never_keys[1] && key != cpu.never_keys[2] && key != cpu.never_keys[3]
    }

    /// The work-RAM bytes of [start_addr, end_addr) in one piece, or None.
    /// Nim returns a pointer into the RAM; here the slice of those bytes.
    /// Takes `&Gba` so the slice can be compared with `gba.cpu.wlt`.
    pub fn ram_body_ptr(&self, start_addr: u32, end_addr: u32) -> Option<&[u8]> {
        let bus = &self.bus;
        let n = end_addr - start_addr;
        match start_addr >> 24 {
            2 => {
                let o = start_addr & bus.ew_mask;
                if o + n - 1 <= bus.ew_mask { Some(&bus.ew_buf()[o as usize..(o + n) as usize]) } else { None }
            }
            3 => {
                let o = start_addr & 0x7FFFu32;
                if o + n <= 0x8000u32 { Some(&bus.wram_chip[o as usize..(o + n) as usize]) } else { None }
            }
            _ => None,
        }
    }

    /// Whether RAM code judged a waitloop is still byte for byte what was judged.
    pub fn ram_body_same(&mut self, slot: usize, start_addr: u32, end_addr: u32) -> bool {
        let n = (end_addr - start_addr) as usize;
        if let Some(p) = self.ram_body_ptr(start_addr, end_addr) {
            return p[..n] == self.cpu.wlt.verdict_body[slot][..n];
        }
        for i in 0..n {
            if self.read_byte_internal(start_addr + i as u32) != self.cpu.wlt.verdict_body[slot][i] {
                return false;
            }
        }
        true
    }

    pub fn judge_loop<const ARM: bool>(&mut self, start_addr: u32, end_addr: u32) {
        // Analyze only when the same backward-branch target arrives twice in a row
        let key = wl_key::<{ ARM }>(start_addr, end_addr);
        if key != self.cpu.branch_dest {
            // The last two distinct targets both count as "again"
            let again = key == self.cpu.branch_dest2;
            self.cpu.branch_dest2 = self.cpu.branch_dest;
            self.cpu.branch_dest = key;
            if !again {
                self.cpu.wl_volatile_at = 0;
                return;
            }
        }
        // Just read something volatile: the next WL_VOLATILE_REST iterations
        // are not judged
        if key == self.cpu.wl_volatile_at {
            self.cpu.wl_volatile_rest -= 1;
            if self.cpu.wl_volatile_rest > 0 {
                return;
            }
            self.cpu.wl_volatile_at = 0;
        }
        if !(start_addr < end_addr && (end_addr - start_addr) <= DYN_BODY_MAX as u32) {
            return;
        }
        let scan_len = if ARM { WL_ARM_BODY_MAX } else { WL_BODY_MAX };
        // Cache a waitloop verdict only for ROM addresses (RAM code can be
        // overwritten); a rejection anywhere
        let cacheable = self.cpu.cache_waitloop_results && (0x8u32..=0xDu32).contains(&bits_range(start_addr, 24, 27));
        if cacheable && key == self.cpu.last_waitloop {
            // The loop running now, most likely: before any lookup
            self.cpu.entered_waitloop = true;
            return;
        }
        let vslot = ((key ^ (key >> 13)) & (WL_VERDICT_SLOTS - 1) as u32) as usize;
        if self.cpu.cache_waitloop_results {
            if key == self.cpu.last_non_waitloop {
                self.note_never(key);
                return;
            }
            if key == self.cpu.last_dyn_loop {
                self.cpu.wl_dyn = true;
                return;
            }
            // Direct-mapped memory of the sets below (0 empty)
            if self.cpu.wlt.verdict_key[vslot] == key {
                if self.cpu.wlt.verdict[vslot] == WlVerdict::Accept {
                    // (RAM code under MEMCNT's swap is not judged at all: below)
                    if (self.bus.sync_bits & SB_SWAP) == 0 && self.ram_body_same(vslot, start_addr, end_addr) {
                        self.cpu.last_waitloop_first_load = self.cpu.wlt.verdict_load[vslot];
                        self.cpu.entered_waitloop = true;
                        return;
                    }
                } else if self.cpu.wlt.verdict[vslot] == WlVerdict::Never {
                    self.cpu.last_non_waitloop = key;
                    self.note_never(key);
                } else {
                    self.cpu.last_dyn_loop = key;
                    self.cpu.wl_dyn = true;
                }
                return;
            }
            if self.cpu.identified_non_waitloops.contains(&key) {
                self.cpu.last_non_waitloop = key;
                self.note_never(key);
                self.cpu.wlt.verdict_key[vslot] = key;
                self.cpu.wlt.verdict[vslot] = WlVerdict::Never;
                return;
            }
            if self.cpu.identified_dyn_loops.contains(&key) {
                self.cpu.last_dyn_loop = key;
                self.cpu.wl_dyn = true;
                self.cpu.wlt.verdict_key[vslot] = key;
                self.cpu.wlt.verdict[vslot] = WlVerdict::Dyn;
                return;
            }
        }
        if cacheable {
            if key == self.cpu.last_waitloop {
                self.cpu.entered_waitloop = true;
                return;
            }
            if self.cpu.identified_waitloops.contains(&key) {
                self.cpu.last_waitloop = key;
                self.cpu.last_waitloop_first_load = *self.cpu.waitloop_first_load.get(&key).unwrap_or(&WL_NO_LOAD);
                self.cpu.entered_waitloop = true;
                return;
            }
        }
        // RAM code under MEMCNT's swap: the loop's own reads below are unswapped
        if !cacheable && start_addr < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            return;
        }
        let mut first_load = WL_NO_LOAD;
        let mut verdict = if ARM {
            self.scan_arm_loop(start_addr, end_addr, &mut first_load)
        } else {
            self.scan_thumb_loop(start_addr, end_addr, &mut first_load)
        };
        if verdict == WlVerdict::Accept
            && ((end_addr - start_addr) > scan_len as u32 || (!ARM && end_addr - start_addr < 2))
        {
            verdict = WlVerdict::Dyn;
        }
        if verdict == WlVerdict::Never {
            if self.cpu.cache_waitloop_results {
                self.cpu.identified_non_waitloops.insert(key);
                self.cpu.last_non_waitloop = key;
                self.note_never(key);
                self.cpu.wlt.verdict_key[vslot] = key;
                self.cpu.wlt.verdict[vslot] = WlVerdict::Never;
            }
            return;
        }
        if verdict == WlVerdict::Dyn {
            if self.cpu.cache_waitloop_results {
                self.cpu.identified_dyn_loops.insert(key);
                self.cpu.last_dyn_loop = key;
                self.cpu.wlt.verdict_key[vslot] = key;
                self.cpu.wlt.verdict[vslot] = WlVerdict::Dyn;
            }
            self.cpu.wl_dyn = true;
            return;
        }
        if cacheable {
            self.cpu.identified_waitloops.insert(key);
            self.cpu.waitloop_first_load.insert(key, first_load);
            self.cpu.last_waitloop = key;
        } else if self.cpu.cache_waitloop_results {
            self.cpu.wlt.verdict_key[vslot] = key;
            self.cpu.wlt.verdict[vslot] = WlVerdict::Accept;
            self.cpu.wlt.verdict_load[vslot] = first_load;
            for i in 0u32..(end_addr - start_addr) {
                let b = self.read_byte_internal(start_addr + i);
                self.cpu.wlt.verdict_body[vslot][i as usize] = b;
            }
            // (read the same way ram_body_same compares: the bytes as stored)
        }
        self.cpu.last_waitloop_first_load = first_load;
        self.cpu.entered_waitloop = true;
    }
}

// The dynamic check, for loops the scan cannot follow: an iteration that
// began with the previous one's registers and CPSR, changed no memory, took
// no SWI or interrupt, saw no DMA, read nothing volatile, and read no IO an
// event since could have changed, is that iteration again.
pub const PPU_STATUS_CHANGERS: u64 =
    (1u64 << EventType::PpuSetHBlankFlag.ord()) | (1u64 << EventType::PpuEndHBlank.ord());

impl Gba {
    pub fn dyn_arm(&mut self, key: u32, t: i64) {
        self.cpu.dyn_key = key;
        self.cpu.dyn_time = t;
        self.bus.dyn_deadline = t + DYN_FIRST as i64;
        for i in 0..15 {
            self.cpu.dyn_regs[i] = self.cpu.r[i];
        }
        self.cpu.dyn_regs[15] = self.cpu.cpsr.0;
        self.cpu.dyn_mark_changes = self.bus.dyn_changes;
        self.cpu.dyn_mark_swi = self.cpu.swi_count;
        self.cpu.dyn_mark_irq = self.cpu.irq_count;
        self.cpu.dyn_mark_dma = self.dma_bursts;
        self.cpu.dyn_mark_dispatch = self.dispatch_count;
        self.bus.dyn_io = 0;
        self.bus.dyn_vol = false;
        self.bus.dyn_cont = false;
        self.dyn_kinds = 0;
        self.bus.track_changes = true;
    }

    pub fn dyn_loop(&mut self, start_addr: u32, end_addr: u32, arm: bool) {
        if !self.cpu.attempt_waitloop_detection || start_addr >= end_addr || end_addr - start_addr > DYN_BODY_MAX as u32
        {
            return;
        }
        if start_addr >= 0x10000000u32
            || (start_addr >= 0x08000000u32 && (start_addr & 0x01FFFFFFu32) >= self.bus.rom_len)
        {
            return;
        }
        let key = start_addr | 1u32 | (if arm { 0xF0000000u32 } else { 0xE0000000u32 });
        let slot = ((key ^ (key >> 11)) & (DYN_REST_SLOTS - 1) as u32) as usize;
        if self.cpu.wlt.rest_key[slot] == key && self.cpu.wlt.rest[slot] > 0 {
            self.cpu.wlt.rest[slot] -= 1;
            return;
        }
        let t = self.scheduler.cycles as i64 + self.bus.cycles as i64;
        let live = self.cpu.dyn_key != 0 && t >= self.cpu.dyn_time && t <= self.bus.dyn_deadline;
        if self.cpu.dyn_key != key {
            // Another loop armed and still coming round: leave it
            if live {
                return;
            }
            self.dyn_arm(key, t);
            // Let waitloop_skip record where this iteration ends
            self.cpu.wl_addr = key;
            self.cpu.wl_time = t;
            self.cpu.wl_period = -1;
            self.cpu.wl_skip_ok = false;
            self.cpu.entered_waitloop = true;
            return;
        }
        let mut same = live
            && self.bus.dyn_changes == self.cpu.dyn_mark_changes
            && self.cpu.swi_count == self.cpu.dyn_mark_swi
            && self.cpu.irq_count == self.cpu.dyn_mark_irq
            && self.dma_bursts == self.cpu.dyn_mark_dma
            && !self.bus.dyn_vol
            && self.cpu.cpsr.0 == self.cpu.dyn_regs[15];
        if same {
            for i in 0..15 {
                if self.cpu.r[i] != self.cpu.dyn_regs[i] {
                    same = false;
                    break;
                }
            }
        }
        let io = self.bus.dyn_io;
        if same && (io & IO_OTHER) != 0 && self.dispatch_count != self.cpu.dyn_mark_dispatch {
            same = false;
        }
        if same && (io & IO_PPU_STATUS) != 0 && (self.dyn_kinds & PPU_STATUS_CHANGERS) != 0 {
            same = false;
        }
        if same && (self.dyn_kinds & !WL_MEMORY_QUIET_KINDS) != 0 {
            same = false;
        }
        if !same {
            self.cpu.wlt.rest_key[slot] = key;
            self.cpu.wlt.rest[slot] = DYN_REST as i32;
            self.cpu.dyn_key = 0;
            self.bus.track_changes = false;
            return;
        }
        // This iteration was the last one again
        let period = t - self.cpu.dyn_time;
        self.cpu.wl_addr = key;
        self.cpu.wl_time = t;
        self.cpu.wl_period = period;
        self.cpu.wl_dispatch_mark = self.dispatch_count;
        self.cpu.wl_reads_io = io;
        self.cpu.wl_contended = self.bus.dyn_cont;
        self.cpu.wl_quiet = io == 0 && !self.cpu.irq_line();
        if WL_QUIET_EVENTS {
            self.wl_unsafe = false;
        }
        // An interrupt recognised during the branch is taken at the next
        // instruction, not iterations later (Franklin the Turtle (E)).
        self.cpu.wl_skip_ok = !self.cpu.irq_line();
        self.cpu.entered_waitloop = true;
        self.dyn_arm(key, t);
        // Back within twice the period, or it has left the loop
        self.bus.dyn_deadline = t + 2 * period + 64;
    }

    /// At a taken backward branch at end_addr to start_addr, in either state
    /// (thumb_conditional_branch, arm_branch).
    ///
    /// A skip must leave the game exactly where running the loop would have:
    /// the same instruction at the same cycle, every event dispatched at its
    /// own cycle. So tick advances only whole iterations of the measured
    /// period, stops short of the next event, and runs the iteration that
    /// crosses it for real. That holds only when the loop has run two
    /// consecutive iterations of equal period (a DMA stall or a prefetch
    /// warm-up changes it), no event ran between the loop reading its state
    /// and taking the branch, and it read nothing that changes with time but
    /// not with an event. A verdict that fails any of these runs the next
    /// iteration at real speed.
    pub fn analyze_loop<const ARM: bool>(&mut self, start_addr: u32, end_addr: u32) {
        if !self.cpu.attempt_waitloop_detection {
            return;
        }
        // Code outside real memory is open bus: never judged (a bad dump of
        // Guilty Gear X "waits" there)
        if start_addr >= 0x10000000u32
            || (start_addr >= 0x08000000u32 && (start_addr & 0x01FFFFFFu32) >= self.bus.rom_len)
        {
            return;
        }
        self.cpu.wl_dyn = false;
        self.judge_loop::<{ ARM }>(start_addr, end_addr);
        if !self.cpu.entered_waitloop {
            if self.cpu.wl_dyn {
                self.dyn_loop(start_addr, end_addr, ARM);
            }
            return;
        }
        let key = wl_key::<{ ARM }>(start_addr, end_addr);
        let lead: u32 = if ARM { 8u32 } else { 4u32 }; // r15's lead on the instruction
        // Consecutive verdicts on one loop are consecutive iterations
        let t = self.scheduler.cycles as i64 + self.bus.cycles as i64; // bus_now
        let same = key == self.cpu.wl_addr;
        let period = if same { t - self.cpu.wl_time } else { -1i64 };
        let stable = same && period > 0 && period == self.cpu.wl_period;
        self.cpu.wl_addr = key;
        self.cpu.wl_time = t;
        self.cpu.wl_period = period;
        let dispatched = self.dispatch_count != self.cpu.wl_dispatch_mark;
        self.cpu.wl_dispatch_mark = self.dispatch_count;
        let volatile = self.bus.volatile_read;
        self.bus.volatile_read = false;
        let no_dma = self.dma_bursts == self.cpu.wl_verdict_dma && (self.verdict_kinds & !WL_MEMORY_QUIET_KINDS) == 0;
        self.cpu.wl_verdict_dma = self.dma_bursts;
        self.verdict_kinds = 0;
        self.cpu.wl_reads_io = self.bus.io_read;
        self.bus.io_read = 0;
        self.cpu.wl_contended = self.bus.contended_access;
        self.bus.contended_access = false;
        let mut fresh = true;
        if dispatched {
            // Events that ran at PCs start+4 .. first_load+4 all preceded the
            // first read
            let last = if self.cpu.last_waitloop_first_load == WL_NO_LOAD {
                end_addr
            } else {
                self.cpu.last_waitloop_first_load
            };
            let pc = self.last_dispatch_pc;
            fresh = pc >= start_addr + lead && pc <= last + lead;
            if WL_QUIET_EVENTS {
                // One that ran after the read is harmless if it could not have
                // changed what was read (FireRed's WaitForVBlank polls an IWRAM flag)
                if !fresh && !self.wl_unsafe && !self.cpu.irq_line() {
                    fresh = true;
                }
            }
            // Nor can any event but a DMA have changed what a loop that read no
            // IO read: the PPU, the timers and the interrupt controller write
            // no memory (Tekken Advance: a masked H-blank interrupt every line)
            if !fresh && self.cpu.wl_reads_io == 0 && no_dma && !self.cpu.irq_line() {
                fresh = true;
            }
        }
        if WL_QUIET_EVENTS {
            // For events the branch's own refill dispatches after this
            self.cpu.wl_quiet = (!self.wl_unsafe || self.cpu.wl_reads_io == 0) && !self.cpu.irq_line();
            self.wl_unsafe = false;
        }
        if volatile {
            // Never skipped, nor judged again until the program branches elsewhere
            self.cpu.entered_waitloop = false;
            self.cpu.wl_bound_addr = 0;
            // Only when the read is the loop's own (r15 inside it)
            if self.bus.volatile_pc - start_addr <= end_addr - start_addr + lead {
                self.cpu.wl_volatile_at = key;
                self.cpu.wl_volatile_rest = WL_VOLATILE_REST as i32;
            }
            return;
        }
        // A judged iteration always reaches waitloop_skip, which records where
        // it ends whether or not it skips
        self.cpu.wl_skip_ok = stable && fresh;
    }
}
