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

pub fn advance(m: &mut Mic, sched: &mut NdsScheduler) {
    let now = sched.now;
    let dt = now - m.last;
    m.last = now;
    if dt <= 0 || m.rate <= 0 || m.rd >= m.buf.len() as isize {
        return;
    }
    m.acc += dt * m.rate as i64;
    let whole = m.acc / sched::MASTER_HZ as i64;
    m.acc -= whole * sched::MASTER_HZ as i64;
    if whole >= (m.buf.len() as isize - m.rd) as i64 {
        m.rd = m.buf.len() as isize; // ran dry: the next push plays from its start
        m.acc = 0;
    } else {
        m.rd += whole as isize;
    }
    if m.rd >= 65536 {
        m.buf.drain(..m.rd as usize);
        m.rd = 0;
    }
}

pub fn push(m: &mut Mic, sched: &mut NdsScheduler, samples: &[i16], rate: isize) {
    advance(m, sched);
    if rate != m.rate {
        m.rate = rate;
        m.acc = 0;
    }
    for &s in samples {
        m.buf.push(s);
    }
    let cap = core::cmp::max(rate / MAX_LATENCY_DIV, samples.len() as isize);
    if m.buf.len() as isize - m.rd > cap {
        m.rd = m.buf.len() as isize - cap;
        m.acc = 0;
    }
}

pub fn clear(m: &mut Mic) {
    m.buf.clear();
    m.rd = 0;
    m.acc = 0;
}

pub fn sample(m: &mut Mic, sched: &mut NdsScheduler) -> isize {
    advance(m, sched);
    if m.rd >= m.buf.len() as isize {
        return 0;
    }
    let a = m.buf[m.rd as usize] as isize;
    let b = if m.rd + 1 < m.buf.len() as isize { m.buf[(m.rd + 1) as usize] as isize } else { a };
    a + (((b - a) as i64 * m.acc) / sched::MASTER_HZ as i64) as isize
}

pub fn queued(m: &Mic) -> isize {
    m.buf.len() as isize - m.rd
}
