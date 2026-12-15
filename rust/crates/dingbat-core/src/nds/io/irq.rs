//! Per-CPU interrupt controller: IME 0x4000208, IE 0x4000210, IF 0x4000214,
//! both 32-bit on the DS. The GBA's bits 0-13 keep their meaning; the DS lines
//! are in docs/nds/gbatek-notes.md, "Interrupts".

use crate::nds::*;

impl IrqCtl {
    #[inline]
    pub fn raise_irq(&mut self, src: IrqSource) {
        self.iff |= 1u32 << src.ord();
    }

    #[inline]
    pub fn raise_bit(&mut self, bit: usize) {
        self.iff |= 1u32 << bit;
    }

    #[inline]
    pub fn line(&self) -> bool {
        (self.ime & 1) != 0 && (self.ie & self.iff) != 0
    }

    #[inline]
    pub fn wake(&self) -> bool {
        (self.ie & self.iff) != 0
    }

    pub fn read_reg(&self, offset: u32) -> u32 {
        match offset {
            0x208 => self.ime,
            0x210 => self.ie,
            0x214 => self.iff,
            _ => 0,
        }
    }

    pub fn write_reg(&mut self, offset: u32, v: u32, mask: u32) {
        match offset {
            0x208 => self.ime = (self.ime & !mask) | (v & mask & 1),
            0x210 => self.ie = (self.ie & !mask) | (v & mask),
            0x214 => self.iff &= !(v & mask), // write 1 to acknowledge
            _ => {}
        }
    }
}
