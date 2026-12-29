//! Live heap of an unaudited V10 session on 16x16 wet chunks, and what holds
//! its large allocations. A diagnostic, not part of the build: copy it to
//! `crates/causafera-runtime/tests/` and run it, as the README beside it says.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use causafera_runtime::{
    ActiveChunkShape, AuditTap, ChunkRectangle, Runtime, hydrology_benchmark_config,
};

const CELLS: usize = 16 * 16 * 1024;
/// Allocations at least this large are remembered with where they came from.
const BIG: usize = 1 << 20;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static BIG_LIVE: Mutex<Vec<(usize, usize, String)>> = Mutex::new(Vec::new());
thread_local!(static INSIDE: Cell<bool> = const { Cell::new(false) });

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(now, Relaxed);
        let ptr = unsafe { System.alloc(layout) };
        if layout.size() >= BIG && !INSIDE.get() {
            INSIDE.set(true);
            let trace = std::backtrace::Backtrace::force_capture().to_string();
            BIG_LIVE
                .lock()
                .unwrap()
                .push((ptr as usize, layout.size(), trace));
            INSIDE.set(false);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        if layout.size() >= BIG && !INSIDE.get() {
            INSIDE.set(true);
            BIG_LIVE
                .lock()
                .unwrap()
                .retain(|(held, ..)| *held != ptr as usize);
            INSIDE.set(false);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn report(label: &str) {
    let live = LIVE.load(Relaxed);
    println!("{label}: live {} MiB, {} B per cell", live >> 20, live / CELLS);
}

#[test]
fn probe() {
    let shape = ActiveChunkShape::Rectangle(ChunkRectangle::new(-8, -8, 16, 16).unwrap());
    let config = hydrology_benchmark_config(0, shape, true, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();
    report("after bootstrap");
    for _ in 0..16 {
        runtime.advance_tick().unwrap();
    }
    report("after 16 ticks");
    PEAK.store(LIVE.load(Relaxed), Relaxed);
    for _ in 0..8 {
        runtime.advance_tick().unwrap();
    }
    report("after 24 ticks");
    println!(
        "peak over ticks 17 to 24: {} B per cell",
        PEAK.load(Relaxed) / CELLS
    );

    INSIDE.set(true);
    let mut held = BTreeMap::<String, usize>::new();
    for (_, size, trace) in BIG_LIVE.lock().unwrap().iter() {
        let frames: Vec<&str> = trace
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("causafera") && !line.starts_with("at "))
            .take(3)
            .collect();
        *held.entry(frames.join(" <- ")).or_default() += size;
    }
    let mut held: Vec<_> = held.into_iter().collect();
    held.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    for (frames, bytes) in held.iter().take(6) {
        println!("{} MiB: {frames:.200}", bytes >> 20);
    }
    INSIDE.set(false);
}
