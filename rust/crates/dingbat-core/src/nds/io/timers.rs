//! Port of src/dingbat/nds/io/timers.nim.
//!
//! PORT: the `sched` and `irq` cursors are parameters (PORT_NOTES "Cursors").

use crate::nds::*;

pub const PRESCALE_SHIFT: [isize; 4] = [0, 6, 8, 10];

#[inline]
pub fn running(t: &Timers, i: isize) -> bool {
    (t.control[i as usize] & 0x80) != 0
}

#[inline]
pub fn cascade(t: &Timers, i: isize) -> bool {
    i > 0 && (t.control[i as usize] & 4) != 0
}

#[inline]
pub fn tick_cycles(t: &Timers, i: isize) -> i64 {
    2i64 << PRESCALE_SHIFT[(t.control[i as usize] & 3) as usize]
}

pub fn current(t: &Timers, sched: &mut NdsScheduler, i: isize) -> u16 {
    if !running(t, i) || cascade(t, i) {
        return t.counter[i as usize];
    }
    let elapsed = (sched.now - t.start_at[i as usize]) / tick_cycles(t, i);
    ((t.counter[i as usize] as i64 + elapsed) & 0xFFFF) as u16
}

pub fn schedule_overflow(t: &mut Timers, sched: &mut NdsScheduler, i: isize) {
    let ev = NdsEvent::from_ord(t.first_event.ord() + i).unwrap();
    if !running(t, i) || cascade(t, i) {
        sched::cancel(sched, ev);
        return;
    }
    let left = 0x10000i64 - t.counter[i as usize] as i64;
    sched::schedule(sched, t.start_at[i as usize] + left * tick_cycles(t, i), ev);
}

pub fn overflow(t: &mut Timers, sched: &mut NdsScheduler, irq: &mut IrqCtl, i: isize) {
    t.counter[i as usize] = t.reload[i as usize];
    t.start_at[i as usize] = sched.now;
    if (t.control[i as usize] & 0x40) != 0 {
        irq::raise_bit(irq, IrqSource::irqTimer0.ord() + i);
    }
    if !cascade(t, i) {
        schedule_overflow(t, sched, i);
    }
    if i < 3 && running(t, i + 1) && cascade(t, i + 1) {
        t.counter[(i + 1) as usize] += 1;
        if t.counter[(i + 1) as usize] == 0 {
            overflow(t, sched, irq, i + 1);
        }
    }
}

pub fn on_event(t: &mut Timers, sched: &mut NdsScheduler, irq: &mut IrqCtl, ev: NdsEvent) {
    let i = ev.ord() - t.first_event.ord();
    overflow(t, sched, irq, i);
}

pub fn read_reg(t: &Timers, sched: &mut NdsScheduler, offset: u32) -> u32 {
    let i = ((offset - 0x100) >> 2) as isize;
    current(t, sched, i) as u32 | ((t.control[i as usize] as u32) << 16)
}

pub fn write_reg(t: &mut Timers, sched: &mut NdsScheduler, offset: u32, v: u32, mask: u32) {
    let i = ((offset - 0x100) >> 2) as isize;
    let iu = i as usize;
    if (mask & 0xFFFF) != 0 {
        let m = (mask & 0xFFFF) as u16;
        t.reload[iu] = (t.reload[iu] & !m) | (v as u16 & m);
    }
    if (mask & 0xFFFF_0000u32) != 0 {
        let now_count = current(t, sched, i);
        let was_running = running(t, i);
        let old = t.control[iu];
        t.control[iu] = ((v >> 16) & 0xC7) as u16;
        if running(t, i) && !was_running {
            t.counter[iu] = t.reload[iu];
            t.start_at[iu] = sched.now;
        } else if was_running && ((old ^ t.control[iu]) & 0x87) == 0 {
            // Still running, same prescaler and cascade (an IRQ-enable toggle):
            // the count carries on, prescaler phase included.
        } else {
            t.counter[iu] = now_count;
            t.start_at[iu] = sched.now;
        }
        schedule_overflow(t, sched, i);
    }
}
