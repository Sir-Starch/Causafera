//! A V10 tick that keeps no evidence must not allocate for each hydrology cell.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use causafera_runtime::{ActiveChunkShape, AuditTap, Runtime, hydrology_benchmark_config};

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every call is forwarded to the system allocator unchanged; the
// counter is a thread-local without destructor and allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        // SAFETY: the caller's contract is passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is passed on.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Allocations per tick once the world has settled.
fn steady(radius: u8, shape: ActiveChunkShape) -> u64 {
    let config = hydrology_benchmark_config(radius, shape, true, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();
    for _ in 0..20 {
        runtime.advance_tick().unwrap();
    }
    let before = ALLOCATIONS.with(Cell::get);
    for _ in 0..20 {
        runtime.advance_tick().unwrap();
    }
    (ALLOCATIONS.with(Cell::get) - before) / 20
}

#[test]
fn a_resident_cell_costs_a_tick_no_allocation() {
    let one_chunk = steady(0, ActiveChunkShape::Line);
    let nine_chunks = steady(1, ActiveChunkShape::Area);
    let added_cells = 8 * 1024;
    // What still grows with the world is per chunk, per node of the maps keyed
    // by conveyance edge, and in the mana field: together under one for each
    // added cell, so an allocation made for each cell breaks this bound.
    assert!(
        nine_chunks < one_chunk + added_cells,
        "{one_chunk} then {nine_chunks} allocations per tick"
    );
}
