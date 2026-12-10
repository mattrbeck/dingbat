//! Port of `src/dingbat/gba/reg.nim`'s procs. Its types (CpuMode and the
//! bitfield registers) are in types.rs.
//!
//! PORT: `read`/`write` are overloaded over GbaReg16, BGREF and
//! uint16/uint32 in Nim; here they are one generic pair over `RegBytes`.
//! `num` (BGAFF and BGREF) and `layer_target` are methods on the register.

use super::*;

pub trait RegBytes: Copy {
    fn reg_read(self, byte_num: isize) -> u8;
    fn reg_write(&mut self, value: u8, byte_num: isize);
}

macro_rules! reg_bytes16 {
    ($($t:ident),*) => { $(
        impl RegBytes for $t {
            #[inline(always)]
            fn reg_read(self, byte_num: isize) -> u8 {
                (self.0 >> (8 * byte_num) as u32) as u8
            }
            #[inline(always)]
            fn reg_write(&mut self, value: u8, byte_num: isize) {
                let shift = (8 * byte_num) as u32;
                let mask = !(0xFFu16 << shift);
                *self = $t((mask & self.0) | ((value as u16) << shift));
            }
        }
    )* };
}
reg_bytes16!(
    WAITCNT,
    InterruptReg,
    SOUNDCNT_L,
    SOUNDCNT_H,
    SOUNDBIAS,
    DMACNT,
    TMCNT,
    DISPCNT,
    DISPSTAT,
    BGCNT,
    BGOFS,
    BGAFF,
    WINH,
    WINV,
    WININ,
    WINOUT,
    MOSAIC,
    BLDCNT,
    BLDALPHA,
    BLDY,
    KEYINPUT,
    KEYCNT
);

impl RegBytes for BGREF {
    #[inline(always)]
    fn reg_read(self, byte_num: isize) -> u8 {
        (self.0 >> (8 * byte_num) as u32) as u8
    }
    #[inline(always)]
    fn reg_write(&mut self, value: u8, byte_num: isize) {
        let shift = (8 * byte_num) as u32;
        let mask = !(0xFFu32 << shift);
        *self = BGREF((mask & self.0) | ((value as u32) << shift));
    }
}

impl RegBytes for u16 {
    #[inline(always)]
    fn reg_read(self, byte_num: isize) -> u8 {
        (self >> (8 * byte_num) as u32) as u8
    }
    #[inline(always)]
    fn reg_write(&mut self, value: u8, byte_num: isize) {
        let shift = (8 * byte_num) as u32;
        let mask = !(0xFFu16 << shift);
        *self = (mask & *self) | ((value as u16) << shift);
    }
}

impl RegBytes for u32 {
    #[inline(always)]
    fn reg_read(self, byte_num: isize) -> u8 {
        (self >> (8 * byte_num) as u32) as u8
    }
    #[inline(always)]
    fn reg_write(&mut self, value: u8, byte_num: isize) {
        let shift = (8 * byte_num) as u32;
        let mask = !(0xFFu32 << shift);
        *self = (mask & *self) | ((value as u32) << shift);
    }
}

/// Nim `read(reg, byte_num)`: byte `byte_num` of the register.
#[inline(always)]
pub fn read<R: RegBytes>(reg: R, byte_num: isize) -> u8 {
    reg.reg_read(byte_num)
}

/// Nim `write(reg, value, byte_num)`: replace byte `byte_num`.
#[inline(always)]
pub fn write<R: RegBytes>(reg: &mut R, value: u8, byte_num: isize) {
    reg.reg_write(value, byte_num)
}

impl BGAFF {
    #[inline(always)]
    pub fn num(self) -> i16 {
        self.0 as i16
    }
}

impl BGREF {
    #[inline(always)]
    pub fn num(self) -> i32 {
        ((self.0 << 4) as i32) >> 4
    }
}

impl BLDCNT {
    #[inline(always)]
    pub fn layer_target(self, layer: isize, target: isize) -> bool {
        bit(self.0, layer + (target - 1) * 8)
    }
}
