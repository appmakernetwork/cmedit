//! Additional, untimed build. Count all threads, including worker allocations.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
#[global_allocator]
static GLOBAL: Counter = Counter;
struct Counter;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn add(n: usize) {
    let live = LIVE.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(live, Relaxed);
}
fn remove(n: usize) {
    LIVE.fetch_sub(n, Relaxed);
}

// SAFETY: Each operation forwards the caller's pointer, layout and size to
// System exactly once. Counters allocate nothing and never access the data.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            add(layout.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            add(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        remove(layout.size());
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(p, layout, size) };
        if !result.is_null() {
            if size > layout.size() {
                add(size - layout.size())
            } else {
                remove(layout.size() - size)
            }
        }
        result
    }
}

pub fn start() -> usize {
    let live = LIVE.load(Relaxed);
    PEAK.store(live, Relaxed);
    live
}

pub fn report(base: usize) {
    let high = PEAK.load(Relaxed) - base;
    let live = LIVE.load(Relaxed) as isize - base as isize;
    eprintln!("heap_peak={high} heap_live={live}");
}
