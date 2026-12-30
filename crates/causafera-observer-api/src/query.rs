use causafera_types::{ChunkId, SimulationTime, TraceId};
use serde::{Deserialize, Serialize};

pub const OBSERVER_PROTOCOL_V1: u32 = 1;
pub const MAX_QUERY_PAYLOAD_BYTES: usize = 1 << 20;
/// The cap on a *response* payload, distinct from the request cap above.
///
/// The two happen to be the same size and are still two constants: one bounds
/// what a peer may ask this runtime to parse, the other bounds what this runtime
/// may emit and what a client must be willing to allocate. Sharing one name
/// would make a later change to either silently move the other.
pub const MAX_QUERY_RESPONSE_PAYLOAD_BYTES: usize = 1 << 20;
pub const MATERIAL_SURFACE_DELTA_SCHEMA_V1: u32 = 1;
pub const MATERIAL_SURFACE_DELTA_SCHEMA_V2: u32 = 2;
pub const MATERIAL_SURFACE_DELTA_SCHEMA_V3: u32 = 3;
pub const MATERIAL_SURFACE_DELTA_SCHEMA_V4: u32 = 4;
pub const MAX_MATERIAL_SURFACE_DELTAS: usize = 64;
pub const THERMAL_DELTA_SCHEMA_V1: u32 = 1;
pub const MAX_THERMAL_DELTAS: usize = 64;
/// Zero is not a hydrology summary version: it is what a payload written before
/// hydrology existed decodes to, and it means "no hydrology evidence in this
/// payload" rather than "a session holding no water".
pub const HYDROLOGY_SUMMARY_SCHEMA_ABSENT: u32 = 0;
pub const HYDROLOGY_SUMMARY_SCHEMA_V1: u32 = 1;
pub const HYDROLOGY_DELTA_SCHEMA_V1: u32 = 1;
pub const HYDROLOGY_TRANSFER_SUMMARY_SCHEMA_V1: u32 = 1;
pub const HYDROLOGY_CONVEYANCE_SUMMARY_SCHEMA_V1: u32 = 1;
/// The schema of the lossless unsigned raster band.
pub const HYDROLOGY_RASTER_VALUES_SCHEMA_V1: u32 = 1;
pub const MAX_HYDROLOGY_DELTAS: usize = 64;
pub const MAX_HYDROLOGY_TRANSFER_SUMMARIES: usize = 64;
pub const MAX_HYDROLOGY_CONVEYANCE_SUMMARIES: usize = 64;
/// Schema of the bounded bootstrap summary carried by the runtime summary.
///
/// Zero is not a version: it is what a payload written before the summary
/// existed decodes to, and it means "no bootstrap evidence in this payload"
/// rather than "an empty bootstrap record".
pub const BOOTSTRAP_SUMMARY_SCHEMA_ABSENT: u32 = 0;
pub const BOOTSTRAP_SUMMARY_SCHEMA_V1: u32 = 1;
/// The current production bootstrap runs six stages, and the summary is capped
/// there rather than at a generous round number: a payload claiming more is not
/// a larger world, it is a record this build cannot have produced.
pub const MAX_BOOTSTRAP_RECEIPT_SUMMARIES: usize = 6;
/// One receipt names at most its declared dependency ancestry.
pub const MAX_BOOTSTRAP_RECEIPT_DEPENDENCIES: usize = 8;

/// The coarsest terrain detail level the projection offers.
///
/// Level 0 is the carrier's own 32 x 32 raster; each further level halves the
/// edge by block mean, so level 2 is 8 x 8. Nothing below that carries enough
/// samples to be worth a request.
pub const MAX_FIELD_RASTER_DETAIL_LEVEL: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum QueryKind {
    RuntimeSummary = 1,
    ExplanationIr = 2,
    WorldChunks = 3,
    FieldRaster = 4,
    /// A field raster of a V10 session, whose events have addresses.
    ScopedFieldRaster = 5,
    /// The world projection of a V10 session, its events listed by address.
    ScopedWorldChunks = 6,
    /// The runtime summary of a V10 session.
    ScopedRuntimeSummary = 7,
    /// An explanation of a V10 session, with the events it cites.
    ScopedExplanation = 8,
}

impl TryFrom<u32> for QueryKind {
    type Error = ObserverApiError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::RuntimeSummary),
            2 => Ok(Self::ExplanationIr),
            3 => Ok(Self::WorldChunks),
            4 => Ok(Self::FieldRaster),
            5 => Ok(Self::ScopedFieldRaster),
            6 => Ok(Self::ScopedWorldChunks),
            7 => Ok(Self::ScopedRuntimeSummary),
            8 => Ok(Self::ScopedExplanation),
            value => Err(ObserverApiError::UnknownQueryKind(value)),
        }
    }
}

/// Which per-cell lattice a raster request asks for.
///
/// One query serves every spatial field because they are all lattices over one
/// chunk wanting identical bounding; a further field is an additive variant
/// rather than a further query kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum FieldRasterKind {
    /// Terrain elevation in millimetres, with roughness as the auxiliary band.
    TerrainElevation = 1,
    /// Terrain roughness in millimetres.
    TerrainRoughness = 2,
    /// Mana intensity over the field's own volumetric lattice.
    ManaIntensity = 3,
    /// Surface water volume in cubic millimetres.
    HydrologySurfaceWater = 4,
    /// Soil water volume in cubic millimetres.
    HydrologySoilWater = 5,
    /// Groundwater volume in cubic millimetres.
    HydrologyGroundwater = 6,
}

impl TryFrom<u32> for FieldRasterKind {
    type Error = ObserverApiError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::TerrainElevation),
            2 => Ok(Self::TerrainRoughness),
            3 => Ok(Self::ManaIntensity),
            4 => Ok(Self::HydrologySurfaceWater),
            5 => Ok(Self::HydrologySoilWater),
            6 => Ok(Self::HydrologyGroundwater),
            value => Err(ObserverApiError::UnknownFieldRasterKind(value)),
        }
    }
}

impl FieldRasterKind {
    /// Whether this lattice carries unsigned water volumes.
    ///
    /// The distinction is not cosmetic. A water volume is a `u64` and half of
    /// its range is unrepresentable in the signed `values` band, so hydrology
    /// rasters travel in their own band and the two are mutually exclusive:
    /// a hydrology raster with signed values, or any other raster with unsigned
    /// ones, describes a lattice neither producer writes.
    pub const fn carries_unsigned_values(self) -> bool {
        matches!(
            self,
            Self::HydrologySurfaceWater | Self::HydrologySoilWater | Self::HydrologyGroundwater
        )
    }
}

/// A bounded request for one chunk of one field at one detail level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldRasterRequest {
    pub chart_id: u64,
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub chunk_z: i32,
    pub field: FieldRasterKind,
    /// Terrain only; the mana volume is projected whole at its configured extent.
    pub detail_level: u8,
}

impl FieldRasterRequest {
    pub fn validate(&self) -> Result<(), ObserverApiError> {
        if self.detail_level > MAX_FIELD_RASTER_DETAIL_LEVEL {
            return Err(ObserverApiError::InvalidDetailLevel(self.detail_level));
        }
        Ok(())
    }
}

/// One chunk of one measured lattice, transported unchanged.
///
/// `values` is row-major over `edge` columns and `edge` rows, repeated `depth`
/// times for a volumetric field — terrain is `depth` 1, mana is `depth` equal to
/// its extent. Reductions to plan view are a reading of the field rather than a
/// property of it, so the runtime performs none of them (INV-022).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverFieldRaster {
    pub chart_id: u64,
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub chunk_z: i32,
    pub field: FieldRasterKind,
    pub detail_level: u8,
    /// Samples along one edge of the lattice.
    pub edge: u32,
    /// Layers through z. One for a surface field.
    pub depth: u32,
    pub values: Vec<i64>,
    /// A second band over the same lattice, empty when the field has none.
    pub auxiliary: Vec<i64>,
    /// Per-cell provenance: the trace that last changed the cell, zero for none.
    pub cell_traces: Vec<u64>,
    /// The event that produced the field, so a drawn cell has an anchor.
    pub generation_trace: u64,
    /// The lossless unsigned band, carried only by hydrology lattices.
    ///
    /// A `u64` water volume above `i64::MAX` is a real state this engine can
    /// reach, and routing it through the signed band would either wrap it or
    /// force a lossy narrowing at the boundary. It travels as its own band
    /// rather than as a widened `values`, so a decoder written against the
    /// signed contract keeps reading exactly what it always did.
    pub unsigned_values: Vec<u64>,
    /// `HYDROLOGY_RASTER_VALUES_SCHEMA_V1` when the unsigned band is present,
    /// zero when it is not.
    pub unsigned_values_schema_version: u32,
}

/// An event of a V10 history, named by its address. Such a history has no
/// trace numbers, so this never travels in a trace field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EventReference {
    pub completed_tick: u64,
    pub stable_producer_id: u32,
    pub operation_schema_id: u32,
    pub stable_subject_id: u64,
    pub operation_ordinal: u32,
    pub substage: u16,
}

/// A field raster of a V10 session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedFieldRaster {
    /// The lattice alone: its `cell_traces` is empty and its
    /// `generation_trace` zero, and neither means anything here.
    pub raster: ObserverFieldRaster,
    /// The event that last changed each cell, `None` for a cell none did.
    /// Empty when the field has no per-cell provenance.
    pub cell_events: Vec<Option<EventReference>>,
    /// The event that produced the field.
    pub generation_event: Option<EventReference>,
}

/// The world projection of a V10 session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedWorldSnapshot {
    /// Every field that names an event holds a position in `events`, counted
    /// from one. It is not a trace number and means nothing outside this answer.
    pub world: ObserverWorldSnapshot,
    /// The events cited, ascending and without repeats.
    pub events: Vec<EventReference>,
    /// `false` when the session ran without an audit. The thermal, water and
    /// surface exchange lists of `world` are then empty, and its surface changes
    /// name no mana transition, for want of evidence and not because nothing
    /// happened. Replaying the tick gives it.
    pub audited: bool,
}

impl ScopedWorldSnapshot {
    /// The event a trace field of `world` stands for.
    pub fn event(&self, field: TraceId) -> Option<EventReference> {
        let position = usize::try_from(field.raw().checked_sub(1)?).ok()?;
        self.events.get(position).copied()
    }
}

/// The runtime summary of a V10 session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedRuntimeSummary {
    /// Trace fields hold positions in `events`, as in [`ScopedWorldSnapshot`].
    /// The digest schema and both digests are zero, a V10 session having
    /// neither, and so are `causal_trace_count` and `latest_trace`, its events
    /// not being numbered.
    pub summary: ObserverSnapshot,
    /// The identity of the state.
    pub continuation_root: [u8; 32],
    /// The activity counters of `summary` count what happened after this tick:
    /// they are not saved, so a resumed session starts them again.
    pub counted_from_tick: u64,
    /// The events cited, ascending and without repeats.
    pub events: Vec<EventReference>,
}

impl ScopedRuntimeSummary {
    /// The event a trace field of `summary` stands for.
    pub fn event(&self, field: TraceId) -> Option<EventReference> {
        let position = usize::try_from(field.raw().checked_sub(1)?).ok()?;
        self.events.get(position).copied()
    }
}

impl ObserverSnapshot {
    /// Every field that names an event, absent ones left out. `latest_trace` is
    /// the head of the legacy trace numbering and is not among them.
    pub fn event_fields_mut(&mut self) -> Vec<&mut TraceId> {
        let Self {
            time: _,
            digest_schema_version: _,
            physical_digest: _,
            history_digest: _,
            mana_total: _,
            mana_maximum: _,
            active_chunk_count: _,
            resolution_relevance: _,
            resolution_level: _,
            causal_trace_count: _,
            actor_count: _,
            population_total: _,
            physical_events: _,
            mana_cell_changes: _,
            mana_physical_effects: _,
            resolution_transitions: _,
            actor_actions_committed: _,
            actor_actions_rejected: _,
            population_births: _,
            population_deaths: _,
            population_movements: _,
            bytes_per_chunk: _,
            latest_trace: _,
            thermal_total_cell_energy: _,
            thermal_total_reservoir_budget: _,
            thermal_active_chunk_count: _,
            thermal_active_cell_count: _,
            bootstrap,
            hydrology,
        } = self;
        let ObserverBootstrapSummary {
            schema_version: _,
            plan_id: _,
            world_seed: _,
            stage_count: _,
            complete: _,
            configured_population: _,
            configured_promotion_limit: _,
            receipts,
            stage_seven,
        } = bootstrap;
        let ObserverHydrologySummary {
            schema_version: _,
            total_surface: _,
            total_soil: _,
            total_groundwater: _,
            total_conveyance: _,
            latest_residual: _,
            active_chunk_count: _,
            latest_forcing,
        } = hydrology;
        let mut fields = Vec::new();
        for ObserverBootstrapReceipt {
            stage: _,
            completed_at: _,
            result: _,
            completion_trace,
            dependency_traces,
        } in receipts.iter_mut().chain(stage_seven.iter_mut())
        {
            fields.push(completion_trace);
            fields.extend(dependency_traces.iter_mut());
        }
        if let Some(ObserverHydrologyForcing {
            tick: _,
            forcing_id: _,
            origin_trace,
            accepted_source: _,
            accepted_et: _,
        }) = latest_forcing
        {
            fields.push(origin_trace);
        }
        fields
    }
}

impl ObserverWorldSnapshot {
    /// Every field that names an event, absent ones left out. The patterns are
    /// exhaustive so that a new field has to say whether it is one.
    pub fn event_fields_mut(&mut self) -> Vec<&mut TraceId> {
        let Self {
            time: _,
            chunks,
            material_surface_delta_schema_version: _,
            material_surface_deltas,
            material_surface_gate_deltas,
            material_surface_thermal_deltas,
            thermal_delta_schema_version: _,
            thermal_deltas: _,
            hydrology_deltas,
            hydrology_delta_schema_version: _,
            hydrology_transfer_summaries,
            hydrology_transfer_schema_version: _,
            hydrology_conveyance_summaries,
            hydrology_conveyance_schema_version: _,
        } = self;
        let mut fields = Vec::new();
        for ObserverChunkSummary {
            chart_id: _,
            chunk_x: _,
            chunk_y: _,
            chunk_z: _,
            minimum_elevation_mm: _,
            maximum_elevation_mm: _,
            mean_roughness_mm: _,
            mana_total: _,
            resolution_relevance: _,
            resolution_level: _,
            population_total: _,
            causal_event_count: _,
            latest_trace,
        } in chunks
        {
            fields.push(latest_trace);
        }
        for MaterialSurfaceDelta {
            chart_id: _,
            chunk_x: _,
            chunk_y: _,
            chunk_z: _,
            cell_ordinal: _,
            before_condition: _,
            after_condition: _,
            mana_total: _,
            contact_trace,
            mana_effect_trace,
            transition_tick: _,
            mana_transition_trace,
            mana_before: _,
            mana_after: _,
            local_mana_before: _,
            local_mana_after: _,
            local_mana_transition_trace_id,
        } in material_surface_deltas
        {
            fields.extend(contact_trace);
            fields.extend(mana_effect_trace);
            fields.extend(mana_transition_trace);
            fields.extend(local_mana_transition_trace_id);
        }
        for MaterialSurfaceGateDelta {
            chart_id: _,
            chunk_x: _,
            chunk_y: _,
            chunk_z: _,
            cell_ordinal: _,
            before_active: _,
            after_active: _,
            local_mana_before: _,
            local_mana_after: _,
            local_mana_transition_trace_id,
            gate_transition_trace_id,
            contact_trace_id,
            transition_tick: _,
        } in material_surface_gate_deltas
        {
            fields.push(local_mana_transition_trace_id);
            fields.push(gate_transition_trace_id);
            fields.extend(contact_trace_id);
        }
        for MaterialSurfaceThermalDelta {
            chart_id: _,
            chunk_x: _,
            chunk_y: _,
            chunk_z: _,
            cell_ordinal: _,
            before_retained: _,
            after_retained: _,
            cell_pre_state: _,
            signed_flux: _,
            thermal_exchange_trace_id,
            transition_tick: _,
        } in material_surface_thermal_deltas
        {
            fields.push(thermal_exchange_trace_id);
        }
        for HydrologyCellDelta {
            chart_id: _,
            chunk_x: _,
            chunk_y: _,
            chunk_z: _,
            cell_ordinal: _,
            surface_before: _,
            surface_after: _,
            soil_before: _,
            soil_after: _,
            groundwater_before: _,
            groundwater_after: _,
            net_forcing: _,
            net_lateral_flow: _,
            transition_trace,
            conservation_trace,
            transition_tick: _,
        } in hydrology_deltas
        {
            fields.push(transition_trace);
            fields.push(conservation_trace);
        }
        for HydrologyTransferSummary {
            process_kind: _,
            source_key: _,
            target_key: _,
            requested_volume: _,
            accepted_volume: _,
            unaccepted_volume: _,
            transfer_trace,
            conservation_trace,
            tick: _,
            forcing_origin_trace,
        } in hydrology_transfer_summaries
        {
            fields.push(transfer_trace);
            fields.push(conservation_trace);
            fields.extend(forcing_origin_trace);
        }
        for HydrologyConveyanceSummary {
            edge_key: _,
            storage: _,
            capacity: _,
            accepted_inflow: _,
            accepted_release: _,
            last_change_trace,
            tick: _,
        } in hydrology_conveyance_summaries
        {
            fields.push(last_change_trace);
        }
        fields
    }
}

impl ObserverFieldRaster {
    /// The lattice's cell count, or `None` when the declared dimensions cannot
    /// describe one.
    ///
    /// `edge` and `depth` arrive from the wire, so this multiplies attacker-
    /// chosen values: unchecked it panics in debug and wraps silently in
    /// release, on a decode path that has not yet applied any bound.
    pub fn cell_count(&self) -> Option<usize> {
        (self.edge as usize)
            .checked_mul(self.edge as usize)?
            .checked_mul(self.depth as usize)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverQuery {
    pub request_id: u64,
    pub protocol_version: u32,
    pub kind: QueryKind,
    pub scope: Option<ChunkId>,
    pub payload: Vec<u8>,
}

impl ObserverQuery {
    pub fn runtime_summary(request_id: u64) -> Self {
        Self {
            request_id,
            protocol_version: OBSERVER_PROTOCOL_V1,
            kind: QueryKind::RuntimeSummary,
            scope: None,
            payload: Vec::new(),
        }
    }

    pub fn world_chunks(request_id: u64) -> Self {
        Self {
            request_id,
            protocol_version: OBSERVER_PROTOCOL_V1,
            kind: QueryKind::WorldChunks,
            scope: None,
            payload: Vec::new(),
        }
    }

    /// A raster request carries its parameters in the payload, so the query
    /// envelope stays the one shape every kind shares.
    pub fn field_raster(request_id: u64, payload: Vec<u8>) -> Self {
        Self {
            request_id,
            protocol_version: OBSERVER_PROTOCOL_V1,
            kind: QueryKind::FieldRaster,
            scope: None,
            payload,
        }
    }

    pub fn validate(&self) -> Result<(), ObserverApiError> {
        if self.protocol_version != OBSERVER_PROTOCOL_V1 {
            return Err(ObserverApiError::UnsupportedProtocolVersion(
                self.protocol_version,
            ));
        }
        if self.payload.len() > MAX_QUERY_PAYLOAD_BYTES {
            return Err(ObserverApiError::PayloadTooLarge(self.payload.len()));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum QueryStatus {
    Ok = 1,
    InvalidRequest = 2,
    Unsupported = 3,
    NotAvailable = 4,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverResponse {
    pub request_id: u64,
    pub protocol_version: u32,
    pub status: QueryStatus,
    pub payload: Vec<u8>,
}

impl ObserverResponse {
    /// The response's own bound, checked before it is emitted.
    ///
    /// A request cap protects this runtime from a peer; this one protects a peer
    /// from this runtime, and is the reason a bounded projection that grew past
    /// its budget fails loudly here rather than arriving as an allocation the
    /// client did not agree to.
    pub fn validate(&self) -> Result<(), ObserverApiError> {
        if self.protocol_version != OBSERVER_PROTOCOL_V1 {
            return Err(ObserverApiError::UnsupportedProtocolVersion(
                self.protocol_version,
            ));
        }
        if self.payload.len() > MAX_QUERY_RESPONSE_PAYLOAD_BYTES {
            return Err(ObserverApiError::ResponsePayloadTooLarge(
                self.payload.len(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverSnapshot {
    pub time: SimulationTime,
    pub digest_schema_version: u32,
    pub physical_digest: [u8; 32],
    pub history_digest: [u8; 32],
    pub mana_total: i64,
    pub mana_maximum: i64,
    pub active_chunk_count: u32,
    pub resolution_relevance: i64,
    pub resolution_level: u32,
    pub causal_trace_count: u64,
    pub actor_count: u32,
    pub population_total: u64,
    pub physical_events: u64,
    pub mana_cell_changes: u64,
    pub mana_physical_effects: u64,
    pub resolution_transitions: u64,
    pub actor_actions_committed: u64,
    pub actor_actions_rejected: u64,
    pub population_births: u64,
    pub population_deaths: u64,
    pub population_movements: u64,
    pub bytes_per_chunk: u64,
    pub latest_trace: TraceId,
    pub thermal_total_cell_energy: i128,
    pub thermal_total_reservoir_budget: i128,
    pub thermal_active_chunk_count: u32,
    pub thermal_active_cell_count: u32,
    pub bootstrap: ObserverBootstrapSummary,
    pub hydrology: ObserverHydrologySummary,
}

/// The bounded, read-only projection of the canonical production bootstrap
/// record.
///
/// It carries equality and trace anchors an observer needs to inspect that the
/// initial state was causally initialized, and nothing else: no runtime handles,
/// no authoritative actor or place identity, no stage targets, and no rendered
/// process names. `schema_version == BOOTSTRAP_SUMMARY_SCHEMA_ABSENT` means the
/// payload carried no bootstrap evidence at all.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverBootstrapSummary {
    pub schema_version: u32,
    /// Opaque content-addressed plan identity. An equality identity for replay
    /// inspection, never an ordering or a distance.
    pub plan_id: u64,
    pub world_seed: u64,
    pub stage_count: u32,
    /// Whether the record passed canonical validation at construction or import.
    pub complete: bool,
    /// The configured bounds the record's stage parameters were derived from,
    /// not live counts.
    pub configured_population: u64,
    pub configured_promotion_limit: u32,
    pub receipts: Vec<ObserverBootstrapReceipt>,
    /// The appended hydrology stage's receipt, when a session ran one.
    ///
    /// Carried separately rather than as a seventh entry in `receipts`: the
    /// six-summary cap, the projected `stage_count`, and `complete` are all frozen
    /// V1 contract, and a seventh entry would change what an existing consumer
    /// reads. An additive optional field is something a frozen decoder skips.
    pub stage_seven: Option<ObserverBootstrapReceipt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverBootstrapReceipt {
    pub stage: u64,
    pub completed_at: SimulationTime,
    pub result: [u8; 32],
    pub completion_trace: TraceId,
    pub dependency_traces: Vec<TraceId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverWorldSnapshot {
    pub time: SimulationTime,
    pub chunks: Vec<ObserverChunkSummary>,
    pub material_surface_delta_schema_version: u32,
    pub material_surface_deltas: Vec<MaterialSurfaceDelta>,
    pub material_surface_gate_deltas: Vec<MaterialSurfaceGateDelta>,
    pub material_surface_thermal_deltas: Vec<MaterialSurfaceThermalDelta>,
    pub thermal_delta_schema_version: u32,
    pub thermal_deltas: Vec<ThermalFieldDelta>,
    pub hydrology_deltas: Vec<HydrologyCellDelta>,
    pub hydrology_delta_schema_version: u32,
    pub hydrology_transfer_summaries: Vec<HydrologyTransferSummary>,
    pub hydrology_transfer_schema_version: u32,
    pub hydrology_conveyance_summaries: Vec<HydrologyConveyanceSummary>,
    pub hydrology_conveyance_schema_version: u32,
}

/// The bounded whole-session water summary carried by the runtime summary.
///
/// Totals are `u128` because they sum `u64` per-carrier volumes over an
/// unbounded number of carriers; the residual is `i128` and signed because the
/// interesting value is the one that is not zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverHydrologySummary {
    /// `HYDROLOGY_SUMMARY_SCHEMA_ABSENT` for a pre-hydrology payload.
    pub schema_version: u32,
    pub total_surface: u128,
    pub total_soil: u128,
    pub total_groundwater: u128,
    pub total_conveyance: u128,
    /// The residual of the latest committed batch. Exactly zero for every state
    /// this runtime commits; carried so an observer can see that rather than
    /// assume it.
    pub latest_residual: i128,
    pub active_chunk_count: u32,
    /// The greatest applied `(scheduled_tick, forcing_id)`, absent when none has
    /// been applied.
    pub latest_forcing: Option<ObserverHydrologyForcing>,
}

/// The latest applied forcing record's identity and accepted totals.
///
/// One optional group rather than five independently optional scalars: a tick
/// with no forcing ID names nothing, and an accepted volume with no record to
/// attribute it to is a number with no provenance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverHydrologyForcing {
    pub tick: u64,
    pub forcing_id: u64,
    pub origin_trace: TraceId,
    /// Precipitation plus external inflow, as accepted.
    pub accepted_source: u128,
    pub accepted_et: u64,
}

/// One cell's committed storage change over one tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HydrologyCellDelta {
    pub chart_id: u64,
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub chunk_z: i32,
    pub cell_ordinal: u16,
    pub surface_before: u64,
    pub surface_after: u64,
    pub soil_before: u64,
    pub soil_after: u64,
    pub groundwater_before: u64,
    pub groundwater_after: u64,
    /// Signed: precipitation and inflow are positive, evapotranspiration is not.
    pub net_forcing: i128,
    /// Signed: what the cell gained from and lost to its neighbours.
    pub net_lateral_flow: i128,
    pub transition_trace: TraceId,
    pub conservation_trace: TraceId,
    pub transition_tick: u64,
}

/// One accepted, partly accepted, or wholly rejected movement of water.
///
/// `requested`, `accepted`, and `unaccepted` all travel because a limiter that
/// engaged is evidence, and a process with nothing to do must stay
/// distinguishable from one that was refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HydrologyTransferSummary {
    pub process_kind: u32,
    /// The canonical carrier-key encoding, opaque at this boundary.
    pub source_key: Vec<u8>,
    pub target_key: Vec<u8>,
    pub requested_volume: u64,
    pub accepted_volume: u64,
    pub unaccepted_volume: u64,
    pub transfer_trace: TraceId,
    pub conservation_trace: TraceId,
    pub tick: u64,
    pub forcing_origin_trace: Option<TraceId>,
}

impl HydrologyTransferSummary {
    /// The unique identity of one summary within a projection.
    ///
    /// The tuple the plan declares, in its declared order. Two summaries sharing
    /// it are the same transfer described twice, which a projection must never
    /// contain and a decoder must never accept.
    pub fn canonical_key(&self) -> (u64, u32, &[u8], &[u8], TraceId) {
        (
            self.tick,
            self.process_kind,
            &self.source_key,
            &self.target_key,
            self.transfer_trace,
        )
    }
}

/// One conveyance edge's current storage and this tick's accepted exchange.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HydrologyConveyanceSummary {
    pub edge_key: Vec<u8>,
    pub storage: u64,
    pub capacity: u64,
    pub accepted_inflow: u64,
    pub accepted_release: u64,
    pub last_change_trace: TraceId,
    pub tick: u64,
}

/* -------------------------------------------------- hydrology carrier keys -- */

pub const HYDROLOGY_CARRIER_CELL: u8 = 0x01;
pub const HYDROLOGY_CARRIER_EDGE: u8 = 0x02;
pub const HYDROLOGY_CARRIER_EXTERIOR_FACE: u8 = 0x03;
pub const HYDROLOGY_CARRIER_FORCING_RECORD: u8 = 0x04;
pub const HYDROLOGY_CARRIER_RESOLUTION_CHUNK: u8 = 0x05;
pub const HYDROLOGY_CARRIER_BATCH_NODE: u8 = 0x06;

/// A cell body: chart, chunk x/y/z, ordinal — all big-endian.
const HYDROLOGY_CELL_BODY_LEN: usize = 22;

/// The exact encoded length of a carrier-key variant.
///
/// Every variant is fixed-length by construction, so a length is a complete
/// structural check rather than a lower bound: a key of the wrong size is not a
/// truncated key, it is a key for a different variant or for nothing at all.
pub const fn hydrology_carrier_key_len(variant: u8) -> Result<usize, ObserverApiError> {
    match variant {
        HYDROLOGY_CARRIER_CELL => Ok(1 + HYDROLOGY_CELL_BODY_LEN),
        HYDROLOGY_CARRIER_EDGE => Ok(1 + 2 * HYDROLOGY_CELL_BODY_LEN),
        HYDROLOGY_CARRIER_EXTERIOR_FACE => Ok(1 + HYDROLOGY_CELL_BODY_LEN + 1),
        HYDROLOGY_CARRIER_FORCING_RECORD => Ok(1 + 8 + 8),
        HYDROLOGY_CARRIER_RESOLUTION_CHUNK => Ok(1 + 8 + 12),
        HYDROLOGY_CARRIER_BATCH_NODE => Ok(1 + 8),
        other => Err(ObserverApiError::UnknownHydrologyCarrierVariant(other)),
    }
}

/// The ordering identity of a cell body, as its own fields rather than its bytes.
///
/// A byte-wise comparison would be wrong here and quietly so: the chunk
/// coordinates are two's-complement `i32`, so a negative coordinate's leading
/// byte sorts *above* a positive one's. Two peers disagreeing about which
/// endpoint of an edge is canonical would give one face two identities.
fn hydrology_cell_body_order(body: &[u8]) -> (u64, i32, i32, i32, u16) {
    debug_assert_eq!(body.len(), HYDROLOGY_CELL_BODY_LEN);
    let word = |at: usize| u32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
    (
        u64::from_be_bytes([
            body[0], body[1], body[2], body[3], body[4], body[5], body[6], body[7],
        ]),
        word(8) as i32,
        word(12) as i32,
        word(16) as i32,
        u16::from_be_bytes([body[20], body[21]]),
    )
}

/// Validate one canonical carrier key and return its variant.
///
/// The observer boundary parses keys produced by the simulation but must not
/// depend on it: this decoder is written against the declared encoding alone, so
/// a payload from an untrusted peer is checked structurally rather than trusted
/// to have come from a well-behaved producer. Its agreement with the producing
/// encoder is a tested fact rather than a shared implementation.
pub fn validate_hydrology_carrier_key(bytes: &[u8]) -> Result<u8, ObserverApiError> {
    let Some(&variant) = bytes.first() else {
        return Err(ObserverApiError::UnknownHydrologyCarrierVariant(0));
    };
    let expected = hydrology_carrier_key_len(variant)?;
    if bytes.len() != expected {
        return Err(ObserverApiError::InvalidHydrologyCarrierLength {
            variant,
            expected,
            actual: bytes.len(),
        });
    }
    match variant {
        HYDROLOGY_CARRIER_EDGE => {
            let low = hydrology_cell_body_order(&bytes[1..23]);
            let high = hydrology_cell_body_order(&bytes[23..45]);
            // Equal endpoints are an edge from a cell to itself, and reversed
            // ones are the same face under a second name.
            if low >= high {
                return Err(ObserverApiError::NoncanonicalHydrologyCarrierOrder);
            }
        }
        // Four faces, coded `0=-X, 1=+X, 2=-Y, 3=+Y`. A fifth direction names a
        // face this lattice does not have.
        HYDROLOGY_CARRIER_EXTERIOR_FACE if bytes[23] > 3 => {
            return Err(ObserverApiError::UnknownHydrologyFaceDirection(bytes[23]));
        }
        _ => {}
    }
    Ok(variant)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialSurfaceDelta {
    pub chart_id: u64,
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub chunk_z: i32,
    pub cell_ordinal: u16,
    pub before_condition: i64,
    pub after_condition: i64,
    pub mana_total: i64,
    pub contact_trace: Option<TraceId>,
    pub mana_effect_trace: Option<TraceId>,
    pub transition_tick: u64,
    pub mana_transition_trace: Option<TraceId>,
    pub mana_before: Option<i64>,
    pub mana_after: Option<i64>,
    pub local_mana_before: Option<i64>,
    pub local_mana_after: Option<i64>,
    pub local_mana_transition_trace_id: Option<TraceId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialSurfaceGateDelta {
    pub chart_id: u64,
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub chunk_z: i32,
    pub cell_ordinal: u16,
    pub before_active: bool,
    pub after_active: bool,
    pub local_mana_before: i64,
    pub local_mana_after: i64,
    pub local_mana_transition_trace_id: TraceId,
    pub gate_transition_trace_id: TraceId,
    pub contact_trace_id: Option<TraceId>,
    pub transition_tick: u64,
}

/// A material surface's retained-heat exchange with its co-located thermal cell
/// (`TODO-THERMAL-002`), a distinct addressed-object family from `MaterialSurfaceDelta`'s
/// condition/mana pair even though both are keyed by the same `MaterialSurfaceId`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialSurfaceThermalDelta {
    pub chart_id: u64,
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub chunk_z: i32,
    pub cell_ordinal: u16,
    pub before_retained: i64,
    pub after_retained: i64,
    pub cell_pre_state: i64,
    pub signed_flux: i64,
    pub thermal_exchange_trace_id: TraceId,
    pub transition_tick: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalFieldDelta {
    pub chart_id: u64,
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub chunk_z: i32,
    pub cell_ordinal: u16,
    pub pre_state_energy: i64,
    pub post_state_energy: i64,
    pub reservoir_scheduled_injection: i64,
    pub reservoir_accepted_injection: i64,
    pub reservoir_rejected_injection: i64,
    pub net_face_flux: i64,
    pub face_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverChunkSummary {
    pub chart_id: u64,
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub chunk_z: i32,
    pub minimum_elevation_mm: i32,
    pub maximum_elevation_mm: i32,
    pub mean_roughness_mm: u32,
    pub mana_total: i64,
    pub resolution_relevance: i64,
    pub resolution_level: u32,
    pub population_total: u64,
    pub causal_event_count: u64,
    pub latest_trace: TraceId,
}

#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum ObserverApiError {
    #[error("unsupported observer protocol version {0}")]
    UnsupportedProtocolVersion(u32),
    #[error("unknown observer query kind {0}")]
    UnknownQueryKind(u32),
    #[error("unknown observer field raster kind {0}")]
    UnknownFieldRasterKind(u32),
    #[error("field raster detail level {0} is out of range")]
    InvalidDetailLevel(u8),
    #[error("observer payload is too large: {0} bytes")]
    PayloadTooLarge(usize),
    #[error("observer response payload is too large: {0} bytes")]
    ResponsePayloadTooLarge(usize),
    #[error("unknown hydrology carrier key variant {0:#04x}")]
    UnknownHydrologyCarrierVariant(u8),
    #[error("hydrology carrier key variant {variant:#04x} must be {expected} bytes, got {actual}")]
    InvalidHydrologyCarrierLength {
        variant: u8,
        expected: usize,
        actual: usize,
    },
    #[error("unknown hydrology exterior face direction {0}")]
    UnknownHydrologyFaceDirection(u8),
    #[error("a hydrology edge carrier key is not in canonical endpoint order")]
    NoncanonicalHydrologyCarrierOrder,
}
