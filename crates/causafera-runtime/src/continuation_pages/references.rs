//! Every causal reference a continuation section holds.
//!
//! Each type is destructured exhaustively, so a new field cannot be added without
//! saying whether it refers to an event.

use causafera_types::TraceId;

use crate::snapshot_sections::*;
use crate::{
    ActionValidationResult, ActorObjectiveSnapshot, ActorPhysicalObject, BootstrapPlanSnapshot,
    BootstrapReceiptRecord, BootstrapReceiptSnapshot, BootstrapStageSnapshot, MaterialSurface,
    MaterialSurfaceManaGate, MaterialSurfaceRecordSnapshot, MaterialSurfaceThermalState,
    PopulationAggregate, RuntimeSnapshotData, ThermalFieldSetSnapshot, ThermalFieldSnapshot,
    ThermalReservoirSnapshot,
};

type Visit<'a> = dyn FnMut(&mut TraceId) + 'a;

fn each<'a>(traces: impl IntoIterator<Item = &'a mut TraceId>, visit: &mut Visit<'_>) {
    traces.into_iter().for_each(visit);
}

/// Visits the references of one section, in the same order every time.
pub(super) fn visit_references(
    data: &mut RuntimeSnapshotData,
    section: u16,
    visit: &mut Visit<'_>,
) {
    match section {
        SECTION_SPATIAL_CHUNKS => spatial(data, visit),
        SECTION_MANA_FIELDS => {
            for field in &mut data.mana.fields {
                each(field.last_change.iter_mut().flatten(), visit);
            }
        }
        THERMAL_SECTION_ID => thermal(data, visit),
        HYDROLOGY_SECTION_ID => hydrology(data, visit),
        SECTION_RESOLUTION_FIELD => each(
            data.resolution
                .entries
                .iter_mut()
                .map(|entry| &mut entry.last_trace),
            visit,
        ),
        SECTION_PATTERN_HISTORY => each(
            data.pattern_history
                .samples
                .iter_mut()
                .map(|sample| &mut sample.cause),
            visit,
        ),
        SECTION_PHYSICAL_COUNTERS => {
            let counters = &mut data.physical_counters;
            each(
                counters
                    .pending_samples
                    .iter_mut()
                    .map(|sample| &mut sample.cause),
                visit,
            );
            visit(&mut counters.latest_physical_trace);
            each(counters.latest_mana_trace.iter_mut(), visit);
        }
        MATERIAL_SURFACE_SECTION_ID => material_surfaces(data, visit),
        SECTION_ACTOR_OBJECTIVE => actors(data, visit),
        SECTION_POPULATION_BOOTSTRAP => {
            for aggregate in &mut data.population.aggregates {
                let PopulationAggregate {
                    chart: _,
                    count: _,
                    births: _,
                    deaths: _,
                    material_inflow: _,
                    material_outflow: _,
                    causal_ancestry,
                } = aggregate;
                each(causal_ancestry, visit);
            }
            bootstrap(&mut data.bootstrap, visit);
        }
        SECTION_EXPERIMENT_MANIFEST => {
            if let Some(manifest) = &mut data.experiment_manifest {
                each(&mut manifest.supporting_traces, visit);
            }
        }
        SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS => each(
            data.experiment_recipe_mana_source_receipts
                .iter_mut()
                .map(|receipt| &mut receipt.source_trace),
            visit,
        ),
        // The recipe and the subjective state refer to no event.
        _ => {}
    }
}

fn spatial(data: &mut RuntimeSnapshotData, visit: &mut Visit<'_>) {
    for chunk in &mut data.spatial.active_chunks {
        each(chunk.last_transition.iter_mut(), visit);
    }
    for carrier in &mut data.spatial.carrier_adapters {
        visit(&mut carrier.generation_trace);
        each(&mut carrier.causal_inputs, visit);
    }
}

/// Receipts and boundary records are evidence, which a page set does not hold.
fn thermal(data: &mut RuntimeSnapshotData, visit: &mut Visit<'_>) {
    let ThermalFieldSetSnapshot {
        fields,
        batch_sequence: _,
        conservation_last_change,
    } = &mut data.thermal.field_set;
    for field in fields {
        let ThermalFieldSnapshot {
            chunk: _,
            extent: _,
            energy: _,
            last_change,
            last_change_before: _,
        } = field;
        each(last_change, visit);
    }
    visit(conservation_last_change);
    for reservoir in &mut data.thermal.reservoirs {
        let ThermalReservoirSnapshot {
            id: _,
            target: _,
            budget: _,
            schedule: _,
            bootstrap_trace,
            last_change,
        } = reservoir;
        visit(bootstrap_trace);
        visit(last_change);
    }
}

fn hydrology(data: &mut RuntimeSnapshotData, visit: &mut Visit<'_>) {
    let state = &mut data.hydrology;
    state.fields.visit_traces(visit);
    state.conveyance.visit_traces(visit);
    for level in state.resolution.values_mut() {
        level.visit_traces(visit);
    }
    for record in &mut state.forcing {
        record.visit_traces(visit);
    }
}

fn material_surfaces(data: &mut RuntimeSnapshotData, visit: &mut Visit<'_>) {
    for record in &mut data.material_surfaces.records {
        let MaterialSurfaceRecordSnapshot { id: _, surface } = record;
        let MaterialSurface {
            condition: _,
            contact_count: _,
            last_transition,
            last_contact_trace,
            gate,
            thermal,
        } = surface;
        let MaterialSurfaceManaGate {
            active: _,
            last_transition: gate_transition,
        } = gate;
        let MaterialSurfaceThermalState {
            retained_energy: _,
            last_exchange,
        } = thermal;
        visit(last_transition);
        each(last_contact_trace.iter_mut(), visit);
        each(gate_transition.iter_mut(), visit);
        each(last_exchange.iter_mut(), visit);
    }
}

fn actors(data: &mut RuntimeSnapshotData, visit: &mut Visit<'_>) {
    let objective = &mut data.actors_objective;
    for (_, actor) in &mut objective.actors {
        let ActorObjectiveSnapshot {
            body: _,
            sensors: _,
            features: _,
            proposals: _,
            validation_results,
        } = actor;
        for result in validation_results {
            match result {
                ActionValidationResult::Valid { trace }
                | ActionValidationResult::Invalid { cause: _, trace } => visit(trace),
            }
        }
    }
    for (_, ancestry) in &mut objective.actor_ancestry {
        each(ancestry, visit);
    }
    for (_, object) in &mut objective.actor_objects {
        let ActorPhysicalObject {
            object_key: _,
            position: _,
            magnitude: _,
            accessible: _,
            occluded: _,
            trace,
        } = object;
        visit(trace);
    }
}

fn bootstrap(snapshot: &mut BootstrapReceiptSnapshot, visit: &mut Visit<'_>) {
    let BootstrapReceiptSnapshot {
        plan,
        stage_results: _,
        receipts,
    } = snapshot;
    let BootstrapPlanSnapshot {
        id: _,
        world_seed: _,
        stages,
    } = plan;
    for stage in stages {
        let BootstrapStageSnapshot {
            stage: _,
            process: _,
            starts_at: _,
            ends_at: _,
            detail_ordinal: _,
            targets: _,
            dependencies: _,
            external_causes,
            parameters: _,
        } = stage;
        each(external_causes, visit);
    }
    for receipt in receipts {
        let BootstrapReceiptRecord {
            stage: _,
            completed_at: _,
            result: _,
            trace,
            causes,
        } = receipt;
        visit(trace);
        each(causes, visit);
    }
}
