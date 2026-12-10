use super::*;

// ARM instruction handlers. The `static` generic parameters of the Nim
// handlers are const generics in the Nim order (`static ArmAluOp` -> `u8`, its
// ordinal); `carry_out: ptr bool` / `addr x` -> `&mut bool` / `&mut x`.

impl Gba {
    pub fn exception_return_restore(&mut self) {
        // CPSR <- SPSR after an instruction that loaded r15 with the S bit set.
        // User and System mode have no SPSR; the CPSR reads in its place.
        if mode_bank(CpuMode(self.cpu.cpsr.mode() as u8)) == 0 {
            self.cpu.spsr = self.cpu.cpsr;
        }
        // An IRQ return costs what the instruction costs (zero at the default
        // IRQ_ENTRY_EXTRA = 1).
        if CpuMode(self.cpu.cpsr.mode() as u8) == modeIRQ {
            self.add_cycles(-1 + (2 - IRQ_ENTRY_EXTRA));
        }
        if self.cpu.ret_refilled_thumb && self.cpu.r[15] == self.cpu.ret_refill_at + 4 {
            // clear_pipeline refilled at Thumb width, from the prefetcher's stream
            self.cpu.ret_refilled_thumb = false;
        } else if self.cpu.spsr.thumb() {
            self.cpu.r[15] -= 4;
            // set_reg(15) refilled at ARM width; a Thumb return refills with two
            // halfword fetches, so charge the difference.
            let page = bits_range(self.cpu.r[15], 24, 27) as isize;
            let d = 2 * (self.bus.wait16_s[page as usize] as isize - self.bus.wait32_s[page as usize] as isize);
            self.add_cycles(d);
            if page >= 0x8 && page <= 0xD {
                self.bus.rom_ahead = 4; // clear_pipeline set the ARM lead
            }
            if ROM_REFILL_ORDERED {
                if page >= 0x8 && page <= 0xD && (ROM_REFILL_ORDERED_PF || !self.bus.prefetch_on) {
                    // The Thumb refill's burst continues at the next
                    // instruction's halfword.
                    self.bus.rom_next_addr = (self.cpu.r[15] - 4) & !1u32;
                    self.bus.rom_free_since = self.scheduler.cycles + self.bus.cycles as CycleCount;
                    self.bus.rom_hot = true;
                }
            }
        }
        let old_spsr = self.cpu.spsr.0;
        let was_irq_disabled = self.cpu.cpsr.irq_disable();
        let new_mode = CpuMode(self.cpu.spsr.mode() as u8);
        self.switch_mode(new_mode);
        self.cpu.cpsr = PSR(old_spsr);
        let bank = mode_bank(new_mode);
        self.cpu.spsr =
            PSR(if bank == 0 || bank == UNDEF_BANK { self.cpu.cpsr.0 } else { self.cpu.spsr_banks[bank as usize] });
        if was_irq_disabled && !self.cpu.cpsr.irq_disable() {
            // No IRQ_GATE_DELAY on an exception return's SPSR restore.
            self.schedule_interrupt_check(0);
        }
        if S_BIT_IRQ_LATE {
            if !was_irq_disabled && self.cpu.cpsr.irq_disable() {
                // The restore sets I too late for an interrupt already
                // recognised by the end of this instruction.
                self.catch_up();
                if self.cpu.irq_line() && !self.cpu.halted() {
                    self.irq_enter();
                }
            }
        }
    }

    pub fn arm_unimplemented(&mut self, instr: u32) {
        // und() writes PC; no step.
        self.und();
    }

    pub fn arm_unused(&mut self, instr: u32) {
        self.und();
    }
}

// MRC past its fetch: an internal cycle and the coprocessor transfer cycle.
pub const MRC_CP14_IDLE: isize = 2;

impl Gba {
    pub fn arm_coprocessor_register_transfer(&mut self, instr: u32) {
        // CP14 (the debug unit) is the only coprocessor that answers.
        if bits_range(instr, 8, 11) != 14 {
            self.und();
            return;
        }
        if bit(instr, 20) {
            // MRC
            let pc = self.cpu.r[15];
            let value = self.read_word_internal(pc);
            self.idle(MRC_CP14_IDLE);
            let rd = bits_range(instr, 12, 15) as isize;
            if rd == 15 {
                self.cpu.cpsr = PSR((self.cpu.cpsr.0 & 0x0FFFFFFFu32) | (value & 0xF0000000u32));
            } else {
                self.set_reg(rd, value);
            }
        }
        self.step_arm();
    }

    pub fn rotate_register(&mut self, instr: u32, carry_out: &mut bool, allow_register_shifts: bool) -> u32 {
        let reg = bits_range(instr, 0, 3) as isize;
        let shift_type = bits_range(instr, 5, 6) as isize;
        let immediate = !(allow_register_shifts && bit(instr, 4));
        let shift_amount: u32;
        if immediate {
            shift_amount = bits_range(instr, 7, 11);
        } else {
            let shift_register = bits_range(instr, 8, 11) as isize;
            shift_amount = self.cpu.r[shift_register as usize] & 0xFFu32;
        }
        let w = self.cpu.r[reg as usize];
        match shift_type {
            0b00 => self.lsl(w, shift_amount, carry_out),
            0b01 => self.lsr(w, shift_amount, immediate, carry_out),
            0b10 => self.asr(w, shift_amount, immediate, carry_out),
            0b11 => self.ror(w, shift_amount, immediate, carry_out),
            _ => panic!("Impossible shift type: {}", hex_str_u8(shift_type as u8, true)),
        }
    }

    #[inline]
    pub fn register_shift(&mut self, instr: u32, amount: u32, carry_out: &mut bool) -> u32 {
        // Rm shifted by a register's bottom byte, `amount`, which the caller read.
        let rm = self.cpu.r[bits_range(instr, 0, 3) as usize];
        match bits_range(instr, 5, 6) {
            0b00 => self.lsl(rm, amount, carry_out),
            0b01 => self.lsr(rm, amount, false, carry_out),
            0b10 => self.asr(rm, amount, false, carry_out),
            _ => self.ror(rm, amount, false, carry_out),
        }
    }

    pub fn immediate_offset(&mut self, instr: u32, carry_out: &mut bool) -> u32 {
        let rotate = bits_range(instr, 8, 11);
        let imm = bits_range(instr, 0, 7);
        self.ror(imm, rotate << 1, false, carry_out)
    }
}

// PORT: `ArmAluOp` and `MulFlavor` are in types.rs.

// ARM7TDMI Booth-multiplier carry model: port of zaydlang/multiplication-
// algorithm (zlib license; the notice and the alteration note are in
// src/dingbat/gba/arm/arm.nim, which this file translates).
//
// Copyright (c) 2024 zaydlang
//
// This software is provided 'as-is', without any express or implied warranty.
// In no event will the authors be held liable for any damages arising from the
// use of this software.
//
// Permission is granted to anyone to use this software for any purpose,
// including commercial applications, and to alter it and redistribute it
// freely, subject to the following restrictions:
//
//     1. The origin of this software must not be misrepresented; you must not
//        claim that you wrote the original software. If you use this software
//        in a product, an acknowledgment in the product documentation would be
//        appreciated but is not required.
//     2. Altered source versions must be plainly marked as such, and must not
//        be misrepresented as being the original software.
//     3. This notice may not be removed or altered from any source
//        distribution.
//
// Altered: only the carry is computed (the original's final full-adder stage
// is omitted), and translated from Nim to Rust.

#[derive(Clone, Copy, Default)]
pub struct MulCsa {
    pub output: u64,
    pub carry: u64,
}

#[derive(Clone, Copy, Default)]
pub struct MulU128 {
    pub lo: u64,
    pub hi: u64,
}

#[inline]
pub fn mul_mask(lo: isize, hi: isize) -> u64 {
    ((1u64 << (hi - lo)) - 1) << lo
}

#[inline]
pub fn mul_sext(value: u64, from_size: isize, to_size: isize) -> u64 {
    if bit(value, from_size - 1) { value | mul_mask(from_size, to_size) } else { value }
}

#[inline]
pub fn mul_asr(value: u64, shift: isize, size: isize) -> u64 {
    ((mul_sext(value, size, 64) as i64) >> shift) as u64 & mul_mask(0, size)
}

#[inline]
pub fn mul_ror128(input: MulU128, shift: isize) -> MulU128 {
    MulU128 {
        lo: (input.lo >> shift) | (input.hi << (64 - shift)),
        hi: (input.hi >> shift) | (input.lo << (64 - shift)),
    }
}

#[inline]
pub fn booth_recode(input: u64, chunk: u32) -> (u64, u64) {
    // -> (recoded addend masked to 34 bits, booth carry)
    match chunk {
        1 | 2 => ((input) & 0x3FFFFFFFFu64, 0u64),
        3 => ((2u64 * input) & 0x3FFFFFFFFu64, 0u64),
        4 => ((!(2u64 * input)) & 0x3FFFFFFFFu64, 1u64),
        5 | 6 => ((!input) & 0x3FFFFFFFFu64, 1u64),
        _ => (0u64, 0u64), // 0 and 7
    }
}

pub const CORRECTION_ROR: [isize; 4] = [23, 15, 7, 31];

pub fn mul_booth_carry(flavor: MulFlavor, multiplicand32: u32, multiplier32: u32, accumulator: u64) -> bool {
    let signed = flavor == mfShort || flavor == mfLongSigned;
    let mut multiplier =
        if signed { mul_sext(multiplier32 as u64, 32, 34) } else { multiplier32 as u64 & 0x1FFFFFFFFu64 };
    let multiplicand =
        if signed { mul_sext(multiplicand32 as u64, 32, 34) } else { multiplicand32 as u64 & 0x1FFFFFFFFu64 };

    let mut csa = MulCsa { output: accumulator, carry: if bit(multiplier, 0) { !multiplicand } else { 0u64 } };
    let mut acc_shift_register = accumulator >> 34;

    let mut partial_sum = MulU128 { lo: csa.output & 1, hi: 0 };
    let mut partial_carry = MulU128 { lo: csa.carry & 1, hi: 0 };
    csa.output = csa.output >> 1;
    csa.carry = csa.carry >> 1;
    partial_sum = mul_ror128(partial_sum, 1);
    partial_carry = mul_ror128(partial_carry, 1);

    let mut iterations: isize = 0;
    loop {
        // One multiplier cycle: 4 radix-4 booth chunks through the CSA array
        let mut chunk_csa = csa;
        let mut cycle = MulCsa::default();
        for i in 0..4isize {
            chunk_csa.output = chunk_csa.output & 0x1FFFFFFFFu64;
            chunk_csa.carry = chunk_csa.carry & 0x1FFFFFFFFu64;
            let (addend, booth_c) = booth_recode(multiplicand, ((multiplier >> (2 * i)) & 0b111) as u32);
            let mut res = MulCsa {
                output: chunk_csa.output ^ (addend & 0x1FFFFFFFFu64) ^ chunk_csa.carry,
                carry: (chunk_csa.output & (addend & 0x1FFFFFFFFu64))
                    | ((addend & 0x1FFFFFFFFu64) & chunk_csa.carry)
                    | (chunk_csa.carry & chunk_csa.output),
            };
            res.carry = (res.carry << 1) | booth_c;
            cycle.output = cycle.output | ((res.output & 3) << (2 * i));
            cycle.carry = cycle.carry | ((res.carry & 3) << (2 * i));
            res.output = res.output >> 2;
            res.carry = res.carry >> 2;
            // TransH/High handling: acc_shift_register holds the upper acc bits
            let magic =
                bit(acc_shift_register, 0) as u64 + (!bit(chunk_csa.carry, 32)) as u64 + (!bit(addend, 33)) as u64;
            res.output = res.output | (magic << 31);
            res.carry = res.carry | (((!bit(acc_shift_register, 1)) as u64) << 32);
            acc_shift_register = acc_shift_register >> 2;
            chunk_csa = res;
        }
        cycle.output = cycle.output | (chunk_csa.output << 8);
        cycle.carry = cycle.carry | (chunk_csa.carry << 8);
        csa = cycle;

        partial_sum.lo = partial_sum.lo | (csa.output & 0xFF);
        partial_carry.lo = partial_carry.lo | (csa.carry & 0xFF);
        csa.output = csa.output >> 8;
        csa.carry = csa.carry >> 8;
        partial_sum = mul_ror128(partial_sum, 8);
        partial_carry = mul_ror128(partial_carry, 8);
        multiplier = mul_asr(multiplier, 8, 33);
        iterations += 1;
        // Early termination on an exhausted (or all-ones, if signed) multiplier
        if signed {
            if multiplier == 0x1FFFFFFFFu64 || multiplier == 0 {
                break;
            }
        } else {
            if multiplier == 0 {
                break;
            }
        }
    }

    partial_sum.lo = partial_sum.lo | csa.output;
    partial_carry.lo = partial_carry.lo | csa.carry;

    partial_carry = mul_ror128(partial_carry, CORRECTION_ROR[(iterations - 1) as usize]);

    if flavor == mfShort && iterations == 4 { bit(partial_carry.hi, 31) } else { bit(partial_carry.hi, 63) }
}

impl Gba {
    pub fn arm_multiply<const accumulate: bool, const set_cond: bool>(&mut self, instr: u32) {
        let rd = bits_range(instr, 16, 19) as isize;
        let rn = bits_range(instr, 12, 15) as isize; // unread unless `accumulate`
        let rs = bits_range(instr, 8, 11) as isize;
        let rm = bits_range(instr, 0, 3) as isize;
        let acc = if accumulate { self.cpu.r[rn as usize] } else { 0u32 };
        let n = mul_i_cycles(self.cpu.r[rs as usize], true) + (if accumulate { 1 } else { 0 });
        self.idle(n);
        if set_cond {
            let c = mul_booth_carry(mfShort, self.cpu.r[rm as usize], self.cpu.r[rs as usize], acc as u64);
            self.cpu.cpsr.set_carry(c);
        }
        let res = self.cpu.r[rm as usize] * self.cpu.r[rs as usize] + acc;
        // A multiply cannot write r15: the result is dropped, no branch.
        if rd != 15 {
            self.cpu.r[rd as usize] = res;
        }
        if set_cond {
            self.set_neg_and_zero_flags(res);
        }
        self.step_arm();
    }

    pub fn arm_multiply_long<const signed: bool, const accumulate: bool, const set_cond: bool>(&mut self, instr: u32) {
        let rdhi = bits_range(instr, 16, 19) as isize;
        let rdlo = bits_range(instr, 12, 15) as isize;
        let rs = bits_range(instr, 8, 11) as isize;
        let rm = bits_range(instr, 0, 3) as isize;
        let rm_val = self.cpu.r[rm as usize];
        let rs_val = self.cpu.r[rs as usize];
        let acc = if accumulate {
            ((self.cpu.r[rdhi as usize] as u64) << 32) | self.cpu.r[rdlo as usize] as u64
        } else {
            0u64
        };
        let mut res: u64 = if signed {
            ((rm_val as i32 as i64) * (rs_val as i32 as i64)) as u64
        } else {
            rm_val as u64 * rs_val as u64
        };
        self.idle(mul_i_cycles(rs_val, signed) + (if accumulate { 2 } else { 1 }));
        if accumulate {
            res += acc;
        }
        // RdLo is written first: with RdHi == RdLo the high word stays
        if rdlo != 15 {
            self.cpu.r[rdlo as usize] = res as u32;
        }
        if rdhi != 15 {
            self.cpu.r[rdhi as usize] = (res >> 32) as u32;
        }
        if set_cond {
            self.cpu.cpsr.set_negative(bit(res, 63));
            self.cpu.cpsr.set_zero(res == 0);
            let c = mul_booth_carry(if signed { mfLongSigned } else { mfLongUnsigned }, rm_val, rs_val, acc);
            self.cpu.cpsr.set_carry(c);
        }
        self.step_arm();
    }

    pub fn arm_single_data_swap<const byte_quantity: bool>(&mut self, instr: u32) {
        let rn = bits_range(instr, 16, 19) as isize;
        let rd = bits_range(instr, 12, 15) as isize;
        let rm = bits_range(instr, 0, 3) as isize;
        // r15 as the source stores A+12, as STR does
        let source = if rm == 15 { self.cpu.r[15] + 4 } else { self.cpu.r[rm as usize] };
        // The read and write are one locked bus transaction.
        self.bus.swp_lock = true;
        let tmp: u32;
        if byte_quantity {
            let a = self.cpu.r[rn as usize];
            tmp = self.read_byte(a) as u32;
            let a = self.cpu.r[rn as usize];
            self.write_byte(a, source as u8);
        } else {
            let a = self.cpu.r[rn as usize];
            tmp = self.read_word_rotate(a);
            let a = self.cpu.r[rn as usize];
            self.write_word(a, source);
        }
        self.bus.swp_lock = false;
        if self.dma.pending != 0 && !self.bus.dma_active {
            self.run_pending();
        }
        self.set_reg(rd, tmp);
        self.idle(1);
        if rd != 15 {
            self.step_arm();
        }
    }

    pub fn arm_halfword_data_transfer<
        const pre: bool,
        const add: bool,
        const immediate: bool,
        const write_back: bool,
        const load: bool,
        const sh: u32,
    >(
        &mut self,
        instr: u32,
    ) {
        let rn = bits_range(instr, 16, 19) as isize;
        let rd = bits_range(instr, 12, 15) as isize;
        let offset = if immediate {
            (bits_range(instr, 8, 11) << 4) | bits_range(instr, 0, 3)
        } else {
            self.cpu.r[bits_range(instr, 0, 3) as usize]
        };
        let mut address = self.cpu.r[rn as usize];
        if pre {
            if add {
                address += offset;
            } else {
                address -= offset;
            }
        }
        if sh == 0b00 {
            panic!("HalfwordDataTransfer sh=00: {}", hex_str_u32(instr, true));
        } else if sh == 0b01 || !load {
            // ldrh/strh; stores with S set are STRH
            if load {
                let value = self.read_half_rotate(address);
                self.idle(1);
                self.set_reg(rd, value);
            } else {
                // r15 stores its address + 12: one store, no read-back.
                let v = if rd == 15 { self.cpu.r[15] + 4 } else { self.cpu.r[rd as usize] };
                self.write_half(address, (v & 0xFFFFu32) as u16);
            }
        } else if sh == 0b10 {
            // ldrsb
            let value = self.read_byte(address) as i8 as i32 as u32;
            self.idle(1);
            self.set_reg(rd, value);
        } else {
            // sh == 0b11, ldrsh
            let value = self.read_half_signed(address);
            self.idle(1);
            self.set_reg(rd, value);
        }
        if !pre {
            if add {
                address += offset;
            } else {
                address -= offset;
            }
        }
        if write_back || !pre {
            if rd != rn || !load {
                self.set_reg(rn, address);
            }
        }
        if !(load && rd == 15) {
            self.step_arm();
        }
    }

    pub fn arm_single_data_transfer<
        const imm_flag: bool,
        const pre_addressing: bool,
        const add_offset: bool,
        const byte_quantity: bool,
        const write_back: bool,
        const load: bool,
        const bit0: bool,
    >(
        &mut self,
        instr: u32,
    ) {
        let mut carry_out = false; // written only in the `imm_flag` instantiations
        let rn = bits_range(instr, 16, 19) as isize;
        let rd = bits_range(instr, 12, 15) as isize;
        let offset = if imm_flag {
            self.rotate_register(bits_range(instr, 0, 11), &mut carry_out, false)
        } else {
            bits_range(instr, 0, 11)
        };
        let mut address = self.cpu.r[rn as usize];
        if pre_addressing {
            if add_offset {
                address += offset;
            } else {
                address -= offset;
            }
        }
        // Base writeback with rn=15 (UNPREDICTABLE): see arm.nim.
        let pc_writeback = write_back || !pre_addressing;
        if load {
            let value = if byte_quantity { self.read_byte(address) as u32 } else { self.read_word_rotate(address) };
            self.idle(1);
            if pc_writeback {
                if rn != 15 {
                    self.set_reg(rd, value);
                }
            } else {
                self.set_reg(rd, value);
            }
        } else {
            // r15 stores its address + 12, in one store.
            let v = if rd == 15 { self.cpu.r[15] + 4 } else { self.cpu.r[rd as usize] };
            if byte_quantity {
                self.write_byte(address, v as u8);
            } else {
                self.write_word(address, v);
            }
        }
        if !pre_addressing {
            if add_offset {
                address += offset;
            } else {
                address -= offset;
            }
        }
        if pc_writeback {
            if rn == 15 {
                self.set_reg(15, if load { address + 4 } else { address });
                return;
            }
            if rd != rn || !load {
                self.set_reg(rn, address);
            }
        }
        if !(load && rd == 15) {
            self.step_arm();
        }
    }
}

// The LDM^ glitch: see arm.nim.

// PORT: Nim returns `tuple[reads, writes: uint16]`; here `(reads, writes)`.
pub fn arm_glitch_regs(instr: u32) -> (u16, u16) {
    // The registers `instr` reads in its first cycle and those it writes in
    // the current bank.
    let rn = bits_range(instr, 16, 19) as isize;
    let rd = bits_range(instr, 12, 15) as isize;
    let rs = bits_range(instr, 8, 11) as isize;
    let rm = bits_range(instr, 0, 3) as isize;
    let r = |i: isize| -> u16 { 1u16 << i };
    let transfer_wb = if bit(instr, 21) || !bit(instr, 24) { r(rn) } else { 0u16 };
    match bits_range(instr, 25, 27) {
        0b000 => {
            if (instr & 0x0FFFFFF0u32) == 0x012FFF10u32 {
                // BX
                (r(rm), 0u16)
            } else if (instr & 0x0FC000F0u32) == 0x00000090u32 {
                // MUL, MLA
                let reads = if bit(instr, 21) { r(rd) } else { r(rm) | r(rs) };
                (reads, r(rn))
            } else if (instr & 0x0F8000F0u32) == 0x00800090u32 {
                // UMULL..SMLAL
                let reads = if bit(instr, 21) { r(rd) | r(rn) } else { r(rm) | r(rs) };
                (reads, r(rd) | r(rn))
            } else if (instr & 0x0FB00FF0u32) == 0x01000090u32 {
                // SWP, SWPB
                (r(rn), r(rd)) // the stored Rm is a later read
            } else if (instr & 0x90u32) == 0x90u32 {
                // LDRH/STRH/LDRSB/LDRSH
                let reads = if bit(instr, 22) { r(rn) } else { r(rn) | r(rm) };
                (reads, (if bit(instr, 20) { r(rd) } else { 0u16 }) | transfer_wb)
            } else if (instr & 0x0FBF0FFFu32) == 0x010F0000u32 {
                // MRS
                (0u16, r(rd))
            } else if (instr & 0x0FB0FFF0u32) == 0x0120F000u32 {
                // MSR, register
                (r(rm), 0u16) // assumed first-cycle
            } else {
                // data processing
                let op = bits_range(instr, 21, 24);
                let reads = if bit(instr, 4) {
                    r(rs)
                } else if op == 13 || op == 15 {
                    r(rm)
                } else {
                    r(rn) | r(rm)
                };
                (reads, if (8u32..=11u32).contains(&op) { 0u16 } else { r(rd) })
            }
        }
        0b001 => {
            if (instr & 0x0FB0F000u32) == 0x0320F000u32 {
                // MSR, immediate
                (0u16, 0u16)
            } else {
                let op = bits_range(instr, 21, 24);
                (
                    (if op == 13 || op == 15 { 0u16 } else { r(rn) }),
                    (if (8u32..=11u32).contains(&op) { 0u16 } else { r(rd) }),
                )
            }
        }
        0b010 | 0b011 => {
            // LDR, STR
            if bits_range(instr, 25, 27) == 0b011 && bit(instr, 4) {
                (0u16, 0u16) // undefined
            } else {
                // Base and offset register are both OR'd; the stored register
                // is a second-cycle read.
                let reads = if bits_range(instr, 25, 27) == 0b011 { r(rn) | r(rm) } else { r(rn) };
                (reads, (if bit(instr, 20) { r(rd) } else { 0u16 }) | transfer_wb)
            }
        }
        0b100 => {
            // LDM, STM
            let list = (instr & 0xFFFFu32) as u16;
            let user_bank = bit(instr, 22) && !(bit(instr, 20) && bit(list, 15));
            if user_bank {
                (r(rn), 0u16) // transfers and writeback in the user bank
            } else {
                ((r(rn)), (if bit(instr, 20) { list } else { 0u16 }) | (if bit(instr, 21) { r(rn) } else { 0u16 }))
            }
        }
        0b101 => {
            // B, BL
            (0u16, if bit(instr, 24) { r(14) } else { 0u16 })
        }
        _ => (0u16, 0u16), // SWI, coprocessor
    }
}

impl Gba {
    pub fn glitch_cond(&mut self, cond: u32) -> bool {
        // check_cond, kept apart (see arm.nim).
        let (n, z, c, v) =
            (self.cpu.cpsr.negative(), self.cpu.cpsr.zero(), self.cpu.cpsr.carry(), self.cpu.cpsr.overflow());
        match cond {
            0x0 => z,
            0x1 => !z,
            0x2 => c,
            0x3 => !c,
            0x4 => n,
            0x5 => !n,
            0x6 => v,
            0x7 => !v,
            0x8 => c && !z,
            0x9 => !c || z,
            0xA => n == v,
            0xB => n != v,
            0xC => !z && n == v,
            0xD => z || n != v,
            0xE => true,
            _ => false,
        }
    }

    #[inline(never)]
    pub fn ldm_glitch_restore(&mut self, ran: bool) {
        // The instruction after the LDM^ has run, or is leaving the mode (`ran`),
        // or will not run under the glitch at all: the registers it did not
        // write get their own values back.
        let (_, writes) = arm_glitch_regs(self.cpu.ldm_glitch_instr);
        let cond = self.cpu.ldm_glitch_instr >> 28;
        let keep = if ran && self.glitch_cond(cond) { writes } else { 0u16 };
        for i in 8..=14isize {
            if bit(self.cpu.ldm_glitch, i) && !bit(keep, i) {
                self.cpu.r[i as usize] = self.cpu.ldm_glitch_saved[i as usize];
            }
        }
        self.cpu.ldm_glitch = 0;
        self.scheduler.clear(etLdmGlitch);
    }

    #[inline(never)]
    pub fn ldm_user_glitch(&mut self) {
        let mode = CpuMode(self.cpu.cpsr.mode() as u8);
        let banked = match mode_bank(mode) {
            1 => 0x7F00u16,             // FIQ: r8-r14
            2 | 3 | 4 | 5 => 0x6000u16, // IRQ, SVC, ABT, UND: r13-r14
            _ => 0u16,                  // User/System, undefined patterns
        };
        if banked == 0 {
            return;
        }
        let a = self.cpu.r[15] - 4;
        let instr = self.read_word_internal(a);
        let reads = arm_glitch_regs(instr).0 & banked;
        if reads == 0 || !self.glitch_cond(instr >> 28) {
            return;
        }
        let user_bank = mode_bank(modeUSR);
        for i in 8..=14isize {
            if bit(reads, i) {
                self.cpu.ldm_glitch_saved[i as usize] = self.cpu.r[i as usize];
                self.cpu.r[i as usize] =
                    self.cpu.r[i as usize] | self.cpu.reg_banks[user_bank as usize][(i - 8) as usize];
            }
        }
        self.cpu.ldm_glitch = reads;
        self.cpu.ldm_glitch_instr = instr;
        // Due inside the next instruction, so dispatched at its end (or at a bus
        // sync within it, after its first-cycle reads)
        self.scheduler.schedule(self.bus.cycles + 1, etLdmGlitch);
    }

    pub fn arm_block_data_transfer<
        const pre_address: bool,
        const add: bool,
        const s_bit: bool,
        const write_back: bool,
        const load: bool,
    >(
        &mut self,
        instr: u32,
    ) {
        let rn = bits_range(instr, 16, 19) as isize;
        let mut list = bits_range(instr, 0, 15);
        let mut saved_mode: u32 = 0;
        let mut user_bank = false;
        if s_bit {
            // LDM^ with r15 in the list is an exception return; every other
            // S-bit form transfers the user bank.
            if !(load && bit(list, 15)) {
                user_bank = true;
                saved_mode = self.cpu.cpsr.mode();
            }
        }
        // The base is read from the CURRENT bank before the user-bank switch.
        let mut address = self.cpu.r[rn as usize];
        let mut bits_set = count_set_bits(list);
        if bits_set == 0 {
            bits_set = 16;
            list = 0x8000u32;
        }
        let step: isize = if add { 4 } else { -4 };
        let final_addr = (address as isize + bits_set * step) as u32;
        if s_bit {
            if user_bank {
                self.switch_mode(modeUSR);
            }
        }
        if add {
            if pre_address {
                address += 4;
            }
        } else {
            address = final_addr;
            if !pre_address {
                address += 4;
            }
        }
        let mut first_transfer = false;
        for idx in 0..=15isize {
            if bit(list, idx) {
                if load {
                    let value = self.read_word(address);
                    if idx == 15 {
                        self.idle(1); // the I cycle precedes the pipeline refill
                    }
                    self.set_reg(idx, value);
                } else {
                    // r15 stores its address + 12, in the one store
                    let v = if idx == 15 { self.cpu.r[15] + 4 } else { self.cpu.r[idx as usize] };
                    self.write_word(address, v);
                }
                address += 4;
                if write_back {
                    // Block transfers with base r15 do no writeback.
                    if !first_transfer && !(load && bit(list, rn)) && rn != 15 {
                        self.set_reg(rn, final_addr);
                    }
                }
                first_transfer = true;
            }
        }
        if load {
            if !bit(list, 15) {
                self.idle(1); // I cycle after the last transfer
            }
        }
        if s_bit {
            if user_bank {
                self.switch_mode(CpuMode(saved_mode as u8));
                if load {
                    self.ldm_user_glitch();
                }
            } else {
                self.exception_return_restore();
            }
        }
        if !(load && bit(list, 15)) {
            self.step_arm();
        }
    }

    pub fn arm_branch<const link: bool>(&mut self, instr: u32) {
        let offset = ((bits_range(instr, 0, 23) << 8) as i32) >> 6;
        if link {
            let lr = self.cpu.r[15] - 4;
            self.set_reg(14, lr);
        } else {
            // A taken backward branch closes a loop (waitloop.nim); r15 is the
            // branch + 8
            if offset < 0 && offset as isize >= -(DYN_BODY_MAX + 8) {
                let dest = (self.cpu.r[15] as isize + offset as isize) as u32;
                let end = self.cpu.r[15] - 8;
                if self.loop_worth::<true>(dest, end) {
                    let end = self.cpu.r[15] - 8;
                    self.analyze_loop::<true>(dest, end);
                }
            }
        }
        let dest = (self.cpu.r[15] as isize + offset as isize) as u32;
        self.set_reg(15, dest);
    }

    pub fn arm_software_interrupt(&mut self, instr: u32) {
        self.cpu.swi_count += 1;
        let use_hle = self.use_hle || (self.hle_after_bios && self.cpu.r[15] >= 0x08000000u32);
        let swi_num = bits_range(instr, 16, 23);
        // PORT: dropped when defined(switrace)
        #[cfg(feature = "biosdrvtrace")]
        {
            if let Some(h) = bdSwiHook.with(|c| c.get()) {
                h(self, swi_num);
            }
        }
        if use_hle && self.hle_takes(swi_num) {
            self.hle_swi(swi_num);
            self.step_arm();
        } else {
            let lr = self.cpu.r[15] - 4;
            let old_cpsr = self.cpu.cpsr;
            self.switch_mode(modeSVC);
            self.cpu.spsr = old_cpsr;
            self.set_reg(14, lr);
            self.cpu.cpsr.set_irq_disable(true);
            self.set_reg(15, 0x08u32);
        }
    }

    pub fn arm_psr_transfer<const imm_flag: bool, const spsr: bool, const msr: bool>(&mut self, instr: u32) {
        let mode = CpuMode(self.cpu.cpsr.mode() as u8);
        // An invalid mode has no SPSR: writes are dropped and reads give 0x10.
        // User and System read the CPSR.
        let bank = mode_bank(mode);
        let has_spsr = bank != 0 && bank != UNDEF_BANK;
        if msr {
            let mut mask: u32 = 0;
            if bit(instr, 19) {
                mask = mask | 0xFF000000u32;
            }
            if bit(instr, 18) {
                mask = mask | 0x00FF0000u32;
            }
            if bit(instr, 17) {
                mask = mask | 0x0000FF00u32;
            }
            if bit(instr, 16) {
                mask = mask | 0x000000FFu32;
            }
            if !spsr {
                // User mode writes the flags only.
                if mode == modeUSR {
                    mask = mask & 0xFF000000u32;
                }
            }
            let mut carry_out = false; // written only in the `imm_flag` instantiations
            let value = if imm_flag {
                self.immediate_offset(bits_range(instr, 0, 11), &mut carry_out) & mask
            } else {
                // The operand goes through the barrel shifter; the loose-decoded
                // BX forms (bit 4 set) take Rm as is.
                if bit(instr, 4) {
                    self.cpu.r[bits_range(instr, 0, 3) as usize] & mask
                } else {
                    self.rotate_register(bits_range(instr, 0, 11), &mut carry_out, false) & mask
                }
            };
            if spsr {
                if has_spsr {
                    // See PSR_PHYS_MASK; SPSR forces mode bit4 high.
                    self.cpu.spsr = PSR((((self.cpu.spsr.0 & !mask) | value) & PSR_PHYS_MASK) | 0x10u32);
                }
            } else {
                let was_irq_disabled = self.cpu.cpsr.irq_disable();
                // Mode bit 4 is wired high in CPSR as in SPSR.
                let written = if (mask & 0xFF) > 0 { value | 0x10u32 } else { value };
                if (mask & 0xFF) > 0 {
                    self.switch_mode(CpuMode((written & 0x1Fu32) as u8));
                }
                self.cpu.cpsr = PSR(((self.cpu.cpsr.0 & !mask) | written) & PSR_PHYS_MASK);
                if self.cpu.cpsr.thumb() {
                    // MSR writes the T bit on ARM7TDMI: A+4 executes as a Thumb
                    // nop, then the low halfword of A+8; fetching resumes at A+12.
                    self.cpu.pipeline.clear();
                    self.cpu.pipeline.push(0x46C0u32); // Thumb nop (mov r8, r8)
                    let pc = self.cpu.r[15];
                    let w = self.read_word_internal(pc) & 0xFFFFu32;
                    self.cpu.pipeline.push(w);
                }
                if was_irq_disabled && !self.cpu.cpsr.irq_disable() {
                    if self.irq_deliverable() {
                        // msr clearing CPSR.I over a parked IF recognises late.
                        self.gate_opened();
                    } else {
                        self.schedule_interrupt_check(0);
                    }
                }
            }
        } else {
            // MRS
            let rd = bits_range(instr, 12, 15) as isize;
            if imm_flag {
                // The immediate form of the MRS slot copies Rn to Rd.
                let v = self.cpu.r[bits_range(instr, 16, 19) as usize];
                self.set_reg(rd, v);
            } else {
                if spsr && has_spsr {
                    let v = self.cpu.spsr.0;
                    self.set_reg(rd, v);
                } else if spsr && bank == UNDEF_BANK {
                    self.set_reg(rd, 0x10u32);
                } else {
                    let v = self.cpu.cpsr.0;
                    self.set_reg(rd, v);
                }
            }
        }
        if !msr {
            if bits_range(instr, 12, 15) != 15 {
                self.step_arm();
            }
        } else {
            self.step_arm();
        }
    }

    pub fn arm_branch_exchange(&mut self, instr: u32) {
        // BX decodes loosely (see arm.nim).
        let value = self.cpu.r[bits_range(instr, 0, 3) as usize];
        let rd = bits_range(instr, 12, 15) as isize;
        if bit(instr, 21) {
            if (bits_range(instr, 16, 19) & 0b1001u32) == 0b1001u32 {
                if bit(instr, 22) {
                    let mode = CpuMode(self.cpu.cpsr.mode() as u8);
                    if mode != modeUSR && mode != modeSYS {
                        self.cpu.spsr.set_thumb(bit(value, 0));
                    }
                } else if rd == 15 {
                    self.cpu.cpsr.set_thumb(bit(value, 0));
                } else if bit(value, 0) && !self.cpu.cpsr.thumb() {
                    // T set with no branch: the two words prefetched as ARM run
                    // on as Thumb from A+8.
                    self.cpu.cpsr.set_thumb(true);
                    self.cpu.pipeline.clear();
                    self.cpu.pipeline.push(0x46C0u32);
                    let pc = self.cpu.r[15];
                    let w = self.read_word_internal(pc) & 0xFFFFu32;
                    self.cpu.pipeline.push(w);
                }
                if rd != 15 {
                    self.step_arm();
                }
            }
            // arm_psr_transfer reads the mask and Rm from the same bits
            else if bit(instr, 22) {
                self.arm_psr_transfer::<false, true, true>(instr);
            } else {
                self.arm_psr_transfer::<false, false, true>(instr);
            }
        } else {
            self.step_arm();
        }
        self.set_reg(rd, value);
    }

    pub fn arm_data_processing<const imm_flag: bool, const opcode: u8, const set_cond: bool, const bit4: bool>(
        &mut self,
        instr: u32,
    ) {
        let pc_reads_12_ahead = !imm_flag && bit4;
        let mut rs_amount = 0u32;
        if pc_reads_12_ahead {
            // Rs is read first, while r15 is still PC+8; Rn and Rm read PC+12.
            rs_amount = self.cpu.r[bits_range(instr, 8, 11) as usize] & 0xFFu32;
            self.cpu.r[15] += 4;
            self.idle(1); // register-specified shift costs one internal cycle
        }
        let mut barrel_carry = self.cpu.cpsr.carry();
        // what an S-bit r15 write restores in User/System (read only if set_cond)
        let pre_cpsr = self.cpu.cpsr;
        let rn = bits_range(instr, 16, 19) as isize; // MOV/MVN instantiations never read rn
        let rd = bits_range(instr, 12, 15) as isize;
        let operand_2 = if imm_flag {
            self.immediate_offset(bits_range(instr, 0, 11), &mut barrel_carry)
        } else if pc_reads_12_ahead {
            self.register_shift(instr, rs_amount, &mut barrel_carry)
        } else {
            self.rotate_register(bits_range(instr, 0, 11), &mut barrel_carry, false)
        };
        let rnu = rn as usize;
        let rdu = rd as usize;
        if opcode == AND as u8 {
            let v = self.cpu.r[rnu] & operand_2;
            self.set_reg(rd, v);
            if set_cond {
                let v = self.cpu.r[rdu];
                self.set_neg_and_zero_flags(v);
                self.cpu.cpsr.set_carry(barrel_carry);
            }
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == EOR as u8 {
            let v = self.cpu.r[rnu] ^ operand_2;
            self.set_reg(rd, v);
            if set_cond {
                let v = self.cpu.r[rdu];
                self.set_neg_and_zero_flags(v);
                self.cpu.cpsr.set_carry(barrel_carry);
            }
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == SUB as u8 {
            let a = self.cpu.r[rnu];
            let v = self.sub(a, operand_2, set_cond);
            self.set_reg(rd, v);
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == RSB as u8 {
            let b = self.cpu.r[rnu];
            let v = self.sub(operand_2, b, set_cond);
            self.set_reg(rd, v);
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == ADD as u8 {
            let a = self.cpu.r[rnu];
            let v = self.add(a, operand_2, set_cond);
            self.set_reg(rd, v);
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == ADC as u8 {
            let a = self.cpu.r[rnu];
            let v = self.adc(a, operand_2, set_cond);
            self.set_reg(rd, v);
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == SBC as u8 {
            let a = self.cpu.r[rnu];
            let v = self.sbc(a, operand_2, set_cond);
            self.set_reg(rd, v);
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == RSC as u8 {
            let b = self.cpu.r[rnu];
            let v = self.sbc(operand_2, b, set_cond);
            self.set_reg(rd, v);
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == TST as u8 {
            let v = self.cpu.r[rnu] & operand_2;
            self.set_neg_and_zero_flags(v);
            self.cpu.cpsr.set_carry(barrel_carry);
            self.step_arm();
        } else if opcode == TEQ as u8 {
            let v = self.cpu.r[rnu] ^ operand_2;
            self.set_neg_and_zero_flags(v);
            self.cpu.cpsr.set_carry(barrel_carry);
            self.step_arm();
        } else if opcode == CMP as u8 {
            let a = self.cpu.r[rnu];
            self.sub(a, operand_2, set_cond);
            self.step_arm();
        } else if opcode == CMN as u8 {
            let a = self.cpu.r[rnu];
            self.add(a, operand_2, set_cond);
            self.step_arm();
        } else if opcode == ORR as u8 {
            let v = self.cpu.r[rnu] | operand_2;
            self.set_reg(rd, v);
            if set_cond {
                let v = self.cpu.r[rdu];
                self.set_neg_and_zero_flags(v);
                self.cpu.cpsr.set_carry(barrel_carry);
            }
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == MOV as u8 {
            self.set_reg(rd, operand_2);
            if set_cond {
                let v = self.cpu.r[rdu];
                self.set_neg_and_zero_flags(v);
                self.cpu.cpsr.set_carry(barrel_carry);
            }
            if rd != 15 {
                self.step_arm();
            }
        } else if opcode == BIC as u8 {
            let v = self.cpu.r[rnu] & !operand_2;
            self.set_reg(rd, v);
            if set_cond {
                let v = self.cpu.r[rdu];
                self.set_neg_and_zero_flags(v);
                self.cpu.cpsr.set_carry(barrel_carry);
            }
            if rd != 15 {
                self.step_arm();
            }
        } else {
            // MVN
            self.set_reg(rd, !operand_2);
            if set_cond {
                let v = self.cpu.r[rdu];
                self.set_neg_and_zero_flags(v);
                self.cpu.cpsr.set_carry(barrel_carry);
            }
            if rd != 15 {
                self.step_arm();
            }
        }
        if pc_reads_12_ahead {
            // Undo the operand's +4 unless the result went to r15.
            if opcode == TST as u8 || opcode == TEQ as u8 || opcode == CMP as u8 || opcode == CMN as u8 {
                self.cpu.r[15] -= 4;
            } else {
                if rd != 15 {
                    self.cpu.r[15] -= 4;
                }
            }
        }
        if set_cond {
            if rd == 15 {
                // User and System mode: the ALU's flags do not stick; the CPSR
                // from before the instruction stands in for the SPSR.
                if mode_bank(CpuMode(self.cpu.cpsr.mode() as u8)) == 0 {
                    self.cpu.cpsr = pre_cpsr;
                }
                self.exception_return_restore();
            }
        }
    }
}
