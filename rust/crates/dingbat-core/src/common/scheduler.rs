//! Port of `src/dingbat/common/scheduler.nim`.
//!
//! PORT: the Nim scheduler holds `dispatch` and `pump` closures that capture
//! the machine. Here the procs that dispatch (`tick`, `call_current`,
//! `fast_forward*`) are free functions over a `SchedHost`, which the machine
//! implements.

use super::serialize::{Reader, StateError, Writer, check_range, state_error};

#[cfg(target_arch = "wasm32")]
pub type CycleCount = u32;
#[cfg(not(target_arch = "wasm32"))]
pub type CycleCount = u64;

pub const MAX_EVENTS: usize = 64;

pub const MAX_EVENT_HORIZON: CycleCount = 1 << 28;
pub const MAX_EVENT_OVERDUE: CycleCount = 1 << 24;

nim_enum! {
    /// Ordinals are save-state format: append, never insert.
    pub enum EventType {
        etAPUFrameSeq, etAPUSample,
        etAPUChannel1, etAPUChannel2, etAPUChannel3, etAPUChannel4,
        etHandleInput,
        etIME, etRtcSecond,
        etSaves, etInterrupts,
        etPPUStartLine, etPPUStartHBlank, etPPUSetHBlankFlag, etPPUEndHBlank,
        etTimer0, etTimer1, etTimer2, etTimer3,
        etSerial, etDMA,
        etCameraDone,
        etGbLycEdge,
        etHDMARequest,
        etVDMARequest,
        etLdmGlitch,
        etFifoARequest, etFifoBRequest,
        etUndefMode,
        etIrqWindowOpen, etIrqWindowClose,
        etFifoWindow,
        etKeypadIrq,
    }
}
pub use EventType::*;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Event {
    pub cycles: CycleCount,
    pub kind: EventType,
}

#[derive(Clone)]
pub struct Scheduler {
    // Sorted descending by target cycle (soonest last)
    pub evbuf: [Event; MAX_EVENTS],
    pub nevents: isize,
    pub cycles: CycleCount,
    pub next_event: CycleCount,
    pub current_speed: u8,
    pub dispatching: bool,
    pub pump_requested: bool,
    pub tick_left: CycleCount,
}

/// The machine a scheduler belongs to: where the Nim closures went.
pub trait SchedHost {
    fn sched(&mut self) -> &mut Scheduler;
    /// Nim: `s.dispatch(kind)`.
    fn sched_dispatch(&mut self, kind: EventType);
    /// Nim: `s.pump()`. Only called after a handler set `pump_requested`.
    fn sched_pump(&mut self) {}
}

pub fn new_scheduler() -> Scheduler {
    Scheduler {
        evbuf: [Event::default(); MAX_EVENTS],
        nevents: 0,
        cycles: 0,
        next_event: CycleCount::MAX,
        current_speed: 0,
        dispatching: false,
        pump_requested: false,
        tick_left: 0,
    }
}

impl Default for Scheduler {
    fn default() -> Self {
        new_scheduler()
    }
}

impl Scheduler {
    #[inline]
    pub fn speed(&self) -> u8 {
        self.current_speed
    }

    /// Pending events in internal order, soonest last.
    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        self.evbuf[..self.nevents as usize].iter().copied()
    }

    #[inline]
    pub fn cycles_until(&self, ev: Event) -> isize {
        if ev.cycles <= self.cycles {
            0
        } else {
            core::cmp::min(ev.cycles - self.cycles, i32::MAX as CycleCount) as isize
        }
    }

    pub fn schedule(&mut self, cycles: isize, kind: EventType) {
        if self.nevents >= MAX_EVENTS as isize {
            return;
        }
        let target = self.cycles + cycles as CycleCount;
        // Ties keep the newest event at the higher index so it pops first
        let mut i = self.nevents as usize;
        while i > 0 && self.evbuf[i - 1].cycles < target {
            self.evbuf[i] = self.evbuf[i - 1];
            i -= 1;
        }
        self.evbuf[i] = Event { cycles: target, kind };
        self.nevents += 1;
        self.next_event = self.evbuf[self.nevents as usize - 1].cycles;
    }

    pub fn schedule_gb(&mut self, cycles: isize, kind: EventType) {
        let mut c = cycles;
        if kind != etIME && kind != etGbLycEdge {
            c = c << self.current_speed;
        }
        self.schedule(c, kind);
    }

    pub fn clear(&mut self, kind: EventType) {
        let mut j = 0usize;
        for i in 0..self.nevents as usize {
            if self.evbuf[i].kind != kind {
                if j != i {
                    self.evbuf[j] = self.evbuf[i];
                }
                j += 1;
            }
        }
        self.nevents = j as isize;
        self.next_event = if j > 0 { self.evbuf[j - 1].cycles } else { CycleCount::MAX };
    }

    fn resort(&mut self) {
        // insertion sort, descending by cycle, stable so ties keep their order
        for i in 1..self.nevents as usize {
            let e = self.evbuf[i];
            let mut j = i;
            while j > 0 && self.evbuf[j - 1].cycles < e.cycles {
                self.evbuf[j] = self.evbuf[j - 1];
                j -= 1;
            }
            self.evbuf[j] = e;
        }
        self.next_event = self.evbuf[self.nevents as usize - 1].cycles;
    }

    pub fn delay_pending(&mut self, kind: EventType, after: CycleCount, by: CycleCount) -> bool {
        let mut moved = false;
        for i in 0..self.nevents as usize {
            if self.evbuf[i].kind == kind && self.evbuf[i].cycles > after {
                self.evbuf[i].cycles += by;
                moved = true;
            }
        }
        if moved {
            self.resort();
        }
        moved
    }

    pub fn advance_pending(&mut self, kind: EventType, after: CycleCount, by: CycleCount) {
        let mut moved = false;
        for i in 0..self.nevents as usize {
            if self.evbuf[i].kind == kind && self.evbuf[i].cycles > after {
                self.evbuf[i].cycles = core::cmp::max(after + 1, self.evbuf[i].cycles - by);
                moved = true;
            }
        }
        if moved {
            self.resort();
        }
    }

    pub fn pending_at(&self, kind: EventType) -> CycleCount {
        let mut result = CycleCount::MAX;
        for i in 0..self.nevents as usize {
            if self.evbuf[i].kind == kind && self.evbuf[i].cycles < result {
                result = self.evbuf[i].cycles;
            }
        }
        result
    }

    pub fn has_event(&self, kind: EventType) -> bool {
        for i in 0..self.nevents as usize {
            if self.evbuf[i].kind == kind {
                return true;
            }
        }
        false
    }

    /// Every pending event, soonest first.
    pub fn pending(&self) -> impl Iterator<Item = Event> + '_ {
        self.evbuf[..self.nevents as usize].iter().rev().copied()
    }

    /// The kinds of the pending events due before `t`, soonest first.
    pub fn due_before(&self, t: CycleCount) -> impl Iterator<Item = EventType> + '_ {
        self.evbuf[..self.nevents as usize]
            .iter()
            .rev()
            .take_while(move |e| e.cycles < t)
            .map(|e| e.kind)
    }

    pub fn rebase(&mut self, keep_phase_mask: CycleCount) -> CycleCount {
        let base = self.cycles & !keep_phase_mask;
        for i in 0..self.nevents as usize {
            self.evbuf[i].cycles -= base;
        }
        self.next_event = if self.nevents > 0 {
            self.evbuf[self.nevents as usize - 1].cycles
        } else {
            CycleCount::MAX
        };
        self.cycles -= base;
        base
    }

    pub fn save_to(&self, w: &mut Writer, pad: bool) {
        w.write_u64(self.cycles as u64);
        w.write_u8(self.current_speed);
        w.write_u8(self.nevents as u8);
        for i in 0..self.nevents as usize {
            w.write_u8(self.evbuf[i].kind.ord() as u8);
            w.write_u64(self.evbuf[i].cycles as u64);
        }
        if pad {
            for _ in self.nevents as usize..MAX_EVENTS {
                w.write_u8(0);
                w.write_u64(0);
            }
        }
    }

    pub fn load_from(&mut self, r: &mut Reader, pad: bool) -> Result<(), StateError> {
        let cycles = r.read_u64()?;
        let speed = r.read_u8()?;
        let n = r.read_u8()? as isize;
        self.tick_left = 0;
        if n > MAX_EVENTS as isize {
            return Err(state_error("too many scheduler events in state"));
        }
        self.cycles = cycles as CycleCount;
        check_range(speed as isize, 0, 1, "scheduler.current_speed")?;
        self.current_speed = speed;
        self.nevents = n;
        for i in 0..n as usize {
            let kind = r.read_u8()?;
            let Some(k) = EventType::from_ord(kind as isize) else {
                return Err(state_error("unknown scheduler event kind in state"));
            };
            let target = r.read_u64()? as CycleCount;
            let ahead = target - self.cycles;
            let behind = self.cycles - target;
            if ahead > MAX_EVENT_HORIZON && behind > MAX_EVENT_OVERDUE {
                return Err(state_error(&format!(
                    "scheduler event {k:?} is due an implausible distance from the current cycle"
                )));
            }
            self.evbuf[i] = Event { cycles: target, kind: k };
        }
        if pad {
            for _ in n as usize..MAX_EVENTS {
                let _ = r.read_u8()?;
                let _ = r.read_u64()?;
            }
        }
        self.next_event =
            if n > 0 { self.evbuf[n as usize - 1].cycles } else { CycleCount::MAX };
        Ok(())
    }

    pub fn set_speed(&mut self, speed: u8) {
        let old = self.current_speed;
        if speed == old {
            return;
        }
        self.current_speed = speed;
        for i in 0..self.nevents as usize {
            if self.evbuf[i].kind != etIME && self.evbuf[i].kind != etGbLycEdge {
                let remaining = self.evbuf[i].cycles - self.cycles;
                let rescaled = if speed > old {
                    remaining << (speed - old)
                } else {
                    remaining >> (old - speed)
                };
                self.evbuf[i].cycles = self.cycles + rescaled;
            }
        }
        self.next_event = if self.nevents > 0 {
            self.evbuf[self.nevents as usize - 1].cycles
        } else {
            CycleCount::MAX
        };
    }
}

pub fn sched_call_current<H: SchedHost>(h: &mut H) {
    loop {
        let s = h.sched();
        if s.nevents <= 0 {
            break;
        }
        let ev = s.evbuf[s.nevents as usize - 1];
        if s.cycles < ev.cycles {
            s.next_event = ev.cycles;
            return;
        }
        s.nevents -= 1;
        s.dispatching = true;
        h.sched_dispatch(ev.kind);
        let s = h.sched();
        s.dispatching = false;
        if s.pump_requested {
            s.pump_requested = false;
            h.sched_pump();
        }
    }
    h.sched().next_event = CycleCount::MAX;
}

#[inline(never)]
pub fn sched_tick_slow<H: SchedHost>(h: &mut H, cycles: CycleCount) {
    let mut remaining = cycles;
    loop {
        let s = h.sched();
        if !(s.cycles + remaining >= s.next_event) {
            break;
        }
        remaining -= s.next_event - s.cycles;
        s.cycles = s.next_event;
        s.tick_left = remaining;
        sched_call_current(h);
    }
    h.sched().cycles += remaining;
}

#[inline]
pub fn sched_tick<H: SchedHost>(h: &mut H, cycles: isize) {
    let n = cycles as CycleCount;
    let s = h.sched();
    if s.cycles + n < s.next_event {
        s.cycles += n;
    } else {
        sched_tick_slow(h, n);
    }
}

pub fn sched_fast_forward<H: SchedHost>(h: &mut H) {
    let s = h.sched();
    s.cycles = s.next_event;
    sched_call_current(h);
}

pub fn sched_fast_forward_bounded<H: SchedHost>(h: &mut H, bound: CycleCount) {
    let s = h.sched();
    if bound < s.next_event {
        s.cycles = bound;
    } else {
        s.cycles = s.next_event;
        sched_call_current(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct M {
        s: Scheduler,
        log: Vec<(EventType, CycleCount)>,
    }
    impl SchedHost for M {
        fn sched(&mut self) -> &mut Scheduler {
            &mut self.s
        }
        fn sched_dispatch(&mut self, kind: EventType) {
            let c = self.s.cycles;
            self.log.push((kind, c));
            if kind == etTimer0 {
                self.s.schedule(10, etTimer0);
            }
        }
    }

    #[test]
    fn dispatch_order_and_round_trip() {
        let mut m = M { s: new_scheduler(), log: vec![] };
        m.s.schedule(10, etTimer0);
        m.s.schedule(5, etSerial);
        m.s.schedule(5, etDMA);
        sched_tick(&mut m, 4);
        assert!(m.log.is_empty());
        sched_tick(&mut m, 30);
        // ties: the newest pops first
        assert_eq!(m.log, vec![(etDMA, 5), (etSerial, 5), (etTimer0, 10), (etTimer0, 20), (etTimer0, 30)]);
        assert_eq!(m.s.cycles, 34);
        let mut w = Writer::default();
        m.s.save_to(&mut w, true);
        let mut s2 = new_scheduler();
        s2.load_from(&mut Reader::new(w.buf.clone()), true).unwrap();
        let mut w2 = Writer::default();
        s2.save_to(&mut w2, true);
        assert_eq!(w.buf, w2.buf);
    }
}
