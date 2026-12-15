//! Port of `src/dingbat/common/scheduler.nim`.
//!
//! The machine implements `SchedHost`; the calls that dispatch events
//! (`sched_tick`, `sched_call_current`, `sched_fast_forward*`) are its
//! provided methods.

use super::serialize::{Reader, StateError, Writer, check_range, state_error};

#[cfg(target_arch = "wasm32")]
pub type CycleCount = u32;
#[cfg(not(target_arch = "wasm32"))]
pub type CycleCount = u64;

// Far above the ~15 events ever pending at once. Also a save-state acceptance
// floor: load_from refuses a state with more pending events, so lowering it
// rejects existing files.
//
// `pad` (save_to/load_from): this is the only variable-length section in
// either core's payload and it precedes the big fixed-size arrays, so one event
// coming or going shifts everything behind it and the rewind ring's XOR delta
// then compares misaligned memory. Padding to MAX_EVENTS fixes the length; on
// for in-process payloads only (rewind, rollback), off for anything reaching a
// file.
pub const MAX_EVENTS: usize = 64;

// Acceptance floors for a pending event's distance from "now" in a state file
// (lowering either rejects existing states). HORIZON: the furthest real
// booking is a GBA timer at prescaler 1024 over a full 16-bit period (~67M
// cycles); 1<<28 is four times that and 1/16 of the wasm u32 CycleCount.
// OVERDUE: call_current drains lazily, so an event may sit at most a frame in
// the past.
pub const MAX_EVENT_HORIZON: CycleCount = 1 << 28;
pub const MAX_EVENT_OVERDUE: CycleCount = 1 << 24;

nim_enum! {
    /// Ordinals are save-state format: append, never insert.
    pub enum EventType {
        ApuFrameSeq, ApuSample,
        ApuChannel1, ApuChannel2, ApuChannel3, ApuChannel4,
        HandleInput,
        Ime, RtcSecond, // RtcSecond also drives the GBA RTC's per-minute IRQ poll
        Saves, Interrupts,
        PpuStartLine, PpuStartHBlank, PpuSetHBlankFlag, PpuEndHBlank,
        Timer0, Timer1, Timer2, Timer3,
        Serial, Dma,
        CameraDone,  // Game Boy Camera capture countdown
        GbLycEdge,   // a CGB LYC write's owed STAT edge (CGB_LYC_EDGE_DEFER)
        HdmaRequest, // off the DISPSTAT H-blank flag (HBLANK_DMA_REQUEST_DELAY)
        VdmaRequest, // off the V-blank flag (VBLANK_DMA_REQUEST_DELAY)
        // End of the instruction after a GBA LDM^ (ldm_user_glitch). Never in
        // a state file: a save settles it first.
        LdmGlitch,
        FifoARequest, FifoBRequest, // off the timer overflow (FIFO_DMA_REQUEST_DELAY)
        // Once per instruction while the GBA CPU is in an undefined mode: r13
        // and r14 read 0 there and a write to them is lost (undef_mode_tick).
        UndefMode,
        IrqWindowOpen, IrqWindowClose, // IRQ_LAST_WAITS
        FifoWindow,                    // FIFO_DMA_WINDOW
        KeypadIrq,                     // KEYPAD_IRQ_HOLD: KEYCNT has held long enough
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Event {
    pub cycles: CycleCount,
    pub kind: EventType,
}

#[derive(Clone)]
pub struct Scheduler {
    // Sorted descending by target cycle (soonest last)
    pub evbuf: [Event; MAX_EVENTS],
    pub nevents: usize,
    pub cycles: CycleCount,
    pub next_event: CycleCount,
    pub current_speed: u8,
    pub dispatching: bool,
    pub pump_requested: bool,
    /// Of the quota sched_tick_slow was advancing, what is left after the
    /// event being dispatched: 0 = due exactly at its end (for a CPU's closing
    /// tick, the instruction boundary). Meaningful only inside a dispatch.
    pub tick_left: CycleCount,
}

/// The machine a scheduler belongs to: where the Nim closures went.
pub trait SchedHost {
    fn sched(&mut self) -> &mut Scheduler;
    /// Nim: `s.dispatch(kind)`.
    fn sched_dispatch(&mut self, kind: EventType);
    /// Nim: `s.pump()`. Only called after a handler set `pump_requested`.
    fn sched_pump(&mut self) {}

    fn sched_call_current(&mut self) {
        loop {
            let s = self.sched();
            if s.nevents == 0 {
                break;
            }
            let ev = s.evbuf[s.nevents - 1];
            if s.cycles < ev.cycles {
                s.next_event = ev.cycles;
                return;
            }
            s.nevents -= 1;
            s.dispatching = true;
            self.sched_dispatch(ev.kind);
            let s = self.sched();
            s.dispatching = false;
            if s.pump_requested {
                s.pump_requested = false;
                self.sched_pump();
            }
        }
        self.sched().next_event = CycleCount::MAX;
    }

    /// Jumps to each due event's timestamp so handlers observe the exact cycle
    /// they were scheduled for. Quota-based rather than an absolute target: a
    /// dispatch can re-entrantly advance the clock (a GBA DMA burst pumped from
    /// a handler), and the rest of the quota must apply after that.
    #[inline(never)]
    fn sched_tick_slow(&mut self, cycles: CycleCount) {
        let mut remaining = cycles;
        loop {
            let s = self.sched();
            if !(s.cycles + remaining >= s.next_event) {
                break;
            }
            remaining -= s.next_event - s.cycles;
            s.cycles = s.next_event;
            s.tick_left = remaining;
            self.sched_call_current();
        }
        self.sched().cycles += remaining;
    }

    #[inline]
    fn sched_tick(&mut self, cycles: isize) {
        let n = cycles as CycleCount;
        let s = self.sched();
        if s.cycles + n < s.next_event {
            s.cycles += n;
        } else {
            self.sched_tick_slow(n);
        }
    }

    fn sched_fast_forward(&mut self) {
        let s = self.sched();
        s.cycles = s.next_event;
        self.sched_call_current();
    }
}

impl Scheduler {
    pub fn new() -> Self {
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
}

impl Default for Scheduler {
    fn default() -> Self {
        Scheduler::new()
    }
}

impl Scheduler {
    /// CGB speed shift (0 normal, 1 double). schedule_gb scales every
    /// real-time delay by it; deadlines kept outside evbuf (the GB APU
    /// channels) must too, and be rescaled with the events on a speed switch.
    #[inline]
    pub fn speed(&self) -> u8 {
        self.current_speed
    }

    /// Pending events in internal order, soonest last.
    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        self.evbuf[..self.nevents].iter().copied()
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
        // Only a corrupt state fills the buffer (an event chain loaded twice
        // doubles every line): drop the event rather than write past evbuf.
        if self.nevents >= MAX_EVENTS {
            return;
        }
        let target = self.cycles + cycles as CycleCount;
        // Ties keep the newest event at the higher index so it pops first
        let mut i = self.nevents;
        while i > 0 && self.evbuf[i - 1].cycles < target {
            self.evbuf[i] = self.evbuf[i - 1];
            i -= 1;
        }
        self.evbuf[i] = Event { cycles: target, kind };
        self.nevents += 1;
        self.next_event = self.evbuf[self.nevents - 1].cycles;
    }

    pub fn schedule_gb(&mut self, cycles: isize, kind: EventType) {
        let mut c = cycles;
        // Ime and GbLycEdge count M-cycles (4 CPU cycles at either speed), so
        // they are not scaled; set_speed exempts the same two.
        if kind != EventType::Ime && kind != EventType::GbLycEdge {
            c <<= self.current_speed;
        }
        self.schedule(c, kind);
    }

    pub fn clear(&mut self, kind: EventType) {
        let mut j = 0usize;
        for i in 0..self.nevents {
            if self.evbuf[i].kind != kind {
                if j != i {
                    self.evbuf[j] = self.evbuf[i];
                }
                j += 1;
            }
        }
        self.nevents = j;
        self.next_event = if j > 0 { self.evbuf[j - 1].cycles } else { CycleCount::MAX };
    }

    fn resort(&mut self) {
        // insertion sort, descending by cycle, stable so ties keep their order
        for i in 1..self.nevents {
            let e = self.evbuf[i];
            let mut j = i;
            while j > 0 && self.evbuf[j - 1].cycles < e.cycles {
                self.evbuf[j] = self.evbuf[j - 1];
                j -= 1;
            }
            self.evbuf[j] = e;
        }
        self.next_event = self.evbuf[self.nevents - 1].cycles;
    }

    /// Pushes every pending `kind` due later than `after` back by `by` (GBA: an
    /// interrupt still in the CPU's synchroniser while a DMA holds the bus).
    pub fn delay_pending(&mut self, kind: EventType, after: CycleCount, by: CycleCount) -> bool {
        let mut moved = false;
        for i in 0..self.nevents {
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
        for i in 0..self.nevents {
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
        for i in 0..self.nevents {
            if self.evbuf[i].kind == kind && self.evbuf[i].cycles < result {
                result = self.evbuf[i].cycles;
            }
        }
        result
    }

    pub fn has_event(&self, kind: EventType) -> bool {
        for i in 0..self.nevents {
            if self.evbuf[i].kind == kind {
                return true;
            }
        }
        false
    }

    /// Every pending event, soonest first.
    pub fn pending(&self) -> impl Iterator<Item = Event> + '_ {
        self.evbuf[..self.nevents].iter().rev().copied()
    }

    /// Subtracts the current cycle count, rounded down to keep the low
    /// keep_phase_mask bits (GBA timers derive prescaler phase from it), from
    /// every event and returns the base. The GB APU keeps deadlines outside
    /// this array: callers hand the base to gb_rebase/apu_rebase.
    pub fn rebase(&mut self, keep_phase_mask: CycleCount) -> CycleCount {
        let base = self.cycles & !keep_phase_mask;
        for i in 0..self.nevents {
            self.evbuf[i].cycles -= base;
        }
        self.next_event = if self.nevents > 0 { self.evbuf[self.nevents - 1].cycles } else { CycleCount::MAX };
        self.cycles -= base;
        base
    }

    pub fn save_to(&self, w: &mut Writer, pad: bool) {
        w.write_u64(self.cycles as u64);
        w.write_u8(self.current_speed);
        w.write_u8(self.nevents as u8);
        for i in 0..self.nevents {
            w.write_u8(self.evbuf[i].kind.ord() as u8);
            w.write_u64(self.evbuf[i].cycles as u64);
        }
        if pad {
            for _ in self.nevents..MAX_EVENTS {
                w.write_u8(0);
                w.write_u64(0);
            }
        }
    }

    pub fn load_from(&mut self, r: &mut Reader, pad: bool) -> Result<(), StateError> {
        let cycles = r.read_u64()?;
        let speed = r.read_u8()?;
        let n = r.read_u8()? as usize;
        self.tick_left = 0;
        if n > MAX_EVENTS {
            return Err(state_error("too many scheduler events in state"));
        }
        self.cycles = cycles as CycleCount;
        // A shift amount: unvalidated, a large value collapses every delay to
        // nothing and the emulator livelocks.
        check_range(speed as isize, 0, 1, "scheduler.current_speed")?;
        self.current_speed = speed;
        self.nevents = n;
        for i in 0..n {
            let kind = r.read_u8()?;
            let Some(k) = EventType::from_ord(kind as isize) else {
                return Err(state_error("unknown scheduler event kind in state"));
            };
            let target = r.read_u64()? as CycleCount;
            // A distance from `cycles`, so one guard covers a wild cycle counter
            // and a wild deadline; unsigned wrap gives both distances, also for
            // the wasm u32 CycleCount.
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
            for _ in n..MAX_EVENTS {
                let _ = r.read_u8()?;
                let _ = r.read_u64()?;
            }
        }
        self.next_event = if n > 0 { self.evbuf[n - 1].cycles } else { CycleCount::MAX };
        Ok(())
    }

    /// Real-time events are stored in CPU cycles, which run twice as fast in
    /// double speed: entering doubles the remaining delay, leaving halves it.
    /// The GB APU's channel deadlines live outside evbuf; stop_instr rescales
    /// them around this call.
    pub fn set_speed(&mut self, speed: u8) {
        let old = self.current_speed;
        if speed == old {
            return;
        }
        self.current_speed = speed;
        for i in 0..self.nevents {
            if self.evbuf[i].kind != EventType::Ime && self.evbuf[i].kind != EventType::GbLycEdge {
                let remaining = self.evbuf[i].cycles - self.cycles;
                let rescaled = if speed > old { remaining << (speed - old) } else { remaining >> (old - speed) };
                self.evbuf[i].cycles = self.cycles + rescaled;
            }
        }
        self.next_event = if self.nevents > 0 { self.evbuf[self.nevents - 1].cycles } else { CycleCount::MAX };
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
            if kind == EventType::Timer0 {
                self.s.schedule(10, EventType::Timer0);
            }
        }
    }

    #[test]
    fn dispatch_order_and_round_trip() {
        let mut m = M { s: Scheduler::new(), log: vec![] };
        m.s.schedule(10, EventType::Timer0);
        m.s.schedule(5, EventType::Serial);
        m.s.schedule(5, EventType::Dma);
        m.sched_tick(4);
        assert!(m.log.is_empty());
        m.sched_tick(30);
        // ties: the newest pops first
        assert_eq!(
            m.log,
            vec![
                (EventType::Dma, 5),
                (EventType::Serial, 5),
                (EventType::Timer0, 10),
                (EventType::Timer0, 20),
                (EventType::Timer0, 30)
            ]
        );
        assert_eq!(m.s.cycles, 34);
        let mut w = Writer::default();
        m.s.save_to(&mut w, true);
        let mut s2 = Scheduler::new();
        s2.load_from(&mut Reader::new(w.buf.clone()), true).unwrap();
        let mut w2 = Writer::default();
        s2.save_to(&mut w2, true);
        assert_eq!(w.buf, w2.buf);
    }
}
