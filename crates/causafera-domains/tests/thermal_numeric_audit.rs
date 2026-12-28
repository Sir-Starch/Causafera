//! The numeric thermal tick and the witnessed one are one implementation.

use std::collections::{BTreeMap, BTreeSet};

use causafera_domains::{
    ThermalActiveRegion, ThermalBoundaryBehavior, ThermalCellKey, ThermalCommittedTraces,
    ThermalEnergy, ThermalError, ThermalEvolutionRequest, ThermalField, ThermalFieldSet,
    ThermalInjectionProposal, ThermalMaterialSite, ThermalNumericTick, ThermalParameters,
    ThermalReservoir, ThermalReservoirId, ThermalReservoirSchedule,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId, TraceId};

fn chunk(x: i32) -> ChartChunkCoord {
    ChartChunkCoord::new(SpatialChartId::new(1), ChunkCoord::new(x, 0, 0))
}

fn energy(value: i64) -> ThermalEnergy {
    ThermalEnergy::new(value).unwrap()
}

fn fields(extent: u8, values: [Vec<i64>; 2]) -> ThermalFieldSet {
    let fields = values
        .into_iter()
        .zip(0..)
        .map(|(values, x)| {
            ThermalField::from_energy(
                chunk(x),
                extent,
                values.into_iter().map(energy).collect(),
                TraceId::new(1),
            )
            .unwrap()
        })
        .collect();
    ThermalFieldSet::new(fields, TraceId::new(2)).unwrap()
}

struct World {
    name: &'static str,
    fields: ThermalFieldSet,
    parameters: ThermalParameters,
    reservoirs: Vec<ThermalReservoir>,
    injections: Vec<ThermalInjectionProposal>,
    materials: BTreeMap<ThermalCellKey, ThermalMaterialSite>,
}

impl World {
    fn run<T>(&self, call: impl FnOnce(&ThermalFieldSet, ThermalEvolutionRequest<'_>) -> T) -> T {
        let chunks: BTreeSet<_> = self.fields.fields().keys().copied().collect();
        let active_region = ThermalActiveRegion::new(chunks.clone(), chunks).unwrap();
        call(
            &self.fields,
            ThermalEvolutionRequest {
                tick: 1,
                parameters: self.parameters,
                active_region: &active_region,
                boundary_behavior: ThermalBoundaryBehavior::NoFluxOutsideActiveRegion,
                reservoirs: &self.reservoirs,
                injections: &self.injections,
                materials: &self.materials,
            },
        )
    }
}

fn reservoir(id: u64, target: ThermalCellKey, budget: i64, amount: i64) -> ThermalReservoir {
    ThermalReservoir {
        id: ThermalReservoirId::new(id),
        target,
        budget: energy(budget),
        schedule: ThermalReservoirSchedule::PerTick(energy(amount)),
        bootstrap_trace: TraceId::new(3),
        last_change: TraceId::new(3),
    }
}

fn injection(id: u64, target: ThermalCellKey, amount: i64) -> ThermalInjectionProposal {
    ThermalInjectionProposal {
        reservoir_id: ThermalReservoirId::new(id),
        target,
        scheduled_amount: energy(amount),
    }
}

fn worlds() -> Vec<World> {
    // Two one-cell chunks: 120 in and floor(720 / 6) = 120 out leaves the hot
    // cell as it was.
    let hot = ThermalCellKey::new(chunk(0), 0);
    let passing = World {
        name: "passing",
        fields: fields(1, [vec![600], vec![0]]),
        parameters: ThermalParameters::new(10, 1, 60, 0, 1).unwrap(),
        reservoirs: vec![reservoir(1, hot, 1_000, 120)],
        injections: vec![injection(1, hot, 120)],
        materials: BTreeMap::new(),
    };
    let target = ThermalCellKey::new(chunk(1), 4);
    let mixed = World {
        name: "mixed",
        fields: fields(
            3,
            [
                (0..27).map(|cell| cell * 97 % 1_000).collect(),
                (0..27).map(|cell| cell * 31 % 700).collect(),
            ],
        ),
        parameters: ThermalParameters::new(1, 1, 60, 10, 50).unwrap(),
        reservoirs: vec![
            reservoir(1, target, 40, 100),
            reservoir(2, ThermalCellKey::new(chunk(0), 13), 500, 7),
        ],
        injections: vec![
            injection(1, target, 100),
            injection(2, ThermalCellKey::new(chunk(0), 13), 7),
        ],
        materials: [(0, 0), (5, 49), (13, 50), (26, 10)]
            .into_iter()
            .map(|(cell, retained)| {
                (
                    ThermalCellKey::new(chunk(0), cell),
                    ThermalMaterialSite {
                        retained_before: energy(retained),
                        last_exchange: None,
                    },
                )
            })
            .collect(),
    };
    let still = World {
        name: "still",
        fields: fields(3, [vec![50; 27], vec![50; 27]]),
        parameters: ThermalParameters::new(10, 1, 60, 0, 1).unwrap(),
        reservoirs: Vec::new(),
        injections: Vec::new(),
        materials: BTreeMap::new(),
    };
    vec![passing, mixed, still]
}

fn assert_agree(world: &World) -> ThermalNumericTick {
    let name = world.name;
    let witnessed = world
        .run(|fields, request| fields.propose_evolution(request))
        .expect("witnessed");
    let numeric = world
        .run(|fields, request| fields.advance_evolution(request))
        .expect("numeric");
    assert_eq!(&numeric.after_state, witnessed.after_state(), "{name}");
    assert_eq!(
        &numeric.conservation,
        witnessed.conservation_receipt(),
        "{name}"
    );
    assert_eq!(
        &numeric.reservoir_budgets_after,
        witnessed.reservoir_budgets_after(),
        "{name}"
    );
    assert_eq!(
        &numeric.material_retained_after,
        witnessed.material_retained_after(),
        "{name}"
    );
    let changed: Vec<_> = witnessed
        .cell_changes()
        .iter()
        .map(|change| (change.cell, change.before))
        .collect();
    assert_eq!(numeric.changed_cells, changed, "{name}");

    let accepted = |record: &causafera_domains::ThermalReservoirTransferRecord| {
        record.accepted_injection != ThermalEnergy::ZERO
    };
    let mut injected: Vec<_> = witnessed
        .transfer_receipts()
        .iter()
        .flat_map(|receipt| &receipt.reservoirs)
        .filter(|record| accepted(record))
        .map(|record| record.id)
        .collect();
    injected.sort_unstable();
    assert_eq!(numeric.injecting_reservoirs, injected, "{name}");

    let passed: Vec<_> = witnessed
        .transfer_receipts()
        .iter()
        .filter(|receipt| !changed.iter().any(|(cell, _)| *cell == receipt.cell))
        .filter(|receipt| receipt.reservoirs.iter().any(accepted))
        .map(|receipt| {
            (
                receipt.cell,
                receipt.pre_state,
                receipt
                    .reservoirs
                    .iter()
                    .filter(|record| accepted(record))
                    .map(|record| record.id)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let found: Vec<_> = numeric
        .passed_through
        .iter()
        .map(|cell| (cell.cell, cell.pre_state, cell.reservoirs.clone()))
        .collect();
    assert_eq!(found, passed, "{name}");

    let exchanges: Vec<_> = witnessed
        .transfer_receipts()
        .iter()
        .filter_map(|receipt| receipt.material.map(|material| (receipt.cell, material)))
        .collect();
    assert_eq!(numeric.material_exchanges, exchanges, "{name}");

    // Both ways of anchoring the next state agree, given the same event names.
    let cell_traces: Vec<_> = (0..changed.len())
        .map(|index| TraceId::new(1_000 + index as u64))
        .collect();
    let reservoir_traces: BTreeMap<_, _> = injected
        .iter()
        .map(|&id| (id, TraceId::new(100 + id.raw())))
        .collect();
    let conservation_trace = TraceId::new(99_999);
    let mut anchored = witnessed.after_state().clone();
    anchored.install_committed_traces(ThermalCommittedTraces {
        changes: witnessed.cell_changes(),
        receipts: witnessed.transfer_receipts(),
        cell_traces: &changed
            .iter()
            .map(|&(cell, _)| cell)
            .zip(cell_traces.iter().copied())
            .collect(),
        reservoir_traces: &reservoir_traces,
        conservation_trace,
    });
    let mut installed = numeric.clone();
    installed
        .install_committed_traces(&cell_traces, &reservoir_traces, conservation_trace)
        .expect("anchored");
    assert_eq!(installed.after_state, anchored, "{name}");
    numeric
}

#[test]
fn the_numeric_tick_matches_the_witnessed_tick_across_ticks() {
    let mut passed = 0;
    let mut exchanged = 0;
    for mut world in worlds() {
        for _ in 0..5 {
            let numeric = assert_agree(&world);
            passed += numeric.passed_through.len();
            exchanged += numeric.material_exchanges.len();
            for reservoir in &mut world.reservoirs {
                reservoir.budget = numeric.reservoir_budgets_after[&reservoir.id];
            }
            for (cell, site) in &mut world.materials {
                if let Some(retained) = numeric.material_retained_after.get(cell) {
                    site.retained_before = *retained;
                }
            }
            world.fields = numeric.after_state;
        }
    }
    assert!(passed > 0, "no injection passed through a cell");
    assert!(exchanged > 0, "no material exchanged energy");
}

#[test]
fn both_refuse_the_same_inputs() {
    let mut world = worlds().remove(0);
    world.injections.push(world.injections[0]);
    let witnessed = world.run(|fields, request| fields.propose_evolution(request));
    let numeric = world.run(|fields, request| fields.advance_evolution(request));
    assert_eq!(
        witnessed.err(),
        Some(ThermalError::DuplicateInjectionProposal)
    );
    assert_eq!(
        numeric.err(),
        Some(ThermalError::DuplicateInjectionProposal)
    );
}
