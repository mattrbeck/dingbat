//! Going back: hold-to-rewind, the rewind scrubber (looks at earlier moments,
//! a commit to one) and state loads, the same for every front end. A jump
//! to another moment puts the machine's host-side company in step with it:
//! the GB printer starts its protocol over, the clip ring forgets what came
//! after, the DS lid stays where the player has it.

use crate::common::clip::ClipRing;
use crate::common::rewind::Rewind;
use crate::common::serialize::pack_state;
#[cfg(not(feature = "skip_nds"))]
use crate::nds::Nds;
use crate::solo::Solo;

/// What going back does to a machine.
pub trait Machine {
    fn payload(&mut self) -> Vec<u8>;
    /// A look at `payload` and straight back after (DS: save chips' dirty
    /// flags left as they were).
    fn look(&mut self, payload: &[u8]) -> bool;
    /// `payload` as the machine's new now.
    fn jump(&mut self, payload: &[u8]) -> bool;
    /// A state file as the machine's new now; false leaves it untouched.
    fn load_state(&mut self, data: &[u8]) -> bool;
    fn state_bytes(&mut self, thumbnail: bool) -> Vec<u8>;
    /// What a battery file holds; empty with none.
    fn save_chip(&self) -> Vec<u8>;
}

impl Machine for Solo<'_> {
    fn payload(&mut self) -> Vec<u8> {
        self.state_payload()
    }
    fn look(&mut self, payload: &[u8]) -> bool {
        self.apply_state_payload(payload).is_ok()
    }
    fn jump(&mut self, payload: &[u8]) -> bool {
        self.jump_to(payload).is_ok()
    }
    fn load_state(&mut self, data: &[u8]) -> bool {
        Solo::load_state(self, data)
    }
    fn state_bytes(&mut self, thumbnail: bool) -> Vec<u8> {
        Solo::state_bytes(self, thumbnail)
    }
    fn save_chip(&self) -> Vec<u8> {
        Solo::save_chip(self)
    }
}

/// A DS and where the player has its lid: a snapshot or state carries the
/// lid it was taken with, and the machine is not to disagree with the app.
#[cfg(not(feature = "skip_nds"))]
pub struct DsMachine<'a> {
    pub nds: &'a mut Nds,
    pub lid_closed: bool,
}

#[cfg(not(feature = "skip_nds"))]
impl Nds {
    /// The lid where the player has it, after a jump: closed, no touch and
    /// no sound queued.
    pub fn lid_as_player_has_it(&mut self, closed: bool) {
        self.set_lid(closed);
        if closed {
            self.set_touch(0, 0, false);
        }
        self.spu.clear_samples();
    }
}

#[cfg(not(feature = "skip_nds"))]
impl Machine for DsMachine<'_> {
    fn payload(&mut self) -> Vec<u8> {
        self.nds.state_payload(false)
    }
    fn look(&mut self, payload: &[u8]) -> bool {
        self.nds.load_own_payload(payload, false)
    }
    fn jump(&mut self, payload: &[u8]) -> bool {
        let ok = self.nds.load_own_payload(payload, true);
        if ok {
            self.nds.lid_as_player_has_it(self.lid_closed);
        }
        ok
    }
    fn load_state(&mut self, data: &[u8]) -> bool {
        let ok = self.nds.load_state_bytes(data);
        if ok {
            self.nds.lid_as_player_has_it(self.lid_closed);
        }
        ok
    }
    fn state_bytes(&mut self, thumbnail: bool) -> Vec<u8> {
        self.nds.state_bytes(thumbnail)
    }
    fn save_chip(&self) -> Vec<u8> {
        self.nds.nds_save_chip()
    }
}

/// One step of hold-to-rewind: the newest snapshot as the machine's now. The
/// payload applied, None with the history used up.
pub fn rewind_pop(rw: &mut Rewind, m: &mut impl Machine, clip: Option<&mut ClipRing>) -> Option<Vec<u8>> {
    let id = rw.newest_id();
    let snap = rw.pop().ok().filter(|s| !s.is_empty())?;
    if !m.jump(&snap) {
        return None;
    }
    if let Some(c) = clip {
        c.went_back_to(id);
    }
    Some(snap)
}

/// A state file onto the machine: a new timeline, so the rewind ring empties
/// unless `keep_rewind`, and the clip ring starts over.
pub fn load_state(
    m: &mut impl Machine,
    data: &[u8],
    rw: Option<&mut Rewind>,
    keep_rewind: bool,
    clip: Option<&mut ClipRing>,
) -> bool {
    if !m.load_state(data) {
        return false;
    }
    if let Some(rw) = rw
        && !keep_rewind
    {
        rw.clear();
    }
    if let Some(c) = clip {
        let buttons = c.buttons;
        c.reset();
        c.buttons = buttons;
    }
    true
}

/// The rewind scrubber's strip: samples held by snapshot ID, so one stays
/// the same moment when older ones are evicted.
#[derive(Default)]
pub struct Scrub {
    pub ids: Vec<isize>,
    pub thumbs: Vec<u8>,
    pub thumb_w: isize,
    pub thumb_h: isize,
}

/// What a commit did: the payload now on the machine, and whether the clip
/// ring was cut at its moment (false: emptied, the moment unknown to it).
pub struct Committed {
    pub payload: Vec<u8>,
    pub clip_cut: bool,
}

impl Scrub {
    /// Up to `max_samples` thumbnails spread evenly across history, newest
    /// first. The count.
    pub fn generate(&mut self, rw: Option<&Rewind>, max_samples: i32) -> i32 {
        self.thumbs = Vec::new();
        self.ids = Vec::new();
        let Some(rw) = rw else { return 0 };
        let count = rw.thumb_count();
        if count == 0 {
            return 0;
        }
        let n = (max_samples as isize).clamp(1, count);
        for s in 0..n {
            let i = if n == 1 { 0 } else { s * (count - 1) / (n - 1) };
            let t = rw.thumb_at(i);
            if t.pixels.is_empty() {
                continue; // never a hole in the strip
            }
            self.thumb_w = t.w;
            self.thumb_h = t.h;
            self.thumbs.extend_from_slice(&t.pixels);
            self.ids.push(rw.thumb_id(i));
        }
        self.ids.len() as i32
    }

    /// The pictures go once the app has its images; the samples stay good.
    pub fn release(&mut self) {
        self.thumbs = Vec::new();
    }

    fn id(&self, sample: i32) -> Option<isize> {
        usize::try_from(sample).ok().and_then(|i| self.ids.get(i)).copied()
    }

    fn snapshot(&self, rw: Option<&Rewind>, sample: i32) -> Option<Vec<u8>> {
        rw?.snapshot_by_id(self.id(sample)?).ok().filter(|s| !s.is_empty())
    }

    /// Age in tenths of a second.
    pub fn tenths_ago(&self, rw: Option<&Rewind>, sample: i32) -> i32 {
        let (Some(rw), Some(id)) = (rw, self.id(sample)) else { return 0 };
        let index = rw.index_of_id(id);
        if index < 0 { 0 } else { (index * rw.snapshot_interval() * 10 / 60) as i32 }
    }

    /// The sample's whole .state image (packed, with its thumbnail), the live
    /// machine put back; empty when the sample is gone.
    pub fn state_image(&self, rw: Option<&Rewind>, m: &mut impl Machine, sample: i32) -> Vec<u8> {
        let Some(snap) = self.snapshot(rw, sample) else { return Vec::new() };
        let stash = m.payload();
        let result = if m.look(&snap) { pack_state(&m.state_bytes(true)) } else { Vec::new() };
        if !stash.is_empty() {
            m.look(&stash);
        }
        result
    }

    /// True when committing to `sample` would change the battery save.
    pub fn save_differs(&self, rw: Option<&Rewind>, m: &mut impl Machine, sample: i32) -> bool {
        let now = m.save_chip();
        if now.is_empty() {
            return false;
        }
        let Some(snap) = self.snapshot(rw, sample) else { return false };
        let stash = m.payload();
        if stash.is_empty() {
            return false;
        }
        let differs = m.look(&snap) && m.save_chip() != now;
        m.look(&stash);
        differs
    }

    /// The machine back at `sample`, every newer snapshot dropped.
    pub fn commit(
        &self,
        rw: &mut Rewind,
        m: &mut impl Machine,
        sample: i32,
        clip: Option<&mut ClipRing>,
    ) -> Option<Committed> {
        let id = self.id(sample)?;
        let snap = rw.rewind_to_id(id).ok().filter(|s| !s.is_empty())?;
        if !m.jump(&snap) {
            return None;
        }
        let clip_cut = clip.is_some_and(|c| c.went_back_to(id));
        Some(Committed { payload: snap, clip_cut })
    }
}

/// A GB or GBA rewind push, its thumbnail the frame, and the clip ring told
/// which frame the snapshot starts.
pub fn rewind_push(rw: &mut Rewind, m: &mut Solo, clip: &mut ClipRing) {
    if rw.maybe_push(m, &mut |m: &mut Solo| m.state_payload(), Some(&mut |m: &mut Solo| m.rewind_thumb())) {
        clip.note_snapshot(rw.newest_id(), rw.oldest_id_nowait());
    }
}
