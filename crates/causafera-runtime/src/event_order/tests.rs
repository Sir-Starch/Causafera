use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use causafera_core::{CausalEventDagCause, CausalEventDagProposal, EventAddressV1, Phase};
use causafera_geography::{FluxBoundary, HydrologyBoundaryCondition};

use super::*;
use crate::digest_inventory::support_hydrology;
use crate::{Runtime, RuntimeConfig};

thread_local! {
    static HYDROLOGY_BATCHES: RefCell<Vec<Vec<CausalEventDagProposal>>> = const {
        RefCell::new(Vec::new())
    };
}

/// Called by the hydrology system, in test builds only, with each batch built.
pub(crate) fn capture_hydrology_batch(proposals: &[CausalEventDagProposal]) {
    HYDROLOGY_BATCHES.with_borrow_mut(|batches| batches.push(proposals.to_vec()));
}

fn worlds() -> Vec<(&'static str, RuntimeConfig, u64)> {
    let wet = support_hydrology::wet_runtime_config();
    let mut forced = support_hydrology::enabled_runtime_config();
    // Water arriving from outside and leaving to the sky, onto wet ground.
    forced.hydrology.bootstrap_parameters = wet.hydrology.bootstrap_parameters.clone();
    // Standing water that stays on the surface and can leave the region.
    let mut open = wet.clone();
    let parameters = open
        .hydrology
        .bootstrap_parameters
        .as_mut()
        .expect("the fixture is enabled");
    parameters.infiltration_rate_mm_per_second = 1;
    let outlet = FluxBoundary::Open {
        external_head_mm: -100_000,
        conductance_mm2_per_tick: 10_000,
    };
    parameters.default_boundary = HydrologyBoundaryCondition::new(outlet, outlet);
    vec![
        ("open", open, 6),
        ("wet", wet, 6),
        ("forced", forced, 6),
        ("loop", crate::benchmark::production_loop_config(1_705), 20),
    ]
}

#[test]
fn producers_are_the_scheduler_registrations() {
    let runtime = Runtime::new(support_hydrology::enabled_runtime_config()).expect("construction");
    let table = v10_ordering_table().expect("the table is unambiguous");
    let registered: BTreeSet<u32> = runtime
        .scheduler_registrations()
        .iter()
        .map(|registration| u32::try_from(registration.system_id).expect("small id"))
        .collect();
    let declared: BTreeSet<u32> = PRODUCERS
        .iter()
        .map(|producer| producer.0)
        .filter(|id| ![GENESIS_PRODUCER_ID, ADMISSION_PRODUCER_ID].contains(id))
        .collect();
    assert_eq!(registered, declared);

    for phase in Phase::ALL {
        // Registration order is execution order within a phase.
        let ranks: Vec<u32> = runtime
            .scheduler_registrations()
            .iter()
            .filter(|registration| registration.phase == phase)
            .map(|registration| {
                let id = u32::try_from(registration.system_id).expect("small id");
                let producer = PRODUCERS.iter().find(|producer| producer.0 == id);
                let producer = producer.expect("declared");
                assert_eq!(producer.1, phase, "producer {id}");
                producer.2
            })
            .collect();
        assert!(ranks.windows(2).all(|pair| pair[0] < pair[1]), "{phase:?}");
    }
    assert!(table != OrderingTable::new());
}

#[test]
fn every_event_kind_is_ranked_or_declared_derived() {
    let mut declared = BTreeMap::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).expect("sources") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        for line in std::fs::read_to_string(path).expect("source").lines() {
            let Some((head, value)) = line.split_once("_EVENT_KIND: u64 = ") else {
                continue;
            };
            let name = head.rsplit(' ').next().unwrap_or(head).to_owned();
            let value: u64 = value.trim_end_matches(';').parse().expect("literal kind");
            declared.insert(value, name);
        }
    }
    assert!(declared.len() > 20, "the scan found the constants");

    let mut ranked = BTreeSet::new();
    for producer in PRODUCERS {
        if [GENESIS_PRODUCER_ID, HYDROLOGY_PRODUCER_ID].contains(&producer.0) {
            continue;
        }
        for operation in producer.3 {
            assert!(
                ranked.insert(u64::from(operation.0)),
                "one scheduled producer per operation"
            );
        }
    }
    let genesis: BTreeSet<u64> = PRODUCERS
        .iter()
        .filter(|producer| producer.0 == GENESIS_PRODUCER_ID)
        .flat_map(|producer| producer.3.iter().map(|op| u64::from(op.0)))
        .collect();
    for (value, name) in &declared {
        let places = [
            ranked.contains(value) || genesis.contains(value),
            DERIVED_EVENT_KINDS.contains(value),
            HYDROLOGY_PROCESS_RANKED_EVENT_KINDS.contains(value),
        ];
        assert!(
            places.into_iter().filter(|held| *held).count() == 1,
            "{name}_EVENT_KIND = {value} needs exactly one classification"
        );
    }
}

/// Hydrology process kinds that only label receipts and never become events.
const RECEIPT_ONLY_PROCESSES: [u32; 8] = [
    process::PRECIPITATION,
    process::EXTERNAL_INFLOW,
    process::EVAPOTRANSPIRATION_SURFACE,
    process::EVAPOTRANSPIRATION_SOIL,
    process::SURFACE_LATERAL,
    process::GROUNDWATER_LATERAL,
    process::SURFACE_BOUNDARY_EXPORT,
    process::GROUNDWATER_BOUNDARY_EXPORT,
];

/// Process kinds of the aggregation nodes V10 replaces with cause sets.
const DERIVED_PROCESSES: [u32; 3] = [
    process::BATCH_AGGREGATE,
    process::COARSE_INPUT_LEAF,
    process::COARSE_INPUT_AGGREGATE,
];

#[test]
fn every_hydrology_process_is_ranked_receipt_only_or_derived() {
    let source = include_str!("../../../causafera-domains/src/hydrology/parameters.rs");
    let body = source
        .split_once("pub mod process {")
        .expect("the process module")
        .1
        .split_once("\n}")
        .expect("its closing brace")
        .0;
    let declared: BTreeSet<u32> = body
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("pub const ")?
                .split_once(": u32 = ")
        })
        .map(|(_, value)| value.trim_end_matches(';').parse().expect("literal"))
        .collect();
    let classified: Vec<u32> = HYDROLOGY_OPERATIONS
        .iter()
        .map(|operation| operation.0)
        .chain(RECEIPT_ONLY_PROCESSES)
        .chain(DERIVED_PROCESSES)
        .collect();
    let unique: BTreeSet<u32> = classified.iter().copied().collect();
    assert_eq!(classified.len(), unique.len(), "one classification each");
    assert_eq!(declared, unique);
}

fn producer_of(kind: u64) -> u32 {
    PRODUCERS
        .iter()
        .filter(|producer| ![GENESIS_PRODUCER_ID, HYDROLOGY_PRODUCER_ID].contains(&producer.0))
        .find(|producer| producer.3.iter().any(|op| u64::from(op.0) == kind))
        .unwrap_or_else(|| panic!("event kind {kind} has no producer"))
        .0
}

#[test]
fn recorded_same_tick_edges_follow_producer_order() {
    let table = v10_ordering_table().expect("table");
    let mut seen_producers = BTreeSet::new();
    let mut checked = 0_usize;
    for (name, config, ticks) in worlds() {
        let mut runtime = Runtime::new(config).expect("construction");
        runtime.run_ticks(ticks).expect("ticks");
        let export = runtime.export_snapshot_with_full_history().expect("export");

        // Ordinal is commit order within one producer's tick.
        let mut counts = BTreeMap::new();
        let mut addresses = BTreeMap::new();
        for event in &export.traces.events {
            let tick = event.time.raw();
            let kind = event.kind.raw();
            if DERIVED_EVENT_KINDS.contains(&kind) {
                continue;
            }
            let hydrology = tick > 0 && HYDROLOGY_PROCESS_RANKED_EVENT_KINDS.contains(&kind);
            let producer = if tick == 0 {
                GENESIS_PRODUCER_ID
            } else if hydrology {
                HYDROLOGY_PRODUCER_ID
            } else {
                producer_of(kind)
            };
            // The trace does not record hydrology's process, and only its
            // producer matters to an edge that crosses producers.
            let operation = if hydrology {
                process::CONSERVATION
            } else {
                u32::try_from(kind).expect("small kind")
            };
            let ordinal = counts.entry((tick, producer)).or_insert(0_u32);
            seen_producers.insert(producer);
            let address = EventAddressV1 {
                completed_tick: tick,
                stable_producer_id: producer,
                operation_schema_id: operation,
                stable_subject_id: 0,
                operation_ordinal: *ordinal,
                substage: 0,
            };
            *ordinal += 1;
            addresses.insert(event.trace_id, address);
        }
        for event in &export.traces.events {
            let Some(child) = addresses.get(&event.trace_id) else {
                continue;
            };
            for cause in &event.causes {
                let Some(parent) = addresses.get(cause) else {
                    continue;
                };
                // Hydrology's internal edges carry a substage the trace does not
                // record; the batch test below checks them.
                let hydrology = parent.stable_producer_id == HYDROLOGY_PRODUCER_ID
                    && child.stable_producer_id == HYDROLOGY_PRODUCER_ID;
                if parent.completed_tick != child.completed_tick || hydrology {
                    continue;
                }
                checked += 1;
                assert!(
                    table.order_key(*parent).expect("parent")
                        < table.order_key(*child).expect("child"),
                    "{name}: {parent:?} must precede {child:?}"
                );
            }
        }
    }
    assert!(checked > 0, "no same-tick edge was exercised");
    eprintln!("same-tick edges: {checked}; producers: {seen_producers:?}");
}

#[test]
fn recorded_hydrology_edges_follow_substage_and_microstage_order() {
    let ranks: BTreeMap<u32, u32> = HYDROLOGY_OPERATIONS.iter().copied().collect();
    let mut seen = BTreeSet::new();
    let mut violations = BTreeSet::new();
    for (_, config, ticks) in worlds() {
        HYDROLOGY_BATCHES.with_borrow_mut(Vec::clear);
        let mut runtime = Runtime::new(config).expect("construction");
        runtime.run_ticks(ticks).expect("ticks");
        for batch in HYDROLOGY_BATCHES.with_borrow_mut(std::mem::take) {
            let by_key: BTreeMap<_, _> = batch
                .iter()
                .map(|proposal| (proposal.key().clone(), proposal))
                .collect();
            for child in &batch {
                let child_kind = child.kind().raw();
                if DERIVED_EVENT_KINDS.contains(&child_kind) {
                    continue;
                }
                let child_process = child.key().process_kind();
                let child_place = (child.key().substage_ordinal(), ranks[&child_process]);
                seen.insert((child_place.0, child_process));

                // Walk through aggregation nodes to the operations behind them.
                let mut pending: Vec<_> = child.causes().to_vec();
                let mut visited = BTreeSet::new();
                while let Some(cause) = pending.pop() {
                    let CausalEventDagCause::Local(key) = cause else {
                        continue;
                    };
                    if !visited.insert(key.clone()) {
                        continue;
                    }
                    let parent = by_key[&key];
                    let kind = parent.kind().raw();
                    if DERIVED_EVENT_KINDS.contains(&kind) {
                        pending.extend_from_slice(parent.causes());
                        continue;
                    }
                    let process = parent.key().process_kind();
                    let place = (parent.key().substage_ordinal(), ranks[&process]);
                    if place >= child_place {
                        violations.insert((place.0, process, child_place.0, child_process));
                    }
                }
            }
        }
    }
    // A world that stops exercising a substage or operation proves nothing
    // about its rank.
    let substages: BTreeSet<u8> = seen.iter().map(|place| place.0).collect();
    assert_eq!(substages, BTreeSet::from([0, 1, 2, 3, 4, 5, 6, 7, 9]));
    let processes: BTreeSet<u32> = seen.iter().map(|place| place.1).collect();
    assert_eq!(processes, ranks.keys().copied().collect::<BTreeSet<_>>());
    assert!(
        violations.is_empty(),
        "(parent substage, parent process, child substage, child process): {violations:?}"
    );
}

/// A journal pins this digest, so a change to the registry is a deliberate one.
#[test]
fn the_trace_registry_digest_is_pinned() {
    let hex = super::v10_trace_registry_digest()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hex,
        "0ad6bc8bf532ceff448067c42541931e11fa4d14709d18a3e3694034989ae002"
    );
}
