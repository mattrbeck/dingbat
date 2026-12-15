//! Port of src/dingbat/nds/sched.nim.
//!
//! One timeline in master cycles: the ARM9 clock (67.027964 MHz), twice the
//! 33.513982 MHz system/bus clock the ARM7, timers, DMA and display run from.
//! Not common/scheduler.rs (docs/nds/spec.md, "Reuse decisions"). The save
//! state stores the pending events in queue order with their absolute times;
//! NdsEvent's members are part of its layout hash, so adding one makes older
//! states fail to load rather than be misread.

use crate::nds::*;

pub const MASTER_HZ: i64 = 67_027_964;
pub const DOT_CYCLES: i64 = 12;
pub const LINE_DOTS: i64 = 355;
pub const LINE_CYCLES: i64 = DOT_CYCLES * LINE_DOTS;
pub const HBLANK_CYCLES: i64 = 3212; // the H-blank flag rises 1606 bus cycles into a line
pub const LINES: usize = 263;
pub const VISIBLE_LINES: usize = 192;
pub const FRAME_CYCLES: i64 = LINE_CYCLES * LINES as i64; // 1_120_380 -> 59.8261 Hz

impl NdsScheduler {
    pub fn new() -> Self {
        NdsScheduler { next: i64::MAX, ..Default::default() }
    }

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

impl NdsScheduler {
    /// Sets `kind` to fire at `at` (moving it if already pending).
    pub fn schedule(&mut self, at: i64, kind: NdsEvent) {
        if let Some(e) = self.events.iter_mut().find(|e| e.kind == kind) {
            let was_next = e.at == self.next;
            e.at = at;
            if at < self.next {
                self.next = at;
            } else if was_next {
                self.refresh();
            }
            return;
        }
        self.events.push(Pending { at, kind });
        if at < self.next {
            self.next = at;
        }
    }

    pub fn cancel(&mut self, kind: NdsEvent) {
        if let Some(i) = self.events.iter().position(|e| e.kind == kind) {
            self.events.swap_remove(i); // the last event fills the hole, as Nim's `del`
            self.refresh();
        }
    }

    pub fn is_scheduled(&self, kind: NdsEvent) -> bool {
        self.events.iter().any(|e| e.kind == kind)
    }

    #[inline]
    pub fn next_at(&self) -> i64 {
        self.next
    }

    /// The earliest event due by `now` (the first pending of equals), taken
    /// off the queue.
    pub fn take_due(&mut self) -> Option<(NdsEvent, i64)> {
        if self.next > self.now {
            return None;
        }
        let mut best: Option<usize> = None;
        for (i, e) in self.events.iter().enumerate() {
            if e.at <= self.now && best.is_none_or(|b| e.at < self.events[b].at) {
                best = Some(i);
            }
        }
        let e = self.events.swap_remove(best?); // as Nim's `del`
        self.refresh();
        Some((e.kind, e.at))
    }
}
