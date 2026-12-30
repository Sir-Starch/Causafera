use causafera_types::{ChartChunkCoord, ChunkCoord};

use crate::benchmark::production_loop_config;
use crate::digest_inventory::support_hydrology;
use crate::{
    AuditTap, ExperimentRecipeManaSource, ExperimentRecipeManaSourceRecipe, PhysicalDomain,
    PhysicalRoots, Runtime, RuntimeConfig,
};

fn after(mut runtime: Runtime, ticks: u64) -> PhysicalRoots {
    for _ in 0..ticks {
        runtime.advance_tick().expect("tick");
    }
    runtime.physical_roots().expect("roots")
}

fn legacy(config: RuntimeConfig, ticks: u64) -> PhysicalRoots {
    let mut runtime = Runtime::new(config).expect("V9");
    for _ in 0..ticks {
        runtime.tick().expect("tick");
    }
    runtime.physical_roots().expect("roots")
}

fn v10(config: RuntimeConfig) -> Runtime {
    Runtime::new_continuation(config, AuditTap::None).expect("V10")
}

fn differing(left: &PhysicalRoots, right: &PhysicalRoots) -> Vec<PhysicalDomain> {
    left.domains
        .iter()
        .zip(&right.domains)
        .filter(|(left, right)| left != right)
        .map(|(left, _)| left.0)
        .collect()
}

/// The roots name values only, so two formats that number events differently
/// name one world alike.
#[test]
fn a_world_has_one_physical_root_in_both_formats() {
    for (config, ticks) in [
        (production_loop_config(7), 8),
        (support_hydrology::wet_runtime_config(), 6),
    ] {
        assert_eq!(legacy(config.clone(), ticks), after(v10(config), ticks));
    }
}

/// What an event is called is no part of the physical root, and is part of the
/// continuation root.
#[test]
fn the_history_behind_a_value_is_no_part_of_its_physical_root() {
    let mut runtime = v10(production_loop_config(7));
    for _ in 0..8 {
        runtime.advance_tick().expect("tick");
    }
    let physical = runtime.physical_roots().expect("roots");
    let continuation = runtime.continuation_root().expect("root");
    {
        let mut state = runtime.lock_state().expect("state");
        // Another event this history holds: the one that made the ground.
        let ground = state
            .carrier_adapters
            .values()
            .next()
            .expect("ground")
            .terrain
            .provenance()
            .generation_trace();
        let surface = state
            .material_surfaces
            .values_mut()
            .next()
            .expect("a surface");
        assert_ne!(surface.last_transition, ground);
        surface.last_transition = ground;
    }
    assert_ne!(runtime.continuation_root().expect("root"), continuation);
    assert_eq!(runtime.physical_roots().expect("roots"), physical);
}

/// A changed value moves the root of its domain and no other.
#[test]
fn a_changed_value_moves_its_domain_alone() {
    let mut runtime = v10(support_hydrology::wet_runtime_config());
    runtime.advance_tick().expect("tick");
    let before = runtime.physical_roots().expect("roots");
    {
        let mut state = runtime.lock_state().expect("state");
        let surface = state
            .material_surfaces
            .values_mut()
            .next()
            .expect("a surface");
        surface.condition += 1;
    }
    let after = runtime.physical_roots().expect("roots");
    assert_ne!(before.root, after.root);
    assert_eq!(differing(&before, &after), [PhysicalDomain::Material]);
}

/// One mana source differs a world from its control in mana and in what mana
/// acts on, and leaves the ground as it was.
#[test]
fn a_counterfactual_differs_where_its_cause_reaches() {
    let control = production_loop_config(7);
    let mut sourced = control.clone();
    sourced.experiment_recipe_mana_sources = ExperimentRecipeManaSourceRecipe {
        records: vec![ExperimentRecipeManaSource {
            source_record_id: 1,
            enabled: true,
            scheduled_tick: 2,
            target_chunk: ChartChunkCoord::new(control.chart_id, ChunkCoord::new(0, 0, 0)),
            cell_index: 0,
            amount: 3,
            per_record_maximum: 10,
            policy_schema_id: crate::EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1,
        }],
        recipe_budget: 3,
    };
    let moved = differing(&after(v10(control), 3), &after(v10(sourced), 3));
    assert!(moved.contains(&PhysicalDomain::Mana), "{moved:?}");
    assert!(!moved.contains(&PhysicalDomain::Terrain), "{moved:?}");
}
