//! What a key, a menu or a window asked of the main loop, until the loop
//! gets to a point where it can be done.

#[derive(Clone, Debug, Default)]
pub struct Pending {
    pub step: bool, // frame advance: one frame while paused
    pub save: bool, // Quick Save (slot 0)
    pub load: bool, // Quick Load
    /// Slots the Save States window's Save waits to write
    pub slots: Vec<isize>,
}

impl Pending {
    /// The frame to run while paused, if one was asked for. Read once per
    /// iteration. A link that came up since the press drops it.
    pub fn take_step(&mut self, paused: bool, linked: bool) -> bool {
        std::mem::take(&mut self.step) && paused && !linked
    }

    /// The Save States window's Save. True: write the slot now. A linked
    /// frame parked on the peer (`mid_frame`) finishes first.
    pub fn slot_save(&mut self, slot: isize, mid_frame: bool) -> bool {
        if mid_frame && !self.slots.contains(&slot) {
            self.slots.push(slot);
        }
        !mid_frame
    }

    /// The window's Delete: a Save waiting for the slot (0 is Quick
    /// Save's) goes with it.
    pub fn slot_delete(&mut self, slot: isize) {
        self.slots.retain(|s| *s != slot);
        if slot == 0 {
            self.save = false;
        }
    }

    /// Something waits, and the core is at a frame boundary to do it.
    pub fn states_due(&self, mid_frame: bool) -> bool {
        (self.save || self.load || !self.slots.is_empty()) && !mid_frame
    }

    pub fn clear(&mut self) {
        *self = Pending::default();
    }
}
