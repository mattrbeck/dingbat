//! Port of src/dingbat/nds/sched.nim.

use crate::nds::*;

pub const MASTER_HZ: isize = 67_027_964;
pub const SYS_HZ: isize = MASTER_HZ / 2;
pub const DOT_CYCLES: isize = 12;
pub const LINE_DOTS: isize = 355;
pub const LINE_CYCLES: isize = DOT_CYCLES * LINE_DOTS;
pub const HBLANK_CYCLES: isize = 3212;
pub const LINES: isize = 263;
pub const VISIBLE_LINES: isize = 192;
pub const FRAME_CYCLES: isize = LINE_CYCLES * LINES;

pub fn new_nds_scheduler() -> NdsScheduler {
    NdsScheduler { next: i64::MAX, ..Default::default() }
}

impl NdsScheduler {
    #[inline]
    pub fn refresh(&mut self) {
        self.next = i64::MAX;
        for e in self.events.iter() {
            if e.at < self.next {
                self.next = e.at;
            }
        }
    }
}

pub fn schedule(s: &mut NdsScheduler, at: i64, kind: NdsEvent) {
    for i in 0..s.events.len() {
        if s.events[i].kind == kind {
            let was_next = s.events[i].at == s.next;
            s.events[i].at = at;
            if at < s.next {
                s.next = at;
            } else if was_next {
                s.refresh();
            }
            return;
        }
    }
    s.events.push(Pending { at: at, kind: kind });
    if at < s.next {
        s.next = at;
    }
}

pub fn cancel(s: &mut NdsScheduler, kind: NdsEvent) {
    for i in 0..s.events.len() {
        if s.events[i].kind == kind {
            s.events.swap_remove(i); // Nim `del`: the last element fills the hole
            s.refresh();
            return;
        }
    }
}

pub fn is_scheduled(s: &NdsScheduler, kind: NdsEvent) -> bool {
    for e in s.events.iter() {
        if e.kind == kind {
            return true;
        }
    }
    false
}

#[inline]
pub fn next_at(s: &NdsScheduler) -> i64 {
    s.next
}

pub fn pop_due(s: &mut NdsScheduler, kind: &mut NdsEvent, at: &mut i64) -> bool {
    if s.next > s.now {
        return false;
    }
    let mut best: isize = -1;
    for i in 0..s.events.len() {
        if s.events[i].at <= s.now && (best < 0 || s.events[i].at < s.events[best as usize].at) {
            best = i as isize;
        }
    }
    if best < 0 {
        return false;
    }
    *kind = s.events[best as usize].kind;
    *at = s.events[best as usize].at;
    s.events.swap_remove(best as usize); // Nim `del`
    s.refresh();
    true
}

// PORT: method forms of the procs above, so `sched.schedule(at, kind)` reads
// as Nim's `s.schedule(at, kind)`; each just calls the free fn.
impl NdsScheduler {
    #[inline]
    pub fn schedule(&mut self, at: i64, kind: NdsEvent) {
        schedule(self, at, kind)
    }
    #[inline]
    pub fn cancel(&mut self, kind: NdsEvent) {
        cancel(self, kind)
    }
    #[inline]
    pub fn is_scheduled(&self, kind: NdsEvent) -> bool {
        is_scheduled(self, kind)
    }
    #[inline]
    pub fn next_at(&self) -> i64 {
        next_at(self)
    }
    #[inline]
    pub fn pop_due(&mut self, kind: &mut NdsEvent, at: &mut i64) -> bool {
        pop_due(self, kind, at)
    }
}
