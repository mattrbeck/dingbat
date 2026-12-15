//! Port of `src/dingbat/gba/keypad.nim`.

use super::*;

impl Gba {
    pub fn new_keypad(&self) -> Keypad {
        Keypad {
            // Bits 10-15 read as 0 (GBATEK, KEYINPUT): idle is 0x03FF, not 0xFFFF;
            // games computing pressed keys as KEYINPUT ^ 0x03FF would see phantoms.
            keyinput: KEYINPUT(0x03FFu16),
            keycnt: KEYCNT(0x0000u16),
            ..Default::default()
        }
    }
}

// The KEYCNT condition reaches IF only once it has held KEYPAD_IRQ_HOLD cycles,
// and only on its rising edge (AGB SP, payloads/keyirq2.s; docs/dev/playtest-bugs.md
// §61): after an acknowledge it never comes again while the condition holds; a
// true condition of up to ~40 cycles is never caught, ~68 always is. So a
// byte-wise KEYCNT rewrite passing through a matching value raises nothing.
knob!(KEYPAD_IRQ_HOLD: isize = 64);

impl Gba {
    pub fn keypad_condition(&self) -> bool {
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
            if self.scheduler.has_event(EventType::KeypadIrq) {
                self.scheduler.clear(EventType::KeypadIrq);
            }
            self.keypad.prev_irq_condition = false;
        } else if !self.keypad.prev_irq_condition && !self.scheduler.has_event(EventType::KeypadIrq) {
            self.scheduler.schedule(KEYPAD_IRQ_HOLD, EventType::KeypadIrq);
        }
    }

    pub fn keypad_irq_event(&mut self) {
        if self.keypad_condition() && !self.keypad.prev_irq_condition {
            self.keypad.prev_irq_condition = true;
            self.interrupts.reg_if.set_keypad(true);
            self.schedule_interrupt_check(IRQ_SYNC_DELAY);
        }
    }

    /// What ends Stop mode from the keypad: KEYCNT's key condition (AND: every
    /// selected key held, vacuously true with none; OR: any) with its IRQ
    /// enable ignored, as a level. Puyo Pop Fever sleeps with KEYCNT 0x8304
    /// (enable clear) and wakes on the keys; Ghost Rider Stops again under
    /// 0xC000 (no key) with the first wake's IF acknowledged, and must return.
    /// Pinned on the console by payloads/keyirq.s.
    pub fn stop_key_condition(&self) -> bool {
        let kp = &self.keypad;
        let mask = kp.keycnt.0 & 0x03FFu16;
        let pressed = !kp.keyinput.0 & 0x03FFu16;
        if kp.keycnt.irq_condition() { (pressed & mask) == mask } else { (pressed & mask) != 0 }
    }
}

#[cfg(feature = "test_harness")]
thread_local! {
    // Latency-probe instrumentation: records every KEYINPUT read (low byte)
    pub static KEYINPUT_READS: core::cell::Cell<isize> = const { core::cell::Cell::new(0) };
    pub static KEYINPUT_LAST_READ: core::cell::Cell<u16> = const { core::cell::Cell::new(0xFFFFu16) };
}

impl Gba {
    /// Nim `[]` on Keypad.
    pub fn keypad_read(&self, io_addr: u32) -> u8 {
        match io_addr {
            0x130..=0x131 => {
                #[cfg(feature = "test_harness")]
                {
                    if (io_addr & 1) == 0 {
                        KEYINPUT_READS.with(|c| c.set(c.get() + 1));
                        let v = self.keypad.keyinput.0;
                        KEYINPUT_LAST_READ.with(|c| c.set(v));
                    }
                }
                read(self.keypad.keyinput, (io_addr & 1) as usize)
            }
            0x132..=0x133 => read(self.keypad.keycnt, (io_addr & 1) as usize),
            _ => panic!("Unreachable keypad read {}", hex_str_u32(io_addr, true)),
        }
    }

    /// Atomic 16-bit KEYCNT store: commit the whole value, then one IRQ check.
    /// Two byte writes would pass 0xC00F -> 0x0000 through 0xC000, which
    /// matches vacuously (GBA Video carts boot-loop on it).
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
