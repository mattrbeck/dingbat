use super::*;

// Rotate/shift helpers

impl GbCpu {
    pub fn cb_rlc(&mut self, val: u8) -> u8 {
        self.set_fc((val >> 7) != 0);
        let result = (val << 1) | (val >> 7);
        self.set_fz(result == 0);
        self.set_fn(false);
        self.set_fh(false);
        result
    }

    pub fn cb_rrc(&mut self, val: u8) -> u8 {
        self.set_fc((val & 1) != 0);
        let result = (val >> 1) | (val << 7);
        self.set_fz(result == 0);
        self.set_fn(false);
        self.set_fh(false);
        result
    }

    pub fn cb_rl(&mut self, val: u8) -> u8 {
        let old_c = self.fc();
        self.set_fc((val >> 7) != 0);
        let result = (val << 1) | (if old_c { 1u8 } else { 0u8 });
        self.set_fz(result == 0);
        self.set_fn(false);
        self.set_fh(false);
        result
    }

    pub fn cb_rr(&mut self, val: u8) -> u8 {
        let old_c = self.fc();
        self.set_fc((val & 1) != 0);
        let result = (val >> 1) | (if old_c { 0x80u8 } else { 0u8 });
        self.set_fz(result == 0);
        self.set_fn(false);
        self.set_fh(false);
        result
    }

    pub fn cb_sla(&mut self, val: u8) -> u8 {
        self.set_fc((val >> 7) != 0);
        let result = val << 1;
        self.set_fz(result == 0);
        self.set_fn(false);
        self.set_fh(false);
        result
    }

    pub fn cb_sra(&mut self, val: u8) -> u8 {
        self.set_fc((val & 1) != 0);
        let result = (val >> 1) | (val & 0x80);
        self.set_fz(result == 0);
        self.set_fn(false);
        self.set_fh(false);
        result
    }

    pub fn cb_swap(&mut self, val: u8) -> u8 {
        let result = ((val & 0xF) << 4) | (val >> 4);
        self.set_fz(result == 0);
        self.set_fc(false);
        self.set_fn(false);
        self.set_fh(false);
        result
    }

    pub fn cb_srl(&mut self, val: u8) -> u8 {
        self.set_fc((val & 1) != 0);
        let result = val >> 1;
        self.set_fz(result == 0);
        self.set_fn(false);
        self.set_fh(false);
        result
    }
}

// Generic handlers on the decode-grid fields: op/bit index N, operand R
// (B C D E H L (HL) A). Nim's `static int` parameters are const generics.

impl Gb {
    #[inline(always)]
    pub fn operand<const R: isize>(&mut self) -> u8 {
        if R == 0 {
            self.cpu.b()
        } else if R == 1 {
            self.cpu.c()
        } else if R == 2 {
            self.cpu.d()
        } else if R == 3 {
            self.cpu.e()
        } else if R == 4 {
            self.cpu.h()
        } else if R == 5 {
            self.cpu.l()
        } else if R == 6 {
            self.cpu_memory_at_hl()
        } else {
            self.cpu.a()
        }
    }

    /// Nim `operand=`.
    #[inline(always)]
    pub fn set_operand<const R: isize>(&mut self, val: u8) {
        if R == 0 {
            self.cpu.set_b(val);
        } else if R == 1 {
            self.cpu.set_c(val);
        } else if R == 2 {
            self.cpu.set_d(val);
        } else if R == 3 {
            self.cpu.set_e(val);
        } else if R == 4 {
            self.cpu.set_h(val);
        } else if R == 5 {
            self.cpu.set_l(val);
        } else if R == 6 {
            self.set_cpu_memory_at_hl(val);
        } else {
            self.cpu.set_a(val);
        }
    }

    pub fn cb_rot<const OP: isize, const R: isize>(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let res = if OP == 0 {
            let v = self.operand::<R>();
            self.cpu.cb_rlc(v)
        } else if OP == 1 {
            let v = self.operand::<R>();
            self.cpu.cb_rrc(v)
        } else if OP == 2 {
            let v = self.operand::<R>();
            self.cpu.cb_rl(v)
        } else if OP == 3 {
            let v = self.operand::<R>();
            self.cpu.cb_rr(v)
        } else if OP == 4 {
            let v = self.operand::<R>();
            self.cpu.cb_sla(v)
        } else if OP == 5 {
            let v = self.operand::<R>();
            self.cpu.cb_sra(v)
        } else if OP == 6 {
            let v = self.operand::<R>();
            self.cpu.cb_swap(v)
        } else {
            let v = self.operand::<R>();
            self.cpu.cb_srl(v)
        };
        self.set_operand::<R>(res);
        if R == 6 { 16 } else { 8 }
    }

    pub fn cb_bit<const N: isize, const R: isize>(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.operand::<R>();
        self.cpu.set_fz((v & (1u8 << N)) == 0);
        self.cpu.set_fn(false);
        self.cpu.set_fh(true);
        if R == 6 { 12 } else { 8 }
    }

    pub fn cb_res<const N: isize, const R: isize>(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.operand::<R>() & !(1u8 << N);
        self.set_operand::<R>(v);
        if R == 6 { 16 } else { 8 }
    }

    pub fn cb_set<const N: isize, const R: isize>(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.operand::<R>() | (1u8 << N);
        self.set_operand::<R>(v);
        if R == 6 { 16 } else { 8 }
    }
}

// Dispatch table: Nim builds it with the cbLutBuilder macro from the decode
// grid; written out here, entry i = <quadrant handler>::<(i >> 3) & 7, i & 7>.
pub static CB_PREFIXED: [fn(&mut Gb) -> isize; 256] = [
    Gb::cb_rot::<0, 0>,
    Gb::cb_rot::<0, 1>,
    Gb::cb_rot::<0, 2>,
    Gb::cb_rot::<0, 3>,
    Gb::cb_rot::<0, 4>,
    Gb::cb_rot::<0, 5>,
    Gb::cb_rot::<0, 6>,
    Gb::cb_rot::<0, 7>,
    Gb::cb_rot::<1, 0>,
    Gb::cb_rot::<1, 1>,
    Gb::cb_rot::<1, 2>,
    Gb::cb_rot::<1, 3>,
    Gb::cb_rot::<1, 4>,
    Gb::cb_rot::<1, 5>,
    Gb::cb_rot::<1, 6>,
    Gb::cb_rot::<1, 7>,
    Gb::cb_rot::<2, 0>,
    Gb::cb_rot::<2, 1>,
    Gb::cb_rot::<2, 2>,
    Gb::cb_rot::<2, 3>,
    Gb::cb_rot::<2, 4>,
    Gb::cb_rot::<2, 5>,
    Gb::cb_rot::<2, 6>,
    Gb::cb_rot::<2, 7>,
    Gb::cb_rot::<3, 0>,
    Gb::cb_rot::<3, 1>,
    Gb::cb_rot::<3, 2>,
    Gb::cb_rot::<3, 3>,
    Gb::cb_rot::<3, 4>,
    Gb::cb_rot::<3, 5>,
    Gb::cb_rot::<3, 6>,
    Gb::cb_rot::<3, 7>,
    Gb::cb_rot::<4, 0>,
    Gb::cb_rot::<4, 1>,
    Gb::cb_rot::<4, 2>,
    Gb::cb_rot::<4, 3>,
    Gb::cb_rot::<4, 4>,
    Gb::cb_rot::<4, 5>,
    Gb::cb_rot::<4, 6>,
    Gb::cb_rot::<4, 7>,
    Gb::cb_rot::<5, 0>,
    Gb::cb_rot::<5, 1>,
    Gb::cb_rot::<5, 2>,
    Gb::cb_rot::<5, 3>,
    Gb::cb_rot::<5, 4>,
    Gb::cb_rot::<5, 5>,
    Gb::cb_rot::<5, 6>,
    Gb::cb_rot::<5, 7>,
    Gb::cb_rot::<6, 0>,
    Gb::cb_rot::<6, 1>,
    Gb::cb_rot::<6, 2>,
    Gb::cb_rot::<6, 3>,
    Gb::cb_rot::<6, 4>,
    Gb::cb_rot::<6, 5>,
    Gb::cb_rot::<6, 6>,
    Gb::cb_rot::<6, 7>,
    Gb::cb_rot::<7, 0>,
    Gb::cb_rot::<7, 1>,
    Gb::cb_rot::<7, 2>,
    Gb::cb_rot::<7, 3>,
    Gb::cb_rot::<7, 4>,
    Gb::cb_rot::<7, 5>,
    Gb::cb_rot::<7, 6>,
    Gb::cb_rot::<7, 7>,
    Gb::cb_bit::<0, 0>,
    Gb::cb_bit::<0, 1>,
    Gb::cb_bit::<0, 2>,
    Gb::cb_bit::<0, 3>,
    Gb::cb_bit::<0, 4>,
    Gb::cb_bit::<0, 5>,
    Gb::cb_bit::<0, 6>,
    Gb::cb_bit::<0, 7>,
    Gb::cb_bit::<1, 0>,
    Gb::cb_bit::<1, 1>,
    Gb::cb_bit::<1, 2>,
    Gb::cb_bit::<1, 3>,
    Gb::cb_bit::<1, 4>,
    Gb::cb_bit::<1, 5>,
    Gb::cb_bit::<1, 6>,
    Gb::cb_bit::<1, 7>,
    Gb::cb_bit::<2, 0>,
    Gb::cb_bit::<2, 1>,
    Gb::cb_bit::<2, 2>,
    Gb::cb_bit::<2, 3>,
    Gb::cb_bit::<2, 4>,
    Gb::cb_bit::<2, 5>,
    Gb::cb_bit::<2, 6>,
    Gb::cb_bit::<2, 7>,
    Gb::cb_bit::<3, 0>,
    Gb::cb_bit::<3, 1>,
    Gb::cb_bit::<3, 2>,
    Gb::cb_bit::<3, 3>,
    Gb::cb_bit::<3, 4>,
    Gb::cb_bit::<3, 5>,
    Gb::cb_bit::<3, 6>,
    Gb::cb_bit::<3, 7>,
    Gb::cb_bit::<4, 0>,
    Gb::cb_bit::<4, 1>,
    Gb::cb_bit::<4, 2>,
    Gb::cb_bit::<4, 3>,
    Gb::cb_bit::<4, 4>,
    Gb::cb_bit::<4, 5>,
    Gb::cb_bit::<4, 6>,
    Gb::cb_bit::<4, 7>,
    Gb::cb_bit::<5, 0>,
    Gb::cb_bit::<5, 1>,
    Gb::cb_bit::<5, 2>,
    Gb::cb_bit::<5, 3>,
    Gb::cb_bit::<5, 4>,
    Gb::cb_bit::<5, 5>,
    Gb::cb_bit::<5, 6>,
    Gb::cb_bit::<5, 7>,
    Gb::cb_bit::<6, 0>,
    Gb::cb_bit::<6, 1>,
    Gb::cb_bit::<6, 2>,
    Gb::cb_bit::<6, 3>,
    Gb::cb_bit::<6, 4>,
    Gb::cb_bit::<6, 5>,
    Gb::cb_bit::<6, 6>,
    Gb::cb_bit::<6, 7>,
    Gb::cb_bit::<7, 0>,
    Gb::cb_bit::<7, 1>,
    Gb::cb_bit::<7, 2>,
    Gb::cb_bit::<7, 3>,
    Gb::cb_bit::<7, 4>,
    Gb::cb_bit::<7, 5>,
    Gb::cb_bit::<7, 6>,
    Gb::cb_bit::<7, 7>,
    Gb::cb_res::<0, 0>,
    Gb::cb_res::<0, 1>,
    Gb::cb_res::<0, 2>,
    Gb::cb_res::<0, 3>,
    Gb::cb_res::<0, 4>,
    Gb::cb_res::<0, 5>,
    Gb::cb_res::<0, 6>,
    Gb::cb_res::<0, 7>,
    Gb::cb_res::<1, 0>,
    Gb::cb_res::<1, 1>,
    Gb::cb_res::<1, 2>,
    Gb::cb_res::<1, 3>,
    Gb::cb_res::<1, 4>,
    Gb::cb_res::<1, 5>,
    Gb::cb_res::<1, 6>,
    Gb::cb_res::<1, 7>,
    Gb::cb_res::<2, 0>,
    Gb::cb_res::<2, 1>,
    Gb::cb_res::<2, 2>,
    Gb::cb_res::<2, 3>,
    Gb::cb_res::<2, 4>,
    Gb::cb_res::<2, 5>,
    Gb::cb_res::<2, 6>,
    Gb::cb_res::<2, 7>,
    Gb::cb_res::<3, 0>,
    Gb::cb_res::<3, 1>,
    Gb::cb_res::<3, 2>,
    Gb::cb_res::<3, 3>,
    Gb::cb_res::<3, 4>,
    Gb::cb_res::<3, 5>,
    Gb::cb_res::<3, 6>,
    Gb::cb_res::<3, 7>,
    Gb::cb_res::<4, 0>,
    Gb::cb_res::<4, 1>,
    Gb::cb_res::<4, 2>,
    Gb::cb_res::<4, 3>,
    Gb::cb_res::<4, 4>,
    Gb::cb_res::<4, 5>,
    Gb::cb_res::<4, 6>,
    Gb::cb_res::<4, 7>,
    Gb::cb_res::<5, 0>,
    Gb::cb_res::<5, 1>,
    Gb::cb_res::<5, 2>,
    Gb::cb_res::<5, 3>,
    Gb::cb_res::<5, 4>,
    Gb::cb_res::<5, 5>,
    Gb::cb_res::<5, 6>,
    Gb::cb_res::<5, 7>,
    Gb::cb_res::<6, 0>,
    Gb::cb_res::<6, 1>,
    Gb::cb_res::<6, 2>,
    Gb::cb_res::<6, 3>,
    Gb::cb_res::<6, 4>,
    Gb::cb_res::<6, 5>,
    Gb::cb_res::<6, 6>,
    Gb::cb_res::<6, 7>,
    Gb::cb_res::<7, 0>,
    Gb::cb_res::<7, 1>,
    Gb::cb_res::<7, 2>,
    Gb::cb_res::<7, 3>,
    Gb::cb_res::<7, 4>,
    Gb::cb_res::<7, 5>,
    Gb::cb_res::<7, 6>,
    Gb::cb_res::<7, 7>,
    Gb::cb_set::<0, 0>,
    Gb::cb_set::<0, 1>,
    Gb::cb_set::<0, 2>,
    Gb::cb_set::<0, 3>,
    Gb::cb_set::<0, 4>,
    Gb::cb_set::<0, 5>,
    Gb::cb_set::<0, 6>,
    Gb::cb_set::<0, 7>,
    Gb::cb_set::<1, 0>,
    Gb::cb_set::<1, 1>,
    Gb::cb_set::<1, 2>,
    Gb::cb_set::<1, 3>,
    Gb::cb_set::<1, 4>,
    Gb::cb_set::<1, 5>,
    Gb::cb_set::<1, 6>,
    Gb::cb_set::<1, 7>,
    Gb::cb_set::<2, 0>,
    Gb::cb_set::<2, 1>,
    Gb::cb_set::<2, 2>,
    Gb::cb_set::<2, 3>,
    Gb::cb_set::<2, 4>,
    Gb::cb_set::<2, 5>,
    Gb::cb_set::<2, 6>,
    Gb::cb_set::<2, 7>,
    Gb::cb_set::<3, 0>,
    Gb::cb_set::<3, 1>,
    Gb::cb_set::<3, 2>,
    Gb::cb_set::<3, 3>,
    Gb::cb_set::<3, 4>,
    Gb::cb_set::<3, 5>,
    Gb::cb_set::<3, 6>,
    Gb::cb_set::<3, 7>,
    Gb::cb_set::<4, 0>,
    Gb::cb_set::<4, 1>,
    Gb::cb_set::<4, 2>,
    Gb::cb_set::<4, 3>,
    Gb::cb_set::<4, 4>,
    Gb::cb_set::<4, 5>,
    Gb::cb_set::<4, 6>,
    Gb::cb_set::<4, 7>,
    Gb::cb_set::<5, 0>,
    Gb::cb_set::<5, 1>,
    Gb::cb_set::<5, 2>,
    Gb::cb_set::<5, 3>,
    Gb::cb_set::<5, 4>,
    Gb::cb_set::<5, 5>,
    Gb::cb_set::<5, 6>,
    Gb::cb_set::<5, 7>,
    Gb::cb_set::<6, 0>,
    Gb::cb_set::<6, 1>,
    Gb::cb_set::<6, 2>,
    Gb::cb_set::<6, 3>,
    Gb::cb_set::<6, 4>,
    Gb::cb_set::<6, 5>,
    Gb::cb_set::<6, 6>,
    Gb::cb_set::<6, 7>,
    Gb::cb_set::<7, 0>,
    Gb::cb_set::<7, 1>,
    Gb::cb_set::<7, 2>,
    Gb::cb_set::<7, 3>,
    Gb::cb_set::<7, 4>,
    Gb::cb_set::<7, 5>,
    Gb::cb_set::<7, 6>,
    Gb::cb_set::<7, 7>,
];
