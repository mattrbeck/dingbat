//! Port of src/dingbat/nds/io/input.nim.

use crate::nds::*;

pub fn keyinput(inp: &Input) -> u16 {
    let mut result: u16 = 0x3FF;
    for b in nbA.ord()..=nbL.ord() {
        if (inp.held & (1u32 << b)) != 0 {
            result = result & !(1u16 << b);
        }
    }
    result
}

pub fn extkeyin(inp: &Input) -> u16 {
    let mut result: u16 = 0x007F;
    if (inp.held & (1u32 << nbX.ord())) != 0 {
        result = result & !1u16;
    }
    if (inp.held & (1u32 << nbY.ord())) != 0 {
        result = result & !2u16;
    }
    if inp.touching && inp.penirq_enabled {
        result = result & !0x40u16;
    }
    if inp.lid_closed {
        result = result | 0x80;
    }
    result
}

pub fn check_keypad_irq(inp: &Input, keycnt: u16, irq: &mut IrqCtl) {
    if (keycnt & 0x4000) == 0 {
        return;
    }
    let sel = keycnt & 0x3FF;
    let pressed = (!keyinput(inp)) & 0x3FF;
    let hit = if (keycnt & 0x8000) != 0 { (pressed & sel) == sel } else { (pressed & sel) != 0 };
    if hit && sel != 0 {
        irq::raise_irq(irq, irqKeypad);
    }
}

pub fn set_lid(inp: &mut Input, closed: bool, irq7: &mut IrqCtl) {
    if inp.lid_closed && !closed {
        irq::raise_irq(irq7, irqLid);
    }
    inp.lid_closed = closed;
}
