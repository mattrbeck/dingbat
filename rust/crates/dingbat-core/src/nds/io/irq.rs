//! Port of src/dingbat/nds/io/irq.nim.

use crate::nds::*;

#[inline]
pub fn raise_irq(c: &mut IrqCtl, src: IrqSource) {
    c.iff = c.iff | (1u32 << src.ord());
}

#[inline]
pub fn raise_bit(c: &mut IrqCtl, bit: isize) {
    c.iff = c.iff | (1u32 << bit);
}

#[inline]
pub fn line(c: &IrqCtl) -> bool {
    (c.ime & 1) != 0 && (c.ie & c.iff) != 0
}

#[inline]
pub fn wake(c: &IrqCtl) -> bool {
    (c.ie & c.iff) != 0
}

pub fn read_reg(c: &IrqCtl, offset: u32) -> u32 {
    match offset {
        0x208 => c.ime,
        0x210 => c.ie,
        0x214 => c.iff,
        _ => 0,
    }
}

pub fn write_reg(c: &mut IrqCtl, offset: u32, v: u32, mask: u32) {
    match offset {
        0x208 => c.ime = (c.ime & !mask) | (v & mask & 1),
        0x210 => c.ie = (c.ie & !mask) | (v & mask),
        0x214 => c.iff = c.iff & !(v & mask), // write 1 to acknowledge
        _ => {}
    }
}
