//! Input-rollback netplay over the local 2-core link: common/rollback.rs
//! driving a Link.

use super::*;
pub use crate::common::rollback::{RollbackStatus, new_rollback_session};

pub type RollbackSession = crate::common::rollback::RollbackSession<Link>;

impl crate::common::rollback::RollbackLink for Link {
    type Snapshot = LinkSnapshot;
    /// KEYINPUT: the image keeps KEYCNT and the interrupt edge
    /// (`prev_irq_condition`), not the keys (save_keypad_state).
    type Held = u16;

    fn rb_capture(&mut self) -> LinkSnapshot {
        self.capture_state()
    }
    fn rb_restore(&mut self, s: &LinkSnapshot) -> Result<(), StateError> {
        self.restore_state(s)
    }
    fn rb_step(&mut self) {
        self.step_frame_link();
    }
    fn rb_checksum(&mut self) -> u64 {
        self.state_checksum()
    }
    fn rb_cores(&self) -> usize {
        self.cores.len()
    }
    fn rb_input(&mut self, core: usize, input: Input, pressed: bool) {
        self.cores[core].handle_input(input, pressed);
    }
    fn rb_held(&self, core: usize) -> u16 {
        self.cores[core].keypad.keyinput.0
    }
    fn rb_set_held(&mut self, core: usize, k: u16) {
        self.cores[core].keypad.keyinput = KEYINPUT(k);
    }
    fn rb_state_bytes(&mut self, core: usize) -> Vec<u8> {
        self.cores[core].state_bytes(false)
    }
    fn rb_take_audio(&mut self, core: usize) -> (bool, usize) {
        let apu = &mut self.cores[core].apu;
        let a = (apu.owns_audio, apu.buffer_pos);
        apu.owns_audio = false;
        a
    }
    fn rb_put_audio(&mut self, core: usize, a: (bool, usize)) {
        let apu = &mut self.cores[core].apu;
        (apu.owns_audio, apu.buffer_pos) = a;
    }
    fn rb_replay_mute(&mut self, core: usize, on: bool) {
        self.cores[core].replay_mute = on;
    }
}
