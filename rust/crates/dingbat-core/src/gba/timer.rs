//! Port of `src/dingbat/gba/timer.nim`.

use super::*;

pub const TIMER_PERIODS: [isize; 4] = [1, 64, 256, 1024];
pub const TIMER_EVENT_TYPES: [EventType; 4] =
    [EventType::Timer0, EventType::Timer1, EventType::Timer2, EventType::Timer3];
// Counting starts 2 cycles after the enable write.
pub const TIMER_START_DELAY: isize = 2;
// Cycles the count runs on after a stop (0: stops at the write).
knob!(TIMER_STOP_DELAY: isize = 1);
// Reads before the start cycle see the pre-enable count (false: the reload).
knob!(TIMER_OLD_COUNT: bool = true);
// Enabling over a count stopped at 0xFFFF overflows on the start cycle, and
// that is a whole overflow, not just its interrupt: a timer-driven sound FIFO
// takes a sample and may ask for a refill (a cascaded timer counts it too:
// assumed, unmeasured). AGB SP, payloads/fifospk.s: a FIFO run after one that
// froze TM0 at 0xFFFF reads two more refill bursts (60 cycles), the "spikes"
// in dbsuite fifodma's n = 14 and 24 cases. false: interrupt only.
knob!(TIMER_START_OVERFLOW: bool = true);

#[inline]
pub fn ticks_between(anchor: CycleCount, now: CycleCount, period: isize) -> u32 {
    (now / period as CycleCount - anchor / period as CycleCount) as u32
}

impl Gba {
    pub fn cycles_until_overflow(&self, n: usize) -> isize {
        let period = TIMER_PERIODS[self.timer.tmcnt[n].frequency() as usize];
        let anchor = self.timer.cycle_enabled[n];
        let target = period as CycleCount
            * (anchor / period as CycleCount + (0x10000 - self.timer.tm[n] as isize) as CycleCount);
        (target - self.scheduler.cycles) as isize
    }

    #[inline]
    pub fn effective_reload(&self, n: usize) -> u16 {
        // A reload written on the overflow cycle or the one before is not yet visible.
        if self.scheduler.cycles <= self.timer.tmd_write_cycle[n] + 1 {
            self.timer.tmd_prev[n]
        } else {
            self.timer.tmd[n]
        }
    }

    pub fn timer_overflow_event(&mut self, n: usize, scheduled: bool) {
        let at_start = TIMER_START_OVERFLOW && scheduled && self.scheduler.cycles == self.timer.cycle_enabled[n];
        if !at_start {
            self.timer.tm[n] = self.effective_reload(n);
            self.timer.cycle_enabled[n] = self.scheduler.cycles;
        }
        if n < 3 && self.timer.tmcnt[n + 1].cascade() && self.timer.tmcnt[n + 1].enable() {
            self.timer.tm[n + 1] += 1;
            if self.timer.tm[n + 1] == 0 {
                self.timer_overflow_event(n + 1, false);
            }
        }
        let fifo_next = n <= 1 && self.timer_overflow_apu(n);
        if self.timer.tmcnt[n].irq_enable() && !at_start {
            self.raise_synced(IRQ_TIMER_BIT_BASE + n, 0);
        }
        if !self.timer.tmcnt[n].cascade() {
            let c = self.cycles_until_overflow(n);
            self.scheduler.schedule(c, TIMER_EVENT_TYPES[n]);
            if self.timer.tmcnt[n].irq_enable() {
                let c = self.cycles_until_overflow(n);
                self.window_ahead(c);
            }
            if fifo_next {
                let c = self.cycles_until_overflow(n);
                self.fifo_window_book(c);
            } else if n <= 1 && (self.bus.sync_bits & 16) != 0 {
                self.fifo_window_stale();
            }
        }
    }

    pub fn new_timer(&self) -> Timer {
        let _ = self;
        let mut result = Timer::default();
        for i in 0..4usize {
            result.tmcnt[i] = TMCNT::default();
            result.tmd[i] = 0;
            result.tm[i] = 0;
            result.cycle_enabled[i] = 0;
        }
        result
    }

    pub fn get_current_tm(&mut self, n: usize) -> u16 {
        if self.timer.tmcnt[n].enable() && !self.timer.tmcnt[n].cascade() {
            self.bus.volatile_read = true; // counts without events
            self.bus.volatile_pc = self.cpu.r[15];
            self.bus.dyn_vol = true;
            // Includes un-ticked bus cycles: a DMA reads inside event dispatch,
            // where catch_up is suppressed, and each transfer must see the live
            // count (AGS aging cartridge DMA-captures consecutive timer values).
            let now = self.bus_now();
            // Before the start cycle the count is still the one the enable
            // found; on it, the reload. AGB SP, payloads/tmrdma.s: a DMA reading
            // a cycle after another DMA's enable gets the old count; pinned by
            // alyosha timer/timer_reset.
            if now < self.timer.cycle_enabled[n] {
                return if TIMER_OLD_COUNT { self.timer.tm_pre[n] } else { self.timer.tm[n] };
            }
            if now == self.timer.cycle_enabled[n] {
                return self.timer.tm[n];
            }
            self.timer.tm[n]
                + ticks_between(
                    self.timer.cycle_enabled[n],
                    now,
                    TIMER_PERIODS[self.timer.tmcnt[n].frequency() as usize],
                ) as u16
        } else {
            self.timer.tm[n]
        }
    }

    pub fn update_tm(&mut self, n: usize) {
        // A write lands after the burst cycles still in bus.cycles (AGB SP,
        // payloads/dmadur.s: a one-word DMA that starts TM1 has it counting two
        // cycles after the grant).
        let now = self.bus_now();
        // Not started yet: the reload and the start cycle stand.
        if self.timer.tmcnt[n].enable() && now < self.timer.cycle_enabled[n] {
            return;
        }
        self.timer.tm[n] = self.get_current_tm(n);
        self.timer.cycle_enabled[n] = now;
    }

    /// Nim `[]` on Timer.
    pub fn timer_read(&mut self, io_addr: u32) -> u8 {
        let n = ((io_addr & 0xF) / 4) as usize;
        if bit(io_addr, 1) {
            // Bits 3-5 and the high byte are unused and read 0 (png183
            // timer_check_count_up_presence).
            read(self.timer.tmcnt[n].0 & 0x00C7u16, (io_addr & 1) as usize)
        } else {
            let v = self.get_current_tm(n);
            read(v, (io_addr & 1) as usize)
        }
    }

    /// Nim `[]=` on Timer.
    pub fn timer_write(&mut self, io_addr: u32, value: u8) {
        let n = ((io_addr & 0xF) / 4) as usize;
        if bit(io_addr, 1) {
            if !bit(io_addr, 0) {
                // TMCNT low byte only triggers side-effects
                self.update_tm(n);
                let was_enabled = self.timer.tmcnt[n].enable();
                let was_cascade = self.timer.tmcnt[n].cascade();
                let old_period = TIMER_PERIODS[self.timer.tmcnt[n].frequency() as usize];
                let old_ctrl = self.timer.tmcnt[n];
                write(&mut self.timer.tmcnt[n], value, 0);
                if n == 0 {
                    // TM0CNT_H's count-up bit is unimplemented and reads back 0
                    // (GBATEK, "Timer Control").
                    self.timer.tmcnt[0].set_cascade(false);
                }
                let mut start_ovf = false;
                if self.timer.tmcnt[n].enable() {
                    if !was_enabled {
                        // A count stopped at 0xFFFF ticks once more before the
                        // enable reloads it, and that overflow raises the interrupt
                        // (alyosha timer/timer_disable test 2), if the prescaler
                        // ticks on the enable's cycle (the mGBA suite's /1024
                        // count-up tests take none). It lands on the start cycle
                        // (AGB SP, payloads/tmrffirq.s and tmrffff.s).
                        let now = self.bus_now();
                        if self.timer.tm[n] == 0xFFFFu16
                            && !self.timer.tmcnt[n].cascade()
                            && ticks_between(now - 1, now, TIMER_PERIODS[self.timer.tmcnt[n].frequency() as usize]) > 0
                        {
                            start_ovf = TIMER_START_OVERFLOW;
                            if self.timer.tmcnt[n].irq_enable() {
                                let late = (now - self.scheduler.cycles) as isize + TIMER_START_DELAY;
                                self.raise_synced(IRQ_TIMER_BIT_BASE + n, late);
                            }
                        }
                        self.timer.tm_pre[n] = self.timer.tm[n];
                        self.timer.tm[n] = self.timer.tmd[n];
                    }
                    if self.timer.tmcnt[n].cascade() {
                        self.scheduler.clear(TIMER_EVENT_TYPES[n]);
                    } else if !was_enabled || was_cascade {
                        let delay = if was_enabled { 0 } else { TIMER_START_DELAY };
                        self.timer.cycle_enabled[n] = self.bus_now() + delay as CycleCount;
                        // TIMER_START_OVERFLOW: the extra tick's overflow is the first one
                        let first = if start_ovf {
                            (self.timer.cycle_enabled[n] - self.scheduler.cycles) as isize
                        } else {
                            self.cycles_until_overflow(n)
                        };
                        self.scheduler.schedule(first, TIMER_EVENT_TYPES[n]);
                        if self.timer.tmcnt[n].irq_enable() && !start_ovf {
                            self.window_ahead(first);
                        }
                        if n <= 1 {
                            self.fifo_window_at_start(n, first);
                        }
                    }
                } else if was_enabled {
                    if TIMER_STOP_DELAY > 0 {
                        // The count goes on for a cycle after the stopping write (AGB
                        // SP, payloads/tmrw.s: the frozen count is one higher).
                        if !was_cascade {
                            let now = self.bus_now();
                            let extra = ticks_between(now, now + TIMER_STOP_DELAY as CycleCount, old_period);
                            if extra > 0 {
                                if self.timer.tm[n] == 0xFFFFu16 {
                                    // That cycle runs under the old control bits: its
                                    // overflow still raises the interrupt (alyosha
                                    // irq/IF_Timer).
                                    let new_ctrl = self.timer.tmcnt[n];
                                    self.timer.tmcnt[n] = old_ctrl;
                                    self.timer_overflow_event(n, false);
                                    self.timer.tmcnt[n] = new_ctrl;
                                } else {
                                    self.timer.tm[n] += extra as u16;
                                }
                            }
                        }
                    }
                    self.scheduler.clear(TIMER_EVENT_TYPES[n]);
                }
            }
        } else {
            let now = self.bus_now();
            if self.timer.tmd_write_cycle[n] != now {
                self.timer.tmd_prev[n] = self.timer.tmd[n];
                self.timer.tmd_write_cycle[n] = now;
            }
            write(&mut self.timer.tmd[n], value, (io_addr & 1) as usize);
        }
    }
}
