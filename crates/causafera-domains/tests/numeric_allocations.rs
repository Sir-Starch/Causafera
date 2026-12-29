//! A tick without witnesses must not pay for them on the heap.

mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use causafera_domains::{
    HydrologyEvolutionModel, HydrologyResolutionPlan, ThermalActiveRegion, ThermalBoundaryBehavior,
    ThermalEnergy, ThermalEvolutionRequest, ThermalField, ThermalFieldSet, ThermalParameters,
};
use causafera_geography::HydrologyFieldSet;
use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId, TraceId};
use support::{ChunkBuilder, Forcing, Ground, Scenario, cell, field_set, storage};

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static LIVE_BYTES: Cell<i64> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every call is forwarded to the system allocator unchanged; the
// counter is a thread-local without destructor and allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        LIVE_BYTES.with(|live| live.set(live.get() + layout.size() as i64));
        // SAFETY: the caller's contract is passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE_BYTES.with(|live| live.set(live.get() - layout.size() as i64));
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

/// `count` chunks in a row, every cell ponded to its own depth and conducting.
fn flowing_lattice(count: i32) -> (HydrologyFieldSet, Scenario) {
    let ground = Ground {
        surface_conductance: 50_000,
        groundwater_conductance: 20_000,
        ..Ground::default()
    };
    let chunks: Vec<i32> = (0..count).collect();
    let fields = chunks
        .iter()
        .map(|&x| {
            let mut chunk = ChunkBuilder::new(x);
            for ordinal in 0..1_024_u16 {
                let surface = 1_000 + u64::from(ordinal % 7) * 500;
                chunk = chunk.with(ordinal, ground.build(), storage(surface, 500, 500));
            }
            chunk.build()
        })
        .collect();
    (field_set(fields), Scenario::new(&chunks))
}

#[test]
fn a_resident_cell_costs_the_numeric_tick_no_allocation() {
    let (state, scenario) = flowing_lattice(1);
    let (_, _, one) = measure(&state, &scenario);
    let (state, scenario) = flowing_lattice(4);
    let (transfers, _, four) = measure(&state, &scenario);
    assert!(transfers > 4_000, "{transfers} transfers");
    // What grows is per chunk and the doubling of a few shared buffers.
    assert!(four <= one + 3 * 32, "{one} then {four} allocations");
}

/// Two 1,000-cell chunks, each cell holding `energy_of(cell)`.
fn thermal(energy_of: impl Fn(i64) -> i64) -> ThermalFieldSet {
    let fields = (0..2)
        .map(|x| {
            ThermalField::from_energy(
                ChartChunkCoord::new(SpatialChartId::new(1), ChunkCoord::new(x, 0, 0)),
                10,
                (0..1_000)
                    .map(|cell| ThermalEnergy::new(energy_of(cell)).expect("in range"))
                    .collect(),
                TraceId::new(1),
            )
            .expect("field")
        })
        .collect();
    ThermalFieldSet::new(fields, TraceId::new(2)).expect("fields")
}

/// Allocations by the witnessed and the numeric thermal tick.
fn measure_thermal(fields: &ThermalFieldSet) -> (u64, u64) {
    let chunks: BTreeSet<_> = fields.fields().keys().copied().collect();
    let active_region = ThermalActiveRegion::new(chunks.clone(), chunks).expect("region");
    let materials = BTreeMap::new();
    let request = ThermalEvolutionRequest {
        tick: 1,
        parameters: ThermalParameters::new(10, 1, 60, 0, 1).expect("parameters"),
        active_region: &active_region,
        boundary_behavior: ThermalBoundaryBehavior::NoFluxOutsideActiveRegion,
        reservoirs: &[],
        injections: &[],
        materials: &materials,
    };
    let (witnessed, _) = allocations(|| fields.propose_evolution(request).expect("witnessed"));
    let (numeric, _) = allocations(|| fields.advance_evolution(request).expect("numeric"));
    (witnessed, numeric)
}

#[test]
fn a_thermal_flux_costs_the_numeric_tick_no_allocation() {
    let (_, still) = measure_thermal(&thermal(|_| 500));
    let (witnessed, flowing) = measure_thermal(&thermal(|cell| cell * 97 % 1_000));
    // Every cell changes in the second world, so its change list is the only
    // thing that may have grown.
    assert!(flowing <= still + 16, "{still} still, {flowing} flowing");
    assert!(flowing < witnessed, "{flowing} against {witnessed}");
}

/// A resolution plan is kept between ticks, so what it holds for each coarse
/// cell is part of a large world's working memory. Constitutive keys are some
/// hundreds of bytes and few; a cell may not carry its own copy.
#[test]
fn a_resolution_plan_holds_few_bytes_for_each_coarse_cell() {
    let ground = Ground::default();
    let chunks = [0, 1, 2, 3];
    let state = field_set(
        chunks
            .iter()
            .map(|&x| {
                ChunkBuilder::new(x)
                    .with(0, ground.build(), storage(1, 1, 1))
                    .build()
            })
            .collect(),
    );
    for level in [1, 4] {
        let scenario = Scenario::new(&chunks).at_level(&chunks, level);
        let request = scenario.request(1);
        let before = LIVE_BYTES.with(Cell::get);
        let plan = HydrologyResolutionPlan::build(
            &state,
            request.boundaries,
            request.metrics,
            request.resolution,
            request.resolution_policy,
        )
        .expect("a plan");
        let held = LIVE_BYTES.with(Cell::get) - before;
        let cells = chunks.len() as i64 * 1024;
        assert!(!plan.is_all_fine());
        assert!(
            held <= 64 * cells,
            "level {level}: {} bytes a cell",
            held / cells
        );
    }
}
