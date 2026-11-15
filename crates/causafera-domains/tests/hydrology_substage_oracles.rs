//! Explicit numerical oracles of the legacy executor; these are not state digests.
mod support;

use std::fmt::Write;

use causafera_domains::{HydrologyError, HydrologyEvolutionModel, HydrologySubstageProjection};
use causafera_geography::{HydrologyCellKey, HydrologyFieldSet};
use support::{
    ChunkBuilder, Forcing, Ground, Scenario, boundary_map, cell, conveyance, edge, field_set,
    open_both, storage, terrain_from,
};

fn cases() -> Vec<(&'static str, HydrologyFieldSet, Scenario)> {
    let ground = Ground {
        infiltration_limit: 8,
        ..Ground::default()
    };
    let full = Ground {
        surface_capacity: 10,
        soil_capacity: 10,
        groundwater_capacity: 10,
        infiltration_limit: 8,
        ..Ground::default()
    };
    let vertical = field_set(vec![
        ChunkBuilder::new(0)
            .with(0, ground.build(), storage(100, 20, 10))
            .with(1, full.build(), storage(10, 10, 10))
            .build(),
    ]);
    let forcing = vec![
        Forcing::new(1, 1)
            .target(cell(0, 0), 1)
            .target(cell(0, 1), 1)
            .precipitation(11)
            .potential_et(17)
            .build(),
        Forcing::new(2, 1)
            .target(cell(0, 0), 1)
            .external_inflow(3)
            .potential_et(2)
            .build(),
    ];

    let routing_ground = Ground {
        surface_capacity: 10_000_000,
        soil_capacity: 10_000_000,
        groundwater_capacity: 10_000_000,
        infiltration_limit: 13,
        surface_conductance: 50_000,
        groundwater_conductance: 20_000,
        baseflow_threshold: 100,
        baseflow: (1, 3),
        ..Ground::default()
    };
    let routing = field_set(vec![
        ChunkBuilder::new(0)
            .with(31, routing_ground.build(), storage(2_000_000, 100, 800_000))
            .build(),
        ChunkBuilder::new(1)
            .with(0, routing_ground.build(), storage(900_000, 200, 300_000))
            .with(
                1,
                Ground {
                    surface_conductance: 30_000,
                    ..routing_ground
                }
                .build(),
                storage(500_000, 0, 100_000),
            )
            .build(),
    ]);
    let routing_scenario = Scenario::new(&[0, 1])
        .with_terrain(terrain_from(&[0, 1], |x, ordinal| {
            if x == 0 && ordinal == 31 { 20 } else { 0 }
        }))
        .with_conveyance(conveyance(vec![edge(
            cell(0, 31),
            cell(1, 0),
            40,
            100,
            (1, 4),
            30,
        )]))
        .with_boundaries(boundary_map(&[0, 1], |face| {
            if face.cell() == cell(1, 0) {
                open_both(-1_000, 100)
            } else {
                causafera_geography::HydrologyBoundaryCondition::CLOSED
            }
        }));

    let coarse_ground = Ground {
        surface_capacity: 1_000,
        soil_capacity: 1_000,
        groundwater_capacity: 1_000,
        infiltration_limit: 7,
        ..Ground::default()
    };
    let mut coarse = ChunkBuilder::new(0);
    for (ordinal, (s, soil, g)) in [66, 67, 98, 99].into_iter().zip([(20, 8, 4); 4]) {
        coarse = coarse.with(ordinal, coarse_ground.build(), storage(s, soil, g));
    }
    let coarse_forcing = [1, 2]
        .into_iter()
        .map(|id| {
            let mut f = Forcing::new(id, 1)
                .precipitation(7)
                .external_inflow(5)
                .potential_et(9);
            for ordinal in [66, 67, 98, 99] {
                f = f.target(cell(0, ordinal), 1);
            }
            f.build()
        })
        .collect();
    vec![
        (
            "vertical",
            vertical,
            Scenario::new(&[0]).with_forcing(forcing),
        ),
        ("seam-conveyance-boundary", routing, routing_scenario),
        (
            "coarse",
            field_set(vec![coarse.build()]),
            Scenario::new(&[0])
                .at_level(&[0], 1)
                .with_forcing(coarse_forcing),
        ),
    ]
}

fn key(k: HydrologyCellKey) -> String {
    let c = k.chunk();
    format!(
        "{} {} {} {} {}",
        c.chart.raw(),
        c.chunk.x,
        c.chunk.y,
        c.chunk.z,
        k.cell_ordinal()
    )
}

fn render(state: &HydrologyFieldSet, scenario: &Scenario) -> String {
    let expected = HydrologyEvolutionModel::propose(state, scenario.request(1)).unwrap();
    let mut rows = Vec::new();
    let actual =
        HydrologyEvolutionModel::propose_observed(state, scenario.request(1), |p| rows.push(p))
            .unwrap();
    assert_eq!(
        actual, expected,
        "diagnostics preserve every receipt, event and source reference"
    );
    assert_eq!(rows.len(), 9);
    assert_eq!(actual.conservation().residual(), 0);
    for cell in &rows[8].cells {
        assert_eq!(
            cell.storage,
            actual.after_state().cell(cell.key).unwrap().storage()
        );
    }
    for edge in &rows[8].edges {
        assert_eq!(
            edge.storage,
            actual.after_conveyance().edges()[&edge.key].storage()
        );
    }
    let initial: i128 = state
        .fields()
        .values()
        .flat_map(|f| f.cells())
        .map(|c| {
            let s = c.storage();
            i128::from(s.surface.get()) + i128::from(s.soil.get()) + i128::from(s.groundwater.get())
        })
        .sum::<i128>()
        + scenario
            .conveyance
            .edges()
            .values()
            .map(|e| i128::from(e.storage().get()))
            .sum::<i128>();
    let mut text = String::from("legacy-hydrology-numeric-v1\n");
    for (index, p) in rows.iter().enumerate() {
        assert_eq!(usize::from(p.substage), index + 1);
        assert_eq!(
            p.cells.len(),
            state.fields().len() * causafera_geography::SURFACE_CELL_COUNT
        );
        let keys: Vec<_> = p.cells.iter().map(|c| c.key).collect();
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        let stored: i128 = p
            .cells
            .iter()
            .map(|c| {
                i128::from(c.storage.surface.get())
                    + i128::from(c.storage.soil.get())
                    + i128::from(c.storage.groundwater.get())
            })
            .sum::<i128>()
            + p.edges
                .iter()
                .map(|e| i128::from(e.storage.get()))
                .sum::<i128>();
        assert_eq!(
            initial + p.accepted_precipitation + p.accepted_external_inflow,
            stored + p.accepted_evapotranspiration + p.boundary_exports,
            "substage {} water budget",
            p.substage
        );
        writeln!(
            text,
            "stage {} cells {} edges {} sources {} {} et {} exports {} pending {:?}",
            p.substage,
            p.cells.len(),
            p.edges.len(),
            p.accepted_precipitation,
            p.accepted_external_inflow,
            p.accepted_evapotranspiration,
            p.boundary_exports,
            p.pending_exports
                .iter()
                .map(|v| v.get())
                .collect::<Vec<_>>()
        )
        .unwrap();
        for c in &p.cells {
            if c.storage != causafera_geography::HydrologyCellStorage::ZERO
                || c.forcing_et_demand.get() != 0
            {
                writeln!(
                    text,
                    "cell {} {} {} {} {}",
                    key(c.key),
                    c.storage.surface.get(),
                    c.storage.soil.get(),
                    c.storage.groundwater.get(),
                    c.forcing_et_demand.get()
                )
                .unwrap();
            }
        }
        for e in &p.edges {
            writeln!(
                text,
                "edge {} -> {} {} {}",
                key(e.key.low()),
                key(e.key.high()),
                e.storage.get(),
                e.inlet_remaining.get()
            )
            .unwrap();
        }
    }
    // Pins the group arithmetic and all individual grants separately from causal identities.
    let mut inert_groups = 0;
    for c in actual.coarse_processes() {
        if c.raw_candidate == 0
            && c.summed_ceilings == 0
            && c.accepted_total == 0
            && c.members
                .iter()
                .all(|m| m.weight == 0 && m.ceiling == 0 && m.granted == 0)
        {
            inert_groups += 1;
            continue;
        }
        writeln!(
            text,
            "coarse {} {} {:?} {} {} {}",
            c.substage_ordinal,
            c.process_kind,
            c.forcing,
            c.raw_candidate,
            c.summed_ceilings,
            c.accepted_total
        )
        .unwrap();
        for m in &c.members {
            writeln!(
                text,
                "member {} {} {} {}",
                key(m.cell),
                m.weight,
                m.ceiling,
                m.granted
            )
            .unwrap();
        }
    }
    writeln!(text, "inert-coarse-groups {inert_groups}").unwrap();
    text
}

#[test]
fn every_substage_matches_explicit_legacy_numerical_goldens() {
    let goldens = [
        include_str!("goldens/hydrology-substages/vertical.txt"),
        include_str!("goldens/hydrology-substages/seam-conveyance-boundary.txt"),
        include_str!("goldens/hydrology-substages/coarse.txt"),
    ];
    for ((name, state, scenario), golden) in cases().into_iter().zip(goldens) {
        let text = render(&state, &scenario);
        assert_eq!(text, golden, "{name}");
    }
}

#[test]
fn forcing_input_order_preserves_substage_values() {
    for (_, state, mut scenario) in cases() {
        let expected = render(&state, &scenario);
        scenario.forcing.reverse();
        assert_eq!(render(&state, &scenario), expected);
    }
}

#[test]
fn vertical_golden_has_an_independently_calculated_budget() {
    let (_, state, scenario) = cases().remove(0);
    let mut stages = Vec::new();
    HydrologyEvolutionModel::propose_observed(&state, scenario.request(1), |p| stages.push(p))
        .unwrap();
    // 11 split equally gives 6/5; the full second cell rejects its five.
    // Three external units go to cell zero: 100 + 6 + 3 = 109.
    assert_eq!(stages[0].accepted_precipitation, 6);
    assert_eq!(stages[0].accepted_external_inflow, 3);
    assert_eq!(stages[0].cells[0].storage, storage(109, 20, 10));
    // Infiltration moves eight; floor((20 + 8)/4) moves seven to groundwater.
    assert_eq!(stages[1].cells[0].storage, storage(101, 28, 10));
    assert_eq!(stages[2].cells[0].storage, storage(101, 21, 17));
    // ET demand 17 splits 9/8, with two more at cell zero: 11 + 8 = 19.
    assert_eq!(stages[3].accepted_evapotranspiration, 19);
    assert_eq!(stages[8].cells[0].storage, storage(90, 21, 17));
    assert_eq!(stages[8].cells[1].storage, storage(2, 10, 10));
}

#[test]
fn an_observer_can_discard_or_edit_its_copies_without_changing_the_proposal() {
    for (_, state, scenario) in cases() {
        let expected = HydrologyEvolutionModel::propose(&state, scenario.request(1)).unwrap();
        let actual =
            HydrologyEvolutionModel::propose_observed(&state, scenario.request(1), |mut p| {
                p.cells.clear();
                p.edges.clear();
                p.pending_exports.clear();
            })
            .unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn a_rejected_proposal_emits_only_an_uncommitted_prefix() {
    let (_, state, scenario) = cases().remove(0);
    let mut request = scenario.request(1);
    request.limits.max_transfers_per_tick = 0;
    let mut stages = Vec::new();
    let before = state.clone();
    let result =
        HydrologyEvolutionModel::propose_observed(&state, request, |p| stages.push(p.substage));
    assert!(matches!(
        result,
        Err(HydrologyError::TransferLimitExceeded { .. })
    ));
    assert_eq!(stages, (1..=8).collect::<Vec<_>>());
    assert_eq!(state, before);
}

#[test]
fn observing_substages_preserves_the_complete_legacy_proposal() {
    let state = field_set(vec![
        ChunkBuilder::new(0)
            .with(0, Ground::default().build(), storage(100, 20, 10))
            .build(),
    ]);
    let scenario = Scenario::new(&[0]).with_forcing(vec![
        Forcing::new(1, 1)
            .target(cell(0, 0), 1)
            .precipitation(30)
            .potential_et(7)
            .build(),
    ]);
    let expected = HydrologyEvolutionModel::propose(&state, scenario.request(1)).unwrap();
    let before = state.clone();
    let mut projections = Vec::<HydrologySubstageProjection>::new();
    let actual = HydrologyEvolutionModel::propose_observed(&state, scenario.request(1), |p| {
        projections.push(p)
    })
    .unwrap();
    assert_eq!(state, before);
    assert_eq!(actual, expected);
    assert_eq!(
        projections.iter().map(|p| p.substage).collect::<Vec<_>>(),
        (1..=9).collect::<Vec<_>>()
    );
    assert_eq!(
        projections[8].cells[0].storage,
        actual.after_state().cell(cell(0, 0)).unwrap().storage()
    );
}

// A measured legacy limitation, not an accepted rule for a future solver (TODO-HYDRO-005).
#[test]
fn legacy_heterogeneous_coarse_forcing_rejection_is_a_negative_oracle() {
    let (_, _, scenario) = cases().pop().unwrap();
    let ground = Ground {
        surface_capacity: 1_000,
        soil_capacity: 1_000,
        groundwater_capacity: 1_000,
        infiltration_limit: 7,
        ..Ground::default()
    };
    let mut builder = ChunkBuilder::new(0);
    for (ordinal, (s, soil, g)) in
        [66, 67, 98, 99]
            .into_iter()
            .zip([(20, 3, 1), (0, 7, 8), (9, 10, 4), (17, 11, 2)])
    {
        builder = builder.with(ordinal, ground.build(), storage(s, soil, g));
    }
    let state = field_set(vec![builder.build()]);
    let before = state.clone();
    assert_eq!(
        HydrologyEvolutionModel::propose(&state, scenario.request(1)),
        Err(HydrologyError::AcceptedExceedsRequested)
    );
    let mut stages = Vec::new();
    assert_eq!(
        HydrologyEvolutionModel::propose_observed(&state, scenario.request(1), |p| stages
            .push(p.substage)),
        Err(HydrologyError::AcceptedExceedsRequested)
    );
    assert!(!stages.contains(&9));
    assert_eq!(state, before);
}
