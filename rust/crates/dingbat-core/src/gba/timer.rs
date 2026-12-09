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

pub fn cycles_until_overflow(gba: &mut Gba, num: isize) -> isize {
    let n = num as usize;
    let period = TIMER_PERIODS[gba.timer.tmcnt[n].frequency() as usize];
    let anchor = gba.timer.cycle_enabled[n];
    let target = period as CycleCount
        * (anchor / period as CycleCount + (0x10000 - gba.timer.tm[n] as isize) as CycleCount);
    (target - gba.scheduler.cycles) as isize
}

#[inline]
pub fn effective_reload(gba: &mut Gba, num: isize) -> u16 {
    let n = num as usize;
    // A reload written on the overflow cycle or the one before is not yet visible.
    if gba.scheduler.cycles <= gba.timer.tmd_write_cycle[n] + 1 {
        gba.timer.tmd_prev[n]
    } else {
        gba.timer.tmd[n]
    }
}

pub fn timer_overflow_event(gba: &mut Gba, num: isize, scheduled: bool) {
    // PORT: dropped when defined(itrace)
    let n = num as usize;
    let at_start =
        TIMER_START_OVERFLOW && scheduled && gba.scheduler.cycles == gba.timer.cycle_enabled[n];
    if !at_start {
        gba.timer.tm[n] = effective_reload(gba, num);
        gba.timer.cycle_enabled[n] = gba.scheduler.cycles;
    }
    if num < 3 && gba.timer.tmcnt[n + 1].cascade() && gba.timer.tmcnt[n + 1].enable() {
        gba.timer.tm[n + 1] += 1;
        if gba.timer.tm[n + 1] == 0 {
            timer_overflow_event(gba, num + 1, false);
        }
    }
    let fifo_next = num <= 1 && timer_overflow_apu(gba, num);
    if gba.timer.tmcnt[n].irq_enable() && !at_start {
        raise_synced(gba, IRQ_TIMER_BIT_BASE + num, 0);
    }
    if !gba.timer.tmcnt[n].cascade() {
        let c = cycles_until_overflow(gba, num);
        gba.scheduler.schedule(c, TIMER_EVENT_TYPES[n]);
        if gba.timer.tmcnt[n].irq_enable() {
            let c = cycles_until_overflow(gba, num);
            window_ahead(gba, c);
        }
        if fifo_next {
            let c = cycles_until_overflow(gba, num);
            fifo_window_book(gba, c);
        } else if num <= 1 && (gba.bus.sync_bits & 16) != 0 {
            fifo_window_stale(gba);
        }
    }
}

pub fn new_timer(gba: &mut Gba) -> Timer {
    let _ = gba;
    let mut result = Timer::default();
    for i in 0..=3usize {
        result.tmcnt[i] = TMCNT::default();
        result.tmd[i] = 0;
        result.tm[i] = 0;
        result.cycle_enabled[i] = 0;
    }
    result
}

pub fn get_current_tm(gba: &mut Gba, num: isize) -> u16 {
    let n = num as usize;
    if gba.timer.tmcnt[n].enable() && !gba.timer.tmcnt[n].cascade() {
        gba.bus.volatile_read = true; // counts without events
        gba.bus.volatile_pc = gba.cpu.r[15];
        gba.bus.dyn_vol = true;
        let now = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
        if now < gba.timer.cycle_enabled[n] {
            return if TIMER_OLD_COUNT { gba.timer.tm_pre[n] } else { gba.timer.tm[n] };
        }
        if now == gba.timer.cycle_enabled[n] {
            return gba.timer.tm[n];
        }
        gba.timer.tm[n]
            + ticks_between(
                gba.timer.cycle_enabled[n],
                now,
                TIMER_PERIODS[gba.timer.tmcnt[n].frequency() as usize],
            ) as u16
    } else {
        gba.timer.tm[n]
    }
}

/// The cycle a register write lands on.
#[inline]
pub fn write_now(gba: &mut Gba) -> CycleCount {
    gba.scheduler.cycles + gba.bus.cycles as CycleCount
}

pub fn update_tm(gba: &mut Gba, num: isize) {
    let n = num as usize;
    let now = write_now(gba);
    // Not started yet: the reload and the start cycle stand.
    if gba.timer.tmcnt[n].enable() && now < gba.timer.cycle_enabled[n] {
        return;
    }
    gba.timer.tm[n] = get_current_tm(gba, num);
    gba.timer.cycle_enabled[n] = now;
}

/// Nim `[]` on Timer.
pub fn timer_read(gba: &mut Gba, io_addr: u32) -> u8 {
    let num = ((io_addr & 0xF) / 4) as isize;
    if bit(io_addr, 1) {
        // Bits 3-5 and the high byte are unused and read 0
        read(gba.timer.tmcnt[num as usize].0 & 0x00C7u16, (io_addr & 1) as isize)
    } else {
        let v = get_current_tm(gba, num);
        // PORT: dropped when defined(itrace), when defined(pftrace)
        read(v, (io_addr & 1) as isize)
    }
}

/// Nim `[]=` on Timer.
pub fn timer_write(gba: &mut Gba, io_addr: u32, value: u8) {
    let num = ((io_addr & 0xF) / 4) as isize;
    let n = num as usize;
    if bit(io_addr, 1) {
        if !bit(io_addr, 0) {
            // TMCNT low byte only triggers side-effects
            update_tm(gba, num);
            let was_enabled = gba.timer.tmcnt[n].enable();
            let was_cascade = gba.timer.tmcnt[n].cascade();
            let old_period = TIMER_PERIODS[gba.timer.tmcnt[n].frequency() as usize];
            let old_ctrl = gba.timer.tmcnt[n];
            write(&mut gba.timer.tmcnt[n], value, 0);
            // PORT: dropped when defined(itrace)
            if num == 0 {
                // TM0CNT_H's count-up bit is unimplemented and reads back 0.
                gba.timer.tmcnt[0].set_cascade(false);
            }
            // PORT: dropped when defined(pftrace)
            let mut start_ovf = false;
            if gba.timer.tmcnt[n].enable() {
                if !was_enabled {
                    let now = write_now(gba);
                    if gba.timer.tm[n] == 0xFFFFu16
                        && !gba.timer.tmcnt[n].cascade()
                        && ticks_between(
                            now - 1,
                            now,
                            TIMER_PERIODS[gba.timer.tmcnt[n].frequency() as usize],
                        ) > 0
                    {
                        start_ovf = TIMER_START_OVERFLOW;
                        if gba.timer.tmcnt[n].irq_enable() {
                            let late = (now - gba.scheduler.cycles) as isize + TIMER_START_DELAY;
                            raise_synced(gba, IRQ_TIMER_BIT_BASE + num, late);
                        }
                    }
                    gba.timer.tm_pre[n] = gba.timer.tm[n];
                    gba.timer.tm[n] = gba.timer.tmd[n];
                }
                if gba.timer.tmcnt[n].cascade() {
                    gba.scheduler.clear(TIMER_EVENT_TYPES[n]);
                } else if !was_enabled || was_cascade {
                    let delay = if was_enabled { 0 } else { TIMER_START_DELAY };
                    gba.timer.cycle_enabled[n] = write_now(gba) + delay as CycleCount;
                    // TIMER_START_OVERFLOW: the extra tick's overflow is the first one
                    let first = if start_ovf {
                        (gba.timer.cycle_enabled[n] - gba.scheduler.cycles) as isize
                    } else {
                        cycles_until_overflow(gba, num)
                    };
                    gba.scheduler.schedule(first, TIMER_EVENT_TYPES[n]);
                    if gba.timer.tmcnt[n].irq_enable() && !start_ovf {
                        window_ahead(gba, first);
                    }
                    if num <= 1 {
                        fifo_window_at_start(gba, num, first);
                    }
                }
            } else if was_enabled {
                if TIMER_STOP_DELAY > 0 {
                    // The count goes on for a cycle after the stopping write.
                    if !was_cascade {
                        let now = write_now(gba);
                        let extra =
                            ticks_between(now, now + TIMER_STOP_DELAY as CycleCount, old_period);
                        if extra > 0 {
                            if gba.timer.tm[n] == 0xFFFFu16 {
                                // That cycle runs under the old control bits.
                                let new_ctrl = gba.timer.tmcnt[n];
                                gba.timer.tmcnt[n] = old_ctrl;
                                timer_overflow_event(gba, num, false);
                                gba.timer.tmcnt[n] = new_ctrl;
                            } else {
                                gba.timer.tm[n] += extra as u16;
                            }
                        }
                    }
                }
                gba.scheduler.clear(TIMER_EVENT_TYPES[n]);
            }
        }
    } else {
        let now = write_now(gba);
        if gba.timer.tmd_write_cycle[n] != now {
            gba.timer.tmd_prev[n] = gba.timer.tmd[n];
            gba.timer.tmd_write_cycle[n] = now;
        }
        write(&mut gba.timer.tmd[n], value, (io_addr & 1) as isize);
    }
}
