//! Port of src/dingbat/nds/io/divsqrt.nim.
//!
//! PORT: the `sched` cursor is a parameter.

use crate::nds::*;

pub const DIV32_CYCLES: i64 = 18 * 2; // master cycles (2 per 33.51 MHz cycle)
pub const DIV64_CYCLES: i64 = 34 * 2;
pub const SQRT_CYCLES: i64 = 13 * 2;

pub fn new_divsqrt() -> DivSqrt {
    DivSqrt::default()
}

pub fn compute_div(d: &mut DivSqrt, sched: &mut NdsScheduler) {
    let mode = d.divcnt & 3;
    d.div_done = sched.now + (if mode == 0 { DIV32_CYCLES } else { DIV64_CYCLES });
    d.divcnt = d.divcnt & !0x4000u32;
    if d.denom == 0 {
        d.divcnt = d.divcnt | 0x4000; // DIV0: the full 64-bit denom
    }
    if mode == 0 {
        // 32/32: results sign-expanded; an overflow (div0, -MAX/-1) inverts the
        // upper half of the quotient.
        let n = d.numer as u64 as u32 as i32;
        let m = d.denom as u64 as u32 as i32;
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
        d.quot = q;
        d.rem = r;
    } else {
        let n = d.numer;
        let m = if mode == 2 { d.denom } else { (d.denom as u64 as u32 as i32) as i64 };
        if m == 0 {
            d.quot = if n < 0 { 1 } else { -1 };
            d.rem = n;
        } else if n == i64::MIN && m == -1 {
            d.quot = n;
            d.rem = 0;
        } else {
            d.quot = n / m;
            d.rem = n % m;
        }
    }
}

pub fn isqrt(v: u64) -> u32 {
    let mut rem = v;
    let mut root = 0u64;
    let mut bit = 1u64 << 62;
    while bit > rem {
        bit = bit >> 2;
    }
    while bit != 0 {
        if rem >= root + bit {
            rem -= root + bit;
            root = (root >> 1) + bit;
        } else {
            root = root >> 1;
        }
        bit = bit >> 2;
    }
    root as u32
}

pub fn compute_sqrt(d: &mut DivSqrt, sched: &mut NdsScheduler) {
    d.sqrt_done = sched.now + SQRT_CYCLES;
    let v = if (d.sqrtcnt & 1) != 0 { d.sqrt_param } else { d.sqrt_param & 0xFFFF_FFFFu64 };
    d.sqrt_result = isqrt(v);
}

pub fn read_reg(d: &DivSqrt, sched: &mut NdsScheduler, offset: u32) -> u32 {
    match offset {
        0x280 => d.divcnt | (if sched.now < d.div_done { 0x8000u32 } else { 0 }),
        0x290 => d.numer as u64 as u32,
        0x294 => ((d.numer as u64) >> 32) as u32,
        0x298 => d.denom as u64 as u32,
        0x29C => ((d.denom as u64) >> 32) as u32,
        0x2A0 => d.quot as u64 as u32,
        0x2A4 => ((d.quot as u64) >> 32) as u32,
        0x2A8 => d.rem as u64 as u32,
        0x2AC => ((d.rem as u64) >> 32) as u32,
        0x2B0 => d.sqrtcnt | (if sched.now < d.sqrt_done { 0x8000u32 } else { 0 }),
        0x2B4 => d.sqrt_result,
        0x2B8 => d.sqrt_param as u32,
        0x2BC => (d.sqrt_param >> 32) as u32,
        _ => 0,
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

pub fn write_reg(d: &mut DivSqrt, sched: &mut NdsScheduler, offset: u32, v: u32, mask: u32) {
    match offset {
        0x280 => {
            d.divcnt = (d.divcnt & !(mask & 3)) | (v & mask & 3);
            compute_div(d, sched);
        }
        0x290 => {
            set_lo(&mut d.numer, v, mask);
            compute_div(d, sched);
        }
        0x294 => {
            set_hi(&mut d.numer, v, mask);
            compute_div(d, sched);
        }
        0x298 => {
            set_lo(&mut d.denom, v, mask);
            compute_div(d, sched);
        }
        0x29C => {
            set_hi(&mut d.denom, v, mask);
            compute_div(d, sched);
        }
        0x2B0 => {
            d.sqrtcnt = (d.sqrtcnt & !(mask & 1)) | (v & mask & 1);
            compute_sqrt(d, sched);
        }
        0x2B8 => {
            d.sqrt_param = (d.sqrt_param & !(mask as u64)) | ((v & mask) as u64);
            compute_sqrt(d, sched);
        }
        0x2BC => {
            d.sqrt_param = (d.sqrt_param & !((mask as u64) << 32)) | (((v & mask) as u64) << 32);
            compute_sqrt(d, sched);
        }
        _ => {}
    }
}
