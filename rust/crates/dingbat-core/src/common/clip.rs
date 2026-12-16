//! Retroactive clip capture ("Clip that!"): a state anchor every second and
//! the held buttons every frame, over the last minute. A replay from the
//! anchor at or before a clip's start rebuilds the frames the player saw.
//! GB and GBA only.

use crate::common::input::Input;
use crate::common::serialize::bgr555_bytes;
use crate::common::zippy::{self, BEST_SPEED, dfZlib};
use crate::solo::Solo;

pub const CLIP_SNAP_INTERVAL: isize = 60; // anchor + thumbnail cadence (frames)
pub const CLIP_MAX_FRAMES: isize = 60 * 60; // rolling history window (~60 s)

#[derive(Clone, Default)]
pub struct ClipAnchor {
    pub frame: isize,    // canonical frame index this state is the start of
    pub packed: Vec<u8>, // zlib'd state payload
    pub thumb: Vec<u8>,  // zlib'd BGR555 thumbnail
    pub tw: isize,
    pub th: isize,
}

#[derive(Default)]
pub struct ClipRing {
    /// The anchors' budget; the thumbnails are not to cut the window short.
    pub cap_bytes: isize,
    pub anchors: Vec<ClipAnchor>,
    anchor_bytes: isize,
    inputs: Vec<u16>,       // button mask per canonical frame
    inputs_start: isize,    // frame of inputs[0]
    pub frame_index: isize, // canonical frames since the core started (or a state loaded)
    pub buttons: u16,       // what the player holds
    live_stash: Vec<u8>,    // the live state while a replay runs
    cursor: isize,
    end: isize,
    pub replaying: bool,
    /// (rewind snapshot id, frame it starts), oldest first.
    snapshot_frames: Vec<(isize, isize)>,
    pub strip_thumbs: Vec<u8>,
    pub strip_ago: Vec<isize>,
    pub strip_w: isize,
    pub strip_h: isize,
}

fn unzip(data: &[u8]) -> Option<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec_zlib(data).ok()
}

fn zip(data: &[u8]) -> Vec<u8> {
    zippy::compress(data, BEST_SPEED, dfZlib).expect("zippy")
}

impl ClipRing {
    pub fn new(cap_bytes: isize) -> ClipRing {
        ClipRing { cap_bytes, ..Default::default() }
    }

    /// Empty, the count back at 0: a new core, or a state from elsewhere.
    pub fn reset(&mut self) {
        self.anchors.truncate(0);
        self.anchor_bytes = 0;
        self.inputs.truncate(0);
        self.inputs_start = 0;
        self.frame_index = 0;
        self.buttons = 0;
        self.live_stash = Vec::new();
        self.replaying = false;
        self.snapshot_frames.truncate(0);
    }

    pub fn set_button(&mut self, id: i32, down: bool) {
        if down {
            self.buttons |= 1u16 << id;
        } else {
            self.buttons &= !(1u16 << id);
        }
    }

    /// Once per canonical frame, before it steps (not while replaying).
    pub fn note_frame(&mut self, m: &mut Solo) {
        if self.frame_index % CLIP_SNAP_INTERVAL == 0 {
            let payload = m.state_payload();
            let n = (m.width() * m.height()) as usize;
            let a = ClipAnchor {
                frame: self.frame_index,
                packed: zip(&payload),
                thumb: zip(&bgr555_bytes(&m.framebuffer()[..n])),
                tw: m.width(),
                th: m.height(),
            };
            self.anchor_bytes += a.packed.len() as isize;
            self.anchors.push(a);
        }
        self.inputs.push(self.buttons);
        self.frame_index += 1;
        // Evict from the front by time, then by bytes.
        let oldest = self.frame_index - CLIP_MAX_FRAMES;
        while self.anchors.len() > 1 && self.anchors[1].frame <= oldest {
            self.anchor_bytes -= self.anchors[0].packed.len() as isize;
            self.anchors.remove(0);
        }
        while self.anchors.len() > 1 && self.anchor_bytes > self.cap_bytes {
            self.anchor_bytes -= self.anchors[0].packed.len() as isize;
            self.anchors.remove(0);
        }
        if let Some(a) = self.anchors.first() {
            let drop = a.frame - self.inputs_start;
            if drop > 0 && drop <= self.inputs.len() as isize {
                self.inputs.drain(..drop as usize);
                self.inputs_start += drop;
            }
        }
    }

    /// How far back a clip may start, in frames.
    pub fn history_frames(&self) -> isize {
        self.anchors.first().map_or(0, |a| self.frame_index - a.frame)
    }

    /// Up to `max_samples` anchor thumbnails spread across the window, newest
    /// first, into `strip_*`. Returns the count.
    pub fn scrub_generate(&mut self, max_samples: i32) -> i32 {
        self.strip_thumbs = Vec::new();
        self.strip_ago = Vec::new();
        let usable: Vec<usize> = (0..self.anchors.len()).rev().filter(|&i| !self.anchors[i].thumb.is_empty()).collect();
        if usable.is_empty() {
            return 0;
        }
        let n = (max_samples as isize).clamp(1, usable.len() as isize);
        for s in 0..n {
            // Not a fixed stride: that misses the oldest frame when the count doesn't divide.
            let i = usable[if n == 1 { 0 } else { (s * (usable.len() as isize - 1) / (n - 1)) as usize }];
            let a = &self.anchors[i];
            let Some(pixels) = unzip(&a.thumb) else { continue };
            self.strip_w = a.tw;
            self.strip_h = a.th;
            self.strip_thumbs.extend_from_slice(&pixels);
            self.strip_ago.push(self.frame_index - a.frame);
        }
        self.strip_ago.len() as i32
    }

    pub fn strip_frames_ago(&self, sample: i32) -> i32 {
        usize::try_from(sample).ok().and_then(|i| self.strip_ago.get(i)).map_or(0, |&a| a as i32)
    }

    /// Arms a replay of [start_ago, end_ago) frames before now: the live state
    /// stashed, the anchor at or before the start on the machine, the printer
    /// muted (a replay re-sends bytes it has had). The frame to pre-roll to
    /// (`preroll`), None with no usable history.
    pub fn begin(&mut self, m: &mut Solo, start_ago: i32, end_ago: i32) -> Option<isize> {
        if self.replaying || self.anchors.is_empty() {
            return None;
        }
        // Clamped to what history covers: a short clip beats no clip.
        let start = (self.frame_index - (start_ago as isize).max(0)).max(self.anchors[0].frame).max(self.inputs_start);
        let end = self.frame_index - (end_ago as isize).max(0);
        if end <= start {
            return None;
        }
        let pick = self.anchors.iter().rposition(|a| a.frame <= start).unwrap_or(0);
        let anchor = unzip(&self.anchors[pick].packed)?;
        self.live_stash = m.state_payload();
        if self.live_stash.is_empty() || m.apply_state_payload(&anchor).is_err() {
            self.live_stash = Vec::new();
            return None;
        }
        self.cursor = self.anchors[pick].frame;
        self.end = end;
        self.replaying = true;
        if let Some(p) = m.printer() {
            p.muted = true;
        }
        Some(start)
    }

    fn replay_frame(&mut self, m: &mut Solo) {
        if let Some(mask) = self.input_at(self.cursor) {
            m.set_buttons(mask);
        }
        m.step_frame();
        self.cursor += 1;
    }

    /// Re-emulates up to `start` (from `begin`); its sound is the caller's to drop.
    pub fn preroll(&mut self, m: &mut Solo, start: isize) {
        while self.cursor < start {
            self.replay_frame(m);
        }
    }

    /// Frames the replay has left to run.
    pub fn remaining(&self) -> i32 {
        (self.end - self.cursor) as i32
    }

    /// One replay frame with its logged input: the frames left, or -1 once
    /// done, the live state back.
    pub fn tick(&mut self, m: &mut Solo) -> i32 {
        if !self.replaying {
            return -1;
        }
        if self.cursor >= self.end {
            self.finish(m);
            return -1;
        }
        self.replay_frame(m);
        self.remaining()
    }

    /// The live state back, the printer listening, the player's buttons held.
    pub fn finish(&mut self, m: &mut Solo) {
        if !self.replaying {
            return;
        }
        let stash = core::mem::take(&mut self.live_stash);
        // made one call ago from this build: it applies
        let _ = m.apply_state_payload(&stash);
        self.replaying = false;
        if let Some(p) = m.printer() {
            p.muted = false;
        }
        m.set_buttons(self.buttons);
    }

    /// After a rewind push: which frame the ring's newest snapshot starts
    /// (after the step, so `frame_index` already names it).
    pub fn note_snapshot(&mut self, newest_id: isize, oldest_id: isize) {
        if newest_id < 0 || self.snapshot_frames.last().is_some_and(|s| s.0 == newest_id) {
            return;
        }
        self.snapshot_frames.push((newest_id, self.frame_index));
        // An entry kept a little longer is never read: lookups stop at the ID asked for.
        let drop = self.snapshot_frames.iter().take_while(|s| s.0 < oldest_id).count();
        if drop > 64 {
            self.snapshot_frames.drain(..drop);
        }
    }

    /// The buttons held on `frame`, when the log still has it.
    pub fn input_at(&self, frame: isize) -> Option<u16> {
        usize::try_from(frame - self.inputs_start).ok().and_then(|i| self.inputs.get(i)).copied()
    }

    /// The newest rewind snapshot whose frame is known.
    pub fn latest_snapshot(&self) -> Option<isize> {
        self.snapshot_frames.last().map(|s| s.0)
    }

    /// The rewind ring was emptied or replaced.
    pub fn forget_snapshots(&mut self) {
        self.snapshot_frames.truncate(0);
    }

    /// The frame rewind snapshot `id` starts, -1 when not recorded.
    pub fn snapshot_frame(&self, id: isize) -> isize {
        for &(i, f) in self.snapshot_frames.iter().rev() {
            if i == id {
                return f;
            }
            if i < id {
                break;
            }
        }
        -1
    }

    /// The live core now starts `frame`: what the ring holds from there on
    /// did not happen.
    pub fn cut(&mut self, frame: isize) {
        while self.anchors.last().is_some_and(|a| a.frame >= frame) {
            let a = self.anchors.pop().unwrap();
            self.anchor_bytes -= a.packed.len() as isize;
        }
        let keep = (frame - self.inputs_start).clamp(0, self.inputs.len() as isize);
        self.inputs.truncate(keep as usize);
        if self.inputs.is_empty() {
            self.inputs_start = frame;
        }
        self.frame_index = frame;
        while self.snapshot_frames.last().is_some_and(|s| s.1 > frame) {
            self.snapshot_frames.pop();
        }
    }

    /// The live core went back to rewind snapshot `id`: the ring cut there,
    /// or emptied when it does not know the moment. True when cut.
    pub fn went_back_to(&mut self, id: isize) -> bool {
        let frame = self.snapshot_frame(id);
        if frame >= 0 {
            self.cut(frame);
            true
        } else {
            let buttons = self.buttons;
            self.reset();
            self.buttons = buttons;
            false
        }
    }
}

impl Solo<'_> {
    /// Every button as `mask` has it (bit = Input ordinal).
    pub fn set_buttons(&mut self, mask: u16) {
        for i in 0..Input::COUNT {
            self.handle_input(Input::from_ord(i as isize).unwrap(), (mask & (1u16 << i)) != 0);
        }
    }
}
