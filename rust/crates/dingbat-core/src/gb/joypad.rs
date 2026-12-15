use super::*;

impl GbJoypad {
    pub fn joypad_lines(&self) -> u8 {
        // The four input pins: a bit is 0 while a key of a selected group holds
        // its line low.
        let pressed =
            (if (self.down && self.direction_keys) || (self.start && self.button_keys) { 0x08u8 } else { 0u8 })
                | (if (self.up && self.direction_keys) || (self.jselect && self.button_keys) { 0x04u8 } else { 0u8 })
                | (if (self.left && self.direction_keys) || (self.b && self.button_keys) { 0x02u8 } else { 0u8 })
                | (if (self.right && self.direction_keys) || (self.a && self.button_keys) { 0x01u8 } else { 0u8 });
        (!pressed) & 0x0Fu8
    }
}

pub fn new_gb_joypad() -> GbJoypad {
    // Power-on: both select lines low (P1 reads $CF). The DMG boot ROM never
    // writes P1 (mooneye boot_hwio-dmgABCmgb); skip_boot_memory applies what the
    // boot ROMs that do write it leave behind.
    GbJoypad { button_keys: true, direction_keys: true, prev_lines: 0x0F, ..Default::default() }
}

impl GbJoypad {
    pub fn joypad_sync(&mut self) {
        // Re-seed the edge detector without raising an interrupt (state loads).
        self.prev_lines = self.joypad_lines();
    }
}

impl Gb {
    pub fn joypad_update(&mut self) {
        // Raise the joypad interrupt on a high-to-low transition of any input line.
        let now = self.joypad.joypad_lines();
        if (self.joypad.prev_lines & !now & 0x0Fu8) != 0 {
            self.interrupts.joypad_interrupt = true;
        }
        self.joypad.prev_lines = now;
    }

    pub fn joypad_read(&mut self) -> u8 {
        // Bits 6-7 read high; bits 4-5 read back the selection.
        let j = &self.joypad;
        let mut result = 0xC0u8
            | (if j.button_keys { 0u8 } else { 0x20u8 })
            | (if j.direction_keys { 0u8 } else { 0x10u8 })
            | j.joypad_lines();
        // SGB multiplayer: with both groups deselected the low nibble is the
        // current player's joypad ID, $F..$C for players 1..4 (Pan Docs, "Reading
        // Multiple Controllers"); one-player mode pins cur_player at 0.
        if let Some(sgb) = self.sgb.as_ref()
            && !j.button_keys
            && !j.direction_keys
        {
            result = (result & 0xF0u8) | (0x0Fu8 - sgb.cur_player);
        }
        result
    }

    pub fn joypad_write(&mut self, val: u8) {
        self.joypad.button_keys = ((val >> 5) & 0x1) == 0;
        self.joypad.direction_keys = ((val >> 4) & 0x1) == 0;
        // The SGB command-packet stream rides on the same two select lines
        // without disturbing the joypad (Pan Docs, "Command Packet Transfers").
        if self.sgb.is_some() {
            self.sgb_p1_write(val);
        }
        self.joypad_update();
    }

    // Nim's `handle_input(j: GbJoypad; gb: GB; ...)`; renamed because the
    // machine-level `handle_input(gb, inp, pressed)` method (gb.nim) has the same
    // Rust signature.
    pub fn handle_input_joypad(&mut self, inp: Input, pressed: bool) {
        self.wl_mark = self.scheduler.cycles;
        let j = &mut self.joypad;
        match inp {
            Input::UP => j.up = pressed,
            Input::DOWN => j.down = pressed,
            Input::LEFT => j.left = pressed,
            Input::RIGHT => j.right = pressed,
            Input::A => j.a = pressed,
            Input::B => j.b = pressed,
            Input::SELECT => j.jselect = pressed,
            Input::START => j.start = pressed,
            _ => {}
        }
        self.joypad_update();
    }
}

// Timed input for the test harness: key changes on an exact M-cycle.
#[cfg(feature = "test_harness")]
thread_local! {
    // Run from the scheduler's EventType::HandleInput and, with `stopped`, once per
    // step of STOP mode.
    pub static GB_HARNESS_INPUT: core::cell::Cell<Option<fn(&mut Gb, bool)>> = const { core::cell::Cell::new(None) };
    // Opcodes whose fetch calls GB_HARNESS_OP: Nim `set[uint8]`, bit = opcode.
    pub static GB_HARNESS_OPS: core::cell::Cell<[u64; 4]> = const { core::cell::Cell::new([0u64; 4]) };
    pub static GB_HARNESS_OP: core::cell::Cell<Option<fn(&mut Gb, u8)>> = const { core::cell::Cell::new(None) };
}
