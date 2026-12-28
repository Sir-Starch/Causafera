//! What each Continuation field actually does to a resumed run.
//!
//! Every probe resumes from one snapshot, damages one field, runs on and
//! compares with an undamaged resume. The expected outcome is frozen per field,
//! and a Continuation field without a probe fails the target.

use std::collections::{BTreeMap, BTreeSet};
use std::num::{NonZeroU32, NonZeroU64};

use causafera_domains::ThermalActiveRegion;
use causafera_geography::{
    FluxBoundary, HydrologyActiveRegion, HydrologyBoundaryCondition, HydrologyGridMetric,
    HydrologyResolutionState,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SimulationTime, SpatialChartId, TraceId};

use super::super::{Class, HYDROLOGY_STATE, RUNTIME_STATE};
use super::*;
use crate::benchmark::production_loop_config;
use crate::{ExperimentRecipeManaSource, ExperimentRecipeManaSourceRecipe};

const SEED: u64 = 1_705;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum World {
    /// The production loop.
    Loop,
    /// The loop with one experiment source that has already run at the resume.
    Sourced,
    /// Hydrology with rain that falls after the resume.
    Rain,
    /// The loop just after genesis, with no surface ever answering mana, so
    /// that nothing moves the physical origin before resolution reads it.
    Inert,
}

impl World {
    fn resume_at(self) -> u64 {
        match self {
            Self::Loop | Self::Sourced => 3,
            Self::Rain => 1,
            Self::Inert => 0,
        }
    }

    /// Hydrology ticks cost seconds each, so that world runs on only as far as
    /// the rain.
    fn run_on(self) -> u64 {
        match self {
            Self::Loop | Self::Sourced | Self::Inert => 4,
            Self::Rain => 2,
        }
    }

    fn config(self, seed: u64) -> RuntimeConfig {
        match self {
            Self::Loop => production_loop_config(seed),
            Self::Sourced => {
                let mut config = production_loop_config(seed);
                let chunk = ChartChunkCoord::new(config.chart_id, ChunkCoord::new(0, 0, 0));
                config.experiment_recipe_mana_sources = ExperimentRecipeManaSourceRecipe {
                    records: vec![ExperimentRecipeManaSource {
                        source_record_id: 1,
                        enabled: true,
                        scheduled_tick: 2,
                        target_chunk: chunk,
                        cell_index: 0,
                        amount: 500,
                        per_record_maximum: 500,
                        policy_schema_id: crate::EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1,
                    }],
                    recipe_budget: 500,
                };
                config
            }
            Self::Rain => {
                let mut config = support_hydrology::enabled_runtime_config();
                config.deterministic.world_seed = seed;
                for forcing in &mut config.hydrology.forcing_schedule {
                    forcing.scheduled_tick = 3;
                }
                config
            }
            Self::Inert => {
                let mut config = production_loop_config(seed);
                config.mana_parameters.effect_threshold = i64::MAX / 2;
                config
            }
        }
    }

    /// Genesis of a differently seeded and differently configured world of the
    /// same shape, to borrow plausible wrong values from.
    fn donor(self) -> Runtime {
        let mut config = self.config(SEED + 1);
        if let Self::Rain = self {
            let parameters = config
                .hydrology
                .bootstrap_parameters
                .as_mut()
                .expect("the fixture is enabled");
            let outlet = FluxBoundary::Open {
                external_head_mm: -100_000,
                conductance_mm2_per_tick: 10_000,
            };
            parameters.default_boundary = HydrologyBoundaryCondition::new(outlet, outlet);
            parameters.conveyance_release_fraction_den = NonZeroU32::new(2).expect("nonzero");
            let nz = |value| NonZeroU64::new(value).expect("nonzero");
            for metric in config.hydrology.grid_metrics.values_mut() {
                *metric = HydrologyGridMetric::new(nz(2_000_000), nz(2_000), nz(2_000));
            }
        }
        Runtime::new(config).expect("donor")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// Other state differs even after the damaged field is put back.
    MovesState,
    /// State agrees, but events committed afterwards name different causes.
    MovesCauses,
    /// The run cannot continue.
    Refused,
    /// Only the damaged field differs: part of state identity, and nothing in
    /// these ticks reads it.
    KeptOnly,
    /// The next tick overwrites it before anything reads it.
    Overwritten,
}

use Outcome::{KeptOnly, MovesCauses, MovesState, Overwritten, Refused};

type Edit = fn(&mut RuntimeState, &RuntimeState);

struct Probe {
    world: World,
    field: &'static str,
    /// The second argument is the donor state.
    damage: Edit,
    /// The second argument is the control state.
    repair: Edit,
    expected: Outcome,
}

macro_rules! probe {
    ($world:ident, $($path:ident).+, $expected:ident, $damage:expr) => {
        Probe {
            world: World::$world,
            field: stringify!($($path).+),
            damage: $damage,
            repair: |state, control| state.$($path).+ = control.$($path).+.clone(),
            expected: $expected,
        }
    };
}

/// An active set that differs from the given one and is still a valid region.
fn other_region(
    mut active: BTreeSet<ChartChunkCoord>,
    mut resident: BTreeSet<ChartChunkCoord>,
) -> (BTreeSet<ChartChunkCoord>, BTreeSet<ChartChunkCoord>) {
    if active.len() > 1 {
        active.pop_last();
    } else {
        let outside = ChartChunkCoord::new(SpatialChartId::new(1), ChunkCoord::new(7, 0, 0));
        active.insert(outside);
        resident.insert(outside);
    }
    (active, resident)
}

fn probes() -> Vec<Probe> {
    vec![
        probe!(Loop, mana, MovesState, |state, donor| state.mana =
            donor.mana.clone()),
        probe!(Loop, thermal_fields, MovesState, |state, donor| {
            state.thermal_fields = donor.thermal_fields.clone()
        }),
        probe!(Loop, thermal_active_region, Refused, |state, _| {
            let region = &state.thermal_active_region;
            let (active, resident) = other_region(
                region.active_chunks().clone(),
                region.resident_chunks().clone(),
            );
            state.thermal_active_region =
                ThermalActiveRegion::new(active, resident).expect("region");
        }),
        probe!(Loop, thermal_reservoirs, MovesState, |state, _| state
            .thermal_reservoirs
            .clear()),
        probe!(Loop, resolution, MovesState, |state, donor| {
            state.resolution = donor.resolution.clone()
        }),
        probe!(Loop, carrier_adapters, MovesState, |state, donor| {
            state.carrier_adapters = donor.carrier_adapters.clone()
        }),
        probe!(Loop, active_chunks, KeptOnly, |state, _| state
            .active_chunks
            .clear()),
        probe!(Loop, actors, MovesState, |state, _| state.actors.clear()),
        probe!(Loop, actor_ancestry, MovesCauses, |state, _| state
            .actor_ancestry
            .clear()),
        probe!(Loop, actor_objects, MovesState, |state, _| state
            .actor_objects
            .clear()),
        probe!(Loop, population_aggregates, MovesState, |state, _| {
            state.population_aggregates.clear()
        }),
        // No production path writes or reads it.
        probe!(Loop, aggregate_actor_pool, KeptOnly, |state, _| {
            let chunk = ChartChunkCoord::new(SpatialChartId::new(1), ChunkCoord::new(0, 0, 0));
            state.aggregate_actor_pool.insert(chunk, Vec::new());
        }),
        // Read only by genesis, which has finished.
        probe!(Loop, bootstrap, KeptOnly, |state, donor| state.bootstrap =
            donor.bootstrap.clone()),
        probe!(Loop, pattern_history, MovesState, |state, donor| {
            state.pattern_history = donor.pattern_history.clone()
        }),
        probe!(Loop, material_surfaces, Refused, |state, _| state
            .material_surfaces
            .clear()),
        probe!(
            Loop,
            pending_material_surface_changes,
            MovesState,
            |state, _| {
                if state.pending_material_surface_changes.is_empty() {
                    state.pending_material_surface_changes =
                        state.material_surfaces.keys().copied().collect();
                } else {
                    state.pending_material_surface_changes.clear();
                }
            }
        ),
        probe!(Inert, latest_physical_trace, MovesCauses, |state, _| {
            state.latest_physical_trace = TraceId::new(0)
        }),
        probe!(Inert, latest_mana_trace, MovesCauses, |state, _| {
            state.latest_mana_trace = Some(TraceId::new(0))
        }),
        // A source runs only at its own tick, which a completed tick is past.
        probe!(
            Sourced,
            executed_experiment_recipe_mana_sources,
            KeptOnly,
            |state, _| state.executed_experiment_recipe_mana_sources.clear()
        ),
        // Mirrors the scheduler clock, which the importer checks it against.
        probe!(Loop, advanced_through, Overwritten, |state, _| {
            state.advanced_through = SimulationTime::new(99)
        }),
        // Read at the next promotion, and none happens in these ticks.
        probe!(Loop, next_actor_id, KeptOnly, |state, _| state
            .next_actor_id =
            99),
        probe!(Rain, hydrology.fields, Refused, |state, donor| {
            state.hydrology.fields = donor.hydrology.fields.clone()
        }),
        probe!(Rain, hydrology.conveyance, Refused, |state, donor| {
            state.hydrology.conveyance = donor.hydrology.conveyance.clone()
        }),
        probe!(Rain, hydrology.boundaries, MovesState, |state, donor| {
            state.hydrology.boundaries = donor.hydrology.boundaries.clone()
        }),
        probe!(Rain, hydrology.metrics, MovesCauses, |state, donor| {
            state.hydrology.metrics = donor.hydrology.metrics.clone()
        }),
        // Only the digest and import validation read it.
        probe!(Rain, hydrology.active, KeptOnly, |state, _| {
            let region = &state.hydrology.active;
            let (active, resident) = other_region(
                region.active_chunks().clone(),
                region.resident_chunks().clone(),
            );
            state.hydrology.active = HydrologyActiveRegion::new(active, resident).expect("region");
        }),
        // The engine decides the level; the kept one decides whether a change
        // of representation is committed.
        probe!(Rain, hydrology.resolution, MovesState, |state, _| {
            for entry in state.hydrology.resolution.values_mut() {
                let level = u8::from(entry.level() == 0);
                *entry = HydrologyResolutionState::new(level, entry.last_change())
                    .expect("level zero or one");
            }
        }),
        probe!(Rain, hydrology.forcing, Refused, |state, _| state
            .hydrology
            .forcing
            .clear()),
        probe!(Rain, hydrology.registry, Refused, |state, donor| {
            state.hydrology.registry = donor.hydrology.registry.clone()
        }),
    ]
}

/// One world's snapshot at its resume tick and the undamaged run from it.
struct Baseline {
    data: RuntimeSnapshotData,
    control: Runtime,
    donor: Runtime,
}

fn baseline(world: World) -> Baseline {
    let mut runtime = Runtime::new(world.config(SEED)).expect("construction");
    if world.resume_at() > 0 {
        runtime.run_ticks(world.resume_at()).expect("prefix");
    }
    let data = runtime.export_snapshot_with_full_history().expect("export");
    let mut control = Runtime::from_snapshot(data.clone()).expect("resume");
    control.run_ticks(world.run_on()).expect("control");
    Baseline {
        data,
        control,
        donor: world.donor(),
    }
}

fn outcome(probe: &Probe, baseline: &Baseline) -> Outcome {
    let mut damaged = Runtime::from_snapshot(baseline.data.clone()).expect("resume");
    (probe.damage)(
        &mut damaged.lock_state().expect("state"),
        &baseline.donor.lock_state().expect("donor state"),
    );
    if damaged.run_ticks(probe.world.run_on()).is_err() {
        return Refused;
    }
    let control = baseline.control.lock_state().expect("control");
    let expected = continuation(&control);
    let mut damaged = damaged.lock_state().expect("state");
    let untouched = continuation(&damaged);
    (probe.repair)(&mut damaged, &control);
    if continuation(&damaged) != expected {
        MovesState
    } else if damaged.export_snapshot().traces != control.export_snapshot().traces {
        // `continuation` drops history, so a causal origin shows only here.
        MovesCauses
    } else if untouched != expected {
        KeptOnly
    } else {
        Overwritten
    }
}

#[test]
fn every_continuation_field_has_a_probe() {
    let probed: BTreeSet<String> = probes()
        .iter()
        .map(|probe| probe.field.replace(' ', ""))
        .collect();
    let declared: BTreeSet<String> = RUNTIME_STATE
        .iter()
        // Probed field by field through HYDROLOGY_STATE.
        .filter(|(name, _, _)| *name != "hydrology")
        .map(|(name, class, _)| ((*name).to_owned(), *class))
        .chain(
            HYDROLOGY_STATE
                .iter()
                .map(|(name, class, _)| (format!("hydrology.{name}"), *class)),
        )
        .filter(|(_, class)| *class == Class::Continuation)
        .map(|(name, _)| name)
        .collect();
    assert_eq!(probed, declared);
}

#[test]
fn each_continuation_field_does_what_is_recorded_for_it() {
    let mut baselines = BTreeMap::new();
    let mut wrong = Vec::new();
    for probe in probes() {
        let baseline = baselines
            .entry(probe.world)
            .or_insert_with(|| baseline(probe.world));
        let found = outcome(&probe, baseline);
        if found != probe.expected {
            wrong.push(format!(
                "{:?} {}: recorded {:?}, found {found:?}",
                probe.world, probe.field, probe.expected
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
