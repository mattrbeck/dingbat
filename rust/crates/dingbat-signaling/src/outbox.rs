//! A connection's outgoing bytes: whole frames, queued for its one writer.
//!
//! Bounded. A client that does not read fills it, and the frame that does
//! not fit ends the connection (`Push::Full`): its memory stays bounded and
//! nobody waits on it. The bound holds one largest message with room to
//! spare, far above what any real client is sent before it reads.

use crate::frame::{self, MAX_MESSAGE};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::Instant;
use tokio::sync::Notify;

/// Bytes queued and not yet written, the frame being written included. A
/// frame larger than this still goes into an empty queue.
pub const MAX_QUEUED_BYTES: usize = MAX_MESSAGE;
/// Frames queued: a flood of tiny pongs is bounded too.
pub const MAX_QUEUED_FRAMES: usize = 64;

pub struct OutFrame {
    head: [u8; 10],
    head_len: u8,
    pub body: Vec<u8>,
}

impl OutFrame {
    pub fn ws(opcode: u8, payload: Vec<u8>) -> OutFrame {
        let (head, n) = frame::header(opcode, payload.len());
        OutFrame { head, head_len: n as u8, body: payload }
    }

    pub fn text(s: impl Into<Vec<u8>>) -> OutFrame {
        OutFrame::ws(frame::TEXT, s.into())
    }

    /// Bytes as they are (an HTTP response).
    pub fn raw(bytes: impl Into<Vec<u8>>) -> OutFrame {
        OutFrame { head: [0; 10], head_len: 0, body: bytes.into() }
    }

    pub fn head(&self) -> &[u8] {
        &self.head[..self.head_len as usize]
    }

    pub fn len(&self) -> usize {
        self.head_len as usize + self.body.len()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Push {
    Queued,
    /// The client is not reading: end the connection.
    Full,
    /// Closed already; the frame is dropped.
    Closed,
}

#[derive(Default)]
struct Queue {
    frames: VecDeque<OutFrame>,
    bytes: usize,
    in_flight: usize,
    closed_at: Option<Instant>,
}

#[derive(Default)]
pub struct Outbox {
    queue: RefCell<Queue>,
    writer: Notify,
    closed: Notify,
    is_closed: Cell<bool>,
}

impl Outbox {
    pub fn push(&self, f: OutFrame) -> Push {
        let mut q = self.queue.borrow_mut();
        if q.closed_at.is_some() {
            return Push::Closed;
        }
        let held = q.bytes + q.in_flight;
        if held > 0 && (held + f.len() > MAX_QUEUED_BYTES || q.frames.len() >= MAX_QUEUED_FRAMES) {
            return Push::Full;
        }
        q.bytes += f.len();
        q.frames.push_back(f);
        drop(q);
        self.writer.notify_one();
        Push::Queued
    }

    /// No more frames: the writer sends what is queued, then closes.
    pub fn close(&self, now: Instant) {
        let mut q = self.queue.borrow_mut();
        if q.closed_at.is_none() {
            q.closed_at = Some(now);
            self.is_closed.set(true);
            drop(q);
            self.writer.notify_one();
            self.closed.notify_waiters();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.is_closed.get()
    }

    pub fn closed_at(&self) -> Option<Instant> {
        self.queue.borrow().closed_at
    }

    /// Resolves once `close` has been called.
    pub async fn closed(&self) {
        loop {
            let wait = self.closed.notified();
            if self.is_closed() {
                return;
            }
            wait.await;
        }
    }

    /// The writer's next frame; None once closed and empty. The frame
    /// counts as queued until `written`.
    pub async fn next(&self) -> Option<OutFrame> {
        loop {
            {
                let mut q = self.queue.borrow_mut();
                if let Some(f) = q.frames.pop_front() {
                    q.bytes -= f.len();
                    q.in_flight = f.len();
                    return Some(f);
                }
                if q.closed_at.is_some() {
                    return None;
                }
            }
            self.writer.notified().await;
        }
    }

    pub fn written(&self) {
        self.queue.borrow_mut().in_flight = 0;
    }

    #[cfg(test)]
    pub fn take_all(&self) -> Vec<OutFrame> {
        let mut q = self.queue.borrow_mut();
        q.bytes = 0;
        q.frames.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_by_bytes_but_takes_one_big_frame() {
        let o = Outbox::default();
        assert_eq!(o.push(OutFrame::text(vec![b'x'; MAX_MESSAGE])), Push::Queued);
        assert_eq!(o.push(OutFrame::text("tiny")), Push::Full);
        o.take_all();
        assert_eq!(o.push(OutFrame::text("a")), Push::Queued);
        assert_eq!(o.push(OutFrame::text(vec![b'x'; MAX_MESSAGE - 20])), Push::Queued);
        assert_eq!(o.push(OutFrame::text(vec![b'x'; 20])), Push::Full);
    }

    #[test]
    fn bounded_by_frames() {
        let o = Outbox::default();
        for _ in 0..MAX_QUEUED_FRAMES {
            assert_eq!(o.push(OutFrame::ws(frame::PONG, vec![])), Push::Queued);
        }
        assert_eq!(o.push(OutFrame::ws(frame::PONG, vec![])), Push::Full);
    }

    #[test]
    fn closed_takes_nothing() {
        let o = Outbox::default();
        o.push(OutFrame::text("last"));
        o.close(Instant::now());
        assert_eq!(o.push(OutFrame::text("late")), Push::Closed);
        assert_eq!(o.take_all().len(), 1);
    }
}
