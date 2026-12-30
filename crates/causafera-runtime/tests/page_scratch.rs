//! Saving a V10 session holds a bounded amount beside the state itself (plan
//! P3): pages are handed to the store as they are written.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

use causafera_runtime::{ActiveChunkShape, AuditTap, Runtime, hydrology_benchmark_config};

// Every thread is counted: pages may be made on several. This file holds one
// test, so nothing else allocates while it measures.
static HELD: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);

fn count(change: isize) {
    let held = HELD.fetch_add(change, Relaxed) + change;
    PEAK.fetch_max(held, Relaxed);
}

struct Counting;

// SAFETY: every call is forwarded to the system allocator unchanged; the
// counters are atomics and allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        // SAFETY: the caller's contract is passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        // SAFETY: the caller's contract is passed on.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The most held during `work` beyond what was held before it.
fn peak_during<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let before = HELD.load(Relaxed);
    PEAK.store(before, Relaxed);
    let done = work();
    let peak = PEAK.load(Relaxed) - before;
    (done, peak.max(0) as usize)
}

#[test]
fn saving_holds_less_than_the_pages_it_writes() {
    const SCRATCH: usize = 16 << 20;
    let config = hydrology_benchmark_config(4, ActiveChunkShape::Area, true, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();
    runtime.advance_tick().unwrap();
    let directory = std::env::temp_dir().join(format!("causafera-scratch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);

    let total: usize = runtime
        .continuation_pages()
        .unwrap()
        .iter()
        .map(|page| page.payload.len())
        .sum();
    let (written, peak) = peak_during(|| runtime.save_continuation(&directory).unwrap());
    let (root, root_peak) = peak_during(|| runtime.continuation_root().unwrap());
    fs::remove_dir_all(&directory).unwrap();

    assert_eq!(written.root, root);
    assert!(
        total > 2 * SCRATCH,
        "the world is too small to show it: {total}"
    );
    assert!(peak <= SCRATCH, "saving held {peak} bytes for {total}");
    assert!(root_peak <= SCRATCH, "the root held {root_peak} bytes");
}
