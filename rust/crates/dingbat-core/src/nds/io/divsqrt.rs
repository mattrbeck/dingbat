//! ARM9 maths unit (GBATEK "DS Maths"): DIVCNT 0x4000280 .. SQRT_PARAM
//! 0x40002B8. A control or parameter write starts a new operation; the result
//! registers hold the answer at once and the busy bit (15) stays set for the
//! operation's time.

use crate::nds::*;

pub const DIV32_CYCLES: i64 = 18 * 2; // master cycles (2 per 33.51 MHz cycle)
pub const DIV64_CYCLES: i64 = 34 * 2;
pub const SQRT_CYCLES: i64 = 13 * 2;

pub fn new_divsqrt() -> DivSqrt {
    DivSqrt::default()
}

impl DivSqrt {
    pub fn compute_div(&mut self, sched: &NdsScheduler) {
        let mode = self.divcnt & 3;
        self.div_done = sched.now + (if mode == 0 { DIV32_CYCLES } else { DIV64_CYCLES });
        self.divcnt &= !0x4000u32;
        if self.denom == 0 {
            self.divcnt |= 0x4000; // DIV0: the full 64-bit denom
        }
        if mode == 0 {
            // 32/32: results sign-expanded; an overflow (div0, -MAX/-1) inverts the
            // upper half of the quotient.
            let n = self.numer as u64 as u32 as i32;
            let m = self.denom as u64 as u32 as i32;
            let mut q: i64;
            let r: i64;
            let mut overflow = true;
            if m == 0 {
                q = if n < 0 { 1 } else { -1 };
                r = n as i64;
            } else if n == i32::MIN && m == -1 {
                q = i32::MIN as i64;
                r = 0;
            } else {
                q = (n / m) as i64;
                r = (n % m) as i64;
                overflow = false;
            }
            if overflow {
                q = ((q as u64) ^ 0xFFFF_FFFF_0000_0000u64) as i64;
            }
            self.quot = q;
            self.rem = r;
        } else {
            let n = self.numer;
            let m = if mode == 2 { self.denom } else { (self.denom as u64 as u32 as i32) as i64 };
            if m == 0 {
                self.quot = if n < 0 { 1 } else { -1 };
                self.rem = n;
            } else if n == i64::MIN && m == -1 {
                self.quot = n;
                self.rem = 0;
            } else {
                self.quot = n / m;
                self.rem = n % m;
            }
        }
    }
}

pub fn isqrt(v: u64) -> u32 {
    let mut rem = v;
    let mut root = 0u64;
    let mut bit = 1u64 << 62;
    while bit > rem {
        bit >>= 2;
    }
    while bit != 0 {
        if rem >= root + bit {
            rem -= root + bit;
            root = (root >> 1) + bit;
        } else {
            root >>= 1;
        }
        bit >>= 2;
    }
    root as u32
}

impl DivSqrt {
    pub fn compute_sqrt(&mut self, sched: &NdsScheduler) {
        self.sqrt_done = sched.now + SQRT_CYCLES;
        let v = if (self.sqrtcnt & 1) != 0 { self.sqrt_param } else { self.sqrt_param & 0xFFFF_FFFFu64 };
        self.sqrt_result = isqrt(v);
    }

    pub fn read_reg(&self, sched: &NdsScheduler, offset: u32) -> u32 {
        match offset {
            0x280 => self.divcnt | (if sched.now < self.div_done { 0x8000u32 } else { 0 }),
            0x290 => self.numer as u64 as u32,
            0x294 => ((self.numer as u64) >> 32) as u32,
            0x298 => self.denom as u64 as u32,
            0x29C => ((self.denom as u64) >> 32) as u32,
            0x2A0 => self.quot as u64 as u32,
            0x2A4 => ((self.quot as u64) >> 32) as u32,
            0x2A8 => self.rem as u64 as u32,
            0x2AC => ((self.rem as u64) >> 32) as u32,
            0x2B0 => self.sqrtcnt | (if sched.now < self.sqrt_done { 0x8000u32 } else { 0 }),
            0x2B4 => self.sqrt_result,
            0x2B8 => self.sqrt_param as u32,
            0x2BC => (self.sqrt_param >> 32) as u32,
            _ => 0,
        }
    }
}

pub fn set_lo(x: &mut i64, v: u32, mask: u32) {
    let u = *x as u64;
    *x = ((u & !(mask as u64)) | ((v & mask) as u64)) as i64;
}

pub fn set_hi(x: &mut i64, v: u32, mask: u32) {
    let u = *x as u64;
    *x = ((u & !((mask as u64) << 32)) | (((v & mask) as u64) << 32)) as i64;
}

impl DivSqrt {
    pub fn write_reg(&mut self, sched: &mut NdsScheduler, offset: u32, v: u32, mask: u32) {
        match offset {
            0x280 => {
                self.divcnt = (self.divcnt & !(mask & 3)) | (v & mask & 3);
                self.compute_div(sched);
            }
            0x290 => {
                set_lo(&mut self.numer, v, mask);
                self.compute_div(sched);
            }
            0x294 => {
                set_hi(&mut self.numer, v, mask);
                self.compute_div(sched);
            }
            0x298 => {
                set_lo(&mut self.denom, v, mask);
                self.compute_div(sched);
            }
            0x29C => {
                set_hi(&mut self.denom, v, mask);
                self.compute_div(sched);
            }
            0x2B0 => {
                self.sqrtcnt = (self.sqrtcnt & !(mask & 1)) | (v & mask & 1);
                self.compute_sqrt(sched);
            }
            0x2B8 => {
                self.sqrt_param = (self.sqrt_param & !(mask as u64)) | ((v & mask) as u64);
                self.compute_sqrt(sched);
            }
            0x2BC => {
                self.sqrt_param = (self.sqrt_param & !((mask as u64) << 32)) | (((v & mask) as u64) << 32);
                self.compute_sqrt(sched);
            }
            _ => {}
        }
    }
}
