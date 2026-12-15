//! Buttons, touchscreen and hinge. KEYINPUT 0x4000130 / KEYCNT 0x4000132 on
//! both CPUs (as on the GBA); EXTKEYIN 0x4000136 on the ARM7 only: bit 0 X, 1 Y,
//! 3 debug, 6 pen down (the TSC's /PENIRQ, so only while the last control byte
//! enabled it), 7 hinge closed. Opening the hinge raises the ARM7's IF.22 with
//! no enable of its own (GBATEK "DS Keypad", "DS Interrupts").

use crate::nds::*;

impl Input {
    pub fn keyinput(&self) -> u16 {
        let mut result: u16 = 0x3FF;
        for b in nbA.ord()..=nbL.ord() {
            if (self.held & (1u32 << b)) != 0 {
                result &= !(1u16 << b);
            }
        }
        result
    }

    pub fn extkeyin(&self) -> u16 {
        let mut result: u16 = 0x007F;
        if (self.held & (1u32 << nbX.ord())) != 0 {
            result &= !1u16;
        }
        if (self.held & (1u32 << nbY.ord())) != 0 {
            result &= !2u16;
        }
        if self.touching && self.penirq_enabled {
            result &= !0x40u16;
        }
        if self.lid_closed {
            result |= 0x80;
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
            irq.raise_irq(IrqSource::Keypad);
        }
    }

    pub fn set_lid(&mut self, closed: bool, irq7: &mut IrqCtl) {
        if self.lid_closed && !closed {
            irq7.raise_irq(IrqSource::Lid);
        }
        self.lid_closed = closed;
    }
}
