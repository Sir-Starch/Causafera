//! A kept resolution plan is rebuilt when, and only when, what it was built
//! from changes (plan P7).
mod support;

use causafera_domains::{HydrologyEvolutionModel, HydrologyPlanCache, HydrologyResolutionPolicy};
use causafera_geography::{
    HydrologyBoundaryCondition, HydrologyFieldSet, HydrologyGridMetric, HydrologyGridMetrics,
};
use support::{
    ChunkBuilder, Forcing, Ground, Scenario, boundary_map, cell, chart, field_set, nz64, open_both,
    storage,
};

fn state(infiltration_limit: u64, chunks: &[i32]) -> HydrologyFieldSet {
    let ground = Ground {
        infiltration_limit,
        surface_conductance: 50_000,
        ..Ground::default()
    };
    field_set(
        chunks
            .iter()
            .map(|&x| {
                ChunkBuilder::new(x)
                    .with(0, ground.build(), storage(5_000, 10, 10))
                    .with(1, ground.build(), storage(900, 10, 10))
                    .with(32, ground.build(), storage(100, 10, 10))
                    .build()
            })
            .collect(),
    )
}

fn scenario(chunks: &[i32], level: u8) -> Scenario {
    let forcing = Forcing::new(1, 1)
        .precipitation(1_000)
        .potential_et(30)
        .target(cell(0, 0), 1)
        .target(cell(0, 1), 1)
        .build();
    Scenario::new(chunks)
        .at_level(chunks, level)
        .with_forcing(vec![forcing])
}

/// Runs a tick through the cache, checks it against a tick that builds its own
/// plan, and returns how many plans the cache has built.
fn tick(cache: &mut HydrologyPlanCache, state: &HydrologyFieldSet, scenario: &Scenario) -> u64 {
    let fresh = HydrologyEvolutionModel::advance(state, scenario.request(1)).unwrap();
    let kept = HydrologyEvolutionModel::advance_cached(state, scenario.request(1), cache).unwrap();
    assert_eq!(format!("{kept:?}"), format!("{fresh:?}"));
    cache.builds()
}

#[test]
fn a_plan_is_kept_until_one_of_its_inputs_changes() {
    let mut cache = HydrologyPlanCache::default();
    let mut ground = state(8, &[0]);
    let mut world = scenario(&[0], 1);
    assert_eq!(tick(&mut cache, &ground, &world), 1);
    assert_eq!(tick(&mut cache, &ground, &world), 1);

    // Water and forcing are not what a plan is made of.
    world.forcing.clear();
    assert_eq!(tick(&mut cache, &ground, &world), 1);

    ground = state(9, &[0]);
    assert_eq!(tick(&mut cache, &ground, &world), 2, "substrate");

    world = scenario(&[0], 2);
    assert_eq!(tick(&mut cache, &ground, &world), 3, "level");

    world.resolution_policy = HydrologyResolutionPolicy::enabled(3).unwrap();
    assert_eq!(tick(&mut cache, &ground, &world), 4, "policy");

    world.boundaries = boundary_map(&[0], |face| {
        if face.cell() == cell(0, 0) {
            open_both(-1_000, 100)
        } else {
            HydrologyBoundaryCondition::CLOSED
        }
    });
    assert_eq!(tick(&mut cache, &ground, &world), 5, "boundary");

    world.metrics = HydrologyGridMetrics::new(vec![(
        chart(),
        HydrologyGridMetric::new(nz64(2_000_000), nz64(1_000), nz64(1_000)),
    )])
    .unwrap();
    assert_eq!(tick(&mut cache, &ground, &world), 6, "metric");

    ground = state(9, &[0, 1]);
    world = scenario(&[0, 1], 2);
    assert_eq!(tick(&mut cache, &ground, &world), 7, "residency");
    assert_eq!(tick(&mut cache, &ground, &world), 7);
}

#[test]
fn a_refused_plan_is_not_kept() {
    let mut cache = HydrologyPlanCache::default();
    let ground = state(8, &[0]);
    let world = scenario(&[0], 1);
    assert_eq!(tick(&mut cache, &ground, &world), 1);

    let mut broken = scenario(&[0], 1);
    broken.resolution.clear();
    assert!(
        HydrologyEvolutionModel::advance_cached(&ground, broken.request(1), &mut cache).is_err()
    );
    assert_eq!(tick(&mut cache, &ground, &world), 2);
}

/// The cache remembers the ground it planned over by sharing it, not by copying
/// it (plan D45).
#[test]
fn a_kept_plan_shares_its_ground_with_the_state() {
    let mut cache = HydrologyPlanCache::default();
    let state = state(20, &[0, 1]);
    let held = |state: &HydrologyFieldSet| {
        state
            .fields()
            .values()
            .map(|field| std::sync::Arc::strong_count(&field.shared_substrate()))
            .collect::<Vec<_>>()
    };
    let before = held(&state);
    tick(&mut cache, &state, &scenario(&[0, 1], 0));
    for (before, after) in before.into_iter().zip(held(&state)) {
        assert!(after > before, "{before} {after}");
    }
}
