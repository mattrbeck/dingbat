//! Port of src/dingbat/nds/io/input.nim.

use crate::nds::*;

impl Input {
    pub fn keyinput(&self) -> u16 {
        let mut result: u16 = 0x3FF;
        for b in nbA.ord()..=nbL.ord() {
            if (self.held & (1u32 << b)) != 0 {
                result = result & !(1u16 << b);
            }
        }
        result
    }

    pub fn extkeyin(&self) -> u16 {
        let mut result: u16 = 0x007F;
        if (self.held & (1u32 << nbX.ord())) != 0 {
            result = result & !1u16;
        }
        if (self.held & (1u32 << nbY.ord())) != 0 {
            result = result & !2u16;
        }
        if self.touching && self.penirq_enabled {
            result = result & !0x40u16;
        }
        if self.lid_closed {
            result = result | 0x80;
        }
        result
    }

    pub fn check_keypad_irq(&self, keycnt: u16, irq: &mut IrqCtl) {
        if (keycnt & 0x4000) == 0 {
            return;
        }
        let sel = keycnt & 0x3FF;
        let pressed = (!self.keyinput()) & 0x3FF;
        let hit = if (keycnt & 0x8000) != 0 { (pressed & sel) == sel } else { (pressed & sel) != 0 };
        if hit && sel != 0 {
            irq.raise_irq(irqKeypad);
        }
    }

    pub fn set_lid(&mut self, closed: bool, irq7: &mut IrqCtl) {
        if self.lid_closed && !closed {
            irq7.raise_irq(irqLid);
        }
        self.lid_closed = closed;
    }
}
