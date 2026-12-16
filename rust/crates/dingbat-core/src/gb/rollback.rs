//! Input-rollback netplay over the local 2-core GB link: common/rollback.rs
//! driving a GbLink.

use super::*;
pub use crate::common::rollback::{RollbackStatus, new_rollback_session};

pub type GbRollbackSession = crate::common::rollback::RollbackSession<GbLink>;

/// The joypad's held keys and its interrupt edge detector.
#[derive(Clone, Copy, Default)]
pub struct GbHeldKeys {
    pub down: bool,
    pub up: bool,
    pub left: bool,
    pub right: bool,
    pub start: bool,
    pub jselect: bool,
    pub b: bool,
    pub a: bool,
    pub prev_lines: u8,
}

impl crate::common::rollback::RollbackLink for GbLink {
    type Snapshot = GbLinkSnapshot;
    type Held = GbHeldKeys;

    fn rb_capture(&mut self) -> GbLinkSnapshot {
        self.capture_state()
    }
    fn rb_restore(&mut self, s: &GbLinkSnapshot) -> Result<(), StateError> {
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
    fn rb_held(&self, core: usize) -> GbHeldKeys {
        let j = &self.cores[core].joypad;
        GbHeldKeys {
            down: j.down,
            up: j.up,
            left: j.left,
            right: j.right,
            start: j.start,
            jselect: j.jselect,
            b: j.b,
            a: j.a,
            prev_lines: j.prev_lines,
        }
    }
    fn rb_set_held(&mut self, core: usize, k: GbHeldKeys) {
        let j = &mut self.cores[core].joypad;
        j.down = k.down;
        j.up = k.up;
        j.left = k.left;
        j.right = k.right;
        j.start = k.start;
        j.jselect = k.jselect;
        j.b = k.b;
        j.a = k.a;
        j.prev_lines = k.prev_lines;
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
