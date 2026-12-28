//! Test-only check of [`CausalHandleTable`] against the runtime's own history
//! (plan P2c2). Every unit test that moves the mana anchor runs it.
//!
//! The table answers from the current anchor alone, so it can be rebuilt from the
//! history at any time. Addresses are placeholders: descent does not read them.

use causafera_core::{CausalHandleTable, CausalTraceStore, EventAddressV1};
use causafera_types::{EventKindId, TraceId};

use crate::event_order::{DERIVED_EVENT_KINDS, HYDROLOGY_PROCESS_RANKED_EVENT_KINDS};
use crate::pattern_history::trace_descends_from;

/// The events a numeric tick commits without parents: everything thermal and
/// hydrology emit after genesis.
fn is_dense(kind: EventKindId) -> bool {
    [
        crate::THERMAL_RESERVOIR_TRANSFER_EVENT_KIND,
        crate::THERMAL_CELL_CHANGE_EVENT_KIND,
        crate::THERMAL_CONSERVATION_EVENT_KIND,
        crate::MATERIAL_SURFACE_THERMAL_EXCHANGE_EVENT_KIND,
    ]
    .iter()
    .chain(&HYDROLOGY_PROCESS_RANKED_EVENT_KINDS)
    .chain(&DERIVED_EVENT_KINDS)
    .any(|&dense| dense == kind.raw())
}

/// Dense events cite only dense events and genesis. No mana anchor is either, so
/// none of them can descend from one, and dropping their parents loses nothing
/// the anchor rule reads.
pub(crate) fn assert_dense_events_are_closed(store: &CausalTraceStore) -> usize {
    let mut checked = 0;
    for raw in 0.. {
        let Some(event) = store.event(TraceId::new(raw)).expect("readable history") else {
            break;
        };
        if event.time().raw() == 0 || !is_dense(event.kind()) {
            continue;
        }
        for &cause in event.causes() {
            let parent = store
                .event(cause)
                .expect("readable history")
                .expect("parents are stored");
            assert!(
                parent.time().raw() == 0 || is_dense(parent.kind()),
                "dense event {raw} {:?} cites {cause:?} of kind {:?}",
                event.kind(),
                parent.kind()
            );
            checked += 1;
        }
    }
    checked
}

/// Feeds the whole history to a table, moving the anchor as soon as it is
/// committed.
fn rebuild(store: &CausalTraceStore, anchor: TraceId) -> (CausalHandleTable, Vec<TraceId>) {
    let mut table = CausalHandleTable::new();
    let mut handles = Vec::new();
    for raw in 0.. {
        let trace = TraceId::new(raw);
        let Some(event) = store.event(trace).expect("readable history") else {
            break;
        };
        let address = EventAddressV1 {
            completed_tick: 0,
            stable_producer_id: 0,
            operation_schema_id: 0,
            stable_subject_id: raw,
            operation_ordinal: 0,
            substage: 0,
        };
        let handle = table
            .commit(address, event.causes())
            .expect("parents precede");
        assert_eq!(handle, trace, "history identifiers are not consecutive");
        if trace == anchor {
            table.move_anchor(trace).expect("just committed");
        }
        handles.push(handle);
    }
    assert_eq!(table.anchor(), Some(anchor), "the anchor is not in history");
    (table, handles)
}

/// The precondition of the epoch rule at the moment the runtime moves the anchor:
/// nothing committed so far cites it.
pub(crate) fn assert_anchor_is_uncited(store: &CausalTraceStore, anchor: TraceId) {
    let mut raw = anchor.raw() + 1;
    while let Some(event) = store.event(TraceId::new(raw)).expect("readable history") {
        assert!(
            !event.causes().contains(&anchor),
            "the anchor moved to {anchor:?}, which {raw} already cites"
        );
        raw += 1;
    }
}

/// Compares the table with the walk on the events the runtime is deciding about.
pub(crate) fn assert_descent_agrees(
    store: &CausalTraceStore,
    anchor: TraceId,
    candidates: &[TraceId],
) {
    assert_dense_events_are_closed(store);
    if candidates.is_empty() {
        return;
    }
    let (table, _) = rebuild(store, anchor);
    for &candidate in candidates {
        assert_eq!(
            table.descends_from_anchor(candidate),
            trace_descends_from(store, candidate, anchor),
            "candidate {candidate:?}, anchor {anchor:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use causafera_types::{ChartChunkCoord, ChunkCoord};

    use super::*;
    use crate::benchmark::production_loop_config;
    use crate::digest_inventory::support_hydrology;
    use crate::{
        EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1, ExperimentRecipeManaSource,
        ExperimentRecipeManaSourceRecipe, Runtime,
    };

    #[test]
    fn the_handle_table_agrees_with_the_walk_over_a_sourced_run() {
        let mut config = production_loop_config(7);
        config.experiment_recipe_mana_sources = ExperimentRecipeManaSourceRecipe {
            records: vec![ExperimentRecipeManaSource {
                source_record_id: 1,
                enabled: true,
                scheduled_tick: 2,
                target_chunk: ChartChunkCoord::new(config.chart_id, ChunkCoord::new(0, 0, 0)),
                cell_index: 0,
                amount: 500,
                per_record_maximum: 500,
                policy_schema_id: EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1,
            }],
            recipe_budget: 500,
        };
        let mut runtime = Runtime::new(config).expect("runtime");
        runtime.run_ticks(8).expect("run");

        let state = runtime.state.lock().expect("state");
        let anchor = state
            .latest_mana_trace
            .expect("the source moved the anchor");
        // The anchor moves every mana tick, so most history predates it. Take one
        // that has descendants: the source event itself.
        let source = state.executed_experiment_recipe_mana_sources[0].source_trace;
        for anchor in [source, anchor] {
            let (table, handles) = rebuild(&state.traces, anchor);
            let mut descended = 0;
            for &handle in &handles {
                let expected = trace_descends_from(&state.traces, handle, anchor);
                assert_eq!(table.descends_from_anchor(handle), expected, "{handle:?}");
                descended += usize::from(expected);
            }
            assert!(descended >= 1 && descended < handles.len());
            if anchor == source {
                assert!(descended > 1, "nothing descends from the source");
            }
        }
    }

    #[test]
    fn thermal_and_hydrology_events_cite_only_each_other_and_genesis() {
        let mut runtime =
            Runtime::new(support_hydrology::wet_runtime_config()).expect("wet runtime");
        runtime.run_ticks(3).expect("run");
        let state = runtime.state.lock().expect("state");
        assert!(assert_dense_events_are_closed(&state.traces) > 1_000);
    }
}
