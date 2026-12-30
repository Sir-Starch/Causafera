//! A resolution plan is the same however many threads build it (plan P8).
mod support;

use std::num::NonZeroUsize;

use causafera_domains::{
    HydrologyConstitutiveKey, HydrologyError, HydrologyResolutionPlan, HydrologyWorkers,
};
use causafera_geography::{HydrologyBoundaryMap, HydrologyCellKey, HydrologyFieldSet};
use support::{ChunkBuilder, Ground, Scenario, field_set, storage};

const CHUNKS: [i32; 5] = [-2, -1, 0, 1, 2];

/// Grounds that differ along and across chunks, so that groups repeat between
/// chunks, differ inside one and are first met in no particular order.
fn state() -> HydrologyFieldSet {
    field_set(
        CHUNKS
            .iter()
            .map(|&x| {
                let mut chunk = ChunkBuilder::new(x);
                for ordinal in (0..1_024_u16).step_by(7) {
                    let ground = Ground {
                        infiltration_limit: 20 - u64::from(ordinal % 5) - x.unsigned_abs() as u64,
                        ..Ground::default()
                    };
                    chunk = chunk.with(ordinal, ground.build(), storage(100, 10, 10));
                }
                chunk.build()
            })
            .collect(),
    )
}

fn built(
    state: &HydrologyFieldSet,
    scenario: &Scenario,
    boundaries: &HydrologyBoundaryMap,
    threads: usize,
) -> Result<HydrologyResolutionPlan, HydrologyError> {
    let workers = HydrologyWorkers::new(NonZeroUsize::new(threads).unwrap()).unwrap();
    HydrologyResolutionPlan::build_with(
        state,
        boundaries,
        &scenario.metrics,
        &scenario.resolution,
        scenario.resolution_policy,
        &workers,
    )
}

#[test]
fn a_plan_built_on_several_threads_is_the_plan_built_on_one() {
    let state = state();
    let mut scenario = Scenario::new(&CHUNKS).at_level(&CHUNKS, 4);
    for (chunk, level) in scenario.resolution.clone().keys().zip([1, 0, 4, 2, 4]) {
        let held = scenario.resolution.get_mut(chunk).unwrap();
        *held =
            causafera_geography::HydrologyResolutionState::new(level, held.last_change()).unwrap();
    }
    let one = built(&state, &scenario, &scenario.boundaries, 1).unwrap();
    assert!(one.group_count() > 100);
    for threads in [2, 8] {
        assert_eq!(
            built(&state, &scenario, &scenario.boundaries, threads).unwrap(),
            one
        );
    }

    let missing = HydrologyBoundaryMap::default();
    let refused = built(&state, &scenario, &missing, 1).unwrap_err();
    assert_eq!(built(&state, &scenario, &missing, 8).unwrap_err(), refused);
}

/// Heterogeneous ground has a key for every cell, so what a plan holds per cell
/// is bounded (plan D45), and a key it gives back is still the cell's own.
#[test]
fn a_plan_holds_little_per_cell() {
    let state = field_set(
        CHUNKS
            .iter()
            .map(|&x| {
                let mut chunk = ChunkBuilder::new(x);
                for ordinal in 0..1_024_u16 {
                    let ground = Ground {
                        // No two cells of the region share a ground.
                        infiltration_limit: 1 + u64::from(ordinal) + 1_024 * (x + 2) as u64,
                        ..Ground::default()
                    };
                    chunk = chunk.with(ordinal, ground.build(), storage(100, 10, 10));
                }
                chunk.build()
            })
            .collect(),
    );
    let scenario = Scenario::new(&CHUNKS).at_level(&CHUNKS, 4);
    let plan = built(&state, &scenario, &scenario.boundaries, 1).unwrap();
    let cells = CHUNKS.len() * 1_024;
    assert!(
        plan.resident_bytes() <= cells * 128,
        "{} B per cell",
        plan.resident_bytes() / cells
    );
    for (chunk, field) in state.fields() {
        let metric = scenario.metrics.get(chunk.chart).unwrap();
        for (ordinal, ground) in field.substrate().iter().enumerate() {
            let cell = HydrologyCellKey::new(*chunk, ordinal as u16).unwrap();
            let own =
                HydrologyConstitutiveKey::of(cell, metric, ground, &state, &scenario.boundaries)
                    .unwrap();
            let (block, held) = plan.group_of(cell).unwrap();
            assert_eq!(held, own, "{cell:?}");
            assert!(plan.members(block, own).contains(&cell));
        }
    }
}
