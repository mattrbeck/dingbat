//! The battery saves on a thread of their own (dingbat-core `atomicfile`'s
//! `set_save_writer`, installed by `dingbat_init`): the cores write a save
//! from inside a frame, and a phone's temp file, fsync and rename (up to
//! ~100 ms) would otherwise hold up the display tick and run the audio dry.
//!
//! Each write is `write_file_atomic` as before, done later, in the order
//! queued for its path; one still queued is replaced by a newer write to the
//! same path (it keeps its place). `drain` waits for everything queued
//! before it. Inside `inline` a write is done on the caller's thread once
//! the queue before it has landed: the API's waiting flushes, whose result
//! is the real one.
//!
//! Errors. A queued write returns Ok when the last write to its path that
//! finished succeeded, else that write's error (still queued: the next try).
//! When the newest write to a path fails, the failure waits in `failures`
//! until the API takes it for the core that owns the path
//! (`api::note_writes`), which marks the save dirty again: a failed write
//! never leaves a game believing its save is on disk.
//!
//! A panic doing a write is that write's failure. Killed at any moment, a
//! path keeps its last complete file: a write is a temp file renamed over it
//! (a kill before the rename may leave that temp file, `<path>.tmp<pid>`,
//! as a write in place always could).

#![forbid(unsafe_code)]

use dingbat_core::common::atomicfile::write_file_atomic_staged;
use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

struct Job {
    seq: u64,
    path: String,
    data: Vec<u8>,
    sync: bool,
}

struct Queue {
    jobs: VecDeque<Job>,
    next_seq: u64,
    /// Every write numbered up to this one has finished.
    done: u64,
    worker: bool,
    /// The write the worker is doing: (number, path).
    current: Option<(u64, String)>,
    /// The newest write's number per path.
    newest: BTreeMap<String, u64>,
    /// The error of the last write to finish per path, while it is one.
    last_error: BTreeMap<String, String>,
    /// Failures of a path's newest write, for the API to take.
    failures: BTreeMap<String, String>,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    jobs: VecDeque::new(),
    next_seq: 1,
    done: 0,
    worker: false,
    current: None,
    newest: BTreeMap::new(),
    last_error: BTreeMap::new(),
    failures: BTreeMap::new(),
});
static MORE: Condvar = Condvar::new();
static DONE: Condvar = Condvar::new();
/// `failures.len()`, read without the lock once a frame.
static FAILURES: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static INLINE: Cell<bool> = const { Cell::new(false) };
}

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where a write is when the test hook is called.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Before anything is written.
    Start,
    /// The temp file complete, not yet renamed over the path.
    Rename,
}

/// For tests: called at each `Stage` of every write; an Err fails the write
/// there (it may also sleep or panic).
pub type TestHook = fn(path: &str, stage: Stage) -> io::Result<()>;
static TEST_HOOK: Mutex<Option<TestHook>> = Mutex::new(None);

#[doc(hidden)]
pub fn set_test_hook(h: Option<TestHook>) {
    *TEST_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = h;
}

fn hook(path: &str, stage: Stage) -> io::Result<()> {
    let h = *TEST_HOOK.lock().unwrap_or_else(|e| e.into_inner());
    h.map_or(Ok(()), |h| h(path, stage))
}

fn write_now(path: &str, data: &[u8], sync: bool) -> Result<(), String> {
    let r = std::panic::catch_unwind(|| {
        hook(path, Stage::Start)?;
        write_file_atomic_staged(path, data, sync, || hook(path, Stage::Rename))
    });
    match r {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(p) => Err(format!("the save writer panicked: {}", crate::api::panic_text(p))),
    }
}

fn finish(q: &mut Queue, seq: u64, path: &str, r: Result<(), String>) {
    match r {
        Ok(()) => {
            q.last_error.remove(path);
        }
        Err(e) => {
            if q.newest.get(path) == Some(&seq) {
                q.failures.insert(path.to_string(), e.clone());
            }
            q.last_error.insert(path.to_string(), e);
        }
    }
    if q.newest.get(path) == Some(&seq) {
        q.newest.remove(path);
    }
    // In order, except an inline write while another thread's queue runs.
    q.done = q.done.max(seq);
    FAILURES.store(q.failures.len(), Ordering::Release);
}

fn worker() {
    // A worker that dies anyway fails the write it held and hands the rest
    // to `drain`, so no one waits on it forever.
    struct Gone;
    impl Drop for Gone {
        fn drop(&mut self) {
            let mut q = queue();
            q.worker = false;
            if let Some((seq, path)) = q.current.take() {
                finish(&mut q, seq, &path, Err("the save writer stopped".to_string()));
            }
            DONE.notify_all();
        }
    }
    let _gone = Gone;
    let mut q = queue();
    loop {
        let Some(job) = q.jobs.pop_front() else {
            q = MORE.wait(q).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        q.current = Some((job.seq, job.path.clone()));
        drop(q);
        let r = write_now(&job.path, &job.data, job.sync);
        q = queue();
        q.current = None;
        finish(&mut q, job.seq, &job.path, r);
        DONE.notify_all();
    }
}

/// `atomicfile::SaveWriter`: queued, or done here inside `inline`.
pub fn put(path: &str, data: &[u8], sync: bool) -> io::Result<()> {
    if INLINE.get() {
        drain();
        let mut q = queue();
        let seq = q.next_seq;
        q.next_seq += 1;
        q.newest.insert(path.to_string(), seq);
        q.failures.remove(path);
        drop(q);
        let r = write_now(path, data, sync);
        let mut q = queue();
        finish(&mut q, seq, path, r.clone());
        // (a core told its write failed keeps its save dirty itself)
        q.failures.remove(path);
        FAILURES.store(q.failures.len(), Ordering::Release);
        return r.map_err(io::Error::other);
    }
    let mut q = queue();
    q.failures.remove(path);
    FAILURES.store(q.failures.len(), Ordering::Release);
    if let Some(j) = q.jobs.iter_mut().find(|j| j.path == path) {
        j.data.clear();
        j.data.extend_from_slice(data);
        j.sync |= sync;
    } else {
        let seq = q.next_seq;
        q.next_seq += 1;
        q.newest.insert(path.to_string(), seq);
        q.jobs.push_back(Job { seq, path: path.to_string(), data: data.to_vec(), sync });
        if !q.worker {
            q.worker = std::thread::Builder::new().name("dingbat-save".to_string()).spawn(worker).is_ok();
        }
        if !q.worker {
            // No thread to be had: the write happens here, as it always did.
            let job = q.jobs.pop_back().expect("just queued");
            drop(q);
            let r = write_now(&job.path, &job.data, job.sync);
            let mut q = queue();
            finish(&mut q, job.seq, &job.path, r.clone());
            q.failures.remove(path);
            FAILURES.store(q.failures.len(), Ordering::Release);
            return r.map_err(io::Error::other);
        }
        MORE.notify_one();
    }
    match q.last_error.get(path) {
        Some(e) => Err(io::Error::other(e.clone())),
        None => Ok(()),
    }
}

/// Returns once every write queued before the call has finished (landed or
/// failed). Any thread; never from inside a write (the test hook).
pub fn drain() {
    let mut q = queue();
    let target = q.next_seq - 1;
    while q.done < target {
        if q.worker {
            q = DONE.wait(q).unwrap_or_else(|e| e.into_inner());
            continue;
        }
        // The worker is gone: what it left is done here.
        let Some(job) = q.jobs.pop_front() else { break };
        drop(q);
        let r = write_now(&job.path, &job.data, job.sync);
        q = queue();
        finish(&mut q, job.seq, &job.path, r);
    }
}

/// `f` with the saves it writes done on this thread, after what was queued
/// before them: their results are the real ones.
pub fn inline<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            INLINE.set(self.0);
        }
    }
    let _restore = Restore(INLINE.replace(true));
    f()
}

/// The failure of `path`'s newest write, once: its core's save is dirty
/// again. None when it landed, or is still to.
pub fn take_failure(path: &str) -> Option<String> {
    if FAILURES.load(Ordering::Acquire) == 0 || path.is_empty() {
        return None;
    }
    let mut q = queue();
    let e = q.failures.remove(path);
    FAILURES.store(q.failures.len(), Ordering::Release);
    e
}

/// Whether any failure waits to be taken (no lock).
pub fn failures_waiting() -> bool {
    FAILURES.load(Ordering::Acquire) != 0
}
