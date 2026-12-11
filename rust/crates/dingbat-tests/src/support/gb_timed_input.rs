//! Timed joypad input for the GB test harness: key changes placed at an exact
//! machine time instead of between frames (`dingbat_test --input=...`). The
//! format, its granularity and the DocBoy mapping are in tests/README.md,
//! "Timed joypad input (--input)"; gb_timed_input_test pins the timing.
//!
//! Time is counted in dots from the hand-off (dot 0 is the first dot of the
//! M-cycle that fetches the opcode at $0100). One scheduler event at a time,
//! kind EventType::HandleInput, booked in real time; STOP mode hands each step to
//! `on_input(gb, true)`, which brings the event forward by that step's 4 cycles.

use std::cell::RefCell;

use dingbat_core::common::input::Input;
use dingbat_core::common::scheduler::CycleCount;
use dingbat_core::gb::*;

#[derive(Clone, Debug, Default)]
pub struct TimedInput {
    pub at: i64,          // dots after the hand-off (op < 0)
    pub op: isize,        // >= 0: applied on the fetch of this opcode instead
    pub keys: Vec<Input>, // changed together, as one event
    pub down: bool,       // true = press, false = release
}

pub const TimedInputSyntax: &str = concat!(
    "--input=WHEN:KEY[+KEY]:press|release[,...]; WHEN = dots after the ",
    "hand-off (decimal) or @HH (on the fetch of opcode HH, hex); KEY = a b ",
    "select start up down left right"
);

// PORT: Nim's ValueError is the `Err(String)` of these parsers; the string is
// the exception message (std's messages for parseBiggestInt / parseHexInt).

/// Nim `strutils.strip` (default whitespace set).
pub fn nim_strip(s: &str) -> &str {
    s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\x0b' | '\r' | '\n' | '\x0c'))
}

/// Nim `strutils.parseBiggestInt`: optional sign, digits, `_` ignored after a digit.
pub fn parse_biggest_int(s: &str) -> Result<i64, String> {
    let b = s.as_bytes();
    let mut sign: i64 = -1;
    let mut i = 0usize;
    if i < b.len() {
        if b[i] == b'+' {
            i += 1;
        } else if b[i] == b'-' {
            i += 1;
            sign = 1;
        }
    }
    let mut l = 0usize;
    let mut v: i64 = 0;
    if i < b.len() && b[i].is_ascii_digit() {
        while i < b.len() && b[i].is_ascii_digit() {
            let c = (b[i] - b'0') as i64;
            if v >= (i64::MIN + c) / 10 {
                v = v * 10 - c;
            } else {
                return Err("Parsed integer outside of valid range".to_string());
            }
            i += 1;
            while i < b.len() && b[i] == b'_' {
                i += 1;
            }
        }
        if sign == -1 && v == i64::MIN {
            return Err("Parsed integer outside of valid range".to_string());
        }
        v = v * sign;
        l = i;
    }
    if l != b.len() || l == 0 {
        return Err(format!("invalid integer: {}", s));
    }
    Ok(v)
}

/// Nim `strutils.parseHexInt`: optional `0x`/`0X`/`#`, hex digits and `_`; wraps.
pub fn parse_hex_int(s: &str) -> Result<isize, String> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut output: isize = 0;
    let mut found_digit = false;
    let mut l = 0usize;
    if i + 1 < b.len() && b[i] == b'0' && (b[i + 1] == b'x' || b[i + 1] == b'X') {
        i += 2;
    } else if i < b.len() && b[i] == b'#' {
        i += 1;
    }
    while i < b.len() {
        match b[i] {
            b'_' => {}
            b'0'..=b'9' => {
                output = output << 4 | (b[i] - b'0') as isize;
                found_digit = true;
            }
            b'a'..=b'f' => {
                output = output << 4 | (b[i] - b'a' + 10) as isize;
                found_digit = true;
            }
            b'A'..=b'F' => {
                output = output << 4 | (b[i] - b'A' + 10) as isize;
                found_digit = true;
            }
            _ => break,
        }
        i += 1;
    }
    let mut result = 0;
    if found_digit {
        result = output;
        l = i;
    }
    if l != b.len() || l == 0 {
        return Err(format!("invalid hex integer: {}", s));
    }
    Ok(result)
}

pub fn parse_input_key(s: &str) -> Result<Input, String> {
    match s.to_ascii_lowercase().as_str() {
        "a" => Ok(Input::A),
        "b" => Ok(Input::B),
        "select" => Ok(Input::SELECT),
        "start" => Ok(Input::START),
        "up" => Ok(Input::UP),
        "down" => Ok(Input::DOWN),
        "left" => Ok(Input::LEFT),
        "right" => Ok(Input::RIGHT),
        _ => Err(format!("unknown button: {}", s)),
    }
}

/// `WHEN:KEY[+KEY]:ACTION` items, comma-separated, in list order (which
/// breaks ties: see the module doc). Errs on a malformed item.
pub fn parse_timed_inputs(spec: &str) -> Result<Vec<TimedInput>, String> {
    let mut result: Vec<TimedInput> = Vec::new();
    for raw in spec.split(',') {
        let item = nim_strip(raw);
        if item.len() == 0 {
            continue;
        }
        let parts: Vec<&str> = item.split(':').collect();
        if parts.len() != 3 {
            return Err(format!("want WHEN:KEY:ACTION, got {}", item));
        }
        let mut ev = TimedInput { op: -1, ..Default::default() };
        let w = nim_strip(parts[0]);
        if w.starts_with('@') {
            ev.op = parse_hex_int(&w[1..])?;
            if !(0..=255).contains(&ev.op) {
                return Err(format!("opcode out of range: {}", w));
            }
        } else {
            ev.at = parse_biggest_int(w)?;
            if ev.at < 0 {
                return Err(format!("negative time: {}", w));
            }
        }
        for k in parts[1].split('+') {
            ev.keys.push(parse_input_key(nim_strip(k))?);
        }
        match nim_strip(parts[2]).to_ascii_lowercase().as_str() {
            "press" | "pressed" => ev.down = true,
            "release" | "released" => ev.down = false,
            _ => return Err(format!("want press or release, got {}", parts[2])),
        }
        result.push(ev);
    }
    Ok(result)
}

// One armed machine at a time (the harness runs one GB per process).
thread_local! {
    static pending: RefCell<Vec<(isize, TimedInput)>> = const { RefCell::new(Vec::new()) }; // (list index, event), list order
    static booked_dot: std::cell::Cell<i64> = const { std::cell::Cell::new(-1) }; // the step the pending EventType::HandleInput stands for
    static applied: RefCell<Vec<(i64, isize)>> = const { RefCell::new(Vec::new()) }; // (dot or -1, list index) per applied event
}

fn step_of(e: &TimedInput) -> i64 {
    (e.at + 3) / 4 * 4
}

/// The first 4-dot step at or after `after` at which a timed event is due.
fn next_step(after: i64) -> i64 {
    let mut result: i64 = -1;
    pending.with_borrow(|p| {
        for (_, e) in p.iter() {
            if e.op < 0 {
                let s = core::cmp::max(after, step_of(e));
                if result < 0 || s < result {
                    result = s;
                }
            }
        }
    });
    result
}

fn apply(gb: &mut Gb, idx: isize, e: &TimedInput, dot: i64) {
    for k in e.keys.iter() {
        gb.handle_input(*k, e.down);
    }
    applied.with_borrow_mut(|a| a.push((dot, idx)));
}

fn refresh_ops() {
    let mut ops = [0u64; 4];
    pending.with_borrow(|p| {
        for (_, e) in p.iter() {
            if e.op >= 0 {
                let o = e.op as u8;
                ops[(o >> 6) as usize] |= 1u64 << (o & 63);
            }
        }
    });
    GB_HARNESS_OPS.set(ops);
}

/// Book the next due step after `now`. `here_to_now`: scheduler cycles from
/// the scheduler's present position to the dispatch point of `now`.
fn book(gb: &mut Gb, now: i64, here_to_now: isize) {
    let next = next_step(now + 4);
    if next < 0 {
        booked_dot.set(-1);
        return;
    }
    // The dispatch point of dot d is the end of the first scheduler tick of the
    // M-cycle starting at d (cycles(d) + 4): handlers observe the cycle they
    // were booked for, and mem_read samples after its tick (memory.nim).
    let speed = gb.scheduler.speed();
    gb.scheduler.schedule(here_to_now + ((next - now) << speed) as isize, EventType::HandleInput);
    booked_dot.set(next);
}

fn fire(gb: &mut Gb, here_to_now: isize) {
    let now = booked_dot.get();
    let found = pending.with_borrow_mut(|p| {
        for i in 0..p.len() {
            let (idx, ref e) = p[i];
            if e.op < 0 && e.at <= now {
                let ev = e.clone();
                p.remove(i);
                return Some((idx, ev));
            }
        }
        None
    });
    if let Some((idx, ev)) = found {
        apply(gb, idx, &ev, now);
    }
    book(gb, now, here_to_now);
}

fn on_input(gb: &mut Gb, stopped: bool) {
    if !stopped {
        fire(gb, 0);
        return;
    }
    // STOP mode: the scheduler stands still, so this step's 4 cycles are taken
    // off the booked event; once it falls inside this step it is applied here.
    if booked_dot.get() < 0 {
        return;
    }
    let due = gb.scheduler.pending_at(EventType::HandleInput);
    if due == CycleCount::MAX {
        return;
    }
    if due <= gb.scheduler.cycles + 4 {
        gb.scheduler.clear(EventType::HandleInput);
        fire(gb, 4);
    } else {
        let cycles = gb.scheduler.cycles;
        gb.scheduler.advance_pending(EventType::HandleInput, cycles, 4);
    }
}

fn on_op(gb: &mut Gb, opcode: u8) {
    let found = pending.with_borrow_mut(|p| {
        for i in 0..p.len() {
            let (idx, ref e) = p[i];
            if e.op == opcode as isize {
                let ev = e.clone();
                p.remove(i);
                return Some((idx, ev));
            }
        }
        None
    });
    if let Some((idx, ev)) = found {
        apply(gb, idx, &ev, -1);
    }
    refresh_ops();
}

/// Install `events` on `gb`. Call after post_init and before the first
/// step: the scheduler's present position is the start of dot 0.
pub fn arm_timed_inputs(gb: &mut Gb, events: &[TimedInput]) {
    gb.scheduler.clear(EventType::HandleInput);
    pending.with_borrow_mut(|p| {
        p.clear();
        for (i, e) in events.iter().enumerate() {
            p.push((i as isize, e.clone()));
        }
    });
    applied.with_borrow_mut(|a| a.clear());
    GB_HARNESS_INPUT.set(Some(on_input));
    GB_HARNESS_OP.set(Some(on_op));
    refresh_ops();
    booked_dot.set(0);
    let first = next_step(0);
    if first < 0 {
        booked_dot.set(-1);
        return;
    }
    let speed = gb.scheduler.speed();
    gb.scheduler.schedule(4 + (first << speed) as isize, EventType::HandleInput);
    booked_dot.set(first);
}

/// Events never applied (the run ended first, or the opcode never ran).
pub fn timed_inputs_left() -> isize {
    pending.with_borrow(|p| p.len() as isize)
}

/// (dot, list index) per applied event, in order; dot is -1 for `@op`.
pub fn timed_inputs_applied() -> Vec<(i64, isize)> {
    applied.with_borrow(|a| a.clone())
}
