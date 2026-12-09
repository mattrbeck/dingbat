//! Port of src/dingbat/nds/arm/cpu.nim.
//!
//! PORT: Nim's `ArmCpu[B]` procs become, by what they use: `fn f<B:
//! ArmBus>(n: &mut Nds, ..)` when they reach the bus (directly or through a
//! callee; `cpu.` -> `B::cpu(n).`), `fn f<B: ArmBus>(cpu: &mut ArmCpu, ..)`
//! when they only test `armv5(B)`, and `fn f(cpu: &mut ArmCpu, ..)` (`&ArmCpu`
//! for readers) otherwise. `CpuMode`, `IdleSig`, `ArmCpu`, `ArmExec` are in
//! types.rs. The `arm_lut` / `thumb_lut` macros and `dispatch_tables` are
//! lut.rs's `nds_arm_lut!` / `nds_thumb_lut!` (expanded in bus9.rs / bus7.rs).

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
pub fn bank_of(mode: u32) -> isize {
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
    let mut result = ArmCpu { base_cycles: base_cycles, ..ArmCpu::default() };
    result.cpsr = (mSVC as u32) | FLAG_I | FLAG_F;
    result
}

#[inline(always)]
pub fn thumb(cpu: &ArmCpu) -> bool {
    (cpu.cpsr & FLAG_T) != 0
}
#[inline(always)]
pub fn flag(cpu: &ArmCpu, f: u32) -> bool {
    (cpu.cpsr & f) != 0
}

#[inline]
pub fn mode(cpu: &ArmCpu) -> u32 {
    cpu.cpsr & 0x1F
}

pub fn switch_mode(cpu: &mut ArmCpu, new_mode: u32) {
    let old_mode = cpu.cpsr & 0x1F;
    let nm = new_mode & 0x1F;
    if old_mode == nm {
        return;
    }
    cpu.wl_bump += 1;
    let ob = bank_of(old_mode) as usize;
    let nb = bank_of(nm) as usize;
    if old_mode == (mFIQ as u32) || nm == (mFIQ as u32) {
        if old_mode == (mFIQ as u32) {
            for i in 0..=4 {
                cpu.fiq_r8_12[i] = cpu.r[8 + i];
                cpu.r[8 + i] = cpu.usr_r8_12[i];
            }
        }
        if nm == (mFIQ as u32) {
            for i in 0..=4 {
                cpu.usr_r8_12[i] = cpu.r[8 + i];
                cpu.r[8 + i] = cpu.fiq_r8_12[i];
            }
        }
    }
    if ob != nb {
        cpu.bank_sp_lr[ob][0] = cpu.r[13];
        cpu.bank_sp_lr[ob][1] = cpu.r[14];
        cpu.spsr_bank[ob] = cpu.spsr;
        cpu.r[13] = cpu.bank_sp_lr[nb][0];
        cpu.r[14] = cpu.bank_sp_lr[nb][1];
        cpu.spsr = if nb == 0 { cpu.cpsr } else { cpu.spsr_bank[nb] };
    }
    cpu.cpsr = (cpu.cpsr & !0x1Fu32) | nm;
}

pub fn set_cpsr(cpu: &mut ArmCpu, v: u32) {
    switch_mode(cpu, v & 0x1F);
    cpu.cpsr = v;
    cpu.attn = true; // the I bit may have changed
}

pub fn set_mode_sp(cpu: &mut ArmCpu, mode: CpuMode, sp: u32) {
    // Boot helper: the banked r13 of `mode`, whatever mode the CPU is in.
    let b = bank_of(mode as u32);
    if b == bank_of(cpu.cpsr) {
        cpu.r[13] = sp;
    } else {
        cpu.bank_sp_lr[b as usize][0] = sp;
    }
}

#[inline]
pub fn jump(cpu: &mut ArmCpu, target: u32) {
    // Branch in the current state.
    cpu.next_pc = if thumb(cpu) { target & !1u32 } else { target & !3u32 };
}

#[inline]
pub fn jump_interwork(cpu: &mut ArmCpu, target: u32) {
    // BX semantics: bit 0 selects Thumb.
    if (target & 1) != 0 {
        cpu.cpsr = cpu.cpsr | FLAG_T;
        cpu.next_pc = target & !1u32;
    } else {
        cpu.cpsr = cpu.cpsr & !FLAG_T;
        cpu.next_pc = target & !3u32;
    }
}

#[inline]
pub fn jump_load<B: ArmBus>(cpu: &mut ArmCpu, target: u32) {
    // A load into r15 (LDR, LDM, POP): ARMv5 interworks unless CP15 control
    // bit 15 is set; ARMv4 stays in the current state.
    if B::ARMV5 {
        if cpu.no_load_interwork {
            jump(cpu, target)
        } else {
            jump_interwork(cpu, target)
        }
    } else {
        jump(cpu, target);
    }
}

pub fn exception(cpu: &mut ArmCpu, mode: CpuMode, vector: u32, lr: u32) {
    let old = cpu.cpsr;
    cpu.wl_bump += 1;
    switch_mode(cpu, mode as u32);
    cpu.spsr = old;
    cpu.r[14] = lr;
    cpu.cpsr = (cpu.cpsr & !FLAG_T) | FLAG_I;
    if mode == mFIQ {
        cpu.cpsr = cpu.cpsr | FLAG_F;
    }
    cpu.next_pc = cpu.vector_base + vector;
}

#[inline(never)]
pub fn count_exc(cpu: &mut ArmCpu) {
    // Undefined-instruction and abort exceptions, for the sweep's crash check.
    cpu.exc_count += 1;
    cpu.exc_pc = cpu.cur_pc;
}

pub fn undefined_instr(cpu: &mut ArmCpu) {
    // PORT: `when defined(ndstrace) or not defined(release)` -> debug_assertions
    if cfg!(debug_assertions) {
        eprintln!(
            "nds cpu: undefined instruction at 0x{:08X}{}",
            cpu.cur_pc,
            if thumb(cpu) { " (thumb)" } else { "" }
        );
    }
    count_exc(cpu);
    let lr = cpu.next_pc;
    exception(cpu, mUND, 0x04, lr);
}

pub fn software_interrupt<B: ArmBus>(n: &mut Nds, comment: u32) {
    let cpu = B::cpu(n);
    cpu.wl_bump += 1;
    cpu.attn = true; // an HLE SWI may halt or write I/O
    if B::swi_hook(n, comment) {
        return;
    }
    let cpu = B::cpu(n);
    let lr = cpu.next_pc;
    exception(cpu, mSVC, 0x08, lr);
}

#[inline]
pub fn restore_spsr(cpu: &mut ArmCpu) {
    // CPSR <- SPSR for an S-bit write to r15 / LDM^ with r15.
    if bank_of(cpu.cpsr) != 0 {
        let v = cpu.spsr;
        set_cpsr(cpu, v);
    }
}

// ---------------------------------------------------------------------------
// Condition codes, shifter, ALU helpers

#[inline]
pub fn cond_passed(cpu: &ArmCpu, cond: u32) -> bool {
    let n = flag(cpu, FLAG_N);
    let z = flag(cpu, FLAG_Z);
    let c = flag(cpu, FLAG_C);
    let v = flag(cpu, FLAG_V);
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
pub fn set_nz(cpu: &mut ArmCpu, res: u32) {
    cpu.cpsr = (cpu.cpsr & !(FLAG_N | FLAG_Z)) | (res & FLAG_N) | (if res == 0 { FLAG_Z } else { 0u32 });
}

#[inline(always)]
pub fn set_c(cpu: &mut ArmCpu, c: bool) {
    cpu.cpsr = if c { cpu.cpsr | FLAG_C } else { cpu.cpsr & !FLAG_C };
}

#[inline(always)]
pub fn set_v(cpu: &mut ArmCpu, v: bool) {
    cpu.cpsr = if v { cpu.cpsr | FLAG_V } else { cpu.cpsr & !FLAG_V };
}

#[inline]
pub fn add_flags(cpu: &mut ArmCpu, a: u32, b: u32, carry_in: u32, s: bool) -> u32 {
    let wide = (a as u64) + (b as u64) + (carry_in as u64);
    let result = wide as u32;
    if s {
        set_nz(cpu, result);
        set_c(cpu, wide > 0xFFFF_FFFFu64);
        set_v(cpu, ((a ^ result) & (b ^ result) & 0x8000_0000u32) != 0);
    }
    result
}

#[inline]
pub fn sub_flags(cpu: &mut ArmCpu, a: u32, b: u32, carry_in: u32, s: bool) -> u32 {
    // a - b - (1 - carry_in); carry = no borrow
    let wide = (a as u64) + ((!b) as u64) + (carry_in as u64);
    let result = wide as u32;
    if s {
        set_nz(cpu, result);
        set_c(cpu, wide > 0xFFFF_FFFFu64);
        set_v(cpu, ((a ^ b) & (a ^ result) & 0x8000_0000u32) != 0);
    }
    result
}

#[inline]
pub fn shift_value(cpu: &ArmCpu, kind: u32, value: u32, amount: u32, by_reg: bool, carry: &mut bool) -> u32 {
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
            return 0;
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
            return 0;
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
            return if *carry { 0xFFFF_FFFFu32 } else { 0 };
        }
        _ => {
            // ROR / RRX
            if amount == 0 {
                if by_reg {
                    return value;
                }
                let c = (value & 1) != 0;
                let result = (value >> 1) | (if flag(cpu, FLAG_C) { 0x8000_0000u32 } else { 0 });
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
pub fn reg_pc12(cpu: &ArmCpu, idx: isize) -> u32 {
    // A register operand read during a register-specified shift: r15 reads +12.
    if idx == 15 { cpu.cur_pc + 12 } else { cpu.r[idx as usize] }
}

// ---------------------------------------------------------------------------
// ARM instructions

#[inline(always)]
pub fn arm_data_processing(cpu: &mut ArmCpu, instr: u32) {
    let opcode = (instr >> 21) & 0xF;
    let s = (instr & (1u32 << 20)) != 0;
    let rn = ((instr >> 16) & 0xF) as isize;
    let rd = ((instr >> 12) & 0xF) as isize;
    let mut carry = flag(cpu, FLAG_C);
    let op2: u32;
    let op1: u32;
    if (instr & (1u32 << 25)) != 0 {
        let rot = ((instr >> 8) & 0xF) * 2;
        op2 = (instr & 0xFF).rotate_right(rot);
        if rot != 0 {
            carry = (op2 >> 31) != 0;
        }
        op1 = cpu.r[rn as usize];
    } else {
        let rm = (instr & 0xF) as isize;
        let kind = (instr >> 5) & 3;
        if (instr & 0x10) != 0 {
            cpu.icycles += 1;
            let amount = reg_pc12(cpu, ((instr >> 8) & 0xF) as isize) & 0xFF;
            op2 = shift_value(cpu, kind, reg_pc12(cpu, rm), amount, true, &mut carry);
            op1 = reg_pc12(cpu, rn);
        } else {
            op2 = shift_value(cpu, kind, cpu.r[rm as usize], (instr >> 7) & 0x1F, false, &mut carry);
            op1 = cpu.r[rn as usize];
        }
    }
    let cin = if flag(cpu, FLAG_C) { 1u32 } else { 0u32 };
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
        0x2 => res = sub_flags(cpu, op1, op2, 1, s && rd != 15),
        0x3 => res = sub_flags(cpu, op2, op1, 1, s && rd != 15),
        0x4 => res = add_flags(cpu, op1, op2, 0, s && rd != 15),
        0x5 => res = add_flags(cpu, op1, op2, cin, s && rd != 15),
        0x6 => res = sub_flags(cpu, op1, op2, cin, s && rd != 15),
        0x7 => res = sub_flags(cpu, op2, op1, cin, s && rd != 15),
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
            res = sub_flags(cpu, op1, op2, 1, true);
            write = false;
        }
        0xB => {
            res = add_flags(cpu, op1, op2, 0, true);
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
        set_nz(cpu, res);
        set_c(cpu, carry);
    }
    if write {
        if rd == 15 {
            if s {
                restore_spsr(cpu);
            }
            jump(cpu, res);
        } else {
            cpu.r[rd as usize] = res;
        }
    } else if rd == 15 && s {
        // TSTP/TEQP/CMPP/CMNP: legacy 26-bit forms; restore the PSR anyway
        restore_spsr(cpu);
    }
}

pub fn arm_mrs(cpu: &mut ArmCpu, instr: u32) {
    let rd = ((instr >> 12) & 0xF) as isize;
    // User and System have no SPSR: reading it gives the CPSR
    cpu.r[rd as usize] = if (instr & (1u32 << 22)) != 0 && bank_of(cpu.cpsr) != 0 { cpu.spsr } else { cpu.cpsr };
}

pub fn arm_msr<B: ArmBus>(cpu: &mut ArmCpu, instr: u32) {
    // PSR bits that exist: NZCV, Q on ARMv5, and the control byte; mode bit 4
    // is wired high (no 26-bit modes on either core).
    let psr_bits = if B::ARMV5 { 0xF800_00FFu32 } else { 0xF000_00FFu32 };
    let mut value = if (instr & (1u32 << 25)) != 0 {
        (instr & 0xFF).rotate_right(((instr >> 8) & 0xF) * 2)
    } else {
        cpu.r[(instr & 0xF) as usize]
    };
    value = value | 0x10;
    let mut mask = 0u32;
    if (instr & (1u32 << 19)) != 0 {
        mask = mask | 0xFF00_0000u32;
    }
    if (instr & (1u32 << 16)) != 0 {
        mask = mask | 0x0000_00FFu32;
    }
    mask = mask & psr_bits;
    if (instr & (1u32 << 22)) != 0 {
        if bank_of(cpu.cpsr) != 0 {
            cpu.spsr = (cpu.spsr & !mask) | (value & mask);
        }
    } else {
        if mode(cpu) == (mUSR as u32) {
            mask = mask & 0xFF00_0000u32;
        }
        mask = mask & !FLAG_T;
        let v = (cpu.cpsr & !mask) | (value & mask);
        set_cpsr(cpu, v);
    }
}

#[inline]
pub fn mul_cycles<B: ArmBus>(cpu: &mut ArmCpu, rs: u32, extra: i64) {
    // ARM7: m cycles by the multiplier's significant bytes (+1 accumulate /
    // long). ARM9 (no early termination): 1, 2 for the long forms.
    if B::ARMV5 {
        cpu.icycles += 1 + extra.min(1);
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
        cpu.icycles += m + extra;
    }
}

pub fn arm_multiply<B: ArmBus>(cpu: &mut ArmCpu, instr: u32) {
    let rd = ((instr >> 16) & 0xF) as usize;
    let rn = ((instr >> 12) & 0xF) as usize;
    let rs = ((instr >> 8) & 0xF) as usize;
    let rm = (instr & 0xF) as usize;
    let s = (instr & (1u32 << 20)) != 0;
    let acc = (instr >> 21) & 1;
    let rsv = cpu.r[rs];
    mul_cycles::<B>(cpu, rsv, (acc as i64) + (((instr >> 23) & 1) as i64));
    match (instr >> 21) & 7 {
        0 | 1 => {
            // MUL / MLA
            let mut res = cpu.r[rm] * cpu.r[rs];
            if (instr & (1u32 << 21)) != 0 {
                res += cpu.r[rn];
            }
            cpu.r[rd] = res;
            if s {
                set_nz(cpu, res);
            }
        }
        4 | 5 | 6 | 7 => {
            // UMULL UMLAL SMULL SMLAL (rd = hi, rn = lo)
            let signed = (instr & (1u32 << 22)) != 0;
            let mut res: u64 = if signed {
                ((cpu.r[rm] as i32 as i64) * (cpu.r[rs] as i32 as i64)) as u64
            } else {
                (cpu.r[rm] as u64) * (cpu.r[rs] as u64)
            };
            if (instr & (1u32 << 21)) != 0 {
                res += ((cpu.r[rd] as u64) << 32) | (cpu.r[rn] as u64);
            }
            cpu.r[rn] = res as u32;
            cpu.r[rd] = (res >> 32) as u32;
            if s {
                cpu.cpsr = (cpu.cpsr & !(FLAG_N | FLAG_Z))
                    | (if (res >> 63) != 0 { FLAG_N } else { 0 })
                    | (if res == 0 { FLAG_Z } else { 0 });
            }
        }
        _ => undefined_instr(cpu),
    }
}

pub fn arm_swap<B: ArmBus>(n: &mut Nds, instr: u32) {
    let rn = ((instr >> 16) & 0xF) as usize;
    let rd = ((instr >> 12) & 0xF) as usize;
    let rm = (instr & 0xF) as usize;
    let cpu = B::cpu(n);
    let a = cpu.r[rn];
    let src = cpu.r[rm];
    cpu.icycles += 1;
    if (instr & (1u32 << 22)) != 0 {
        let v = B::read8(n, a);
        B::write8(n, a, src as u8);
        B::cpu(n).r[rd] = v;
    } else {
        let v = B::read32(n, a & !3u32).rotate_right((a & 3) * 8);
        B::write32(n, a & !3u32, src);
        B::cpu(n).r[rd] = v;
    }
}

#[inline]
pub fn load_word_rotated<B: ArmBus>(n: &mut Nds, a: u32) -> u32 {
    B::read32(n, a & !3u32).rotate_right((a & 3) * 8)
}

#[inline]
pub fn write_reg_load<B: ArmBus>(cpu: &mut ArmCpu, rd: isize, v: u32) {
    // A load into rd; r15 interworks on ARMv5.
    if rd == 15 {
        jump_load::<B>(cpu, v);
    } else {
        cpu.r[rd as usize] = v;
    }
}

/// Nim template `single_access`: a single load or store is about to make its
/// data access (ARM9: overlaps the opcode, `data_overlap`; ARM7: a load adds
/// its internal cycle).
#[inline(always)]
pub fn single_access<B: ArmBus>(n: &mut Nds, load: bool) {
    if B::ARMV5 {
        B::data_overlap(n);
    } else {
        if load {
            B::cpu(n).icycles += 1;
        }
    }
}

#[inline(always)]
pub fn arm_single_transfer<B: ArmBus>(n: &mut Nds, instr: u32) {
    let p = (instr & (1u32 << 24)) != 0;
    let u = (instr & (1u32 << 23)) != 0;
    let byt = (instr & (1u32 << 22)) != 0;
    let w = (instr & (1u32 << 21)) != 0;
    let load = (instr & (1u32 << 20)) != 0;
    let rn = ((instr >> 16) & 0xF) as isize;
    let rd = ((instr >> 12) & 0xF) as isize;
    let offset: u32;
    if (instr & (1u32 << 25)) != 0 {
        let cpu = B::cpu(n);
        let mut carry = flag(cpu, FLAG_C);
        offset = shift_value(cpu, (instr >> 5) & 3, cpu.r[(instr & 0xF) as usize], (instr >> 7) & 0x1F, false, &mut carry);
    } else {
        offset = instr & 0xFFF;
    }
    let base = B::cpu(n).r[rn as usize];
    let offset_addr = if u { base + offset } else { base - offset };
    let a = if p { offset_addr } else { base };
    single_access::<B>(n, load);
    if load {
        let v = if byt { B::read8(n, a) } else { load_word_rotated::<B>(n, a) };
        let cpu = B::cpu(n);
        if (!p || w) && rn != rd {
            cpu.r[rn as usize] = offset_addr;
        }
        write_reg_load::<B>(cpu, rd, v);
    } else {
        let cpu = B::cpu(n);
        let v = if rd == 15 { cpu.cur_pc + 12 } else { cpu.r[rd as usize] };
        if byt {
            B::write8(n, a, v as u8);
        } else {
            B::write32(n, a & !3u32, v);
        }
        if !p || w {
            B::cpu(n).r[rn as usize] = offset_addr;
        }
    }
}

#[inline]
pub fn arm_halfword_transfer<B: ArmBus>(n: &mut Nds, instr: u32) {
    let p = (instr & (1u32 << 24)) != 0;
    let u = (instr & (1u32 << 23)) != 0;
    let w = (instr & (1u32 << 21)) != 0;
    let load = (instr & (1u32 << 20)) != 0;
    let rn = ((instr >> 16) & 0xF) as isize;
    let rd = ((instr >> 12) & 0xF) as isize;
    let sh = (instr >> 5) & 3;
    let cpu = B::cpu(n);
    let offset = if (instr & (1u32 << 22)) != 0 {
        ((instr >> 4) & 0xF0) | (instr & 0xF)
    } else {
        cpu.r[(instr & 0xF) as usize]
    };
    let base = cpu.r[rn as usize];
    let offset_addr = if u { base + offset } else { base - offset };
    let a = if p { offset_addr } else { base };
    let wb = !p || w;
    single_access::<B>(n, load);
    if load {
        let v: u32;
        match sh {
            1 => {
                if B::ARMV5 {
                    v = B::read16(n, a & !1u32);
                } else {
                    v = B::read16(n, a & !1u32).rotate_right((a & 1) * 8);
                }
            }
            2 => {
                v = B::read8(n, a) as u8 as i8 as i32 as u32;
            }
            _ => {
                if B::ARMV5 {
                    v = B::read16(n, a & !1u32) as u16 as i16 as i32 as u32;
                } else {
                    if (a & 1) != 0 {
                        v = B::read8(n, a) as u8 as i8 as i32 as u32;
                    } else {
                        v = B::read16(n, a) as u16 as i16 as i32 as u32;
                    }
                }
            }
        }
        let cpu = B::cpu(n);
        if wb && rn != rd {
            cpu.r[rn as usize] = offset_addr;
        }
        write_reg_load::<B>(cpu, rd, v);
    } else {
        match sh {
            1 => {
                let cpu = B::cpu(n);
                let v = if rd == 15 { cpu.cur_pc + 12 } else { cpu.r[rd as usize] };
                B::write16(n, a & !1u32, v as u16);
                if wb {
                    B::cpu(n).r[rn as usize] = offset_addr;
                }
            }
            2 => {
                // LDRD (ARMv5TE)
                if B::ARMV5 {
                    if (rd & 1) != 0 {
                        undefined_instr(B::cpu(n));
                        return;
                    }
                    let lo = B::read32(n, a & !3u32);
                    let hi = B::read32(n, (a + 4) & !3u32);
                    let cpu = B::cpu(n);
                    if wb && rn != rd && rn != rd + 1 {
                        cpu.r[rn as usize] = offset_addr;
                    }
                    cpu.r[rd as usize] = lo;
                    write_reg_load::<B>(cpu, rd + 1, hi);
                } else {
                    // ARM7TDMI: no transfer, no exception, but the base is written
                    // back (arm7wrestler, hardware-verified)
                    if wb {
                        B::cpu(n).r[rn as usize] = offset_addr;
                    }
                }
            }
            _ => {
                // STRD
                if B::ARMV5 {
                    if (rd & 1) != 0 {
                        undefined_instr(B::cpu(n));
                        return;
                    }
                    let v0 = B::cpu(n).r[rd as usize];
                    B::write32(n, a & !3u32, v0);
                    let cpu = B::cpu(n);
                    let v1 = if rd + 1 == 15 { cpu.cur_pc + 12 } else { cpu.r[(rd + 1) as usize] };
                    B::write32(n, (a + 4) & !3u32, v1);
                    if wb {
                        B::cpu(n).r[rn as usize] = offset_addr;
                    }
                } else {
                    if wb {
                        B::cpu(n).r[rn as usize] = offset_addr; // as LDRD above
                    }
                }
            }
        }
    }
}

#[inline]
pub fn arm_block_transfer<B: ArmBus>(n: &mut Nds, instr: u32) {
    let p = (instr & (1u32 << 24)) != 0;
    let u = (instr & (1u32 << 23)) != 0;
    let s = (instr & (1u32 << 22)) != 0;
    let w = (instr & (1u32 << 21)) != 0;
    let load = (instr & (1u32 << 20)) != 0;
    let rn = ((instr >> 16) & 0xF) as isize;
    let mut list = instr & 0xFFFF;
    let mut count = count_set_bits(list) as u32;
    let base = B::cpu(n).r[rn as usize];
    if list == 0 {
        // Empty list: ARMv4 transfers r15 and steps the base by 0x40; ARMv5
        // transfers nothing but still steps the base.
        if !B::ARMV5 {
            list = 0x8000;
        }
        count = 16;
    }
    let start = if u {
        if p { base + 4 } else { base }
    } else {
        if p { base - count * 4 } else { base - count * 4 + 4 }
    };
    let new_base = if u { base + count * 4 } else { base - count * 4 };
    let rn_bit = 1u32 << rn;
    // S without a loaded r15: the user-bank registers are transferred, but the
    // base and its writeback stay in the current mode's bank.
    let user_bank = s && (!load || (list & 0x8000) == 0);
    let mut old_mode = 0u32;
    if user_bank {
        let cpu = B::cpu(n);
        old_mode = mode(cpu);
        switch_mode(cpu, mUSR as u32);
        cpu.bank_xfer = old_mode != (mUSR as u32);
    }
    let mut a = start;
    if load {
        B::cpu(n).icycles += 1;
        // Rb in the list with writeback: ARMv4 keeps the loaded value; ARMv5
        // writes back if Rb is the only register or not the last one.
        let mut wb = w;
        if (list & rn_bit) != 0 {
            if B::ARMV5 {
                wb = w && (list == rn_bit || (list & !((rn_bit << 1) - 1)) != 0);
            } else {
                wb = false;
            }
        }
        let mut pc_val = 0u32;
        for i in 0..=15isize {
            if (list & (1u32 << i)) != 0 {
                let v = B::read32(n, a & !3u32);
                a += 4;
                if i == 15 {
                    pc_val = v;
                } else {
                    B::cpu(n).r[i as usize] = v;
                }
            }
        }
        let cpu = B::cpu(n);
        if user_bank {
            switch_mode(cpu, old_mode);
            cpu.bank_xfer = false;
        }
        if wb {
            cpu.r[rn as usize] = new_base;
        }
        if (list & 0x8000) != 0 {
            if s {
                restore_spsr(cpu);
                jump(cpu, pc_val);
            } else {
                jump_load::<B>(cpu, pc_val);
            }
        }
    } else {
        // ARMv4 stores the new base for Rb not first in the list; ARMv5 always
        // stores the old base.
        let first_bit = list & (!list + 1);
        for i in 0..=15isize {
            if (list & (1u32 << i)) != 0 {
                let cpu = B::cpu(n);
                let mut v = if i == 15 { cpu.cur_pc + 12 } else { cpu.r[i as usize] };
                if !B::ARMV5 {
                    if i == rn && w && first_bit != rn_bit {
                        v = new_base;
                    }
                }
                B::write32(n, a & !3u32, v);
                a += 4;
            }
        }
        let cpu = B::cpu(n);
        if user_bank {
            switch_mode(cpu, old_mode);
            cpu.bank_xfer = false;
        }
        if w {
            cpu.r[rn as usize] = new_base;
        }
    }
}

#[inline(always)]
pub fn arm_branch(cpu: &mut ArmCpu, instr: u32) {
    let offset = (((instr << 8) as i32) >> 6) as u32;
    if (instr & (1u32 << 24)) != 0 {
        cpu.r[14] = cpu.cur_pc + 4;
    }
    let target = cpu.cur_pc + 8 + offset;
    jump(cpu, target);
}

pub fn arm_blx_imm(cpu: &mut ArmCpu, instr: u32) {
    let offset = ((((instr << 8) as i32) >> 6) as u32) | ((instr >> 23) & 2);
    cpu.r[14] = cpu.cur_pc + 4;
    cpu.cpsr = cpu.cpsr | FLAG_T;
    cpu.next_pc = cpu.cur_pc + 8 + offset;
}

pub fn arm_bx<B: ArmBus>(cpu: &mut ArmCpu, instr: u32) {
    let target = cpu.r[(instr & 0xF) as usize];
    if (instr & 0x20) != 0 {
        // BLX reg
        if B::ARMV5 {
            cpu.r[14] = cpu.cur_pc + 4;
        } else {
            undefined_instr(cpu);
            return;
        }
    }
    jump_interwork(cpu, target);
}

pub fn arm_clz(cpu: &mut ArmCpu, instr: u32) {
    let v = cpu.r[(instr & 0xF) as usize];
    cpu.r[((instr >> 12) & 0xF) as usize] = if v == 0 { 32u32 } else { v.leading_zeros() };
}

#[inline]
pub fn saturate(cpu: &mut ArmCpu, v: i64) -> u32 {
    if v > (i32::MAX as i64) {
        cpu.cpsr = cpu.cpsr | FLAG_Q;
        return 0x7FFF_FFFFu32;
    }
    if v < (i32::MIN as i64) {
        cpu.cpsr = cpu.cpsr | FLAG_Q;
        return 0x8000_0000u32;
    }
    (v as u64) as u32
}

pub fn arm_qarith(cpu: &mut ArmCpu, instr: u32) {
    let rn = ((instr >> 16) & 0xF) as usize;
    let rd = ((instr >> 12) & 0xF) as usize;
    let rm = (instr & 0xF) as usize;
    let a = cpu.r[rm] as i32 as i64;
    let mut b = cpu.r[rn] as i32 as i64;
    let op = (instr >> 21) & 3;
    if op >= 2 {
        b = saturate(cpu, b * 2) as i32 as i64;
    }
    cpu.r[rd] = if (op & 1) == 0 { saturate(cpu, a + b) } else { saturate(cpu, a - b) };
}

#[inline]
pub fn half(v: u32, top: bool) -> i64 {
    (if top { v >> 16 } else { v }) as u16 as i16 as i64
}

pub fn arm_signed_mul16(cpu: &mut ArmCpu, instr: u32) {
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
            let prod = half(cpu.r[rm], x) * half(cpu.r[rs], y);
            let acc = cpu.r[rn] as i32 as i64;
            let sum = prod + acc;
            if sum > (i32::MAX as i64) || sum < (i32::MIN as i64) {
                cpu.cpsr = cpu.cpsr | FLAG_Q;
            }
            cpu.r[rd] = (sum as u64) as u32;
        }
        1 => {
            // SMLAWy / SMULWy
            let prod = ((cpu.r[rm] as i32 as i64) * half(cpu.r[rs], y)) >> 16;
            if x {
                // SMULWy
                cpu.r[rd] = (prod as u64) as u32;
            } else {
                let sum = prod + (cpu.r[rn] as i32 as i64);
                if sum > (i32::MAX as i64) || sum < (i32::MIN as i64) {
                    cpu.cpsr = cpu.cpsr | FLAG_Q;
                }
                cpu.r[rd] = (sum as u64) as u32;
            }
        }
        2 => {
            // SMLALxy (rd = hi, rn = lo)
            let prod = half(cpu.r[rm], x) * half(cpu.r[rs], y);
            let acc = (((cpu.r[rd] as u64) << 32) | (cpu.r[rn] as u64)) as i64;
            let res = (acc + prod) as u64;
            cpu.r[rn] = res as u32;
            cpu.r[rd] = (res >> 32) as u32;
        }
        _ => {
            // SMULxy
            cpu.r[rd] = ((half(cpu.r[rm], x) * half(cpu.r[rs], y)) as u64) as u32;
        }
    }
}

pub fn arm_coproc_transfer<B: ArmBus>(n: &mut Nds, instr: u32) {
    let cp = (instr >> 8) & 0xF;
    if B::ARMV5 {
        if cp == 15 {
            let op1 = (instr >> 21) & 7;
            let cn = (instr >> 16) & 0xF;
            let rd = ((instr >> 12) & 0xF) as isize;
            let cm = instr & 0xF;
            let op2 = (instr >> 5) & 7;
            if (instr & (1u32 << 20)) != 0 {
                let v = B::cp15_read(n, op1, cn, cm, op2);
                let cpu = B::cpu(n);
                if rd == 15 {
                    cpu.cpsr = (cpu.cpsr & 0x0FFF_FFFFu32) | (v & 0xF000_0000u32);
                } else {
                    cpu.r[rd as usize] = v;
                }
            } else {
                let cpu = B::cpu(n);
                let v = if rd == 15 { cpu.cur_pc + 12 } else { cpu.r[rd as usize] };
                B::cp15_write(n, op1, cn, cm, op2, v);
                B::cpu(n).attn = true; // wait for interrupt (C7,C0,4) halts
            }
            return;
        }
    } else {
        // ARM7TDMI: CP14 is the EmbeddedICE debug comms channel; with no debugger
        // attached reads are 0 and writes vanish. MRC p14 does not trap on the DS
        // (arm7wrestler); p15 and the rest are undefined.
        if cp == 14 {
            if (instr & (1u32 << 20)) != 0 {
                let rd = ((instr >> 12) & 0xF) as isize;
                let cpu = B::cpu(n);
                if rd == 15 {
                    cpu.cpsr = cpu.cpsr & 0x0FFF_FFFFu32;
                } else {
                    cpu.r[rd as usize] = 0;
                }
            }
            return;
        }
    }
    undefined_instr(B::cpu(n));
}

#[inline(always)]
pub fn arm_dispatch<B: ArmBus>(n: &mut Nds, ki: u32) {
    // The ARM decode below the condition. The dispatch table's entries pass
    // the opcode with its index bits as constants (exec_arm_k).
    match (ki >> 25) & 7 {
        0 => {
            if (ki & 0x0FFF_FFD0u32) == 0x012F_FF10u32 {
                arm_bx::<B>(B::cpu(n), ki);
            } else if (ki & 0x90) == 0x90 {
                // multiplies, swaps, halfword/doubleword transfers
                let sh = (ki >> 5) & 3;
                if sh == 0 {
                    if (ki & 0x0100_0000u32) != 0 {
                        arm_swap::<B>(n, ki);
                    } else {
                        arm_multiply::<B>(B::cpu(n), ki);
                    }
                } else {
                    arm_halfword_transfer::<B>(n, ki);
                }
            } else if (ki & 0x0190_0000u32) == 0x0100_0000u32 {
                // TST/TEQ/CMP/CMN without S: the miscellaneous instructions
                if (ki & 0xF0) == 0 {
                    if (ki & 0x0020_0000u32) != 0 {
                        arm_msr::<B>(B::cpu(n), ki);
                    } else {
                        arm_mrs(B::cpu(n), ki);
                    }
                } else {
                    if B::ARMV5 {
                        if (ki & 0x0FFF_0FF0u32) == 0x016F_0F10u32 {
                            arm_clz(B::cpu(n), ki);
                        } else if (ki & 0x0F90_00F0u32) == 0x0100_0050u32 {
                            arm_qarith(B::cpu(n), ki);
                        } else if (ki & 0x0FF0_00F0u32) == 0x0120_0070u32 {
                            let cpu = B::cpu(n);
                            let lr = cpu.cur_pc + 4;
                            exception(cpu, mABT, 0x0C, lr); // BKPT: prefetch abort
                        } else if (ki & 0x0F90_0090u32) == 0x0100_0080u32 {
                            arm_signed_mul16(B::cpu(n), ki);
                        } else {
                            undefined_instr(B::cpu(n));
                        }
                    } else {
                        // ARM7TDMI: CLZ/Q*/BKPT/BLX (bit 4 set) are undefined, the
                        // halfword multiplies (bit 7 set, bit 4 clear) execute as
                        // nothing (arm7wrestler, hardware-verified)
                        if (ki & 0x10) != 0 {
                            undefined_instr(B::cpu(n));
                        }
                    }
                }
            } else {
                arm_data_processing(B::cpu(n), ki);
            }
        }
        1 => {
            if (ki & 0x0190_0000u32) == 0x0100_0000u32 {
                if (ki & 0x0020_0000u32) != 0 {
                    arm_msr::<B>(B::cpu(n), ki);
                } else {
                    undefined_instr(B::cpu(n));
                }
            } else {
                arm_data_processing(B::cpu(n), ki);
            }
        }
        2 => arm_single_transfer::<B>(n, ki),
        3 => {
            if (ki & 0x10) != 0 {
                undefined_instr(B::cpu(n));
            } else {
                arm_single_transfer::<B>(n, ki);
            }
        }
        4 => arm_block_transfer::<B>(n, ki),
        5 => arm_branch(B::cpu(n), ki),
        6 => undefined_instr(B::cpu(n)), // LDC/STC: no coprocessor answers on the DS
        _ => {
            if (ki & 0x0100_0000u32) != 0 {
                software_interrupt::<B>(n, (ki >> 16) & 0xFF);
            } else if (ki & 0x10) != 0 {
                arm_coproc_transfer::<B>(n, ki);
            } else {
                undefined_instr(B::cpu(n));
            }
        }
    }
}

/// The dispatch table's index: bits 27-20 and 7-4 (4096 entries)
pub const ARM_INDEX: u32 = 0x0FF0_00F0u32;

/// A dispatch table entry: the opcode bits in M (part of the index) are K
/// for every opcode it is given, so they are compile-time constants.
pub fn exec_arm_k<B: ArmBus, const K: u32, const M: u32>(n: &mut Nds, instr: u32) {
    arm_dispatch::<B>(n, (instr & !M) | K);
}

/// The index bits an entry fixes: all of them, except bits nothing decodes
/// there. PORT: `const fn`, called by lut.rs's table macro at compile time.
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

// PORT: `macro arm_lut` is lut.rs's `nds_arm_lut!`.

#[inline(always)]
pub fn execute_arm<B: ArmBus>(n: &mut Nds, instr: u32) {
    let cond = instr >> 28;
    if cond != 0xE && !cond_passed(B::cpu(n), cond) {
        if cond == 0xF {
            if B::ARMV5 {
                // Unconditional space: BLX imm, PLD (a hint: nothing to do)
                if (instr & 0x0E00_0000u32) == 0x0A00_0000u32 {
                    arm_blx_imm(B::cpu(n), instr);
                } else if (instr & 0x0D70_F000u32) == 0x0550_F000u32 {
                } else {
                    undefined_instr(B::cpu(n));
                }
            } else {
                undefined_instr(B::cpu(n));
            }
        }
        return;
    }
    B::arm_table()[(((instr >> 16) & 0xFF0) | ((instr >> 4) & 0xF)) as usize](n, instr);
}

// ---------------------------------------------------------------------------
// Thumb instructions

#[inline(always)]
pub fn thumb_dispatch<B: ArmBus>(n: &mut Nds, instr: u32) {
    // Thumb decode and execute; the dispatch table's entries pass the opcode
    // with bits 15-6 as constants (see arm_dispatch).
    let pc4 = B::cpu(n).cur_pc + 4;
    match instr >> 11 {
        0 | 1 | 2 => {
            // shift by immediate
            let cpu = B::cpu(n);
            let rd = (instr & 7) as usize;
            let rs = ((instr >> 3) & 7) as usize;
            let mut carry = flag(cpu, FLAG_C);
            let res = shift_value(cpu, instr >> 11, cpu.r[rs], (instr >> 6) & 0x1F, false, &mut carry);
            cpu.r[rd] = res;
            set_nz(cpu, res);
            set_c(cpu, carry);
        }
        3 => {
            // add/sub register or imm3
            let cpu = B::cpu(n);
            let rd = (instr & 7) as usize;
            let a = cpu.r[((instr >> 3) & 7) as usize];
            let b = if (instr & 0x400) != 0 { (instr >> 6) & 7 } else { cpu.r[((instr >> 6) & 7) as usize] };
            cpu.r[rd] = if (instr & 0x200) != 0 { sub_flags(cpu, a, b, 1, true) } else { add_flags(cpu, a, b, 0, true) };
        }
        4..=7 => {
            // mov/cmp/add/sub imm8
            let cpu = B::cpu(n);
            let rd = ((instr >> 8) & 7) as usize;
            let imm = instr & 0xFF;
            match (instr >> 11) & 3 {
                0 => {
                    cpu.r[rd] = imm;
                    set_nz(cpu, imm);
                }
                1 => {
                    let _ = sub_flags(cpu, cpu.r[rd], imm, 1, true);
                }
                2 => cpu.r[rd] = add_flags(cpu, cpu.r[rd], imm, 0, true),
                _ => cpu.r[rd] = sub_flags(cpu, cpu.r[rd], imm, 1, true),
            }
        }
        8 => {
            let cpu = B::cpu(n);
            if (instr & 0x400) == 0 {
                // ALU ops
                let rd = (instr & 7) as usize;
                let rs = cpu.r[((instr >> 3) & 7) as usize];
                let d = cpu.r[rd];
                let cin = if flag(cpu, FLAG_C) { 1u32 } else { 0u32 };
                let mut carry = flag(cpu, FLAG_C);
                match (instr >> 6) & 0xF {
                    0x0 => {
                        cpu.r[rd] = d & rs;
                        set_nz(cpu, cpu.r[rd]);
                    }
                    0x1 => {
                        cpu.r[rd] = d ^ rs;
                        set_nz(cpu, cpu.r[rd]);
                    }
                    0x2 | 0x3 | 0x4 | 0x7 => {
                        let kind = match (instr >> 6) & 0xF {
                            0x2 => 0u32,
                            0x3 => 1u32,
                            0x4 => 2u32,
                            _ => 3u32,
                        };
                        cpu.icycles += 1;
                        let res = shift_value(cpu, kind, d, rs & 0xFF, true, &mut carry);
                        cpu.r[rd] = res;
                        set_nz(cpu, res);
                        set_c(cpu, carry);
                    }
                    0x5 => cpu.r[rd] = add_flags(cpu, d, rs, cin, true),
                    0x6 => cpu.r[rd] = sub_flags(cpu, d, rs, cin, true),
                    0x8 => set_nz(cpu, d & rs),
                    0x9 => cpu.r[rd] = sub_flags(cpu, 0, rs, 1, true),
                    0xA => {
                        let _ = sub_flags(cpu, d, rs, 1, true);
                    }
                    0xB => {
                        let _ = add_flags(cpu, d, rs, 0, true);
                    }
                    0xC => {
                        cpu.r[rd] = d | rs;
                        set_nz(cpu, cpu.r[rd]);
                    }
                    0xD => {
                        mul_cycles::<B>(cpu, d, 0);
                        cpu.r[rd] = d * rs;
                        set_nz(cpu, cpu.r[rd]);
                    }
                    0xE => {
                        cpu.r[rd] = d & !rs;
                        set_nz(cpu, cpu.r[rd]);
                    }
                    _ => {
                        cpu.r[rd] = !rs;
                        set_nz(cpu, cpu.r[rd]);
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
                        if rd == 15 {
                            jump(cpu, res)
                        } else {
                            cpu.r[rd] = res
                        }
                    }
                    1 => {
                        let _ = sub_flags(cpu, if rd == 15 { pc4 } else { cpu.r[rd] }, sv, 1, true);
                    }
                    2 => {
                        if rd == 15 {
                            jump(cpu, sv)
                        } else {
                            cpu.r[rd] = sv
                        }
                    }
                    _ => {
                        if (instr & 0x80) != 0 {
                            if B::ARMV5 {
                                cpu.r[14] = (cpu.cur_pc + 2) | 1;
                            } else {
                                undefined_instr(cpu);
                                return;
                            }
                        }
                        jump_interwork(cpu, sv);
                    }
                }
            }
        }
        9 => {
            // LDR pc-relative
            single_access::<B>(n, true);
            let rd = ((instr >> 8) & 7) as usize;
            let v = load_word_rotated::<B>(n, (pc4 & !3u32) + (instr & 0xFF) * 4);
            B::cpu(n).r[rd] = v;
        }
        10 | 11 => {
            // load/store register offset
            let rd = (instr & 7) as usize;
            let cpu = B::cpu(n);
            let a = cpu.r[((instr >> 3) & 7) as usize] + cpu.r[((instr >> 6) & 7) as usize];
            single_access::<B>(n, ((instr >> 9) & 7) >= 3);
            match (instr >> 9) & 7 {
                0 => {
                    let v = B::cpu(n).r[rd];
                    B::write32(n, a & !3u32, v);
                }
                1 => {
                    let v = B::cpu(n).r[rd];
                    B::write16(n, a & !1u32, v as u16);
                }
                2 => {
                    let v = B::cpu(n).r[rd];
                    B::write8(n, a, v as u8);
                }
                3 => {
                    let v = B::read8(n, a) as u8 as i8 as i32 as u32;
                    B::cpu(n).r[rd] = v;
                }
                4 => {
                    let v = load_word_rotated::<B>(n, a);
                    B::cpu(n).r[rd] = v;
                }
                5 => {
                    let v = if B::ARMV5 {
                        B::read16(n, a & !1u32)
                    } else {
                        B::read16(n, a & !1u32).rotate_right((a & 1) * 8)
                    };
                    B::cpu(n).r[rd] = v;
                }
                6 => {
                    let v = B::read8(n, a);
                    B::cpu(n).r[rd] = v;
                }
                _ => {
                    let v = if B::ARMV5 {
                        B::read16(n, a & !1u32) as u16 as i16 as i32 as u32
                    } else {
                        if (a & 1) != 0 {
                            B::read8(n, a) as u8 as i8 as i32 as u32
                        } else {
                            B::read16(n, a) as u16 as i16 as i32 as u32
                        }
                    };
                    B::cpu(n).r[rd] = v;
                }
            }
        }
        12..=15 => {
            // load/store immediate offset
            let rd = (instr & 7) as usize;
            let base = B::cpu(n).r[((instr >> 3) & 7) as usize];
            let off = (instr >> 6) & 0x1F;
            let byt = (instr & 0x1000) != 0;
            let a = if byt { base + off } else { base + off * 4 };
            single_access::<B>(n, (instr & 0x800) != 0);
            if (instr & 0x800) != 0 {
                let v = if byt { B::read8(n, a) } else { load_word_rotated::<B>(n, a) };
                B::cpu(n).r[rd] = v;
            } else {
                let v = B::cpu(n).r[rd];
                if byt {
                    B::write8(n, a, v as u8);
                } else {
                    B::write32(n, a & !3u32, v);
                }
            }
        }
        16 | 17 => {
            // STRH/LDRH imm
            let rd = (instr & 7) as usize;
            let a = B::cpu(n).r[((instr >> 3) & 7) as usize] + ((instr >> 6) & 0x1F) * 2;
            single_access::<B>(n, (instr & 0x800) != 0);
            if (instr & 0x800) != 0 {
                let v = if B::ARMV5 {
                    B::read16(n, a & !1u32)
                } else {
                    B::read16(n, a & !1u32).rotate_right((a & 1) * 8)
                };
                B::cpu(n).r[rd] = v;
            } else {
                let v = B::cpu(n).r[rd];
                B::write16(n, a & !1u32, v as u16);
            }
        }
        18 | 19 => {
            // SP-relative
            let rd = ((instr >> 8) & 7) as usize;
            let a = B::cpu(n).r[13] + (instr & 0xFF) * 4;
            single_access::<B>(n, (instr & 0x800) != 0);
            if (instr & 0x800) != 0 {
                let v = load_word_rotated::<B>(n, a);
                B::cpu(n).r[rd] = v;
            } else {
                let v = B::cpu(n).r[rd];
                B::write32(n, a & !3u32, v);
            }
        }
        20 | 21 => {
            // ADD rd, pc/sp, imm
            let cpu = B::cpu(n);
            let rd = ((instr >> 8) & 7) as usize;
            cpu.r[rd] = (if (instr & 0x800) != 0 { cpu.r[13] } else { pc4 & !3u32 }) + (instr & 0xFF) * 4;
        }
        22 | 23 => {
            if (instr & 0x0F00) == 0x0000 {
                // ADD sp, ±imm7
                let cpu = B::cpu(n);
                let off = (instr & 0x7F) * 4;
                cpu.r[13] = if (instr & 0x80) != 0 { cpu.r[13] - off } else { cpu.r[13] + off };
            } else if (instr & 0x0600) == 0x0400 {
                // PUSH/POP
                let list = instr & 0xFF;
                let r = (instr & 0x100) != 0;
                if (instr & 0x800) != 0 {
                    // POP
                    B::cpu(n).icycles += 1;
                    let mut a = B::cpu(n).r[13];
                    for i in 0..=7usize {
                        if (list & (1u32 << i)) != 0 {
                            let v = B::read32(n, a & !3u32);
                            B::cpu(n).r[i] = v;
                            a += 4;
                        }
                    }
                    if r {
                        let v = B::read32(n, a & !3u32);
                        jump_load::<B>(B::cpu(n), v);
                        a += 4;
                    }
                    B::cpu(n).r[13] = a;
                } else {
                    // PORT: Nim's local `n` (the register count) is `nn`; `n` is the machine.
                    let nn = (count_set_bits(list) as u32) + (if r { 1u32 } else { 0u32 });
                    let mut a = B::cpu(n).r[13] - nn * 4;
                    B::cpu(n).r[13] = a;
                    for i in 0..=7usize {
                        if (list & (1u32 << i)) != 0 {
                            let v = B::cpu(n).r[i];
                            B::write32(n, a & !3u32, v);
                            a += 4;
                        }
                    }
                    if r {
                        let v = B::cpu(n).r[14];
                        B::write32(n, a & !3u32, v);
                    }
                }
            } else if (instr & 0x0F00) == 0x0E00 {
                let cpu = B::cpu(n);
                if B::ARMV5 {
                    let lr = cpu.cur_pc + 4;
                    exception(cpu, mABT, 0x0C, lr); // BKPT
                } else {
                    undefined_instr(cpu);
                }
            } else {
                undefined_instr(B::cpu(n));
            }
        }
        24 | 25 => {
            // LDMIA/STMIA
            let rb = ((instr >> 8) & 7) as usize;
            let list = instr & 0xFF;
            let mut a = B::cpu(n).r[rb];
            if list == 0 {
                if B::ARMV5 {
                    B::cpu(n).r[rb] = a + 0x40;
                } else {
                    if (instr & 0x800) != 0 {
                        let v = B::read32(n, a & !3u32);
                        jump(B::cpu(n), v);
                    } else {
                        let v = B::cpu(n).cur_pc + 6;
                        B::write32(n, a & !3u32, v);
                    }
                    B::cpu(n).r[rb] = a + 0x40;
                }
                return;
            }
            // PORT: Nim's local `n` (the register count) is `nn`; `n` is the machine.
            let nn = count_set_bits(list) as u32;
            if (instr & 0x800) != 0 {
                B::cpu(n).icycles += 1;
                for i in 0..=7usize {
                    if (list & (1u32 << i)) != 0 {
                        let v = B::read32(n, a & !3u32);
                        B::cpu(n).r[i] = v;
                        a += 4;
                    }
                }
                // no writeback when rb is loaded, ARMv5 included (GBATEK)
                if (list & (1u32 << rb)) == 0 {
                    B::cpu(n).r[rb] = a;
                }
            } else {
                let mut first = true;
                for i in 0..=7usize {
                    if (list & (1u32 << i)) != 0 {
                        let cpu = B::cpu(n);
                        let mut v = cpu.r[i];
                        if !B::ARMV5 {
                            if i == rb && !first {
                                v = cpu.r[rb] + nn * 4;
                            }
                        }
                        B::write32(n, a & !3u32, v);
                        a += 4;
                        first = false;
                    }
                }
                B::cpu(n).r[rb] = a;
            }
        }
        26 | 27 => {
            // conditional branch / SWI
            let cond = (instr >> 8) & 0xF;
            if cond == 0xF {
                software_interrupt::<B>(n, instr & 0xFF);
            } else if cond == 0xE {
                undefined_instr(B::cpu(n));
            } else if cond_passed(B::cpu(n), cond) {
                jump(B::cpu(n), pc4 + (((instr & 0xFF) as u8 as i8 as i32) * 2) as u32);
            }
        }
        28 => {
            // B
            jump(B::cpu(n), pc4 + (((instr << 21) as i32) >> 20) as u32);
        }
        29 => {
            // BLX suffix (ARMv5)
            let cpu = B::cpu(n);
            if B::ARMV5 {
                if (instr & 1) != 0 {
                    undefined_instr(cpu);
                    return;
                }
                let target = (cpu.r[14] + (instr & 0x7FF) * 2) & !3u32;
                cpu.r[14] = (cpu.cur_pc + 2) | 1;
                cpu.cpsr = cpu.cpsr & !FLAG_T;
                cpu.next_pc = target;
            } else {
                undefined_instr(cpu);
            }
        }
        30 => {
            // BL prefix
            B::cpu(n).r[14] = pc4 + (((instr << 21) as i32) >> 9) as u32;
        }
        _ => {
            // BL suffix
            let cpu = B::cpu(n);
            let target = cpu.r[14] + (instr & 0x7FF) * 2;
            cpu.r[14] = (cpu.cur_pc + 2) | 1;
            jump(cpu, target);
        }
    }
}

/// The Thumb dispatch table's index: bits 15-6 (1024 entries)
pub const THUMB_INDEX: u32 = 0xFFC0u32;

/// A Thumb dispatch table entry: the bits in M are K (see exec_arm_k).
pub fn exec_thumb_k<B: ArmBus, const K: u32, const M: u32>(n: &mut Nds, instr: u32) {
    thumb_dispatch::<B>(n, (instr & !M) | K);
}

/// The index bits a Thumb entry fixes (see arm_fixed). PORT: `const fn`,
/// called by lut.rs's table macro at compile time.
pub const fn thumb_fixed(i: u32) -> u32 {
    let top = i >> 5; // bits 15-11
    match top {
        3 => 0xFE00u32,                // ADD/SUB: bits 10-9
        8 => 0xFFC0u32,                // ALU ops (bits 9-6), hi-register ops and BX/BLX
        10 | 11 => 0xFE00u32,          // LDR/STR register offset: bits 11-9
        22 | 23 | 26 | 27 => 0xFF00u32, // ADD SP / PUSH / POP / BKPT, conditional branch / SWI
        _ => 0xF800u32,
    }
}

// PORT: `macro thumb_lut` and `template dispatch_tables` are lut.rs's
// `nds_thumb_lut!` and the `ARM_TABLE9/7`, `THUMB_TABLE9/7` statics that
// bus9.rs / bus7.rs return from `ArmBus::arm_table` / `thumb_table`.

#[inline(always)]
pub fn execute_thumb<B: ArmBus>(n: &mut Nds, instr: u32) {
    B::thumb_table()[(instr >> 6) as usize](n, instr);
}

// ---------------------------------------------------------------------------
// Run loop

#[inline(never)]
pub fn trace_instr(cpu: &mut ArmCpu, instr: u32) {
    cpu.trace -= 1;
    let mut line = format!("{:08X}: ", cpu.cur_pc)
        + &(if thumb(cpu) { format!("    {:04X}", instr & 0xFFFF) } else { format!("{:08X}", instr) });
    for i in 0..=14 {
        line.push_str(&format!(" {:08X}", cpu.r[i]));
    }
    line.push_str(&format!(" {:08X}", cpu.cpsr));
    eprintln!("{}", line);
}

#[inline(never)]
pub fn take_abort(cpu: &mut ArmCpu, a: u32) {
    // ARM946E-S aborts (protection unit): a refused fetch takes the prefetch
    // abort instead of running the opcode (lr = opcode + 4), a refused data
    // access the data abort after it (lr = opcode + 8).
    count_exc(cpu);
    if cpu.abort == ABORT_PREFETCH {
        exception(cpu, mABT, 0x0C, a + 4);
    } else {
        exception(cpu, mABT, 0x10, a + 8);
    }
    cpu.abort = 0;
}

#[inline(always)]
pub fn exec_one<B: ArmBus, const traced: bool>(n: &mut Nds) {
    // Fetch, execute and time the opcode at next_pc.
    let a = B::cpu(n).next_pc;
    B::cpu(n).cur_pc = a;
    // PORT: dropped when defined(ndsdebug) (profile)
    if thumb(B::cpu(n)) {
        let instr = B::fetch16(n, a);
        let cpu = B::cpu(n);
        if traced {
            if cpu.trace > 0 {
                trace_instr(cpu, instr);
            }
        }
        cpu.next_pc = a + 2;
        cpu.r[15] = a + 4;
        if B::ARMV5 {
            if cpu.abort == 0 {
                execute_thumb::<B>(n, instr);
            }
        } else {
            execute_thumb::<B>(n, instr);
        }
    } else {
        let instr = B::fetch32(n, a);
        let cpu = B::cpu(n);
        if traced {
            if cpu.trace > 0 {
                trace_instr(cpu, instr);
            }
        }
        cpu.next_pc = a + 4;
        cpu.r[15] = a + 8;
        if B::ARMV5 {
            if cpu.abort == 0 {
                execute_arm::<B>(n, instr);
            }
        } else {
            execute_arm::<B>(n, instr);
        }
    }
    if B::ARMV5 {
        if B::cpu(n).abort != 0 {
            take_abort(B::cpu(n), a);
        }
    }
    let cpu = B::cpu(n);
    cpu.instr_count += 1;
    // an ARM7 cycle is two master cycles, an ARM9 cycle one
    let ic = if B::ARMV5 { cpu.icycles } else { cpu.icycles * 2 };
    cpu.icycles = 0;
    let base_cycles = cpu.base_cycles;
    let spent = base_cycles + B::access_cycles(n) + ic;
    B::cpu(n).cycles += spent;
    // PORT: dropped when defined(ndsdebug) (cprofile)
}

#[inline]
pub fn step<B: ArmBus>(n: &mut Nds) {
    // One opcode, the IRQ line checked first.
    if B::irq_line(n) && (B::cpu(n).cpsr & FLAG_I) == 0 {
        let cpu = B::cpu(n);
        let lr = cpu.next_pc + 4;
        exception(cpu, mIRQ, 0x18, lr);
    }
    exec_one::<B, true>(n);
}

// ---------------------------------------------------------------------------
// Idle-loop skipping (cpu.nim has the full description)

pub const WL_OTHER: i32 = 32; // arrivals at other heads before the watched one is given up
pub const WL_TRIES: i32 = 32; // arrivals compared with one snapshot before a new one is taken
pub const WL_FAILS: i32 = 16; // visits in a row finding work before the CPU stops watching
pub const WL_COLD: i32 = 256; // for this many backward branches

#[inline]
pub fn cool_down(cpu: &mut ArmCpu) {
    cpu.wl_fails += 1;
    if cpu.wl_fails >= WL_FAILS {
        cpu.wl_fails = 0;
        cpu.wl_cold = WL_COLD;
        cpu.wl_have = false;
    }
}

/// Called by the bus as it fetches the target of a backward branch (the loop
/// head), before the fetch changes its timing state.
#[inline(never)]
pub fn loop_edge<B: ArmBus>(n: &mut Nds) {
    let head = B::cpu(n).cur_pc;
    if head != B::cpu(n).wl_head {
        let cpu = B::cpu(n);
        cpu.wl_other += 1;
        if cpu.wl_other < WL_OTHER && cpu.trace == 0 {
            return;
        }
        // the watched head is no longer visited: watch this one
        cpu.wl_head = head;
        cpu.wl_other = 0;
        let e = B::idle_epoch(n) + B::cpu(n).wl_bump;
        B::cpu(n).wl_epoch = e;
        let ev = B::ev_epoch(n);
        B::cpu(n).wl_ev = ev;
        B::clear_dev(n);
        let cpu = B::cpu(n);
        cpu.wl_have = false;
        cpu.wl_idle = false;
        return;
    }
    B::cpu(n).wl_other = 0;
    let epoch = B::idle_epoch(n) + B::cpu(n).wl_bump;
    if epoch != B::cpu(n).wl_epoch || (B::dev_read(n) && B::ev_epoch(n) != B::cpu(n).wl_ev) || B::cpu(n).trace > 0 {
        // something was touched since the last visit: start over from here
        B::cpu(n).wl_epoch = epoch;
        let ev = B::ev_epoch(n);
        B::cpu(n).wl_ev = ev;
        B::clear_dev(n);
        let cpu = B::cpu(n);
        cpu.wl_have = false;
        cpu.wl_idle = false;
        cool_down(cpu);
        return;
    }
    let sig = B::idle_sig(n);
    let cpu = B::cpu(n);
    if cpu.wl_have && cpu.wl_tries < WL_TRIES {
        let mut same = cpu.cpsr == cpu.wl_cpsr && cpu.spsr == cpu.wl_spsr && sig == cpu.wl_sig;
        if same {
            for i in 0..=14 {
                if cpu.r[i] != cpu.wl_regs[i] {
                    same = false;
                    break;
                }
            }
        }
        if !same {
            cpu.wl_tries += 1;
            cpu.wl_idle = false;
            cool_down(cpu);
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
        for i in 0..=14 {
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
pub fn idle_now<B: ArmBus>(n: &mut Nds) -> bool {
    B::cpu(n).wl_idle
        && B::idle_epoch(n) + B::cpu(n).wl_bump == B::cpu(n).wl_epoch
        && (!B::dev_read(n) || B::ev_epoch(n) == B::cpu(n).wl_ev)
}

/// Execute until the CPU's clock reaches `until` (master cycles).
pub fn run<B: ArmBus>(n: &mut Nds, until: i64) {
    let mut until = until;
    B::cpu(n).wl_until = until;
    if B::cpu(n).trace > 0 {
        while B::cpu(n).cycles < until {
            if B::cpu(n).halted {
                if B::irq_wake(n) {
                    B::cpu(n).halted = false;
                } else {
                    B::cpu(n).cycles = until;
                    return;
                }
            }
            step::<B>(n);
        }
        return;
    }
    B::cpu(n).attn = true;
    while B::cpu(n).cycles < until {
        if B::cpu(n).attn {
            B::cpu(n).attn = false;
            // the machine may end a long run early (nds slice_cut)
            let cut = B::slice_cut(n);
            if cut < until {
                until = cut;
                B::cpu(n).wl_until = cut;
                if B::cpu(n).cycles >= until {
                    break;
                }
            }
            if B::cpu(n).halted {
                if B::irq_wake(n) {
                    B::cpu(n).halted = false;
                } else {
                    B::cpu(n).cycles = until;
                    return;
                }
            }
            if B::irq_line(n) && (B::cpu(n).cpsr & FLAG_I) == 0 {
                let cpu = B::cpu(n);
                let lr = cpu.next_pc + 4;
                exception(cpu, mIRQ, 0x18, lr);
            }
        }
        exec_one::<B, false>(n);
    }
}

pub fn reg_dump(cpu: &ArmCpu) -> String {
    let mut result = String::new();
    for i in 0..=15 {
        result.push_str(&format!("r{}={:08X} ", i, if i == 15 { cpu.next_pc } else { cpu.r[i] }));
    }
    result.push_str(&format!("cpsr={:08X}", cpu.cpsr));
    result
}
