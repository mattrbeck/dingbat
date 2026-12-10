//! Port of `src/dingbat/gba/keypad.nim`.

use super::*;

impl Gba {
    pub fn new_keypad(&mut self) -> Keypad {
        let _ = self;
        let mut result = Keypad::default();
        // Bits 10-15 read as 0 (GBATEK, KEYINPUT): idle is 0x03FF, not 0xFFFF.
        result.keyinput = KEYINPUT(0x03FFu16);
        result.keycnt = KEYCNT(0x0000u16);
        result
    }
}

knob!(KEYPAD_IRQ_HOLD: isize = 64);

impl Gba {
    pub fn keypad_condition(&mut self) -> bool {
        let kp = &self.keypad;
        let mask = kp.keycnt.0 & 0x03FFu16;
        let pressed = !kp.keyinput.0 & 0x03FFu16;
        kp.keycnt.irq_enable()
            && (if kp.keycnt.irq_condition() {
                (pressed & mask) == mask // AND: all selected
            } else {
                (pressed & mask) != 0 // OR: any selected
            })
    }

    pub fn check_keypad_irq(&mut self) {
        if !self.keypad_condition() {
            if self.scheduler.has_event(etKeypadIrq) {
                self.scheduler.clear(etKeypadIrq);
            }
            self.keypad.prev_irq_condition = false;
        } else if !self.keypad.prev_irq_condition && !self.scheduler.has_event(etKeypadIrq) {
            self.scheduler.schedule(KEYPAD_IRQ_HOLD, etKeypadIrq);
        }
    }

    pub fn keypad_irq_event(&mut self) {
        if self.keypad_condition() && !self.keypad.prev_irq_condition {
            self.keypad.prev_irq_condition = true;
            self.interrupts.reg_if.set_keypad(true);
            self.schedule_interrupt_check(IRQ_SYNC_DELAY);
        }
    }

    /// What ends Stop mode from the keypad: KEYCNT's key condition with its IRQ
    /// enable ignored, as a level.
    pub fn stop_key_condition(&mut self) -> bool {
        let kp = &self.keypad;
        let mask = kp.keycnt.0 & 0x03FFu16;
        let pressed = !kp.keyinput.0 & 0x03FFu16;
        if kp.keycnt.irq_condition() { (pressed & mask) == mask } else { (pressed & mask) != 0 }
    }
}

#[cfg(feature = "test_harness")]
thread_local! {
    // Latency-probe instrumentation: records every KEYINPUT read (low byte)
    pub static keyinput_reads: core::cell::Cell<isize> = const { core::cell::Cell::new(0) };
    pub static keyinput_last_read: core::cell::Cell<u16> = const { core::cell::Cell::new(0xFFFFu16) };
}

impl Gba {
    /// Nim `[]` on Keypad.
    pub fn keypad_read(&mut self, io_addr: u32) -> u8 {
        match io_addr {
            0x130..=0x131 => {
                #[cfg(feature = "test_harness")]
                {
                    if (io_addr & 1) == 0 {
                        keyinput_reads.with(|c| c.set(c.get() + 1));
                        let v = self.keypad.keyinput.0;
                        keyinput_last_read.with(|c| c.set(v));
                    }
                }
                read(self.keypad.keyinput, (io_addr & 1) as isize)
            }
            0x132..=0x133 => read(self.keypad.keycnt, (io_addr & 1) as isize),
            // PORT: Nim raises an (uncaught) Exception; a panic here.
            _ => panic!("Unreachable keypad read {}", hex_str_u32(io_addr, true)),
        }
    }

    /// Atomic 16-bit KEYCNT store: commit the whole value, then one IRQ check.
    pub fn write_keycnt16(&mut self, value: u16) {
        self.keypad.keycnt = KEYCNT(value);
        self.keypad.keycnt.set_not_used(0);
        self.check_keypad_irq();
    }

    /// Nim `[]=` on Keypad.
    pub fn keypad_write(&mut self, io_addr: u32, value: u8) {
        // Genuine 8-bit stores: one commit of the merged value, one check.
        match io_addr {
            0x132 => {
                write(&mut self.keypad.keycnt, value, 0);
                self.keypad.keycnt.set_not_used(0);
                self.check_keypad_irq();
            }
            0x133 => {
                write(&mut self.keypad.keycnt, value, 1);
                self.keypad.keycnt.set_not_used(0);
                self.check_keypad_irq();
            }
            _ => {} // KEYINPUT is read-only
        }
    }

    /// Nim keypad `handle_input` (name settled in PORT_NOTES).
    pub fn handle_input_keypad(&mut self, input: Input, pressed: bool) {
        match input {
            Input::UP => self.keypad.keyinput.set_up(!pressed),
            Input::DOWN => self.keypad.keyinput.set_down(!pressed),
            Input::LEFT => self.keypad.keyinput.set_left(!pressed),
            Input::RIGHT => self.keypad.keyinput.set_right(!pressed),
            Input::A => self.keypad.keyinput.set_a(!pressed),
            Input::B => self.keypad.keyinput.set_b(!pressed),
            Input::SELECT => self.keypad.keyinput.set_select(!pressed),
            Input::START => self.keypad.keyinput.set_start(!pressed),
            Input::L => self.keypad.keyinput.set_l(!pressed),
            Input::R => self.keypad.keyinput.set_r(!pressed),
        }
        self.check_keypad_irq();
        if self.cpu.stopped {
            self.schedule_interrupt_check(0); // stop_key_condition
        }
    }
}
