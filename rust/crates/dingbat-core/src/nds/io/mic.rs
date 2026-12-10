//! Port of src/dingbat/nds/io/mic.nim.
//!
//! PORT: the `sched` cursor is a parameter. Nim's `m.sched != nil` test is
//! true in a machine (spi.nim's set_sched gives the mic the scheduler before
//! anything runs), so `now` is `sched.now`.

use crate::nds::*;

pub const MAX_LATENCY_DIV: isize = 4; // keep at most rate/4 (250 ms) queued, Assumed

pub fn new_mic() -> Mic {
    Mic::default()
}

impl Mic {
    pub fn advance(&mut self, sched: &mut NdsScheduler) {
        let now = sched.now;
        let dt = now - self.last;
        self.last = now;
        if dt <= 0 || self.rate <= 0 || self.rd >= self.buf.len() as isize {
            return;
        }
        self.acc += dt * self.rate as i64;
        let whole = self.acc / sched::MASTER_HZ as i64;
        self.acc -= whole * sched::MASTER_HZ as i64;
        if whole >= (self.buf.len() as isize - self.rd) as i64 {
            self.rd = self.buf.len() as isize; // ran dry: the next push plays from its start
            self.acc = 0;
        } else {
            self.rd += whole as isize;
        }
        if self.rd >= 65536 {
            self.buf.drain(..self.rd as usize);
            self.rd = 0;
        }
    }

    pub fn push(&mut self, sched: &mut NdsScheduler, samples: &[i16], rate: isize) {
        self.advance(sched);
        if rate != self.rate {
            self.rate = rate;
            self.acc = 0;
        }
        for &s in samples {
            self.buf.push(s);
        }
        let cap = core::cmp::max(rate / MAX_LATENCY_DIV, samples.len() as isize);
        if self.buf.len() as isize - self.rd > cap {
            self.rd = self.buf.len() as isize - cap;
            self.acc = 0;
        }
    }

    pub fn clear(&mut self) {
        self.buf.clear();
        self.rd = 0;
        self.acc = 0;
    }

    pub fn sample(&mut self, sched: &mut NdsScheduler) -> isize {
        self.advance(sched);
        if self.rd >= self.buf.len() as isize {
            return 0;
        }
        let a = self.buf[self.rd as usize] as isize;
        let b = if self.rd + 1 < self.buf.len() as isize { self.buf[(self.rd + 1) as usize] as isize } else { a };
        a + (((b - a) as i64 * self.acc) / sched::MASTER_HZ as i64) as isize
    }

    pub fn queued(&self) -> isize {
        self.buf.len() as isize - self.rd
    }
}
