//! A V10 session must compute exactly what a V9 session computes, causes
//! included, while reading nothing from history.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use causafera_core::{
    CausalEffect, CausalHistoryReader, CausalTarget, CausalTraceStore, HistoryAnchor,
    HistoryAnchorFields, HistoryDurability, HistoryError, HistoryFrontier, HistoryPage,
    HistoryQuery, HistoryRecord, OwnedCausalRecord, Phase, StateFingerprint,
};
use causafera_domains::HydrologyBucket;
use causafera_geography::HydrologyCarrierKey;
use causafera_observer_wire::{
    decode_scoped_runtime_summary, decode_scoped_world_snapshot, encode_scoped_runtime_summary,
    encode_scoped_world_snapshot,
};
use causafera_types::{
    ChartChunkCoord, ChunkCoord, EventId, EventKindId, SimulationTime, StateObjectKindId,
    StatePropertyId, TraceId,
};

use super::*;
use crate::benchmark::production_loop_config;
use crate::digest_inventory::support_hydrology;
use crate::{
    EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1, ExperimentRecipeManaSource,
    ExperimentRecipeManaSourceRecipe, Runtime, RuntimeConfig,
};

fn sourced(mut config: RuntimeConfig) -> RuntimeConfig {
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
            policy_schema_id: EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1,
        }],
        recipe_budget: 500,
    };
    config
}

/// Every continuation and recipe field, with each causal reference written as
/// the address it stands for. Evidence and telemetry, which the V9→V10
/// contract lets differ, are named and dropped: a new field fails to compile
/// here until someone says which it is.
fn projection(state: &RuntimeState, address: &dyn Fn(TraceId) -> String) -> Vec<String> {
    let RuntimeState {
        config,
        // How references are held, and V9's persistence of them.
        traces: _,
        history: _,
        tick_history: _,
        tick_undo: _,
        mana,
        thermal_fields,
        thermal_active_region,
        // Derived evidence.
        thermal_boundary_records: _,
        thermal_reservoirs,
        thermal_parameters,
        pending_thermal_injections,
        hydrology,
        thermal_receipts: _,
        thermal_conservation_receipts: _,
        resolution,
        resolution_policy,
        carrier_adapters,
        active_chunks,
        actors,
        actor_ancestry,
        actor_objects,
        population_aggregates,
        aggregate_actor_pool,
        bootstrap,
        actor_action_bounds,
        pending_samples,
        pattern_history,
        material_surfaces,
        pending_material_surface_changes,
        material_surface_transitions: _,
        material_surface_gate_transitions: _,
        material_surface_thermal_transitions: _,
        latest_physical_trace,
        latest_mana_trace,
        executed_experiment_recipe_mana_sources,
        advanced_through,
        // Telemetry.
        physical_events: _,
        mana_cell_changes: _,
        mana_physical_effects: _,
        resolution_changes: _,
        resolution_transitions: _,
        perceived_actor_features: _,
        subjective_actor_objects: _,
        actor_actions_committed: _,
        actor_actions_rejected: _,
        population_births: _,
        population_deaths: _,
        population_movements: _,
        actor_promotions: _,
        actor_demotions: _,
        material_activity_events: _,
        next_actor_id,
        last_mana_changes: _,
        physical_scan_count: _,
        failure,
        // How this process computes; holds no references.
        field_workers: _,
        kept_digests: _,
    } = state;
    let crate::HydrologyRuntimeState {
        enabled,
        fields,
        conveyance,
        boundaries,
        metrics,
        active,
        resolution: hydrology_resolution,
        resolution_policy: hydrology_resolution_policy,
        forcing,
        registry,
        // Allocates V9 aggregation nodes, which V10 does not have.
        next_node_id: _,
        receipts: _,
        conservation_receipts: _,
        retained_batches: _,
    } = hydrology;
    let mut sections = Vec::new();
    macro_rules! section {
        ($($value:ident),+) => {$(
            sections.push(format!("{} = {:?}", stringify!($value), $value));
        )+};
    }
    section!(
        config,
        mana,
        thermal_fields,
        thermal_active_region,
        thermal_reservoirs,
        thermal_parameters,
        pending_thermal_injections,
        enabled,
        fields,
        conveyance,
        boundaries,
        metrics,
        active,
        hydrology_resolution,
        hydrology_resolution_policy,
        forcing,
        registry,
        resolution,
        resolution_policy,
        carrier_adapters,
        active_chunks,
        actors,
        actor_ancestry,
        actor_objects,
        population_aggregates,
        aggregate_actor_pool,
        bootstrap,
        actor_action_bounds,
        pending_samples,
        pattern_history,
        material_surfaces,
        pending_material_surface_changes,
        latest_physical_trace,
        latest_mana_trace,
        executed_experiment_recipe_mana_sources,
        advanced_through,
        next_actor_id,
        failure
    );
    sections
        .into_iter()
        .map(|section| addressed(&section, address))
        .collect()
}

fn addressed(section: &str, address: &dyn Fn(TraceId) -> String) -> String {
    const OPEN: &str = "TraceId(";
    let mut out = String::with_capacity(section.len());
    let mut rest = section;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        rest = &rest[at + OPEN.len()..];
        let close = rest.find(')').expect("a closed identifier");
        let raw = rest[..close].parse().expect("a numeric identifier");
        out.push_str(&address(TraceId::new(raw)));
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// The one value V9 and V10 define differently: V9's forcing settlement
/// fingerprint covers the origin's trace ID, which in V10 is a run-local handle.
fn without_forcing_input(sections: &[String]) -> Vec<String> {
    const OPEN: &str = "forcing_input_fingerprint: StateFingerprint([";
    sections
        .iter()
        .map(|section| {
            let mut pieces = section.split(OPEN);
            let mut out = pieces.next().unwrap_or_default().to_owned();
            for piece in pieces {
                let (_, rest) = piece.split_once("])").expect("a closed fingerprint");
                out.push_str(rest);
            }
            out
        })
        .collect()
}

fn assert_same_sections(tick: u64, name: &str, expected: &[String], found: &[String]) {
    assert_eq!(expected.len(), found.len());
    for (expected, found) in expected.iter().zip(found) {
        if expected != found {
            let at = expected
                .bytes()
                .zip(found.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| expected.len().min(found.len()));
            let from = at.saturating_sub(160);
            panic!(
                "{name}, tick {tick}:\nV9  …{}\nV10 …{}",
                &expected[from..(at + 160).min(expected.len())],
                &found[from..(at + 160).min(found.len())],
            );
        }
    }
}

/// A store that fails the moment anything asks it for a record.
#[derive(Debug)]
struct SealedHistory {
    events: u64,
    sealed: AtomicBool,
}

impl SealedHistory {
    fn refuse(&self) {
        assert!(
            !self.sealed.load(Ordering::SeqCst),
            "a V10 tick read causal history"
        );
    }
}

impl CausalHistoryReader for SealedHistory {
    fn anchor(&self) -> Result<HistoryAnchor, HistoryError> {
        self.refuse();
        let last = self.events - 1;
        HistoryAnchor::new(HistoryAnchorFields {
            namespace: [0x51; 16],
            logical_generation: 1,
            durable_generation: 0,
            checkpoint_digest: [0; 32],
            frontier: HistoryFrontier::new(
                self.events,
                EventId::new(last),
                TraceId::new(last),
                SimulationTime::new(0),
            ),
            logical_digest: [0x52; 32],
            storage_root: [0; 32],
            physical_digest_schema: crate::CURRENT_DIGEST_SCHEMA_VERSION.raw(),
            history_digest_schema: crate::CURRENT_DIGEST_SCHEMA_VERSION.raw(),
            evidence_manifest_digest: [0; 32],
            durability: HistoryDurability::GroupCommit {
                max_ticks: 32,
                max_wall_time_ms: 250,
            },
        })
    }

    fn event(&self, trace_id: TraceId) -> Result<Option<OwnedCausalRecord>, HistoryError> {
        self.refuse();
        OwnedCausalRecord::new(
            trace_id.raw(),
            EventId::new(trace_id.raw()),
            trace_id,
            SimulationTime::new(0),
            Phase::Physics,
            EventKindId::new(1),
            Vec::new(),
            vec![
                CausalEffect::new(
                    CausalTarget::new(StateObjectKindId::new(1), 0, StatePropertyId::new(1)),
                    StateFingerprint::new([0; 32]),
                    StateFingerprint::new([1; 32]),
                )
                .expect("effect"),
            ],
        )
        .map(Some)
    }

    fn event_by_id(&self, event_id: EventId) -> Result<Option<OwnedCausalRecord>, HistoryError> {
        self.event(TraceId::new(event_id.raw()))
    }

    fn records(&self, _query: HistoryQuery) -> Result<HistoryPage<HistoryRecord>, HistoryError> {
        self.refuse();
        Err(HistoryError::ArithmeticOverflow)
    }
}

/// Replaces the genesis store with one that may not be read.
fn seal_history(runtime: &Runtime) {
    let mut state = runtime.state.lock().expect("state");
    let history = Arc::new(SealedHistory {
        events: state.traces.next_trace_id(),
        sealed: AtomicBool::new(false),
    });
    let store = CausalTraceStore::with_cold_reader(history.clone(), 1 << 20, Vec::new())
        .expect("sealed store");
    *state.traces.store_mut() = store;
    history.sealed.store(true, Ordering::SeqCst);
}

fn advance(runtime: &mut Runtime, ticks: u64) -> Result<(), RuntimeError> {
    (0..ticks).try_for_each(|_| runtime.advance_tick().map(drop))
}

/// Runs V9, V10 with full audit and V10 without audit side by side and compares
/// their continuations after every tick.
fn assert_v10_matches_v9(name: &str, config: RuntimeConfig, ticks: u64) {
    let mut legacy = Runtime::new(config.clone()).expect("V9");
    let mut full = Runtime::new_continuation(config.clone(), AuditTap::Full).expect("full");
    let mut none = Runtime::new_continuation(config, AuditTap::None).expect("none");
    seal_history(&none);
    for tick in 0..=ticks {
        if tick > 0 {
            legacy.tick().expect("V9 tick");
            full.advance_tick().expect("audited tick");
            none.advance_tick().expect("unaudited tick");
        }
        let legacy = legacy.state.lock().expect("state");
        let full = full.state.lock().expect("state");
        let none = none.state.lock().expect("state");
        // The audited session stores what V9 stores, under the same numbers, so
        // its table names V9's references too.
        assert_eq!(legacy.traces.next_trace_id(), full.traces.next_trace_id());
        let name_in = |state: &RuntimeState, trace| {
            format!("{:?}", state.traces.address(trace).expect("a held handle"))
        };
        let expected = without_forcing_input(&projection(&legacy, &|trace| name_in(&full, trace)));
        assert!(
            expected
                .iter()
                .any(|section| section.contains("EventAddressV1"))
        );
        let audited = projection(&full, &|trace| name_in(&full, trace));
        assert_same_sections(tick, name, &expected, &without_forcing_input(&audited));
        let unaudited = projection(&none, &|trace| name_in(&none, trace));
        assert_same_sections(tick, name, &audited, &unaudited);
    }
}

#[test]
fn a_v10_run_of_the_production_loop_matches_v9() {
    assert_v10_matches_v9("loop", sourced(production_loop_config(7)), 8);
}

/// The loop run compared above reaches every link from contact to action, so
/// its equality with V9 is not the equality of two idle runs.
#[test]
fn the_compared_loop_run_reaches_from_contact_to_action() {
    let config = sourced(production_loop_config(7));
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).expect("V10");
    for _ in 0..8 {
        runtime.advance_tick().expect("tick");
    }
    let state = runtime.state.lock().expect("state");
    assert!(state.mana_physical_effects > 0, "mana acts on matter");
    assert!(
        state.material_surfaces.values().any(|surface| {
            surface.contact_count > 0
                && surface.condition > i64::try_from(surface.contact_count).unwrap() + 1
        }),
        "what mana did is on the surface that was touched"
    );
    assert!(state.perceived_actor_features > 0, "it is perceived");
    assert!(
        state
            .actors
            .values()
            .any(|actor| actor.subjective_scene.is_some()),
        "a scene is built from it"
    );
    assert!(state.actor_actions_committed > 0, "and acted on");
}

#[test]
fn a_v10_wet_run_matches_v9() {
    assert_v10_matches_v9("wet", sourced(support_hydrology::wet_runtime_config()), 6);
}

#[test]
fn a_v10_benchmark_run_matches_v9() {
    for forced in [true, false] {
        assert_v10_matches_v9(
            "benchmark",
            crate::hydrology_benchmark_config(0, crate::ActiveChunkShape::Line, forced, true),
            9,
        );
    }
}

#[test]
fn a_v10_rained_on_run_matches_v9() {
    // Forcing arrives on tick three, so settlements and unforced ticks both occur.
    assert_v10_matches_v9(
        "rain",
        sourced(support_hydrology::enabled_runtime_config()),
        6,
    );
}

/// The two hydrology worlds above are only worth comparing if they take the
/// paths that differ most: level changes and grouped evaluation.
#[test]
fn the_compared_hydrology_worlds_change_resolution() {
    let mut runtime = Runtime::new_continuation(
        sourced(support_hydrology::wet_runtime_config()),
        AuditTap::Full,
    )
    .expect("full");
    advance(&mut runtime, 6).expect("run");
    let state = runtime.state.lock().expect("state");
    let mut counts = [0_usize; 2];
    for raw in 0..state.traces.next_trace_id() {
        let event = state
            .traces
            .event(TraceId::new(raw))
            .expect("readable")
            .expect("stored");
        if event.time().raw() == 0 {
            continue;
        }
        counts[0] += usize::from(event.kind().raw() == crate::HYDROLOGY_REPRESENTATION_EVENT_KIND);
        counts[1] += usize::from(event.kind().raw() == crate::HYDROLOGY_COARSE_PROCESS_EVENT_KIND);
    }
    assert!(counts.iter().all(|&count| count > 0), "{counts:?}");
}

#[test]
fn every_address_of_a_run_is_unique_and_ordered_by_the_frozen_table() {
    let mut runtime = Runtime::new_continuation(
        sourced(support_hydrology::wet_runtime_config()),
        AuditTap::Full,
    )
    .expect("full");
    advance(&mut runtime, 3).expect("run");
    let state = runtime.state.lock().expect("state");
    let order = crate::v10_ordering_table().expect("ordering table");
    let mut seen = BTreeSet::new();
    let mut ticked = 0;
    for raw in 0..state.traces.next_trace_id() {
        let address = state.traces.address(TraceId::new(raw)).expect("held");
        assert!(seen.insert(address), "{address:?} names two events");
        // Hydrology's V9 aggregation events are not V10 operations.
        let event = state
            .traces
            .event(TraceId::new(raw))
            .expect("readable")
            .expect("stored");
        if address.completed_tick == 0 || crate::DERIVED_EVENT_KINDS.contains(&event.kind().raw()) {
            continue;
        }
        order.order_key(address).expect("a registered operation");
        ticked += 1;
    }
    assert!(ticked > 1_000);
}

#[test]
fn an_unaudited_tick_builds_no_witnesses() {
    let config = sourced(production_loop_config(7));
    let witnesses = |tap| {
        let mut runtime = Runtime::new_continuation(config.clone(), tap).expect("V10");
        advance(&mut runtime, 3).expect("run");
        let state = runtime.state.lock().expect("state");
        [
            state.thermal_receipts.values().map(Vec::len).sum::<usize>(),
            state.thermal_boundary_records.len(),
        ]
    };
    assert!(witnesses(AuditTap::Full).iter().all(|&count| count > 0));
    assert_eq!(witnesses(AuditTap::None), [0, 0]);
}

#[test]
fn an_unaudited_hydrology_tick_builds_no_witnesses() {
    let witnesses = |tap| {
        let mut runtime =
            Runtime::new_continuation(support_hydrology::wet_runtime_config(), tap).expect("V10");
        let genesis_node = runtime.hydrology_state().next_node_id;
        advance(&mut runtime, 2).expect("run");
        let hydrology = runtime.hydrology_state();
        [
            hydrology.receipts.values().map(Vec::len).sum::<usize>(),
            usize::try_from(hydrology.next_node_id - genesis_node).expect("nodes"),
        ]
    };
    assert!(witnesses(AuditTap::Full).iter().all(|&count| count > 0));
    assert_eq!(witnesses(AuditTap::None), [0, 0]);
}

#[test]
fn a_refused_v10_tick_leaves_nothing_behind() {
    for tap in [AuditTap::Full, AuditTap::None] {
        let config = sourced(support_hydrology::wet_runtime_config());
        let mut control = Runtime::new_continuation(config.clone(), tap).expect("control");
        let mut runtime = Runtime::new_continuation(config, tap).expect("refused");
        advance(&mut control, 2).expect("run");
        advance(&mut runtime, 2).expect("run");
        let snapshot = |runtime: &Runtime| {
            let state = runtime.state.lock().expect("state");
            let next = state.traces.next_trace_id();
            let sections = projection(&state, &|trace| {
                format!("{:?}", state.traces.address(trace).expect("a held handle"))
            });
            (next, sections)
        };
        let before = snapshot(&runtime);

        // Hydrology runs last, so every other domain has committed by the time
        // it refuses a level its policy no longer admits.
        let policy = {
            let mut state = runtime.state.lock().expect("state");
            let policy = state.hydrology.resolution_policy;
            state.hydrology.resolution_policy.max_level = 0;
            policy
        };
        runtime
            .advance_tick()
            .expect_err("the policy admits no level");
        {
            let mut state = runtime.state.lock().expect("state");
            state.hydrology.resolution_policy = policy;
        }
        let after = snapshot(&runtime);
        assert_eq!(before.0, after.0, "{tap:?}: a refused tick kept handles");
        assert_same_sections(2, "refused", &before.1, &after.1);

        // The retried ticks take the same names as in the run never refused.
        advance(&mut control, 2).expect("run");
        advance(&mut runtime, 2).expect("retry");
        let (expected, retried) = (snapshot(&control), snapshot(&runtime));
        assert_eq!(expected.0, retried.0, "{tap:?}");
        assert_same_sections(4, "retried", &expected.1, &retried.1);
    }
}

/// An audit that cannot record a tick refuses the whole tick: the records the
/// earlier systems had already appended leave with it.
#[test]
fn a_failing_audit_cancels_the_tick_whole() {
    let config = sourced(support_hydrology::wet_runtime_config());
    let mut control = Runtime::new_continuation(config.clone(), AuditTap::Full).expect("control");
    let mut runtime = Runtime::new_continuation(config, AuditTap::Full).expect("refused");
    advance(&mut control, 2).expect("run");
    advance(&mut runtime, 2).expect("run");
    let snapshot = |runtime: &Runtime| {
        let state = runtime.state.lock().expect("state");
        let counts = (state.traces.next_trace_id(), state.traces.len());
        let sections = projection(&state, &|trace| {
            format!("{:?}", state.traces.address(trace).expect("a held handle"))
        });
        (counts, sections)
    };
    let before = snapshot(&runtime);

    {
        let mut state = runtime.state.lock().expect("state");
        // Room for a few more records, far fewer than one wet tick appends.
        let budget = state.traces.hot_bytes() + 4_096;
        state.traces.store_mut().set_hot_budget(budget);
    }
    runtime.advance_tick().expect_err("the audit is full");
    {
        let mut state = runtime.state.lock().expect("state");
        state.traces.store_mut().set_hot_budget(usize::MAX);
    }
    let after = snapshot(&runtime);
    assert_eq!(before.0, after.0, "a refused tick kept handles or records");
    assert_same_sections(2, "refused", &before.1, &after.1);

    advance(&mut control, 2).expect("run");
    advance(&mut runtime, 2).expect("retry");
    let (expected, retried) = (snapshot(&control), snapshot(&runtime));
    assert_eq!(expected.0, retried.0);
    assert_same_sections(4, "retried", &expected.1, &retried.1);
}

/// Everything a later tick can read, with each reference named by its address.
fn continued(runtime: &Runtime) -> Vec<String> {
    let state = runtime.state.lock().expect("state");
    projection(&state, &|trace| {
        format!("{:?}", state.traces.address(trace).expect("a held handle"))
    })
}

/// Saves a run after `before` ticks, resumes it from the pages alone, and
/// requires both to stay equal for `after` more.
fn assert_resumes_exactly(name: &str, config: RuntimeConfig, before: u64, after: u64) {
    let mut original = Runtime::new_continuation(config, AuditTap::None).expect("V10");
    advance(&mut original, before).expect("run");
    let pages = original.continuation_pages().expect("pages");
    let mut resumed = Runtime::from_continuation_pages(&pages).expect("resumes");
    assert_eq!(resumed.current_time(), original.current_time(), "{name}");
    assert_eq!(
        resumed.continuation_pages().expect("pages"),
        pages,
        "{name}: saving what was loaded changed it"
    );
    assert_same_sections(before, name, &continued(&original), &continued(&resumed));

    for tick in before + 1..=before + after {
        original.advance_tick().expect("original");
        resumed.advance_tick().expect("resumed");
        assert_same_sections(tick, name, &continued(&original), &continued(&resumed));
        assert_eq!(
            resumed.continuation_root().expect("root"),
            original.continuation_root().expect("root"),
            "{name} tick {tick}"
        );
    }
}

#[test]
fn a_resumed_production_loop_continues_exactly() {
    assert_resumes_exactly("production loop", sourced(production_loop_config(7)), 3, 5);
}

#[test]
fn a_resumed_wet_world_continues_exactly() {
    assert_resumes_exactly(
        "wet",
        sourced(support_hydrology::wet_runtime_config()),
        3,
        3,
    );
}

#[test]
fn a_resumed_world_still_gets_its_pending_rain() {
    // The forcing is due at tick 3, after the save.
    assert_resumes_exactly("rain", support_hydrology::enabled_runtime_config(), 2, 4);
}

#[test]
fn a_resumed_genesis_continues_exactly() {
    assert_resumes_exactly("genesis", sourced(production_loop_config(7)), 0, 3);
}

/// Handles are numbered by what a continuation refers to, so a session resumed
/// at another tick numbers them differently. Nothing it saves may depend on that.
#[test]
fn a_resume_from_any_tick_reaches_the_same_pages() {
    const TICKS: u64 = 8;
    for (name, config) in [
        ("production loop", sourced(production_loop_config(7))),
        ("wet", sourced(support_hydrology::wet_runtime_config())),
        ("rain", support_hydrology::enabled_runtime_config()),
        (
            "benchmark",
            crate::hydrology_benchmark_config(0, crate::ActiveChunkShape::Line, true, true),
        ),
    ] {
        let mut whole = Runtime::new_continuation(config, AuditTap::None).expect("V10");
        let mut pages = vec![whole.continuation_pages().expect("pages")];
        for _ in 0..TICKS {
            whole.advance_tick().expect("run");
            pages.push(whole.continuation_pages().expect("pages"));
        }
        for from in 0..TICKS as usize {
            let mut resumed = Runtime::from_continuation_pages(&pages[from]).expect("resumes");
            for (tick, expected) in pages.iter().enumerate().skip(from + 1) {
                resumed.advance_tick().expect("resumed");
                assert!(
                    resumed.continuation_pages().expect("pages") == *expected,
                    "{name}: resumed at tick {from}, differs at tick {tick}"
                );
            }
        }
    }
}

/// The audit tap is not part of the continuation, so it cannot show in it.
#[test]
fn both_taps_write_the_same_continuation_pages() {
    for config in [
        sourced(production_loop_config(7)),
        sourced(support_hydrology::wet_runtime_config()),
        support_hydrology::enabled_runtime_config(),
    ] {
        let mut full = Runtime::new_continuation(config.clone(), AuditTap::Full).expect("full");
        let mut none = Runtime::new_continuation(config, AuditTap::None).expect("none");
        for tick in 0..=5_u64 {
            let full_pages = full.continuation_pages().expect("pages");
            let none_pages = none.continuation_pages().expect("pages");
            let keys = |pages: &[causafera_persistence::Page]| {
                pages.iter().map(|page| page.key).collect::<Vec<_>>()
            };
            assert_eq!(keys(&full_pages), keys(&none_pages), "tick {tick}");
            let different = full_pages
                .iter()
                .zip(&none_pages)
                .filter(|(full, none)| full != none)
                .map(|(full, _)| full.key.domain_schema)
                .collect::<Vec<_>>();
            assert!(different.is_empty(), "tick {tick}: sections {different:?}");
            full.advance_tick().expect("full");
            none.advance_tick().expect("none");
        }
    }
}

#[test]
fn a_page_set_that_is_incomplete_or_rearranged_is_refused() {
    let mut runtime =
        Runtime::new_continuation(sourced(production_loop_config(7)), AuditTap::None).expect("V10");
    advance(&mut runtime, 2).expect("run");
    let pages = runtime.continuation_pages().expect("pages");

    for missing in 0..pages.len() {
        let mut partial = pages.clone();
        let removed = partial.remove(missing);
        // The experiment manifest is the one optional section.
        assert!(
            Runtime::from_continuation_pages(&partial).is_err(),
            "without section {}",
            removed.key.domain_schema
        );
    }
    let mut twice = pages.clone();
    twice.push(pages[0].clone());
    assert!(Runtime::from_continuation_pages(&twice).is_err(), "twice");
    let mut moved = pages.clone();
    moved[0].key.page_ordinal = 1;
    assert!(Runtime::from_continuation_pages(&moved).is_err(), "moved");
    let mut revised = pages.clone();
    revised[0].schema_version += 1;
    assert!(
        Runtime::from_continuation_pages(&revised).is_err(),
        "revised"
    );
    let mut shortened = pages.clone();
    let last = shortened.len() - 1;
    shortened[last].payload.pop();
    assert!(
        Runtime::from_continuation_pages(&shortened).is_err(),
        "shortened"
    );
}

/// Damaged input is refused, or is itself the canonical form of what it loads
/// as. Nothing is silently repaired, and nothing panics.
#[test]
fn a_damaged_page_set_is_refused_or_means_exactly_what_it_says() {
    let mut runtime =
        Runtime::new_continuation(sourced(production_loop_config(7)), AuditTap::None).expect("V10");
    advance(&mut runtime, 3).expect("run");
    let pages = runtime.continuation_pages().expect("pages");

    let mut refused = 0_u32;
    let mut accepted = 0_u32;
    for index in 0..pages.len() {
        let length = pages[index].payload.len();
        // About sixty positions spread over each page, both ends included.
        let step = (length / 60).max(1);
        for position in (0..length).step_by(step).chain([length - 1]) {
            let mut damaged = pages.clone();
            damaged[index].payload[position] ^= 1;
            match Runtime::from_continuation_pages(&damaged) {
                Ok(loaded) => {
                    accepted += 1;
                    let written = loaded.continuation_pages().expect("pages");
                    assert!(
                        damaged.iter().all(|page| written.contains(page)),
                        "section {} byte {position} was repaired",
                        damaged[index].key.domain_schema
                    );
                }
                Err(_) => refused += 1,
            }
        }
    }
    assert!(refused > accepted, "{refused} refused, {accepted} accepted");
}

#[test]
fn a_v10_session_saved_to_a_directory_reopens_from_its_root() {
    let directory = std::env::temp_dir().join(format!(
        "causafera-continuation-store-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    let mut runtime =
        Runtime::new_continuation(sourced(production_loop_config(7)), AuditTap::None).expect("V10");
    advance(&mut runtime, 2).expect("run");
    let first = runtime.save_continuation(&directory).expect("saves");
    assert_eq!(first.root, runtime.continuation_root().expect("root"));
    let resumed = Runtime::open_continuation(&directory, first.root).expect("opens");
    assert_same_sections(2, "stored", &continued(&runtime), &continued(&resumed));

    advance(&mut runtime, 1).expect("run");
    let second = runtime.save_continuation(&directory).expect("saves");
    assert_ne!(second.root, first.root);
    assert!(second.reused_pages > 0, "{second:?}");
    // The earlier save is still complete.
    let earlier = Runtime::open_continuation(&directory, first.root).expect("opens");
    assert_eq!(earlier.current_time(), resumed.current_time());
    std::fs::remove_dir_all(&directory).expect("removes");
}

/// Hydrology's parameters that never change have pages of their own, and its
/// per-cell state is paged by chunk, apart from the origins.
#[test]
fn a_tick_leaves_hydrology_parameter_pages_alone() {
    let config = crate::hydrology_benchmark_config(1, crate::ActiveChunkShape::Area, true, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).expect("V10");
    let hydrology = |runtime: &Runtime| {
        runtime
            .continuation_pages()
            .expect("pages")
            .into_iter()
            .filter(|page| page.key.domain_schema == u32::from(crate::HYDROLOGY_SECTION_ID))
            .map(|page| (page.key, page.digest()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    advance(&mut runtime, 1).expect("run");
    let before = hydrology(&runtime);
    advance(&mut runtime, 1).expect("run");
    let after = hydrology(&runtime);

    let chunks = runtime
        .state
        .lock()
        .expect("state")
        .hydrology
        .fields
        .fields()
        .len();
    assert_eq!(chunks, 9);
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
    let unchanged = before
        .iter()
        .filter(|(key, digest)| after[key] == **digest)
        .count();
    // Substrate for each chunk, boundaries and the object registry at least.
    assert!(
        unchanged >= chunks + 2,
        "only {unchanged} of {}",
        before.len()
    );
    let per_chunk = before
        .keys()
        .filter(|key| key.stable_partition != 0 || key.chart != 0);
    assert!(per_chunk.count() >= 3 * chunks, "cells are paged by chunk");
}

#[test]
fn a_page_set_without_one_chunk_or_its_edges_is_refused() {
    let config = crate::hydrology_benchmark_config(1, crate::ActiveChunkShape::Area, true, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).expect("V10");
    advance(&mut runtime, 1).expect("run");
    let pages = runtime.continuation_pages().expect("pages");
    let groups = pages
        .iter()
        .filter(|page| page.key.chart != 0 || page.key.stable_partition != 0)
        .map(|page| {
            (
                page.key.chart,
                page.key.stable_partition,
                page.key.page_ordinal,
            )
        })
        .collect::<BTreeSet<_>>();
    assert!(!groups.is_empty());

    for group in groups {
        let of_group = |page: &causafera_persistence::Page| {
            (
                page.key.chart,
                page.key.stable_partition,
                page.key.page_ordinal,
            ) == group
        };
        let without = pages
            .iter()
            .filter(|page| !of_group(page))
            .cloned()
            .collect::<Vec<_>>();
        assert!(
            Runtime::from_continuation_pages(&without).is_err(),
            "without every page of {group:?}"
        );
        // Each kind of the chunk on its own, and both edge pages together.
        let kinds = pages
            .iter()
            .filter(|page| of_group(page))
            .map(|page| page.key.page_kind)
            .collect::<Vec<_>>();
        let edges = kinds
            .iter()
            .copied()
            .filter(|kind| *kind >= 7)
            .collect::<Vec<_>>();
        if !edges.is_empty() {
            let without = pages
                .iter()
                .filter(|page| !(of_group(page) && edges.contains(&page.key.page_kind)))
                .cloned()
                .collect::<Vec<_>>();
            assert!(
                Runtime::from_continuation_pages(&without).is_err(),
                "without the edges of {group:?}"
            );
        }
    }
}

/// A witness names events by address only, so it cannot depend on where the
/// session that built it started.
#[test]
fn witnesses_of_a_tick_do_not_depend_on_where_the_session_resumed() {
    const TICKS: u64 = 6;
    for (name, config) in [
        ("production loop", sourced(production_loop_config(7))),
        ("wet", sourced(support_hydrology::wet_runtime_config())),
        ("rain", support_hydrology::enabled_runtime_config()),
        (
            "benchmark",
            crate::hydrology_benchmark_config(0, crate::ActiveChunkShape::Line, true, true),
        ),
    ] {
        let mut whole = Runtime::new_continuation(config, AuditTap::None).expect("V10");
        let mut pages = vec![whole.continuation_pages().expect("pages")];
        let mut witnesses = Vec::new();
        for _ in 0..TICKS {
            witnesses.push(whole.advance_tick_witnessed().expect("witnessed"));
            pages.push(whole.continuation_pages().expect("pages"));
        }
        assert!(witnesses.iter().all(|tick| !tick.is_empty()), "{name}");
        for from in 0..TICKS as usize {
            let mut resumed = Runtime::from_continuation_pages(&pages[from]).expect("resumes");
            let replayed = resumed.advance_tick_witnessed().expect("witnessed");
            assert_eq!(replayed.len(), witnesses[from].len(), "{name} from {from}");
            for (found, expected) in replayed.iter().zip(&witnesses[from]) {
                assert_eq!(found, expected, "{name} from {from}");
            }
            assert_eq!(
                resumed.continuation_pages().expect("pages"),
                pages[from + 1],
                "{name}: witnessing changed what was committed"
            );
        }
    }
}

/// A dense batch numbers its events by their position among its keys, so
/// nothing else may issue a hydrology address in its tick.
#[test]
fn one_dense_hydrology_batch_is_committed_in_a_tick() {
    let config = sourced(support_hydrology::wet_runtime_config());
    let runtime = Runtime::new_continuation(config, AuditTap::None).expect("V10");
    let mut state = runtime.state.lock().expect("state");
    let keys = [super::DenseKey::new(1, 1, b"a", 0).expect("a short carrier")];
    let time = SimulationTime::new(1);
    let workers = causafera_domains::HydrologyWorkers::sequential();
    state
        .traces
        .commit_hydrology_dense(time, &keys, &workers)
        .expect("the first batch");
    assert!(
        state
            .traces
            .commit_hydrology_dense(time, &keys, &workers)
            .is_err()
    );
}

/// Witnessing a tick is a way of looking at it.
#[test]
fn a_witnessed_tick_commits_what_an_unwitnessed_one_does() {
    let config = sourced(support_hydrology::wet_runtime_config());
    let mut plain = Runtime::new_continuation(config.clone(), AuditTap::None).expect("V10");
    let mut watched = Runtime::new_continuation(config, AuditTap::None).expect("V10");
    for tick in 1..=6_u64 {
        plain.advance_tick().expect("plain");
        if tick % 2 == 0 {
            watched.advance_tick_witnessed().expect("witnessed");
        } else {
            watched.advance_tick().expect("plain");
        }
        assert_eq!(
            watched.continuation_root().expect("root"),
            plain.continuation_root().expect("root"),
            "tick {tick}"
        );
    }
}

/// The eagerly recorded history, with aggregation events replaced by what they
/// aggregate, is the witnesses: the same events with the same causes and the
/// same effects, fingerprints included.
#[test]
fn witnesses_are_the_events_the_full_audit_records() {
    fn behind(state: &RuntimeState, trace: TraceId, out: &mut BTreeSet<TraceId>) {
        let record = state
            .traces
            .event(trace)
            .expect("read")
            .expect("an audited session keeps every record");
        if crate::event_order::DERIVED_EVENT_KINDS.contains(&record.kind().raw()) {
            for &cause in record.causes() {
                behind(state, cause, out);
            }
        } else {
            out.insert(trace);
        }
    }

    for (name, config, ticks) in [
        ("production loop", sourced(production_loop_config(7)), 6_u64),
        ("wet", sourced(support_hydrology::wet_runtime_config()), 6),
        ("rain", support_hydrology::enabled_runtime_config(), 6),
        (
            "nine wet chunks",
            crate::hydrology_benchmark_config(1, crate::ActiveChunkShape::Area, true, true),
            // A full audit of this many cells is slow.
            2,
        ),
    ] {
        let mut full = Runtime::new_continuation(config.clone(), AuditTap::Full).expect("full");
        let mut watched = Runtime::new_continuation(config, AuditTap::None).expect("V10");
        for tick in 1..=ticks {
            let first = full.state.lock().expect("state").traces.next_trace_id();
            full.advance_tick().expect("full");
            let witnesses = watched.advance_tick_witnessed().expect("witnessed");
            let state = full.state.lock().expect("state");
            let address = |trace| state.traces.address(trace).expect("an address");
            let mut expected = Vec::new();
            for raw in first..state.traces.next_trace_id() {
                let record = state
                    .traces
                    .event(TraceId::new(raw))
                    .expect("read")
                    .expect("recorded");
                if crate::event_order::DERIVED_EVENT_KINDS.contains(&record.kind().raw()) {
                    continue;
                }
                let mut causes = BTreeSet::new();
                for &cause in record.causes() {
                    behind(&state, cause, &mut causes);
                }
                let mut causes = causes.into_iter().map(address).collect::<Vec<_>>();
                causes.sort_unstable();
                expected.push(crate::Witness {
                    address: address(TraceId::new(raw)),
                    phase: record.phase(),
                    kind: record.kind(),
                    causes,
                    effects: record.effects().to_vec(),
                });
            }
            expected.sort_by_key(|witness| witness.address);
            assert_eq!(witnesses.len(), expected.len(), "{name} tick {tick}");
            for (found, expected) in witnesses.iter().zip(&expected) {
                assert_eq!(found, expected, "{name} tick {tick}");
            }
        }
    }
}

/// A replayed tick's evidence is what the eager session retains, with every
/// reference turned into the address of the same event.
#[test]
fn evidence_is_what_the_full_audit_session_retains() {
    // Claims seen of each kind, so that no comparison passes by being empty.
    let mut seen = BTreeMap::<&str, usize>::new();
    for (name, config, ticks) in [
        ("production loop", sourced(production_loop_config(7)), 6_u64),
        ("wet", sourced(support_hydrology::wet_runtime_config()), 6),
        ("rain", support_hydrology::enabled_runtime_config(), 6),
        (
            "nine wet chunks",
            crate::hydrology_benchmark_config(1, crate::ActiveChunkShape::Area, true, true),
            2,
        ),
    ] {
        let mut full = Runtime::new_continuation(config.clone(), AuditTap::Full).expect("full");
        let mut watched = Runtime::new_continuation(config, AuditTap::None).expect("V10");
        for tick in 1..=ticks {
            let first = full.state.lock().expect("state").traces.next_trace_id();
            full.advance_tick().expect("full");
            let (witnesses, evidence) = watched.advance_tick_evidenced().expect("evidenced");
            let at = format!("{name} tick {tick}");
            let state = full.state.lock().expect("state");
            let address = |trace| state.traces.address(trace).expect("an address");
            let witnessed = witnesses
                .iter()
                .map(|witness| witness.address)
                .collect::<BTreeSet<_>>();
            let this_tick = |trace: TraceId| trace.raw() >= first;

            let batch = state
                .hydrology
                .receipts
                .last_key_value()
                .filter(|(trace, _)| this_tick(**trace));
            let receipts = batch.map_or(&[][..], |(_, receipts)| receipts);
            assert_eq!(evidence.hydrology_transfers.len(), receipts.len(), "{at}");
            let mut moved = BTreeMap::<_, BTreeSet<_>>::new();
            for (found, receipt) in evidence.hydrology_transfers.iter().zip(receipts) {
                assert_eq!(
                    (found.process_kind, found.source, found.source_bucket),
                    (
                        receipt.process_kind(),
                        receipt.source(),
                        receipt.source_bucket()
                    ),
                    "{at}"
                );
                assert_eq!(
                    (found.target, found.target_bucket),
                    (receipt.target(), receipt.target_bucket()),
                    "{at}"
                );
                assert_eq!(
                    [
                        found.requested,
                        found.accepted,
                        found.unaccepted,
                        found.source_before,
                        found.source_after,
                        found.target_before,
                        found.target_after,
                    ],
                    [
                        receipt.requested(),
                        receipt.accepted(),
                        receipt.unaccepted(),
                        receipt.source_before(),
                        receipt.source_after(),
                        receipt.target_before(),
                        receipt.target_after(),
                    ],
                    "{at}"
                );
                let mut causes = receipt
                    .causal_parents()
                    .iter()
                    .map(|&parent| address(parent))
                    .collect::<Vec<_>>();
                causes.sort_unstable();
                causes.dedup();
                assert_eq!(found.causes, causes, "{at}");
                assert_eq!(
                    found.forcing_origin,
                    receipt.forcing_origin().map(address),
                    "{at}"
                );
                for (event, key) in [
                    (found.transfer_event, receipt.transfer_event()),
                    (found.storage_event, receipt.storage_event()),
                ] {
                    assert_eq!(event.is_some(), key.is_some(), "{at}");
                    assert!(event.is_none_or(|event| witnessed.contains(&event)), "{at}");
                }
                for (carrier, bucket) in [
                    (found.source, found.source_bucket),
                    (found.target, found.target_bucket),
                ] {
                    if let HydrologyCarrierKey::Cell(cell) = carrier {
                        moved.entry((cell, bucket)).or_default().extend(
                            [found.transfer_event, found.storage_event]
                                .into_iter()
                                .flatten(),
                        );
                    }
                }
                *seen.entry("hydrology transfer").or_default() += 1;
                if found.unaccepted.get() > 0 {
                    *seen.entry("unaccepted water").or_default() += 1;
                }
            }
            // A cell's last change of this tick is one of the events the
            // receipts name for it, or the settlement citing them.
            for ((cell, bucket), events) in &moved {
                let cell = state.hydrology.fields.cell(*cell).expect("an active cell");
                let trace = match bucket {
                    HydrologyBucket::Surface => cell.surface_last_change(),
                    HydrologyBucket::Soil => cell.soil_last_change(),
                    HydrologyBucket::Groundwater => cell.groundwater_last_change(),
                    _ => continue,
                };
                if this_tick(trace) {
                    let last = address(trace);
                    let found = witnesses
                        .binary_search_by_key(&last, |witness| witness.address)
                        .map(|position| &witnesses[position])
                        .expect("an event of this tick");
                    assert!(
                        events.contains(&last)
                            || found.causes.iter().any(|cause| events.contains(cause)),
                        "{at} {bucket:?}"
                    );
                    *seen.entry("stored in a cell").or_default() += 1;
                }
            }
            assert_eq!(
                evidence.hydrology_conservation,
                batch.map(|(trace, _)| state.hydrology.conservation_receipts[trace]),
                "{at}"
            );

            let thermal = state
                .thermal_receipts
                .last_key_value()
                .filter(|(trace, _)| this_tick(**trace));
            let receipts = thermal.map_or(&[][..], |(_, receipts)| receipts);
            assert_eq!(evidence.thermal_transfers.len(), receipts.len(), "{at}");
            for (found, receipt) in evidence.thermal_transfers.iter().zip(receipts) {
                assert_eq!(
                    (found.cell, found.pre_state, found.post_state),
                    (receipt.cell, receipt.pre_state, receipt.post_state),
                    "{at}"
                );
                assert_eq!(found.cell_change, receipt.cell_change_trace_id.map(address));
                assert_eq!(found.faces, receipt.faces, "{at}");
                assert_eq!(found.material, receipt.material, "{at}");
                assert_eq!(found.reservoirs.len(), receipt.reservoirs.len(), "{at}");
                for (found, record) in found.reservoirs.iter().zip(&receipt.reservoirs) {
                    assert_eq!(
                        (
                            found.id,
                            found.scheduled_injection,
                            found.accepted_injection,
                            found.rejected_injection,
                            found.transfer_event,
                        ),
                        (
                            record.id,
                            record.scheduled_injection,
                            record.accepted_injection,
                            record.rejected_injection,
                            record.transfer_trace_id.map(address),
                        ),
                        "{at}"
                    );
                    *seen.entry("reservoir transfer").or_default() += 1;
                }
                *seen.entry("thermal transfer").or_default() += 1;
            }
            assert_eq!(
                evidence.thermal_conservation,
                thermal.map(|(trace, _)| state.thermal_conservation_receipts[trace]),
                "{at}"
            );
            assert_eq!(
                evidence.thermal_boundaries, state.thermal_boundary_records,
                "{at}"
            );

            let expected = state
                .material_surface_transitions
                .iter()
                .filter(|transition| this_tick(transition.transition_trace))
                .map(|transition| crate::MaterialContactEvidence {
                    id: transition.id,
                    occurred_at: transition.occurred_at,
                    before_condition: transition.before_condition,
                    after_condition: transition.after_condition,
                    mana_total: transition.mana_total,
                    contact: transition.contact_trace.map(address),
                    mana_effect: transition.mana_effect_trace.map(address),
                    transition: address(transition.transition_trace),
                })
                .collect::<Vec<_>>();
            *seen.entry("material contact").or_default() += expected.len();
            assert_eq!(evidence.material_contacts, expected, "{at}");
            let expected = state
                .material_surface_gate_transitions
                .iter()
                .filter(|transition| this_tick(transition.transition_trace))
                .map(|transition| crate::MaterialGateEvidence {
                    id: transition.id,
                    occurred_at: transition.occurred_at,
                    before_active: transition.before_active,
                    after_active: transition.after_active,
                    local_mana_before: transition.local_mana_before,
                    local_mana_after: transition.local_mana_after,
                    local_mana: address(transition.local_mana_trace),
                    contact: transition.contact_trace.map(address),
                    transition: address(transition.transition_trace),
                })
                .collect::<Vec<_>>();
            *seen.entry("material gate").or_default() += expected.len();
            assert_eq!(evidence.material_gates, expected, "{at}");
            let expected = state
                .material_surface_thermal_transitions
                .iter()
                .filter(|transition| this_tick(transition.transition_trace))
                .map(|transition| crate::MaterialExchangeEvidence {
                    id: transition.id,
                    occurred_at: transition.occurred_at,
                    before_retained: transition.before_retained,
                    after_retained: transition.after_retained,
                    cell_pre_state: transition.cell_pre_state,
                    signed_flux: transition.signed_flux,
                    cell: address(transition.cell_trace),
                    transition: address(transition.transition_trace),
                })
                .collect::<Vec<_>>();
            *seen.entry("material exchange").or_default() += expected.len();
            assert_eq!(evidence.material_exchanges, expected, "{at}");
        }
    }
    let missing = [
        "hydrology transfer",
        "unaccepted water",
        "stored in a cell",
        "thermal transfer",
        "reservoir transfer",
        "material contact",
        "material gate",
        "material exchange",
    ]
    .into_iter()
    .filter(|kind| seen.get(kind).copied().unwrap_or(0) == 0)
    .collect::<Vec<_>>();
    assert!(missing.is_empty(), "never compared: {missing:?} ({seen:?})");
}

/// A V10 session draws the lattices a V9 one draws, and names each cell's last
/// change by the address of the event V9 names by trace.
#[test]
fn a_scoped_raster_is_the_legacy_raster_with_addresses() {
    use causafera_observer_api::{FieldRasterKind, FieldRasterRequest};

    let mut drawn = BTreeMap::<FieldRasterKind, usize>::new();
    for config in [
        sourced(production_loop_config(7)),
        sourced(support_hydrology::wet_runtime_config()),
    ] {
        let mut legacy = Runtime::new(config.clone()).expect("V9");
        let mut continuation = Runtime::new_continuation(config, AuditTap::None).expect("V10");
        for _ in 0..4 {
            legacy.advance_tick().expect("V9");
            continuation.advance_tick().expect("V10");
        }
        let chunks = legacy
            .lock_state()
            .expect("state")
            .active_chunks
            .keys()
            .copied()
            .collect::<Vec<_>>();
        for (chunk, field) in chunks.iter().flat_map(|chunk| {
            [
                FieldRasterKind::TerrainElevation,
                FieldRasterKind::TerrainRoughness,
                FieldRasterKind::ManaIntensity,
                FieldRasterKind::HydrologySurfaceWater,
                FieldRasterKind::HydrologySoilWater,
                FieldRasterKind::HydrologyGroundwater,
            ]
            .map(|field| (*chunk, field))
        }) {
            let request = FieldRasterRequest {
                chart_id: chunk.chart.raw(),
                chunk_x: chunk.chunk.x,
                chunk_y: chunk.chunk.y,
                chunk_z: chunk.chunk.z,
                field,
                detail_level: 0,
            };
            let expected = legacy.observer_field_raster(&request).expect("V9");
            assert!(matches!(
                continuation.observer_field_raster(&request),
                Err(RuntimeError::ContinuationSession)
            ));
            let found = continuation
                .observer_scoped_field_raster(&request)
                .expect("V10");
            let (Some(expected), Some(found)) = (&expected, &found) else {
                assert_eq!(expected.is_none(), found.is_none(), "{field:?}");
                continue;
            };
            let mut lattice = expected.clone();
            lattice.cell_traces = Vec::new();
            lattice.generation_trace = 0;
            assert_eq!(found.raster, lattice, "{field:?}");

            let state = legacy.lock_state().expect("state");
            let time = |raw: u64| {
                state
                    .traces
                    .event(TraceId::new(raw))
                    .expect("read")
                    .expect("recorded")
                    .time()
                    .raw()
            };
            assert_eq!(found.cell_events.len(), expected.cell_traces.len());
            for (event, &trace) in found.cell_events.iter().zip(&expected.cell_traces) {
                // Legacy rasters write zero for a cell no event changed.
                match event {
                    Some(event) => assert_eq!(event.completed_tick, time(trace), "{field:?}"),
                    None => assert_eq!(trace, 0, "{field:?}"),
                }
            }
            if let Some(event) = found.generation_event {
                assert_eq!(
                    event.completed_tick,
                    time(expected.generation_trace),
                    "{field:?}"
                );
            }
            *drawn.entry(field).or_default() += found.cell_events.iter().flatten().count()
                + usize::from(found.generation_event.is_some());
        }
    }
    assert_eq!(drawn.len(), 6, "{drawn:?}");
    assert!(drawn.values().all(|&events| events > 0), "{drawn:?}");
}

/// A V10 session projects the world a V9 one does, naming in an event table
/// what V9 names by trace. Without an audit it keeps no record of what a tick
/// moved, nor of the events a surface change was caused by, and says so instead
/// of showing that nothing happened.
#[test]
fn a_scoped_world_is_the_legacy_world_with_addresses() {
    let mut shown = BTreeSet::new();
    for (config, tap) in [
        sourced(production_loop_config(7)),
        sourced(support_hydrology::wet_runtime_config()),
    ]
    .into_iter()
    .flat_map(|config| [(config.clone(), AuditTap::Full), (config, AuditTap::None)])
    {
        let mut legacy = Runtime::new(config.clone()).expect("V9");
        let mut continuation = Runtime::new_continuation(config, tap).expect("V10");
        for _ in 0..6 {
            legacy.advance_tick().expect("V9");
            continuation.advance_tick().expect("V10");
            let mut expected = legacy.observer_world_snapshot().expect("V9");
            assert!(matches!(
                continuation.observer_world_snapshot(),
                Err(RuntimeError::ContinuationSession)
            ));
            let found = continuation.observer_scoped_world_snapshot().expect("V10");
            assert!(found.events.windows(2).all(|pair| pair[0] < pair[1]));
            assert_eq!(found.audited, matches!(tap, AuditTap::Full));
            if !found.audited {
                for delta in &mut expected.material_surface_deltas {
                    delta.mana_transition_trace = None;
                    delta.mana_before = None;
                    delta.mana_after = None;
                }
                expected.thermal_delta_schema_version = 0;
                expected.thermal_deltas.clear();
                expected.material_surface_thermal_deltas.clear();
                expected.hydrology_delta_schema_version = 0;
                expected.hydrology_deltas.clear();
                expected.hydrology_transfer_schema_version = 0;
                expected.hydrology_transfer_summaries.clear();
                expected.hydrology_conveyance_schema_version = 0;
                expected.hydrology_conveyance_summaries.clear();
                if expected.material_surface_deltas.is_empty()
                    && expected.material_surface_gate_deltas.is_empty()
                {
                    expected.material_surface_delta_schema_version = 0;
                }
            }

            // Trace numbers and addresses cannot be compared; their ticks can.
            let state = legacy.lock_state().expect("state");
            for field in expected.event_fields_mut() {
                let event = state.traces.event(*field).expect("read").expect("recorded");
                *field = TraceId::new(event.time().raw());
            }
            let mut world = found.world.clone();
            let mut cited = BTreeSet::new();
            for field in world.event_fields_mut() {
                let event = found.event(*field).expect("listed");
                cited.insert(event);
                *field = TraceId::new(event.completed_tick);
            }
            assert_eq!(world, expected, "{tap:?}");
            assert_eq!(
                decode_scoped_world_snapshot(&encode_scoped_world_snapshot(&found)),
                Ok(found.clone())
            );
            assert_eq!(cited.len(), found.events.len(), "every entry is cited");
            for (section, empty) in [
                ("chunks", world.chunks.is_empty()),
                ("surfaces", world.material_surface_deltas.is_empty()),
                (
                    "exchanges",
                    world.material_surface_thermal_deltas.is_empty(),
                ),
                ("heat", world.thermal_deltas.is_empty()),
                ("cells", world.hydrology_deltas.is_empty()),
                ("transfers", world.hydrology_transfer_summaries.is_empty()),
                (
                    "conveyance",
                    world.hydrology_conveyance_summaries.is_empty(),
                ),
            ] {
                if !empty {
                    shown.insert(section);
                }
            }
        }
    }
    assert_eq!(shown.len(), 7, "never compared: {shown:?}");
}

/// A V10 summary counts what a V9 one counts. It has a continuation root in
/// place of the legacy digests, names events by address and says from which
/// tick its activity counters count.
#[test]
fn a_scoped_summary_is_the_legacy_summary_with_addresses() {
    let mut named = 0;
    for (config, tap) in [
        sourced(production_loop_config(7)),
        sourced(support_hydrology::wet_runtime_config()),
    ]
    .into_iter()
    .flat_map(|config| [(config.clone(), AuditTap::Full), (config, AuditTap::None)])
    {
        let mut legacy = Runtime::new(config.clone()).expect("V9");
        let mut continuation = Runtime::new_continuation(config, tap).expect("V10");
        for _ in 0..4 {
            legacy.advance_tick().expect("V9");
            continuation.advance_tick().expect("V10");
        }
        let mut expected = legacy.snapshot().expect("V9").observer_snapshot();
        let found = continuation.observer_scoped_summary().expect("V10");
        assert_eq!(
            found.continuation_root,
            continuation.continuation_root().expect("root")
        );
        assert_eq!(found.counted_from_tick, 0);
        assert!(found.events.windows(2).all(|pair| pair[0] < pair[1]));

        expected.digest_schema_version = 0;
        expected.physical_digest = [0; 32];
        expected.history_digest = [0; 32];
        expected.causal_trace_count = 0;
        expected.latest_trace = TraceId::new(0);
        let state = legacy.lock_state().expect("state");
        for field in expected.event_fields_mut() {
            let event = state.traces.event(*field).expect("read").expect("recorded");
            *field = TraceId::new(event.time().raw());
        }
        let mut summary = found.summary.clone();
        for field in summary.event_fields_mut() {
            *field = TraceId::new(found.event(*field).expect("listed").completed_tick);
            named += 1;
        }
        assert_eq!(summary, expected, "{tap:?}");
        assert_eq!(
            decode_scoped_runtime_summary(&encode_scoped_runtime_summary(&found)),
            Ok(found.clone())
        );
        let receipts = &found.summary.bootstrap.receipts;
        assert!(
            receipts
                .iter()
                .any(|receipt| !receipt.dependency_traces.is_empty())
        );

        // A resumed session counts its activity from where it resumed.
        let pages = continuation.continuation_pages().expect("pages");
        let resumed = Runtime::from_continuation_pages(&pages).expect("resumed");
        let resumed = resumed.observer_scoped_summary().expect("V10");
        assert_eq!(resumed.counted_from_tick, 4);
        assert_eq!(resumed.continuation_root, found.continuation_root);
        assert_eq!(resumed.events, found.events);
        assert_eq!(resumed.summary.physical_events, 0);
    }
    assert!(named > 0);
}

/// Every file below `root`, by relative path.
fn files(root: &std::path::Path) -> BTreeMap<std::path::PathBuf, [u8; 32]> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).expect("a directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("a file");
                let name = path.strip_prefix(root).expect("below").to_path_buf();
                found.insert(name, *blake3::hash(&bytes).as_bytes());
            }
        }
    }
    found
}

/// A V9 bundle carried on as V10 computes what the V9 run goes on to compute,
/// and names what it inherited by its V9 number.
#[test]
fn an_upgraded_bundle_goes_on_as_the_v9_run_does() {
    // Events other than the anchor itself that descend from it, so that the
    // comparison of descent does not pass on the anchor alone.
    let mut descendants = 0;
    for (name, config, before, after) in [
        ("loop", sourced(production_loop_config(7)), 4_u64, 4_u64),
        (
            "wet",
            sourced(support_hydrology::wet_runtime_config()),
            3,
            3,
        ),
    ] {
        let root =
            std::env::temp_dir().join(format!("causafera-upgrade-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let source = root.join("v9");
        let destination = root.join("v10");
        {
            let mut bundle =
                Runtime::create_bundle(config.clone(), &source, crate::BundleOptions::default())
                    .expect("a bundle");
            bundle.run_ticks(before).expect("V9 ticks");
            bundle.save_bundle().expect("saved");
        }
        let untouched = files(&source);

        let proof = crate::upgrade_bundle_to_v10(&source, &destination, 3).expect("upgraded");
        assert_eq!(files(&source), untouched, "{name}: the source changed");
        assert_eq!(proof.fork_tick, before);
        assert!(proof.legacy_references > 0);
        assert_eq!(
            crate::UpgradeProof::read(&destination).expect("read"),
            Some(proof)
        );
        assert!(!destination.join("upgrade-staging").exists());

        let mut legacy = Runtime::new(config.clone()).expect("V9");
        let mut full = Runtime::new_continuation(config.clone(), AuditTap::Full).expect("full");
        for _ in 0..before {
            legacy.tick().expect("V9 tick");
            full.advance_tick().expect("audited tick");
        }
        let fork = legacy.state.lock().expect("state").traces.next_trace_id();
        {
            let state = legacy.state.lock().expect("state");
            let anchor = state.latest_mana_trace;
            let named = state.named_references();
            let table = state
                .traces
                .legacy_table(named.clone(), anchor)
                .expect("a table");
            for handle in named {
                let expected =
                    anchor.is_some_and(|anchor| trace_descends_from(&state.traces, handle, anchor));
                assert_eq!(table.descends_from_anchor(handle), expected, "{handle:?}");
                descendants += usize::from(expected && anchor != Some(handle));
            }
        }
        let mut upgraded = crate::DurableSession::open(&destination).expect("opened");
        for tick in 0..=after {
            if tick > 0 {
                legacy.tick().expect("V9 tick");
                full.advance_tick().expect("audited tick");
                upgraded.advance_tick().expect("V10 tick");
            }
            let legacy = legacy.state.lock().expect("state");
            let full = full.state.lock().expect("state");
            let found = upgraded.runtime().state.lock().expect("state");
            let expected_name = |trace: TraceId| {
                if trace.raw() < fork {
                    let record = legacy.traces.event(trace).expect("read").expect("recorded");
                    format!(
                        "{:?}",
                        causafera_core::EventAddressV1 {
                            completed_tick: record.time().raw(),
                            stable_producer_id: crate::event_order::LEGACY_PRODUCER_ID,
                            operation_schema_id: record.kind().raw() as u32,
                            stable_subject_id: trace.raw(),
                            operation_ordinal: 0,
                            substage: 0,
                        }
                    )
                } else {
                    format!("{:?}", full.traces.address(trace).expect("a held handle"))
                }
            };
            let expected = without_forcing_input(&projection(&legacy, &expected_name));
            let actual = without_forcing_input(&projection(&found, &|trace| {
                format!("{:?}", found.traces.address(trace).expect("a held handle"))
            }));
            assert_same_sections(tick, name, &expected, &actual);
        }

        // What the history inherited is named, not replayed.
        let session = upgraded;
        let inherited = (before + 1..=before + after)
            .flat_map(|tick| {
                session
                    .witnesses(tick, &mut || false)
                    .expect("witnessed")
                    .expect("not cancelled")
                    .witnesses
            })
            .find_map(|witness| {
                witness
                    .causes
                    .iter()
                    .find(|cause| {
                        cause.stable_producer_id == crate::event_order::LEGACY_PRODUCER_ID
                    })
                    .map(|cause| (witness.address, *cause))
            });
        let (child, cause) = inherited.expect("a later event cites an inherited one");
        assert_eq!(
            session.event(cause, &mut || false).expect("answered"),
            crate::EventLookup::Legacy {
                trace: cause.stable_subject_id,
                tick: cause.completed_tick,
            }
        );
        let budget = crate::QueryBudget {
            ticks: std::num::NonZeroU64::new(64).unwrap(),
            results: std::num::NonZeroUsize::new(1_000_000).unwrap(),
        };
        let parents = session
            .parents(child, budget, &mut || false)
            .expect("answered")
            .expect("not cancelled");
        assert!(parents.legacy.contains(&cause));
        assert!(parents.unresolved.is_empty(), "{:?}", parents.unresolved);
        let children = session
            .children(cause, budget, &mut || false)
            .expect("answered");
        assert_eq!(children.stop, crate::ChildStop::Complete);
        assert!(children.children.iter().any(|held| held.address == child));
        assert!(matches!(
            session.witnesses(before, &mut || false),
            Err(RuntimeError::NoSuchTick { .. })
        ));
        drop(session);

        // Nothing is overwritten.
        assert!(matches!(
            crate::upgrade_bundle_to_v10(&source, &destination, 3),
            Err(RuntimeError::Upgrade(_))
        ));
        std::fs::remove_dir_all(&root).expect("cleanup");
    }
    assert!(descendants > 0, "no state named a descendant of the anchor");
}

/// A crash that lost ticks leaves a bundle whose end is not what its user
/// last saw, so it is resumed before it is carried over.
#[test]
fn an_upgrade_refuses_a_bundle_that_lost_ticks_until_it_is_resumed() {
    let root = std::env::temp_dir().join(format!("causafera-upgrade-lost-{}", std::process::id()));
    let (source, destination) = (root.join("v9"), root.join("v10"));
    let group = crate::BundleOptions {
        durability: causafera_persistence::DurabilityMode::GroupCommit,
        ..crate::BundleOptions::default()
    };
    // A group may be published before the crash, which then loses nothing, so
    // crash until one is caught unpublished.
    let lost = (0..32).any(|_| {
        let _ = std::fs::remove_dir_all(&root);
        let mut bundle =
            Runtime::create_bundle(RuntimeConfig::new(85), &source, group).expect("a bundle");
        bundle.run_ticks(2).expect("first ticks");
        bundle.save_bundle().expect("saved");
        bundle.run_ticks(1).expect("a tick after the save");
        bundle.simulate_crash();
        matches!(
            crate::upgrade_bundle_to_v10(&source, &destination, 3),
            Err(RuntimeError::Upgrade(reason)) if reason.contains("lost ticks")
        )
    });
    assert!(lost, "no crash lost a tick");
    let untouched = files(&source);
    assert!(crate::upgrade_bundle_to_v10(&source, &destination, 3).is_err());
    assert_eq!(files(&source), untouched);

    // Opening and saving leaves the unpublished frames where they are; a tick
    // writes over them.
    let (mut resumed, _) = Runtime::open_bundle(&source).expect("open");
    resumed.save_bundle().expect("saved");
    drop(resumed);
    let Err(RuntimeError::Upgrade(reason)) = crate::upgrade_bundle_to_v10(&source, &destination, 3)
    else {
        panic!("upgraded without a tick after the crash");
    };
    assert!(reason.contains("at least one tick"), "{reason}");

    let (mut resumed, _) = Runtime::open_bundle(&source).expect("open");
    resumed.run_ticks(1).expect("a tick");
    resumed.save_bundle().expect("saved");
    let tick = resumed.current_time().raw();
    drop(resumed);
    let proof = crate::upgrade_bundle_to_v10(&source, &destination, 3).expect("upgraded");
    assert_eq!(proof.fork_tick, tick);
    let _ = std::fs::remove_dir_all(&root);
}

/// A bundle of several sealed segments is carried over, and every one of them
/// is checked: a byte altered in any refuses the upgrade and leaves no history.
#[test]
fn an_upgrade_checks_every_sealed_segment_of_its_source() {
    let root = std::env::temp_dir().join(format!("causafera-segments-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let source = root.join("v9");
    {
        let config =
            crate::hydrology_benchmark_config(0, crate::ActiveChunkShape::Line, true, true);
        let mut bundle = Runtime::create_bundle(config, &source, crate::BundleOptions::default())
            .expect("a bundle");
        bundle.run_ticks(12).expect("V9 ticks");
        bundle.save_bundle().expect("saved");
    }
    let sealed: Vec<_> = std::fs::read_dir(source.join("segments"))
        .expect("segments")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.contains("active"))
        })
        .collect();
    assert!(sealed.len() >= 2, "{sealed:?}");

    crate::upgrade_bundle_to_v10(&source, &root.join("v10"), 3).expect("upgraded");

    for segment in &sealed {
        let intact = std::fs::read(segment).expect("a segment");
        let mut bytes = intact.clone();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        std::fs::write(segment, bytes).expect("damaged");
        let damaged = files(&source);
        let destination = root.join("refused");
        assert!(
            crate::upgrade_bundle_to_v10(&source, &destination, 3).is_err(),
            "{segment:?}"
        );
        assert_eq!(files(&source), damaged);
        assert!(files(&destination).is_empty());
        std::fs::write(segment, intact).expect("restored");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A source written while it is being carried over is refused and leaves no
/// history, and a proof that was altered anywhere is not read.
#[test]
fn an_upgrade_refuses_a_moving_source_and_a_damaged_proof() {
    let root = std::env::temp_dir().join(format!("causafera-refused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let source = root.join("v9");
    {
        let config = sourced(production_loop_config(7));
        let mut bundle = Runtime::create_bundle(config, &source, crate::BundleOptions::default())
            .expect("a bundle");
        bundle.run_ticks(2).expect("V9 ticks");
        bundle.save_bundle().expect("saved");
    }

    for (name, write) in [
        (
            "appeared",
            &(|| std::fs::write(source.join("late"), b"x")) as &dyn Fn() -> _,
        ),
        ("removed", &(|| std::fs::remove_file(source.join("late")))),
    ] {
        let destination = root.join(name);
        // The first case leaves behind the file the second one removes.
        let refused = crate::upgrade::upgrade(&source, &destination, 3, &mut || {
            write().expect("the source is written");
        });
        assert!(
            matches!(&refused, Err(RuntimeError::Upgrade(reason)) if reason.contains("changed")),
            "{name}: {refused:?}"
        );
        assert!(files(&destination).is_empty(), "{name}");
    }

    let destination = root.join("v10");
    crate::upgrade_bundle_to_v10(&source, &destination, 3).expect("upgraded");
    let path = destination.join("upgrade-v10.proof");
    let proof = std::fs::read(&path).expect("a proof");
    for position in 0..proof.len() {
        let mut altered = proof.clone();
        altered[position] ^= 1;
        std::fs::write(&path, &altered).expect("written");
        assert!(
            crate::UpgradeProof::read(&destination).is_err(),
            "{position}"
        );
    }
    for length in [0, proof.len() - 1, proof.len() + 1] {
        let mut altered = proof.clone();
        altered.resize(length, 0);
        std::fs::write(&path, &altered).expect("written");
        assert!(crate::UpgradeProof::read(&destination).is_err(), "{length}");
    }
    std::fs::remove_dir_all(&root).expect("cleanup");
}

/// Every tick issues handles, and a saved session keeps only those its state
/// names. A running one must not keep the rest for ever.
#[test]
fn the_handle_table_stays_within_a_multiple_of_what_the_state_names() {
    let config = crate::hydrology_benchmark_config(0, crate::ActiveChunkShape::Line, true, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).expect("V10");
    let held = |runtime: &Runtime| {
        runtime
            .lock_state()
            .expect("state")
            .traces
            .table()
            .expect("V10")
            .len()
    };
    let named = |runtime: &Runtime| {
        let pages = runtime.continuation_pages().expect("pages");
        held(&Runtime::from_continuation_pages(&pages).expect("resumes"))
    };

    let mut peak = 0;
    let mut most_issued_in_a_tick = 0;
    for _ in 0..120 {
        let before = runtime.lock_state().expect("state").traces.next_trace_id();
        advance(&mut runtime, 1).expect("run");
        let after = runtime.lock_state().expect("state").traces.next_trace_id();
        most_issued_in_a_tick = most_issued_in_a_tick.max((after - before) as usize);
        peak = peak.max(held(&runtime));
    }
    let bound = 4 * named(&runtime) + (1 << 16) + most_issued_in_a_tick;
    assert!(peak <= bound, "{peak} handles held, {bound} allowed");

    // Collecting changes nothing a session saves, so it goes on as one that
    // was resumed, and so holds only what was named.
    let pages = runtime.continuation_pages().expect("pages");
    let mut resumed = Runtime::from_continuation_pages(&pages).expect("resumes");
    for _ in 0..40 {
        advance(&mut runtime, 1).expect("run");
        advance(&mut resumed, 1).expect("run");
    }
    assert_eq!(
        runtime.continuation_root().expect("root"),
        resumed.continuation_root().expect("root"),
    );
}

/// A collection that dropped a handle the future needs would show in the worlds
/// that carry actors, matter, people and water, so collect in them as often as
/// possible.
#[test]
fn collecting_after_every_tick_changes_nothing_that_is_saved() {
    for (name, config) in [
        ("production loop", sourced(production_loop_config(7))),
        ("wet", sourced(support_hydrology::wet_runtime_config())),
        ("rain", support_hydrology::enabled_runtime_config()),
        (
            "benchmark",
            crate::hydrology_benchmark_config(0, crate::ActiveChunkShape::Line, true, true),
        ),
    ] {
        let mut kept = Runtime::new_continuation(config.clone(), AuditTap::None).expect("V10");
        let mut collected = Runtime::new_continuation(config, AuditTap::None).expect("V10");
        for tick in 1..=16_u64 {
            kept.advance_tick().expect("run");
            collected.advance_tick().expect("collected run");
            collected
                .lock_state()
                .expect("state")
                .collect_handles()
                .unwrap_or_else(|error| panic!("{name} at tick {tick}: {error:?}"));
            assert!(
                collected.continuation_pages().expect("pages")
                    == kept.continuation_pages().expect("pages"),
                "{name}: differs at tick {tick}"
            );
        }
    }
}

/// A view lists events of the windows it shows, which no saved state names. A
/// collection has to keep them for as long as they are shown.
#[test]
fn a_collection_keeps_the_events_the_views_name() {
    for (name, config) in [
        ("production loop", sourced(production_loop_config(7))),
        ("wet", sourced(support_hydrology::wet_runtime_config())),
    ] {
        let mut kept = Runtime::new_continuation(config.clone(), AuditTap::None).expect("V10");
        let mut collected = Runtime::new_continuation(config, AuditTap::None).expect("V10");
        for tick in 1..=16_u64 {
            kept.advance_tick().expect("run");
            collected.advance_tick().expect("collected run");
            collected
                .lock_state()
                .expect("state")
                .collect_handles()
                .expect("collected");
            let world = collected
                .observer_scoped_world_snapshot()
                .unwrap_or_else(|error| panic!("{name} at tick {tick}: {error:?}"));
            assert!(
                world == kept.observer_scoped_world_snapshot().expect("kept"),
                "{name}: the views differ at tick {tick}"
            );
            assert!(
                collected.observer_scoped_summary().expect("summary")
                    == kept.observer_scoped_summary().expect("kept summary"),
                "{name}: the summaries differ at tick {tick}"
            );
        }
    }
}

/// A resident session explains its surfaces from the windows it holds, which
/// are longer than what a view shows. A collection has to keep all they name.
#[test]
fn a_collection_keeps_every_event_the_surface_windows_name() {
    let mut config = RuntimeConfig::new(984);
    config.actor_count = 16;
    config.sensor_count = 1;
    config.bootstrap_population = 64;
    config.mana_parameters.effect_threshold = 1;
    config.mana_parameters.effect_hysteresis = 0;
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).expect("V10");
    for tick in 1..=40_u64 {
        runtime.advance_tick().expect("run");
        let mut state = runtime.lock_state().expect("state");
        state.collect_handles().expect("collected");
        let lost = state
            .surface_window_references()
            .filter(|trace| state.traces.address(*trace).is_none())
            .count();
        assert_eq!(lost, 0, "tick {tick}");
    }
}

/// An observed tick shows what an audited session shows of it, and no later
/// state can tell that it was looked at.
#[test]
fn an_observed_tick_shows_what_it_moved_and_changes_nothing() {
    let config = sourced(support_hydrology::wet_runtime_config());
    let mut plain = Runtime::new_continuation(config.clone(), AuditTap::None).expect("V10");
    let mut observed = Runtime::new_continuation(config.clone(), AuditTap::None).expect("V10");
    let mut audited = Runtime::new_continuation(config, AuditTap::Full).expect("V10");
    for tick in 1..=8_u64 {
        plain.advance_tick().expect("run");
        audited.advance_tick().expect("audited run");
        if tick % 4 != 0 {
            observed.advance_tick().expect("run");
        } else {
            // A collection inside the observed tick must keep what the set-aside
            // windows name.
            observed
                .lock_state()
                .expect("state")
                .traces
                .continuation
                .as_mut()
                .expect("V10")
                .collect_above = 0;
            let view = observed.advance_tick_observed().expect("observed run");
            observed
                .observer_scoped_world_snapshot()
                .expect("the view after it");
            let full = audited
                .observer_scoped_world_snapshot()
                .expect("audited view");
            assert!(view.audited);
            assert!(!view.world.hydrology_transfer_summaries.is_empty());
            assert_eq!(
                view.world.hydrology_transfer_summaries.len(),
                full.world.hydrology_transfer_summaries.len()
            );
            assert_eq!(
                view.world.hydrology_deltas.len(),
                full.world.hydrology_deltas.len()
            );
            assert_eq!(
                view.world.material_surface_deltas.len(),
                full.world.material_surface_deltas.len()
            );
        }
        assert_eq!(
            observed.continuation_root().expect("root"),
            plain.continuation_root().expect("root"),
            "tick {tick}"
        );
    }
}

/// The order a batch is numbered in: a cause inside the batch first, and among
/// events that wait for nothing, the least key. The store checks this for a
/// full audit; a replay that only captures has nothing to check it.
#[test]
fn a_batch_is_numbered_parents_first_and_then_by_key() {
    let key = |ordinal: u32| CausalEventProposalKey::new(1, ordinal, b"cell", 0).unwrap();
    let address = |ordinal: u32| EventAddressV1 {
        completed_tick: 1,
        stable_producer_id: 1,
        operation_schema_id: 1,
        stable_subject_id: 0,
        operation_ordinal: ordinal,
        substage: 0,
    };
    let batch = |events: &[(u32, &[u32])]| {
        events
            .iter()
            .map(|&(event, parents)| {
                let causes = parents
                    .iter()
                    .map(|&parent| CausalEventDagCause::Local(key(parent)))
                    .collect();
                (key(event), (address(event), causes))
            })
            .collect::<BTreeMap<_, (_, Vec<_>)>>()
    };

    let mut table = CausalHandleTable::new();
    let handles = commit_in_key_order(
        &mut table,
        batch(&[(1, &[3, 4]), (2, &[]), (3, &[4]), (4, &[]), (5, &[2])]),
    )
    .unwrap();
    let numbered = (1..=5)
        .map(|event| handles[&key(event)].raw())
        .collect::<Vec<_>>();
    // 2, then 4, which frees 3, which frees 1, which is below 5.
    assert_eq!(numbered, [3, 0, 2, 1, 4]);

    let refused = |events: &[(u32, &[u32])]| {
        commit_in_key_order(&mut CausalHandleTable::new(), batch(events))
            .err()
            .map(|error| error.to_string())
    };
    assert!(refused(&[(1, &[9])]).unwrap().contains("does not hold"));
    assert!(refused(&[(1, &[2]), (2, &[1])]).unwrap().contains("cyclic"));
}
