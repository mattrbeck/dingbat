//! Port of src/dingbat/nds/io/timers.nim.
//!
//! PORT: the `sched` and `irq` cursors are parameters (PORT_NOTES "Cursors").

use crate::nds::*;

pub const PRESCALE_SHIFT: [isize; 4] = [0, 6, 8, 10];

impl Timers {
    #[inline]
    pub fn running(&self, i: isize) -> bool {
        (self.control[i as usize] & 0x80) != 0
    }

    #[inline]
    pub fn cascade(&self, i: isize) -> bool {
        i > 0 && (self.control[i as usize] & 4) != 0
    }

    #[inline]
    pub fn tick_cycles(&self, i: isize) -> i64 {
        2i64 << PRESCALE_SHIFT[(self.control[i as usize] & 3) as usize]
    }

    pub fn current(&self, sched: &mut NdsScheduler, i: isize) -> u16 {
        if !self.running(i) || self.cascade(i) {
            return self.counter[i as usize];
        }
        let elapsed = (sched.now - self.start_at[i as usize]) / self.tick_cycles(i);
        ((self.counter[i as usize] as i64 + elapsed) & 0xFFFF) as u16
    }

    pub fn schedule_overflow(&mut self, sched: &mut NdsScheduler, i: isize) {
        let ev = NdsEvent::from_ord(self.first_event.ord() + i).unwrap();
        if !self.running(i) || self.cascade(i) {
            sched::cancel(sched, ev);
            return;
        }
        let left = 0x10000i64 - self.counter[i as usize] as i64;
        sched::schedule(sched, self.start_at[i as usize] + left * self.tick_cycles(i), ev);
    }

    pub fn overflow(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, i: isize) {
        self.counter[i as usize] = self.reload[i as usize];
        self.start_at[i as usize] = sched.now;
        if (self.control[i as usize] & 0x40) != 0 {
            irq.raise_bit(IrqSource::irqTimer0.ord() + i);
        }
        if !self.cascade(i) {
            self.schedule_overflow(sched, i);
        }
        if i < 3 && self.running(i + 1) && self.cascade(i + 1) {
            self.counter[(i + 1) as usize] += 1;
            if self.counter[(i + 1) as usize] == 0 {
                self.overflow(sched, irq, i + 1);
            }
        }
    }

    pub fn on_event(&mut self, sched: &mut NdsScheduler, irq: &mut IrqCtl, ev: NdsEvent) {
        let i = ev.ord() - self.first_event.ord();
        self.overflow(sched, irq, i);
    }

    pub fn read_reg(&self, sched: &mut NdsScheduler, offset: u32) -> u32 {
        let i = ((offset - 0x100) >> 2) as isize;
        self.current(sched, i) as u32 | ((self.control[i as usize] as u32) << 16)
    }

    pub fn write_reg(&mut self, sched: &mut NdsScheduler, offset: u32, v: u32, mask: u32) {
        let i = ((offset - 0x100) >> 2) as isize;
        let iu = i as usize;
        if (mask & 0xFFFF) != 0 {
            let m = (mask & 0xFFFF) as u16;
            self.reload[iu] = (self.reload[iu] & !m) | (v as u16 & m);
        }
        if (mask & 0xFFFF_0000u32) != 0 {
            let now_count = self.current(sched, i);
            let was_running = self.running(i);
            let old = self.control[iu];
            self.control[iu] = ((v >> 16) & 0xC7) as u16;
            if self.running(i) && !was_running {
                self.counter[iu] = self.reload[iu];
                self.start_at[iu] = sched.now;
            } else if was_running && ((old ^ self.control[iu]) & 0x87) == 0 {
                // Still running, same prescaler and cascade (an IRQ-enable toggle):
                // the count carries on, prescaler phase included.
            } else {
                self.counter[iu] = now_count;
                self.start_at[iu] = sched.now;
            }
            self.schedule_overflow(sched, i);
        }
    }
}
