//! A tick without witnesses must not pay for them on the heap.

mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use causafera_domains::HydrologyEvolutionModel;
use causafera_geography::HydrologyFieldSet;
use support::{ChunkBuilder, Forcing, Ground, Scenario, cell, field_set, storage};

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

fn allocations<T>(work: impl FnOnce() -> T) -> (u64, T) {
    let before = ALLOCATIONS.with(Cell::get);
    let result = work();
    (ALLOCATIONS.with(Cell::get) - before, result)
}

/// One chunk whose first `wet` cells rain, soak, drain and flow.
fn wet(wet: u16) -> (HydrologyFieldSet, Scenario) {
    let ground = Ground {
        surface_capacity: 1_000_000,
        soil_capacity: 1_000_000,
        groundwater_capacity: 1_000_000,
        infiltration_limit: 50,
        surface_conductance: 50_000,
        groundwater_conductance: 20_000,
        ..Ground::default()
    };
    let mut chunk = ChunkBuilder::new(0);
    let mut forcing = Forcing::new(1, 1)
        .precipitation(1_000_000)
        .potential_et(100);
    for ordinal in 0..wet {
        let surface = 1_000 + u64::from(ordinal % 7) * 500;
        chunk = chunk.with(ordinal, ground.build(), storage(surface, 500, 500));
        forcing = forcing.target(cell(0, ordinal), 1);
    }
    (
        field_set(vec![chunk.build()]),
        Scenario::new(&[0]).with_forcing(vec![forcing.build()]),
    )
}

/// Transfers evaluated, and allocations by the witnessed and the numeric tick.
fn measure(state: &HydrologyFieldSet, scenario: &Scenario) -> (u64, u64, u64) {
    let (witnessed, proposal) = allocations(|| {
        HydrologyEvolutionModel::propose(state, scenario.request(1)).expect("witnessed")
    });
    let (numeric, tick) = allocations(|| {
        HydrologyEvolutionModel::advance(state, scenario.request(1)).expect("numeric")
    });
    assert_eq!(tick.transfer_count, proposal.transfer_receipts().len());
    (tick.transfer_count as u64, witnessed, numeric)
}

#[test]
fn a_transfer_costs_the_numeric_tick_no_allocation() {
    // Without forcing the heap holds only the workspace, whose size follows the
    // lattice and not what moves across it.
    let unforced = |cells| {
        let (state, mut scenario) = wet(cells);
        scenario.forcing.clear();
        measure(&state, &scenario)
    };
    let (few, _, small) = unforced(256);
    let (many, witnessed, large) = unforced(1_000);
    assert!(many > few + 1_000, "{few} then {many} transfers");
    assert!(large <= small + 16, "{small} then {large} allocations");
    assert!(large * 10 < witnessed, "{large} against {witnessed}");
}

/// What a forced cell still allocates is its settlement, which is state.
#[test]
fn a_forced_cell_costs_the_numeric_tick_only_its_settlement() {
    let forced = |cells| {
        let (state, scenario) = wet(cells);
        measure(&state, &scenario)
    };
    let (_, _, small) = forced(256);
    let (_, witnessed, large) = forced(1_000);
    let per_cell = (large - small) / (1_000 - 256);
    assert!(per_cell <= 4, "{per_cell} allocations for each forced cell");
    assert!(large * 10 < witnessed, "{large} against {witnessed}");
}
