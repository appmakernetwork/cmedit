//! Per-thread byte counters for the original allocation guards. Only linked
//! into the library test binary. A measured closure must own its allocations
//! on this thread. Net bytes are meaningful when its inputs are borrowed
//! and the result holds the objects being measured.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct Bytes {
    pub allocated: u64,
    pub net: i64,
}
thread_local! {
    static ACTIVE:Cell<Option<Bytes>>=const{Cell::new(None)};
}
fn record(added: usize, removed: usize) {
    // No allocation, synchronization, formatting or unwinding here.
    let _ = ACTIVE.try_with(|s| {
        if let Some(mut b) = s.get() {
            b.allocated = b.allocated.saturating_add(added as u64);
            b.net = b
                .net
                .saturating_add(added as i64)
                .saturating_sub(removed as i64);
            s.set(Some(b))
        }
    });
}
struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
// SAFETY: All four methods delegate to System with the supplied pointer,
// size and alignment unchanged. No allocation is redirected or modified.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            record(l.size(), 0);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            record(l.size(), 0);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        record(0, l.size());
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let new = unsafe { System.realloc(p, l, n) };
        if !new.is_null() {
            record(n, l.size());
        }
        new
    }
}
pub(crate) fn measure<T>(run: impl FnOnce() -> T) -> (T, Bytes) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ACTIVE.set(None)
        }
    }
    assert!(ACTIVE.get().is_none(), "nested allocation probe");
    let _reset = Reset;
    ACTIVE.set(Some(Bytes::default()));
    let result = run();
    (result, ACTIVE.take().unwrap())
}

#[test]
fn allocation_tracks_only_the_closure_and_its_thread() {
    let ((buf, other), counts) = measure(|| {
        let a = std::hint::black_box(vec![1u8; 4321]);
        let b = std::hint::black_box(vec![0u8; 1234]);
        drop(a);
        (b, 17)
    });
    assert_eq!(other, 17);
    assert_eq!(counts.allocated, 5555);
    assert_eq!(counts.net, buf.len() as i64);
    assert_eq!(measure(|| ()).1.allocated, 0);
}
