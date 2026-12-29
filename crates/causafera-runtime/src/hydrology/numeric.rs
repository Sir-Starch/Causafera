//! Committing a hydrology tick that was computed without witnesses (V10).
//!
//! Only the events a value stays anchored to are committed, each under the name
//! a witnessed tick gives it, so its address is the same: the operation that
//! last moved each bucket and edge, each level change, and the conservation
//! check. Transfers that another one superseded, and the aggregation events,
//! exist only when a replay asks for them.

use std::collections::BTreeMap;

use causafera_domains::{
    HydrologyEventPlan, HydrologyEvolutionModel, HydrologyEvolutionRequest, HydrologyOrigin,
    HydrologyPlanCache, HydrologyRepresentationChange, HydrologyWorkers, process, substage,
};
use causafera_geography::{
    HydrologyCarrierKey, HydrologyCellKey, HydrologyFieldSet, HydrologyForcingRecord,
    HydrologyResolutionState, TerrainChunk,
};
use causafera_types::{ChartChunkCoord, SimulationTime, TraceId};

use super::{HydrologyBucket, advanced_resolution, applied};
use crate::causal_ledger::DenseKey;
use crate::hydrology_events::HYDROLOGY_BATCH_SEQUENCE_OBJECT_ID;
use crate::{RuntimeError, RuntimeState};

const TOO_LONG: RuntimeError = RuntimeError::InvalidSnapshot("a carrier key is too long");

pub(super) struct Inputs<'a> {
    pub(super) time: SimulationTime,
    pub(super) terrain: &'a BTreeMap<ChartChunkCoord, TerrainChunk>,
    pub(super) due: &'a [HydrologyForcingRecord],
    pub(super) resolution: &'a BTreeMap<ChartChunkCoord, HydrologyResolutionState>,
    pub(super) representations: &'a [(HydrologyRepresentationChange, HydrologyEventPlan)],
    pub(super) plan: &'a mut HydrologyPlanCache,
}

pub(super) fn execute(state: &mut RuntimeState, inputs: Inputs<'_>) -> Result<(), RuntimeError> {
    let hydrology = &state.hydrology;
    let workers = std::sync::Arc::clone(&state.field_workers);
    let tick = HydrologyEvolutionModel::advance_with(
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
            limits: super::evolution_limits(true),
            forcing_origin: state.traces.forcing_origin_identity(),
        },
        inputs.plan,
        &workers,
    )?;

    // One slot for each value that has to be anchored: cell buckets, then edges,
    // then level changes, then the conservation check.
    let mut keys = Vec::with_capacity(tick.cell_origins.len() + tick.edge_origins.len() + 1);
    let mut cell_slots = Vec::with_capacity(tick.cell_origins.len());
    for part in cell_keys(&workers, &tick.cell_origins)? {
        let base = keys.len();
        keys.extend(part.keys);
        cell_slots.extend(part.slots.into_iter().map(|slot| base + slot));
    }
    let first_edge = keys.len();
    let edges: Vec<_> = tick.edge_origins.chunks(KEY_PART).collect();
    let edge_keys = workers.map(&edges, |_, part| {
        let mut carrier_bytes = Vec::new();
        part.iter()
            .map(|(edge, origin)| {
                key(
                    *origin,
                    HydrologyCarrierKey::Edge(*edge),
                    &mut carrier_bytes,
                )
            })
            .collect::<Result<Vec<_>, _>>()
    })?;
    keys.extend(edge_keys.into_iter().flatten());
    let first_representation = keys.len();
    for (_, event) in inputs.representations {
        keys.push(DenseKey::of(&event.key).ok_or(TOO_LONG)?);
    }
    keys.push(key(
        HydrologyOrigin {
            substage: substage::CONSERVATION,
            process_kind: process::CONSERVATION,
        },
        HydrologyCarrierKey::BatchNode(HYDROLOGY_BATCH_SEQUENCE_OBJECT_ID),
        &mut Vec::new(),
    )?);
    let t_anchor = causafera_core::cost_profile::span("hydrology.anchor");
    let traces = anchor(state, inputs.time, &keys)?;
    drop(t_anchor);
    let t_install = causafera_core::cost_profile::span("hydrology.install");
    let conservation_trace = traces[keys.len() - 1];

    let mut after_fields = tick.after_state;
    install_cell_traces(
        &workers,
        &mut after_fields,
        &tick.cell_origins,
        &cell_slots,
        &traces,
    )?;
    after_fields.install_conservation_trace(conservation_trace);
    let mut after_conveyance = tick.after_conveyance;
    after_conveyance.install_edge_traces(
        tick.edge_origins
            .iter()
            .map(|(edge, _)| *edge)
            .zip(traces[first_edge..].iter().copied()),
    )?;

    let forcing = applied(&state.hydrology.forcing, &tick.applied_forcing)?;
    let level_traces = inputs
        .representations
        .iter()
        .map(|(_, event)| event.key.clone())
        .zip(traces[first_representation..].iter().copied())
        .collect();
    let resolution = advanced_resolution(&state.hydrology, inputs.representations, &level_traces)?;
    let next_node_id = state.hydrology.next_node_id;
    drop(t_install);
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

/// How many values one thread names at a time.
const KEY_PART: usize = 1 << 14;

type CellOrigin = (HydrologyCellKey, HydrologyBucket, HydrologyOrigin);

/// The keys of a stretch of cell origins, and for every origin the position of
/// its key among them.
struct CellKeys {
    keys: Vec<DenseKey>,
    slots: Vec<usize>,
}

/// [`CellKeys`] of each stretch of `origins`, in order.
fn cell_keys(
    workers: &HydrologyWorkers,
    origins: &[CellOrigin],
) -> Result<Vec<CellKeys>, RuntimeError> {
    let parts: Vec<_> = origins.chunks(KEY_PART).collect();
    workers.map(&parts, |_, part| {
        let mut keys = Vec::with_capacity(part.len());
        let mut slots = Vec::with_capacity(part.len());
        let mut previous = None;
        let mut carrier_bytes = Vec::new();
        for (cell, _, origin) in part.iter() {
            // One operation usually moves several buckets of a cell, which
            // arrive together; `anchor` finds the repeats that do not.
            if previous != Some((*cell, *origin)) {
                keys.push(key(
                    *origin,
                    HydrologyCarrierKey::Cell(*cell),
                    &mut carrier_bytes,
                )?);
                previous = Some((*cell, *origin));
            }
            slots.push(keys.len() - 1);
        }
        Ok(CellKeys { keys, slots })
    })
}

/// Installs each moved bucket's trace. `origins` ascend by cell, so each
/// chunk's are one stretch, and chunks are installed apart from one another.
fn install_cell_traces(
    workers: &HydrologyWorkers,
    fields: &mut HydrologyFieldSet,
    origins: &[CellOrigin],
    slots: &[usize],
    traces: &[TraceId],
) -> Result<(), RuntimeError> {
    const NOT_RESIDENT: RuntimeError =
        RuntimeError::InvalidSnapshot("a moved bucket is not resident");
    let mut parts = Vec::new();
    let (mut rest, mut rest_slots) = (origins, slots);
    for (chunk, field) in fields.chunk_fields_mut() {
        let end = rest.partition_point(|(cell, ..)| cell.chunk() <= chunk);
        let (own, tail) = rest.split_at(end);
        let (own_slots, slot_tail) = rest_slots.split_at(end);
        if !own.is_empty() {
            parts.push((chunk, field, own, own_slots));
        }
        (rest, rest_slots) = (tail, slot_tail);
    }
    if !rest.is_empty() {
        return Err(NOT_RESIDENT);
    }
    workers.map_owned(parts, |(chunk, field, origins, slots)| {
        for ((cell, bucket, _), &slot) in origins.iter().zip(slots) {
            if cell.chunk() != chunk {
                return Err(NOT_RESIDENT);
            }
            let (ordinal, trace) = (cell.cell_ordinal(), traces[slot]);
            match bucket {
                HydrologyBucket::Surface => field.install_surface_trace(ordinal, trace)?,
                HydrologyBucket::Soil => field.install_soil_trace(ordinal, trace)?,
                HydrologyBucket::Groundwater => field.install_groundwater_trace(ordinal, trace)?,
                HydrologyBucket::ForcingInput => field.install_forcing_trace(ordinal, trace)?,
                other => return Err(RuntimeError::HydrologyBucketNotCellStorage(other.tag())),
            }
        }
        Ok::<_, RuntimeError>(())
    })?;
    Ok(())
}

/// Commits each distinct key once, in key order, and returns the handle of
/// every slot of `keys`.
fn anchor(
    state: &mut RuntimeState,
    time: SimulationTime,
    keys: &[DenseKey],
) -> Result<Vec<TraceId>, RuntimeError> {
    let mut order = (0..keys.len()).collect::<Vec<_>>();
    // Slots with equal keys get the same handle, so their order is not seen.
    state
        .field_workers
        .sort_unstable_by(&mut order, |&left, &right| keys[left].cmp(&keys[right]));
    let distinct = || order.chunk_by(|&left, &right| keys[left] == keys[right]);
    let handles = state.traces.commit_hydrology_dense(
        time,
        distinct().map(|slots| &keys[slots[0]]),
        &state.field_workers,
    )?;
    let mut traces = vec![TraceId::new(0); keys.len()];
    for (slots, handle) in distinct().zip(handles) {
        for &slot in slots {
            traces[slot] = handle;
        }
    }
    Ok(traces)
}

fn key(
    origin: HydrologyOrigin,
    carrier: HydrologyCarrierKey,
    buffer: &mut Vec<u8>,
) -> Result<DenseKey, RuntimeError> {
    carrier.encode_into(buffer);
    DenseKey::new(origin.substage, origin.process_kind, buffer, 0).ok_or(TOO_LONG)
}
