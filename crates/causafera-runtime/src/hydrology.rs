//! The runtime's hydrology state and the Physics system that advances it.
//!
//! Geography owns what water is, the domain owns how it moves, and this module
//! owns the authoritative commit: it hands the solver one frozen state, turns the
//! resulting logical DAG into a causal batch, and installs the after-state only
//! once every event has committed.
//!
//! See `plans/hydrology.md` §5 and §10.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use causafera_core::provenance::{CausalDagBatchLimits, StateFingerprint};
use causafera_core::{
    Criticality, DomainEvidenceRecord, EvidenceDecoderRegistry, EvidenceSchemaId,
    EvidenceSchemaVersion, HistoryError, Phase, RandomStream, System,
};
use causafera_domains::{
    HydrologyBucket, HydrologyEventPlan, HydrologyEvolutionLimits, HydrologyEvolutionModel,
    HydrologyEvolutionProposal, HydrologyEvolutionRequest, HydrologyPlanCache,
    HydrologyRepresentationChange, HydrologyResolutionPolicy, HydrologyTerminalLeaf,
    HydrologyTransferReceipt,
};
use causafera_geography::{
    HydrologyActiveRegion, HydrologyBoundaryMap, HydrologyCarrierKey, HydrologyCellKey,
    HydrologyConveyanceGraph, HydrologyFieldSet, HydrologyForcingRecord, HydrologyGridMetrics,
    HydrologyResolutionState, TerrainChunk,
};
use causafera_persistence::LittleEndianEncoder;
use causafera_types::{ChartChunkCoord, SimulationTime, TraceId};

use crate::hydrology_events::{
    HydrologyBatchInputs, HydrologyObjectRegistry, build_hydrology_batch,
};
use crate::{RuntimeError, RuntimeState};

mod numeric;

pub const HYDROLOGY_FORCING_EVIDENCE_SCHEMA: EvidenceSchemaId = EvidenceSchemaId::new(0x0014_1801);
pub const HYDROLOGY_STORAGE_EVIDENCE_SCHEMA: EvidenceSchemaId = EvidenceSchemaId::new(0x0014_1802);
pub const HYDROLOGY_TRANSFER_EVIDENCE_SCHEMA: EvidenceSchemaId = EvidenceSchemaId::new(0x0014_1803);
pub const HYDROLOGY_CONSERVATION_EVIDENCE_SCHEMA: EvidenceSchemaId =
    EvidenceSchemaId::new(0x0014_1804);
pub const HYDROLOGY_BOOTSTRAP_EVIDENCE_SCHEMA: EvidenceSchemaId =
    EvidenceSchemaId::new(0x0014_1805);
pub const HYDROLOGY_EVIDENCE_VERSION: EvidenceSchemaVersion = EvidenceSchemaVersion::new(1, 0);

/// Registers the hydrology replay codecs in the caller-owned history registry.
pub fn register_hydrology_evidence_decoders(
    registry: &mut EvidenceDecoderRegistry,
) -> Result<(), HistoryError> {
    for schema in [
        HYDROLOGY_FORCING_EVIDENCE_SCHEMA,
        HYDROLOGY_STORAGE_EVIDENCE_SCHEMA,
        HYDROLOGY_TRANSFER_EVIDENCE_SCHEMA,
        HYDROLOGY_CONSERVATION_EVIDENCE_SCHEMA,
        HYDROLOGY_BOOTSTRAP_EVIDENCE_SCHEMA,
    ] {
        registry
            .register_typed(crate::hydrology_validation::HydrologyEvidenceDecoder { schema })?;
    }
    Ok(())
}

/// Bootstrap adapter for the later history-bootstrap caller, before the first tick.
pub fn hydrology_bootstrap_evidence(
    state: &HydrologyRuntimeState,
    time: SimulationTime,
    anchor: TraceId,
) -> Result<Option<DomainEvidenceRecord>, RuntimeError> {
    if !state.enabled {
        return Ok(None);
    }
    let payload = crate::snapshot_sections::encode_hydrology_section(state);
    evidence_record(
        anchor,
        HYDROLOGY_BOOTSTRAP_EVIDENCE_SCHEMA,
        time,
        vec![anchor],
        anchor.raw().to_le_bytes().to_vec(),
        payload,
    )
    .map(Some)
}

/// The first synthetic node number a state that has built none hands out.
const FIRST_NODE_ID: u64 = 1;

/// Everything the runtime holds for hydrology.
///
/// Grouped rather than spread across `RuntimeState`: the plan is explicit that
/// modules stay cohesive and that unrelated state does not accumulate in
/// `runtime.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HydrologyRuntimeState {
    pub enabled: bool,
    pub fields: HydrologyFieldSet,
    pub conveyance: HydrologyConveyanceGraph,
    pub boundaries: HydrologyBoundaryMap,
    pub metrics: HydrologyGridMetrics,
    pub active: HydrologyActiveRegion,
    pub resolution: BTreeMap<ChartChunkCoord, HydrologyResolutionState>,
    pub resolution_policy: HydrologyResolutionPolicy,
    /// The whole schedule, including records already applied. An applied record
    /// stays persisted so its origin identity and allocation inputs survive typed
    /// receipt eviction.
    pub forcing: Vec<HydrologyForcingRecord>,
    /// Shared and never changed in place, so that a root can tell by identity
    /// that its pages are as they were.
    pub registry: Arc<HydrologyObjectRegistry>,
    /// The persisted counter every synthetic aggregation node draws from. Shared
    /// across coarse-input trees, coarse process events, and the terminal tree, in
    /// that order, so import can reproduce every identifier.
    pub next_node_id: u64,
    /// The latest retained typed batches, keyed by their conservation trace.
    pub receipts: BTreeMap<TraceId, Vec<HydrologyTransferReceipt>>,
    pub conservation_receipts: BTreeMap<TraceId, causafera_domains::HydrologyConservationReceipt>,
    /// Retained conservation traces in tick order, which is the eviction order.
    pub retained_batches: Vec<TraceId>,
}

impl HydrologyRuntimeState {
    /// The state a session that did not ask for water holds.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            fields: HydrologyFieldSet::default(),
            conveyance: HydrologyConveyanceGraph::default(),
            boundaries: HydrologyBoundaryMap::default(),
            metrics: HydrologyGridMetrics::default(),
            active: HydrologyActiveRegion::default(),
            resolution: BTreeMap::new(),
            resolution_policy: HydrologyResolutionPolicy::DISABLED,
            forcing: Vec::new(),
            registry: Arc::default(),
            // One, not zero: object ID zero belongs to the batch-sequence object
            // the conservation event settles.
            next_node_id: FIRST_NODE_ID,
            receipts: BTreeMap::new(),
            conservation_receipts: BTreeMap::new(),
            retained_batches: Vec::new(),
        }
    }
}

impl Default for HydrologyRuntimeState {
    fn default() -> Self {
        Self::disabled()
    }
}

/// The Physics system that advances hydrology.
///
/// Registered after every existing system in `Runtime::new`. Appending is the
/// whole point: `StreamKey { world_seed, time, phase, system_id }` seeds each
/// system's `RandomStream`, so inserting anywhere but last would renumber every
/// later system and silently reseed it (plan risk R7).
pub(crate) struct HydrologyRuntimeSystem {
    state: Arc<Mutex<RuntimeState>>,
    next_time: SimulationTime,
    terrain: TerrainCache,
    plan: HydrologyPlanCache,
}

/// The terrain every resident hydrology chunk sits on, generated by the function
/// the terrain carrier uses, so hydrology reads the ground the rest of the engine
/// reads.
///
/// It is a function of the world seed and the chunk alone, so it is generated
/// once. Its provenance names the tick that generated it; the solver
/// reads elevations and no provenance.
#[derive(Default)]
struct TerrainCache {
    seed: u64,
    chunks: BTreeMap<ChartChunkCoord, TerrainChunk>,
}

impl HydrologyRuntimeSystem {
    pub(crate) fn new(state: Arc<Mutex<RuntimeState>>) -> Self {
        Self {
            state,
            next_time: SimulationTime::new(1),
            terrain: TerrainCache::default(),
            plan: HydrologyPlanCache::default(),
        }
    }

    fn execute(&mut self) -> Result<(), RuntimeError> {
        let _cost = causafera_core::cost_profile::span("hydrology.execute");

        let mut state = self.state.lock().map_err(|_| RuntimeError::StatePoisoned)?;
        if state.failure.is_some() || !state.hydrology.enabled {
            self.next_time = self.next_time.tick();
            return Ok(());
        }
        let tick = self.next_time.raw();
        self.terrain.refresh(&state);
        let terrain = &self.terrain.chunks;

        // Only records scheduled for this tick and not yet applied. A record is
        // handed to the solver once; the schedule keeps it afterwards so its
        // origin and its allocation inputs stay inspectable.
        let due: Vec<HydrologyForcingRecord> = state
            .hydrology
            .forcing
            .iter()
            .filter(|record| record.scheduled_tick() == tick && record.applied_at().is_none())
            .cloned()
            .collect();

        // The engine's own resolution field, read through the runtime adapter: it
        // is validated against the resident/active rules and reduced to the level
        // each chunk evaluates at this tick. A level committed in
        // `Phase::Resolution` reaches hydrology here, one tick later, because
        // Physics had already completed when it changed.
        let levels = resolution_levels(&state)?;
        let representations = plan_representations(&state.hydrology, &levels)?;
        let resolution = evaluated_resolution(&state.hydrology, &levels)?;

        if state.traces.unaudited() {
            numeric::execute(
                &mut state,
                numeric::Inputs {
                    time: self.next_time,
                    terrain,
                    due: &due,
                    plan: &mut self.plan,
                    resolution: &resolution,
                    representations: &representations,
                },
            )?;
            self.next_time = self.next_time.tick();
            return Ok(());
        }

        let proposal = {
            let hydrology = &state.hydrology;
            HydrologyEvolutionModel::propose(
                &hydrology.fields,
                HydrologyEvolutionRequest {
                    tick,
                    metrics: &hydrology.metrics,
                    terrain,
                    active: &hydrology.active,
                    conveyance: &hydrology.conveyance,
                    boundaries: &hydrology.boundaries,
                    forcing: &due,
                    resolution: &resolution,
                    resolution_policy: hydrology.resolution_policy,
                    previous_conservation: hydrology.fields.conservation_last_change(),
                    limits: evolution_limits(state.traces.table().is_some()),
                    forcing_origin: state.traces.forcing_origin_identity(),
                },
            )?
        };

        self.commit(&mut state, &proposal, &representations)?;
        self.next_time = self.next_time.tick();
        Ok(())
    }

    /// Commit the whole batch, then install the after-state.
    ///
    /// In that order and never the reverse: `commit_dag_batch` either appends the
    /// complete batch or leaves the store byte-identical, so a refusal here leaves
    /// the world exactly as the tick found it.
    fn commit(
        &self,
        state: &mut RuntimeState,
        proposal: &HydrologyEvolutionProposal,
        representations: &[(HydrologyRepresentationChange, HydrologyEventPlan)],
    ) -> Result<(), RuntimeError> {
        let _cost = causafera_core::cost_profile::span("hydrology.commit");

        let origins: Vec<TraceId> = state
            .hydrology
            .forcing
            .iter()
            .filter(|record| {
                proposal
                    .applied_forcing()
                    .contains(&(record.scheduled_tick(), record.forcing_id()))
            })
            .map(HydrologyForcingRecord::origin_trace)
            .collect();

        // A level change is a state change like any other: its event travels in
        // this tick's batch and its leaf is in the same terminal tree, so the
        // conservation event reaches it. The tick already evaluated at the new
        // level, which is what makes the event a record of what happened rather
        // than an announcement of what will.
        let mut events: Vec<HydrologyEventPlan> = causafera_core::cost_profile::cloned(
            "clone.hydrology.proposal_events",
            proposal.events(),
        );
        let mut terminal_leaves: Vec<HydrologyTerminalLeaf> = proposal.terminal_leaves().to_vec();
        for (change, event) in representations {
            terminal_leaves.push(HydrologyTerminalLeaf {
                carrier_bytes: causafera_geography::HydrologyCarrierKey::ResolutionChunk(
                    change.chunk,
                )
                .encode(),
                bucket_tag: HydrologyBucket::Resolution.tag(),
                event: event.key.clone(),
            });
            events.push(event.clone());
        }

        let batch = build_hydrology_batch(HydrologyBatchInputs {
            handles: state.traces.table(),
            registry: &state.hydrology.registry,
            events: &events,
            terminal_leaves: &terminal_leaves,
            coarse_processes: proposal.coarse_processes(),
            conservation: proposal.conservation(),
            batch_sequence: proposal.batch_sequence(),
            previous_conservation: state.hydrology.fields.conservation_last_change(),
            forcing_origins: origins,
            // A V9 history numbers synthetic nodes once across all its ticks.
            // A V10 event is named by its own tick, and so are its nodes: what
            // an event targets must not depend on how many ticks before it
            // were recorded.
            next_node_id: if state.traces.table().is_some() {
                FIRST_NODE_ID
            } else {
                state.hydrology.next_node_id
            },
        })?;
        #[cfg(test)]
        crate::event_order::capture_hydrology_batch(&batch.proposals);

        let limits = CausalDagBatchLimits {
            max_causes_per_event: causafera_geography::MAX_HYDROLOGY_CAUSES_PER_EVENT,
            max_effects_per_event: causafera_geography::MAX_HYDROLOGY_EFFECTS_PER_EVENT,
        };
        let traces = state.traces.commit_dag(
            self.next_time,
            Phase::Physics,
            batch.proposals.clone(),
            limits,
        )?;
        let conservation_trace = *traces
            .get(&batch.conservation_key)
            .ok_or(RuntimeError::HydrologyConservationNotCommitted)?;

        // Every anchor the tick moved, resolved from the committed batch. A
        // bucket whose settlement event is missing from the map would mean the
        // store committed a different batch than the one that was built.
        let anchors_cost = causafera_core::cost_profile::span("hydrology.anchor_after_state");
        let mut after_fields = causafera_core::cost_profile::cloned(
            "clone.hydrology.after_state",
            proposal.after_state(),
        );
        for change in proposal.cell_changes() {
            let trace = *traces
                .get(&change.settlement_event)
                .ok_or(RuntimeError::HydrologyAnchorNotCommitted)?;
            // Named per bucket rather than dispatched on a tag: only three of the
            // receipt buckets are cell storage, and the match says which.
            match change.bucket {
                HydrologyBucket::Surface => {
                    after_fields.install_surface_trace(change.cell, trace)?;
                }
                HydrologyBucket::Soil => after_fields.install_soil_trace(change.cell, trace)?,
                HydrologyBucket::Groundwater => {
                    after_fields.install_groundwater_trace(change.cell, trace)?;
                }
                HydrologyBucket::ForcingInput => {
                    after_fields.install_forcing_trace(change.cell, trace)?;
                }
                other => return Err(RuntimeError::HydrologyBucketNotCellStorage(other.tag())),
            }
        }
        for settlement in proposal.forcing_settlements() {
            let trace = *traces
                .get(&settlement.settlement_event)
                .ok_or(RuntimeError::HydrologyAnchorNotCommitted)?;
            after_fields.install_forcing_trace(settlement.cell, trace)?;
        }
        after_fields.install_conservation_trace(conservation_trace);

        let mut after_conveyance = proposal.after_conveyance().clone();
        for change in proposal.edge_changes() {
            let trace = *traces
                .get(&change.settlement_event)
                .ok_or(RuntimeError::HydrologyAnchorNotCommitted)?;
            after_conveyance.install_edge_trace(change.edge, trace)?;
        }

        let after_forcing = applied(&state.hydrology.forcing, proposal.applied_forcing())?;

        // The new anchor is the committed representation event, and the prior one
        // was its cause. Written after the commit for the same reason every other
        // anchor is: an anchor naming a trace that does not exist is worse than no
        // level change at all.
        let after_resolution = advanced_resolution(&state.hydrology, representations, &traces)?;

        drop(anchors_cost);
        state
            .traces
            .note_transfer_events(proposal.transfer_receipts(), &traces)?;
        let evidence = hydrology_tick_evidence(
            self.next_time,
            proposal,
            &traces,
            conservation_trace,
            &after_forcing,
        )?;
        state.stage_history_evidence(&evidence)?;

        state.apply_hydrology_tick(crate::hydrology_undo::HydrologyTickUpdate {
            fields: after_fields,
            conveyance: after_conveyance,
            forcing: after_forcing,
            resolution: after_resolution,
            next_node_id: batch.next_node_id,
            conservation_trace,
            evidence: Some((
                proposal.transfer_receipts().to_vec(),
                *proposal.conservation(),
            )),
        })?;
        Ok(())
    }
}

/// The forcing schedule with this tick's records marked applied.
fn applied(
    forcing: &[HydrologyForcingRecord],
    keys: &[(u64, u64)],
) -> Result<Vec<HydrologyForcingRecord>, RuntimeError> {
    let mut after = causafera_core::cost_profile::cloned("clone.hydrology.forcing", forcing);
    for (scheduled_tick, forcing_id) in keys {
        let record = after
            .iter_mut()
            .find(|record| record.key() == (*scheduled_tick, *forcing_id))
            .ok_or(RuntimeError::HydrologyForcingRecordUnknown)?;
        record.mark_applied(*scheduled_tick)?;
    }
    Ok(after)
}

/// The resolution states after this tick's level changes, each anchored to the
/// event that made it.
fn advanced_resolution(
    hydrology: &crate::HydrologyRuntimeState,
    representations: &[(HydrologyRepresentationChange, HydrologyEventPlan)],
    traces: &BTreeMap<causafera_core::CausalEventProposalKey, TraceId>,
) -> Result<BTreeMap<ChartChunkCoord, HydrologyResolutionState>, RuntimeError> {
    let mut after =
        causafera_core::cost_profile::cloned("clone.hydrology.resolution", &hydrology.resolution);
    for (change, event) in representations {
        let trace = *traces
            .get(&event.key)
            .ok_or(RuntimeError::HydrologyAnchorNotCommitted)?;
        after.insert(
            change.chunk,
            HydrologyResolutionState::new(change.to_level, trace)?,
        );
    }
    Ok(after)
}

fn hydrology_tick_evidence(
    time: SimulationTime,
    proposal: &HydrologyEvolutionProposal,
    traces: &BTreeMap<causafera_core::CausalEventProposalKey, TraceId>,
    conservation_trace: TraceId,
    forcing: &[HydrologyForcingRecord],
) -> Result<Vec<DomainEvidenceRecord>, RuntimeError> {
    let _cost = causafera_core::cost_profile::span("hydrology.evidence");

    let mut records = Vec::new();
    for (scheduled_tick, forcing_id) in proposal.applied_forcing() {
        let source = forcing
            .iter()
            .find(|record| record.key() == (*scheduled_tick, *forcing_id))
            .ok_or(RuntimeError::HydrologyForcingRecordUnknown)?;
        let mut payload = Vec::new();
        let mut enc = LittleEndianEncoder::new(&mut payload);
        for value in [
            source.scheduled_tick(),
            source.forcing_id(),
            source.origin_trace().raw(),
            source.producer_policy_schema(),
            source.precipitation_volume().get(),
            source.potential_et_volume().get(),
            source.external_inflow_volume().get(),
            source.applied_at().unwrap_or(0),
        ] {
            enc.write_u64(value);
        }
        enc.write_u64(
            u64::try_from(source.targets().len()).map_err(|_| HistoryError::ArithmeticOverflow)?,
        );
        for target in source.targets() {
            enc.write_bytes(&HydrologyCarrierKey::Cell(target.cell).encode());
            enc.write_u64(target.weight.get());
        }
        let mut key = conservation_trace.raw().to_le_bytes().to_vec();
        key.extend_from_slice(&scheduled_tick.to_le_bytes());
        key.extend_from_slice(&forcing_id.to_le_bytes());
        records.push(evidence_record(
            conservation_trace,
            HYDROLOGY_FORCING_EVIDENCE_SCHEMA,
            time,
            vec![source.origin_trace(), conservation_trace],
            key,
            payload,
        )?);
    }
    for (index, change) in proposal.cell_changes().iter().enumerate() {
        let settlement = *traces
            .get(&change.settlement_event)
            .ok_or(RuntimeError::HydrologyAnchorNotCommitted)?;
        let mut payload = Vec::with_capacity(17);
        payload.push(change.bucket.tag());
        payload.extend_from_slice(&change.before.get().to_le_bytes());
        payload.extend_from_slice(&change.after.get().to_le_bytes());
        records.push(evidence_record(
            conservation_trace,
            HYDROLOGY_STORAGE_EVIDENCE_SCHEMA,
            time,
            vec![settlement, conservation_trace],
            evidence_storage_key(
                conservation_trace,
                index,
                HydrologyCarrierKey::Cell(change.cell),
                change.bucket,
            )?,
            payload,
        )?);
    }
    for (index, change) in proposal.edge_changes().iter().enumerate() {
        let settlement = *traces
            .get(&change.settlement_event)
            .ok_or(RuntimeError::HydrologyAnchorNotCommitted)?;
        let mut payload = Vec::with_capacity(17);
        payload.push(HydrologyBucket::Conveyance.tag());
        payload.extend_from_slice(&change.before.get().to_le_bytes());
        payload.extend_from_slice(&change.after.get().to_le_bytes());
        records.push(evidence_record(
            conservation_trace,
            HYDROLOGY_STORAGE_EVIDENCE_SCHEMA,
            time,
            vec![settlement, conservation_trace],
            evidence_storage_key(
                conservation_trace,
                proposal.cell_changes().len() + index,
                HydrologyCarrierKey::Edge(change.edge),
                HydrologyBucket::Conveyance,
            )?,
            payload,
        )?);
    }
    for (index, receipt) in proposal.transfer_receipts().iter().enumerate() {
        let mut payload = Vec::new();
        let mut enc = LittleEndianEncoder::new(&mut payload);
        enc.write_u64(receipt.batch_sequence());
        enc.write_u64(receipt.tick());
        enc.write_u32(receipt.process_kind());
        for carrier in [receipt.source(), receipt.target()] {
            let bytes = carrier.encode();
            enc.write_u8(u8::try_from(bytes.len()).map_err(|_| HistoryError::ArithmeticOverflow)?);
            enc.write_bytes(&bytes);
        }
        enc.write_u8(receipt.source_bucket().tag());
        enc.write_u8(receipt.target_bucket().tag());
        for value in [
            receipt.requested(),
            receipt.accepted(),
            receipt.unaccepted(),
            receipt.source_before(),
            receipt.source_after(),
            receipt.target_before(),
            receipt.target_after(),
        ] {
            enc.write_u64(value.get());
        }
        enc.write_u64(
            u64::try_from(receipt.causal_parents().len())
                .map_err(|_| HistoryError::ArithmeticOverflow)?,
        );
        for parent in receipt.causal_parents() {
            enc.write_u64(parent.raw());
        }
        enc.write_u64(receipt.forcing_origin().map_or(0, TraceId::raw));
        let mut anchors = vec![conservation_trace];
        anchors.extend_from_slice(receipt.causal_parents());
        anchors.extend(receipt.forcing_origin());
        for event in [receipt.transfer_event(), receipt.storage_event()] {
            let trace = event
                .map(|event| {
                    traces
                        .get(event)
                        .copied()
                        .ok_or(RuntimeError::HydrologyAnchorNotCommitted)
                })
                .transpose()?;
            if let Some(trace) = trace {
                anchors.push(trace);
            }
            enc.write_u64(trace.map_or(0, TraceId::raw));
        }
        for event in [receipt.transfer_event(), receipt.storage_event()] {
            let bytes = event.map_or(&[][..], causafera_core::CausalEventProposalKey::bytes);
            enc.write_u32(
                u32::try_from(bytes.len()).map_err(|_| HistoryError::ArithmeticOverflow)?,
            );
            enc.write_bytes(bytes);
        }
        records.push(evidence_record(
            conservation_trace,
            HYDROLOGY_TRANSFER_EVIDENCE_SCHEMA,
            time,
            anchors,
            evidence_index_key(conservation_trace, index)?,
            payload,
        )?);
    }
    let conservation = proposal.conservation();
    let mut payload = Vec::with_capacity(208);
    payload.extend_from_slice(&conservation.tick().to_le_bytes());
    payload.extend_from_slice(&conservation.batch_sequence().to_le_bytes());
    for term in [
        conservation.surface_before(),
        conservation.soil_before(),
        conservation.groundwater_before(),
        conservation.conveyance_before(),
        conservation.surface_after(),
        conservation.soil_after(),
        conservation.groundwater_after(),
        conservation.conveyance_after(),
        conservation.accepted_precipitation(),
        conservation.accepted_external_inflow(),
        conservation.accepted_evapotranspiration(),
        conservation.boundary_exports(),
    ] {
        payload.extend_from_slice(&term.to_le_bytes());
    }
    records.push(evidence_record(
        conservation_trace,
        HYDROLOGY_CONSERVATION_EVIDENCE_SCHEMA,
        time,
        vec![conservation_trace],
        conservation_trace.raw().to_le_bytes().to_vec(),
        payload,
    )?);
    records.sort_unstable();
    Ok(records)
}

fn evidence_index_key(trace: TraceId, index: usize) -> Result<Vec<u8>, HistoryError> {
    let mut key = trace.raw().to_le_bytes().to_vec();
    key.extend_from_slice(
        &u64::try_from(index)
            .map_err(|_| HistoryError::ArithmeticOverflow)?
            .to_le_bytes(),
    );
    Ok(key)
}

fn evidence_storage_key(
    trace: TraceId,
    index: usize,
    carrier: HydrologyCarrierKey,
    bucket: HydrologyBucket,
) -> Result<Vec<u8>, HistoryError> {
    let mut key = evidence_index_key(trace, index)?;
    key.push(bucket.tag());
    key.extend_from_slice(&carrier.encode());
    Ok(key)
}

fn evidence_record(
    commit: TraceId,
    schema: EvidenceSchemaId,
    time: SimulationTime,
    mut anchors: Vec<TraceId>,
    key: Vec<u8>,
    payload: Vec<u8>,
) -> Result<DomainEvidenceRecord, RuntimeError> {
    anchors.sort_unstable();
    anchors.dedup();
    causafera_core::cost_profile::hashed(payload.len() as u64);
    let digest = StateFingerprint::new(*blake3::hash(&payload).as_bytes());
    Ok(DomainEvidenceRecord::new(
        commit.raw(),
        schema,
        HYDROLOGY_EVIDENCE_VERSION,
        Criticality::ReplayRequired,
        time,
        anchors,
        key,
        payload,
        digest,
    )?)
}

impl System for HydrologyRuntimeSystem {
    fn run(&mut self, _stream: &mut RandomStream) {
        if let Err(error) = self.execute()
            && let Ok(mut state) = self.state.lock()
        {
            state.failure.get_or_insert(error);
        }
    }

    fn restore_time(&mut self, time: SimulationTime) {
        self.next_time = time;
    }
}

/// The level each resident hydrology chunk evaluates at this tick.
///
/// This is the resolution adapter the plan puts in the runtime. `ResolutionField`
/// is already keyed directly by `ChartChunkCoord`, so there is no ID mapping to
/// do; what there is to do is refuse the disagreements a chunk-keyed lookup would
/// otherwise paper over. Hydrology's resident set must equal the resident terrain
/// set, every resident chunk must have exactly one entry, and a level above the
/// policy is refused rather than clamped — a clamped level would silently
/// evaluate a chunk at a detail nobody chose.
///
/// Extra entries for chunks hydrology does not hold are ignored: the field covers
/// the whole runtime, and a chunk without water is not hydrology's to object to.
///
/// See `plans/hydrology.md` §4, §9 and verification gate V32.
fn resolution_levels(state: &RuntimeState) -> Result<BTreeMap<ChartChunkCoord, u8>, RuntimeError> {
    let hydrology = &state.hydrology;
    let policy = hydrology.resolution_policy;
    let mut levels = BTreeMap::new();
    for chunk in hydrology.fields.fields().keys() {
        if !state.active_chunks.contains_key(chunk) {
            return Err(RuntimeError::HydrologyResidencyMismatch);
        }
        if !policy.enabled {
            // A disabled policy evaluates everything at level zero while keeping
            // the same canonical fine state. The engine may still be resolving
            // other subsystems; hydrology simply does not follow it.
            levels.insert(*chunk, 0);
            continue;
        }
        let entry = state
            .resolution
            .entry(*chunk)
            .ok_or(RuntimeError::HydrologyResolutionEntryMissing)?;
        if entry.level > policy.max_level {
            return Err(RuntimeError::HydrologyResolutionLevelUnsupported { level: entry.level });
        }
        levels.insert(*chunk, entry.level);
    }
    if state.active_chunks.len() != hydrology.fields.fields().len() {
        return Err(RuntimeError::HydrologyResidencyMismatch);
    }
    Ok(levels)
}

/// One representation change per chunk whose level actually moved.
fn plan_representations(
    hydrology: &HydrologyRuntimeState,
    levels: &BTreeMap<ChartChunkCoord, u8>,
) -> Result<Vec<(HydrologyRepresentationChange, HydrologyEventPlan)>, RuntimeError> {
    let mut changes = Vec::new();
    for (chunk, level) in levels {
        let current = *hydrology
            .resolution
            .get(chunk)
            .ok_or(RuntimeError::HydrologyResolutionEntryMissing)?;
        if current.level() == *level {
            continue;
        }
        changes.push(causafera_domains::representation_change(
            *chunk,
            current,
            *level,
            hydrology.resolution_policy,
        )?);
    }
    Ok(changes)
}

/// The per-chunk resolution state this tick evaluates against.
///
/// The level is the engine's; the anchor is still the persisted one, because the
/// event that will become the new anchor has not committed yet. Nothing in the
/// solver reads the anchor — the runtime installs it after the commit.
fn evaluated_resolution(
    hydrology: &HydrologyRuntimeState,
    levels: &BTreeMap<ChartChunkCoord, u8>,
) -> Result<BTreeMap<ChartChunkCoord, HydrologyResolutionState>, RuntimeError> {
    let mut evaluated = BTreeMap::new();
    for (chunk, level) in levels {
        let current = *hydrology
            .resolution
            .get(chunk)
            .ok_or(RuntimeError::HydrologyResolutionEntryMissing)?;
        evaluated.insert(
            *chunk,
            HydrologyResolutionState::new(*level, current.last_change())?,
        );
    }
    Ok(evaluated)
}

/// The bounds one tick is solved within.
///
/// A legacy history persists a receipt for every transfer, and its cap on a
/// tick's transfers is for those. A V10 session persists none, so it is held
/// only to what the largest admitted world can move: a cell takes part in fewer
/// than sixteen transfers a tick.
fn evolution_limits(v10: bool) -> HydrologyEvolutionLimits {
    let mut limits = HydrologyEvolutionLimits::default();
    if v10 {
        limits.max_transfers_per_tick = causafera_geography::MAX_HYDROLOGY_CELLS * 16;
    }
    limits
}

impl TerrainCache {
    fn refresh(&mut self, state: &RuntimeState) {
        let seed = state.config.deterministic.world_seed;
        let resident = state.hydrology.fields.fields();
        if self.seed == seed && self.chunks.keys().eq(resident.keys()) {
            return;
        }
        self.seed = seed;
        self.chunks = resident
            .keys()
            .map(|chunk| {
                (
                    *chunk,
                    crate::deterministic_terrain_chunk(
                        seed,
                        *chunk,
                        state.hydrology.fields.conservation_last_change(),
                    ),
                )
            })
            .collect();
    }
}

/// Every cell the registry has to address, in canonical order.
pub(crate) fn registry_cells(fields: &HydrologyFieldSet) -> Vec<HydrologyCellKey> {
    let mut cells = Vec::with_capacity(fields.cell_count());
    for (chunk, field) in fields.fields() {
        for ordinal in 0..field.cells().len() {
            if let Ok(cell) = HydrologyCellKey::new(*chunk, ordinal as u16) {
                cells.push(cell);
            }
        }
    }
    cells
}

// ---------------------------------------------------------------------------
// Causal initialization from configuration
// ---------------------------------------------------------------------------

/// Build hydrology state from the configured numbers and the terrain under it.
///
/// Purely numeric. Nothing here names a basin, a river, a supply, or a rainfall
/// event: what a session configures are measured quantities, and what this
/// produces is the per-cell substrate those quantities and the real ground imply.
/// Surface roughness, cell area, edge length, and the timestep are all causal
/// inputs rather than recorded metadata (§4).
pub(crate) fn build_hydrology_state(
    config: &crate::HydrologyConfig,
    world_seed: u64,
    active_chunks: &[ChartChunkCoord],
    bootstrap_trace: TraceId,
) -> Result<HydrologyRuntimeState, RuntimeError> {
    use causafera_geography::{
        FaceDirection, HydraulicFraction, HydraulicSubstrateCell, HydraulicSubstrateParts,
        HydrologyCellState, HydrologyCellStorage, HydrologyConveyanceEdge, HydrologyEdgeKey,
        HydrologyExteriorFaceKey, HydrologyField, SURFACE_CELL_COUNT,
    };
    use causafera_types::WaterVolume;

    let mut state = HydrologyRuntimeState::disabled();
    if !config.enabled {
        return Ok(state);
    }
    let parameters = config
        .bootstrap_parameters
        .as_ref()
        .ok_or(RuntimeError::HydrologyEnabledWithoutParameters)?;

    let resident: Vec<ChartChunkCoord> = {
        let mut chunks: Vec<ChartChunkCoord> = active_chunks.to_vec();
        chunks.sort_unstable();
        chunks.dedup();
        chunks
    };
    let metrics = HydrologyGridMetrics::new(
        config
            .grid_metrics
            .iter()
            .map(|(chart, metric)| (*chart, *metric))
            .collect(),
    )?;

    let terrain: BTreeMap<ChartChunkCoord, TerrainChunk> = resident
        .iter()
        .map(|chunk| {
            (
                *chunk,
                crate::deterministic_terrain_chunk(world_seed, *chunk, bootstrap_trace),
            )
        })
        .collect();

    let mut fields = Vec::with_capacity(resident.len());
    for chunk in &resident {
        let metric = metrics.get(chunk.chart)?;
        let ground = &terrain[chunk];
        let mut cells = Vec::with_capacity(SURFACE_CELL_COUNT);
        let mut substrate = Vec::with_capacity(SURFACE_CELL_COUNT);
        for ordinal in 0..SURFACE_CELL_COUNT {
            let cell = HydrologyCellKey::new(*chunk, ordinal as u16)?;
            let resolved = resolve_override(parameters, chunk.chart, cell);
            let elevation = i64::from(ground.elevations()[ordinal].millimetres());
            let roughness = u64::from(ground.roughness()[ordinal].millimetres());

            // Per-second configuration to per-tick solver coefficients. Floor
            // division throughout: a rate that does not divide evenly becomes a
            // smaller per-tick coefficient, never a larger one.
            let infiltration_limit = floor_div(
                checked_mul3(
                    resolved.infiltration_rate,
                    metric.cell_area_mm2().get(),
                    metric.timestep_millis().get(),
                )?,
                1_000,
            )?;
            let adjusted_surface = floor_div(
                checked_mul(
                    resolved.surface_transmissivity,
                    resolved.roughness_reference,
                )?,
                u128::from(
                    resolved
                        .roughness_reference
                        .checked_add(roughness)
                        .ok_or(RuntimeError::HydrologyCoefficientOverflow)?,
                ),
            )?;
            let surface_conductance = floor_div(
                checked_mul(adjusted_surface, metric.timestep_millis().get())?,
                checked_mul(1_000, metric.orthogonal_edge_length_mm().get())?,
            )?;
            // Groundwater transmissivity is not roughness-adjusted: roughness is a
            // property of the surface water flows over, not of the aquifer.
            let groundwater_conductance = floor_div(
                checked_mul(
                    resolved.groundwater_transmissivity,
                    metric.timestep_millis().get(),
                )?,
                checked_mul(1_000, metric.orthogonal_edge_length_mm().get())?,
            )?;

            substrate.push(HydraulicSubstrateCell::new(HydraulicSubstrateParts {
                surface_capacity: WaterVolume::new(resolved.surface_capacity),
                soil_capacity: WaterVolume::new(resolved.soil_capacity),
                groundwater_capacity: WaterVolume::new(resolved.groundwater_capacity),
                infiltration_limit_per_tick: WaterVolume::new(infiltration_limit),
                percolation_fraction: HydraulicFraction::from_parts(
                    resolved.percolation.0,
                    resolved.percolation.1,
                )?,
                specific_yield: HydraulicFraction::from_parts(
                    resolved.specific_yield.0,
                    resolved.specific_yield.1,
                )?,
                aquifer_base_elevation_mm: elevation
                    .checked_add(resolved.aquifer_base_offset)
                    .ok_or(RuntimeError::HydrologyCoefficientOverflow)?,
                baseflow_threshold: WaterVolume::new(resolved.baseflow_threshold),
                baseflow_fraction: HydraulicFraction::from_parts(
                    resolved.baseflow.0,
                    resolved.baseflow.1,
                )?,
                surface_conductance_mm2_per_tick: surface_conductance,
                groundwater_conductance_mm2_per_tick: groundwater_conductance,
            })?);
            cells.push(HydrologyCellState::initial(
                HydrologyCellStorage::new(
                    WaterVolume::new(resolved.initial_surface),
                    WaterVolume::new(resolved.initial_soil),
                    WaterVolume::new(resolved.initial_groundwater),
                ),
                bootstrap_trace,
                causafera_domains::absent_fingerprint(
                    &causafera_geography::HydrologyCarrierKey::Cell(cell),
                    causafera_domains::HydrologyProperty::ForcingInput,
                ),
            ));
        }
        fields.push(HydrologyField::from_parts(*chunk, cells, substrate)?);
    }
    let fields = HydrologyFieldSet::new(fields, &metrics, bootstrap_trace)?;

    // One outgoing edge per cell, toward its lowest strictly lower four-face
    // neighbour, ties broken by canonical cell key. Every edge therefore strictly
    // lowers elevation and the graph is acyclic; a local minimum has no outlet and
    // keeps its water. Edges are only built between two resident cells — an edge
    // leaving the world would let baseflow drain into somewhere that does not
    // exist, which no boundary record would account for.
    let mut edges = Vec::new();
    for chunk in &resident {
        let ground = &terrain[chunk];
        for ordinal in 0..SURFACE_CELL_COUNT {
            let cell = HydrologyCellKey::new(*chunk, ordinal as u16)?;
            let here = ground.elevations()[ordinal].millimetres();
            let mut best: Option<(i32, HydrologyCellKey)> = None;
            for direction in FaceDirection::ALL {
                let Some(neighbor) = cell.neighbor(direction) else {
                    continue;
                };
                if !fields.is_resident(neighbor) {
                    continue;
                }
                let elevation = terrain[&neighbor.chunk()].elevations()
                    [usize::from(neighbor.cell_ordinal())]
                .millimetres();
                if elevation >= here {
                    continue;
                }
                let better = match best {
                    None => true,
                    Some((lowest, key)) => {
                        elevation < lowest || (elevation == lowest && neighbor < key)
                    }
                };
                if better {
                    best = Some((elevation, neighbor));
                }
            }
            let Some((_, outlet)) = best else {
                continue;
            };
            let resolved = resolve_override(parameters, chunk.chart, cell);
            edges.push(HydrologyConveyanceEdge::new(
                HydrologyEdgeKey::new(cell, outlet)?,
                outlet,
                WaterVolume::new(resolved.conveyance_initial_storage),
                WaterVolume::new(resolved.conveyance_capacity),
                HydraulicFraction::from_parts(resolved.release.0, resolved.release.1)?,
                WaterVolume::new(resolved.conveyance_inlet),
                bootstrap_trace,
                WaterVolume::new(resolved.conveyance_initial_storage),
            )?);
        }
    }
    let conveyance = HydrologyConveyanceGraph::new(edges)?;

    // Every exterior face gets an explicit record. A face with no resident
    // neighbour and no record refuses the tick, so leaving one out would not be a
    // permissive default — it would be an unrunnable world.
    let mut boundary_records = Vec::new();
    for chunk in &resident {
        for ordinal in 0..SURFACE_CELL_COUNT {
            let cell = HydrologyCellKey::new(*chunk, ordinal as u16)?;
            let resolved_faces = face_overrides(parameters, chunk.chart, cell);
            for direction in FaceDirection::ALL {
                let exterior = match cell.neighbor(direction) {
                    Some(neighbor) => !fields.is_resident(neighbor),
                    None => true,
                };
                if !exterior {
                    continue;
                }
                let condition = resolved_faces
                    .get(&direction)
                    .copied()
                    .unwrap_or(parameters.default_boundary);
                boundary_records.push((HydrologyExteriorFaceKey::new(cell, direction), condition));
            }
        }
    }
    let boundaries = HydrologyBoundaryMap::new(boundary_records)?;

    let region: std::collections::BTreeSet<ChartChunkCoord> = resident.iter().copied().collect();
    let active = HydrologyActiveRegion::new(region.clone(), region)?;
    // Every chunk starts at level zero whether or not resolution is enabled.
    // Promotion is a causal event committed in `Phase::Resolution`, so bootstrap
    // cannot hand a world a detail level nothing decided.
    let level = 0_u8;
    let resolution: BTreeMap<ChartChunkCoord, HydrologyResolutionState> = resident
        .iter()
        .map(|chunk| {
            Ok((
                *chunk,
                HydrologyResolutionState::new(level, bootstrap_trace)?,
            ))
        })
        .collect::<Result<_, causafera_geography::HydrologyStateError>>()?;

    state.registry = Arc::new(HydrologyObjectRegistry::assign(
        registry_cells(&fields),
        conveyance.edges().iter().map(|edge| edge.key()),
        config
            .forcing_schedule
            .iter()
            .map(|spec| (spec.scheduled_tick, spec.forcing_id)),
        resident.iter().copied(),
    ));
    state.enabled = true;
    state.fields = fields;
    state.conveyance = conveyance;
    state.boundaries = boundaries;
    state.metrics = metrics;
    state.active = active;
    state.resolution = resolution;
    state.resolution_policy = config.resolution_policy;
    let _ = &mut state.forcing;
    Ok(state)
}

/// The numbers one cell resolves to after cell, chart, and default precedence.
struct ResolvedCell {
    surface_capacity: u64,
    soil_capacity: u64,
    groundwater_capacity: u64,
    initial_surface: u64,
    initial_soil: u64,
    initial_groundwater: u64,
    infiltration_rate: u64,
    percolation: (u32, u32),
    specific_yield: (u32, u32),
    aquifer_base_offset: i64,
    baseflow_threshold: u64,
    baseflow: (u32, u32),
    surface_transmissivity: u64,
    groundwater_transmissivity: u64,
    roughness_reference: u64,
    conveyance_capacity: u64,
    conveyance_initial_storage: u64,
    conveyance_inlet: u64,
    release: (u32, u32),
}

/// Cell override, then chart override, then default — in that order and no other.
fn resolve_override(
    parameters: &crate::HydrologyBootstrapParameters,
    chart: causafera_types::SpatialChartId,
    cell: HydrologyCellKey,
) -> ResolvedCell {
    let chart_override = parameters.chart_overrides.get(&chart);
    let cell_override = parameters.cell_overrides.get(&cell);
    macro_rules! pick {
        ($field:ident, $default:expr) => {
            cell_override
                .and_then(|o| o.$field)
                .or_else(|| chart_override.and_then(|o| o.$field))
                .unwrap_or($default)
        };
    }
    macro_rules! pick_volume {
        ($field:ident, $default:expr) => {
            pick!($field, $default).get()
        };
    }
    macro_rules! pick_fraction {
        ($num:ident, $den:ident, $default_num:expr, $default_den:expr) => {
            (pick!($num, $default_num), pick!($den, $default_den).get())
        };
    }
    ResolvedCell {
        surface_capacity: pick_volume!(surface_capacity, parameters.default_surface_capacity),
        soil_capacity: pick_volume!(soil_capacity, parameters.default_soil_capacity),
        groundwater_capacity: pick_volume!(
            groundwater_capacity,
            parameters.default_groundwater_capacity
        ),
        initial_surface: pick_volume!(initial_surface, parameters.initial_surface),
        initial_soil: pick_volume!(initial_soil, parameters.initial_soil),
        initial_groundwater: pick_volume!(initial_groundwater, parameters.initial_groundwater),
        infiltration_rate: pick!(
            infiltration_rate_mm_per_second,
            parameters.infiltration_rate_mm_per_second
        ),
        percolation: pick_fraction!(
            percolation_fraction_num,
            percolation_fraction_den,
            parameters.percolation_fraction_num,
            parameters.percolation_fraction_den
        ),
        specific_yield: pick_fraction!(
            specific_yield_num,
            specific_yield_den,
            parameters.specific_yield_num,
            parameters.specific_yield_den
        ),
        aquifer_base_offset: pick!(aquifer_base_offset_mm, parameters.aquifer_base_offset_mm),
        baseflow_threshold: pick_volume!(baseflow_threshold, parameters.baseflow_threshold),
        baseflow: pick_fraction!(
            baseflow_fraction_num,
            baseflow_fraction_den,
            parameters.baseflow_fraction_num,
            parameters.baseflow_fraction_den
        ),
        surface_transmissivity: pick!(
            base_surface_transmissivity_mm3_per_second,
            parameters.base_surface_transmissivity_mm3_per_second
        ),
        groundwater_transmissivity: pick!(
            base_groundwater_transmissivity_mm3_per_second,
            parameters.base_groundwater_transmissivity_mm3_per_second
        ),
        roughness_reference: pick!(roughness_reference_mm, parameters.roughness_reference_mm).get(),
        conveyance_capacity: pick_volume!(conveyance_capacity, parameters.conveyance_capacity),
        conveyance_initial_storage: pick_volume!(
            conveyance_initial_storage,
            parameters.conveyance_initial_storage
        ),
        conveyance_inlet: pick_volume!(
            conveyance_inlet_capacity_per_tick,
            parameters.conveyance_inlet_capacity_per_tick
        ),
        release: pick_fraction!(
            conveyance_release_fraction_num,
            conveyance_release_fraction_den,
            parameters.conveyance_release_fraction_num,
            parameters.conveyance_release_fraction_den
        ),
    }
}

/// Face-specific boundary conditions, with cell overrides taking precedence.
fn face_overrides(
    parameters: &crate::HydrologyBootstrapParameters,
    chart: causafera_types::SpatialChartId,
    cell: HydrologyCellKey,
) -> BTreeMap<causafera_geography::FaceDirection, causafera_geography::HydrologyBoundaryCondition> {
    let mut faces = parameters
        .chart_overrides
        .get(&chart)
        .map(|o| o.face_boundaries.clone())
        .unwrap_or_default();
    if let Some(cell_override) = parameters.cell_overrides.get(&cell) {
        for (direction, condition) in &cell_override.face_boundaries {
            faces.insert(*direction, *condition);
        }
    }
    faces
}

fn checked_mul(left: u64, right: u64) -> Result<u128, RuntimeError> {
    u128::from(left)
        .checked_mul(u128::from(right))
        .ok_or(RuntimeError::HydrologyCoefficientOverflow)
}

fn checked_mul3(a: u64, b: u64, c: u64) -> Result<u128, RuntimeError> {
    checked_mul(a, b)?
        .checked_mul(u128::from(c))
        .ok_or(RuntimeError::HydrologyCoefficientOverflow)
}

/// Floor division into a `u64` coefficient, refusing rather than saturating.
///
/// A coefficient that does not fit its destination type is a configuration the
/// solver cannot execute; clamping it would run a different world than the one
/// that was asked for.
fn floor_div(numerator: u128, denominator: u128) -> Result<u64, RuntimeError> {
    if denominator == 0 {
        return Err(RuntimeError::HydrologyCoefficientOverflow);
    }
    u64::try_from(numerator / denominator).map_err(|_| RuntimeError::HydrologyCoefficientOverflow)
}

// ---------------------------------------------------------------------------
// The seventh production bootstrap stage
// ---------------------------------------------------------------------------

const DOMAIN_BOOTSTRAP_METRICS: &[u8] = b"causafera.hydrology.bootstrap-metrics.v1";
const DOMAIN_BOOTSTRAP_SUBSTRATE: &[u8] = b"causafera.hydrology.bootstrap-substrate.v1";
const DOMAIN_BOOTSTRAP_STORAGE: &[u8] = b"causafera.hydrology.bootstrap-storage.v1";
const DOMAIN_BOOTSTRAP_EDGES: &[u8] = b"causafera.hydrology.bootstrap-edges.v1";
const DOMAIN_BOOTSTRAP_RESOLUTION: &[u8] = b"causafera.hydrology.bootstrap-resolution.v1";
const DOMAIN_BOOTSTRAP_FORCING: &[u8] = b"causafera.hydrology.bootstrap-forcing.v1";
const DOMAIN_BOOTSTRAP_BOUNDARIES: &[u8] = b"causafera.hydrology.bootstrap-boundaries.v1";

fn hash_prefixed(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

/// The seven canonical payloads the bootstrap event's effects digest.
///
/// Seven aggregates rather than one effect per cell: bootstrap initialises up to
/// 131 072 cells and the eight-effect cap is a hard bound, so each payload covers
/// one whole collection in canonical order. Every initialised carrier still has a
/// verifiable path to its exact bytes, because its bytes are in one of these.
fn bootstrap_payloads(
    state: &HydrologyRuntimeState,
    specs: &[crate::HydrologyForcingSpec],
) -> [(u64, StateFingerprint); 7] {
    use causafera_geography::FluxBoundary;

    let mut metrics = blake3::Hasher::new();
    hash_prefixed(&mut metrics, DOMAIN_BOOTSTRAP_METRICS);
    metrics.update(&(state.metrics.len() as u64).to_be_bytes());
    for (chart, metric) in state.metrics.entries() {
        metrics.update(&chart.raw().to_be_bytes());
        metrics.update(&metric.schema_version().to_be_bytes());
        metrics.update(&metric.cell_area_mm2().get().to_be_bytes());
        metrics.update(&metric.orthogonal_edge_length_mm().get().to_be_bytes());
        metrics.update(&metric.timestep_millis().get().to_be_bytes());
    }

    let mut substrate = blake3::Hasher::new();
    hash_prefixed(&mut substrate, DOMAIN_BOOTSTRAP_SUBSTRATE);
    let mut storage = blake3::Hasher::new();
    hash_prefixed(&mut storage, DOMAIN_BOOTSTRAP_STORAGE);
    substrate.update(&(state.fields.cell_count() as u64).to_be_bytes());
    storage.update(&(state.fields.cell_count() as u64).to_be_bytes());
    for (chunk, field) in state.fields.fields() {
        for (ordinal, ground) in field.substrate().iter().enumerate() {
            let cell = field.cells()[ordinal];
            hash_prefixed(&mut substrate, &chunk_bytes(*chunk));
            substrate.update(&(ordinal as u16).to_be_bytes());
            hash_prefixed(&mut substrate, ground.constitutive_key().bytes());
            hash_prefixed(&mut storage, &chunk_bytes(*chunk));
            storage.update(&(ordinal as u16).to_be_bytes());
            storage.update(&cell.surface_water().get().to_be_bytes());
            storage.update(&cell.soil_water().get().to_be_bytes());
            storage.update(&cell.groundwater().get().to_be_bytes());
        }
    }

    let mut edges = blake3::Hasher::new();
    hash_prefixed(&mut edges, DOMAIN_BOOTSTRAP_EDGES);
    edges.update(&(state.conveyance.len() as u64).to_be_bytes());
    for edge in state.conveyance.edges() {
        let key = edge.key();
        hash_prefixed(
            &mut edges,
            &causafera_geography::HydrologyCarrierKey::Edge(key).encode(),
        );
        hash_prefixed(
            &mut edges,
            &causafera_geography::HydrologyCarrierKey::Cell(edge.outlet()).encode(),
        );
        edges.update(&edge.storage().get().to_be_bytes());
        edges.update(&edge.capacity().get().to_be_bytes());
        edges.update(&edge.release().numerator().to_be_bytes());
        edges.update(&edge.release().denominator().get().to_be_bytes());
        edges.update(&edge.inlet_capacity_per_tick().get().to_be_bytes());
    }

    let mut resolution = blake3::Hasher::new();
    hash_prefixed(&mut resolution, DOMAIN_BOOTSTRAP_RESOLUTION);
    resolution.update(&(state.resolution.len() as u64).to_be_bytes());
    for (chunk, entry) in &state.resolution {
        hash_prefixed(&mut resolution, &chunk_bytes(*chunk));
        resolution.update(&[entry.level()]);
    }
    resolution.update(&[u8::from(state.resolution_policy.enabled)]);
    resolution.update(&[state.resolution_policy.max_level]);
    resolution.update(&(state.active.active_chunks().len() as u64).to_be_bytes());
    for chunk in state.active.active_chunks() {
        hash_prefixed(&mut resolution, &chunk_bytes(*chunk));
    }

    let mut boundaries = blake3::Hasher::new();
    hash_prefixed(&mut boundaries, DOMAIN_BOOTSTRAP_BOUNDARIES);
    boundaries.update(&(state.boundaries.len() as u64).to_be_bytes());
    for (face, condition) in state.boundaries.records() {
        hash_prefixed(
            &mut boundaries,
            &causafera_geography::HydrologyCarrierKey::ExteriorFace(*face).encode(),
        );
        for channel in [condition.surface, condition.groundwater] {
            match channel {
                FluxBoundary::NoFlux => boundaries.update(&[0]),
                FluxBoundary::Open {
                    external_head_mm,
                    conductance_mm2_per_tick,
                } => {
                    boundaries.update(&[1]);
                    boundaries.update(&external_head_mm.to_be_bytes());
                    boundaries.update(&conductance_mm2_per_tick.to_be_bytes())
                }
            };
        }
    }

    // The *spec* schedule, not the installed records: the records carry the origin
    // trace of the very event this digest is an effect of, so hashing them would
    // require the event to exist before it could be built. The specs are the
    // configuration's whole bounded contribution, which is what the plan says this
    // aggregate covers.
    let mut forcing = blake3::Hasher::new();
    hash_prefixed(&mut forcing, DOMAIN_BOOTSTRAP_FORCING);
    forcing.update(&(specs.len() as u64).to_be_bytes());
    for spec in specs {
        forcing.update(&spec.scheduled_tick.to_be_bytes());
        forcing.update(&spec.forcing_id.to_be_bytes());
        forcing.update(&spec.precipitation_volume.get().to_be_bytes());
        forcing.update(&spec.potential_et_volume.get().to_be_bytes());
        forcing.update(&spec.external_inflow_volume.get().to_be_bytes());
        forcing.update(&(spec.targets.len() as u64).to_be_bytes());
        for (cell, weight) in &spec.targets {
            hash_prefixed(
                &mut forcing,
                &causafera_geography::HydrologyCarrierKey::Cell(*cell).encode(),
            );
            forcing.update(&weight.get().to_be_bytes());
        }
    }
    // The policy is the bootstrap producer's, fixed rather than chosen, so it is
    // hashed once for the schedule instead of once per record.
    forcing.update(&causafera_geography::BOOTSTRAP_HYDROLOGY_FORCING_POLICY_V1.to_be_bytes());

    causafera_core::cost_profile::hashed(metrics.count());
    causafera_core::cost_profile::hashed(substrate.count());
    causafera_core::cost_profile::hashed(storage.count());
    causafera_core::cost_profile::hashed(edges.count());
    causafera_core::cost_profile::hashed(resolution.count());
    causafera_core::cost_profile::hashed(forcing.count());
    causafera_core::cost_profile::hashed(boundaries.count());
    [
        (
            crate::HYDROLOGY_BOOTSTRAP_METRICS_PROPERTY,
            StateFingerprint::new(*metrics.finalize().as_bytes()),
        ),
        (
            crate::HYDROLOGY_BOOTSTRAP_SUBSTRATE_PROPERTY,
            StateFingerprint::new(*substrate.finalize().as_bytes()),
        ),
        (
            crate::HYDROLOGY_BOOTSTRAP_STORAGE_PROPERTY,
            StateFingerprint::new(*storage.finalize().as_bytes()),
        ),
        (
            crate::HYDROLOGY_BOOTSTRAP_EDGES_PROPERTY,
            StateFingerprint::new(*edges.finalize().as_bytes()),
        ),
        (
            crate::HYDROLOGY_BOOTSTRAP_RESOLUTION_PROPERTY,
            StateFingerprint::new(*resolution.finalize().as_bytes()),
        ),
        (
            crate::HYDROLOGY_BOOTSTRAP_FORCING_PROPERTY,
            StateFingerprint::new(*forcing.finalize().as_bytes()),
        ),
        (
            crate::HYDROLOGY_BOOTSTRAP_BOUNDARIES_PROPERTY,
            StateFingerprint::new(*boundaries.finalize().as_bytes()),
        ),
    ]
}

fn chunk_bytes(chunk: ChartChunkCoord) -> Vec<u8> {
    let mut out = Vec::with_capacity(20);
    out.extend_from_slice(&chunk.chart.raw().to_be_bytes());
    out.extend_from_slice(&chunk.chunk.x.to_be_bytes());
    out.extend_from_slice(&chunk.chunk.y.to_be_bytes());
    out.extend_from_slice(&chunk.chunk.z.to_be_bytes());
    out
}

/// The fingerprint a bootstrap aggregate target holds before bootstrap runs.
fn bootstrap_absent(property: u64) -> StateFingerprint {
    let mut hasher = blake3::Hasher::new();
    hash_prefixed(&mut hasher, b"causafera.hydrology.bootstrap-absent.v1");
    hasher.update(&property.to_be_bytes());
    causafera_core::cost_profile::hashed(hasher.count());
    StateFingerprint::new(*hasher.finalize().as_bytes())
}

/// The seventh production bootstrap stage.
///
/// Runs only when hydrology is enabled. A disabled session keeps the legacy
/// six-stage plan byte for byte, which is what lets every pre-hydrology snapshot
/// stay comparable (V22).
pub(crate) struct HydrologyBootstrapStage;

impl HydrologyBootstrapStage {
    /// Preflight the whole proposal, commit one origin event, then install.
    ///
    /// In that order and no other: the installation step after the commit is
    /// infallible, so a failed preflight or a refused origin event installs no
    /// hydrology state at all rather than half of it.
    pub(crate) fn run(
        state: &mut RuntimeState,
        previous_receipt: Option<TraceId>,
    ) -> Result<Vec<TraceId>, RuntimeError> {
        let config =
            causafera_core::cost_profile::cloned("clone.config.hydrology", &state.config.hydrology);
        if !config.enabled {
            return Ok(Vec::new());
        }
        let cause = previous_receipt.ok_or(RuntimeError::HydrologyBootstrapWithoutPredecessor)?;

        // Built with the origin trace it is about to be anchored to, so no anchor
        // ever names a placeholder that later has to be rewritten.
        let world_seed = state.config.deterministic.world_seed;
        let active: Vec<ChartChunkCoord> = state.active_chunks.keys().copied().collect();
        let mut hydrology = build_hydrology_state(&config, world_seed, &active, cause)?;
        hydrology.registry = Arc::new(HydrologyObjectRegistry::assign(
            registry_cells(&hydrology.fields),
            hydrology.conveyance.edges().iter().map(|edge| edge.key()),
            config
                .forcing_schedule
                .iter()
                .map(|spec| (spec.scheduled_tick, spec.forcing_id)),
            hydrology.resolution.keys().copied(),
        ));

        let payloads = bootstrap_payloads(&hydrology, &config.forcing_schedule);
        let effects = payloads
            .iter()
            .map(|(property, fingerprint)| {
                causafera_core::provenance::CausalEffect::new(
                    causafera_core::provenance::CausalTarget::new(
                        causafera_types::StateObjectKindId::new(
                            crate::HYDROLOGY_BOOTSTRAP_OBJECT_KIND,
                        ),
                        0,
                        causafera_types::StatePropertyId::new(*property),
                    ),
                    bootstrap_absent(*property),
                    *fingerprint,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;

        let proposal = causafera_core::provenance::CausalEventProposal::new(
            causafera_core::EventProposalKey::new(
                crate::HYDROLOGY_SYSTEM_ID,
                crate::HYDROLOGY_STAGE.raw(),
                0,
            ),
            causafera_types::EventKindId::new(crate::HYDROLOGY_BOOTSTRAP_EVENT_KIND),
            vec![cause],
            effects,
        )?;
        let origin = state
            .traces
            .commit_batch(SimulationTime::new(0), Phase::Lifecycle, vec![proposal])?
            .first()
            .copied()
            .ok_or(RuntimeError::HydrologyConservationNotCommitted)?;

        // The event committed, so the origin exists. Everything after this point is
        // installation against a trace that is already durable: specs become
        // canonical records — configuration never contains a trace, and letting it
        // choose its own producer policy would let a session declare itself an
        // authorized producer — and every initialised carrier is re-anchored from
        // the cause it was built against to the origin event that created it.
        hydrology.forcing = install_forcing(&config, origin)?;
        reanchor(&mut hydrology, origin)?;
        state.hydrology = hydrology;
        Ok(vec![origin])
    }
}

/// Turn configured specs into canonical records under the bootstrap policy.
fn install_forcing(
    config: &crate::HydrologyConfig,
    origin: TraceId,
) -> Result<Vec<HydrologyForcingRecord>, RuntimeError> {
    use causafera_geography::{
        BOOTSTRAP_HYDROLOGY_FORCING_POLICY_V1, HydrologyForcingMember, HydrologyForcingParts,
    };

    let mut records = Vec::with_capacity(config.forcing_schedule.len());
    for spec in &config.forcing_schedule {
        records.push(HydrologyForcingRecord::new(HydrologyForcingParts {
            forcing_id: spec.forcing_id,
            scheduled_tick: spec.scheduled_tick,
            targets: spec
                .targets
                .iter()
                .map(|(cell, weight)| HydrologyForcingMember::new(*cell, *weight))
                .collect(),
            precipitation_volume: spec.precipitation_volume,
            potential_et_volume: spec.potential_et_volume,
            external_inflow_volume: spec.external_inflow_volume,
            origin_trace: origin,
            producer_policy_schema: BOOTSTRAP_HYDROLOGY_FORCING_POLICY_V1,
            // Canonical records start pending and transition exactly once.
            applied_at: None,
        })?);
    }
    Ok(records)
}

/// Point every initial anchor at the committed origin event.
///
/// Fallible on purpose. An anchor that could not be written is a carrier whose
/// provenance would silently still name the stage that preceded its creation, and
/// discarding that error would leave the world describing itself incorrectly.
fn reanchor(state: &mut HydrologyRuntimeState, origin: TraceId) -> Result<(), RuntimeError> {
    let cells: Vec<HydrologyCellKey> = registry_cells(&state.fields);
    for cell in cells {
        state.fields.install_surface_trace(cell, origin)?;
        state.fields.install_soil_trace(cell, origin)?;
        state.fields.install_groundwater_trace(cell, origin)?;
        state.fields.install_forcing_trace(cell, origin)?;
    }
    state.fields.install_conservation_trace(origin);
    let edges: Vec<causafera_geography::HydrologyEdgeKey> = state
        .conveyance
        .edges()
        .iter()
        .map(|edge| edge.key())
        .collect();
    for edge in edges {
        state.conveyance.install_edge_trace(edge, origin)?;
    }
    for entry in state.resolution.values_mut() {
        *entry = HydrologyResolutionState::new(entry.level(), origin)?;
    }
    Ok(())
}
