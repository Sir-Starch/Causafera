//! The numeric tick and the witnessed tick are one implementation: without
//! witnesses it must reach the same water, the same refusals and the same last
//! changes.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use causafera_core::CausalEventProposalKey;
use causafera_domains::{
    HydrologyBucket, HydrologyEvolutionModel, HydrologyEvolutionProposal, HydrologyNumericTick,
    HydrologyOrigin, process, substage,
};
use causafera_geography::{HydrologyCarrierKey, HydrologyFieldSet};
use support::{
    ChunkBuilder, Forcing, Ground, Scenario, boundary_map, cell, conveyance, edge, field_set,
    open_both, oracle_cases, storage, terrain_from,
};

/// An edge that never releases, so that what fills it stays its last change:
/// surface inflow in one, baseflow in the other. Both at once would let the
/// first spend the whole inlet.
fn sealed_edge_cases() -> Vec<(&'static str, HydrologyFieldSet, Scenario)> {
    let ground = Ground {
        surface_capacity: 10_000_000,
        groundwater_capacity: 10_000_000,
        surface_conductance: 50_000,
        baseflow_threshold: 100,
        baseflow: (1, 3),
        ..Ground::default()
    };
    [("surface-inflow", 2_000_000, 0), ("baseflow", 0, 800_000)]
        .into_iter()
        .map(|(name, surface, groundwater)| {
            let state = field_set(vec![
                ChunkBuilder::new(0)
                    .with(31, ground.build(), storage(surface, 0, groundwater))
                    .build(),
                ChunkBuilder::new(1)
                    .with(0, ground.build(), storage(0, 0, 0))
                    .build(),
            ]);
            let scenario = Scenario::new(&[0, 1])
                .with_terrain(terrain_from(&[0, 1], |x, ordinal| {
                    if x == 0 && ordinal == 31 { 20 } else { 0 }
                }))
                .with_conveyance(conveyance(vec![edge(
                    cell(0, 31),
                    cell(1, 0),
                    40,
                    1_000_000,
                    (0, 1),
                    30_000,
                )]));
            (name, state, scenario)
        })
        .collect()
}

/// Sloping ground that holds little or nothing, open at its edge: heads ask for
/// water from cells that have none, which the witnessed tick records as refused
/// transfers and the numeric tick only has to count.
fn dry_cases() -> Vec<(&'static str, HydrologyFieldSet, Scenario)> {
    let ground = Ground {
        surface_capacity: 10_000_000,
        soil_capacity: 10_000_000,
        groundwater_capacity: 10_000_000,
        surface_conductance: 50_000,
        groundwater_conductance: 20_000,
        ..Ground::default()
    };
    let slope = || {
        terrain_from(&[0, 1], |x, ordinal| {
            ((x * 32 + i32::from(ordinal % 32)) % 7) * 10
        })
    };
    let chunks = |wet: u64| {
        field_set(vec![
            ChunkBuilder::new(0)
                .with(31, ground.build(), storage(wet, wet / 2, wet / 3))
                .build(),
            ChunkBuilder::new(1)
                .with(0, ground.build(), storage(0, 0, 0))
                .build(),
        ])
    };
    let mut cases = Vec::new();
    for (name, wet, level) in [
        ("dry", 0, 0),
        ("one-wet-cell", 3_000_000, 0),
        ("dry-coarse", 0, 2),
        ("one-wet-cell-coarse", 3_000_000, 2),
    ] {
        let mut scenario = Scenario::new(&[0, 1])
            .with_terrain(slope())
            .with_boundaries(boundary_map(&[0, 1], |_| open_both(-1_000, 100)));
        if level > 0 {
            scenario = scenario.at_level(&[0, 1], level);
        }
        cases.push((name, chunks(wet), scenario));
    }
    cases
}

fn cases() -> Vec<(&'static str, HydrologyFieldSet, Scenario)> {
    let mut cases = oracle_cases();
    cases.extend(sealed_edge_cases());
    cases.extend(dry_cases());
    cases
}

fn key(origin: HydrologyOrigin, carrier: HydrologyCarrierKey) -> CausalEventProposalKey {
    CausalEventProposalKey::new(origin.substage, origin.process_kind, &carrier.encode(), 0)
        .expect("a carrier key fits a proposal key")
}

/// What the runtime would anchor each changed bucket to, read from the
/// witnesses: the last change recorded for it.
fn witnessed_anchors(
    proposal: &HydrologyEvolutionProposal,
) -> BTreeMap<(Vec<u8>, u8), CausalEventProposalKey> {
    let mut anchors = BTreeMap::new();
    for change in proposal.cell_changes() {
        anchors.insert(
            (
                HydrologyCarrierKey::Cell(change.cell).encode(),
                change.bucket.tag(),
            ),
            change.settlement_event.clone(),
        );
    }
    for settlement in proposal.forcing_settlements() {
        anchors.insert(
            (
                HydrologyCarrierKey::Cell(settlement.cell).encode(),
                HydrologyBucket::ForcingInput.tag(),
            ),
            settlement.settlement_event.clone(),
        );
    }
    for change in proposal.edge_changes() {
        anchors.insert(
            (
                HydrologyCarrierKey::Edge(change.edge).encode(),
                HydrologyBucket::Conveyance.tag(),
            ),
            change.settlement_event.clone(),
        );
    }
    anchors
}

fn numeric_anchors(tick: &HydrologyNumericTick) -> BTreeMap<(Vec<u8>, u8), CausalEventProposalKey> {
    let cells = tick.cell_origins.iter().map(|(cell, bucket, origin)| {
        let carrier = HydrologyCarrierKey::Cell(*cell);
        ((carrier.encode(), bucket.tag()), key(*origin, carrier))
    });
    let edges = tick.edge_origins.iter().map(|(edge, origin)| {
        let carrier = HydrologyCarrierKey::Edge(*edge);
        (
            (carrier.encode(), HydrologyBucket::Conveyance.tag()),
            key(*origin, carrier),
        )
    });
    cells.chain(edges).collect()
}

fn assert_agree(
    name: &str,
    witnessed: &HydrologyEvolutionProposal,
    numeric: &HydrologyNumericTick,
) {
    assert_eq!(numeric.tick, witnessed.tick(), "{name}");
    assert_eq!(numeric.batch_sequence, witnessed.batch_sequence(), "{name}");
    assert_eq!(&numeric.after_state, witnessed.after_state(), "{name}");
    assert_eq!(
        &numeric.after_conveyance,
        witnessed.after_conveyance(),
        "{name}"
    );
    assert_eq!(
        numeric.applied_forcing,
        witnessed.applied_forcing(),
        "{name}"
    );
    assert_eq!(&numeric.conservation, witnessed.conservation(), "{name}");
    assert_eq!(
        numeric.transfer_count,
        witnessed.transfer_receipts().len(),
        "{name}"
    );
    assert_eq!(
        numeric.forcing_accounts.len(),
        witnessed.forcing_settlements().len(),
        "{name}"
    );
    for (account, settlement) in numeric
        .forcing_accounts
        .iter()
        .zip(witnessed.forcing_settlements())
    {
        assert_eq!(account.cell, settlement.cell, "{name}");
        assert_eq!(account.allocations, settlement.allocations, "{name}");
        assert_eq!(
            account.accepted_source, settlement.accepted_source,
            "{name}"
        );
        assert_eq!(
            account.rejected_source, settlement.rejected_source,
            "{name}"
        );
        assert_eq!(account.accepted_et, settlement.accepted_et, "{name}");
        assert_eq!(account.unmet_et, settlement.unmet_et, "{name}");
        assert_eq!(
            account.fingerprint_before, settlement.fingerprint_before,
            "{name}"
        );
        assert_eq!(
            account.fingerprint_after, settlement.fingerprint_after,
            "{name}"
        );
    }
    assert_eq!(
        numeric_anchors(numeric),
        witnessed_anchors(witnessed),
        "{name}"
    );
}

#[test]
fn the_numeric_tick_matches_the_witnessed_tick() {
    for (name, state, scenario) in cases() {
        let witnessed =
            HydrologyEvolutionModel::propose(&state, scenario.request(1)).expect("witnessed");
        let numeric =
            HydrologyEvolutionModel::advance(&state, scenario.request(1)).expect("numeric");
        assert_agree(name, &witnessed, &numeric);
    }
}

#[test]
fn they_stay_together_across_ticks() {
    for (name, mut state, mut scenario) in cases() {
        // Forcing is scheduled for tick 1; later ticks only move what it left.
        for tick in 1..=4 {
            let witnessed = HydrologyEvolutionModel::propose(&state, scenario.request(tick))
                .expect("witnessed");
            let numeric =
                HydrologyEvolutionModel::advance(&state, scenario.request(tick)).expect("numeric");
            assert_agree(name, &witnessed, &numeric);
            state = numeric.after_state;
            scenario.conveyance = numeric.after_conveyance;
            scenario.forcing.clear();
        }
    }
}

#[test]
fn every_substage_reaches_the_same_values() {
    for (name, state, scenario) in cases() {
        let mut witnessed = Vec::new();
        HydrologyEvolutionModel::propose_observed(&state, scenario.request(1), |stage| {
            witnessed.push(stage)
        })
        .expect("witnessed");
        let mut numeric = Vec::new();
        HydrologyEvolutionModel::advance_observed(&state, scenario.request(1), |stage| {
            numeric.push(stage)
        })
        .expect("numeric");
        assert_eq!(numeric, witnessed, "{name}");
    }
}

#[test]
fn both_refuse_the_same_inputs_the_same_way() {
    // The heterogeneous coarse forcing V9 rejects (TODO-HYDRO-005).
    let (_, _, scenario) = oracle_cases().pop().expect("the coarse case");
    let mut uneven = ChunkBuilder::new(0);
    for (ordinal, capacity) in [(66, 1_000), (67, 1_000), (98, 1_000), (99, 21)] {
        let ground = Ground {
            surface_capacity: capacity,
            infiltration_limit: 7,
            ..Ground::default()
        };
        uneven = uneven.with(ordinal, ground.build(), storage(20, 8, 4));
    }
    let state = field_set(vec![uneven.build()]);
    let witnessed = HydrologyEvolutionModel::propose(&state, scenario.request(1));
    let numeric = HydrologyEvolutionModel::advance(&state, scenario.request(1));
    assert_eq!(numeric.err(), witnessed.err());

    for (name, state, scenario) in cases() {
        // A forcing record for another tick.
        if !scenario.forcing.is_empty() {
            let witnessed = HydrologyEvolutionModel::propose(&state, scenario.request(2));
            let numeric = HydrologyEvolutionModel::advance(&state, scenario.request(2));
            assert!(witnessed.is_err(), "{name}");
            assert_eq!(numeric.err(), witnessed.err(), "{name}");
        }
        // One transfer fewer than the tick needs.
        let needed = HydrologyEvolutionModel::advance(&state, scenario.request(1))
            .expect("numeric")
            .transfer_count;
        let mut request = scenario.request(1);
        request.limits.max_transfers_per_tick = needed - 1;
        let witnessed = HydrologyEvolutionModel::propose(&state, request);
        let numeric = HydrologyEvolutionModel::advance(&state, request);
        assert!(witnessed.is_err(), "{name}");
        assert_eq!(numeric.err(), witnessed.err(), "{name}");
    }
}

/// V9 records a cell's forcing settlement after the later vertical substages, so
/// its surface anchor names the rain even when infiltration moved the surface
/// afterwards. The numeric tick has to keep that.
#[test]
fn a_rained_on_surface_stays_anchored_to_its_settlement() {
    let ground = Ground {
        infiltration_limit: 8,
        ..Ground::default()
    };
    let state = field_set(vec![
        ChunkBuilder::new(0)
            .with(0, ground.build(), storage(100, 20, 10))
            .build(),
    ]);
    let scenario = Scenario::new(&[0]).with_forcing(vec![
        Forcing::new(1, 1)
            .target(cell(0, 0), 1)
            .precipitation(11)
            .build(),
    ]);
    let numeric = HydrologyEvolutionModel::advance(&state, scenario.request(1)).expect("numeric");
    let origin = |bucket| {
        numeric
            .cell_origins
            .iter()
            .find(|(at, found, _)| *at == cell(0, 0) && *found == bucket)
            .map(|(_, _, origin)| *origin)
    };
    assert_eq!(
        origin(HydrologyBucket::Soil).map(|origin| origin.substage),
        Some(substage::PERCOLATION)
    );
    assert_eq!(
        origin(HydrologyBucket::Surface),
        Some(HydrologyOrigin {
            substage: substage::FORCING,
            process_kind: process::FORCING_SETTLEMENT,
        })
    );
}

/// Equivalence over scenarios that never take a path proves nothing about it.
#[test]
fn the_scenarios_reach_every_path_that_changes_a_value() {
    let mut operations = BTreeSet::new();
    let mut coarse = 0;
    let mut exported = 0;
    for (_, mut state, mut scenario) in cases() {
        for tick in 1..=4 {
            let witnessed = HydrologyEvolutionModel::propose(&state, scenario.request(tick))
                .expect("witnessed");
            coarse += witnessed.coarse_processes().len();
            exported += witnessed.conservation().boundary_exports();
            let numeric =
                HydrologyEvolutionModel::advance(&state, scenario.request(tick)).expect("numeric");
            operations.extend(numeric.cell_origins.iter().map(|(_, _, origin)| *origin));
            operations.extend(numeric.edge_origins.iter().map(|(_, origin)| *origin));
            state = numeric.after_state;
            scenario.conveyance = numeric.after_conveyance;
            scenario.forcing.clear();
        }
    }
    assert!(coarse > 0, "no coarse process ran");
    assert!(exported > 0, "nothing left the world");
    let found: Vec<(u8, u32)> = operations
        .into_iter()
        .map(|origin| (origin.substage, origin.process_kind))
        .collect();
    let mut expected = vec![
        (substage::FORCING, process::FORCING_SETTLEMENT),
        (substage::INFILTRATION, process::INFILTRATION),
        (substage::PERCOLATION, process::PERCOLATION),
        (substage::EVAPOTRANSPIRATION, process::EVAPOTRANSPIRATION),
        (substage::SURFACE_ROUTING, process::SURFACE_ROUTING),
        (substage::SURFACE_ROUTING, process::CONVEYANCE_INFLOW),
        (substage::GROUNDWATER_ROUTING, process::GROUNDWATER_ROUTING),
        (substage::GROUNDWATER_ROUTING, process::BASEFLOW),
        (substage::CONVEYANCE_ROUTING, process::CONVEYANCE_RELEASE),
        (substage::CONVEYANCE_ROUTING, process::CONVEYANCE_SETTLEMENT),
    ];
    expected.sort_unstable();
    assert_eq!(found, expected);
}

/// The dry cases are worth nothing unless the witnessed tick really does refuse
/// transfers there.
#[test]
fn dry_ground_is_asked_for_water_and_gives_none() {
    for (name, state, scenario) in dry_cases() {
        let witnessed =
            HydrologyEvolutionModel::propose(&state, scenario.request(1)).expect("witnessed");
        let refused = witnessed
            .transfer_receipts()
            .iter()
            .filter(|receipt| !receipt.requested().is_zero() && receipt.accepted().is_zero())
            .count();
        assert!(refused > 100, "{name}: {refused}");
    }
}
