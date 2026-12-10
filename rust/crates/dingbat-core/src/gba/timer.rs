//! Port of `src/dingbat/gba/timer.nim`.

use super::*;

pub const TIMER_PERIODS: [isize; 4] = [1, 64, 256, 1024];
pub const TIMER_EVENT_TYPES: [EventType; 4] = [etTimer0, etTimer1, etTimer2, etTimer3];
// Counting starts 2 cycles after the enable write.
pub const TIMER_START_DELAY: isize = 2;
knob!(TIMER_STOP_DELAY: isize = 1);
knob!(TIMER_OLD_COUNT: bool = true);
knob!(TIMER_START_OVERFLOW: bool = true);

#[inline]
pub fn ticks_between(anchor: CycleCount, now: CycleCount, period: isize) -> u32 {
    (now / period as CycleCount - anchor / period as CycleCount) as u32
}

impl Gba {
    pub fn cycles_until_overflow(&mut self, num: isize) -> isize {
        let n = num as usize;
        let period = TIMER_PERIODS[self.timer.tmcnt[n].frequency() as usize];
        let anchor = self.timer.cycle_enabled[n];
        let target = period as CycleCount
            * (anchor / period as CycleCount + (0x10000 - self.timer.tm[n] as isize) as CycleCount);
        (target - self.scheduler.cycles) as isize
    }

    #[inline]
    pub fn effective_reload(&mut self, num: isize) -> u16 {
        let n = num as usize;
        // A reload written on the overflow cycle or the one before is not yet visible.
        if self.scheduler.cycles <= self.timer.tmd_write_cycle[n] + 1 {
            self.timer.tmd_prev[n]
        } else {
            self.timer.tmd[n]
        }
    }

    pub fn timer_overflow_event(&mut self, num: isize, scheduled: bool) {
        // PORT: dropped when defined(itrace)
        let n = num as usize;
        let at_start = TIMER_START_OVERFLOW && scheduled && self.scheduler.cycles == self.timer.cycle_enabled[n];
        if !at_start {
            self.timer.tm[n] = self.effective_reload(num);
            self.timer.cycle_enabled[n] = self.scheduler.cycles;
        }
        if num < 3 && self.timer.tmcnt[n + 1].cascade() && self.timer.tmcnt[n + 1].enable() {
            self.timer.tm[n + 1] += 1;
            if self.timer.tm[n + 1] == 0 {
                self.timer_overflow_event(num + 1, false);
            }
        }
        let fifo_next = num <= 1 && self.timer_overflow_apu(num);
        if self.timer.tmcnt[n].irq_enable() && !at_start {
            self.raise_synced(IRQ_TIMER_BIT_BASE + num, 0);
        }
        if !self.timer.tmcnt[n].cascade() {
            let c = self.cycles_until_overflow(num);
            self.scheduler.schedule(c, TIMER_EVENT_TYPES[n]);
            if self.timer.tmcnt[n].irq_enable() {
                let c = self.cycles_until_overflow(num);
                self.window_ahead(c);
            }
            if fifo_next {
                let c = self.cycles_until_overflow(num);
                self.fifo_window_book(c);
            } else if num <= 1 && (self.bus.sync_bits & 16) != 0 {
                self.fifo_window_stale();
            }
        }
    }

    pub fn new_timer(&mut self) -> Timer {
        let _ = self;
        let mut result = Timer::default();
        for i in 0..=3usize {
            result.tmcnt[i] = TMCNT::default();
            result.tmd[i] = 0;
            result.tm[i] = 0;
            result.cycle_enabled[i] = 0;
        }
        result
    }

    pub fn get_current_tm(&mut self, num: isize) -> u16 {
        let n = num as usize;
        if self.timer.tmcnt[n].enable() && !self.timer.tmcnt[n].cascade() {
            self.bus.volatile_read = true; // counts without events
            self.bus.volatile_pc = self.cpu.r[15];
            self.bus.dyn_vol = true;
            let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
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

    /// The cycle a register write lands on.
    #[inline]
    pub fn write_now(&mut self) -> CycleCount {
        self.scheduler.cycles + self.bus.cycles as CycleCount
    }

    pub fn update_tm(&mut self, num: isize) {
        let n = num as usize;
        let now = self.write_now();
        // Not started yet: the reload and the start cycle stand.
        if self.timer.tmcnt[n].enable() && now < self.timer.cycle_enabled[n] {
            return;
        }
        self.timer.tm[n] = self.get_current_tm(num);
        self.timer.cycle_enabled[n] = now;
    }

    /// Nim `[]` on Timer.
    pub fn timer_read(&mut self, io_addr: u32) -> u8 {
        let num = ((io_addr & 0xF) / 4) as isize;
        if bit(io_addr, 1) {
            // Bits 3-5 and the high byte are unused and read 0
            read(self.timer.tmcnt[num as usize].0 & 0x00C7u16, (io_addr & 1) as isize)
        } else {
            let v = self.get_current_tm(num);
            // PORT: dropped when defined(itrace), when defined(pftrace)
            read(v, (io_addr & 1) as isize)
        }
    }

    /// Nim `[]=` on Timer.
    pub fn timer_write(&mut self, io_addr: u32, value: u8) {
        let num = ((io_addr & 0xF) / 4) as isize;
        let n = num as usize;
        if bit(io_addr, 1) {
            if !bit(io_addr, 0) {
                // TMCNT low byte only triggers side-effects
                self.update_tm(num);
                let was_enabled = self.timer.tmcnt[n].enable();
                let was_cascade = self.timer.tmcnt[n].cascade();
                let old_period = TIMER_PERIODS[self.timer.tmcnt[n].frequency() as usize];
                let old_ctrl = self.timer.tmcnt[n];
                write(&mut self.timer.tmcnt[n], value, 0);
                // PORT: dropped when defined(itrace)
                if num == 0 {
                    // TM0CNT_H's count-up bit is unimplemented and reads back 0.
                    self.timer.tmcnt[0].set_cascade(false);
                }
                // PORT: dropped when defined(pftrace)
                let mut start_ovf = false;
                if self.timer.tmcnt[n].enable() {
                    if !was_enabled {
                        let now = self.write_now();
                        if self.timer.tm[n] == 0xFFFFu16
                            && !self.timer.tmcnt[n].cascade()
                            && ticks_between(now - 1, now, TIMER_PERIODS[self.timer.tmcnt[n].frequency() as usize]) > 0
                        {
                            start_ovf = TIMER_START_OVERFLOW;
                            if self.timer.tmcnt[n].irq_enable() {
                                let late = (now - self.scheduler.cycles) as isize + TIMER_START_DELAY;
                                self.raise_synced(IRQ_TIMER_BIT_BASE + num, late);
                            }
                        }
                        self.timer.tm_pre[n] = self.timer.tm[n];
                        self.timer.tm[n] = self.timer.tmd[n];
                    }
                    if self.timer.tmcnt[n].cascade() {
                        self.scheduler.clear(TIMER_EVENT_TYPES[n]);
                    } else if !was_enabled || was_cascade {
                        let delay = if was_enabled { 0 } else { TIMER_START_DELAY };
                        self.timer.cycle_enabled[n] = self.write_now() + delay as CycleCount;
                        // TIMER_START_OVERFLOW: the extra tick's overflow is the first one
                        let first = if start_ovf {
                            (self.timer.cycle_enabled[n] - self.scheduler.cycles) as isize
                        } else {
                            self.cycles_until_overflow(num)
                        };
                        self.scheduler.schedule(first, TIMER_EVENT_TYPES[n]);
                        if self.timer.tmcnt[n].irq_enable() && !start_ovf {
                            self.window_ahead(first);
                        }
                        if num <= 1 {
                            self.fifo_window_at_start(num, first);
                        }
                    }
                } else if was_enabled {
                    if TIMER_STOP_DELAY > 0 {
                        // The count goes on for a cycle after the stopping write.
                        if !was_cascade {
                            let now = self.write_now();
                            let extra = ticks_between(now, now + TIMER_STOP_DELAY as CycleCount, old_period);
                            if extra > 0 {
                                if self.timer.tm[n] == 0xFFFFu16 {
                                    // That cycle runs under the old control bits.
                                    let new_ctrl = self.timer.tmcnt[n];
                                    self.timer.tmcnt[n] = old_ctrl;
                                    self.timer_overflow_event(num, false);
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
            let now = self.write_now();
            if self.timer.tmd_write_cycle[n] != now {
                self.timer.tmd_prev[n] = self.timer.tmd[n];
                self.timer.tmd_write_cycle[n] = now;
            }
            write(&mut self.timer.tmd[n], value, (io_addr & 1) as isize);
        }
    }
}
