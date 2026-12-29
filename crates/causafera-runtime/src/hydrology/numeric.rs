//! Committing a hydrology tick that was computed without witnesses (V10).
//!
//! Only the events a value stays anchored to are committed, each under the name
//! a witnessed tick gives it, so its address is the same: the operation that
//! last moved each bucket and edge, each level change, and the conservation
//! check. Transfers that another one superseded, and the aggregation events,
//! exist only when a replay asks for them.

use std::collections::{BTreeMap, BTreeSet};

use causafera_core::CausalEventProposalKey;
use causafera_domains::{
    HydrologyEventPlan, HydrologyEvolutionLimits, HydrologyEvolutionModel,
    HydrologyEvolutionRequest, HydrologyOrigin, HydrologyRepresentationChange, process, substage,
};
use causafera_geography::{
    HydrologyCarrierKey, HydrologyForcingRecord, HydrologyResolutionState, TerrainChunk,
};
use causafera_types::{ChartChunkCoord, SimulationTime, TraceId};

use super::{HydrologyBucket, advanced_resolution, applied};
use crate::hydrology_events::HYDROLOGY_BATCH_SEQUENCE_OBJECT_ID;
use crate::{RuntimeError, RuntimeState};

pub(super) struct Inputs<'a> {
    pub(super) time: SimulationTime,
    pub(super) terrain: &'a BTreeMap<ChartChunkCoord, TerrainChunk>,
    pub(super) due: &'a [HydrologyForcingRecord],
    pub(super) resolution: &'a BTreeMap<ChartChunkCoord, HydrologyResolutionState>,
    pub(super) representations: &'a [(HydrologyRepresentationChange, HydrologyEventPlan)],
}

pub(super) fn execute(state: &mut RuntimeState, inputs: Inputs<'_>) -> Result<(), RuntimeError> {
    let hydrology = &state.hydrology;
    let tick = HydrologyEvolutionModel::advance(
        &hydrology.fields,
        HydrologyEvolutionRequest {
            tick: inputs.time.raw(),
            metrics: &hydrology.metrics,
            terrain: inputs.terrain,
            active: &hydrology.active,
            conveyance: &hydrology.conveyance,
            boundaries: &hydrology.boundaries,
            forcing: inputs.due,
            resolution: inputs.resolution,
            resolution_policy: hydrology.resolution_policy,
            previous_conservation: hydrology.fields.conservation_last_change(),
            limits: HydrologyEvolutionLimits::default(),
            forcing_origin: state.traces.forcing_origin_identity(),
        },
    )?;

    let cell_keys = tick
        .cell_origins
        .iter()
        .map(|(cell, _, origin)| key(*origin, HydrologyCarrierKey::Cell(*cell)))
        .collect::<Result<Vec<_>, _>>()?;
    let edge_keys = tick
        .edge_origins
        .iter()
        .map(|(edge, origin)| key(*origin, HydrologyCarrierKey::Edge(*edge)))
        .collect::<Result<Vec<_>, _>>()?;
    let conservation_key = key(
        HydrologyOrigin {
            substage: substage::CONSERVATION,
            process_kind: process::CONSERVATION,
        },
        HydrologyCarrierKey::BatchNode(HYDROLOGY_BATCH_SEQUENCE_OBJECT_ID),
    )?;
    // One transfer moves several values, so keys repeat.
    let keys = cell_keys
        .iter()
        .chain(&edge_keys)
        .cloned()
        .chain(
            inputs
                .representations
                .iter()
                .map(|(_, event)| event.key.clone()),
        )
        .chain([conservation_key.clone()])
        .collect::<BTreeSet<_>>();
    let traces = state.traces.commit_hydrology_dense(inputs.time, keys)?;
    let trace = |key: &CausalEventProposalKey| -> Result<TraceId, RuntimeError> {
        traces
            .get(key)
            .copied()
            .ok_or(RuntimeError::HydrologyAnchorNotCommitted)
    };
    let conservation_trace = trace(&conservation_key)?;

    let mut after_fields = tick.after_state;
    for ((cell, bucket, _), key) in tick.cell_origins.iter().zip(&cell_keys) {
        let trace = trace(key)?;
        match bucket {
            HydrologyBucket::Surface => after_fields.install_surface_trace(*cell, trace)?,
            HydrologyBucket::Soil => after_fields.install_soil_trace(*cell, trace)?,
            HydrologyBucket::Groundwater => after_fields.install_groundwater_trace(*cell, trace)?,
            HydrologyBucket::ForcingInput => after_fields.install_forcing_trace(*cell, trace)?,
            other => return Err(RuntimeError::HydrologyBucketNotCellStorage(other.tag())),
        }
    }
    after_fields.install_conservation_trace(conservation_trace);
    let mut after_conveyance = tick.after_conveyance;
    for ((edge, _), key) in tick.edge_origins.iter().zip(&edge_keys) {
        after_conveyance.install_edge_trace(*edge, trace(key)?)?;
    }

    let forcing = applied(&state.hydrology.forcing, &tick.applied_forcing)?;
    let resolution = advanced_resolution(&state.hydrology, inputs.representations, &traces)?;
    let next_node_id = state.hydrology.next_node_id;
    state.apply_hydrology_tick(crate::hydrology_undo::HydrologyTickUpdate {
        fields: after_fields,
        conveyance: after_conveyance,
        forcing,
        resolution,
        next_node_id,
        conservation_trace,
        evidence: None,
    })
}

fn key(
    origin: HydrologyOrigin,
    carrier: HydrologyCarrierKey,
) -> Result<CausalEventProposalKey, RuntimeError> {
    Ok(CausalEventProposalKey::new(
        origin.substage,
        origin.process_kind,
        &carrier.encode(),
        0,
    )?)
}
