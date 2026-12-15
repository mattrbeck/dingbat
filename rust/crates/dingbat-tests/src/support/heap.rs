//! The heap as Nim's getOccupiedMem() sees it: live bytes, plus the peak since
//! a mark. A bin that uses it installs `Counting` as its global allocator:
//!   #[path = "../support/heap.rs"] mod heap;
//!   #[global_allocator] static HEAP: heap::Counting = heap::Counting;
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

pub struct Counting;

fn grew(n: usize) {
    let live = LIVE.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(live, Relaxed);
}

// System's own calls; only the counters are added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            grew(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            grew(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, new_size) };
        if !q.is_null() {
            // Old and new both held while it copies.
            grew(new_size);
            LIVE.fetch_sub(l.size(), Relaxed);
        }
        q
    }
}

/// Bytes allocated and not yet freed.
pub fn live() -> usize {
    LIVE.load(Relaxed)
}

/// Starts a peak measurement; returns the live bytes now.
pub fn mark() -> usize {
    let l = live();
    PEAK.store(l, Relaxed);
    l
}

/// The most bytes held at once since `mark`.
pub fn peak() -> usize {
    PEAK.load(Relaxed)
}
