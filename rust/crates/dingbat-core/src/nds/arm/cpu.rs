//! Port of src/dingbat/nds/arm/cpu.nim.
//!
//! Nim's `ArmCpu[B]` procs become, by what they use: `fn f<B:
//! ArmBus>(n: &mut Nds, ..)` when they reach the bus (directly or through a
//! callee; `cpu.` -> `B::cpu(n).`), `fn f<B: ArmBus>(cpu: &mut ArmCpu, ..)`
//! when they only test `armv5(B)`, and `fn f(cpu: &mut ArmCpu, ..)` (`&ArmCpu`
//! for readers) otherwise. `CpuMode`, `IdleSig`, `ArmCpu`, `ArmExec` are in
//! types.rs. The `arm_lut` / `thumb_lut` macros and `dispatch_tables` are
//! lut.rs's `nds_arm_lut!` / `nds_thumb_lut!` (expanded in bus9.rs / bus7.rs).
//!
//! Timing: an opcode costs `base_cycles` master cycles, plus what the bus
//! charged for its fetch and data accesses (nds/timing.rs), plus its internal
//! cycles (GBATEK "ARM CPU Instruction Cycle Times": +1I for a
//! register-specified shift and LDR/LDM/SWP, m(+1/+2)I for multiplies; the
//! ARM9 counts LDM/SWP and multiplies as one/two interlock cycles and a single
//! load or store as its whole access time, single_access). The GBA core's
//! AGB-measured prefetch model is deliberately not shared (docs/nds/spec.md).

use crate::nds::*;

pub const FLAG_N: u32 = 1u32 << 31;
pub const FLAG_Z: u32 = 1u32 << 30;
pub const FLAG_C: u32 = 1u32 << 29;
pub const FLAG_V: u32 = 1u32 << 28;
pub const FLAG_Q: u32 = 1u32 << 27;
pub const FLAG_I: u32 = 1u32 << 7;
pub const FLAG_F: u32 = 1u32 << 6;
pub const FLAG_T: u32 = 1u32 << 5;

pub const ABORT_DATA: u8 = 1u8; // a data access the protection unit refused
pub const ABORT_PREFETCH: u8 = 2u8; // an opcode fetch it refused

#[inline]
pub fn bank_of(mode: u32) -> usize {
    match mode & 0x1F {
        0x10 | 0x1F => 0,
        0x11 => 1,
        0x12 => 2,
        0x13 => 3,
        0x17 => 4,
        0x1B => 5,
        _ => 0,
    }
}

pub fn new_arm_cpu(base_cycles: i64) -> ArmCpu {
    let mut result = ArmCpu { base_cycles, ..ArmCpu::default() };
    result.cpsr = (CpuMode::Svc as u32) | FLAG_I | FLAG_F;
    result
}

impl ArmCpu {
    #[inline(always)]
    pub fn thumb(&self) -> bool {
        (self.cpsr & FLAG_T) != 0
    }
    #[inline(always)]
    pub fn flag(&self, f: u32) -> bool {
        (self.cpsr & f) != 0
    }

    #[inline]
    pub fn mode(&self) -> u32 {
        self.cpsr & 0x1F
    }

    pub fn switch_mode(&mut self, new_mode: u32) {
        let old_mode = self.cpsr & 0x1F;
        let nm = new_mode & 0x1F;
        if old_mode == nm {
            return;
        }
        self.wl_bump += 1;
        let ob = bank_of(old_mode);
        let nb = bank_of(nm);
        if old_mode == (CpuMode::Fiq as u32) || nm == (CpuMode::Fiq as u32) {
            if old_mode == (CpuMode::Fiq as u32) {
                for i in 0..5 {
                    self.fiq_r8_12[i] = self.r[8 + i];
                    self.r[8 + i] = self.usr_r8_12[i];
                }
            }
            if nm == (CpuMode::Fiq as u32) {
                for i in 0..5 {
                    self.usr_r8_12[i] = self.r[8 + i];
                    self.r[8 + i] = self.fiq_r8_12[i];
                }
            }
        }
        if ob != nb {
            self.bank_sp_lr[ob][0] = self.r[13];
            self.bank_sp_lr[ob][1] = self.r[14];
            self.spsr_bank[ob] = self.spsr;
            self.r[13] = self.bank_sp_lr[nb][0];
            self.r[14] = self.bank_sp_lr[nb][1];
            self.spsr = if nb == 0 { self.cpsr } else { self.spsr_bank[nb] };
        }
        self.cpsr = (self.cpsr & !0x1Fu32) | nm;
    }

    pub fn set_cpsr(&mut self, v: u32) {
        self.switch_mode(v & 0x1F);
        self.cpsr = v;
        self.attn = true; // the I bit may have changed
    }

    pub fn set_mode_sp(&mut self, mode: CpuMode, sp: u32) {
        // Boot helper: the banked r13 of `mode`, whatever mode the CPU is in.
        let b = bank_of(mode as u32);
        if b == bank_of(self.cpsr) {
            self.r[13] = sp;
        } else {
            self.bank_sp_lr[b][0] = sp;
        }
    }

    #[inline]
    pub fn jump(&mut self, target: u32) {
        // Branch in the current state.
        self.next_pc = if self.thumb() { target & !1u32 } else { target & !3u32 };
    }

    #[inline]
    pub fn jump_interwork(&mut self, target: u32) {
        // BX semantics: bit 0 selects Thumb.
        if (target & 1) != 0 {
            self.cpsr |= FLAG_T;
            self.next_pc = target & !1u32;
        } else {
            self.cpsr &= !FLAG_T;
            self.next_pc = target & !3u32;
        }
    }

    #[inline]
    pub fn jump_load<B: ArmBus>(&mut self, target: u32) {
        // A load into r15 (LDR, LDM, POP): ARMv5 interworks unless CP15 control
        // bit 15 ("pre-ARMv5 mode") is set; ARMv4 stays in the current state
        // (GBATEK).
        if B::ARMV5 {
            if self.no_load_interwork { self.jump(target) } else { self.jump_interwork(target) }
        } else {
            self.jump(target);
        }
    }

    pub fn exception(&mut self, mode: CpuMode, vector: u32, lr: u32) {
        let old = self.cpsr;
        self.wl_bump += 1;
        self.switch_mode(mode as u32);
        self.spsr = old;
        self.r[14] = lr;
        self.cpsr = (self.cpsr & !FLAG_T) | FLAG_I;
        if mode == CpuMode::Fiq {
            self.cpsr |= FLAG_F;
        }
        self.next_pc = self.vector_base + vector;
    }

    #[inline(never)]
    pub fn count_exc(&mut self) {
        // Undefined-instruction and abort exceptions, for the sweep's crash check.
        self.exc_count += 1;
        self.exc_pc = self.cur_pc;
    }

    pub fn undefined_instr(&mut self) {
        if cfg!(debug_assertions) {
            echo!(
                "nds cpu: undefined instruction at 0x{:08X}{}",
                self.cur_pc,
                if self.thumb() { " (thumb)" } else { "" }
            );
        }
        self.count_exc();
        let lr = self.next_pc;
        self.exception(CpuMode::Und, 0x04, lr);
    }
}

impl Nds {
    pub fn software_interrupt<B: ArmBus>(&mut self, comment: u32) {
        let cpu = B::cpu(self);
        cpu.wl_bump += 1;
        cpu.attn = true; // an HLE SWI may halt or write I/O
        if B::swi_hook(self, comment) {
            return;
        }
        let cpu = B::cpu(self);
        let lr = cpu.next_pc;
        cpu.exception(CpuMode::Svc, 0x08, lr);
    }
}

impl ArmCpu {
    #[inline]
    pub fn restore_spsr(&mut self) {
        // CPSR <- SPSR for an S-bit write to r15 / LDM^ with r15.
        if bank_of(self.cpsr) != 0 {
            let v = self.spsr;
            self.set_cpsr(v);
        }
    }

    // ---------------------------------------------------------------------------
    // Condition codes, shifter, ALU helpers

    #[inline]
    pub fn cond_passed(&self, cond: u32) -> bool {
        let n = self.flag(FLAG_N);
        let z = self.flag(FLAG_Z);
        let c = self.flag(FLAG_C);
        let v = self.flag(FLAG_V);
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
            0x9 => (!c) || z,
            0xA => n == v,
            0xB => n != v,
            0xC => (!z) && (n == v),
            0xD => z || (n != v),
            0xE => true,
            _ => false,
        }
    }

    #[inline(always)]
    pub fn set_nz(&mut self, res: u32) {
        self.cpsr = (self.cpsr & !(FLAG_N | FLAG_Z)) | (res & FLAG_N) | (if res == 0 { FLAG_Z } else { 0u32 });
    }

    #[inline(always)]
    pub fn set_c(&mut self, c: bool) {
        self.cpsr = if c { self.cpsr | FLAG_C } else { self.cpsr & !FLAG_C };
    }

    #[inline(always)]
    pub fn set_v(&mut self, v: bool) {
        self.cpsr = if v { self.cpsr | FLAG_V } else { self.cpsr & !FLAG_V };
    }

    #[inline]
    pub fn add_flags(&mut self, a: u32, b: u32, carry_in: u32, s: bool) -> u32 {
        let wide = (a as u64) + (b as u64) + (carry_in as u64);
        let result = wide as u32;
        if s {
            self.set_nz(result);
            self.set_c(wide > 0xFFFF_FFFFu64);
            self.set_v(((a ^ result) & (b ^ result) & 0x8000_0000u32) != 0);
        }
        result
    }

    #[inline]
    pub fn sub_flags(&mut self, a: u32, b: u32, carry_in: u32, s: bool) -> u32 {
        // a - b - (1 - carry_in); carry = no borrow
        let wide = (a as u64) + ((!b) as u64) + (carry_in as u64);
        let result = wide as u32;
        if s {
            self.set_nz(result);
            self.set_c(wide > 0xFFFF_FFFFu64);
            self.set_v(((a ^ b) & (a ^ result) & 0x8000_0000u32) != 0);
        }
        result
    }

    #[inline]
    pub fn shift_value(&self, kind: u32, value: u32, amount: u32, by_reg: bool, carry: &mut bool) -> u32 {
        // The barrel shifter. `by_reg` = amount from a register (only the low byte
        // counts, 0 = no shift); otherwise the 5-bit immediate with its 0 cases.
        match kind {
            0 => {
                // LSL
                if amount == 0 {
                    return value;
                }
                if amount < 32 {
                    *carry = ((value >> (32 - amount)) & 1) != 0;
                    return value << amount;
                }
                *carry = if amount == 32 { (value & 1) != 0 } else { false };
                0
            }
            1 => {
                // LSR
                let mut amt = amount;
                if amt == 0 {
                    if by_reg {
                        return value;
                    }
                    amt = 32;
                }
                if amt < 32 {
                    *carry = ((value >> (amt - 1)) & 1) != 0;
                    return value >> amt;
                }
                *carry = if amt == 32 { (value >> 31) != 0 } else { false };
                0
            }
            2 => {
                // ASR
                let mut amt = amount;
                if amt == 0 {
                    if by_reg {
                        return value;
                    }
                    amt = 32;
                }
                if amt < 32 {
                    *carry = ((value >> (amt - 1)) & 1) != 0;
                    return ((value as i32) >> amt) as u32;
                }
                *carry = (value >> 31) != 0;
                if *carry { 0xFFFF_FFFFu32 } else { 0 }
            }
            _ => {
                // ROR / RRX
                if amount == 0 {
                    if by_reg {
                        return value;
                    }
                    let c = (value & 1) != 0;
                    let result = (value >> 1) | (if self.flag(FLAG_C) { 0x8000_0000u32 } else { 0 });
                    *carry = c;
                    return result;
                }
                let amt = amount & 31;
                if amt == 0 {
                    *carry = (value >> 31) != 0;
                    return value;
                }
                let result = value.rotate_right(amt);
                *carry = (result >> 31) != 0;
                result
            }
        }
    }

    #[inline]
    pub fn reg_pc12(&self, idx: usize) -> u32 {
        // A register operand read during a register-specified shift: r15 reads +12.
        if idx == 15 { self.cur_pc + 12 } else { self.r[idx] }
    }

    // ---------------------------------------------------------------------------
    // ARM instructions

    #[inline(always)]
    pub fn arm_data_processing(&mut self, instr: u32) {
        let opcode = (instr >> 21) & 0xF;
        let s = (instr & (1u32 << 20)) != 0;
        let rn = ((instr >> 16) & 0xF) as usize;
        let rd = ((instr >> 12) & 0xF) as usize;
        let mut carry = self.flag(FLAG_C);
        let op2: u32;
        let op1: u32;
        if (instr & (1u32 << 25)) != 0 {
            let rot = ((instr >> 8) & 0xF) * 2;
            op2 = (instr & 0xFF).rotate_right(rot);
            if rot != 0 {
                carry = (op2 >> 31) != 0;
            }
            op1 = self.r[rn];
        } else {
            let rm = (instr & 0xF) as usize;
            let kind = (instr >> 5) & 3;
            if (instr & 0x10) != 0 {
                self.icycles += 1;
                let amount = self.reg_pc12(((instr >> 8) & 0xF) as usize) & 0xFF;
                op2 = self.shift_value(kind, self.reg_pc12(rm), amount, true, &mut carry);
                op1 = self.reg_pc12(rn);
            } else {
                op2 = self.shift_value(kind, self.r[rm], (instr >> 7) & 0x1F, false, &mut carry);
                op1 = self.r[rn];
            }
        }
        let cin = if self.flag(FLAG_C) { 1u32 } else { 0u32 };
        let res: u32;
        let mut write = true;
        let mut logical = false;
        match opcode {
            0x0 => {
                res = op1 & op2;
                logical = true;
            }
            0x1 => {
                res = op1 ^ op2;
                logical = true;
            }
            0x2 => res = self.sub_flags(op1, op2, 1, s && rd != 15),
            0x3 => res = self.sub_flags(op2, op1, 1, s && rd != 15),
            0x4 => res = self.add_flags(op1, op2, 0, s && rd != 15),
            0x5 => res = self.add_flags(op1, op2, cin, s && rd != 15),
            0x6 => res = self.sub_flags(op1, op2, cin, s && rd != 15),
            0x7 => res = self.sub_flags(op2, op1, cin, s && rd != 15),
            0x8 => {
                res = op1 & op2;
                logical = true;
                write = false;
            }
            0x9 => {
                res = op1 ^ op2;
                logical = true;
                write = false;
            }
            0xA => {
                res = self.sub_flags(op1, op2, 1, true);
                write = false;
            }
            0xB => {
                res = self.add_flags(op1, op2, 0, true);
                write = false;
            }
            0xC => {
                res = op1 | op2;
                logical = true;
            }
            0xD => {
                res = op2;
                logical = true;
            }
            0xE => {
                res = op1 & !op2;
                logical = true;
            }
            _ => {
                res = !op2;
                logical = true;
            }
        }
        if s && logical && (rd != 15 || !write) {
            self.set_nz(res);
            self.set_c(carry);
        }
        if write {
            if rd == 15 {
                if s {
                    self.restore_spsr();
                }
                self.jump(res);
            } else {
                self.r[rd] = res;
            }
        } else if rd == 15 && s {
            // TSTP/TEQP/CMPP/CMNP: legacy 26-bit forms; restore the PSR anyway
            self.restore_spsr();
        }
    }

    pub fn arm_mrs(&mut self, instr: u32) {
        let rd = ((instr >> 12) & 0xF) as usize;
        // User and System have no SPSR: reading it gives the CPSR
        self.r[rd] = if (instr & (1u32 << 22)) != 0 && bank_of(self.cpsr) != 0 { self.spsr } else { self.cpsr };
    }

    pub fn arm_msr<B: ArmBus>(&mut self, instr: u32) {
        // PSR bits that exist: NZCV, Q on ARMv5, and the control byte; mode bit 4
        // is wired high (no 26-bit modes on either core).
        let psr_bits = if B::ARMV5 { 0xF800_00FFu32 } else { 0xF000_00FFu32 };
        let mut value = if (instr & (1u32 << 25)) != 0 {
            (instr & 0xFF).rotate_right(((instr >> 8) & 0xF) * 2)
        } else {
            self.r[(instr & 0xF) as usize]
        };
        value |= 0x10;
        let mut mask = 0u32;
        if (instr & (1u32 << 19)) != 0 {
            mask |= 0xFF00_0000u32;
        }
        if (instr & (1u32 << 16)) != 0 {
            mask |= 0x0000_00FFu32;
        }
        mask &= psr_bits;
        if (instr & (1u32 << 22)) != 0 {
            if bank_of(self.cpsr) != 0 {
                self.spsr = (self.spsr & !mask) | (value & mask);
            }
        } else {
            if self.mode() == (CpuMode::Usr as u32) {
                mask &= 0xFF00_0000u32;
            }
            mask &= !FLAG_T;
            let v = (self.cpsr & !mask) | (value & mask);
            self.set_cpsr(v);
        }
    }

    #[inline]
    pub fn mul_cycles<B: ArmBus>(&mut self, rs: u32, extra: i64) {
        // ARM7: m cycles by the multiplier's significant bytes (+1 accumulate /
        // long). ARM9 (no early termination): 1, 2 for the long forms.
        if B::ARMV5 {
            self.icycles += 1 + extra.min(1);
        } else {
            let m: i64 = if (rs & 0xFFFF_FF00u32) == 0 || (rs & 0xFFFF_FF00u32) == 0xFFFF_FF00u32 {
                1
            } else if (rs & 0xFFFF_0000u32) == 0 || (rs & 0xFFFF_0000u32) == 0xFFFF_0000u32 {
                2
            } else if (rs & 0xFF00_0000u32) == 0 || (rs & 0xFF00_0000u32) == 0xFF00_0000u32 {
                3
            } else {
                4
            };
            self.icycles += m + extra;
        }
    }

    pub fn arm_multiply<B: ArmBus>(&mut self, instr: u32) {
        let rd = ((instr >> 16) & 0xF) as usize;
        let rn = ((instr >> 12) & 0xF) as usize;
        let rs = ((instr >> 8) & 0xF) as usize;
        let rm = (instr & 0xF) as usize;
        let s = (instr & (1u32 << 20)) != 0;
        let acc = (instr >> 21) & 1;
        let rsv = self.r[rs];
        self.mul_cycles::<B>(rsv, (acc as i64) + (((instr >> 23) & 1) as i64));
        match (instr >> 21) & 7 {
            0 | 1 => {
                // MUL / MLA
                let mut res = self.r[rm] * self.r[rs];
                if (instr & (1u32 << 21)) != 0 {
                    res += self.r[rn];
                }
                self.r[rd] = res;
                if s {
                    self.set_nz(res);
                }
            }
            4..=7 => {
                // UMULL UMLAL SMULL SMLAL (rd = hi, rn = lo)
                let signed = (instr & (1u32 << 22)) != 0;
                let mut res: u64 = if signed {
                    ((self.r[rm] as i32 as i64) * (self.r[rs] as i32 as i64)) as u64
                } else {
                    (self.r[rm] as u64) * (self.r[rs] as u64)
                };
                if (instr & (1u32 << 21)) != 0 {
                    res += ((self.r[rd] as u64) << 32) | (self.r[rn] as u64);
                }
                self.r[rn] = res as u32;
                self.r[rd] = (res >> 32) as u32;
                if s {
                    self.cpsr = (self.cpsr & !(FLAG_N | FLAG_Z))
                        | (if (res >> 63) != 0 { FLAG_N } else { 0 })
                        | (if res == 0 { FLAG_Z } else { 0 });
                }
            }
            _ => self.undefined_instr(),
        }
    }
}

impl Nds {
    pub fn arm_swap<B: ArmBus>(&mut self, instr: u32) {
        let rn = ((instr >> 16) & 0xF) as usize;
        let rd = ((instr >> 12) & 0xF) as usize;
        let rm = (instr & 0xF) as usize;
        let cpu = B::cpu(self);
        let a = cpu.r[rn];
        let src = cpu.r[rm];
        cpu.icycles += 1;
        if (instr & (1u32 << 22)) != 0 {
            let v = B::read8(self, a);
            B::write8(self, a, src as u8);
            B::cpu(self).r[rd] = v;
        } else {
            let v = B::read32(self, a & !3u32).rotate_right((a & 3) * 8);
            B::write32(self, a & !3u32, src);
            B::cpu(self).r[rd] = v;
        }
    }

    #[inline]
    pub fn load_word_rotated<B: ArmBus>(&mut self, a: u32) -> u32 {
        B::read32(self, a & !3u32).rotate_right((a & 3) * 8)
    }
}

impl ArmCpu {
    #[inline]
    pub fn write_reg_load<B: ArmBus>(&mut self, rd: usize, v: u32) {
        // A load into rd; r15 interworks on ARMv5.
        if rd == 15 {
            self.jump_load::<B>(v);
        } else {
            self.r[rd] = v;
        }
    }
}

impl Nds {
    /// A single load or store is about to make its data access. ARM7: a load
    /// adds its internal cycle (GBATEK: LDR 1S+1N+1I, STR 2N). ARM9: GBATEK's
    /// "DS Memory Timings" NDS9/DATA times are whole-instruction times ("STR
    /// 1S+1N (not 2N, and both in parallel)"), so the access overlaps the
    /// opcode's own cycle (`data_overlap`); the load interlock ("1L") is not
    /// charged, Assumed hidden (disp_cpu9time; docs/nds/accuracy.md section 7,
    /// docs/dev/oracles.md).
    #[inline(always)]
    pub fn single_access<B: ArmBus>(&mut self, load: bool) {
        if B::ARMV5 {
            B::data_overlap(self);
        } else {
            if load {
                B::cpu(self).icycles += 1;
            }
        }
    }

    #[inline(always)]
    pub fn arm_single_transfer<B: ArmBus>(&mut self, instr: u32) {
        let p = (instr & (1u32 << 24)) != 0;
        let u = (instr & (1u32 << 23)) != 0;
        let byt = (instr & (1u32 << 22)) != 0;
        let w = (instr & (1u32 << 21)) != 0;
        let load = (instr & (1u32 << 20)) != 0;
        let rn = ((instr >> 16) & 0xF) as usize;
        let rd = ((instr >> 12) & 0xF) as usize;
        let offset: u32 = if (instr & (1u32 << 25)) != 0 {
            let cpu = B::cpu(self);
            let mut carry = cpu.flag(FLAG_C);
            cpu.shift_value((instr >> 5) & 3, cpu.r[(instr & 0xF) as usize], (instr >> 7) & 0x1F, false, &mut carry)
        } else {
            instr & 0xFFF
        };
        let base = B::cpu(self).r[rn];
        let offset_addr = if u { base + offset } else { base - offset };
        let a = if p { offset_addr } else { base };
        self.single_access::<B>(load);
        if load {
            let v = if byt { B::read8(self, a) } else { self.load_word_rotated::<B>(a) };
            let cpu = B::cpu(self);
            if (!p || w) && rn != rd {
                cpu.r[rn] = offset_addr;
            }
            cpu.write_reg_load::<B>(rd, v);
        } else {
            let cpu = B::cpu(self);
            let v = if rd == 15 { cpu.cur_pc + 12 } else { cpu.r[rd] };
            if byt {
                B::write8(self, a, v as u8);
            } else {
                B::write32(self, a & !3u32, v);
            }
            if !p || w {
                B::cpu(self).r[rn] = offset_addr;
            }
        }
    }

    #[inline]
    pub fn arm_halfword_transfer<B: ArmBus>(&mut self, instr: u32) {
        let p = (instr & (1u32 << 24)) != 0;
        let u = (instr & (1u32 << 23)) != 0;
        let w = (instr & (1u32 << 21)) != 0;
        let load = (instr & (1u32 << 20)) != 0;
        let rn = ((instr >> 16) & 0xF) as usize;
        let rd = ((instr >> 12) & 0xF) as usize;
        let sh = (instr >> 5) & 3;
        let cpu = B::cpu(self);
        let offset = if (instr & (1u32 << 22)) != 0 {
            ((instr >> 4) & 0xF0) | (instr & 0xF)
        } else {
            cpu.r[(instr & 0xF) as usize]
        };
        let base = cpu.r[rn];
        let offset_addr = if u { base + offset } else { base - offset };
        let a = if p { offset_addr } else { base };
        let wb = !p || w;
        self.single_access::<B>(load);
        if load {
            let v: u32;
            match sh {
                1 => {
                    if B::ARMV5 {
                        v = B::read16(self, a & !1u32);
                    } else {
                        v = B::read16(self, a & !1u32).rotate_right((a & 1) * 8);
                    }
                }
                2 => {
                    v = B::read8(self, a) as u8 as i8 as i32 as u32;
                }
                _ => {
                    if B::ARMV5 {
                        v = B::read16(self, a & !1u32) as u16 as i16 as i32 as u32;
                    } else {
                        if (a & 1) != 0 {
                            v = B::read8(self, a) as u8 as i8 as i32 as u32;
                        } else {
                            v = B::read16(self, a) as u16 as i16 as i32 as u32;
                        }
                    }
                }
            }
            let cpu = B::cpu(self);
            if wb && rn != rd {
                cpu.r[rn] = offset_addr;
            }
            cpu.write_reg_load::<B>(rd, v);
        } else {
            match sh {
                1 => {
                    let cpu = B::cpu(self);
                    let v = if rd == 15 { cpu.cur_pc + 12 } else { cpu.r[rd] };
                    B::write16(self, a & !1u32, v as u16);
                    if wb {
                        B::cpu(self).r[rn] = offset_addr;
                    }
                }
                2 => {
                    // LDRD (ARMv5TE)
                    if B::ARMV5 {
                        if (rd & 1) != 0 {
                            B::cpu(self).undefined_instr();
                            return;
                        }
                        let lo = B::read32(self, a & !3u32);
                        let hi = B::read32(self, (a + 4) & !3u32);
                        let cpu = B::cpu(self);
                        if wb && rn != rd && rn != rd + 1 {
                            cpu.r[rn] = offset_addr;
                        }
                        cpu.r[rd] = lo;
                        cpu.write_reg_load::<B>(rd + 1, hi);
                    } else {
                        // ARM7TDMI: no transfer, no exception, but the base is written
                        // back (arm7wrestler, hardware-verified)
                        if wb {
                            B::cpu(self).r[rn] = offset_addr;
                        }
                    }
                }
                _ => {
                    // STRD
                    if B::ARMV5 {
                        if (rd & 1) != 0 {
                            B::cpu(self).undefined_instr();
                            return;
                        }
                        let v0 = B::cpu(self).r[rd];
                        B::write32(self, a & !3u32, v0);
                        let cpu = B::cpu(self);
                        let v1 = if rd + 1 == 15 { cpu.cur_pc + 12 } else { cpu.r[rd + 1] };
                        B::write32(self, (a + 4) & !3u32, v1);
                        if wb {
                            B::cpu(self).r[rn] = offset_addr;
                        }
                    } else {
                        if wb {
                            B::cpu(self).r[rn] = offset_addr; // as LDRD above
                        }
                    }
                }
            }
        }
    }

    #[inline]
    pub fn arm_block_transfer<B: ArmBus>(&mut self, instr: u32) {
        let p = (instr & (1u32 << 24)) != 0;
        let u = (instr & (1u32 << 23)) != 0;
        let s = (instr & (1u32 << 22)) != 0;
        let w = (instr & (1u32 << 21)) != 0;
        let load = (instr & (1u32 << 20)) != 0;
        let rn = ((instr >> 16) & 0xF) as usize;
        let mut list = instr & 0xFFFF;
        let mut count = list.count_ones();
        let base = B::cpu(self).r[rn];
        if list == 0 {
            // Empty list: ARMv4 transfers r15 and steps the base by 0x40; ARMv5
            // transfers nothing but still steps the base (GBATEK "ARM Opcodes:
            // Memory: Block Data Transfer").
            if !B::ARMV5 {
                list = 0x8000;
            }
            count = 16;
        }
        let start =
            if u { if p { base + 4 } else { base } } else { if p { base - count * 4 } else { base - count * 4 + 4 } };
        let new_base = if u { base + count * 4 } else { base - count * 4 };
        let rn_bit = 1u32 << rn;
        // S without a loaded r15: the user-bank registers are transferred, but the
        // base and its writeback stay in the current mode's bank.
        let user_bank = s && (!load || (list & 0x8000) == 0);
        let mut old_mode = 0u32;
        if user_bank {
            let cpu = B::cpu(self);
            old_mode = cpu.mode();
            cpu.switch_mode(CpuMode::Usr as u32);
            cpu.bank_xfer = old_mode != (CpuMode::Usr as u32);
        }
        let mut a = start;
        if load {
            B::cpu(self).icycles += 1;
            // Rb in the list with writeback: ARMv4 keeps the loaded value; ARMv5
            // writes back if Rb is the only register or not the last one (GBATEK).
            let mut wb = w;
            if (list & rn_bit) != 0 {
                if B::ARMV5 {
                    wb = w && (list == rn_bit || (list & !((rn_bit << 1) - 1)) != 0);
                } else {
                    wb = false;
                }
            }
            let mut pc_val = 0u32;
            for i in 0..16usize {
                if (list & (1u32 << i)) != 0 {
                    let v = B::read32(self, a & !3u32);
                    a += 4;
                    if i == 15 {
                        pc_val = v;
                    } else {
                        B::cpu(self).r[i] = v;
                    }
                }
            }
            let cpu = B::cpu(self);
            if user_bank {
                cpu.switch_mode(old_mode);
                cpu.bank_xfer = false;
            }
            if wb {
                cpu.r[rn] = new_base;
            }
            if (list & 0x8000) != 0 {
                if s {
                    cpu.restore_spsr();
                    cpu.jump(pc_val);
                } else {
                    cpu.jump_load::<B>(pc_val);
                }
            }
        } else {
            // ARMv4 stores the new base for Rb not first in the list; ARMv5 always
            // stores the old base.
            let first_bit = list & (!list + 1);
            for i in 0..16usize {
                if (list & (1u32 << i)) != 0 {
                    let cpu = B::cpu(self);
                    let mut v = if i == 15 { cpu.cur_pc + 12 } else { cpu.r[i] };
                    if !B::ARMV5 && i == rn && w && first_bit != rn_bit {
                        v = new_base;
                    }
                    B::write32(self, a & !3u32, v);
                    a += 4;
                }
            }
            let cpu = B::cpu(self);
            if user_bank {
                cpu.switch_mode(old_mode);
                cpu.bank_xfer = false;
            }
            if w {
                cpu.r[rn] = new_base;
            }
        }
    }
}

impl ArmCpu {
    #[inline(always)]
    pub fn arm_branch(&mut self, instr: u32) {
        let offset = (((instr << 8) as i32) >> 6) as u32;
        if (instr & (1u32 << 24)) != 0 {
            self.r[14] = self.cur_pc + 4;
        }
        let target = self.cur_pc + 8 + offset;
        self.jump(target);
    }

    pub fn arm_blx_imm(&mut self, instr: u32) {
        let offset = ((((instr << 8) as i32) >> 6) as u32) | ((instr >> 23) & 2);
        self.r[14] = self.cur_pc + 4;
        self.cpsr |= FLAG_T;
        self.next_pc = self.cur_pc + 8 + offset;
    }

    pub fn arm_bx<B: ArmBus>(&mut self, instr: u32) {
        let target = self.r[(instr & 0xF) as usize];
        if (instr & 0x20) != 0 {
            // BLX reg
            if B::ARMV5 {
                self.r[14] = self.cur_pc + 4;
            } else {
                self.undefined_instr();
                return;
            }
        }
        self.jump_interwork(target);
    }

    pub fn arm_clz(&mut self, instr: u32) {
        let v = self.r[(instr & 0xF) as usize];
        self.r[((instr >> 12) & 0xF) as usize] = if v == 0 { 32u32 } else { v.leading_zeros() };
    }

    #[inline]
    pub fn saturate(&mut self, v: i64) -> u32 {
        if v > (i32::MAX as i64) {
            self.cpsr |= FLAG_Q;
            return 0x7FFF_FFFFu32;
        }
        if v < (i32::MIN as i64) {
            self.cpsr |= FLAG_Q;
            return 0x8000_0000u32;
        }
        (v as u64) as u32
    }

    pub fn arm_qarith(&mut self, instr: u32) {
        let rn = ((instr >> 16) & 0xF) as usize;
        let rd = ((instr >> 12) & 0xF) as usize;
        let rm = (instr & 0xF) as usize;
        let a = self.r[rm] as i32 as i64;
        let mut b = self.r[rn] as i32 as i64;
        let op = (instr >> 21) & 3;
        if op >= 2 {
            b = self.saturate(b * 2) as i32 as i64;
        }
        self.r[rd] = if (op & 1) == 0 { self.saturate(a + b) } else { self.saturate(a - b) };
    }
}

#[inline]
pub fn half(v: u32, top: bool) -> i64 {
    (if top { v >> 16 } else { v }) as u16 as i16 as i64
}

impl ArmCpu {
    pub fn arm_signed_mul16(&mut self, instr: u32) {
        // SMLAxy / SMLAWy / SMULWy / SMLALxy / SMULxy (ARMv5TE)
        let rd = ((instr >> 16) & 0xF) as usize;
        let rn = ((instr >> 12) & 0xF) as usize;
        let rs = ((instr >> 8) & 0xF) as usize;
        let rm = (instr & 0xF) as usize;
        let x = (instr & 0x20) != 0;
        let y = (instr & 0x40) != 0;
        match (instr >> 21) & 3 {
            0 => {
                // SMLAxy
                let prod = half(self.r[rm], x) * half(self.r[rs], y);
                let acc = self.r[rn] as i32 as i64;
                let sum = prod + acc;
                if sum > (i32::MAX as i64) || sum < (i32::MIN as i64) {
                    self.cpsr |= FLAG_Q;
                }
                self.r[rd] = (sum as u64) as u32;
            }
            1 => {
                // SMLAWy / SMULWy
                let prod = ((self.r[rm] as i32 as i64) * half(self.r[rs], y)) >> 16;
                if x {
                    // SMULWy
                    self.r[rd] = (prod as u64) as u32;
                } else {
                    let sum = prod + (self.r[rn] as i32 as i64);
                    if sum > (i32::MAX as i64) || sum < (i32::MIN as i64) {
                        self.cpsr |= FLAG_Q;
                    }
                    self.r[rd] = (sum as u64) as u32;
                }
            }
            2 => {
                // SMLALxy (rd = hi, rn = lo)
                let prod = half(self.r[rm], x) * half(self.r[rs], y);
                let acc = (((self.r[rd] as u64) << 32) | (self.r[rn] as u64)) as i64;
                let res = (acc + prod) as u64;
                self.r[rn] = res as u32;
                self.r[rd] = (res >> 32) as u32;
            }
            _ => {
                // SMULxy
                self.r[rd] = ((half(self.r[rm], x) * half(self.r[rs], y)) as u64) as u32;
            }
        }
    }
}

impl Nds {
    pub fn arm_coproc_transfer<B: ArmBus>(&mut self, instr: u32) {
        let cp = (instr >> 8) & 0xF;
        if B::ARMV5 {
            if cp == 15 {
                let op1 = (instr >> 21) & 7;
                let cn = (instr >> 16) & 0xF;
                let rd = ((instr >> 12) & 0xF) as usize;
                let cm = instr & 0xF;
                let op2 = (instr >> 5) & 7;
                if (instr & (1u32 << 20)) != 0 {
                    let v = B::cp15_read(self, op1, cn, cm, op2);
                    let cpu = B::cpu(self);
                    if rd == 15 {
                        cpu.cpsr = (cpu.cpsr & 0x0FFF_FFFFu32) | (v & 0xF000_0000u32);
                    } else {
                        cpu.r[rd] = v;
                    }
                } else {
                    let cpu = B::cpu(self);
                    let v = if rd == 15 { cpu.cur_pc + 12 } else { cpu.r[rd] };
                    B::cp15_write(self, op1, cn, cm, op2, v);
                    B::cpu(self).attn = true; // wait for interrupt (C7,C0,4) halts
                }
                return;
            }
        } else {
            // ARM7TDMI: CP14 is the EmbeddedICE debug comms channel; with no debugger
            // attached reads are 0 and writes vanish. MRC p14 does not trap on the DS
            // (arm7wrestler); p15 and the rest are undefined.
            if cp == 14 {
                if (instr & (1u32 << 20)) != 0 {
                    let rd = ((instr >> 12) & 0xF) as usize;
                    let cpu = B::cpu(self);
                    if rd == 15 {
                        cpu.cpsr &= 0x0FFF_FFFFu32;
                    } else {
                        cpu.r[rd] = 0;
                    }
                }
                return;
            }
        }
        B::cpu(self).undefined_instr();
    }

    #[inline(always)]
    pub fn arm_dispatch<B: ArmBus>(&mut self, ki: u32) {
        // The ARM decode below the condition. The dispatch table's entries pass
        // the opcode with its index bits as constants (exec_arm_k).
        match (ki >> 25) & 7 {
            0 => {
                if (ki & 0x0FFF_FFD0u32) == 0x012F_FF10u32 {
                    B::cpu(self).arm_bx::<B>(ki);
                } else if (ki & 0x90) == 0x90 {
                    // multiplies, swaps, halfword/doubleword transfers
                    let sh = (ki >> 5) & 3;
                    if sh == 0 {
                        if (ki & 0x0100_0000u32) != 0 {
                            self.arm_swap::<B>(ki);
                        } else {
                            B::cpu(self).arm_multiply::<B>(ki);
                        }
                    } else {
                        self.arm_halfword_transfer::<B>(ki);
                    }
                } else if (ki & 0x0190_0000u32) == 0x0100_0000u32 {
                    // TST/TEQ/CMP/CMN without S: the miscellaneous instructions
                    if (ki & 0xF0) == 0 {
                        if (ki & 0x0020_0000u32) != 0 {
                            B::cpu(self).arm_msr::<B>(ki);
                        } else {
                            B::cpu(self).arm_mrs(ki);
                        }
                    } else {
                        if B::ARMV5 {
                            if (ki & 0x0FFF_0FF0u32) == 0x016F_0F10u32 {
                                B::cpu(self).arm_clz(ki);
                            } else if (ki & 0x0F90_00F0u32) == 0x0100_0050u32 {
                                B::cpu(self).arm_qarith(ki);
                            } else if (ki & 0x0FF0_00F0u32) == 0x0120_0070u32 {
                                let cpu = B::cpu(self);
                                let lr = cpu.cur_pc + 4;
                                cpu.exception(CpuMode::Abt, 0x0C, lr); // BKPT: prefetch abort
                            } else if (ki & 0x0F90_0090u32) == 0x0100_0080u32 {
                                B::cpu(self).arm_signed_mul16(ki);
                            } else {
                                B::cpu(self).undefined_instr();
                            }
                        } else {
                            // ARM7TDMI: CLZ/Q*/BKPT/BLX (bit 4 set) are undefined, the
                            // halfword multiplies (bit 7 set, bit 4 clear) execute as
                            // nothing (arm7wrestler, hardware-verified)
                            if (ki & 0x10) != 0 {
                                B::cpu(self).undefined_instr();
                            }
                        }
                    }
                } else {
                    B::cpu(self).arm_data_processing(ki);
                }
            }
            1 => {
                if (ki & 0x0190_0000u32) == 0x0100_0000u32 {
                    if (ki & 0x0020_0000u32) != 0 {
                        B::cpu(self).arm_msr::<B>(ki);
                    } else {
                        B::cpu(self).undefined_instr();
                    }
                } else {
                    B::cpu(self).arm_data_processing(ki);
                }
            }
            2 => self.arm_single_transfer::<B>(ki),
            3 => {
                if (ki & 0x10) != 0 {
                    B::cpu(self).undefined_instr();
                } else {
                    self.arm_single_transfer::<B>(ki);
                }
            }
            4 => self.arm_block_transfer::<B>(ki),
            5 => B::cpu(self).arm_branch(ki),
            6 => B::cpu(self).undefined_instr(), // LDC/STC: no coprocessor answers on the DS
            _ => {
                if (ki & 0x0100_0000u32) != 0 {
                    self.software_interrupt::<B>((ki >> 16) & 0xFF);
                } else if (ki & 0x10) != 0 {
                    self.arm_coproc_transfer::<B>(ki);
                } else {
                    B::cpu(self).undefined_instr();
                }
            }
        }
    }
}

/// The dispatch table's index: bits 27-20 and 7-4 (4096 entries)
pub const ARM_INDEX: u32 = 0x0FF0_00F0u32;

impl Nds {
    /// A dispatch table entry: the opcode bits in M (part of the index) are K
    /// for every opcode it is given, so they are compile-time constants.
    pub fn exec_arm_k<B: ArmBus, const K: u32, const M: u32>(&mut self, instr: u32) {
        self.arm_dispatch::<B>((instr & !M) | K);
    }
}

/// The index bits an entry fixes: all of them, except bits nothing decodes
/// there. `const fn`, called by lut.rs's table macro at compile time.
pub const fn arm_fixed(i: u32) -> u32 {
    match (i >> 9) & 7 {
        // bits 27-25
        5 => 0x0F00_0000u32,         // B / BL: the rest is the offset
        4 | 2 | 1 => 0x0FF0_0000u32, // LDM/STM, LDR/STR immediate, ALU immediate
        3 => 0x0FF0_0070u32,         // LDR/STR register: bit 7 is the shift amount
        0 => {
            // ALU register with an immediate shift (bit 4 clear): bit 7 is the
            // shift amount, unless the opcode is TST/TEQ/CMP/CMN without S
            // (miscellaneous space, which decodes bits 7-4)
            if (i & 1) == 0 && (i & 0x190) != 0x100 { 0x0FF0_0070u32 } else { ARM_INDEX }
        }
        _ => ARM_INDEX,
    }
}

// `macro arm_lut` is lut.rs's `nds_arm_lut!`.

impl Nds {
    #[inline(always)]
    pub fn execute_arm<B: ArmBus>(&mut self, instr: u32) {
        let cond = instr >> 28;
        if cond != 0xE && !B::cpu(self).cond_passed(cond) {
            if cond == 0xF {
                if B::ARMV5 {
                    // Unconditional space: BLX imm, PLD (a hint: nothing to do)
                    if (instr & 0x0E00_0000u32) == 0x0A00_0000u32 {
                        B::cpu(self).arm_blx_imm(instr);
                    } else if (instr & 0x0D70_F000u32) == 0x0550_F000u32 {
                    } else {
                        B::cpu(self).undefined_instr();
                    }
                } else {
                    B::cpu(self).undefined_instr();
                }
            }
            return;
        }
        B::arm_table()[(((instr >> 16) & 0xFF0) | ((instr >> 4) & 0xF)) as usize](self, instr);
    }

    // ---------------------------------------------------------------------------
    // Thumb instructions

    #[inline(always)]
    pub fn thumb_dispatch<B: ArmBus>(&mut self, instr: u32) {
        // Thumb decode and execute; the dispatch table's entries pass the opcode
        // with bits 15-6 as constants (see arm_dispatch).
        let pc4 = B::cpu(self).cur_pc + 4;
        match instr >> 11 {
            0..=2 => {
                // shift by immediate
                let cpu = B::cpu(self);
                let rd = (instr & 7) as usize;
                let rs = ((instr >> 3) & 7) as usize;
                let mut carry = cpu.flag(FLAG_C);
                let res = cpu.shift_value(instr >> 11, cpu.r[rs], (instr >> 6) & 0x1F, false, &mut carry);
                cpu.r[rd] = res;
                cpu.set_nz(res);
                cpu.set_c(carry);
            }
            3 => {
                // add/sub register or imm3
                let cpu = B::cpu(self);
                let rd = (instr & 7) as usize;
                let a = cpu.r[((instr >> 3) & 7) as usize];
                let b = if (instr & 0x400) != 0 { (instr >> 6) & 7 } else { cpu.r[((instr >> 6) & 7) as usize] };
                cpu.r[rd] =
                    if (instr & 0x200) != 0 { cpu.sub_flags(a, b, 1, true) } else { cpu.add_flags(a, b, 0, true) };
            }
            4..=7 => {
                // mov/cmp/add/sub imm8
                let cpu = B::cpu(self);
                let rd = ((instr >> 8) & 7) as usize;
                let imm = instr & 0xFF;
                match (instr >> 11) & 3 {
                    0 => {
                        cpu.r[rd] = imm;
                        cpu.set_nz(imm);
                    }
                    1 => {
                        let _ = cpu.sub_flags(cpu.r[rd], imm, 1, true);
                    }
                    2 => cpu.r[rd] = cpu.add_flags(cpu.r[rd], imm, 0, true),
                    _ => cpu.r[rd] = cpu.sub_flags(cpu.r[rd], imm, 1, true),
                }
            }
            8 => {
                let cpu = B::cpu(self);
                if (instr & 0x400) == 0 {
                    // ALU ops
                    let rd = (instr & 7) as usize;
                    let rs = cpu.r[((instr >> 3) & 7) as usize];
                    let d = cpu.r[rd];
                    let cin = if cpu.flag(FLAG_C) { 1u32 } else { 0u32 };
                    let mut carry = cpu.flag(FLAG_C);
                    match (instr >> 6) & 0xF {
                        0x0 => {
                            cpu.r[rd] = d & rs;
                            cpu.set_nz(cpu.r[rd]);
                        }
                        0x1 => {
                            cpu.r[rd] = d ^ rs;
                            cpu.set_nz(cpu.r[rd]);
                        }
                        0x2 | 0x3 | 0x4 | 0x7 => {
                            let kind = match (instr >> 6) & 0xF {
                                0x2 => 0u32,
                                0x3 => 1u32,
                                0x4 => 2u32,
                                _ => 3u32,
                            };
                            cpu.icycles += 1;
                            let res = cpu.shift_value(kind, d, rs & 0xFF, true, &mut carry);
                            cpu.r[rd] = res;
                            cpu.set_nz(res);
                            cpu.set_c(carry);
                        }
                        0x5 => cpu.r[rd] = cpu.add_flags(d, rs, cin, true),
                        0x6 => cpu.r[rd] = cpu.sub_flags(d, rs, cin, true),
                        0x8 => cpu.set_nz(d & rs),
                        0x9 => cpu.r[rd] = cpu.sub_flags(0, rs, 1, true),
                        0xA => {
                            let _ = cpu.sub_flags(d, rs, 1, true);
                        }
                        0xB => {
                            let _ = cpu.add_flags(d, rs, 0, true);
                        }
                        0xC => {
                            cpu.r[rd] = d | rs;
                            cpu.set_nz(cpu.r[rd]);
                        }
                        0xD => {
                            cpu.mul_cycles::<B>(d, 0);
                            cpu.r[rd] = d * rs;
                            cpu.set_nz(cpu.r[rd]);
                        }
                        0xE => {
                            cpu.r[rd] = d & !rs;
                            cpu.set_nz(cpu.r[rd]);
                        }
                        _ => {
                            cpu.r[rd] = !rs;
                            cpu.set_nz(cpu.r[rd]);
                        }
                    }
                } else {
                    // hi register ops / BX / BLX
                    let rd = ((instr & 7) | ((instr >> 4) & 8)) as usize;
                    let rs = ((instr >> 3) & 0xF) as usize;
                    let sv = if rs == 15 { pc4 } else { cpu.r[rs] };
                    match (instr >> 8) & 3 {
                        0 => {
                            let res = (if rd == 15 { pc4 } else { cpu.r[rd] }) + sv;
                            if rd == 15 { cpu.jump(res) } else { cpu.r[rd] = res }
                        }
                        1 => {
                            let _ = cpu.sub_flags(if rd == 15 { pc4 } else { cpu.r[rd] }, sv, 1, true);
                        }
                        2 => {
                            if rd == 15 {
                                cpu.jump(sv)
                            } else {
                                cpu.r[rd] = sv
                            }
                        }
                        _ => {
                            if (instr & 0x80) != 0 {
                                if B::ARMV5 {
                                    cpu.r[14] = (cpu.cur_pc + 2) | 1;
                                } else {
                                    cpu.undefined_instr();
                                    return;
                                }
                            }
                            cpu.jump_interwork(sv);
                        }
                    }
                }
            }
            9 => {
                // LDR pc-relative
                self.single_access::<B>(true);
                let rd = ((instr >> 8) & 7) as usize;
                let v = self.load_word_rotated::<B>((pc4 & !3u32) + (instr & 0xFF) * 4);
                B::cpu(self).r[rd] = v;
            }
            10 | 11 => {
                // load/store register offset
                let rd = (instr & 7) as usize;
                let cpu = B::cpu(self);
                let a = cpu.r[((instr >> 3) & 7) as usize] + cpu.r[((instr >> 6) & 7) as usize];
                self.single_access::<B>(((instr >> 9) & 7) >= 3);
                match (instr >> 9) & 7 {
                    0 => {
                        let v = B::cpu(self).r[rd];
                        B::write32(self, a & !3u32, v);
                    }
                    1 => {
                        let v = B::cpu(self).r[rd];
                        B::write16(self, a & !1u32, v as u16);
                    }
                    2 => {
                        let v = B::cpu(self).r[rd];
                        B::write8(self, a, v as u8);
                    }
                    3 => {
                        let v = B::read8(self, a) as u8 as i8 as i32 as u32;
                        B::cpu(self).r[rd] = v;
                    }
                    4 => {
                        let v = self.load_word_rotated::<B>(a);
                        B::cpu(self).r[rd] = v;
                    }
                    5 => {
                        let v = if B::ARMV5 {
                            B::read16(self, a & !1u32)
                        } else {
                            B::read16(self, a & !1u32).rotate_right((a & 1) * 8)
                        };
                        B::cpu(self).r[rd] = v;
                    }
                    6 => {
                        let v = B::read8(self, a);
                        B::cpu(self).r[rd] = v;
                    }
                    _ => {
                        let v = if B::ARMV5 {
                            B::read16(self, a & !1u32) as u16 as i16 as i32 as u32
                        } else {
                            if (a & 1) != 0 {
                                B::read8(self, a) as u8 as i8 as i32 as u32
                            } else {
                                B::read16(self, a) as u16 as i16 as i32 as u32
                            }
                        };
                        B::cpu(self).r[rd] = v;
                    }
                }
            }
            12..=15 => {
                // load/store immediate offset
                let rd = (instr & 7) as usize;
                let base = B::cpu(self).r[((instr >> 3) & 7) as usize];
                let off = (instr >> 6) & 0x1F;
                let byt = (instr & 0x1000) != 0;
                let a = if byt { base + off } else { base + off * 4 };
                self.single_access::<B>((instr & 0x800) != 0);
                if (instr & 0x800) != 0 {
                    let v = if byt { B::read8(self, a) } else { self.load_word_rotated::<B>(a) };
                    B::cpu(self).r[rd] = v;
                } else {
                    let v = B::cpu(self).r[rd];
                    if byt {
                        B::write8(self, a, v as u8);
                    } else {
                        B::write32(self, a & !3u32, v);
                    }
                }
            }
            16 | 17 => {
                // STRH/LDRH imm
                let rd = (instr & 7) as usize;
                let a = B::cpu(self).r[((instr >> 3) & 7) as usize] + ((instr >> 6) & 0x1F) * 2;
                self.single_access::<B>((instr & 0x800) != 0);
                if (instr & 0x800) != 0 {
                    let v = if B::ARMV5 {
                        B::read16(self, a & !1u32)
                    } else {
                        B::read16(self, a & !1u32).rotate_right((a & 1) * 8)
                    };
                    B::cpu(self).r[rd] = v;
                } else {
                    let v = B::cpu(self).r[rd];
                    B::write16(self, a & !1u32, v as u16);
                }
            }
            18 | 19 => {
                // SP-relative
                let rd = ((instr >> 8) & 7) as usize;
                let a = B::cpu(self).r[13] + (instr & 0xFF) * 4;
                self.single_access::<B>((instr & 0x800) != 0);
                if (instr & 0x800) != 0 {
                    let v = self.load_word_rotated::<B>(a);
                    B::cpu(self).r[rd] = v;
                } else {
                    let v = B::cpu(self).r[rd];
                    B::write32(self, a & !3u32, v);
                }
            }
            20 | 21 => {
                // ADD rd, pc/sp, imm
                let cpu = B::cpu(self);
                let rd = ((instr >> 8) & 7) as usize;
                cpu.r[rd] = (if (instr & 0x800) != 0 { cpu.r[13] } else { pc4 & !3u32 }) + (instr & 0xFF) * 4;
            }
            22 | 23 => {
                if (instr & 0x0F00) == 0x0000 {
                    // ADD sp, ±imm7
                    let cpu = B::cpu(self);
                    let off = (instr & 0x7F) * 4;
                    cpu.r[13] = if (instr & 0x80) != 0 { cpu.r[13] - off } else { cpu.r[13] + off };
                } else if (instr & 0x0600) == 0x0400 {
                    // PUSH/POP
                    let list = instr & 0xFF;
                    let r = (instr & 0x100) != 0;
                    if (instr & 0x800) != 0 {
                        // POP
                        B::cpu(self).icycles += 1;
                        let mut a = B::cpu(self).r[13];
                        for i in 0..8usize {
                            if (list & (1u32 << i)) != 0 {
                                let v = B::read32(self, a & !3u32);
                                B::cpu(self).r[i] = v;
                                a += 4;
                            }
                        }
                        if r {
                            let v = B::read32(self, a & !3u32);
                            B::cpu(self).jump_load::<B>(v);
                            a += 4;
                        }
                        B::cpu(self).r[13] = a;
                    } else {
                        let nn = (list.count_ones()) + (if r { 1u32 } else { 0u32 });
                        let mut a = B::cpu(self).r[13] - nn * 4;
                        B::cpu(self).r[13] = a;
                        for i in 0..8usize {
                            if (list & (1u32 << i)) != 0 {
                                let v = B::cpu(self).r[i];
                                B::write32(self, a & !3u32, v);
                                a += 4;
                            }
                        }
                        if r {
                            let v = B::cpu(self).r[14];
                            B::write32(self, a & !3u32, v);
                        }
                    }
                } else if (instr & 0x0F00) == 0x0E00 {
                    let cpu = B::cpu(self);
                    if B::ARMV5 {
                        let lr = cpu.cur_pc + 4;
                        cpu.exception(CpuMode::Abt, 0x0C, lr); // BKPT
                    } else {
                        cpu.undefined_instr();
                    }
                } else {
                    B::cpu(self).undefined_instr();
                }
            }
            24 | 25 => {
                // LDMIA/STMIA
                let rb = ((instr >> 8) & 7) as usize;
                let list = instr & 0xFF;
                let mut a = B::cpu(self).r[rb];
                if list == 0 {
                    if B::ARMV5 {
                        B::cpu(self).r[rb] = a + 0x40;
                    } else {
                        if (instr & 0x800) != 0 {
                            let v = B::read32(self, a & !3u32);
                            B::cpu(self).jump(v);
                        } else {
                            let v = B::cpu(self).cur_pc + 6;
                            B::write32(self, a & !3u32, v);
                        }
                        B::cpu(self).r[rb] = a + 0x40;
                    }
                    return;
                }
                let nn = list.count_ones();
                if (instr & 0x800) != 0 {
                    B::cpu(self).icycles += 1;
                    for i in 0..8usize {
                        if (list & (1u32 << i)) != 0 {
                            let v = B::read32(self, a & !3u32);
                            B::cpu(self).r[i] = v;
                            a += 4;
                        }
                    }
                    // no writeback when rb is loaded, ARMv5 included (GBATEK)
                    if (list & (1u32 << rb)) == 0 {
                        B::cpu(self).r[rb] = a;
                    }
                } else {
                    let mut first = true;
                    for i in 0..8usize {
                        if (list & (1u32 << i)) != 0 {
                            let cpu = B::cpu(self);
                            let mut v = cpu.r[i];
                            if !B::ARMV5 && i == rb && !first {
                                v = cpu.r[rb] + nn * 4;
                            }
                            B::write32(self, a & !3u32, v);
                            a += 4;
                            first = false;
                        }
                    }
                    B::cpu(self).r[rb] = a;
                }
            }
            26 | 27 => {
                // conditional branch / SWI
                let cond = (instr >> 8) & 0xF;
                if cond == 0xF {
                    self.software_interrupt::<B>(instr & 0xFF);
                } else if cond == 0xE {
                    B::cpu(self).undefined_instr();
                } else if B::cpu(self).cond_passed(cond) {
                    B::cpu(self).jump(pc4 + (((instr & 0xFF) as u8 as i8 as i32) * 2) as u32);
                }
            }
            28 => {
                // B
                B::cpu(self).jump(pc4 + (((instr << 21) as i32) >> 20) as u32);
            }
            29 => {
                // BLX suffix (ARMv5)
                let cpu = B::cpu(self);
                if B::ARMV5 {
                    if (instr & 1) != 0 {
                        cpu.undefined_instr();
                        return;
                    }
                    let target = (cpu.r[14] + (instr & 0x7FF) * 2) & !3u32;
                    cpu.r[14] = (cpu.cur_pc + 2) | 1;
                    cpu.cpsr &= !FLAG_T;
                    cpu.next_pc = target;
                } else {
                    cpu.undefined_instr();
                }
            }
            30 => {
                // BL prefix
                B::cpu(self).r[14] = pc4 + (((instr << 21) as i32) >> 9) as u32;
            }
            _ => {
                // BL suffix
                let cpu = B::cpu(self);
                let target = cpu.r[14] + (instr & 0x7FF) * 2;
                cpu.r[14] = (cpu.cur_pc + 2) | 1;
                cpu.jump(target);
            }
        }
    }
}

impl Nds {
    /// A Thumb dispatch table entry: the bits in M are K (see exec_arm_k).
    pub fn exec_thumb_k<B: ArmBus, const K: u32, const M: u32>(&mut self, instr: u32) {
        self.thumb_dispatch::<B>((instr & !M) | K);
    }
}

/// The index bits a Thumb entry fixes (see arm_fixed). `const fn`,
/// called by lut.rs's table macro at compile time.
pub const fn thumb_fixed(i: u32) -> u32 {
    let top = i >> 5; // bits 15-11
    match top {
        3 => 0xFE00u32,                 // ADD/SUB: bits 10-9
        8 => 0xFFC0u32,                 // ALU ops (bits 9-6), hi-register ops and BX/BLX
        10 | 11 => 0xFE00u32,           // LDR/STR register offset: bits 11-9
        22 | 23 | 26 | 27 => 0xFF00u32, // ADD SP / PUSH / POP / BKPT, conditional branch / SWI
        _ => 0xF800u32,
    }
}

// `macro thumb_lut` and `template dispatch_tables` are lut.rs's
// `nds_thumb_lut!` and the `ARM_TABLE9/7`, `THUMB_TABLE9/7` statics that
// bus9.rs / bus7.rs return from `ArmBus::arm_table` / `thumb_table`.

impl Nds {
    #[inline(always)]
    pub fn execute_thumb<B: ArmBus>(&mut self, instr: u32) {
        B::thumb_table()[(instr >> 6) as usize](self, instr);
    }
}

// ---------------------------------------------------------------------------
// Run loop

impl ArmCpu {
    #[inline(never)]
    pub fn trace_instr(&mut self, instr: u32) {
        self.trace -= 1;
        let mut line = format!("{:08X}: ", self.cur_pc)
            + &(if self.thumb() { format!("    {:04X}", instr & 0xFFFF) } else { format!("{:08X}", instr) });
        for i in 0..15 {
            line.push_str(&format!(" {:08X}", self.r[i]));
        }
        line.push_str(&format!(" {:08X}", self.cpsr));
        echo!("{}", line);
    }

    #[inline(never)]
    pub fn take_abort(&mut self, a: u32) {
        // ARM946E-S aborts (protection unit, GBATEK "ARM CP15 Protection Unit"):
        // a refused fetch takes the prefetch abort instead of running the opcode
        // (lr = opcode + 4), a refused data access the data abort after it
        // (lr = opcode + 8 in both states: the ARM ARM's exception table). The
        // refused access did nothing, but a base register the opcode wrote back
        // stays written: the ARM9's base-restored abort model is not modelled.
        self.count_exc();
        if self.abort == ABORT_PREFETCH {
            self.exception(CpuMode::Abt, 0x0C, a + 4);
        } else {
            self.exception(CpuMode::Abt, 0x10, a + 8);
        }
        self.abort = 0;
    }
}

impl Nds {
    #[inline(always)]
    pub fn exec_one<B: ArmBus, const TRACED: bool>(&mut self) {
        // Fetch, execute and time the opcode at next_pc.
        let a = B::cpu(self).next_pc;
        B::cpu(self).cur_pc = a;
        if B::cpu(self).thumb() {
            let instr = B::fetch16(self, a);
            let cpu = B::cpu(self);
            if TRACED && cpu.trace > 0 {
                cpu.trace_instr(instr);
            }
            cpu.next_pc = a + 2;
            cpu.r[15] = a + 4;
            if B::ARMV5 {
                if cpu.abort == 0 {
                    self.execute_thumb::<B>(instr);
                }
            } else {
                self.execute_thumb::<B>(instr);
            }
        } else {
            let instr = B::fetch32(self, a);
            let cpu = B::cpu(self);
            if TRACED && cpu.trace > 0 {
                cpu.trace_instr(instr);
            }
            cpu.next_pc = a + 4;
            cpu.r[15] = a + 8;
            if B::ARMV5 {
                if cpu.abort == 0 {
                    self.execute_arm::<B>(instr);
                }
            } else {
                self.execute_arm::<B>(instr);
            }
        }
        if B::ARMV5 && B::cpu(self).abort != 0 {
            B::cpu(self).take_abort(a);
        }
        let cpu = B::cpu(self);
        cpu.instr_count += 1;
        // an ARM7 cycle is two master cycles, an ARM9 cycle one
        let ic = if B::ARMV5 { cpu.icycles } else { cpu.icycles * 2 };
        cpu.icycles = 0;
        let base_cycles = cpu.base_cycles;
        let spent = base_cycles + B::access_cycles(self) + ic;
        B::cpu(self).cycles += spent;
    }

    #[inline]
    pub fn cpu_step<B: ArmBus>(&mut self) {
        // One opcode, the IRQ line checked first.
        if B::irq_line(self) && (B::cpu(self).cpsr & FLAG_I) == 0 {
            let cpu = B::cpu(self);
            let lr = cpu.next_pc + 4;
            cpu.exception(CpuMode::Irq, 0x18, lr);
        }
        self.exec_one::<B, true>();
    }
}

// ---------------------------------------------------------------------------
// Idle-loop skipping: the proof, the epochs and what it misses are in
// docs/nds/perf.md, "Idle-loop skipping". Output with skipping on must equal
// output with it off (DINGBAT_NDS_NO_SKIP=1), byte for byte.

pub const WL_OTHER: i32 = 32; // arrivals at other heads before the watched one is given up
pub const WL_TRIES: i32 = 32; // arrivals compared with one snapshot before a new one is taken
pub const WL_FAILS: i32 = 16; // visits in a row finding work before the CPU stops watching
// Longer or growing cool-downs missed SoulSilver's waits (docs/nds/perf.md).
pub const WL_COLD: i32 = 256; // for this many backward branches

impl ArmCpu {
    #[inline]
    pub fn cool_down(&mut self) {
        self.wl_fails += 1;
        if self.wl_fails >= WL_FAILS {
            self.wl_fails = 0;
            self.wl_cold = WL_COLD;
            self.wl_have = false;
        }
    }
}

impl Nds {
    /// Called by the bus as it fetches the target of a backward branch (the loop
    /// head), before the fetch changes its timing state.
    #[inline(never)]
    pub fn loop_edge<B: ArmBus>(&mut self) {
        let head = B::cpu(self).cur_pc;
        if head != B::cpu(self).wl_head {
            let cpu = B::cpu(self);
            cpu.wl_other += 1;
            if cpu.wl_other < WL_OTHER && cpu.trace == 0 {
                return;
            }
            // the watched head is no longer visited: watch this one
            cpu.wl_head = head;
            cpu.wl_other = 0;
            let e = B::idle_epoch(self) + B::cpu(self).wl_bump;
            B::cpu(self).wl_epoch = e;
            let ev = B::ev_epoch(self);
            B::cpu(self).wl_ev = ev;
            B::clear_dev(self);
            let cpu = B::cpu(self);
            cpu.wl_have = false;
            cpu.wl_idle = false;
            return;
        }
        B::cpu(self).wl_other = 0;
        let epoch = B::idle_epoch(self) + B::cpu(self).wl_bump;
        if epoch != B::cpu(self).wl_epoch
            || (B::dev_read(self) && B::ev_epoch(self) != B::cpu(self).wl_ev)
            || B::cpu(self).trace > 0
        {
            // something was touched since the last visit: start over from here
            B::cpu(self).wl_epoch = epoch;
            let ev = B::ev_epoch(self);
            B::cpu(self).wl_ev = ev;
            B::clear_dev(self);
            let cpu = B::cpu(self);
            cpu.wl_have = false;
            cpu.wl_idle = false;
            cpu.cool_down();
            return;
        }
        let sig = B::idle_sig(self);
        let cpu = B::cpu(self);
        if cpu.wl_have && cpu.wl_tries < WL_TRIES {
            let mut same = cpu.cpsr == cpu.wl_cpsr && cpu.spsr == cpu.wl_spsr && sig == cpu.wl_sig;
            if same {
                for i in 0..15 {
                    if cpu.r[i] != cpu.wl_regs[i] {
                        same = false;
                        break;
                    }
                }
            }
            if !same {
                cpu.wl_tries += 1;
                cpu.wl_idle = false;
                cpu.cool_down();
                return;
            }
            // back where the snapshot was taken, nothing touched: skip the whole
            // repeats that fit
            cpu.wl_idle = true;
            cpu.wl_fails = 0;
            let period = cpu.cycles - cpu.wl_cycles;
            if period > 0 {
                let k = (cpu.wl_until - 1 - cpu.cycles) / period;
                if k > 0 {
                    cpu.instr_count += (k as u64) * (cpu.instr_count - cpu.wl_instrs);
                    cpu.cycles += k * period;
                    cpu.wl_skipped += k * period;
                }
            }
        } else {
            // no snapshot since the last touch (or it never came round again): take one
            for i in 0..15 {
                cpu.wl_regs[i] = cpu.r[i];
            }
            cpu.wl_cpsr = cpu.cpsr;
            cpu.wl_spsr = cpu.spsr;
            cpu.wl_sig = sig;
            cpu.wl_have = true;
            cpu.wl_tries = 0;
            cpu.wl_idle = false;
        }
        cpu.wl_cycles = cpu.cycles;
        cpu.wl_instrs = cpu.instr_count;
    }

    /// In a loop whose last pass was a no-op, with nothing touched since.
    #[inline]
    pub fn idle_now<B: ArmBus>(&mut self) -> bool {
        B::cpu(self).wl_idle
            && B::idle_epoch(self) + B::cpu(self).wl_bump == B::cpu(self).wl_epoch
            && (!B::dev_read(self) || B::ev_epoch(self) == B::cpu(self).wl_ev)
    }

    /// Execute until the CPU's clock reaches `until` (master cycles).
    pub fn run<B: ArmBus>(&mut self, until: i64) {
        let mut until = until;
        B::cpu(self).wl_until = until;
        if B::cpu(self).trace > 0 {
            while B::cpu(self).cycles < until {
                if B::cpu(self).halted {
                    if B::irq_wake(self) {
                        B::cpu(self).halted = false;
                    } else {
                        B::cpu(self).cycles = until;
                        return;
                    }
                }
                self.cpu_step::<B>();
            }
            return;
        }
        B::cpu(self).attn = true;
        while B::cpu(self).cycles < until {
            if B::cpu(self).attn {
                B::cpu(self).attn = false;
                // the machine may end a long run early (nds slice_cut)
                let cut = B::slice_cut(self);
                if cut < until {
                    until = cut;
                    B::cpu(self).wl_until = cut;
                    if B::cpu(self).cycles >= until {
                        break;
                    }
                }
                if B::cpu(self).halted {
                    if B::irq_wake(self) {
                        B::cpu(self).halted = false;
                    } else {
                        B::cpu(self).cycles = until;
                        return;
                    }
                }
                if B::irq_line(self) && (B::cpu(self).cpsr & FLAG_I) == 0 {
                    let cpu = B::cpu(self);
                    let lr = cpu.next_pc + 4;
                    cpu.exception(CpuMode::Irq, 0x18, lr);
                }
            }
            self.exec_one::<B, false>();
        }
    }
}

impl ArmCpu {
    pub fn reg_dump(&self) -> String {
        let mut result = String::new();
        for i in 0..16 {
            result.push_str(&format!("r{}={:08X} ", i, if i == 15 { self.next_pc } else { self.r[i] }));
        }
        result.push_str(&format!("cpsr={:08X}", self.cpsr));
        result
    }
}
