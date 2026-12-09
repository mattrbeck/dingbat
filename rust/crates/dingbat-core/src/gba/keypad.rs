//! Port of `src/dingbat/gba/keypad.nim`.

use super::*;

pub fn new_keypad(gba: &mut Gba) -> Keypad {
    let _ = gba;
    let mut result = Keypad::default();
    // Bits 10-15 read as 0 (GBATEK, KEYINPUT): idle is 0x03FF, not 0xFFFF.
    result.keyinput = KEYINPUT(0x03FFu16);
    result.keycnt = KEYCNT(0x0000u16);
    result
}

knob!(KEYPAD_IRQ_HOLD: isize = 64);

pub fn keypad_condition(gba: &mut Gba) -> bool {
    let kp = &gba.keypad;
    let mask = kp.keycnt.0 & 0x03FFu16;
    let pressed = !kp.keyinput.0 & 0x03FFu16;
    kp.keycnt.irq_enable()
        && (if kp.keycnt.irq_condition() {
            (pressed & mask) == mask // AND: all selected
        } else {
            (pressed & mask) != 0 // OR: any selected
        })
}

pub fn check_keypad_irq(gba: &mut Gba) {
    if !keypad_condition(gba) {
        if gba.scheduler.has_event(etKeypadIrq) {
            gba.scheduler.clear(etKeypadIrq);
        }
        gba.keypad.prev_irq_condition = false;
    } else if !gba.keypad.prev_irq_condition && !gba.scheduler.has_event(etKeypadIrq) {
        gba.scheduler.schedule(KEYPAD_IRQ_HOLD, etKeypadIrq);
    }
}

pub fn keypad_irq_event(gba: &mut Gba) {
    if keypad_condition(gba) && !gba.keypad.prev_irq_condition {
        gba.keypad.prev_irq_condition = true;
        gba.interrupts.reg_if.set_keypad(true);
        schedule_interrupt_check(gba, IRQ_SYNC_DELAY);
    }
}

/// What ends Stop mode from the keypad: KEYCNT's key condition with its IRQ
/// enable ignored, as a level.
pub fn stop_key_condition(gba: &mut Gba) -> bool {
    let kp = &gba.keypad;
    let mask = kp.keycnt.0 & 0x03FFu16;
    let pressed = !kp.keyinput.0 & 0x03FFu16;
    if kp.keycnt.irq_condition() {
        (pressed & mask) == mask
    } else {
        (pressed & mask) != 0
    }
}

#[cfg(feature = "test_harness")]
thread_local! {
    // Latency-probe instrumentation: records every KEYINPUT read (low byte)
    pub static keyinput_reads: core::cell::Cell<isize> = const { core::cell::Cell::new(0) };
    pub static keyinput_last_read: core::cell::Cell<u16> = const { core::cell::Cell::new(0xFFFFu16) };
}

/// Nim `[]` on Keypad.
pub fn keypad_read(gba: &mut Gba, io_addr: u32) -> u8 {
    match io_addr {
        0x130..=0x131 => {
            #[cfg(feature = "test_harness")]
            {
                if (io_addr & 1) == 0 {
                    keyinput_reads.with(|c| c.set(c.get() + 1));
                    let v = gba.keypad.keyinput.0;
                    keyinput_last_read.with(|c| c.set(v));
                }
            }
            read(gba.keypad.keyinput, (io_addr & 1) as isize)
        }
        0x132..=0x133 => read(gba.keypad.keycnt, (io_addr & 1) as isize),
        // PORT: Nim raises an (uncaught) Exception; a panic here.
        _ => panic!("Unreachable keypad read {}", hex_str_u32(io_addr, true)),
    }
}

/// Atomic 16-bit KEYCNT store: commit the whole value, then one IRQ check.
pub fn write_keycnt16(gba: &mut Gba, value: u16) {
    gba.keypad.keycnt = KEYCNT(value);
    gba.keypad.keycnt.set_not_used(0);
    check_keypad_irq(gba);
}

/// Nim `[]=` on Keypad.
pub fn keypad_write(gba: &mut Gba, io_addr: u32, value: u8) {
    // Genuine 8-bit stores: one commit of the merged value, one check.
    match io_addr {
        0x132 => {
            write(&mut gba.keypad.keycnt, value, 0);
            gba.keypad.keycnt.set_not_used(0);
            check_keypad_irq(gba);
        }
        0x133 => {
            write(&mut gba.keypad.keycnt, value, 1);
            gba.keypad.keycnt.set_not_used(0);
            check_keypad_irq(gba);
        }
        _ => {} // KEYINPUT is read-only
    }
}

/// Nim keypad `handle_input` (name settled in PORT_NOTES).
pub fn handle_input_keypad(gba: &mut Gba, input: Input, pressed: bool) {
    match input {
        Input::UP => gba.keypad.keyinput.set_up(!pressed),
        Input::DOWN => gba.keypad.keyinput.set_down(!pressed),
        Input::LEFT => gba.keypad.keyinput.set_left(!pressed),
        Input::RIGHT => gba.keypad.keyinput.set_right(!pressed),
        Input::A => gba.keypad.keyinput.set_a(!pressed),
        Input::B => gba.keypad.keyinput.set_b(!pressed),
        Input::SELECT => gba.keypad.keyinput.set_select(!pressed),
        Input::START => gba.keypad.keyinput.set_start(!pressed),
        Input::L => gba.keypad.keyinput.set_l(!pressed),
        Input::R => gba.keypad.keyinput.set_r(!pressed),
    }
    check_keypad_irq(gba);
    if gba.cpu.stopped {
        schedule_interrupt_check(gba, 0); // stop_key_condition
    }
}
