use super::*;

pub fn joypad_lines(j: &GbJoypad) -> u8 {
    // The four input pins: a bit is 0 while a key of a selected group holds
    // its line low.
    let pressed = (if (j.down && j.direction_keys) || (j.start && j.button_keys) { 0x08u8 } else { 0u8 })
        | (if (j.up && j.direction_keys) || (j.jselect && j.button_keys) { 0x04u8 } else { 0u8 })
        | (if (j.left && j.direction_keys) || (j.b && j.button_keys) { 0x02u8 } else { 0u8 })
        | (if (j.right && j.direction_keys) || (j.a && j.button_keys) { 0x01u8 } else { 0u8 });
    (!pressed) & 0x0Fu8
}

pub fn new_gb_joypad() -> GbJoypad {
    // Power-on: both select lines low (P1 reads $CF).
    GbJoypad { button_keys: true, direction_keys: true, prev_lines: 0x0F, ..Default::default() }
}

pub fn joypad_sync(j: &mut GbJoypad) {
    // Re-seed the edge detector without raising an interrupt (state loads).
    j.prev_lines = joypad_lines(j);
}

pub fn joypad_update(gb: &mut Gb) {
    // Raise the joypad interrupt on a high-to-low transition of any input line.
    let now = joypad_lines(&gb.joypad);
    if (gb.joypad.prev_lines & !now & 0x0Fu8) != 0 {
        gb.interrupts.joypad_interrupt = true;
    }
    gb.joypad.prev_lines = now;
}

pub fn joypad_read(gb: &mut Gb) -> u8 {
    // Bits 6-7 read high; bits 4-5 read back the selection.
    let j = &gb.joypad;
    let mut result = 0xC0u8
        | (if j.button_keys { 0u8 } else { 0x20u8 })
        | (if j.direction_keys { 0u8 } else { 0x10u8 })
        | joypad_lines(j);
    // SGB multiplayer: with both groups deselected the low nibble is the
    // current player's joypad ID.
    if gb.sgb.is_some() && !j.button_keys && !j.direction_keys {
        result = (result & 0xF0u8) | (0x0Fu8 - gb.sgb.as_ref().unwrap().cur_player);
    }
    result
}

pub fn joypad_write(gb: &mut Gb, val: u8) {
    gb.joypad.button_keys = ((val >> 5) & 0x1) == 0;
    gb.joypad.direction_keys = ((val >> 4) & 0x1) == 0;
    // The SGB command-packet stream rides on the same two select lines.
    if gb.sgb.is_some() {
        sgb_p1_write(gb, val);
    }
    joypad_update(gb);
}

// PORT: Nim's `handle_input(j: GbJoypad; gb: GB; ...)`; renamed because the
// machine-level `handle_input(gb, inp, pressed)` method (gb.nim) has the same
// Rust signature.
pub fn handle_input_joypad(gb: &mut Gb, inp: Input, pressed: bool) {
    gb.wl_mark = gb.scheduler.cycles;
    let j = &mut gb.joypad;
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
    joypad_update(gb);
}

// Timed input for the test harness: key changes on an exact M-cycle.
#[cfg(feature = "test_harness")]
thread_local! {
    // Run from the scheduler's etHandleInput and, with `stopped`, once per
    // step of STOP mode.
    pub static gb_harness_input: core::cell::Cell<Option<fn(&mut Gb, bool)>> = const { core::cell::Cell::new(None) };
    // Opcodes whose fetch calls gb_harness_op: Nim `set[uint8]`, bit = opcode.
    pub static gb_harness_ops: core::cell::Cell<[u64; 4]> = const { core::cell::Cell::new([0u64; 4]) };
    pub static gb_harness_op: core::cell::Cell<Option<fn(&mut Gb, u8)>> = const { core::cell::Cell::new(None) };
}
