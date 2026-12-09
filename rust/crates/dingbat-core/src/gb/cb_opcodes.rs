use super::*;

// Rotate/shift helpers

pub fn cb_rlc(cpu: &mut GbCpu, val: u8) -> u8 {
    set_fc(cpu, (val >> 7) != 0);
    let result = (val << 1) | (val >> 7);
    set_fz(cpu, result == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    result
}

pub fn cb_rrc(cpu: &mut GbCpu, val: u8) -> u8 {
    set_fc(cpu, (val & 1) != 0);
    let result = (val >> 1) | (val << 7);
    set_fz(cpu, result == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    result
}

pub fn cb_rl(cpu: &mut GbCpu, val: u8) -> u8 {
    let old_c = fc(cpu);
    set_fc(cpu, (val >> 7) != 0);
    let result = (val << 1) | (if old_c { 1u8 } else { 0u8 });
    set_fz(cpu, result == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    result
}

pub fn cb_rr(cpu: &mut GbCpu, val: u8) -> u8 {
    let old_c = fc(cpu);
    set_fc(cpu, (val & 1) != 0);
    let result = (val >> 1) | (if old_c { 0x80u8 } else { 0u8 });
    set_fz(cpu, result == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    result
}

pub fn cb_sla(cpu: &mut GbCpu, val: u8) -> u8 {
    set_fc(cpu, (val >> 7) != 0);
    let result = val << 1;
    set_fz(cpu, result == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    result
}

pub fn cb_sra(cpu: &mut GbCpu, val: u8) -> u8 {
    set_fc(cpu, (val & 1) != 0);
    let result = (val >> 1) | (val & 0x80);
    set_fz(cpu, result == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    result
}

pub fn cb_swap(cpu: &mut GbCpu, val: u8) -> u8 {
    let result = ((val & 0xF) << 4) | (val >> 4);
    set_fz(cpu, result == 0);
    set_fc(cpu, false);
    set_fn(cpu, false);
    set_fh(cpu, false);
    result
}

pub fn cb_srl(cpu: &mut GbCpu, val: u8) -> u8 {
    set_fc(cpu, (val & 1) != 0);
    let result = val >> 1;
    set_fz(cpu, result == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    result
}

// Generic handlers on the decode-grid fields: op/bit index N, operand R
// (B C D E H L (HL) A). Nim's `static int` parameters are const generics.

#[inline(always)]
pub fn operand<const R: isize>(gb: &mut Gb) -> u8 {
    if R == 0 {
        b(&gb.cpu)
    } else if R == 1 {
        c(&gb.cpu)
    } else if R == 2 {
        d(&gb.cpu)
    } else if R == 3 {
        e(&gb.cpu)
    } else if R == 4 {
        h(&gb.cpu)
    } else if R == 5 {
        l(&gb.cpu)
    } else if R == 6 {
        cpu_memory_at_hl(gb)
    } else {
        a(&gb.cpu)
    }
}

/// Nim `operand=`.
#[inline(always)]
pub fn set_operand<const R: isize>(gb: &mut Gb, val: u8) {
    if R == 0 {
        set_b(&mut gb.cpu, val);
    } else if R == 1 {
        set_c(&mut gb.cpu, val);
    } else if R == 2 {
        set_d(&mut gb.cpu, val);
    } else if R == 3 {
        set_e(&mut gb.cpu, val);
    } else if R == 4 {
        set_h(&mut gb.cpu, val);
    } else if R == 5 {
        set_l(&mut gb.cpu, val);
    } else if R == 6 {
        set_cpu_memory_at_hl(gb, val);
    } else {
        set_a(&mut gb.cpu, val);
    }
}

pub fn cb_rot<const OP: isize, const R: isize>(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let res = if OP == 0 {
        let v = operand::<R>(gb);
        cb_rlc(&mut gb.cpu, v)
    } else if OP == 1 {
        let v = operand::<R>(gb);
        cb_rrc(&mut gb.cpu, v)
    } else if OP == 2 {
        let v = operand::<R>(gb);
        cb_rl(&mut gb.cpu, v)
    } else if OP == 3 {
        let v = operand::<R>(gb);
        cb_rr(&mut gb.cpu, v)
    } else if OP == 4 {
        let v = operand::<R>(gb);
        cb_sla(&mut gb.cpu, v)
    } else if OP == 5 {
        let v = operand::<R>(gb);
        cb_sra(&mut gb.cpu, v)
    } else if OP == 6 {
        let v = operand::<R>(gb);
        cb_swap(&mut gb.cpu, v)
    } else {
        let v = operand::<R>(gb);
        cb_srl(&mut gb.cpu, v)
    };
    set_operand::<R>(gb, res);
    if R == 6 { 16 } else { 8 }
}

pub fn cb_bit<const N: isize, const R: isize>(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = operand::<R>(gb);
    set_fz(&mut gb.cpu, (v & (1u8 << N)) == 0);
    set_fn(&mut gb.cpu, false);
    set_fh(&mut gb.cpu, true);
    if R == 6 { 12 } else { 8 }
}

pub fn cb_res<const N: isize, const R: isize>(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = operand::<R>(gb) & !(1u8 << N);
    set_operand::<R>(gb, v);
    if R == 6 { 16 } else { 8 }
}

pub fn cb_set<const N: isize, const R: isize>(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = operand::<R>(gb) | (1u8 << N);
    set_operand::<R>(gb, v);
    if R == 6 { 16 } else { 8 }
}

// Dispatch table: Nim builds it with the cbLutBuilder macro from the decode
// grid; written out here, entry i = <quadrant handler>::<(i >> 3) & 7, i & 7>.
pub static CB_PREFIXED: [fn(&mut Gb) -> isize; 256] = [
    cb_rot::<0, 0>,
    cb_rot::<0, 1>,
    cb_rot::<0, 2>,
    cb_rot::<0, 3>,
    cb_rot::<0, 4>,
    cb_rot::<0, 5>,
    cb_rot::<0, 6>,
    cb_rot::<0, 7>,
    cb_rot::<1, 0>,
    cb_rot::<1, 1>,
    cb_rot::<1, 2>,
    cb_rot::<1, 3>,
    cb_rot::<1, 4>,
    cb_rot::<1, 5>,
    cb_rot::<1, 6>,
    cb_rot::<1, 7>,
    cb_rot::<2, 0>,
    cb_rot::<2, 1>,
    cb_rot::<2, 2>,
    cb_rot::<2, 3>,
    cb_rot::<2, 4>,
    cb_rot::<2, 5>,
    cb_rot::<2, 6>,
    cb_rot::<2, 7>,
    cb_rot::<3, 0>,
    cb_rot::<3, 1>,
    cb_rot::<3, 2>,
    cb_rot::<3, 3>,
    cb_rot::<3, 4>,
    cb_rot::<3, 5>,
    cb_rot::<3, 6>,
    cb_rot::<3, 7>,
    cb_rot::<4, 0>,
    cb_rot::<4, 1>,
    cb_rot::<4, 2>,
    cb_rot::<4, 3>,
    cb_rot::<4, 4>,
    cb_rot::<4, 5>,
    cb_rot::<4, 6>,
    cb_rot::<4, 7>,
    cb_rot::<5, 0>,
    cb_rot::<5, 1>,
    cb_rot::<5, 2>,
    cb_rot::<5, 3>,
    cb_rot::<5, 4>,
    cb_rot::<5, 5>,
    cb_rot::<5, 6>,
    cb_rot::<5, 7>,
    cb_rot::<6, 0>,
    cb_rot::<6, 1>,
    cb_rot::<6, 2>,
    cb_rot::<6, 3>,
    cb_rot::<6, 4>,
    cb_rot::<6, 5>,
    cb_rot::<6, 6>,
    cb_rot::<6, 7>,
    cb_rot::<7, 0>,
    cb_rot::<7, 1>,
    cb_rot::<7, 2>,
    cb_rot::<7, 3>,
    cb_rot::<7, 4>,
    cb_rot::<7, 5>,
    cb_rot::<7, 6>,
    cb_rot::<7, 7>,
    cb_bit::<0, 0>,
    cb_bit::<0, 1>,
    cb_bit::<0, 2>,
    cb_bit::<0, 3>,
    cb_bit::<0, 4>,
    cb_bit::<0, 5>,
    cb_bit::<0, 6>,
    cb_bit::<0, 7>,
    cb_bit::<1, 0>,
    cb_bit::<1, 1>,
    cb_bit::<1, 2>,
    cb_bit::<1, 3>,
    cb_bit::<1, 4>,
    cb_bit::<1, 5>,
    cb_bit::<1, 6>,
    cb_bit::<1, 7>,
    cb_bit::<2, 0>,
    cb_bit::<2, 1>,
    cb_bit::<2, 2>,
    cb_bit::<2, 3>,
    cb_bit::<2, 4>,
    cb_bit::<2, 5>,
    cb_bit::<2, 6>,
    cb_bit::<2, 7>,
    cb_bit::<3, 0>,
    cb_bit::<3, 1>,
    cb_bit::<3, 2>,
    cb_bit::<3, 3>,
    cb_bit::<3, 4>,
    cb_bit::<3, 5>,
    cb_bit::<3, 6>,
    cb_bit::<3, 7>,
    cb_bit::<4, 0>,
    cb_bit::<4, 1>,
    cb_bit::<4, 2>,
    cb_bit::<4, 3>,
    cb_bit::<4, 4>,
    cb_bit::<4, 5>,
    cb_bit::<4, 6>,
    cb_bit::<4, 7>,
    cb_bit::<5, 0>,
    cb_bit::<5, 1>,
    cb_bit::<5, 2>,
    cb_bit::<5, 3>,
    cb_bit::<5, 4>,
    cb_bit::<5, 5>,
    cb_bit::<5, 6>,
    cb_bit::<5, 7>,
    cb_bit::<6, 0>,
    cb_bit::<6, 1>,
    cb_bit::<6, 2>,
    cb_bit::<6, 3>,
    cb_bit::<6, 4>,
    cb_bit::<6, 5>,
    cb_bit::<6, 6>,
    cb_bit::<6, 7>,
    cb_bit::<7, 0>,
    cb_bit::<7, 1>,
    cb_bit::<7, 2>,
    cb_bit::<7, 3>,
    cb_bit::<7, 4>,
    cb_bit::<7, 5>,
    cb_bit::<7, 6>,
    cb_bit::<7, 7>,
    cb_res::<0, 0>,
    cb_res::<0, 1>,
    cb_res::<0, 2>,
    cb_res::<0, 3>,
    cb_res::<0, 4>,
    cb_res::<0, 5>,
    cb_res::<0, 6>,
    cb_res::<0, 7>,
    cb_res::<1, 0>,
    cb_res::<1, 1>,
    cb_res::<1, 2>,
    cb_res::<1, 3>,
    cb_res::<1, 4>,
    cb_res::<1, 5>,
    cb_res::<1, 6>,
    cb_res::<1, 7>,
    cb_res::<2, 0>,
    cb_res::<2, 1>,
    cb_res::<2, 2>,
    cb_res::<2, 3>,
    cb_res::<2, 4>,
    cb_res::<2, 5>,
    cb_res::<2, 6>,
    cb_res::<2, 7>,
    cb_res::<3, 0>,
    cb_res::<3, 1>,
    cb_res::<3, 2>,
    cb_res::<3, 3>,
    cb_res::<3, 4>,
    cb_res::<3, 5>,
    cb_res::<3, 6>,
    cb_res::<3, 7>,
    cb_res::<4, 0>,
    cb_res::<4, 1>,
    cb_res::<4, 2>,
    cb_res::<4, 3>,
    cb_res::<4, 4>,
    cb_res::<4, 5>,
    cb_res::<4, 6>,
    cb_res::<4, 7>,
    cb_res::<5, 0>,
    cb_res::<5, 1>,
    cb_res::<5, 2>,
    cb_res::<5, 3>,
    cb_res::<5, 4>,
    cb_res::<5, 5>,
    cb_res::<5, 6>,
    cb_res::<5, 7>,
    cb_res::<6, 0>,
    cb_res::<6, 1>,
    cb_res::<6, 2>,
    cb_res::<6, 3>,
    cb_res::<6, 4>,
    cb_res::<6, 5>,
    cb_res::<6, 6>,
    cb_res::<6, 7>,
    cb_res::<7, 0>,
    cb_res::<7, 1>,
    cb_res::<7, 2>,
    cb_res::<7, 3>,
    cb_res::<7, 4>,
    cb_res::<7, 5>,
    cb_res::<7, 6>,
    cb_res::<7, 7>,
    cb_set::<0, 0>,
    cb_set::<0, 1>,
    cb_set::<0, 2>,
    cb_set::<0, 3>,
    cb_set::<0, 4>,
    cb_set::<0, 5>,
    cb_set::<0, 6>,
    cb_set::<0, 7>,
    cb_set::<1, 0>,
    cb_set::<1, 1>,
    cb_set::<1, 2>,
    cb_set::<1, 3>,
    cb_set::<1, 4>,
    cb_set::<1, 5>,
    cb_set::<1, 6>,
    cb_set::<1, 7>,
    cb_set::<2, 0>,
    cb_set::<2, 1>,
    cb_set::<2, 2>,
    cb_set::<2, 3>,
    cb_set::<2, 4>,
    cb_set::<2, 5>,
    cb_set::<2, 6>,
    cb_set::<2, 7>,
    cb_set::<3, 0>,
    cb_set::<3, 1>,
    cb_set::<3, 2>,
    cb_set::<3, 3>,
    cb_set::<3, 4>,
    cb_set::<3, 5>,
    cb_set::<3, 6>,
    cb_set::<3, 7>,
    cb_set::<4, 0>,
    cb_set::<4, 1>,
    cb_set::<4, 2>,
    cb_set::<4, 3>,
    cb_set::<4, 4>,
    cb_set::<4, 5>,
    cb_set::<4, 6>,
    cb_set::<4, 7>,
    cb_set::<5, 0>,
    cb_set::<5, 1>,
    cb_set::<5, 2>,
    cb_set::<5, 3>,
    cb_set::<5, 4>,
    cb_set::<5, 5>,
    cb_set::<5, 6>,
    cb_set::<5, 7>,
    cb_set::<6, 0>,
    cb_set::<6, 1>,
    cb_set::<6, 2>,
    cb_set::<6, 3>,
    cb_set::<6, 4>,
    cb_set::<6, 5>,
    cb_set::<6, 6>,
    cb_set::<6, 7>,
    cb_set::<7, 0>,
    cb_set::<7, 1>,
    cb_set::<7, 2>,
    cb_set::<7, 3>,
    cb_set::<7, 4>,
    cb_set::<7, 5>,
    cb_set::<7, 6>,
    cb_set::<7, 7>,
];
