use crate::ChunkRectangle;
use causafera_core::phases::Phase;
use causafera_core::provenance::{
    CausalEffect, CausalEventSnapshot, CausalTraceSnapshot, StateFingerprint,
};
#[cfg(test)]
use causafera_core::{HistoryQuery, MAX_QUERY_PAGE_BYTES, MAX_QUERY_PAGE_RECORDS};
use causafera_domains::{
    HydrologyConservationReceipt, HydrologyResolutionPolicy, HydrologyTransferReceipt,
    ManaFieldSetSnapshot, ManaFieldSnapshot,
};
use causafera_geography::{
    FaceDirection, FluxBoundary, HydraulicFraction, HydrologyBoundaryCondition,
    HydrologyCarrierKey, HydrologyCellKey, HydrologyGridMetric, MAX_HYDROLOGY_CELL_OVERRIDES,
    MAX_HYDROLOGY_CHART_OVERRIDES, MAX_HYDROLOGY_CHARTS, MAX_HYDROLOGY_FORCING_RECORDS,
    MAX_HYDROLOGY_TARGETS_PER_FORCING,
};
use causafera_persistence::{
    FORMAT_MAJOR_V1, FORMAT_MINOR_V1, LittleEndianDecoder, LittleEndianEncoder, PersistenceError,
    SectionDirectoryEntry, SectionPayload, SnapshotEnvelope, SnapshotHeader,
};
use causafera_resolution::{
    ChannelWeight, ResolutionEntry, ResolutionFieldSnapshot, ResolutionPolicySnapshot,
};
use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroU64};
use std::sync::Arc;

use causafera_types::{
    AngularVelocity, AttentionTargetId, CHUNK_SIZE, ChartChunkCoord, ChunkCoord, ChunkId,
    Direction3D, EventId, EventKindId, FeatureRelation, FeatureValue, HistoricalBootstrapId,
    HistoricalProcessSchemaId, HistoricalStageId, LocalCoord, ManaFieldId, PerceivedObjectId,
    PerceptId, PhysicalPatternId, ResolutionChannelId, ResolutionFieldId, SelfAssociationId,
    SimulationTime, SpatialChartId, StateObjectKindId, StatePropertyId, SubjectiveBodyPartId,
    ThermalEnergy, TraceId, Velocity, WaterVolume, WorldCoord,
};

use crate::{
    ActionKindId, ActionProposal, ActionRejection, ActionValidationResult, ActiveChunkShape,
    ActiveChunkSnapshot, ActorId, ActorObjectiveSnapshot, ActorObjectiveStateSnapshot,
    ActorPhysicalObject, ActorSubjectiveSnapshot, ActorSubjectiveStateSnapshot,
    BootstrapPlanSnapshot, BootstrapReceiptRecord, BootstrapReceiptSnapshot,
    BootstrapStageResultSnapshot, BootstrapStageSnapshot, CarrierAdapterConfig,
    ExperimentManifestSnapshot, ExperimentRecipeManaSource,
    ExperimentRecipeManaSourceReceiptSnapshot, ExperimentRecipeManaSourceRecipe, GenericFeature,
    HYDROLOGY_BOOTSTRAP_PARAMETERS_SCHEMA_V1, HYDROLOGY_LIMITS_SCHEMA_V1,
    HydrologyBootstrapOverride, HydrologyBootstrapParameters, HydrologyConfig,
    HydrologyForcingSpec, HydrologyRuntimeState, MAX_EXPERIMENT_RECIPE_MANA_SOURCES,
    MAX_HISTORICAL_STAGES, MAX_MATERIAL_SURFACE_TRANSITIONS, MAX_STAGE_DEPENDENCIES,
    MAX_STAGE_EXTERNAL_CAUSES, MAX_STAGE_TARGETS, MaterialSurface, MaterialSurfaceGateTransition,
    MaterialSurfaceId, MaterialSurfaceManaGate, MaterialSurfaceRecordSnapshot,
    MaterialSurfaceSnapshot, MaterialSurfaceThermalState, MaterialSurfaceThermalTransition,
    MaterialSurfaceTransition, MinimalBodyState, PatternHistorySnapshot, PerceivedSelf,
    PhysicalCountersSnapshot, PopulationAggregate, PopulationAggregateSnapshot, RuntimeConfig,
    RuntimeRecipeSnapshot, RuntimeSnapshotData, RuntimeState, SensorAperture, SensorKindId,
    SpatialChunkSnapshot, SubjectiveSceneSnapshot, SubjectiveTarget, SystemRegistrationSnapshot,
    TerrainCarrierSnapshot, TerrainParticipation, ThermalActiveRegionSnapshot,
    ThermalBoundaryRecordSnapshot, ThermalCellTransferReceiptSnapshot,
    ThermalConservationReceiptSnapshot, ThermalFaceRecordSnapshot, ThermalFieldSetSnapshot,
    ThermalFieldSnapshot, ThermalMaterialTransferRecordSnapshot, ThermalReservoirScheduleSnapshot,
    ThermalReservoirSnapshot, ThermalReservoirTransferRecordSnapshot, ThermalSnapshot,
};

pub const SECTION_RUNTIME_RECIPE: u16 = 0x0001;
pub const SECTION_SPATIAL_CHUNKS: u16 = 0x0002;
pub const SECTION_MANA_FIELDS: u16 = 0x0003;
pub const SECTION_RESOLUTION_FIELD: u16 = 0x0004;
pub const SECTION_PATTERN_HISTORY: u16 = 0x0005;
pub const SECTION_PHYSICAL_COUNTERS: u16 = 0x0006;
pub const SECTION_ACTOR_OBJECTIVE: u16 = 0x0007;
pub const SECTION_ACTOR_SUBJECTIVE: u16 = 0x0008;
pub const SECTION_POPULATION_BOOTSTRAP: u16 = 0x0009;
pub const SECTION_CAUSAL_TRACES: u16 = 0x000A;
pub const SECTION_EXPERIMENT_MANIFEST: u16 = 0x000B;
pub const MATERIAL_SURFACE_SECTION_ID: u16 = 0x000C;
pub const SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS: u16 = 0x000D;
pub const THERMAL_SECTION_ID: u16 = 0x000E;
/// Hydrology's own section. Required, and present even for a disabled domain: a
/// snapshot that simply omitted it would be indistinguishable from one taken
/// before hydrology existed.
pub const HYDROLOGY_SECTION_ID: u16 = 0x000F;

/// Bumped to 5 when `RuntimeConfig` gained `terrain_participation`, which
/// changes how the world evolves and so cannot be defaulted on read.
///
/// Bumped to 6 when `active_chunk_shape` started being written. It never was,
/// so an `Area` chart resumed as a `Line` chart: the state sections restored all
/// nine chunks while the restored configuration described three, and nothing
/// compared the two. The canonical bootstrap plan is derived from the active
/// chunk set, so this is now load-bearing rather than cosmetic — a resumed
/// snapshot would otherwise reconstruct a different plan than it was saved with.
pub(crate) const RUNTIME_RECIPE_SECTION_MAJOR: u16 = 7;
/// The recipe section of a world whose chunks are named as a rectangle. It is
/// written for no other recipe, so those keep their bytes and fingerprints.
pub(crate) const RECTANGLE_RECIPE_SECTION_MAJOR: u16 = 8;

pub(crate) fn runtime_recipe_section_major(config: &RuntimeConfig) -> u16 {
    match config.active_chunk_shape {
        ActiveChunkShape::Line | ActiveChunkShape::Area => RUNTIME_RECIPE_SECTION_MAJOR,
        ActiveChunkShape::Rectangle(_) => RECTANGLE_RECIPE_SECTION_MAJOR,
    }
}
pub(crate) const MANA_SECTION_MAJOR: u16 = 2;
pub(crate) const PHYSICAL_COUNTERS_SECTION_MAJOR: u16 = 3;
/// Bumped to 3 when `MaterialSurface` gained `thermal` (conserved retained-heat exchange,
/// `TODO-THERMAL-002`), and `MaterialSurfaceSnapshot` gained `thermal_transitions`.
pub(crate) const MATERIAL_SURFACE_SECTION_MAJOR: u16 = 3;
pub const EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS_SECTION_MAJOR: u16 = 1;
/// Bumped to 2 when `ThermalParameters` gained `material_exchange_fraction`/
/// `material_thermal_capacity` and cell receipts/conservation receipts gained the material term
/// (`TODO-THERMAL-002`).
pub const THERMAL_SECTION_MAJOR: u16 = 2;
pub const HYDROLOGY_SECTION_MAJOR: u16 = 1;
/// Bumped to 2 when the bootstrap payload changed from two fields per receipt to
/// the complete canonical plan, per-stage result state, and terminal receipts.
/// Major 1 carried no plan and no result, so it cannot be read forward: it fails
/// closed rather than defaulting an empty record into production state.
pub const POPULATION_BOOTSTRAP_SECTION_MAJOR: u16 = 2;
pub(crate) const CURRENT_SECTION_MINOR: u16 = 0;
const MAX_THERMAL_BOUNDARY_RECORDS: usize = 1_000_000;

/// Encode a `CausalTraceSnapshot` into section bytes.
pub fn encode_trace_section(snapshot: &CausalTraceSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);

    enc.write_u64(snapshot.next_event_id);
    enc.write_u64(snapshot.next_trace_id);
    enc.write_u64(snapshot.events.len() as u64);

    // Encode forward SoA arrays for compactness and canonical ordering.
    for event in &snapshot.events {
        enc.write_u64(event.event_id.raw());
    }
    for event in &snapshot.events {
        enc.write_u64(event.trace_id.raw());
    }
    for event in &snapshot.events {
        enc.write_u64(event.time.raw());
    }
    for event in &snapshot.events {
        enc.write_u16(u16::from(event.phase.id().0));
    }
    for event in &snapshot.events {
        enc.write_u64(event.kind.raw());
    }

    // Cause offsets (event_count + 1 entries).
    let mut cause_offset: u32 = 0;
    enc.write_u32(cause_offset);
    for event in &snapshot.events {
        cause_offset += event.causes.len() as u32;
        enc.write_u32(cause_offset);
    }

    // Flat causes.
    for event in &snapshot.events {
        for cause in &event.causes {
            enc.write_u64(cause.raw());
        }
    }

    // Effect offsets (event_count + 1 entries).
    let mut effect_offset: u32 = 0;
    enc.write_u32(effect_offset);
    for event in &snapshot.events {
        effect_offset += event.effects.len() as u32;
        enc.write_u32(effect_offset);
    }

    // Flat effects.
    for event in &snapshot.events {
        for effect in &event.effects {
            enc.write_u64(effect.target().object_kind().raw());
            enc.write_u64(effect.target().object_id());
            enc.write_u64(effect.target().property().raw());
            enc.write_fixed(&effect.before().bytes());
            enc.write_fixed(&effect.after().bytes());
        }
    }

    buf
}

/// Decode section bytes into a `CausalTraceSnapshot`.
pub fn decode_trace_section(bytes: &[u8]) -> Result<CausalTraceSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);

    let next_event_id = dec.read_u64()?;
    let next_trace_id = dec.read_u64()?;
    let event_count = usize::try_from(dec.read_u64()?)
        .map_err(|_| PersistenceError::codec("event count exceeds usize"))?;

    if event_count > u32::MAX as usize {
        return Err(PersistenceError::codec("event count exceeds u32"));
    }
    // Each event needs five fixed fields and two offset entries; the offset
    // arrays also have one leading entry apiece. Reject impossible counts
    // before any count-sized allocation on an untrusted legacy section.
    let minimum_bytes = event_count
        .checked_mul(42)
        .and_then(|bytes| bytes.checked_add(8))
        .ok_or_else(|| PersistenceError::codec("event count overflows trace section size"))?;
    if minimum_bytes > dec.remaining() {
        return Err(PersistenceError::codec(
            "event count exceeds trace section bytes",
        ));
    }

    let mut events = Vec::with_capacity(event_count);

    // Read event_ids.
    let mut event_ids = Vec::with_capacity(event_count);
    for _ in 0..event_count {
        event_ids.push(EventId::new(dec.read_u64()?));
    }

    // Read trace_ids.
    let mut trace_ids = Vec::with_capacity(event_count);
    for _ in 0..event_count {
        trace_ids.push(TraceId::new(dec.read_u64()?));
    }

    // Read times.
    let mut times = Vec::with_capacity(event_count);
    for _ in 0..event_count {
        times.push(SimulationTime::new(dec.read_u64()?));
    }

    // Read phases.
    let mut phases = Vec::with_capacity(event_count);
    for _ in 0..event_count {
        let phase_id = dec.read_u16()?;
        let phase = Phase::ALL
            .iter()
            .find(|p| p.id().0 == phase_id as u8)
            .copied()
            .ok_or_else(|| PersistenceError::codec(format!("unknown phase id {phase_id}")))?;
        phases.push(phase);
    }

    // Read kinds.
    let mut kinds = Vec::with_capacity(event_count);
    for _ in 0..event_count {
        kinds.push(EventKindId::new(dec.read_u64()?));
    }

    // Read cause offsets.
    let mut cause_offsets = Vec::with_capacity(event_count + 1);
    for _ in 0..=event_count {
        cause_offsets.push(dec.read_u32()?);
    }
    if cause_offsets.first() != Some(&0) || cause_offsets.windows(2).any(|pair| pair[0] > pair[1]) {
        return Err(PersistenceError::codec("invalid cause offsets"));
    }

    // Read flat causes.
    let total_causes = cause_offsets.last().copied().unwrap_or(0) as usize;
    if total_causes > dec.remaining() / 8 {
        return Err(PersistenceError::codec(
            "cause count exceeds trace section bytes",
        ));
    }
    let mut causes = Vec::with_capacity(total_causes);
    for _ in 0..total_causes {
        causes.push(TraceId::new(dec.read_u64()?));
    }

    // Read effect offsets.
    let mut effect_offsets = Vec::with_capacity(event_count + 1);
    for _ in 0..=event_count {
        effect_offsets.push(dec.read_u32()?);
    }
    if effect_offsets.first() != Some(&0) || effect_offsets.windows(2).any(|pair| pair[0] > pair[1])
    {
        return Err(PersistenceError::codec("invalid effect offsets"));
    }

    // Read flat effects.
    let total_effects = effect_offsets.last().copied().unwrap_or(0) as usize;
    if total_effects > dec.remaining() / 88 {
        return Err(PersistenceError::codec(
            "effect count exceeds trace section bytes",
        ));
    }
    let mut effects = Vec::with_capacity(total_effects);
    for _ in 0..total_effects {
        let object_kind = StateObjectKindId::new(dec.read_u64()?);
        let object_id = dec.read_u64()?;
        let property = StatePropertyId::new(dec.read_u64()?);
        let target =
            causafera_core::provenance::CausalTarget::new(object_kind, object_id, property);
        let before = causafera_core::provenance::StateFingerprint::new(*dec.read_fixed::<32>()?);
        let after = causafera_core::provenance::StateFingerprint::new(*dec.read_fixed::<32>()?);
        effects.push(
            CausalEffect::new(target, before, after)
                .map_err(|e| PersistenceError::codec(format!("invalid causal effect: {e}")))?,
        );
    }

    // Reassemble events from SoA arrays.
    for index in 0..event_count {
        let cause_start = cause_offsets[index] as usize;
        let cause_end = cause_offsets[index + 1] as usize;
        let effect_start = effect_offsets[index] as usize;
        let effect_end = effect_offsets[index + 1] as usize;
        events.push(CausalEventSnapshot {
            event_id: event_ids[index],
            trace_id: trace_ids[index],
            time: times[index],
            phase: phases[index],
            kind: kinds[index],
            causes: causes[cause_start..cause_end].to_vec(),
            effects: effects[effect_start..effect_end].to_vec(),
        });
    }

    Ok(CausalTraceSnapshot {
        next_event_id,
        next_trace_id,
        events,
    })
}

/// Convenience: encode a live trace store directly into section bytes.
pub fn encode_trace_store(store: &causafera_core::provenance::CausalTraceStore) -> Vec<u8> {
    encode_trace_section(&store.export_snapshot())
}

/// Convenience: decode section bytes and import into a live trace store.
pub fn decode_trace_store(
    bytes: &[u8],
) -> Result<causafera_core::provenance::CausalTraceStore, PersistenceError> {
    let snapshot = decode_trace_section(bytes)?;
    causafera_core::provenance::CausalTraceStore::import_snapshot(snapshot)
        .map_err(|e| PersistenceError::codec(format!("import failed: {e}")))
}

pub fn encode_runtime_recipe_section(snapshot: &RuntimeRecipeSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u16(runtime_recipe_section_major(&snapshot.config));
    enc.write_u64(snapshot.seed);
    encode_runtime_config(&mut enc, &snapshot.config);
    enc.write_u64(snapshot.completed_time.raw());
    enc.write_u64(snapshot.system_registrations.len() as u64);
    for registration in &snapshot.system_registrations {
        enc.write_u16(u16::from(registration.phase.id().0));
        enc.write_u64(registration.system_schema_id);
        enc.write_u16(registration.revision);
        enc.write_u16(registration.registration_order);
    }
    buf
}

pub fn decode_runtime_recipe_section(
    bytes: &[u8],
) -> Result<RuntimeRecipeSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let major = dec.read_u16()?;
    if major != RUNTIME_RECIPE_SECTION_MAJOR && major != RECTANGLE_RECIPE_SECTION_MAJOR {
        return Err(PersistenceError::codec(
            "unsupported runtime recipe payload major",
        ));
    }
    let seed = dec.read_u64()?;
    let config = decode_runtime_config(&mut dec)?;
    if runtime_recipe_section_major(&config) != major {
        return Err(PersistenceError::codec(
            "runtime recipe payload major does not match its shape",
        ));
    }
    let completed_time = SimulationTime::new(dec.read_u64()?);
    let count = read_count(&mut dec, 256, "system registration")?;
    let mut system_registrations = Vec::with_capacity(count);
    for _ in 0..count {
        system_registrations.push(SystemRegistrationSnapshot {
            phase: decode_phase(dec.read_u16()?)?,
            system_schema_id: dec.read_u64()?,
            revision: dec.read_u16()?,
            registration_order: dec.read_u16()?,
        });
    }
    require_empty(&dec)?;
    Ok(RuntimeRecipeSnapshot {
        seed,
        config,
        system_registrations,
        completed_time,
    })
}

pub fn encode_experiment_recipe_mana_source_receipts_section(
    receipts: &[ExperimentRecipeManaSourceReceiptSnapshot],
) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(receipts.len() as u64);
    for receipt in receipts {
        enc.write_u64(receipt.source_record_id);
        enc.write_u64(receipt.scheduled_tick);
        enc.write_u64(receipt.executed_tick);
        enc.write_u64(receipt.source_trace.raw());
        enc.write_i64(receipt.before_intensity);
        enc.write_i64(receipt.after_intensity);
        enc.write_fixed(&receipt.recipe_hash.bytes());
        enc.write_u64(receipt.policy_schema_id);
    }
    buf
}

pub fn decode_experiment_recipe_mana_source_receipts_section(
    bytes: &[u8],
) -> Result<Vec<ExperimentRecipeManaSourceReceiptSnapshot>, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let count = read_count(
        &mut dec,
        MAX_EXPERIMENT_RECIPE_MANA_SOURCES,
        "experiment recipe mana source receipt",
    )?;
    let mut receipts = Vec::with_capacity(count);
    for _ in 0..count {
        receipts.push(ExperimentRecipeManaSourceReceiptSnapshot {
            source_record_id: dec.read_u64()?,
            scheduled_tick: dec.read_u64()?,
            executed_tick: dec.read_u64()?,
            source_trace: TraceId::new(dec.read_u64()?),
            before_intensity: dec.read_i64()?,
            after_intensity: dec.read_i64()?,
            recipe_hash: causafera_core::StateFingerprint::new(*dec.read_fixed::<32>()?),
            policy_schema_id: dec.read_u64()?,
        });
    }
    require_empty(&dec)?;
    Ok(receipts)
}

pub(crate) fn encode_active_chunk(enc: &mut LittleEndianEncoder<'_>, chunk: &ActiveChunkSnapshot) {
    encode_chart_chunk(enc, chunk.chunk);
    enc.write_i64(chunk.relevance);
    enc.write_u8(chunk.level);
    enc.write_i64(chunk.total_mana);
    enc.write_u64(chunk.event_count);
    encode_option_trace(enc, chunk.last_transition);
}

pub fn encode_spatial_section(snapshot: &SpatialChunkSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(snapshot.active_chunks.len() as u64);
    for chunk in &snapshot.active_chunks {
        encode_active_chunk(&mut enc, chunk);
    }
    enc.write_u64(snapshot.carrier_adapters.len() as u64);
    for carrier in &snapshot.carrier_adapters {
        encode_terrain_carrier(&mut enc, carrier);
    }
    buf
}

pub fn decode_spatial_section(bytes: &[u8]) -> Result<SpatialChunkSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let active_count = read_count(&mut dec, 65_536, "active chunk")?;
    let mut active_chunks = Vec::with_capacity(active_count);
    for _ in 0..active_count {
        active_chunks.push(ActiveChunkSnapshot {
            chunk: decode_chart_chunk(&mut dec)?,
            relevance: dec.read_i64()?,
            level: dec.read_u8()?,
            total_mana: dec.read_i64()?,
            event_count: dec.read_u64()?,
            last_transition: decode_option_trace(&mut dec)?,
        });
    }
    reject_unsorted_chunks(active_chunks.iter().map(|entry| entry.chunk))?;
    let carrier_count = read_count(&mut dec, 65_536, "terrain carrier")?;
    let mut carrier_adapters = Vec::with_capacity(carrier_count);
    for _ in 0..carrier_count {
        carrier_adapters.push(decode_terrain_carrier(&mut dec)?);
    }
    reject_unsorted_chunks(carrier_adapters.iter().map(|entry| entry.chunk))?;
    require_empty(&dec)?;
    Ok(SpatialChunkSnapshot {
        active_chunks,
        carrier_adapters,
    })
}

pub fn encode_mana_section(snapshot: &ManaFieldSetSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(snapshot.fields.len() as u64);
    for field in &snapshot.fields {
        enc.write_u64(field.id.raw());
        encode_chart_chunk(&mut enc, field.chunk);
        enc.write_u8(field.extent);
        enc.write_u64(field.observed_through.raw());
        enc.write_u64(field.intensity.len() as u64);
        for value in &field.intensity {
            enc.write_i64(*value);
        }
        enc.write_u64(field.last_change.len() as u64);
        for trace in &field.last_change {
            encode_option_trace(&mut enc, *trace);
        }
        enc.write_u64(field.last_change_before.len() as u64);
        for value in &field.last_change_before {
            enc.write_i64(*value);
        }
    }
    buf
}

pub fn decode_mana_section(bytes: &[u8]) -> Result<ManaFieldSetSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let field_count = read_count(&mut dec, 65_536, "mana field")?;
    let mut fields = Vec::with_capacity(field_count);
    for _ in 0..field_count {
        let id = ManaFieldId::new(dec.read_u64()?);
        let chunk = decode_chart_chunk(&mut dec)?;
        let extent = dec.read_u8()?;
        let observed_through = SimulationTime::new(dec.read_u64()?);
        let intensity_count = read_count(&mut dec, 32 * 32 * 32, "mana intensity")?;
        let mut intensity = Vec::with_capacity(intensity_count);
        for _ in 0..intensity_count {
            intensity.push(dec.read_i64()?);
        }
        let trace_count = read_count(&mut dec, 32 * 32 * 32, "mana trace")?;
        let mut last_change = Vec::with_capacity(trace_count);
        for _ in 0..trace_count {
            last_change.push(decode_option_trace(&mut dec)?);
        }
        let before_count = read_count(&mut dec, 32 * 32 * 32, "mana prior value")?;
        let mut last_change_before = Vec::with_capacity(before_count);
        for _ in 0..before_count {
            last_change_before.push(dec.read_i64()?);
        }
        fields.push(ManaFieldSnapshot {
            id,
            chunk,
            extent,
            observed_through,
            intensity,
            last_change,
            last_change_before,
        });
    }
    reject_unsorted_chunks(fields.iter().map(|entry| entry.chunk))?;
    require_empty(&dec)?;
    Ok(ManaFieldSetSnapshot { fields })
}

pub fn encode_thermal_section(snapshot: &ThermalSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_i64(snapshot.parameters.transfer_fraction);
    enc.write_i64(snapshot.parameters.heat_capacity);
    enc.write_i64(snapshot.parameters.scale);
    enc.write_i64(snapshot.parameters.material_exchange_fraction);
    enc.write_i64(snapshot.parameters.material_thermal_capacity);
    enc.write_u64(snapshot.field_set.batch_sequence);
    enc.write_u64(snapshot.field_set.conservation_last_change.raw());
    enc.write_u64(snapshot.field_set.fields.len() as u64);
    for field in &snapshot.field_set.fields {
        encode_chart_chunk(&mut enc, field.chunk);
        enc.write_u8(field.extent);
        enc.write_u64(field.energy.len() as u64);
        for energy in &field.energy {
            enc.write_i64(*energy);
        }
        enc.write_u64(field.last_change.len() as u64);
        for trace in &field.last_change {
            enc.write_u64(trace.raw());
        }
        enc.write_u64(field.last_change_before.len() as u64);
        for energy in &field.last_change_before {
            enc.write_i64(*energy);
        }
    }
    encode_thermal_chunk_set(&mut enc, &snapshot.active_region.active_chunks);
    encode_thermal_chunk_set(&mut enc, &snapshot.active_region.resident_chunks);
    enc.write_u64(snapshot.reservoirs.len() as u64);
    for reservoir in &snapshot.reservoirs {
        enc.write_u64(reservoir.id.raw());
        encode_thermal_cell_key(&mut enc, reservoir.target);
        enc.write_i64(reservoir.budget);
        encode_thermal_reservoir_schedule(&mut enc, reservoir.schedule);
        enc.write_u64(reservoir.bootstrap_trace.raw());
        enc.write_u64(reservoir.last_change.raw());
    }
    enc.write_u64(snapshot.receipt_batches.len() as u64);
    for trace in &snapshot.receipt_batches {
        enc.write_u64(trace.raw());
    }
    enc.write_u64(snapshot.transfer_receipts.len() as u64);
    for receipt in &snapshot.transfer_receipts {
        enc.write_u64(receipt.conservation_trace.raw());
        encode_thermal_cell_key(&mut enc, receipt.cell);
        enc.write_i64(receipt.pre_state);
        enc.write_i64(receipt.post_state);
        encode_option_trace(&mut enc, receipt.cell_change_trace_id);
        enc.write_u64(receipt.faces.len() as u64);
        for face in &receipt.faces {
            encode_thermal_face_record(&mut enc, *face);
        }
        enc.write_u64(receipt.reservoirs.len() as u64);
        for reservoir in &receipt.reservoirs {
            encode_thermal_reservoir_transfer_record(&mut enc, *reservoir);
        }
        encode_thermal_material_transfer_record(&mut enc, receipt.material);
    }
    enc.write_u64(snapshot.conservation_receipts.len() as u64);
    for receipt in &snapshot.conservation_receipts {
        enc.write_u64(receipt.trace.raw());
        enc.write_u64(receipt.tick);
        encode_i128(&mut enc, receipt.total_cell_energy_before);
        encode_i128(&mut enc, receipt.total_cell_energy_after);
        encode_i128(&mut enc, receipt.total_reservoir_budget_before);
        encode_i128(&mut enc, receipt.total_reservoir_budget_after);
        encode_i128(&mut enc, receipt.total_material_retained_before);
        encode_i128(&mut enc, receipt.total_material_retained_after);
        encode_i128(&mut enc, receipt.residual);
    }
    enc.write_u64(snapshot.boundary_records.len() as u64);
    for record in &snapshot.boundary_records {
        encode_thermal_cell_key(&mut enc, record.cell);
        encode_thermal_cell_key(&mut enc, record.neighbor);
        enc.write_i64(record.cell_pre_state);
    }
    buf
}

pub(crate) fn encode_legacy_thermal_transfer(
    receipt: &ThermalCellTransferReceiptSnapshot,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut bytes);
    enc.write_u64(receipt.conservation_trace.raw());
    encode_thermal_cell_key(&mut enc, receipt.cell);
    enc.write_i64(receipt.pre_state);
    enc.write_i64(receipt.post_state);
    encode_option_trace(&mut enc, receipt.cell_change_trace_id);
    enc.write_u64(receipt.faces.len() as u64);
    for face in &receipt.faces {
        encode_thermal_face_record(&mut enc, *face);
    }
    enc.write_u64(receipt.reservoirs.len() as u64);
    for reservoir in &receipt.reservoirs {
        encode_thermal_reservoir_transfer_record(&mut enc, *reservoir);
    }
    encode_thermal_material_transfer_record(&mut enc, receipt.material);
    bytes
}

pub(crate) fn encode_legacy_thermal_conservation(
    receipt: &ThermalConservationReceiptSnapshot,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut bytes);
    enc.write_u64(receipt.trace.raw());
    enc.write_u64(receipt.tick);
    for value in [
        receipt.total_cell_energy_before,
        receipt.total_cell_energy_after,
        receipt.total_reservoir_budget_before,
        receipt.total_reservoir_budget_after,
        receipt.total_material_retained_before,
        receipt.total_material_retained_after,
        receipt.residual,
    ] {
        encode_i128(&mut enc, value);
    }
    bytes
}

pub(crate) fn encode_legacy_thermal_boundary(record: &ThermalBoundaryRecordSnapshot) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut bytes);
    encode_thermal_cell_key(&mut enc, record.cell);
    encode_thermal_cell_key(&mut enc, record.neighbor);
    enc.write_i64(record.cell_pre_state);
    bytes
}

pub fn decode_thermal_section(bytes: &[u8]) -> Result<ThermalSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let parameters = causafera_domains::ThermalParameters {
        transfer_fraction: dec.read_i64()?,
        heat_capacity: dec.read_i64()?,
        scale: dec.read_i64()?,
        material_exchange_fraction: dec.read_i64()?,
        material_thermal_capacity: dec.read_i64()?,
    }
    .validate()
    .map_err(|error| PersistenceError::codec(format!("invalid thermal parameters: {error}")))?;
    let batch_sequence = dec.read_u64()?;
    let conservation_last_change = TraceId::new(dec.read_u64()?);
    let field_count = read_count(&mut dec, 65_536, "thermal field")?;
    let mut fields = Vec::with_capacity(field_count);
    for _ in 0..field_count {
        let chunk = decode_chart_chunk(&mut dec)?;
        let extent = dec.read_u8()?;
        let volume = thermal_field_volume(extent)?;
        let energy = decode_thermal_energy_vec(&mut dec, volume, "thermal energy")?;
        let trace_count = read_count(&mut dec, volume, "thermal last-change trace")?;
        if trace_count != volume {
            return Err(PersistenceError::codec(
                "thermal last-change trace count does not match extent",
            ));
        }
        let mut last_change = Vec::with_capacity(trace_count);
        for _ in 0..trace_count {
            last_change.push(TraceId::new(dec.read_u64()?));
        }
        let last_change_before =
            decode_thermal_energy_vec(&mut dec, volume, "thermal prior energy")?;
        fields.push(ThermalFieldSnapshot {
            chunk,
            extent,
            energy,
            last_change,
            last_change_before,
        });
    }
    reject_unsorted_chunks(fields.iter().map(|field| field.chunk))?;
    let active_region = ThermalActiveRegionSnapshot {
        active_chunks: decode_thermal_chunk_set(&mut dec, "thermal active chunk")?,
        resident_chunks: decode_thermal_chunk_set(&mut dec, "thermal resident chunk")?,
    };
    let reservoir_count = read_count(&mut dec, 65_536, "thermal reservoir")?;
    let mut reservoirs = Vec::with_capacity(reservoir_count);
    for _ in 0..reservoir_count {
        reservoirs.push(ThermalReservoirSnapshot {
            id: causafera_domains::ThermalReservoirId::new(dec.read_u64()?),
            target: decode_thermal_cell_key(&mut dec)?,
            budget: decode_thermal_energy(&mut dec)?,
            schedule: decode_thermal_reservoir_schedule(&mut dec)?,
            bootstrap_trace: TraceId::new(dec.read_u64()?),
            last_change: TraceId::new(dec.read_u64()?),
        });
    }
    reject_unsorted_ids(reservoirs.iter().map(|reservoir| reservoir.id.raw()))?;
    let receipt_batch_count = read_count(&mut dec, 1_000_000, "thermal receipt batch")?;
    let mut receipt_batches = Vec::with_capacity(receipt_batch_count);
    for _ in 0..receipt_batch_count {
        receipt_batches.push(TraceId::new(dec.read_u64()?));
    }
    reject_unsorted_ids(receipt_batches.iter().copied().map(TraceId::raw))?;
    let transfer_receipt_count = read_count(&mut dec, 1_000_000, "thermal transfer receipt")?;
    let mut transfer_receipts = Vec::with_capacity(transfer_receipt_count);
    let mut previous_receipt_key = None;
    for _ in 0..transfer_receipt_count {
        let conservation_trace = TraceId::new(dec.read_u64()?);
        let cell = decode_thermal_cell_key(&mut dec)?;
        let key = (conservation_trace, cell);
        if previous_receipt_key.is_some_and(|previous| previous >= key) {
            return Err(PersistenceError::codec(
                "thermal transfer receipts must be strictly ordered",
            ));
        }
        previous_receipt_key = Some(key);
        let pre_state = decode_thermal_energy(&mut dec)?;
        let post_state = decode_thermal_energy(&mut dec)?;
        let cell_change_trace_id = decode_option_trace(&mut dec)?;
        let face_count = read_count(&mut dec, 6, "thermal face receipt")?;
        let mut faces = Vec::with_capacity(face_count);
        for _ in 0..face_count {
            faces.push(decode_thermal_face_record(&mut dec)?);
        }
        let reservoir_record_count = read_count(&mut dec, 65_536, "thermal reservoir receipt")?;
        let mut reservoir_records = Vec::with_capacity(reservoir_record_count);
        for _ in 0..reservoir_record_count {
            reservoir_records.push(decode_thermal_reservoir_transfer_record(&mut dec)?);
        }
        reject_unsorted_ids(reservoir_records.iter().map(|record| record.id.raw()))?;
        let material = decode_thermal_material_transfer_record(&mut dec)?;
        transfer_receipts.push(ThermalCellTransferReceiptSnapshot {
            conservation_trace,
            cell,
            pre_state,
            post_state,
            cell_change_trace_id,
            faces,
            reservoirs: reservoir_records,
            material,
        });
    }
    let conservation_count = read_count(&mut dec, 1_000_000, "thermal conservation receipt")?;
    let mut conservation_receipts = Vec::with_capacity(conservation_count);
    let mut previous_trace = None;
    for _ in 0..conservation_count {
        let trace = TraceId::new(dec.read_u64()?);
        if previous_trace.is_some_and(|previous| previous >= trace) {
            return Err(PersistenceError::codec(
                "thermal conservation receipts must be strictly trace ordered",
            ));
        }
        previous_trace = Some(trace);
        conservation_receipts.push(ThermalConservationReceiptSnapshot {
            trace,
            tick: dec.read_u64()?,
            total_cell_energy_before: decode_i128(&mut dec)?,
            total_cell_energy_after: decode_i128(&mut dec)?,
            total_reservoir_budget_before: decode_i128(&mut dec)?,
            total_reservoir_budget_after: decode_i128(&mut dec)?,
            total_material_retained_before: decode_i128(&mut dec)?,
            total_material_retained_after: decode_i128(&mut dec)?,
            residual: decode_i128(&mut dec)?,
        });
    }
    let boundary_count = read_count(
        &mut dec,
        MAX_THERMAL_BOUNDARY_RECORDS,
        "thermal boundary record",
    )?;
    let mut boundary_records = Vec::with_capacity(boundary_count);
    let mut previous_boundary_key = None;
    for _ in 0..boundary_count {
        let cell = decode_thermal_cell_key(&mut dec)?;
        let neighbor = decode_thermal_cell_key(&mut dec)?;
        let key = (cell, neighbor);
        if previous_boundary_key.is_some_and(|previous| previous >= key) {
            return Err(PersistenceError::codec(
                "thermal boundary records must be strictly ordered",
            ));
        }
        previous_boundary_key = Some(key);
        boundary_records.push(ThermalBoundaryRecordSnapshot {
            cell,
            neighbor,
            cell_pre_state: decode_thermal_energy(&mut dec)?,
        });
    }
    require_empty(&dec)?;
    Ok(ThermalSnapshot {
        parameters,
        field_set: ThermalFieldSetSnapshot {
            fields,
            batch_sequence,
            conservation_last_change,
        },
        active_region,
        reservoirs,
        receipt_batches,
        transfer_receipts,
        conservation_receipts,
        boundary_records,
    })
}

pub fn encode_resolution_section(
    field: &ResolutionFieldSnapshot,
    policy: &ResolutionPolicySnapshot,
) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(field.id.raw());
    enc.write_u64(field.evaluated_through.raw());
    enc.write_u64(field.entries.len() as u64);
    for entry in &field.entries {
        encode_chart_chunk(&mut enc, entry.chunk);
        enc.write_i64(entry.relevance);
        enc.write_u8(entry.level);
        enc.write_u64(entry.last_trace.raw());
    }
    enc.write_i64(policy.maximum_relevance);
    enc.write_i64(policy.retained_relevance);
    enc.write_i64(policy.hysteresis);
    enc.write_u64(policy.thresholds.len() as u64);
    for threshold in &policy.thresholds {
        enc.write_i64(*threshold);
    }
    enc.write_u64(policy.channels.len() as u64);
    for channel in &policy.channels {
        enc.write_u64(channel.channel().raw());
        enc.write_i64(channel.weight());
    }
    buf
}

pub fn decode_resolution_section(
    bytes: &[u8],
) -> Result<(ResolutionFieldSnapshot, ResolutionPolicySnapshot), PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let id = ResolutionFieldId::new(dec.read_u64()?);
    let evaluated_through = SimulationTime::new(dec.read_u64()?);
    let entry_count = read_count(&mut dec, 65_536, "resolution entry")?;
    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        entries.push(ResolutionEntry {
            chunk: decode_chart_chunk(&mut dec)?,
            relevance: dec.read_i64()?,
            level: dec.read_u8()?,
            last_trace: TraceId::new(dec.read_u64()?),
        });
    }
    reject_unsorted_chunks(entries.iter().map(|entry| entry.chunk))?;
    let maximum_relevance = dec.read_i64()?;
    let retained_relevance = dec.read_i64()?;
    let hysteresis = dec.read_i64()?;
    let threshold_count = read_count(&mut dec, 16, "resolution threshold")?;
    let mut thresholds = Vec::with_capacity(threshold_count);
    for _ in 0..threshold_count {
        thresholds.push(dec.read_i64()?);
    }
    let channel_count = read_count(&mut dec, 64, "resolution channel")?;
    let mut channels = Vec::with_capacity(channel_count);
    for _ in 0..channel_count {
        let channel = ResolutionChannelId::new(dec.read_u64()?);
        let weight = dec.read_i64()?;
        channels.push(
            ChannelWeight::new(channel, weight)
                .map_err(|e| PersistenceError::codec(format!("invalid channel: {e}")))?,
        );
    }
    require_empty(&dec)?;
    Ok((
        ResolutionFieldSnapshot {
            id,
            evaluated_through,
            entries,
        },
        ResolutionPolicySnapshot {
            maximum_relevance,
            retained_relevance,
            hysteresis,
            thresholds,
            channels,
        },
    ))
}

pub fn encode_pattern_history_section(snapshot: &PatternHistorySnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(snapshot.global_cap as u64);
    enc.write_u64(snapshot.per_pattern_cap as u64);
    enc.write_u64(snapshot.samples.len() as u64);
    for sample in &snapshot.samples {
        encode_pattern_sample(&mut enc, sample);
    }
    buf
}

pub fn decode_pattern_history_section(
    bytes: &[u8],
) -> Result<PatternHistorySnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let global_cap = usize_from_u64(dec.read_u64()?, "global pattern cap")?;
    let per_pattern_cap = usize_from_u64(dec.read_u64()?, "per-pattern cap")?;
    let count = read_count(&mut dec, global_cap.max(1), "pattern sample")?;
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        samples.push(decode_pattern_sample(&mut dec)?);
    }
    require_empty(&dec)?;
    Ok(PatternHistorySnapshot {
        samples,
        global_cap,
        per_pattern_cap,
    })
}

pub fn encode_physical_counters_section(snapshot: &PhysicalCountersSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(snapshot.pending_samples.len() as u64);
    for sample in &snapshot.pending_samples {
        encode_pattern_sample(&mut enc, sample);
    }
    enc.write_u64(snapshot.latest_physical_trace.raw());
    encode_option_trace(&mut enc, snapshot.latest_mana_trace);
    enc.write_u64(snapshot.advanced_through.raw());
    for value in [
        snapshot.physical_events,
        snapshot.mana_cell_changes,
        snapshot.mana_physical_effects,
        snapshot.resolution_changes,
        snapshot.resolution_transitions,
        snapshot.perceived_actor_features,
        snapshot.subjective_actor_objects,
        snapshot.actor_actions_committed,
        snapshot.actor_actions_rejected,
        snapshot.population_births,
        snapshot.population_deaths,
        snapshot.population_movements,
        snapshot.actor_promotions,
        snapshot.actor_demotions,
        snapshot.material_activity_events,
        snapshot.next_actor_id,
    ] {
        enc.write_u64(value);
    }
    enc.write_u32(snapshot.last_mana_changes);
    buf
}

pub fn decode_physical_counters_section(
    bytes: &[u8],
) -> Result<PhysicalCountersSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let pending_count = read_count(&mut dec, 4_096, "pending sample")?;
    let mut pending_samples = Vec::with_capacity(pending_count);
    for _ in 0..pending_count {
        pending_samples.push(decode_pattern_sample(&mut dec)?);
    }
    let latest_physical_trace = TraceId::new(dec.read_u64()?);
    let latest_mana_trace = decode_option_trace(&mut dec)?;
    let advanced_through = SimulationTime::new(dec.read_u64()?);
    let physical_events = dec.read_u64()?;
    let mana_cell_changes = dec.read_u64()?;
    let mana_physical_effects = dec.read_u64()?;
    let resolution_changes = dec.read_u64()?;
    let resolution_transitions = dec.read_u64()?;
    let perceived_actor_features = dec.read_u64()?;
    let subjective_actor_objects = dec.read_u64()?;
    let actor_actions_committed = dec.read_u64()?;
    let actor_actions_rejected = dec.read_u64()?;
    let population_births = dec.read_u64()?;
    let population_deaths = dec.read_u64()?;
    let population_movements = dec.read_u64()?;
    let actor_promotions = dec.read_u64()?;
    let actor_demotions = dec.read_u64()?;
    let material_activity_events = dec.read_u64()?;
    let next_actor_id = dec.read_u64()?;
    let last_mana_changes = dec.read_u32()?;
    require_empty(&dec)?;
    Ok(PhysicalCountersSnapshot {
        pending_samples,
        latest_physical_trace,
        latest_mana_trace,
        advanced_through,
        physical_events,
        mana_cell_changes,
        mana_physical_effects,
        resolution_changes,
        resolution_transitions,
        perceived_actor_features,
        subjective_actor_objects,
        actor_actions_committed,
        actor_actions_rejected,
        population_births,
        population_deaths,
        population_movements,
        actor_promotions,
        actor_demotions,
        material_activity_events,
        next_actor_id,
        last_mana_changes,
    })
}

pub fn encode_material_surface_section(snapshot: &MaterialSurfaceSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(snapshot.records.len() as u64);
    for record in &snapshot.records {
        encode_material_surface_id(&mut enc, record.id);
        enc.write_i64(record.surface.condition);
        enc.write_u64(record.surface.contact_count);
        enc.write_u64(record.surface.last_transition.raw());
        encode_option_trace(&mut enc, record.surface.last_contact_trace);
        encode_bool(&mut enc, record.surface.gate.active);
        encode_option_trace(&mut enc, record.surface.gate.last_transition);
        enc.write_i64(record.surface.thermal.retained_energy.get());
        encode_option_trace(&mut enc, record.surface.thermal.last_exchange);
    }
    enc.write_u64(snapshot.pending_physical_changes.len() as u64);
    for id in &snapshot.pending_physical_changes {
        encode_material_surface_id(&mut enc, *id);
    }
    enc.write_u64(snapshot.transitions.len() as u64);
    for transition in &snapshot.transitions {
        encode_material_surface_id(&mut enc, transition.id);
        enc.write_u64(transition.occurred_at.raw());
        enc.write_i64(transition.before_condition);
        enc.write_i64(transition.after_condition);
        enc.write_i64(transition.mana_total);
        encode_option_trace(&mut enc, transition.contact_trace);
        encode_option_trace(&mut enc, transition.mana_effect_trace);
        enc.write_u64(transition.transition_trace.raw());
    }
    enc.write_u64(snapshot.gate_transitions.len() as u64);
    for transition in &snapshot.gate_transitions {
        encode_material_surface_id(&mut enc, transition.id);
        enc.write_u64(transition.occurred_at.raw());
        encode_bool(&mut enc, transition.before_active);
        encode_bool(&mut enc, transition.after_active);
        enc.write_i64(transition.local_mana_before);
        enc.write_i64(transition.local_mana_after);
        enc.write_u64(transition.local_mana_trace.raw());
        encode_option_trace(&mut enc, transition.contact_trace);
        enc.write_u64(transition.transition_trace.raw());
    }
    enc.write_u64(snapshot.thermal_transitions.len() as u64);
    for transition in &snapshot.thermal_transitions {
        encode_material_surface_id(&mut enc, transition.id);
        enc.write_u64(transition.occurred_at.raw());
        enc.write_i64(transition.before_retained);
        enc.write_i64(transition.after_retained);
        enc.write_i64(transition.cell_pre_state);
        enc.write_i64(transition.signed_flux);
        enc.write_u64(transition.cell_trace.raw());
        enc.write_u64(transition.transition_trace.raw());
    }
    buf
}

pub(crate) fn encode_legacy_material_transition(transition: &MaterialSurfaceTransition) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut bytes);
    encode_material_surface_id(&mut enc, transition.id);
    enc.write_u64(transition.occurred_at.raw());
    enc.write_i64(transition.before_condition);
    enc.write_i64(transition.after_condition);
    enc.write_i64(transition.mana_total);
    encode_option_trace(&mut enc, transition.contact_trace);
    encode_option_trace(&mut enc, transition.mana_effect_trace);
    enc.write_u64(transition.transition_trace.raw());
    bytes
}

pub(crate) fn encode_legacy_material_gate(transition: &MaterialSurfaceGateTransition) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut bytes);
    encode_material_surface_id(&mut enc, transition.id);
    enc.write_u64(transition.occurred_at.raw());
    encode_bool(&mut enc, transition.before_active);
    encode_bool(&mut enc, transition.after_active);
    enc.write_i64(transition.local_mana_before);
    enc.write_i64(transition.local_mana_after);
    enc.write_u64(transition.local_mana_trace.raw());
    encode_option_trace(&mut enc, transition.contact_trace);
    enc.write_u64(transition.transition_trace.raw());
    bytes
}

pub(crate) fn encode_legacy_material_thermal(
    transition: &MaterialSurfaceThermalTransition,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut bytes);
    encode_material_surface_id(&mut enc, transition.id);
    enc.write_u64(transition.occurred_at.raw());
    enc.write_i64(transition.before_retained);
    enc.write_i64(transition.after_retained);
    enc.write_i64(transition.cell_pre_state);
    enc.write_i64(transition.signed_flux);
    enc.write_u64(transition.cell_trace.raw());
    enc.write_u64(transition.transition_trace.raw());
    bytes
}

pub fn decode_material_surface_section(
    bytes: &[u8],
) -> Result<MaterialSurfaceSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let record_count = read_count(&mut dec, 4_096, "material surface")?;
    let mut records = Vec::with_capacity(record_count);
    for _ in 0..record_count {
        records.push(MaterialSurfaceRecordSnapshot {
            id: decode_material_surface_id(&mut dec)?,
            surface: MaterialSurface {
                condition: dec.read_i64()?,
                contact_count: dec.read_u64()?,
                last_transition: TraceId::new(dec.read_u64()?),
                last_contact_trace: decode_option_trace(&mut dec)?,
                gate: MaterialSurfaceManaGate {
                    active: decode_bool(&mut dec)?,
                    last_transition: decode_option_trace(&mut dec)?,
                },
                thermal: MaterialSurfaceThermalState {
                    retained_energy: ThermalEnergy::new(dec.read_i64()?).map_err(|_| {
                        PersistenceError::codec("material surface retained energy is negative")
                    })?,
                    last_exchange: decode_option_trace(&mut dec)?,
                },
            },
        });
    }
    reject_unsorted_material_surfaces(records.iter().map(|record| record.id))?;
    let pending_count = read_count(&mut dec, 4_096, "changed material surface")?;
    let mut pending_physical_changes = Vec::with_capacity(pending_count);
    for _ in 0..pending_count {
        pending_physical_changes.push(decode_material_surface_id(&mut dec)?);
    }
    reject_unsorted_material_surfaces(pending_physical_changes.iter().copied())?;
    let transition_count = read_count(
        &mut dec,
        MAX_MATERIAL_SURFACE_TRANSITIONS,
        "material surface transition",
    )?;
    let mut transitions = Vec::with_capacity(transition_count);
    let mut previous_trace = None;
    for _ in 0..transition_count {
        let transition = MaterialSurfaceTransition {
            id: decode_material_surface_id(&mut dec)?,
            occurred_at: SimulationTime::new(dec.read_u64()?),
            before_condition: dec.read_i64()?,
            after_condition: dec.read_i64()?,
            mana_total: dec.read_i64()?,
            contact_trace: decode_option_trace(&mut dec)?,
            mana_effect_trace: decode_option_trace(&mut dec)?,
            transition_trace: TraceId::new(dec.read_u64()?),
        };
        if previous_trace.is_some_and(|previous| previous >= transition.transition_trace) {
            return Err(PersistenceError::codec(
                "material surface transitions must be strictly trace ordered",
            ));
        }
        previous_trace = Some(transition.transition_trace);
        transitions.push(transition);
    }
    let gate_transition_count = read_count(
        &mut dec,
        MAX_MATERIAL_SURFACE_TRANSITIONS,
        "material surface gate transition",
    )?;
    let mut gate_transitions = Vec::with_capacity(gate_transition_count);
    let mut previous_gate_trace = None;
    for _ in 0..gate_transition_count {
        let transition = MaterialSurfaceGateTransition {
            id: decode_material_surface_id(&mut dec)?,
            occurred_at: SimulationTime::new(dec.read_u64()?),
            before_active: decode_bool(&mut dec)?,
            after_active: decode_bool(&mut dec)?,
            local_mana_before: dec.read_i64()?,
            local_mana_after: dec.read_i64()?,
            local_mana_trace: TraceId::new(dec.read_u64()?),
            contact_trace: decode_option_trace(&mut dec)?,
            transition_trace: TraceId::new(dec.read_u64()?),
        };
        if previous_gate_trace.is_some_and(|previous| previous >= transition.transition_trace) {
            return Err(PersistenceError::codec(
                "material surface gate transitions must be strictly trace ordered",
            ));
        }
        previous_gate_trace = Some(transition.transition_trace);
        gate_transitions.push(transition);
    }
    let thermal_transition_count = read_count(
        &mut dec,
        MAX_MATERIAL_SURFACE_TRANSITIONS,
        "material surface thermal transition",
    )?;
    let mut thermal_transitions = Vec::with_capacity(thermal_transition_count);
    let mut previous_thermal_trace = None;
    for _ in 0..thermal_transition_count {
        let transition = MaterialSurfaceThermalTransition {
            id: decode_material_surface_id(&mut dec)?,
            occurred_at: SimulationTime::new(dec.read_u64()?),
            before_retained: dec.read_i64()?,
            after_retained: dec.read_i64()?,
            cell_pre_state: dec.read_i64()?,
            signed_flux: dec.read_i64()?,
            cell_trace: TraceId::new(dec.read_u64()?),
            transition_trace: TraceId::new(dec.read_u64()?),
        };
        if previous_thermal_trace.is_some_and(|previous| previous >= transition.transition_trace) {
            return Err(PersistenceError::codec(
                "material surface thermal transitions must be strictly trace ordered",
            ));
        }
        previous_thermal_trace = Some(transition.transition_trace);
        thermal_transitions.push(transition);
    }
    require_empty(&dec)?;
    Ok(MaterialSurfaceSnapshot {
        records,
        pending_physical_changes,
        transitions,
        gate_transitions,
        thermal_transitions,
    })
}

pub fn encode_actor_objective_section(snapshot: &ActorObjectiveStateSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_i64(snapshot.actor_action_bounds);
    enc.write_u64(snapshot.actors.len() as u64);
    for (actor, state) in &snapshot.actors {
        enc.write_u64(actor.raw());
        encode_actor_objective(&mut enc, state);
    }
    enc.write_u64(snapshot.actor_ancestry.len() as u64);
    for (actor, ancestry) in &snapshot.actor_ancestry {
        enc.write_u64(actor.raw());
        encode_trace_vec(&mut enc, ancestry);
    }
    enc.write_u64(snapshot.actor_objects.len() as u64);
    for (key, object) in &snapshot.actor_objects {
        enc.write_u64(*key);
        encode_actor_object(&mut enc, object);
    }
    buf
}

pub fn decode_actor_objective_section(
    bytes: &[u8],
) -> Result<ActorObjectiveStateSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let actor_action_bounds = dec.read_i64()?;
    let actor_count = read_count(&mut dec, 128, "actor objective")?;
    let mut actors = Vec::with_capacity(actor_count);
    for _ in 0..actor_count {
        actors.push((
            ActorId::new(dec.read_u64()?),
            decode_actor_objective(&mut dec)?,
        ));
    }
    reject_unsorted_ids(actors.iter().map(|(id, _)| id.raw()))?;
    let ancestry_count = read_count(&mut dec, 128, "actor ancestry")?;
    let mut actor_ancestry = Vec::with_capacity(ancestry_count);
    for _ in 0..ancestry_count {
        actor_ancestry.push((
            ActorId::new(dec.read_u64()?),
            decode_trace_vec(&mut dec, 4_096)?,
        ));
    }
    reject_unsorted_ids(actor_ancestry.iter().map(|(id, _)| id.raw()))?;
    let object_count = read_count(&mut dec, 1_024, "actor object")?;
    let mut actor_objects = Vec::with_capacity(object_count);
    for _ in 0..object_count {
        actor_objects.push((dec.read_u64()?, decode_actor_object(&mut dec)?));
    }
    reject_unsorted_ids(actor_objects.iter().map(|(id, _)| *id))?;
    require_empty(&dec)?;
    Ok(ActorObjectiveStateSnapshot {
        actors,
        actor_ancestry,
        actor_objects,
        actor_action_bounds,
    })
}

pub fn encode_actor_subjective_section(snapshot: &ActorSubjectiveStateSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(snapshot.actors.len() as u64);
    for (actor, state) in &snapshot.actors {
        enc.write_u64(actor.raw());
        encode_actor_subjective(&mut enc, state);
    }
    buf
}

pub fn decode_actor_subjective_section(
    bytes: &[u8],
) -> Result<ActorSubjectiveStateSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let actor_count = read_count(&mut dec, 128, "actor subjective")?;
    let mut actors = Vec::with_capacity(actor_count);
    for _ in 0..actor_count {
        actors.push((
            ActorId::new(dec.read_u64()?),
            decode_actor_subjective(&mut dec)?,
        ));
    }
    reject_unsorted_ids(actors.iter().map(|(id, _)| id.raw()))?;
    require_empty(&dec)?;
    Ok(ActorSubjectiveStateSnapshot { actors })
}

pub fn encode_population_section(
    population: &PopulationAggregateSnapshot,
    bootstrap: &BootstrapReceiptSnapshot,
) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u64(population.aggregates.len() as u64);
    for aggregate in &population.aggregates {
        encode_population_aggregate(&mut enc, aggregate);
    }
    enc.write_u64(population.aggregate_actor_pool.len() as u64);
    for (chunk, actors) in &population.aggregate_actor_pool {
        encode_chart_chunk(&mut enc, *chunk);
        enc.write_u64(actors.len() as u64);
        for actor in actors {
            enc.write_u64(actor.raw());
        }
    }
    encode_bootstrap_record(&mut enc, bootstrap);
    buf
}

/// Encode the canonical bootstrap plan, stage results, and receipts.
///
/// Everything is written in the canonical sorted order the runtime holds it in,
/// so the same seed and recipe produce the same bytes; the decoder re-validates
/// that order rather than trusting it.
fn encode_bootstrap_record(
    enc: &mut LittleEndianEncoder<'_>,
    bootstrap: &BootstrapReceiptSnapshot,
) {
    enc.write_u64(bootstrap.plan.id.raw());
    enc.write_u64(bootstrap.plan.world_seed);
    enc.write_u64(bootstrap.plan.stages.len() as u64);
    for stage in &bootstrap.plan.stages {
        enc.write_u64(stage.stage.raw());
        enc.write_u64(stage.process.raw());
        enc.write_u64(stage.starts_at.raw());
        enc.write_u64(stage.ends_at.raw());
        enc.write_u16(u16::from(stage.detail_ordinal));
        enc.write_u64(stage.targets.len() as u64);
        for target in &stage.targets {
            enc.write_u64(target.raw());
        }
        enc.write_u64(stage.dependencies.len() as u64);
        for dependency in &stage.dependencies {
            enc.write_u64(dependency.raw());
        }
        enc.write_u64(stage.external_causes.len() as u64);
        for cause in &stage.external_causes {
            enc.write_u64(cause.raw());
        }
        enc.write_fixed(&stage.parameters.bytes());
    }
    enc.write_u64(bootstrap.stage_results.len() as u64);
    for entry in &bootstrap.stage_results {
        enc.write_u64(entry.stage.raw());
        enc.write_fixed(&entry.result.bytes());
    }
    enc.write_u64(bootstrap.receipts.len() as u64);
    for receipt in &bootstrap.receipts {
        enc.write_u64(receipt.stage.raw());
        enc.write_u64(receipt.completed_at.raw());
        enc.write_fixed(&receipt.result.bytes());
        enc.write_u64(receipt.trace.raw());
        enc.write_u64(receipt.causes.len() as u64);
        for cause in &receipt.causes {
            enc.write_u64(cause.raw());
        }
    }
}

fn decode_bootstrap_record(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<BootstrapReceiptSnapshot, PersistenceError> {
    let id = HistoricalBootstrapId::new(dec.read_u64()?);
    let world_seed = dec.read_u64()?;
    let stage_count = read_count(dec, MAX_HISTORICAL_STAGES, "bootstrap stage")?;
    let mut stages = Vec::with_capacity(stage_count);
    for _ in 0..stage_count {
        let stage = HistoricalStageId::new(dec.read_u64()?);
        let process = HistoricalProcessSchemaId::new(dec.read_u64()?);
        let starts_at = SimulationTime::new(dec.read_u64()?);
        let ends_at = SimulationTime::new(dec.read_u64()?);
        let detail_ordinal = u8::try_from(dec.read_u16()?)
            .map_err(|_| PersistenceError::codec("bootstrap stage detail ordinal out of range"))?;
        let target_count = read_count(dec, MAX_STAGE_TARGETS, "bootstrap stage target")?;
        let mut targets = Vec::with_capacity(target_count);
        for _ in 0..target_count {
            targets.push(ChunkId::new(dec.read_u64()?));
        }
        reject_unsorted_ids(targets.iter().map(|target| target.raw()))?;
        let dependency_count =
            read_count(dec, MAX_STAGE_DEPENDENCIES, "bootstrap stage dependency")?;
        let mut dependencies = Vec::with_capacity(dependency_count);
        for _ in 0..dependency_count {
            dependencies.push(HistoricalStageId::new(dec.read_u64()?));
        }
        reject_unsorted_ids(dependencies.iter().map(|dependency| dependency.raw()))?;
        let external_count =
            read_count(dec, MAX_STAGE_EXTERNAL_CAUSES, "bootstrap external cause")?;
        let mut external_causes = Vec::with_capacity(external_count);
        for _ in 0..external_count {
            external_causes.push(TraceId::new(dec.read_u64()?));
        }
        reject_unsorted_ids(external_causes.iter().map(|cause| cause.raw()))?;
        stages.push(BootstrapStageSnapshot {
            stage,
            process,
            starts_at,
            ends_at,
            detail_ordinal,
            targets,
            dependencies,
            external_causes,
            parameters: StateFingerprint::new(*dec.read_fixed::<32>()?),
        });
    }
    reject_unsorted_ids(stages.iter().map(|stage| stage.stage.raw()))?;
    let result_count = read_count(dec, MAX_HISTORICAL_STAGES, "bootstrap stage result")?;
    let mut stage_results = Vec::with_capacity(result_count);
    for _ in 0..result_count {
        stage_results.push(BootstrapStageResultSnapshot {
            stage: HistoricalStageId::new(dec.read_u64()?),
            result: StateFingerprint::new(*dec.read_fixed::<32>()?),
        });
    }
    reject_unsorted_ids(stage_results.iter().map(|entry| entry.stage.raw()))?;
    let receipt_count = read_count(dec, MAX_HISTORICAL_STAGES, "bootstrap receipt")?;
    let mut receipts = Vec::with_capacity(receipt_count);
    for _ in 0..receipt_count {
        let stage = HistoricalStageId::new(dec.read_u64()?);
        let completed_at = SimulationTime::new(dec.read_u64()?);
        let result = StateFingerprint::new(*dec.read_fixed::<32>()?);
        let trace = TraceId::new(dec.read_u64()?);
        let cause_count = read_count(
            dec,
            MAX_STAGE_EXTERNAL_CAUSES + MAX_STAGE_DEPENDENCIES,
            "bootstrap receipt cause",
        )?;
        let mut causes = Vec::with_capacity(cause_count);
        for _ in 0..cause_count {
            causes.push(TraceId::new(dec.read_u64()?));
        }
        reject_unsorted_ids(causes.iter().map(|cause| cause.raw()))?;
        receipts.push(BootstrapReceiptRecord {
            stage,
            completed_at,
            result,
            trace,
            causes,
        });
    }
    reject_unsorted_ids(receipts.iter().map(|receipt| receipt.stage.raw()))?;
    Ok(BootstrapReceiptSnapshot {
        plan: BootstrapPlanSnapshot {
            id,
            world_seed,
            stages,
        },
        stage_results,
        receipts,
    })
}

pub fn decode_population_section(
    bytes: &[u8],
) -> Result<(PopulationAggregateSnapshot, BootstrapReceiptSnapshot), PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let aggregate_count = read_count(&mut dec, 65_536, "population aggregate")?;
    let mut aggregates = Vec::with_capacity(aggregate_count);
    for _ in 0..aggregate_count {
        aggregates.push(decode_population_aggregate(&mut dec)?);
    }
    reject_unsorted_chunks(aggregates.iter().map(|entry| entry.chart))?;
    let pool_count = read_count(&mut dec, 65_536, "aggregate actor pool")?;
    let mut aggregate_actor_pool = Vec::with_capacity(pool_count);
    for _ in 0..pool_count {
        let chunk = decode_chart_chunk(&mut dec)?;
        let actor_count = read_count(&mut dec, 128, "pooled actor")?;
        let mut actors = Vec::with_capacity(actor_count);
        for _ in 0..actor_count {
            actors.push(ActorId::new(dec.read_u64()?));
        }
        aggregate_actor_pool.push((chunk, actors));
    }
    reject_unsorted_chunks(aggregate_actor_pool.iter().map(|(chunk, _)| *chunk))?;
    let bootstrap = decode_bootstrap_record(&mut dec)?;
    require_empty(&dec)?;
    Ok((
        PopulationAggregateSnapshot {
            aggregates,
            aggregate_actor_pool,
        },
        bootstrap,
    ))
}

pub fn encode_experiment_manifest_section(snapshot: &ExperimentManifestSnapshot) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    enc.write_u16(snapshot.format_version);
    enc.write_u64(snapshot.seed_set.len() as u64);
    for seed in &snapshot.seed_set {
        enc.write_u64(*seed);
    }
    enc.write_u64(snapshot.checkpoint_interval);
    enc.write_u64(snapshot.bootstrap_population);
    enc.write_u64(snapshot.suppression_from.raw());
    enc.write_u64(snapshot.suppression_through.raw());
    enc.write_u64(snapshot.warm_up_ticks);
    enc.write_u64(snapshot.duration_ticks);
    encode_physical_digest(&mut enc, snapshot.physical_digest);
    encode_history_digest(&mut enc, snapshot.history_digest);
    encode_trace_vec(&mut enc, &snapshot.supporting_traces);
    encode_bool(&mut enc, snapshot.evidence_sufficient);
    buf
}

pub fn decode_experiment_manifest_section(
    bytes: &[u8],
) -> Result<ExperimentManifestSnapshot, PersistenceError> {
    let mut dec = LittleEndianDecoder::new(bytes);
    let format_version = dec.read_u16()?;
    let seed_count = read_count(&mut dec, 1_024, "experiment seed")?;
    let mut seed_set = Vec::with_capacity(seed_count);
    for _ in 0..seed_count {
        seed_set.push(dec.read_u64()?);
    }
    let checkpoint_interval = dec.read_u64()?;
    let bootstrap_population = dec.read_u64()?;
    let suppression_from = SimulationTime::new(dec.read_u64()?);
    let suppression_through = SimulationTime::new(dec.read_u64()?);
    let warm_up_ticks = dec.read_u64()?;
    let duration_ticks = dec.read_u64()?;
    let physical_digest = decode_physical_digest(&mut dec)?;
    let history_digest = decode_history_digest(&mut dec)?;
    let supporting_traces = decode_trace_vec(&mut dec, 4_096)?;
    let evidence_sufficient = decode_bool(&mut dec)?;
    require_empty(&dec)?;
    Ok(ExperimentManifestSnapshot {
        format_version,
        seed_set,
        checkpoint_interval,
        bootstrap_population,
        suppression_from,
        suppression_through,
        warm_up_ticks,
        duration_ticks,
        physical_digest,
        history_digest,
        supporting_traces,
        evidence_sufficient,
    })
}

fn encode_runtime_config(enc: &mut LittleEndianEncoder<'_>, config: &RuntimeConfig) {
    enc.write_u64(config.deterministic.world_seed);
    enc.write_u8(config.chunk_extent);
    enc.write_u8(config.active_chunk_radius);
    match config.active_chunk_shape {
        ActiveChunkShape::Line => enc.write_u8(1),
        ActiveChunkShape::Area => enc.write_u8(2),
        ActiveChunkShape::Rectangle(rectangle) => {
            enc.write_u8(3);
            enc.write_u32(rectangle.min_x() as u32);
            enc.write_u32(rectangle.min_y() as u32);
            enc.write_u16(rectangle.width());
            enc.write_u16(rectangle.height());
        }
    }
    enc.write_u64(config.chart_id.raw());
    enc.write_u64(config.pattern_schedule.interval_ticks);
    enc.write_u32(config.pattern_schedule.magnitude);
    encode_option_time(enc, config.pattern_schedule.suppressed_from);
    encode_option_time(enc, config.pattern_schedule.suppressed_through);
    enc.write_u16(config.mana_parameters.base_response);
    enc.write_u16(config.mana_parameters.recurrence_response);
    enc.write_u16(config.mana_parameters.periodicity_response);
    enc.write_u16(config.mana_parameters.synchrony_response);
    enc.write_u16(config.mana_parameters.spatial_response);
    enc.write_u16(config.mana_parameters.diffusion);
    enc.write_u16(config.mana_parameters.decay);
    enc.write_i64(config.mana_parameters.maximum_intensity);
    enc.write_i64(config.mana_parameters.effect_threshold);
    enc.write_i64(config.mana_parameters.effect_hysteresis);
    match config.carrier_adapter {
        CarrierAdapterConfig::TerrainSeed { terrain_seed } => {
            enc.write_u8(1);
            enc.write_u64(terrain_seed);
        }
    }
    enc.write_u8(match config.terrain_participation {
        TerrainParticipation::Standing => 1,
        TerrainParticipation::Inert => 2,
    });
    enc.write_u8(config.actor_count);
    enc.write_u8(config.sensor_count);
    enc.write_i64(config.action_bounds);
    enc.write_u64(config.bootstrap_population);
    encode_bool(enc, config.material_surface_signals_enabled);
    enc.write_u64(
        u64::try_from(config.experiment_recipe_mana_sources.records.len()).unwrap_or(u64::MAX),
    );
    for record in &config.experiment_recipe_mana_sources.records {
        enc.write_u64(record.source_record_id);
        encode_bool(enc, record.enabled);
        enc.write_u64(record.scheduled_tick);
        encode_chart_chunk(enc, record.target_chunk);
        enc.write_u16(record.cell_index);
        enc.write_i64(record.amount);
        enc.write_i64(record.per_record_maximum);
        enc.write_u64(record.policy_schema_id);
    }
    enc.write_i64(config.experiment_recipe_mana_sources.recipe_budget);
    encode_hydrology_config(enc, &config.hydrology);
}

/// The canonical encoding of the hydrology configuration.
///
/// A disabled domain still writes its version fields and its empty collections.
/// Encoding nothing would make "hydrology was off" and "this snapshot predates
/// hydrology" the same bytes, and only one of those is a statement about the
/// world the snapshot describes.
/// The canonical hydrology configuration bytes, for the bootstrap stage's own
/// parameter fingerprint.
///
/// Reuses the recipe encoder rather than deriving a second form, so the plan's
/// parameter fingerprint and the persisted recipe can never disagree about what a
/// session was configured to be.
pub(crate) fn encode_hydrology_config_for_digest(
    enc: &mut LittleEndianEncoder<'_>,
    config: &HydrologyConfig,
) {
    encode_hydrology_config(enc, config);
}

fn encode_hydrology_config(enc: &mut LittleEndianEncoder<'_>, config: &HydrologyConfig) {
    enc.write_u16(config.limits_schema);
    encode_bool(enc, config.enabled);
    enc.write_u16(config.resolution_policy.schema_version);
    encode_bool(enc, config.resolution_policy.enabled);
    enc.write_u8(config.resolution_policy.max_level);
    enc.write_u64(config.grid_metrics.len() as u64);
    for (chart, metric) in &config.grid_metrics {
        enc.write_u64(chart.raw());
        enc.write_u16(metric.schema_version());
        enc.write_u64(metric.cell_area_mm2().get());
        enc.write_u64(metric.orthogonal_edge_length_mm().get());
        enc.write_u64(metric.timestep_millis().get());
    }
    match &config.bootstrap_parameters {
        None => encode_bool(enc, false),
        Some(parameters) => {
            encode_bool(enc, true);
            encode_hydrology_bootstrap_parameters(enc, parameters);
        }
    }
    enc.write_u64(config.forcing_schedule.len() as u64);
    for spec in &config.forcing_schedule {
        enc.write_u64(spec.forcing_id);
        enc.write_u64(spec.scheduled_tick);
        enc.write_u64(spec.precipitation_volume.get());
        enc.write_u64(spec.potential_et_volume.get());
        enc.write_u64(spec.external_inflow_volume.get());
        enc.write_u64(spec.targets.len() as u64);
        for (cell, weight) in &spec.targets {
            encode_hydrology_cell(enc, *cell);
            enc.write_u64(weight.get());
        }
    }
}

pub(crate) fn encode_hydrology_cell(enc: &mut LittleEndianEncoder<'_>, cell: HydrologyCellKey) {
    encode_chart_chunk(enc, cell.chunk());
    enc.write_u16(cell.cell_ordinal());
}

fn encode_hydrology_boundary(
    enc: &mut LittleEndianEncoder<'_>,
    boundary: HydrologyBoundaryCondition,
) {
    for channel in [boundary.surface, boundary.groundwater] {
        match channel {
            FluxBoundary::NoFlux => enc.write_u8(0),
            FluxBoundary::Open {
                external_head_mm,
                conductance_mm2_per_tick,
            } => {
                enc.write_u8(1);
                enc.write_i64(external_head_mm);
                enc.write_u64(conductance_mm2_per_tick);
            }
        }
    }
}

fn encode_hydrology_bootstrap_parameters(
    enc: &mut LittleEndianEncoder<'_>,
    parameters: &HydrologyBootstrapParameters,
) {
    enc.write_u16(parameters.schema_version);
    for volume in [
        parameters.default_surface_capacity,
        parameters.default_soil_capacity,
        parameters.default_groundwater_capacity,
        parameters.initial_surface,
        parameters.initial_soil,
        parameters.initial_groundwater,
        parameters.baseflow_threshold,
        parameters.conveyance_capacity,
        parameters.conveyance_initial_storage,
        parameters.conveyance_inlet_capacity_per_tick,
    ] {
        enc.write_u64(volume.get());
    }
    enc.write_u64(parameters.infiltration_rate_mm_per_second);
    enc.write_u64(parameters.base_surface_transmissivity_mm3_per_second);
    enc.write_u64(parameters.base_groundwater_transmissivity_mm3_per_second);
    enc.write_u64(parameters.roughness_reference_mm.get());
    enc.write_i64(parameters.aquifer_base_offset_mm);
    for (numerator, denominator) in [
        (
            parameters.percolation_fraction_num,
            parameters.percolation_fraction_den,
        ),
        (parameters.specific_yield_num, parameters.specific_yield_den),
        (
            parameters.baseflow_fraction_num,
            parameters.baseflow_fraction_den,
        ),
        (
            parameters.conveyance_release_fraction_num,
            parameters.conveyance_release_fraction_den,
        ),
    ] {
        enc.write_u32(numerator);
        enc.write_u32(denominator.get());
    }
    encode_hydrology_boundary(enc, parameters.default_boundary);
    enc.write_u64(parameters.chart_overrides.len() as u64);
    for (chart, override_record) in &parameters.chart_overrides {
        enc.write_u64(chart.raw());
        encode_hydrology_override(enc, override_record);
    }
    enc.write_u64(parameters.cell_overrides.len() as u64);
    for (cell, override_record) in &parameters.cell_overrides {
        encode_hydrology_cell(enc, *cell);
        encode_hydrology_override(enc, override_record);
    }
}

fn encode_hydrology_override(
    enc: &mut LittleEndianEncoder<'_>,
    override_record: &HydrologyBootstrapOverride,
) {
    for volume in [
        override_record.surface_capacity,
        override_record.soil_capacity,
        override_record.groundwater_capacity,
        override_record.initial_surface,
        override_record.initial_soil,
        override_record.initial_groundwater,
        override_record.baseflow_threshold,
        override_record.conveyance_capacity,
        override_record.conveyance_initial_storage,
        override_record.conveyance_inlet_capacity_per_tick,
    ] {
        match volume {
            None => encode_bool(enc, false),
            Some(volume) => {
                encode_bool(enc, true);
                enc.write_u64(volume.get());
            }
        }
    }
    for value in [
        override_record.infiltration_rate_mm_per_second,
        override_record.base_surface_transmissivity_mm3_per_second,
        override_record.base_groundwater_transmissivity_mm3_per_second,
        override_record.roughness_reference_mm.map(NonZeroU64::get),
    ] {
        match value {
            None => encode_bool(enc, false),
            Some(value) => {
                encode_bool(enc, true);
                enc.write_u64(value);
            }
        }
    }
    match override_record.aquifer_base_offset_mm {
        None => encode_bool(enc, false),
        Some(value) => {
            encode_bool(enc, true);
            enc.write_i64(value);
        }
    }
    for value in [
        override_record.percolation_fraction_num,
        override_record
            .percolation_fraction_den
            .map(NonZeroU32::get),
        override_record.specific_yield_num,
        override_record.specific_yield_den.map(NonZeroU32::get),
        override_record.baseflow_fraction_num,
        override_record.baseflow_fraction_den.map(NonZeroU32::get),
        override_record.conveyance_release_fraction_num,
        override_record
            .conveyance_release_fraction_den
            .map(NonZeroU32::get),
    ] {
        match value {
            None => encode_bool(enc, false),
            Some(value) => {
                encode_bool(enc, true);
                enc.write_u32(value);
            }
        }
    }
    enc.write_u64(override_record.face_boundaries.len() as u64);
    for (direction, boundary) in &override_record.face_boundaries {
        enc.write_u8(direction.code());
        encode_hydrology_boundary(enc, *boundary);
    }
}

fn decode_runtime_config(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<RuntimeConfig, PersistenceError> {
    let mut config = RuntimeConfig::new(dec.read_u64()?);
    config.chunk_extent = dec.read_u8()?;
    config.active_chunk_radius = dec.read_u8()?;
    config.active_chunk_shape = match dec.read_u8()? {
        1 => ActiveChunkShape::Line,
        2 => ActiveChunkShape::Area,
        3 => ActiveChunkShape::Rectangle(
            ChunkRectangle::new(
                dec.read_u32()? as i32,
                dec.read_u32()? as i32,
                dec.read_u16()?,
                dec.read_u16()?,
            )
            .map_err(|error| PersistenceError::codec(error.to_string()))?,
        ),
        other => {
            return Err(PersistenceError::codec(format!(
                "unknown active chunk shape {other}"
            )));
        }
    };
    config.chart_id = SpatialChartId::new(dec.read_u64()?);
    config.pattern_schedule.interval_ticks = dec.read_u64()?;
    config.pattern_schedule.magnitude = dec.read_u32()?;
    config.pattern_schedule.suppressed_from = decode_option_time(dec)?;
    config.pattern_schedule.suppressed_through = decode_option_time(dec)?;
    config.mana_parameters.base_response = dec.read_u16()?;
    config.mana_parameters.recurrence_response = dec.read_u16()?;
    config.mana_parameters.periodicity_response = dec.read_u16()?;
    config.mana_parameters.synchrony_response = dec.read_u16()?;
    config.mana_parameters.spatial_response = dec.read_u16()?;
    config.mana_parameters.diffusion = dec.read_u16()?;
    config.mana_parameters.decay = dec.read_u16()?;
    config.mana_parameters.maximum_intensity = dec.read_i64()?;
    config.mana_parameters.effect_threshold = dec.read_i64()?;
    config.mana_parameters.effect_hysteresis = dec.read_i64()?;
    config.carrier_adapter = match dec.read_u8()? {
        1 => CarrierAdapterConfig::terrain_seed(dec.read_u64()?),
        value => {
            return Err(PersistenceError::codec(format!(
                "unknown carrier adapter {value}"
            )));
        }
    };
    config.terrain_participation = match dec.read_u8()? {
        1 => TerrainParticipation::Standing,
        2 => TerrainParticipation::Inert,
        value => {
            return Err(PersistenceError::codec(format!(
                "unknown terrain participation {value}"
            )));
        }
    };
    config.actor_count = dec.read_u8()?;
    config.sensor_count = dec.read_u8()?;
    config.action_bounds = dec.read_i64()?;
    config.bootstrap_population = dec.read_u64()?;
    config.material_surface_signals_enabled = decode_bool(dec)?;
    let source_count = read_count(
        dec,
        MAX_EXPERIMENT_RECIPE_MANA_SOURCES,
        "experiment recipe mana source",
    )?;
    let mut records = Vec::with_capacity(source_count);
    for _ in 0..source_count {
        records.push(ExperimentRecipeManaSource {
            source_record_id: dec.read_u64()?,
            enabled: decode_bool(dec)?,
            scheduled_tick: dec.read_u64()?,
            target_chunk: decode_chart_chunk(dec)?,
            cell_index: dec.read_u16()?,
            amount: dec.read_i64()?,
            per_record_maximum: dec.read_i64()?,
            policy_schema_id: dec.read_u64()?,
        });
    }
    config.experiment_recipe_mana_sources = ExperimentRecipeManaSourceRecipe {
        records,
        recipe_budget: dec.read_i64()?,
    };
    config.hydrology = decode_hydrology_config(dec)?;
    Ok(config)
}

fn decode_hydrology_config(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyConfig, PersistenceError> {
    let limits_schema = dec.read_u16()?;
    if limits_schema != HYDROLOGY_LIMITS_SCHEMA_V1 {
        return Err(PersistenceError::codec(format!(
            "unsupported hydrology limits schema {limits_schema}"
        )));
    }
    let enabled = decode_bool(dec)?;
    let policy_schema = dec.read_u16()?;
    if policy_schema != HydrologyResolutionPolicy::SCHEMA_VERSION {
        return Err(PersistenceError::codec(format!(
            "unsupported hydrology resolution policy schema {policy_schema}"
        )));
    }
    let resolution_policy = HydrologyResolutionPolicy {
        schema_version: policy_schema,
        enabled: decode_bool(dec)?,
        max_level: dec.read_u8()?,
    };
    let metric_count = read_count(dec, MAX_HYDROLOGY_CHARTS, "hydrology grid metric")?;
    let mut grid_metrics = BTreeMap::new();
    for _ in 0..metric_count {
        let chart = SpatialChartId::new(dec.read_u64()?);
        let schema_version = dec.read_u16()?;
        let metric = HydrologyGridMetric::from_parts(
            schema_version,
            dec.read_u64()?,
            dec.read_u64()?,
            dec.read_u64()?,
        )
        .map_err(|error| PersistenceError::codec(format!("invalid hydrology metric: {error}")))?;
        if grid_metrics.insert(chart, metric).is_some() {
            return Err(PersistenceError::codec("duplicate hydrology grid metric"));
        }
    }
    let bootstrap_parameters = if decode_bool(dec)? {
        Some(decode_hydrology_bootstrap_parameters(dec)?)
    } else {
        None
    };
    let forcing_count = read_count(dec, MAX_HYDROLOGY_FORCING_RECORDS, "hydrology forcing spec")?;
    let mut forcing_schedule = Vec::with_capacity(forcing_count);
    // The same composed bound the state section carries, for the same reason and
    // one layer earlier. `HydrologyConfig::validate` does hold the aggregate, but
    // only once the whole schedule is a value it can be handed — which is after
    // every member vector this loop reserves already exists. The plan asks for it
    // before allocation across the complete schedule, and a recipe is a complete
    // schedule.
    let mut forcing_members = 0_usize;
    for _ in 0..forcing_count {
        let forcing_id = dec.read_u64()?;
        let scheduled_tick = dec.read_u64()?;
        let precipitation_volume = WaterVolume::new(dec.read_u64()?);
        let potential_et_volume = WaterVolume::new(dec.read_u64()?);
        let external_inflow_volume = WaterVolume::new(dec.read_u64()?);
        let target_count = read_count(
            dec,
            MAX_HYDROLOGY_TARGETS_PER_FORCING,
            "hydrology forcing target",
        )?;
        forcing_members = forcing_members.saturating_add(target_count);
        if forcing_members > causafera_geography::MAX_HYDROLOGY_TOTAL_FORCING_MEMBERS {
            return Err(PersistenceError::codec(format!(
                "hydrology forcing member count {forcing_members} exceeds {}",
                causafera_geography::MAX_HYDROLOGY_TOTAL_FORCING_MEMBERS
            )));
        }
        let mut targets = Vec::with_capacity(target_count);
        for _ in 0..target_count {
            let cell = decode_hydrology_cell(dec)?;
            let weight = NonZeroU64::new(dec.read_u64()?).ok_or_else(|| {
                PersistenceError::codec("a hydrology forcing weight must be positive")
            })?;
            targets.push((cell, weight));
        }
        forcing_schedule.push(HydrologyForcingSpec {
            forcing_id,
            scheduled_tick,
            targets,
            precipitation_volume,
            potential_et_volume,
            external_inflow_volume,
        });
    }
    Ok(HydrologyConfig {
        enabled,
        grid_metrics,
        bootstrap_parameters,
        forcing_schedule,
        resolution_policy,
        limits_schema,
    })
}

pub(crate) fn decode_hydrology_cell(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyCellKey, PersistenceError> {
    let chunk = decode_chart_chunk(dec)?;
    HydrologyCellKey::new(chunk, dec.read_u16()?)
        .map_err(|error| PersistenceError::codec(format!("invalid hydrology cell: {error}")))
}

fn decode_hydrology_boundary(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyBoundaryCondition, PersistenceError> {
    let mut channels = [FluxBoundary::NoFlux; 2];
    for channel in &mut channels {
        *channel = match dec.read_u8()? {
            0 => FluxBoundary::NoFlux,
            1 => FluxBoundary::Open {
                external_head_mm: dec.read_i64()?,
                conductance_mm2_per_tick: dec.read_u64()?,
            },
            other => {
                return Err(PersistenceError::codec(format!(
                    "unknown hydrology flux boundary {other}"
                )));
            }
        };
    }
    Ok(HydrologyBoundaryCondition::new(channels[0], channels[1]))
}

fn decode_hydrology_bootstrap_parameters(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyBootstrapParameters, PersistenceError> {
    let schema_version = dec.read_u16()?;
    if schema_version != HYDROLOGY_BOOTSTRAP_PARAMETERS_SCHEMA_V1 {
        return Err(PersistenceError::codec(format!(
            "unsupported hydrology bootstrap parameter schema {schema_version}"
        )));
    }
    let mut volumes = [WaterVolume::ZERO; 10];
    for volume in &mut volumes {
        *volume = WaterVolume::new(dec.read_u64()?);
    }
    let infiltration_rate_mm_per_second = dec.read_u64()?;
    let base_surface_transmissivity_mm3_per_second = dec.read_u64()?;
    let base_groundwater_transmissivity_mm3_per_second = dec.read_u64()?;
    let roughness_reference_mm = NonZeroU64::new(dec.read_u64()?).ok_or_else(|| {
        PersistenceError::codec("a hydrology roughness reference must be positive")
    })?;
    let aquifer_base_offset_mm = dec.read_i64()?;
    let mut fractions = [(0_u32, NonZeroU32::MIN); 4];
    for fraction in &mut fractions {
        let numerator = dec.read_u32()?;
        let denominator = NonZeroU32::new(dec.read_u32()?).ok_or_else(|| {
            PersistenceError::codec("a hydrology fraction denominator must be positive")
        })?;
        *fraction = (numerator, denominator);
    }
    let default_boundary = decode_hydrology_boundary(dec)?;
    let chart_count = read_count(
        dec,
        MAX_HYDROLOGY_CHART_OVERRIDES,
        "hydrology chart override",
    )?;
    let mut chart_overrides = BTreeMap::new();
    for _ in 0..chart_count {
        let chart = SpatialChartId::new(dec.read_u64()?);
        if chart_overrides
            .insert(chart, decode_hydrology_override(dec)?)
            .is_some()
        {
            return Err(PersistenceError::codec(
                "duplicate hydrology chart override",
            ));
        }
    }
    let cell_count = read_count(dec, MAX_HYDROLOGY_CELL_OVERRIDES, "hydrology cell override")?;
    let mut cell_overrides = BTreeMap::new();
    for _ in 0..cell_count {
        let cell = decode_hydrology_cell(dec)?;
        if cell_overrides
            .insert(cell, decode_hydrology_override(dec)?)
            .is_some()
        {
            return Err(PersistenceError::codec("duplicate hydrology cell override"));
        }
    }
    Ok(HydrologyBootstrapParameters {
        schema_version,
        default_surface_capacity: volumes[0],
        default_soil_capacity: volumes[1],
        default_groundwater_capacity: volumes[2],
        initial_surface: volumes[3],
        initial_soil: volumes[4],
        initial_groundwater: volumes[5],
        infiltration_rate_mm_per_second,
        percolation_fraction_num: fractions[0].0,
        percolation_fraction_den: fractions[0].1,
        specific_yield_num: fractions[1].0,
        specific_yield_den: fractions[1].1,
        aquifer_base_offset_mm,
        baseflow_threshold: volumes[6],
        baseflow_fraction_num: fractions[2].0,
        baseflow_fraction_den: fractions[2].1,
        base_surface_transmissivity_mm3_per_second,
        base_groundwater_transmissivity_mm3_per_second,
        roughness_reference_mm,
        conveyance_capacity: volumes[7],
        conveyance_initial_storage: volumes[8],
        conveyance_inlet_capacity_per_tick: volumes[9],
        conveyance_release_fraction_num: fractions[3].0,
        conveyance_release_fraction_den: fractions[3].1,
        default_boundary,
        chart_overrides,
        cell_overrides,
    })
}

fn decode_hydrology_override(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyBootstrapOverride, PersistenceError> {
    let mut volumes = [None; 10];
    for volume in &mut volumes {
        *volume = if decode_bool(dec)? {
            Some(WaterVolume::new(dec.read_u64()?))
        } else {
            None
        };
    }
    let mut wide = [None; 4];
    for value in &mut wide {
        *value = if decode_bool(dec)? {
            Some(dec.read_u64()?)
        } else {
            None
        };
    }
    let aquifer_base_offset_mm = if decode_bool(dec)? {
        Some(dec.read_i64()?)
    } else {
        None
    };
    let mut narrow = [None; 8];
    for value in &mut narrow {
        *value = if decode_bool(dec)? {
            Some(dec.read_u32()?)
        } else {
            None
        };
    }
    let nonzero32 = |value: Option<u32>| -> Result<Option<NonZeroU32>, PersistenceError> {
        match value {
            None => Ok(None),
            Some(value) => NonZeroU32::new(value).map(Some).ok_or_else(|| {
                PersistenceError::codec("a hydrology override denominator must be positive")
            }),
        }
    };
    let face_count = read_count(dec, FaceDirection::ALL.len(), "hydrology face boundary")?;
    let mut face_boundaries = BTreeMap::new();
    for _ in 0..face_count {
        let direction = FaceDirection::from_code(dec.read_u8()?).map_err(|error| {
            PersistenceError::codec(format!("invalid hydrology face direction: {error}"))
        })?;
        if face_boundaries
            .insert(direction, decode_hydrology_boundary(dec)?)
            .is_some()
        {
            return Err(PersistenceError::codec(
                "duplicate hydrology override face boundary",
            ));
        }
    }
    Ok(HydrologyBootstrapOverride {
        surface_capacity: volumes[0],
        soil_capacity: volumes[1],
        groundwater_capacity: volumes[2],
        initial_surface: volumes[3],
        initial_soil: volumes[4],
        initial_groundwater: volumes[5],
        infiltration_rate_mm_per_second: wide[0],
        percolation_fraction_num: narrow[0],
        percolation_fraction_den: nonzero32(narrow[1])?,
        specific_yield_num: narrow[2],
        specific_yield_den: nonzero32(narrow[3])?,
        aquifer_base_offset_mm,
        baseflow_threshold: volumes[6],
        baseflow_fraction_num: narrow[4],
        baseflow_fraction_den: nonzero32(narrow[5])?,
        base_surface_transmissivity_mm3_per_second: wide[1],
        base_groundwater_transmissivity_mm3_per_second: wide[2],
        roughness_reference_mm: wide[3]
            .map(|value| {
                NonZeroU64::new(value).ok_or_else(|| {
                    PersistenceError::codec("a hydrology roughness reference must be positive")
                })
            })
            .transpose()?,
        conveyance_capacity: volumes[7],
        conveyance_initial_storage: volumes[8],
        conveyance_inlet_capacity_per_tick: volumes[9],
        conveyance_release_fraction_num: narrow[6],
        conveyance_release_fraction_den: nonzero32(narrow[7])?,
        face_boundaries,
    })
}

fn encode_actor_objective(enc: &mut LittleEndianEncoder<'_>, snapshot: &ActorObjectiveSnapshot) {
    encode_body(enc, snapshot.body);
    enc.write_u64(snapshot.sensors.len() as u64);
    for sensor in &snapshot.sensors {
        encode_local_coord(enc, sensor.position);
        enc.write_u8(sensor.range);
        enc.write_u64(sensor.kind.raw());
    }
    enc.write_u64(snapshot.features.len() as u64);
    for feature in &snapshot.features {
        encode_feature(enc, feature);
    }
    enc.write_u64(snapshot.proposals.len() as u64);
    for proposal in &snapshot.proposals {
        enc.write_u64(proposal.action_kind.raw());
        encode_subjective_target(enc, proposal.target);
        enc.write_i64(proposal.intensity);
    }
    enc.write_u64(snapshot.validation_results.len() as u64);
    for result in &snapshot.validation_results {
        match result {
            ActionValidationResult::Valid { trace } => {
                enc.write_u8(1);
                enc.write_u64(trace.raw());
            }
            ActionValidationResult::Invalid { cause, trace } => {
                enc.write_u8(2);
                encode_rejection(enc, *cause);
                enc.write_u64(trace.raw());
            }
        }
    }
}

fn decode_actor_objective(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<ActorObjectiveSnapshot, PersistenceError> {
    let body = decode_body(dec)?;
    let sensor_count = read_count(dec, 16, "sensor")?;
    let mut sensors = Vec::with_capacity(sensor_count);
    for _ in 0..sensor_count {
        sensors.push(SensorAperture::new(
            decode_local_coord(dec)?,
            dec.read_u8()?,
            SensorKindId::new(dec.read_u64()?),
        ));
    }
    let feature_count = read_count(dec, 64, "feature")?;
    let mut features = Vec::with_capacity(feature_count);
    for _ in 0..feature_count {
        features.push(decode_feature(dec)?);
    }
    let proposal_count = read_count(dec, 64, "action proposal")?;
    let mut proposals = Vec::with_capacity(proposal_count);
    for _ in 0..proposal_count {
        proposals.push(ActionProposal {
            action_kind: ActionKindId::new(dec.read_u64()?),
            target: decode_subjective_target(dec)?,
            intensity: dec.read_i64()?,
        });
    }
    let result_count = read_count(dec, 256, "validation result")?;
    let mut validation_results = Vec::with_capacity(result_count);
    for _ in 0..result_count {
        validation_results.push(match dec.read_u8()? {
            1 => ActionValidationResult::Valid {
                trace: TraceId::new(dec.read_u64()?),
            },
            2 => ActionValidationResult::Invalid {
                cause: decode_rejection(dec)?,
                trace: TraceId::new(dec.read_u64()?),
            },
            value => {
                return Err(PersistenceError::codec(format!(
                    "unknown action result {value}"
                )));
            }
        });
    }
    Ok(ActorObjectiveSnapshot {
        body,
        sensors,
        features,
        proposals,
        validation_results,
    })
}

fn encode_actor_subjective(enc: &mut LittleEndianEncoder<'_>, snapshot: &ActorSubjectiveSnapshot) {
    match &snapshot.subjective_scene {
        Some(scene) => {
            enc.write_u8(1);
            encode_runtime_subjective_scene(enc, scene);
        }
        None => enc.write_u8(0),
    }
    encode_continuity(enc, &snapshot.continuity);
    encode_attention(enc, &snapshot.attention);
    encode_body_schema(enc, &snapshot.body_schema);
    encode_self_model(enc, &snapshot.self_model);
}

fn decode_actor_subjective(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<ActorSubjectiveSnapshot, PersistenceError> {
    let subjective_scene = match dec.read_u8()? {
        0 => None,
        1 => Some(decode_runtime_subjective_scene(dec)?),
        value => {
            return Err(PersistenceError::codec(format!(
                "unknown scene option {value}"
            )));
        }
    };
    Ok(ActorSubjectiveSnapshot {
        subjective_scene,
        continuity: decode_continuity(dec)?,
        attention: decode_attention(dec)?,
        body_schema: decode_body_schema(dec)?,
        self_model: decode_self_model(dec)?,
    })
}

fn encode_runtime_subjective_scene(
    enc: &mut LittleEndianEncoder<'_>,
    scene: &SubjectiveSceneSnapshot,
) {
    enc.write_u8(scene.perceived_self.energy_band);
    enc.write_u8(scene.perceived_self.motion_band);
    enc.write_u64(scene.objects.len() as u64);
    for object in &scene.objects {
        encode_scene_object(enc, object);
    }
    encode_body_schema(enc, &scene.body_schema);
    enc.write_u64(scene.active_goals.len() as u64);
    for goal in &scene.active_goals {
        enc.write_u64(goal.action_kind.raw());
        encode_subjective_target(enc, goal.target);
        enc.write_i64(goal.urgency);
    }
    encode_cognition_scene(enc, &scene.inner);
}

fn decode_runtime_subjective_scene(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<SubjectiveSceneSnapshot, PersistenceError> {
    let perceived_self = PerceivedSelf {
        energy_band: dec.read_u8()?,
        motion_band: dec.read_u8()?,
    };
    let object_count = read_count(dec, 16, "scene object")?;
    let mut objects = Vec::with_capacity(object_count);
    for _ in 0..object_count {
        objects.push(decode_scene_object(dec)?);
    }
    let body_schema = decode_body_schema(dec)?;
    let goal_count = read_count(dec, 16, "active goal")?;
    let mut active_goals = Vec::with_capacity(goal_count);
    for _ in 0..goal_count {
        active_goals.push(crate::ActiveGoal {
            action_kind: ActionKindId::new(dec.read_u64()?),
            target: decode_subjective_target(dec)?,
            urgency: dec.read_i64()?,
        });
    }
    let inner = decode_cognition_scene(dec)?;
    Ok(SubjectiveSceneSnapshot {
        perceived_self,
        objects,
        body_schema,
        active_goals,
        inner,
    })
}

fn encode_cognition_scene(
    enc: &mut LittleEndianEncoder<'_>,
    scene: &causafera_cognition::SubjectiveSceneSnapshot,
) {
    enc.write_u64(scene.time.raw());
    enc.write_u64(scene.objects.len() as u64);
    for object in &scene.objects {
        encode_scene_object(enc, object);
    }
    encode_body_schema(enc, &scene.body_schema);
    enc.write_u64(scene.active_self.len() as u64);
    for association in &scene.active_self {
        encode_self_association(enc, *association);
    }
}

fn decode_cognition_scene(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_cognition::SubjectiveSceneSnapshot, PersistenceError> {
    let time = SimulationTime::new(dec.read_u64()?);
    let object_count = read_count(dec, 16, "inner scene object")?;
    let mut objects = Vec::with_capacity(object_count);
    for _ in 0..object_count {
        objects.push(decode_scene_object(dec)?);
    }
    let body_schema = decode_body_schema(dec)?;
    let self_count = read_count(dec, 4, "active self")?;
    let mut active_self = Vec::with_capacity(self_count);
    for _ in 0..self_count {
        active_self.push(decode_self_association(dec)?);
    }
    Ok(causafera_cognition::SubjectiveSceneSnapshot {
        time,
        objects,
        body_schema,
        active_self,
    })
}

pub(crate) fn encode_body(enc: &mut LittleEndianEncoder<'_>, body: MinimalBodyState) {
    encode_world_coord(enc, body.position);
    enc.write_u64(body.orientation.yaw.to_bits());
    enc.write_u64(body.orientation.pitch.to_bits());
    enc.write_u64(body.orientation.roll.to_bits());
    enc.write_u64(body.velocity.x.to_bits());
    enc.write_u64(body.velocity.y.to_bits());
    enc.write_u64(body.velocity.z.to_bits());
    enc.write_u64(body.angular_velocity.x.to_bits());
    enc.write_u64(body.angular_velocity.y.to_bits());
    enc.write_u64(body.angular_velocity.z.to_bits());
    enc.write_i64(body.energy);
}

fn decode_body(dec: &mut LittleEndianDecoder<'_>) -> Result<MinimalBodyState, PersistenceError> {
    Ok(MinimalBodyState {
        position: decode_world_coord(dec)?,
        orientation: causafera_types::Orientation::new(
            f64::from_bits(dec.read_u64()?),
            f64::from_bits(dec.read_u64()?),
            f64::from_bits(dec.read_u64()?),
        ),
        velocity: Velocity::new(
            f64::from_bits(dec.read_u64()?),
            f64::from_bits(dec.read_u64()?),
            f64::from_bits(dec.read_u64()?),
        ),
        angular_velocity: AngularVelocity::new(
            f64::from_bits(dec.read_u64()?),
            f64::from_bits(dec.read_u64()?),
            f64::from_bits(dec.read_u64()?),
        ),
        energy: dec.read_i64()?,
    })
}

fn encode_feature(enc: &mut LittleEndianEncoder<'_>, feature: &GenericFeature) {
    enc.write_u64(feature.percept.raw());
    enc.write_u64(feature.attention_target.raw());
    enc.write_u8(feature_relation_tag(feature.relation));
    encode_feature_value(enc, feature.value);
    for value in feature.appearance.0 {
        enc.write_u16(value);
    }
    for value in feature.relative_position {
        enc.write_u32(value as u32);
    }
    enc.write_u32(feature.strength.raw());
    enc.write_u64(feature.time.raw());
}

fn decode_feature(dec: &mut LittleEndianDecoder<'_>) -> Result<GenericFeature, PersistenceError> {
    let percept = PerceptId::new(dec.read_u64()?);
    let attention_target = AttentionTargetId::new(dec.read_u64()?);
    let relation = decode_feature_relation(dec.read_u8()?)?;
    let value = decode_feature_value(dec)?;
    let mut appearance = [0_u16; 4];
    for item in &mut appearance {
        *item = dec.read_u16()?;
    }
    let mut relative_position = [0_i32; 3];
    for item in &mut relative_position {
        *item = dec.read_u32()? as i32;
    }
    let strength = causafera_cognition::CognitiveWeight::new(dec.read_u32()?)
        .map_err(|e| PersistenceError::codec(format!("invalid cognitive weight: {e}")))?;
    Ok(GenericFeature {
        percept,
        attention_target,
        relation,
        value,
        appearance: causafera_cognition::AppearanceSignature(appearance),
        relative_position,
        strength,
        time: SimulationTime::new(dec.read_u64()?),
    })
}

fn encode_feature_value(enc: &mut LittleEndianEncoder<'_>, value: FeatureValue) {
    match value {
        FeatureValue::Scalar(value) => {
            enc.write_u8(1);
            enc.write_u64(value.to_bits());
        }
        FeatureValue::Direction(direction) => {
            enc.write_u8(2);
            enc.write_u64(direction.x.to_bits());
            enc.write_u64(direction.y.to_bits());
            enc.write_u64(direction.z.to_bits());
        }
        FeatureValue::FrequencyBand(value) => {
            enc.write_u8(3);
            enc.write_u8(value);
        }
        FeatureValue::MagnitudeBand(value) => {
            enc.write_u8(4);
            enc.write_u8(value);
        }
    }
}

fn decode_feature_value(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<FeatureValue, PersistenceError> {
    Ok(match dec.read_u8()? {
        1 => FeatureValue::Scalar(f64::from_bits(dec.read_u64()?)),
        2 => FeatureValue::Direction(Direction3D::new(
            f64::from_bits(dec.read_u64()?),
            f64::from_bits(dec.read_u64()?),
            f64::from_bits(dec.read_u64()?),
        )),
        3 => FeatureValue::FrequencyBand(dec.read_u8()?),
        4 => FeatureValue::MagnitudeBand(dec.read_u8()?),
        value => {
            return Err(PersistenceError::codec(format!(
                "unknown feature value {value}"
            )));
        }
    })
}

fn feature_relation_tag(relation: FeatureRelation) -> u8 {
    match relation {
        FeatureRelation::Change => 1,
        FeatureRelation::Magnitude => 2,
        FeatureRelation::Direction => 3,
        FeatureRelation::Variance => 4,
        FeatureRelation::Periodicity => 5,
        FeatureRelation::Synchrony => 6,
        FeatureRelation::Recurrence => 7,
        FeatureRelation::Duration => 8,
        FeatureRelation::SpatialRelation => 9,
        FeatureRelation::TemporalRelation => 10,
        FeatureRelation::CoOccurrence => 11,
        FeatureRelation::StructuralSimilarity => 12,
        FeatureRelation::RelativeDifference => 13,
        FeatureRelation::SequenceSimilarity => 14,
    }
}

fn decode_feature_relation(tag: u8) -> Result<FeatureRelation, PersistenceError> {
    Ok(match tag {
        1 => FeatureRelation::Change,
        2 => FeatureRelation::Magnitude,
        3 => FeatureRelation::Direction,
        4 => FeatureRelation::Variance,
        5 => FeatureRelation::Periodicity,
        6 => FeatureRelation::Synchrony,
        7 => FeatureRelation::Recurrence,
        8 => FeatureRelation::Duration,
        9 => FeatureRelation::SpatialRelation,
        10 => FeatureRelation::TemporalRelation,
        11 => FeatureRelation::CoOccurrence,
        12 => FeatureRelation::StructuralSimilarity,
        13 => FeatureRelation::RelativeDifference,
        14 => FeatureRelation::SequenceSimilarity,
        value => {
            return Err(PersistenceError::codec(format!(
                "unknown feature relation {value}"
            )));
        }
    })
}

fn encode_subjective_target(enc: &mut LittleEndianEncoder<'_>, target: SubjectiveTarget) {
    match target {
        SubjectiveTarget::SelfBody => enc.write_u8(1),
        SubjectiveTarget::Object(id) => {
            enc.write_u8(2);
            enc.write_u64(id.raw());
        }
        SubjectiveTarget::Relative(relative) => {
            enc.write_u8(3);
            for value in relative {
                enc.write_u32(value as u32);
            }
        }
    }
}

fn decode_subjective_target(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<SubjectiveTarget, PersistenceError> {
    Ok(match dec.read_u8()? {
        1 => SubjectiveTarget::SelfBody,
        2 => SubjectiveTarget::Object(PerceivedObjectId::new(dec.read_u64()?)),
        3 => SubjectiveTarget::Relative([
            dec.read_u32()? as i32,
            dec.read_u32()? as i32,
            dec.read_u32()? as i32,
        ]),
        value => {
            return Err(PersistenceError::codec(format!(
                "unknown subjective target {value}"
            )));
        }
    })
}

fn encode_rejection(enc: &mut LittleEndianEncoder<'_>, rejection: ActionRejection) {
    enc.write_u8(match rejection {
        ActionRejection::MissingSubjectiveTarget => 1,
        ActionRejection::OutOfBounds => 2,
        ActionRejection::InsufficientEnergy => 3,
    });
}

fn decode_rejection(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<ActionRejection, PersistenceError> {
    Ok(match dec.read_u8()? {
        1 => ActionRejection::MissingSubjectiveTarget,
        2 => ActionRejection::OutOfBounds,
        3 => ActionRejection::InsufficientEnergy,
        value => {
            return Err(PersistenceError::codec(format!(
                "unknown rejection {value}"
            )));
        }
    })
}

fn encode_attention(
    enc: &mut LittleEndianEncoder<'_>,
    snapshot: &causafera_cognition::AttentionStateSnapshot,
) {
    enc.write_u8(snapshot.config.capacity);
    enc.write_u32(snapshot.config.salience_threshold);
    enc.write_u32(snapshot.config.continuity_bonus);
    encode_option_time(enc, snapshot.last_update);
    enc.write_u64(snapshot.foci.len() as u64);
    for focus in &snapshot.foci {
        enc.write_u64(focus.target.raw());
        enc.write_u64(focus.active_since.raw());
        enc.write_u64(focus.supporting_percept.raw());
    }
}

fn decode_attention(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_cognition::AttentionStateSnapshot, PersistenceError> {
    let config = causafera_cognition::AttentionConfigSnapshot {
        capacity: dec.read_u8()?,
        salience_threshold: dec.read_u32()?,
        continuity_bonus: dec.read_u32()?,
    };
    let last_update = decode_option_time(dec)?;
    let count = read_count(dec, 8, "attention focus")?;
    let mut foci = Vec::with_capacity(count);
    for _ in 0..count {
        foci.push(causafera_cognition::AttentionFocus {
            target: AttentionTargetId::new(dec.read_u64()?),
            active_since: SimulationTime::new(dec.read_u64()?),
            supporting_percept: PerceptId::new(dec.read_u64()?),
        });
    }
    Ok(causafera_cognition::AttentionStateSnapshot {
        config,
        foci,
        last_update,
    })
}

fn encode_body_schema(
    enc: &mut LittleEndianEncoder<'_>,
    snapshot: &causafera_cognition::BodySchemaSnapshot,
) {
    enc.write_u64(snapshot.parts.len() as u64);
    for part in &snapshot.parts {
        enc.write_u64(part.id.raw());
        for value in part.relative_position {
            enc.write_u32(value as u32);
        }
        enc.write_u32(part.extent);
        enc.write_u32(part.mobility.raw());
        enc.write_u32(part.confidence.raw());
    }
}

fn decode_body_schema(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_cognition::BodySchemaSnapshot, PersistenceError> {
    let count = read_count(dec, 16, "body schema part")?;
    let mut parts = Vec::with_capacity(count);
    for _ in 0..count {
        parts.push(causafera_cognition::BodySchemaPart {
            id: SubjectiveBodyPartId::new(dec.read_u64()?),
            relative_position: [
                dec.read_u32()? as i32,
                dec.read_u32()? as i32,
                dec.read_u32()? as i32,
            ],
            extent: dec.read_u32()?,
            mobility: causafera_cognition::CognitiveWeight::new(dec.read_u32()?)
                .map_err(|e| PersistenceError::codec(format!("invalid mobility: {e}")))?,
            confidence: causafera_cognition::CognitiveWeight::new(dec.read_u32()?)
                .map_err(|e| PersistenceError::codec(format!("invalid confidence: {e}")))?,
        });
    }
    Ok(causafera_cognition::BodySchemaSnapshot { parts })
}

fn encode_self_model(
    enc: &mut LittleEndianEncoder<'_>,
    snapshot: &causafera_cognition::SelfModelSnapshot,
) {
    enc.write_u64(snapshot.associations.len() as u64);
    for association in &snapshot.associations {
        encode_self_association(enc, *association);
    }
}

fn decode_self_model(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_cognition::SelfModelSnapshot, PersistenceError> {
    let count = read_count(dec, 16, "self association")?;
    let mut associations = Vec::with_capacity(count);
    for _ in 0..count {
        associations.push(decode_self_association(dec)?);
    }
    Ok(causafera_cognition::SelfModelSnapshot { associations })
}

fn encode_self_association(
    enc: &mut LittleEndianEncoder<'_>,
    association: causafera_cognition::SelfAssociation,
) {
    enc.write_u64(association.id.raw());
    enc.write_u32(association.strength.raw());
    enc.write_u64(association.supporting_percept.raw());
}

fn decode_self_association(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_cognition::SelfAssociation, PersistenceError> {
    Ok(causafera_cognition::SelfAssociation {
        id: SelfAssociationId::new(dec.read_u64()?),
        strength: causafera_cognition::CognitiveWeight::new(dec.read_u32()?)
            .map_err(|e| PersistenceError::codec(format!("invalid self strength: {e}")))?,
        supporting_percept: PerceptId::new(dec.read_u64()?),
    })
}

fn encode_scene_object(
    enc: &mut LittleEndianEncoder<'_>,
    object: &causafera_cognition::SceneObject,
) {
    enc.write_u64(object.id.raw());
    for value in object.appearance.0 {
        enc.write_u16(value);
    }
    for value in object.relative_position {
        enc.write_u32(value as u32);
    }
    enc.write_u32(object.confidence.raw());
    enc.write_u64(object.supporting_percept.raw());
}

fn decode_scene_object(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_cognition::SceneObject, PersistenceError> {
    let id = PerceivedObjectId::new(dec.read_u64()?);
    let mut appearance = [0_u16; 4];
    for value in &mut appearance {
        *value = dec.read_u16()?;
    }
    Ok(causafera_cognition::SceneObject {
        id,
        appearance: causafera_cognition::AppearanceSignature(appearance),
        relative_position: [
            dec.read_u32()? as i32,
            dec.read_u32()? as i32,
            dec.read_u32()? as i32,
        ],
        confidence: causafera_cognition::CognitiveWeight::new(dec.read_u32()?)
            .map_err(|e| PersistenceError::codec(format!("invalid object confidence: {e}")))?,
        supporting_percept: PerceptId::new(dec.read_u64()?),
    })
}

fn encode_continuity(
    enc: &mut LittleEndianEncoder<'_>,
    snapshot: &causafera_cognition::SceneContinuitySnapshot,
) {
    enc.write_u64(snapshot.next_object_id);
    encode_option_time(enc, snapshot.last_update);
    enc.write_u32(snapshot.appearance_tolerance);
    enc.write_u32(snapshot.position_tolerance);
    enc.write_u64(snapshot.tracked.len() as u64);
    for object in &snapshot.tracked {
        enc.write_u64(object.id.raw());
        enc.write_u64(object.last_target.raw());
        for value in object.appearance.0 {
            enc.write_u16(value);
        }
        for value in object.relative_position {
            enc.write_u32(value as u32);
        }
        enc.write_u32(object.confidence.raw());
        enc.write_u64(object.last_seen.raw());
        enc.write_u64(object.supporting_percept.raw());
    }
}

fn decode_continuity(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_cognition::SceneContinuitySnapshot, PersistenceError> {
    let next_object_id = dec.read_u64()?;
    let last_update = decode_option_time(dec)?;
    let appearance_tolerance = dec.read_u32()?;
    let position_tolerance = dec.read_u32()?;
    let count = read_count(dec, 32, "tracked object")?;
    let mut tracked = Vec::with_capacity(count);
    for _ in 0..count {
        let id = PerceivedObjectId::new(dec.read_u64()?);
        let last_target = AttentionTargetId::new(dec.read_u64()?);
        let mut appearance = [0_u16; 4];
        for value in &mut appearance {
            *value = dec.read_u16()?;
        }
        tracked.push(causafera_cognition::TrackedObjectSnapshot {
            id,
            last_target,
            appearance: causafera_cognition::AppearanceSignature(appearance),
            relative_position: [
                dec.read_u32()? as i32,
                dec.read_u32()? as i32,
                dec.read_u32()? as i32,
            ],
            confidence: causafera_cognition::CognitiveWeight::new(dec.read_u32()?)
                .map_err(|e| PersistenceError::codec(format!("invalid tracked confidence: {e}")))?,
            last_seen: SimulationTime::new(dec.read_u64()?),
            supporting_percept: PerceptId::new(dec.read_u64()?),
        });
    }
    Ok(causafera_cognition::SceneContinuitySnapshot {
        tracked,
        next_object_id,
        last_update,
        appearance_tolerance,
        position_tolerance,
    })
}

pub(crate) fn encode_terrain_carrier(
    enc: &mut LittleEndianEncoder<'_>,
    snapshot: &TerrainCarrierSnapshot,
) {
    encode_chart_chunk(enc, snapshot.chunk);
    enc.write_u8(snapshot.field_extent);
    enc.write_u64(snapshot.world_seed);
    enc.write_u64(snapshot.generation_trace.raw());
    enc.write_u64(snapshot.generator);
    enc.write_u64(snapshot.parameters);
    encode_trace_vec(enc, &snapshot.causal_inputs);
    enc.write_u64(snapshot.elevations_mm.len() as u64);
    for value in &snapshot.elevations_mm {
        enc.write_u32(*value as u32);
    }
    enc.write_u64(snapshot.surface_materials.len() as u64);
    for material in &snapshot.surface_materials {
        enc.write_u64(material.raw());
    }
    enc.write_u64(snapshot.roughness_mm.len() as u64);
    for value in &snapshot.roughness_mm {
        enc.write_u32(*value);
    }
}

fn decode_terrain_carrier(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<TerrainCarrierSnapshot, PersistenceError> {
    let chunk = decode_chart_chunk(dec)?;
    let field_extent = dec.read_u8()?;
    let world_seed = dec.read_u64()?;
    let generation_trace = TraceId::new(dec.read_u64()?);
    let generator = dec.read_u64()?;
    let parameters = dec.read_u64()?;
    let causal_inputs = decode_trace_vec(dec, 4_096)?;
    let elevation_count = read_count(dec, 32 * 32, "terrain elevation")?;
    let mut elevations_mm = Vec::with_capacity(elevation_count);
    for _ in 0..elevation_count {
        elevations_mm.push(dec.read_u32()? as i32);
    }
    let material_count = read_count(dec, 32 * 32, "terrain material")?;
    let mut surface_materials = Vec::with_capacity(material_count);
    for _ in 0..material_count {
        surface_materials.push(causafera_types::MaterialId::new(dec.read_u64()?));
    }
    let roughness_count = read_count(dec, 32 * 32, "terrain roughness")?;
    let mut roughness_mm = Vec::with_capacity(roughness_count);
    for _ in 0..roughness_count {
        roughness_mm.push(dec.read_u32()?);
    }
    Ok(TerrainCarrierSnapshot {
        chunk,
        field_extent,
        world_seed,
        generation_trace,
        generator,
        parameters,
        causal_inputs,
        elevations_mm,
        surface_materials,
        roughness_mm,
    })
}

fn encode_actor_object(enc: &mut LittleEndianEncoder<'_>, object: &ActorPhysicalObject) {
    enc.write_u64(object.object_key);
    encode_world_coord(enc, object.position);
    enc.write_i64(object.magnitude);
    encode_bool(enc, object.accessible);
    encode_bool(enc, object.occluded);
    enc.write_u64(object.trace.raw());
}

fn decode_actor_object(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<ActorPhysicalObject, PersistenceError> {
    Ok(ActorPhysicalObject {
        object_key: dec.read_u64()?,
        position: decode_world_coord(dec)?,
        magnitude: dec.read_i64()?,
        accessible: decode_bool(dec)?,
        occluded: decode_bool(dec)?,
        trace: TraceId::new(dec.read_u64()?),
    })
}

fn encode_population_aggregate(enc: &mut LittleEndianEncoder<'_>, aggregate: &PopulationAggregate) {
    encode_chart_chunk(enc, aggregate.chart);
    enc.write_u64(aggregate.count);
    enc.write_u64(aggregate.births);
    enc.write_u64(aggregate.deaths);
    enc.write_i64(aggregate.material_inflow);
    enc.write_i64(aggregate.material_outflow);
    encode_trace_vec(enc, &aggregate.causal_ancestry);
}

fn decode_population_aggregate(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<PopulationAggregate, PersistenceError> {
    Ok(PopulationAggregate {
        chart: decode_chart_chunk(dec)?,
        count: dec.read_u64()?,
        births: dec.read_u64()?,
        deaths: dec.read_u64()?,
        material_inflow: dec.read_i64()?,
        material_outflow: dec.read_i64()?,
        causal_ancestry: decode_trace_vec(dec, 4_096)?,
    })
}

fn encode_pattern_sample(
    enc: &mut LittleEndianEncoder<'_>,
    sample: &causafera_domains::PhysicalPatternSample,
) {
    encode_chart_chunk(enc, sample.chunk);
    enc.write_u64(sample.pattern.raw());
    encode_local_coord(enc, sample.position);
    enc.write_u64(sample.observed_at.raw());
    enc.write_u32(sample.magnitude);
    enc.write_u32(sample.source_ordinal);
    enc.write_u64(sample.cause.raw());
}

fn decode_pattern_sample(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_domains::PhysicalPatternSample, PersistenceError> {
    Ok(causafera_domains::PhysicalPatternSample {
        chunk: decode_chart_chunk(dec)?,
        pattern: PhysicalPatternId::new(dec.read_u64()?),
        position: decode_local_coord(dec)?,
        observed_at: SimulationTime::new(dec.read_u64()?),
        magnitude: dec.read_u32()?,
        source_ordinal: dec.read_u32()?,
        cause: TraceId::new(dec.read_u64()?),
    })
}

fn encode_physical_digest(enc: &mut LittleEndianEncoder<'_>, digest: crate::PhysicalStateDigest) {
    enc.write_u16(digest.schema_version.raw());
    enc.write_fixed(&digest.bytes());
}

fn decode_physical_digest(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<crate::PhysicalStateDigest, PersistenceError> {
    Ok(crate::PhysicalStateDigest {
        schema_version: crate::DigestSchemaVersion::new(dec.read_u16()?),
        fingerprint: causafera_core::StateFingerprint::new(*dec.read_fixed::<32>()?),
    })
}

fn encode_history_digest(enc: &mut LittleEndianEncoder<'_>, digest: crate::HistoryDigest) {
    enc.write_u16(digest.schema_version.raw());
    enc.write_fixed(&digest.bytes());
}

fn decode_history_digest(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<crate::HistoryDigest, PersistenceError> {
    Ok(crate::HistoryDigest {
        schema_version: crate::DigestSchemaVersion::new(dec.read_u16()?),
        fingerprint: causafera_core::StateFingerprint::new(*dec.read_fixed::<32>()?),
    })
}

fn encode_thermal_chunk_set(enc: &mut LittleEndianEncoder<'_>, chunks: &[ChartChunkCoord]) {
    enc.write_u64(chunks.len() as u64);
    for chunk in chunks {
        encode_chart_chunk(enc, *chunk);
    }
}

fn decode_thermal_chunk_set(
    dec: &mut LittleEndianDecoder<'_>,
    label: &str,
) -> Result<Vec<ChartChunkCoord>, PersistenceError> {
    let count = read_count(dec, 65_536, label)?;
    let mut chunks = Vec::with_capacity(count);
    for _ in 0..count {
        chunks.push(decode_chart_chunk(dec)?);
    }
    reject_unsorted_chunks(chunks.iter().copied())?;
    Ok(chunks)
}

fn encode_thermal_cell_key(
    enc: &mut LittleEndianEncoder<'_>,
    key: causafera_domains::ThermalCellKey,
) {
    encode_chart_chunk(enc, key.chunk);
    enc.write_u16(key.cell_index);
}

fn decode_thermal_cell_key(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_domains::ThermalCellKey, PersistenceError> {
    Ok(causafera_domains::ThermalCellKey::new(
        decode_chart_chunk(dec)?,
        dec.read_u16()?,
    ))
}

fn encode_thermal_reservoir_schedule(
    enc: &mut LittleEndianEncoder<'_>,
    schedule: ThermalReservoirScheduleSnapshot,
) {
    match schedule {
        ThermalReservoirScheduleSnapshot::PerTick(amount) => {
            enc.write_u8(1);
            enc.write_i64(amount);
        }
        ThermalReservoirScheduleSnapshot::OneShot => enc.write_u8(2),
    }
}

fn decode_thermal_reservoir_schedule(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<ThermalReservoirScheduleSnapshot, PersistenceError> {
    match dec.read_u8()? {
        1 => Ok(ThermalReservoirScheduleSnapshot::PerTick(
            decode_thermal_energy(dec)?,
        )),
        2 => Ok(ThermalReservoirScheduleSnapshot::OneShot),
        value => Err(PersistenceError::codec(format!(
            "unknown thermal reservoir schedule {value}"
        ))),
    }
}

fn encode_thermal_face_record(
    enc: &mut LittleEndianEncoder<'_>,
    record: ThermalFaceRecordSnapshot,
) {
    encode_thermal_cell_key(enc, record.neighbor);
    enc.write_i64(record.signed_flux);
    enc.write_i64(record.neighbor_pre_state);
}

fn decode_thermal_face_record(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<ThermalFaceRecordSnapshot, PersistenceError> {
    Ok(ThermalFaceRecordSnapshot {
        neighbor: decode_thermal_cell_key(dec)?,
        signed_flux: dec.read_i64()?,
        neighbor_pre_state: decode_thermal_energy(dec)?,
    })
}

fn encode_thermal_reservoir_transfer_record(
    enc: &mut LittleEndianEncoder<'_>,
    record: ThermalReservoirTransferRecordSnapshot,
) {
    enc.write_u64(record.id.raw());
    enc.write_i64(record.scheduled_injection);
    enc.write_i64(record.accepted_injection);
    enc.write_i64(record.rejected_injection);
    encode_option_trace(enc, record.transfer_trace_id);
}

fn decode_thermal_reservoir_transfer_record(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<ThermalReservoirTransferRecordSnapshot, PersistenceError> {
    Ok(ThermalReservoirTransferRecordSnapshot {
        id: causafera_domains::ThermalReservoirId::new(dec.read_u64()?),
        scheduled_injection: decode_thermal_energy(dec)?,
        accepted_injection: decode_thermal_energy(dec)?,
        rejected_injection: decode_thermal_energy(dec)?,
        transfer_trace_id: decode_option_trace(dec)?,
    })
}

fn encode_thermal_material_transfer_record(
    enc: &mut LittleEndianEncoder<'_>,
    record: Option<ThermalMaterialTransferRecordSnapshot>,
) {
    match record {
        Some(record) => {
            encode_bool(enc, true);
            enc.write_i64(record.retained_before);
            enc.write_i64(record.retained_after);
            enc.write_i64(record.signed_flux);
            enc.write_i64(record.rejected);
        }
        None => encode_bool(enc, false),
    }
}

fn decode_thermal_material_transfer_record(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<Option<ThermalMaterialTransferRecordSnapshot>, PersistenceError> {
    if decode_bool(dec)? {
        Ok(Some(ThermalMaterialTransferRecordSnapshot {
            retained_before: decode_thermal_energy(dec)?,
            retained_after: decode_thermal_energy(dec)?,
            signed_flux: dec.read_i64()?,
            rejected: decode_thermal_energy(dec)?,
        }))
    } else {
        Ok(None)
    }
}

fn decode_thermal_energy(dec: &mut LittleEndianDecoder<'_>) -> Result<i64, PersistenceError> {
    let value = dec.read_i64()?;
    ThermalEnergy::new(value)
        .map_err(|error| PersistenceError::codec(format!("invalid thermal energy: {error}")))?;
    Ok(value)
}

fn decode_thermal_energy_vec(
    dec: &mut LittleEndianDecoder<'_>,
    expected: usize,
    label: &str,
) -> Result<Vec<i64>, PersistenceError> {
    let count = read_count(dec, expected, label)?;
    if count != expected {
        return Err(PersistenceError::codec(format!(
            "{label} count does not match thermal field extent"
        )));
    }
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        values.push(decode_thermal_energy(dec)?);
    }
    Ok(values)
}

fn thermal_field_volume(extent: u8) -> Result<usize, PersistenceError> {
    if extent == 0 || extent > CHUNK_SIZE {
        return Err(PersistenceError::codec("thermal field extent is invalid"));
    }
    Ok(usize::from(extent).pow(3))
}

fn encode_i128(enc: &mut LittleEndianEncoder<'_>, value: i128) {
    enc.write_fixed(&value.to_le_bytes());
}

fn decode_i128(dec: &mut LittleEndianDecoder<'_>) -> Result<i128, PersistenceError> {
    Ok(i128::from_le_bytes(*dec.read_fixed::<16>()?))
}

pub(crate) fn encode_chart_chunk(enc: &mut LittleEndianEncoder<'_>, chunk: ChartChunkCoord) {
    enc.write_u64(chunk.chart.raw());
    enc.write_u32(chunk.chunk.x as u32);
    enc.write_u32(chunk.chunk.y as u32);
    enc.write_u32(chunk.chunk.z as u32);
}

fn encode_material_surface_id(enc: &mut LittleEndianEncoder<'_>, id: MaterialSurfaceId) {
    encode_chart_chunk(enc, id.chunk);
    enc.write_u16(id.cell_index);
}

pub(crate) fn decode_chart_chunk(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<ChartChunkCoord, PersistenceError> {
    Ok(ChartChunkCoord::new(
        SpatialChartId::new(dec.read_u64()?),
        ChunkCoord::new(
            dec.read_u32()? as i32,
            dec.read_u32()? as i32,
            dec.read_u32()? as i32,
        ),
    ))
}

fn decode_material_surface_id(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<MaterialSurfaceId, PersistenceError> {
    let id = MaterialSurfaceId::new(decode_chart_chunk(dec)?, dec.read_u16()?);
    if !id.has_valid_cell_ordinal() {
        return Err(PersistenceError::codec(
            "material surface cell ordinal is invalid",
        ));
    }
    Ok(id)
}

fn encode_world_coord(enc: &mut LittleEndianEncoder<'_>, coord: WorldCoord) {
    enc.write_i64(coord.x);
    enc.write_i64(coord.y);
    enc.write_i64(coord.z);
}

fn decode_world_coord(dec: &mut LittleEndianDecoder<'_>) -> Result<WorldCoord, PersistenceError> {
    Ok(WorldCoord::new(
        dec.read_i64()?,
        dec.read_i64()?,
        dec.read_i64()?,
    ))
}

fn encode_local_coord(enc: &mut LittleEndianEncoder<'_>, coord: LocalCoord) {
    enc.write_u8(coord.x);
    enc.write_u8(coord.y);
    enc.write_u8(coord.z);
}

fn decode_local_coord(dec: &mut LittleEndianDecoder<'_>) -> Result<LocalCoord, PersistenceError> {
    Ok(LocalCoord::new(
        dec.read_u8()?,
        dec.read_u8()?,
        dec.read_u8()?,
    ))
}

fn encode_trace_vec(enc: &mut LittleEndianEncoder<'_>, traces: &[TraceId]) {
    enc.write_u64(traces.len() as u64);
    for trace in traces {
        enc.write_u64(trace.raw());
    }
}

fn decode_trace_vec(
    dec: &mut LittleEndianDecoder<'_>,
    max: usize,
) -> Result<Vec<TraceId>, PersistenceError> {
    let count = read_count(dec, max, "trace vector")?;
    let mut traces = Vec::with_capacity(count);
    for _ in 0..count {
        traces.push(TraceId::new(dec.read_u64()?));
    }
    Ok(traces)
}

fn encode_option_trace(enc: &mut LittleEndianEncoder<'_>, trace: Option<TraceId>) {
    match trace {
        Some(trace) => {
            enc.write_u8(1);
            enc.write_u64(trace.raw());
        }
        None => enc.write_u8(0),
    }
}

fn decode_option_trace(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<Option<TraceId>, PersistenceError> {
    Ok(match dec.read_u8()? {
        0 => None,
        1 => Some(TraceId::new(dec.read_u64()?)),
        value => {
            return Err(PersistenceError::codec(format!(
                "invalid trace option {value}"
            )));
        }
    })
}

fn encode_option_time(enc: &mut LittleEndianEncoder<'_>, time: Option<SimulationTime>) {
    match time {
        Some(time) => {
            enc.write_u8(1);
            enc.write_u64(time.raw());
        }
        None => enc.write_u8(0),
    }
}

fn decode_option_time(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<Option<SimulationTime>, PersistenceError> {
    Ok(match dec.read_u8()? {
        0 => None,
        1 => Some(SimulationTime::new(dec.read_u64()?)),
        value => {
            return Err(PersistenceError::codec(format!(
                "invalid time option {value}"
            )));
        }
    })
}

pub(crate) fn encode_bool(enc: &mut LittleEndianEncoder<'_>, value: bool) {
    enc.write_u8(u8::from(value));
}

pub(crate) fn decode_bool(dec: &mut LittleEndianDecoder<'_>) -> Result<bool, PersistenceError> {
    Ok(match dec.read_u8()? {
        0 => false,
        1 => true,
        value => return Err(PersistenceError::codec(format!("invalid bool {value}"))),
    })
}

fn decode_phase(phase_id: u16) -> Result<Phase, PersistenceError> {
    Phase::ALL
        .iter()
        .find(|phase| phase.id().0 == phase_id as u8)
        .copied()
        .ok_or_else(|| PersistenceError::codec(format!("unknown phase id {phase_id}")))
}

pub(crate) fn read_count(
    dec: &mut LittleEndianDecoder<'_>,
    max: usize,
    label: &str,
) -> Result<usize, PersistenceError> {
    let count = usize_from_u64(dec.read_u64()?, label)?;
    if count > max {
        return Err(PersistenceError::codec(format!(
            "{label} count {count} exceeds {max}"
        )));
    }
    Ok(count)
}

fn usize_from_u64(value: u64, label: &str) -> Result<usize, PersistenceError> {
    usize::try_from(value)
        .map_err(|_| PersistenceError::codec(format!("{label} count exceeds usize")))
}

fn reject_unsorted_ids(ids: impl Iterator<Item = u64>) -> Result<(), PersistenceError> {
    let mut previous = None;
    for id in ids {
        if previous.is_some_and(|previous| previous >= id) {
            return Err(PersistenceError::codec("IDs must be strictly ordered"));
        }
        previous = Some(id);
    }
    Ok(())
}

fn reject_unsorted_chunks(
    chunks: impl Iterator<Item = ChartChunkCoord>,
) -> Result<(), PersistenceError> {
    let mut previous = None;
    for chunk in chunks {
        if previous.is_some_and(|previous| previous >= chunk) {
            return Err(PersistenceError::codec("chunks must be strictly ordered"));
        }
        previous = Some(chunk);
    }
    Ok(())
}

fn reject_unsorted_material_surfaces(
    ids: impl Iterator<Item = MaterialSurfaceId>,
) -> Result<(), PersistenceError> {
    let mut previous = None;
    for id in ids {
        if previous.is_some_and(|previous| previous >= id) {
            return Err(PersistenceError::codec(
                "material surfaces must be strictly ordered",
            ));
        }
        previous = Some(id);
    }
    Ok(())
}

pub(crate) fn require_empty(dec: &LittleEndianDecoder<'_>) -> Result<(), PersistenceError> {
    if dec.is_empty() {
        Ok(())
    } else {
        Err(PersistenceError::codec(
            "trailing authoritative section bytes",
        ))
    }
}

/// Assemble a `RuntimeSnapshotData` into the legacy single-file container.
///
/// That container (codec revision 1) embeds the complete causal trace section
/// `0x000A` and carries digest schema 8. Digest schema 9 has no such form: its
/// history digest folds the durable record stream, so a snapshot is the bounded
/// revision-2 envelope that [`crate::Runtime::export_bounded_envelope`] writes,
/// with a `HistoryAnchor` instead of the history. This function therefore
/// writes schema 8 and exists for legacy export and migration inputs.
pub fn assemble_envelope(data: &RuntimeSnapshotData) -> Result<SnapshotEnvelope, PersistenceError> {
    assemble_envelope_for_digest_schema(data, crate::LEGACY_DIGEST_SCHEMA_VERSION)
}

/// Assemble the legacy container under an explicit digest schema.
///
/// Only [`crate::LEGACY_DIGEST_SCHEMA_VERSION`] is accepted. A `0x000A`
/// container under schema 9 would put a complete history into a snapshot whose
/// identity no longer depends on one, so it is refused rather than written.
pub fn assemble_envelope_for_digest_schema(
    data: &RuntimeSnapshotData,
    digest_schema: crate::DigestSchemaVersion,
) -> Result<SnapshotEnvelope, PersistenceError> {
    if digest_schema != crate::LEGACY_DIGEST_SCHEMA_VERSION {
        return Err(PersistenceError::codec(
            "the legacy trace-section container carries digest schema 8 only",
        ));
    }
    let mut sections = std::collections::BTreeMap::new();

    sections.insert(
        u64::from(SECTION_RUNTIME_RECIPE),
        SectionPayload {
            section_major: RUNTIME_RECIPE_SECTION_MAJOR,
            section_minor: CURRENT_SECTION_MINOR,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_runtime_recipe_section(&data.recipe),
        },
    );
    sections.insert(
        u64::from(SECTION_SPATIAL_CHUNKS),
        SectionPayload {
            section_major: 1,
            section_minor: 0,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_spatial_section(&data.spatial),
        },
    );
    sections.insert(
        u64::from(SECTION_MANA_FIELDS),
        SectionPayload {
            section_major: MANA_SECTION_MAJOR,
            section_minor: 0,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_mana_section(&data.mana),
        },
    );
    sections.insert(
        u64::from(THERMAL_SECTION_ID),
        SectionPayload {
            section_major: THERMAL_SECTION_MAJOR,
            section_minor: CURRENT_SECTION_MINOR,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_thermal_section(&data.thermal),
        },
    );
    sections.insert(
        u64::from(HYDROLOGY_SECTION_ID),
        SectionPayload {
            section_major: HYDROLOGY_SECTION_MAJOR,
            section_minor: CURRENT_SECTION_MINOR,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_hydrology_section(&data.hydrology),
        },
    );
    sections.insert(
        u64::from(SECTION_RESOLUTION_FIELD),
        SectionPayload {
            section_major: 1,
            section_minor: 0,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_resolution_section(&data.resolution, &data.resolution_policy),
        },
    );
    sections.insert(
        u64::from(SECTION_PATTERN_HISTORY),
        SectionPayload {
            section_major: 1,
            section_minor: 0,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_pattern_history_section(&data.pattern_history),
        },
    );
    sections.insert(
        u64::from(SECTION_PHYSICAL_COUNTERS),
        SectionPayload {
            section_major: PHYSICAL_COUNTERS_SECTION_MAJOR,
            section_minor: CURRENT_SECTION_MINOR,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_physical_counters_section(&data.physical_counters),
        },
    );
    sections.insert(
        u64::from(MATERIAL_SURFACE_SECTION_ID),
        SectionPayload {
            section_major: MATERIAL_SURFACE_SECTION_MAJOR,
            section_minor: CURRENT_SECTION_MINOR,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_material_surface_section(&data.material_surfaces),
        },
    );
    sections.insert(
        u64::from(SECTION_ACTOR_OBJECTIVE),
        SectionPayload {
            section_major: 1,
            section_minor: 0,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_actor_objective_section(&data.actors_objective),
        },
    );
    sections.insert(
        u64::from(SECTION_ACTOR_SUBJECTIVE),
        SectionPayload {
            section_major: 1,
            section_minor: 0,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_actor_subjective_section(&data.actors_subjective),
        },
    );
    sections.insert(
        u64::from(SECTION_POPULATION_BOOTSTRAP),
        SectionPayload {
            section_major: POPULATION_BOOTSTRAP_SECTION_MAJOR,
            section_minor: CURRENT_SECTION_MINOR,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_population_section(&data.population, &data.bootstrap),
        },
    );
    sections.insert(
        u64::from(SECTION_CAUSAL_TRACES),
        SectionPayload {
            section_major: 1,
            section_minor: 0,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_trace_section(&data.traces),
        },
    );
    sections.insert(
        u64::from(SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS),
        SectionPayload {
            section_major: EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS_SECTION_MAJOR,
            section_minor: CURRENT_SECTION_MINOR,
            flags: 0,
            decoded_size_limit: 0,
            bytes: encode_experiment_recipe_mana_source_receipts_section(
                &data.experiment_recipe_mana_source_receipts,
            ),
        },
    );
    if let Some(ref manifest) = data.experiment_manifest {
        sections.insert(
            u64::from(SECTION_EXPERIMENT_MANIFEST),
            SectionPayload {
                section_major: 1,
                section_minor: 0,
                flags: 0,
                decoded_size_limit: 0,
                bytes: encode_experiment_manifest_section(manifest),
            },
        );
    }

    let (physical_digest, history_digest) = {
        let temp_state = RuntimeState::import_snapshot(data.clone())
            .map_err(|e| PersistenceError::codec(format!("digest computation failed: {e}")))?;
        let phys =
            temp_state.physical_state_digest_for_schema(data.recipe.completed_time, digest_schema);
        let hist = temp_state
            .history_digest_full_rescan_for_schema(digest_schema)
            .map_err(|e| PersistenceError::codec(format!("digest computation failed: {e}")))?;
        (phys.bytes(), hist.bytes())
    };

    let header = SnapshotHeader {
        format_major: FORMAT_MAJOR_V1,
        format_minor: FORMAT_MINOR_V1,
        codec_revision: 1,
        world_seed: data.recipe.seed,
        completed_time: data.recipe.completed_time.raw(),
        runtime_recipe_fingerprint: [0u8; 32],
        physical_digest_schema: digest_schema.raw(),
        physical_digest,
        history_digest_schema: digest_schema.raw(),
        history_digest,
        section_count: 0,
        section_directory_offset: 0,
        payload_integrity: [0u8; 32],
    };

    Ok(SnapshotEnvelope::new(header, sections))
}

/// Size-only envelope accounting used by the per-tick transaction.
///
/// This avoids the temp-import digest path and therefore the whole-history
/// reconstruction that `assemble_envelope` performs for header digests. The
/// trace section is bounded by the configured hot-cache budget, so scanning it
/// here is a bounded hot read rather than a whole-history scan.
pub(crate) fn envelope_encoded_size_from_data(data: &RuntimeSnapshotData) -> (u64, usize) {
    let section_sizes: [usize; 14] = [
        encode_runtime_recipe_section(&data.recipe).len(),
        encode_spatial_section(&data.spatial).len(),
        encode_mana_section(&data.mana).len(),
        encode_thermal_section(&data.thermal).len(),
        encode_hydrology_section(&data.hydrology).len(),
        encode_resolution_section(&data.resolution, &data.resolution_policy).len(),
        encode_pattern_history_section(&data.pattern_history).len(),
        encode_physical_counters_section(&data.physical_counters).len(),
        encode_material_surface_section(&data.material_surfaces).len(),
        encode_actor_objective_section(&data.actors_objective).len(),
        encode_actor_subjective_section(&data.actors_subjective).len(),
        encode_population_section(&data.population, &data.bootstrap).len(),
        encode_trace_section(&data.traces).len(),
        encode_experiment_recipe_mana_source_receipts_section(
            &data.experiment_recipe_mana_source_receipts,
        )
        .len(),
    ];
    let hydrology = section_sizes[4];
    let payload: u64 = section_sizes.iter().map(|&n| n as u64).sum();
    let directory = section_sizes.len() as u64 * SectionDirectoryEntry::SIZE as u64;
    let total = SnapshotHeader::SIZE as u64 + payload + directory;
    (total, hydrology)
}

/// Disassemble a `SnapshotEnvelope` into `RuntimeSnapshotData`.
pub fn disassemble_envelope(
    envelope: &SnapshotEnvelope,
) -> Result<RuntimeSnapshotData, PersistenceError> {
    for schema_id in envelope.sections.keys().copied() {
        if !is_known_section(schema_id) {
            return Err(PersistenceError::codec(format!(
                "unknown authoritative section {schema_id:#06x}"
            )));
        }
    }
    let legacy = crate::LEGACY_DIGEST_SCHEMA_VERSION.raw();
    let schemas = (
        envelope.header.physical_digest_schema,
        envelope.header.history_digest_schema,
    );
    if schemas != (legacy, legacy) {
        return Err(PersistenceError::codec(
            "the legacy trace-section container carries digest schema 8 only",
        ));
    }
    disassemble_envelope_with_traces(envelope, None)
}

pub(crate) fn disassemble_envelope_with_traces(
    envelope: &SnapshotEnvelope,
    supplied_traces: Option<CausalTraceSnapshot>,
) -> Result<RuntimeSnapshotData, PersistenceError> {
    let recipe = decode_runtime_recipe_section(
        required_section(
            envelope,
            SECTION_RUNTIME_RECIPE,
            RUNTIME_RECIPE_SECTION_MAJOR,
        )?
        .bytes
        .as_slice(),
    )?;
    let spatial = decode_spatial_section(
        envelope
            .sections
            .get(&u64::from(SECTION_SPATIAL_CHUNKS))
            .ok_or(PersistenceError::MissingRequiredSection {
                schema_id: u64::from(SECTION_SPATIAL_CHUNKS),
            })?
            .bytes
            .as_slice(),
    )?;
    let mana = decode_mana_section(
        required_section(envelope, SECTION_MANA_FIELDS, MANA_SECTION_MAJOR)?
            .bytes
            .as_slice(),
    )?;
    let thermal = decode_thermal_section(
        required_section(envelope, THERMAL_SECTION_ID, THERMAL_SECTION_MAJOR)?
            .bytes
            .as_slice(),
    )?;
    let hydrology = decode_hydrology_section(
        required_section(envelope, HYDROLOGY_SECTION_ID, HYDROLOGY_SECTION_MAJOR)?
            .bytes
            .as_slice(),
    )?;
    let (resolution, resolution_policy) = decode_resolution_section(
        envelope
            .sections
            .get(&u64::from(SECTION_RESOLUTION_FIELD))
            .ok_or(PersistenceError::MissingRequiredSection {
                schema_id: u64::from(SECTION_RESOLUTION_FIELD),
            })?
            .bytes
            .as_slice(),
    )?;
    let pattern_history = decode_pattern_history_section(
        envelope
            .sections
            .get(&u64::from(SECTION_PATTERN_HISTORY))
            .ok_or(PersistenceError::MissingRequiredSection {
                schema_id: u64::from(SECTION_PATTERN_HISTORY),
            })?
            .bytes
            .as_slice(),
    )?;
    let physical_counters = decode_physical_counters_section(
        required_section(
            envelope,
            SECTION_PHYSICAL_COUNTERS,
            PHYSICAL_COUNTERS_SECTION_MAJOR,
        )?
        .bytes
        .as_slice(),
    )?;
    let material_surfaces = decode_material_surface_section(
        required_section(
            envelope,
            MATERIAL_SURFACE_SECTION_ID,
            MATERIAL_SURFACE_SECTION_MAJOR,
        )?
        .bytes
        .as_slice(),
    )?;
    let actors_objective = decode_actor_objective_section(
        envelope
            .sections
            .get(&u64::from(SECTION_ACTOR_OBJECTIVE))
            .ok_or(PersistenceError::MissingRequiredSection {
                schema_id: u64::from(SECTION_ACTOR_OBJECTIVE),
            })?
            .bytes
            .as_slice(),
    )?;
    let actors_subjective = decode_actor_subjective_section(
        envelope
            .sections
            .get(&u64::from(SECTION_ACTOR_SUBJECTIVE))
            .ok_or(PersistenceError::MissingRequiredSection {
                schema_id: u64::from(SECTION_ACTOR_SUBJECTIVE),
            })?
            .bytes
            .as_slice(),
    )?;
    let (population, bootstrap) = decode_population_section(
        required_section(
            envelope,
            SECTION_POPULATION_BOOTSTRAP,
            POPULATION_BOOTSTRAP_SECTION_MAJOR,
        )?
        .bytes
        .as_slice(),
    )?;
    let traces = match supplied_traces {
        Some(traces) => traces,
        None => decode_trace_section(
            envelope
                .sections
                .get(&u64::from(SECTION_CAUSAL_TRACES))
                .ok_or(PersistenceError::MissingRequiredSection {
                    schema_id: u64::from(SECTION_CAUSAL_TRACES),
                })?
                .bytes
                .as_slice(),
        )?,
    };
    let experiment_recipe_mana_source_receipts =
        decode_experiment_recipe_mana_source_receipts_section(
            required_section(
                envelope,
                SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS,
                EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS_SECTION_MAJOR,
            )?
            .bytes
            .as_slice(),
        )?;
    let experiment_manifest = envelope
        .sections
        .get(&u64::from(SECTION_EXPERIMENT_MANIFEST))
        .map(|payload| decode_experiment_manifest_section(payload.bytes.as_slice()))
        .transpose()?;

    Ok(RuntimeSnapshotData {
        recipe,
        spatial,
        mana,
        thermal,
        hydrology,
        resolution,
        resolution_policy,
        pattern_history,
        physical_counters,
        material_surfaces,
        actors_objective,
        actors_subjective,
        population,
        bootstrap,
        traces,
        experiment_recipe_mana_source_receipts,
        experiment_manifest,
    })
}

fn is_known_section(schema_id: u64) -> bool {
    matches!(
        schema_id,
        id if id == u64::from(SECTION_RUNTIME_RECIPE)
            || id == u64::from(SECTION_SPATIAL_CHUNKS)
            || id == u64::from(SECTION_MANA_FIELDS)
            || id == u64::from(SECTION_RESOLUTION_FIELD)
            || id == u64::from(SECTION_PATTERN_HISTORY)
            || id == u64::from(SECTION_PHYSICAL_COUNTERS)
            || id == u64::from(SECTION_ACTOR_OBJECTIVE)
            || id == u64::from(SECTION_ACTOR_SUBJECTIVE)
            || id == u64::from(SECTION_POPULATION_BOOTSTRAP)
            || id == u64::from(SECTION_CAUSAL_TRACES)
            || id == u64::from(SECTION_EXPERIMENT_MANIFEST)
            || id == u64::from(MATERIAL_SURFACE_SECTION_ID)
            || id == u64::from(SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS)
            || id == u64::from(THERMAL_SECTION_ID)
            || id == u64::from(HYDROLOGY_SECTION_ID)
    )
}

fn required_section(
    envelope: &SnapshotEnvelope,
    schema_id: u16,
    required_major: u16,
) -> Result<&SectionPayload, PersistenceError> {
    let payload = envelope.sections.get(&u64::from(schema_id)).ok_or(
        PersistenceError::MissingRequiredSection {
            schema_id: u64::from(schema_id),
        },
    )?;
    if payload.section_major != required_major || payload.section_minor != CURRENT_SECTION_MINOR {
        return Err(PersistenceError::codec(format!(
            "unsupported authoritative section {schema_id:#06x} version {}.{}",
            payload.section_major, payload.section_minor
        )));
    }
    Ok(payload)
}

// ---------------------------------------------------------------------------
// Hydrology section `0x000F`, major 1
// ---------------------------------------------------------------------------

/// Encode the complete hydrology state.
///
/// Written even when the domain is disabled: the leading flag is the whole
/// payload in that case, because "this world has no water" and "this snapshot
/// predates hydrology" are different claims and a reader has to be able to tell
/// them apart.
pub fn encode_hydrology_section(state: &HydrologyRuntimeState) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut buf);
    encode_bool(&mut enc, state.enabled);
    if !state.enabled {
        return buf;
    }

    encode_hydrology_head(&mut enc, state, state.next_node_id, &mut |trace| {
        trace.raw()
    });

    enc.write_u64(state.fields.fields().len() as u64);
    for (chunk, field) in state.fields.fields() {
        encode_chart_chunk(&mut enc, *chunk);
        for cell in field.cells() {
            let storage = cell.storage();
            enc.write_u64(storage.surface.get());
            enc.write_u64(storage.soil.get());
            enc.write_u64(storage.groundwater.get());
            enc.write_u64(cell.surface_last_change().raw());
            enc.write_u64(cell.soil_last_change().raw());
            enc.write_u64(cell.groundwater_last_change().raw());
            enc.write_fixed(&cell.forcing_input_fingerprint().bytes());
            enc.write_u64(cell.forcing_last_change().raw());
            let before = cell.last_change_before();
            enc.write_u64(before.surface.get());
            enc.write_u64(before.soil.get());
            enc.write_u64(before.groundwater.get());
        }
        for ground in field.substrate() {
            encode_hydrology_substrate(&mut enc, ground);
        }
    }

    enc.write_u64(state.conveyance.len() as u64);
    for edge in state.conveyance.edges() {
        let key = edge.key();
        encode_hydrology_cell(&mut enc, key.low());
        encode_hydrology_cell(&mut enc, key.high());
        encode_hydrology_cell(&mut enc, edge.outlet());
        enc.write_u64(edge.storage().get());
        enc.write_u64(edge.capacity().get());
        encode_hydraulic_fraction(&mut enc, edge.release());
        enc.write_u64(edge.inlet_capacity_per_tick().get());
        enc.write_u64(edge.last_change().raw());
        enc.write_u64(edge.last_change_before().get());
    }

    encode_hydrology_boundaries(&mut enc, &state.boundaries);

    encode_hydrology_forcing(&mut enc, &state.forcing, &mut |trace| trace.raw());

    encode_hydrology_registry(&mut enc, &state.registry);

    // Retained typed batches, in the tick order eviction follows.
    enc.write_u64(state.retained_batches.len() as u64);
    for trace in &state.retained_batches {
        enc.write_u64(trace.raw());
        let receipts = state.receipts.get(trace).map_or(&[][..], Vec::as_slice);
        enc.write_u64(receipts.len() as u64);
        for receipt in receipts {
            encode_hydrology_receipt(&mut enc, receipt);
        }
        match state.conservation_receipts.get(trace) {
            None => encode_bool(&mut enc, false),
            Some(receipt) => {
                encode_bool(&mut enc, true);
                encode_hydrology_conservation(&mut enc, receipt);
            }
        }
    }
    buf
}

/// The policy, sequence numbers, metrics, resolution levels and active region.
pub(crate) fn encode_hydrology_head(
    enc: &mut LittleEndianEncoder<'_>,
    state: &HydrologyRuntimeState,
    next_node_id: u64,
    reference: &mut dyn FnMut(TraceId) -> u64,
) {
    enc.write_u16(state.resolution_policy.schema_version);
    encode_bool(enc, state.resolution_policy.enabled);
    enc.write_u8(state.resolution_policy.max_level);
    enc.write_u64(next_node_id);
    enc.write_u64(state.fields.batch_sequence());
    enc.write_u64(reference(state.fields.conservation_last_change()));

    enc.write_u64(state.metrics.len() as u64);
    for (chart, metric) in state.metrics.entries() {
        enc.write_u64(chart.raw());
        enc.write_u16(metric.schema_version());
        enc.write_u64(metric.cell_area_mm2().get());
        enc.write_u64(metric.orthogonal_edge_length_mm().get());
        enc.write_u64(metric.timestep_millis().get());
    }

    enc.write_u64(state.resolution.len() as u64);
    for (chunk, entry) in &state.resolution {
        encode_chart_chunk(enc, *chunk);
        enc.write_u8(entry.level());
        enc.write_u64(reference(entry.last_change()));
    }

    enc.write_u64(state.active.resident_chunks().len() as u64);
    for chunk in state.active.resident_chunks() {
        encode_chart_chunk(enc, *chunk);
    }
    enc.write_u64(state.active.active_chunks().len() as u64);
    for chunk in state.active.active_chunks() {
        encode_chart_chunk(enc, *chunk);
    }
}

pub(crate) fn encode_hydrology_substrate(
    enc: &mut LittleEndianEncoder<'_>,
    ground: &causafera_geography::HydraulicSubstrateCell,
) {
    enc.write_u64(ground.surface_capacity().get());
    enc.write_u64(ground.soil_capacity().get());
    enc.write_u64(ground.groundwater_capacity().get());
    enc.write_u64(ground.infiltration_limit_per_tick().get());
    encode_hydraulic_fraction(enc, ground.percolation_fraction());
    encode_hydraulic_fraction(enc, ground.specific_yield());
    enc.write_i64(ground.aquifer_base_elevation_mm());
    enc.write_u64(ground.baseflow_threshold().get());
    encode_hydraulic_fraction(enc, ground.baseflow_fraction());
    enc.write_u64(ground.surface_conductance_mm2_per_tick());
    enc.write_u64(ground.groundwater_conductance_mm2_per_tick());
}

pub(crate) fn encode_hydrology_boundaries(
    enc: &mut LittleEndianEncoder<'_>,
    boundaries: &causafera_geography::HydrologyBoundaryMap,
) {
    enc.write_u64(boundaries.len() as u64);
    for (face, condition) in boundaries.records() {
        encode_hydrology_cell(enc, face.cell());
        enc.write_u8(face.direction().code());
        encode_hydrology_boundary(enc, *condition);
    }
}

pub(crate) fn encode_hydrology_forcing(
    enc: &mut LittleEndianEncoder<'_>,
    records: &[causafera_geography::HydrologyForcingRecord],
    reference: &mut dyn FnMut(TraceId) -> u64,
) {
    enc.write_u64(records.len() as u64);
    for record in records {
        enc.write_u64(record.forcing_id());
        enc.write_u64(record.scheduled_tick());
        enc.write_u64(record.precipitation_volume().get());
        enc.write_u64(record.potential_et_volume().get());
        enc.write_u64(record.external_inflow_volume().get());
        enc.write_u64(reference(record.origin_trace()));
        enc.write_u64(record.producer_policy_schema());
        match record.applied_at() {
            None => encode_bool(enc, false),
            Some(tick) => {
                encode_bool(enc, true);
                enc.write_u64(tick);
            }
        }
        enc.write_u64(record.targets().len() as u64);
        for member in record.targets() {
            encode_hydrology_cell(enc, member.cell);
            enc.write_u64(member.weight.get());
        }
    }
}

pub(crate) fn encode_hydrology_registry(
    enc: &mut LittleEndianEncoder<'_>,
    registry: &crate::HydrologyObjectRegistry,
) {
    let written: Result<(), std::convert::Infallible> =
        hydrology_registry_pieces(registry, &mut |piece| {
            piece(enc);
            Ok(())
        });
    let Ok(()) = written;
}

/// One part of an encoding, handed to whoever holds the buffer.
pub(crate) type Piece<'a> = dyn Fn(&mut LittleEndianEncoder<'_>) + 'a;

/// The registry's encoding, one length or entry at a time.
pub(crate) fn hydrology_registry_pieces<E>(
    registry: &crate::HydrologyObjectRegistry,
    take: &mut dyn FnMut(&Piece<'_>) -> Result<(), E>,
) -> Result<(), E> {
    // The registry's four tables. Persisted rather than re-derived, because import
    // has to validate them as bijections against the state they address; deriving
    // them would make that check compare a table with itself.
    take(&|enc| enc.write_u64(registry.cells().len() as u64))?;
    for (cell, ordinal) in registry.cells() {
        take(&|enc| {
            encode_hydrology_cell(enc, *cell);
            enc.write_u64(*ordinal);
        })?;
    }
    take(&|enc| enc.write_u64(registry.edges().len() as u64))?;
    for (edge, ordinal) in registry.edges() {
        take(&|enc| {
            encode_hydrology_cell(enc, edge.low());
            encode_hydrology_cell(enc, edge.high());
            enc.write_u64(*ordinal);
        })?;
    }
    take(&|enc| enc.write_u64(registry.forcing().len() as u64))?;
    for ((scheduled_tick, forcing_id), ordinal) in registry.forcing() {
        take(&|enc| {
            enc.write_u64(*scheduled_tick);
            enc.write_u64(*forcing_id);
            enc.write_u64(*ordinal);
        })?;
    }
    take(&|enc| enc.write_u64(registry.resolution().len() as u64))?;
    for (chunk, ordinal) in registry.resolution() {
        take(&|enc| {
            encode_chart_chunk(enc, *chunk);
            enc.write_u64(*ordinal);
        })?;
    }
    Ok(())
}

pub(crate) fn encode_hydraulic_fraction(
    enc: &mut LittleEndianEncoder<'_>,
    fraction: HydraulicFraction,
) {
    enc.write_u32(fraction.numerator());
    enc.write_u32(fraction.denominator().get());
}

fn encode_hydrology_receipt(enc: &mut LittleEndianEncoder<'_>, receipt: &HydrologyTransferReceipt) {
    enc.write_u64(receipt.batch_sequence());
    enc.write_u64(receipt.tick());
    enc.write_u32(receipt.process_kind());
    encode_carrier(enc, receipt.source());
    enc.write_u8(receipt.source_bucket().tag());
    encode_carrier(enc, receipt.target());
    enc.write_u8(receipt.target_bucket().tag());
    enc.write_u64(receipt.requested().get());
    enc.write_u64(receipt.accepted().get());
    enc.write_u64(receipt.source_before().get());
    enc.write_u64(receipt.source_after().get());
    enc.write_u64(receipt.target_before().get());
    enc.write_u64(receipt.target_after().get());
    enc.write_u64(receipt.causal_parents().len() as u64);
    for parent in receipt.causal_parents() {
        enc.write_u64(parent.raw());
    }
    match receipt.forcing_origin() {
        None => encode_bool(enc, false),
        Some(origin) => {
            encode_bool(enc, true);
            enc.write_u64(origin.raw());
        }
    }
    // The two proposal keys are batch-local names, not traces. They are persisted
    // so an evicted batch's receipts can still be matched to the events that
    // carried them while those events remain in the store.
    for key in [receipt.transfer_event(), receipt.storage_event()] {
        match key {
            None => encode_bool(enc, false),
            Some(key) => {
                encode_bool(enc, true);
                enc.write_u64(key.bytes().len() as u64);
                enc.write_bytes(key.bytes());
            }
        }
    }
}

pub(crate) fn encode_legacy_hydrology_receipt(receipt: &HydrologyTransferReceipt) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode_hydrology_receipt(&mut LittleEndianEncoder::new(&mut bytes), receipt);
    bytes
}

pub(crate) fn encode_legacy_hydrology_conservation(
    receipt: &causafera_domains::HydrologyConservationReceipt,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode_hydrology_conservation(&mut LittleEndianEncoder::new(&mut bytes), receipt);
    bytes
}

pub(crate) fn encode_legacy_hydrology_forcing(
    record: &causafera_geography::HydrologyForcingRecord,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = LittleEndianEncoder::new(&mut bytes);
    enc.write_u64(record.forcing_id());
    enc.write_u64(record.scheduled_tick());
    enc.write_u64(record.precipitation_volume().get());
    enc.write_u64(record.potential_et_volume().get());
    enc.write_u64(record.external_inflow_volume().get());
    enc.write_u64(record.origin_trace().raw());
    enc.write_u64(record.producer_policy_schema());
    match record.applied_at() {
        None => encode_bool(&mut enc, false),
        Some(tick) => {
            encode_bool(&mut enc, true);
            enc.write_u64(tick);
        }
    }
    enc.write_u64(record.targets().len() as u64);
    for member in record.targets() {
        encode_hydrology_cell(&mut enc, member.cell);
        enc.write_u64(member.weight.get());
    }
    bytes
}

fn encode_carrier(enc: &mut LittleEndianEncoder<'_>, carrier: HydrologyCarrierKey) {
    let bytes = carrier.encode();
    enc.write_u64(bytes.len() as u64);
    enc.write_bytes(&bytes);
}

fn encode_hydrology_conservation(
    enc: &mut LittleEndianEncoder<'_>,
    receipt: &HydrologyConservationReceipt,
) {
    enc.write_u64(receipt.tick());
    enc.write_u64(receipt.batch_sequence());
    for term in [
        receipt.surface_before(),
        receipt.soil_before(),
        receipt.groundwater_before(),
        receipt.conveyance_before(),
        receipt.surface_after(),
        receipt.soil_after(),
        receipt.groundwater_after(),
        receipt.conveyance_after(),
        receipt.accepted_precipitation(),
        receipt.accepted_external_inflow(),
        receipt.accepted_evapotranspiration(),
        receipt.boundary_exports(),
    ] {
        enc.write_bytes(&term.to_le_bytes());
    }
}

/// Decode the complete hydrology state through its validating constructors.
///
/// Every collection is rebuilt with the same constructor a live runtime uses, so a
/// forged section cannot install a state the engine could not have produced: an
/// unsorted forcing member list, an edge joining non-adjacent cells, a cell holding
/// more than its capacity, or a duplicate boundary face all fail here rather than
/// on the first tick that trips over them.
pub fn decode_hydrology_section(bytes: &[u8]) -> Result<HydrologyRuntimeState, PersistenceError> {
    use causafera_geography::{
        HydrologyCellState, HydrologyCellStorage, HydrologyConveyanceEdge,
        HydrologyConveyanceGraph, HydrologyEdgeKey, HydrologyField, HydrologyFieldSet,
        MAX_HYDROLOGY_CHUNKS, MAX_HYDROLOGY_EDGES, MAX_HYDROLOGY_STORED_RECEIPT_BATCHES,
        SURFACE_CELL_COUNT,
    };
    let mut dec = LittleEndianDecoder::new(bytes);
    let mut state = HydrologyRuntimeState::disabled();
    if !decode_bool(&mut dec)? {
        require_empty(&dec)?;
        return Ok(state);
    }

    let HydrologyHead {
        resolution_policy,
        next_node_id,
        batch_sequence,
        conservation_last_change,
        metrics,
        resolution,
        active,
    } = decode_hydrology_head(&mut dec, &mut |raw| Ok(TraceId::new(raw)))?;

    let field_count = read_count(&mut dec, MAX_HYDROLOGY_CHUNKS, "hydrology field")?;
    let mut fields = Vec::with_capacity(field_count);
    for _ in 0..field_count {
        let chunk = decode_chart_chunk(&mut dec)?;
        let mut cells = Vec::with_capacity(SURFACE_CELL_COUNT);
        for _ in 0..SURFACE_CELL_COUNT {
            let storage = HydrologyCellStorage::new(
                WaterVolume::new(dec.read_u64()?),
                WaterVolume::new(dec.read_u64()?),
                WaterVolume::new(dec.read_u64()?),
            );
            let surface = TraceId::new(dec.read_u64()?);
            let soil = TraceId::new(dec.read_u64()?);
            let groundwater = TraceId::new(dec.read_u64()?);
            let fingerprint = StateFingerprint::new(*dec.read_fixed::<32>()?);
            let forcing = TraceId::new(dec.read_u64()?);
            let before = HydrologyCellStorage::new(
                WaterVolume::new(dec.read_u64()?),
                WaterVolume::new(dec.read_u64()?),
                WaterVolume::new(dec.read_u64()?),
            );
            cells.push(HydrologyCellState::from_parts(
                storage,
                surface,
                soil,
                groundwater,
                fingerprint,
                forcing,
                before,
            ));
        }
        let mut substrate = Vec::with_capacity(SURFACE_CELL_COUNT);
        for _ in 0..SURFACE_CELL_COUNT {
            substrate.push(decode_hydrology_substrate(&mut dec)?);
        }
        fields.push(HydrologyField::from_parts(chunk, cells, substrate).map_err(hydrology_codec)?);
    }
    let fields =
        HydrologyFieldSet::from_parts(fields, &metrics, batch_sequence, conservation_last_change)
            .map_err(hydrology_codec)?;

    let edge_count = read_count(&mut dec, MAX_HYDROLOGY_EDGES, "hydrology conveyance edge")?;
    let mut edges = Vec::with_capacity(edge_count);
    for _ in 0..edge_count {
        let low = decode_hydrology_cell(&mut dec)?;
        let high = decode_hydrology_cell(&mut dec)?;
        let outlet = decode_hydrology_cell(&mut dec)?;
        let key = HydrologyEdgeKey::new(low, high).map_err(hydrology_codec)?;
        // Canonical order is the identity, so accepting a reversed pair would give
        // one face two names.
        if key.low() != low || key.high() != high {
            return Err(PersistenceError::codec(
                "hydrology conveyance edge endpoints are not in canonical order",
            ));
        }
        edges.push(
            HydrologyConveyanceEdge::new(
                key,
                outlet,
                WaterVolume::new(dec.read_u64()?),
                WaterVolume::new(dec.read_u64()?),
                decode_hydraulic_fraction(&mut dec)?,
                WaterVolume::new(dec.read_u64()?),
                TraceId::new(dec.read_u64()?),
                WaterVolume::new(dec.read_u64()?),
            )
            .map_err(hydrology_codec)?,
        );
    }
    let conveyance = HydrologyConveyanceGraph::new(edges).map_err(hydrology_codec)?;

    let boundaries = decode_hydrology_boundaries(&mut dec)?;

    let forcing = decode_hydrology_forcing(&mut dec, &mut |raw| Ok(TraceId::new(raw)))?;

    let registry = decode_hydrology_registry(&mut dec)?;

    let batch_count = read_count(
        &mut dec,
        MAX_HYDROLOGY_STORED_RECEIPT_BATCHES,
        "hydrology retained batch",
    )?;
    let mut retained_batches = Vec::with_capacity(batch_count);
    let mut receipts = BTreeMap::new();
    let mut conservation_receipts = BTreeMap::new();
    // Retention bounds the retained receipts across every batch, not one batch
    // at a time, so the per-batch cap alone would let eight batches allocate
    // eight times what a live session is ever allowed to hold.
    let mut retained_receipts = 0_usize;
    for _ in 0..batch_count {
        let trace = TraceId::new(dec.read_u64()?);
        let receipt_count = read_count(
            &mut dec,
            causafera_geography::MAX_HYDROLOGY_PERSISTED_TRANSFER_RECEIPTS,
            "hydrology transfer receipt",
        )?;
        retained_receipts = retained_receipts.saturating_add(receipt_count);
        if retained_receipts > causafera_geography::MAX_HYDROLOGY_PERSISTED_TRANSFER_RECEIPTS {
            return Err(PersistenceError::codec(format!(
                "hydrology retained receipt count {retained_receipts} exceeds {}",
                causafera_geography::MAX_HYDROLOGY_PERSISTED_TRANSFER_RECEIPTS
            )));
        }
        let mut batch = Vec::with_capacity(receipt_count);
        for _ in 0..receipt_count {
            batch.push(decode_hydrology_receipt(&mut dec)?);
        }
        if decode_bool(&mut dec)? {
            conservation_receipts.insert(trace, decode_hydrology_conservation(&mut dec)?);
        }
        if receipts.insert(trace, batch).is_some() {
            return Err(PersistenceError::codec(
                "duplicate hydrology retained batch",
            ));
        }
        retained_batches.push(trace);
    }
    require_empty(&dec)?;

    state.enabled = true;
    state.fields = fields;
    state.conveyance = conveyance;
    state.boundaries = boundaries;
    state.metrics = metrics;
    state.active = active;
    state.resolution = resolution;
    state.resolution_policy = resolution_policy;
    state.forcing = forcing;
    state.registry = Arc::new(registry);
    state.next_node_id = next_node_id;
    state.receipts = receipts;
    state.conservation_receipts = conservation_receipts;
    state.retained_batches = retained_batches;
    Ok(state)
}

/// Everything in the hydrology section before its fields.
pub(crate) struct HydrologyHead {
    pub resolution_policy: HydrologyResolutionPolicy,
    pub next_node_id: u64,
    pub batch_sequence: u64,
    pub conservation_last_change: TraceId,
    pub metrics: causafera_geography::HydrologyGridMetrics,
    pub resolution: BTreeMap<ChartChunkCoord, causafera_geography::HydrologyResolutionState>,
    pub active: causafera_geography::HydrologyActiveRegion,
}

pub(crate) fn decode_hydrology_head(
    dec: &mut LittleEndianDecoder<'_>,
    reference: &mut dyn FnMut(u64) -> Result<TraceId, PersistenceError>,
) -> Result<HydrologyHead, PersistenceError> {
    use causafera_geography::{
        HydrologyActiveRegion, HydrologyGridMetrics, HydrologyResolutionState, MAX_HYDROLOGY_CHUNKS,
    };

    let policy_schema = dec.read_u16()?;
    if policy_schema != HydrologyResolutionPolicy::SCHEMA_VERSION {
        return Err(PersistenceError::codec(format!(
            "unsupported hydrology resolution policy schema {policy_schema}"
        )));
    }
    let resolution_policy = HydrologyResolutionPolicy {
        schema_version: policy_schema,
        enabled: decode_bool(dec)?,
        max_level: dec.read_u8()?,
    };
    let next_node_id = dec.read_u64()?;
    let batch_sequence = dec.read_u64()?;
    let conservation_last_change = reference(dec.read_u64()?)?;

    let metric_count = read_count(dec, MAX_HYDROLOGY_CHARTS, "hydrology grid metric")?;
    let mut metric_entries = Vec::with_capacity(metric_count);
    for _ in 0..metric_count {
        let chart = SpatialChartId::new(dec.read_u64()?);
        let schema_version = dec.read_u16()?;
        metric_entries.push((
            chart,
            HydrologyGridMetric::from_parts(
                schema_version,
                dec.read_u64()?,
                dec.read_u64()?,
                dec.read_u64()?,
            )
            .map_err(hydrology_codec)?,
        ));
    }
    let metrics = HydrologyGridMetrics::new(metric_entries).map_err(hydrology_codec)?;

    let resolution_count = read_count(dec, MAX_HYDROLOGY_CHUNKS, "hydrology resolution entry")?;
    let mut resolution = BTreeMap::new();
    for _ in 0..resolution_count {
        let chunk = decode_chart_chunk(dec)?;
        let level = dec.read_u8()?;
        let entry = HydrologyResolutionState::new(level, reference(dec.read_u64()?)?)
            .map_err(hydrology_codec)?;
        if resolution.insert(chunk, entry).is_some() {
            return Err(PersistenceError::codec(
                "duplicate hydrology resolution entry",
            ));
        }
    }

    let resident = decode_chunk_set(dec, "hydrology resident chunk")?;
    let active = decode_chunk_set(dec, "hydrology active chunk")?;
    let active = HydrologyActiveRegion::new(active, resident).map_err(hydrology_codec)?;
    Ok(HydrologyHead {
        resolution_policy,
        next_node_id,
        batch_sequence,
        conservation_last_change,
        metrics,
        resolution,
        active,
    })
}

pub(crate) fn decode_hydrology_substrate(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_geography::HydraulicSubstrateCell, PersistenceError> {
    use causafera_geography::{HydraulicSubstrateCell, HydraulicSubstrateParts};

    HydraulicSubstrateCell::new(HydraulicSubstrateParts {
        surface_capacity: WaterVolume::new(dec.read_u64()?),
        soil_capacity: WaterVolume::new(dec.read_u64()?),
        groundwater_capacity: WaterVolume::new(dec.read_u64()?),
        infiltration_limit_per_tick: WaterVolume::new(dec.read_u64()?),
        percolation_fraction: decode_hydraulic_fraction(dec)?,
        specific_yield: decode_hydraulic_fraction(dec)?,
        aquifer_base_elevation_mm: dec.read_i64()?,
        baseflow_threshold: WaterVolume::new(dec.read_u64()?),
        baseflow_fraction: decode_hydraulic_fraction(dec)?,
        surface_conductance_mm2_per_tick: dec.read_u64()?,
        groundwater_conductance_mm2_per_tick: dec.read_u64()?,
    })
    .map_err(hydrology_codec)
}

pub(crate) fn decode_hydrology_boundaries(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<causafera_geography::HydrologyBoundaryMap, PersistenceError> {
    use causafera_geography::{
        HydrologyBoundaryMap, HydrologyExteriorFaceKey, MAX_HYDROLOGY_BOUNDARY_RECORDS,
    };

    let boundary_count = read_count(
        dec,
        MAX_HYDROLOGY_BOUNDARY_RECORDS,
        "hydrology boundary record",
    )?;
    let mut boundary_records = Vec::with_capacity(boundary_count);
    for _ in 0..boundary_count {
        let cell = decode_hydrology_cell(dec)?;
        let direction = FaceDirection::from_code(dec.read_u8()?).map_err(hydrology_codec)?;
        boundary_records.push((
            HydrologyExteriorFaceKey::new(cell, direction),
            decode_hydrology_boundary(dec)?,
        ));
    }
    let boundaries = HydrologyBoundaryMap::new(boundary_records).map_err(hydrology_codec)?;
    Ok(boundaries)
}

pub(crate) fn decode_hydrology_forcing(
    dec: &mut LittleEndianDecoder<'_>,
    reference: &mut dyn FnMut(u64) -> Result<TraceId, PersistenceError>,
) -> Result<Vec<causafera_geography::HydrologyForcingRecord>, PersistenceError> {
    use causafera_geography::{
        HydrologyForcingMember, HydrologyForcingParts, HydrologyForcingRecord,
    };

    let forcing_count = read_count(dec, MAX_HYDROLOGY_FORCING_RECORDS, "hydrology forcing")?;
    let mut forcing = Vec::with_capacity(forcing_count);
    // The per-record target cap composes with an aggregate one, and only the
    // aggregate bounds what this loop may allocate: 8_192 records of 4_096
    // targets each satisfies the per-record cap 8_192 times over and still asks
    // for thirty-three million members.
    let mut forcing_members = 0_usize;
    for _ in 0..forcing_count {
        let forcing_id = dec.read_u64()?;
        let scheduled_tick = dec.read_u64()?;
        let precipitation_volume = WaterVolume::new(dec.read_u64()?);
        let potential_et_volume = WaterVolume::new(dec.read_u64()?);
        let external_inflow_volume = WaterVolume::new(dec.read_u64()?);
        let origin_trace = reference(dec.read_u64()?)?;
        let producer_policy_schema = dec.read_u64()?;
        let applied_at = if decode_bool(dec)? {
            Some(dec.read_u64()?)
        } else {
            None
        };
        let target_count = read_count(
            dec,
            MAX_HYDROLOGY_TARGETS_PER_FORCING,
            "hydrology forcing target",
        )?;
        forcing_members = forcing_members.saturating_add(target_count);
        if forcing_members > causafera_geography::MAX_HYDROLOGY_TOTAL_FORCING_MEMBERS {
            return Err(PersistenceError::codec(format!(
                "hydrology forcing member count {forcing_members} exceeds {}",
                causafera_geography::MAX_HYDROLOGY_TOTAL_FORCING_MEMBERS
            )));
        }
        let mut targets = Vec::with_capacity(target_count);
        for _ in 0..target_count {
            let cell = decode_hydrology_cell(dec)?;
            let weight = NonZeroU64::new(dec.read_u64()?).ok_or_else(|| {
                PersistenceError::codec("a hydrology forcing weight must be positive")
            })?;
            targets.push(HydrologyForcingMember::new(cell, weight));
        }
        forcing.push(
            HydrologyForcingRecord::new(HydrologyForcingParts {
                forcing_id,
                scheduled_tick,
                targets,
                precipitation_volume,
                potential_et_volume,
                external_inflow_volume,
                origin_trace,
                producer_policy_schema,
                applied_at,
            })
            .map_err(hydrology_codec)?,
        );
    }
    Ok(forcing)
}

pub(crate) fn hydrology_codec(error: causafera_geography::HydrologyStateError) -> PersistenceError {
    PersistenceError::codec(format!("invalid hydrology state: {error}"))
}

fn decode_chunk_set(
    dec: &mut LittleEndianDecoder<'_>,
    what: &str,
) -> Result<std::collections::BTreeSet<ChartChunkCoord>, PersistenceError> {
    let count = read_count(dec, causafera_geography::MAX_HYDROLOGY_CHUNKS, what)?;
    let mut chunks = std::collections::BTreeSet::new();
    for _ in 0..count {
        if !chunks.insert(decode_chart_chunk(dec)?) {
            return Err(PersistenceError::codec(format!("duplicate {what}")));
        }
    }
    Ok(chunks)
}

pub(crate) fn decode_hydraulic_fraction(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydraulicFraction, PersistenceError> {
    let numerator = dec.read_u32()?;
    let denominator = dec.read_u32()?;
    HydraulicFraction::from_parts(numerator, denominator).map_err(hydrology_codec)
}

pub(crate) fn decode_hydrology_registry(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<crate::HydrologyObjectRegistry, PersistenceError> {
    use causafera_geography::{HydrologyEdgeKey, MAX_HYDROLOGY_CELLS, MAX_HYDROLOGY_EDGES};

    let cell_count = read_count(dec, MAX_HYDROLOGY_CELLS, "hydrology cell ordinal")?;
    let mut cells = Vec::with_capacity(cell_count);
    for _ in 0..cell_count {
        cells.push((decode_hydrology_cell(dec)?, dec.read_u64()?));
    }
    let edge_count = read_count(dec, MAX_HYDROLOGY_EDGES, "hydrology edge ordinal")?;
    let mut edges = Vec::with_capacity(edge_count);
    for _ in 0..edge_count {
        let low = decode_hydrology_cell(dec)?;
        let high = decode_hydrology_cell(dec)?;
        edges.push((
            HydrologyEdgeKey::new(low, high).map_err(hydrology_codec)?,
            dec.read_u64()?,
        ));
    }
    let forcing_count = read_count(
        dec,
        MAX_HYDROLOGY_FORCING_RECORDS,
        "hydrology forcing ordinal",
    )?;
    let mut forcing = Vec::with_capacity(forcing_count);
    for _ in 0..forcing_count {
        forcing.push(((dec.read_u64()?, dec.read_u64()?), dec.read_u64()?));
    }
    let resolution_count = read_count(
        dec,
        causafera_geography::MAX_HYDROLOGY_CHUNKS,
        "hydrology resolution ordinal",
    )?;
    let mut resolution = Vec::with_capacity(resolution_count);
    for _ in 0..resolution_count {
        resolution.push((decode_chart_chunk(dec)?, dec.read_u64()?));
    }
    crate::HydrologyObjectRegistry::from_tables(cells, edges, forcing, resolution)
        .map_err(|error| PersistenceError::codec(format!("invalid hydrology registry: {error}")))
}

fn decode_hydrology_receipt(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyTransferReceipt, PersistenceError> {
    use causafera_domains::HydrologyTransferParts;

    let batch_sequence = dec.read_u64()?;
    let tick = dec.read_u64()?;
    let process_kind = dec.read_u32()?;
    let source = decode_carrier(dec)?;
    let source_bucket = bucket_from_tag(dec.read_u8()?)?;
    let target = decode_carrier(dec)?;
    let target_bucket = bucket_from_tag(dec.read_u8()?)?;
    let requested = WaterVolume::new(dec.read_u64()?);
    let accepted = WaterVolume::new(dec.read_u64()?);
    let source_before = WaterVolume::new(dec.read_u64()?);
    let source_after = WaterVolume::new(dec.read_u64()?);
    let target_before = WaterVolume::new(dec.read_u64()?);
    let target_after = WaterVolume::new(dec.read_u64()?);
    let parent_count = read_count(dec, MAX_HYDROLOGY_CAUSES, "hydrology receipt parent")?;
    let mut causal_parents = Vec::with_capacity(parent_count);
    for _ in 0..parent_count {
        causal_parents.push(TraceId::new(dec.read_u64()?));
    }
    let forcing_origin = if decode_bool(dec)? {
        Some(TraceId::new(dec.read_u64()?))
    } else {
        None
    };
    let transfer_event = decode_proposal_key(dec)?;
    let storage_event = decode_proposal_key(dec)?;
    HydrologyTransferReceipt::new(HydrologyTransferParts {
        batch_sequence,
        tick,
        process_kind,
        source,
        source_bucket,
        target,
        target_bucket,
        requested,
        accepted,
        source_before,
        source_after,
        target_before,
        target_after,
        causal_parents,
        forcing_origin,
        transfer_event,
        storage_event,
    })
    .map_err(|error| PersistenceError::codec(format!("invalid hydrology receipt: {error}")))
}

const MAX_HYDROLOGY_CAUSES: usize = causafera_geography::MAX_HYDROLOGY_CAUSES_PER_EVENT;

fn bucket_from_tag(tag: u8) -> Result<causafera_domains::HydrologyBucket, PersistenceError> {
    use causafera_domains::HydrologyBucket;
    match tag {
        0x01 => Ok(HydrologyBucket::Surface),
        0x02 => Ok(HydrologyBucket::Soil),
        0x03 => Ok(HydrologyBucket::Groundwater),
        0x04 => Ok(HydrologyBucket::ForcingInput),
        0x05 => Ok(HydrologyBucket::Conveyance),
        0x06 => Ok(HydrologyBucket::Resolution),
        0x07 => Ok(HydrologyBucket::ForcingRecord),
        0x08 => Ok(HydrologyBucket::CoarseProcess),
        0x09 => Ok(HydrologyBucket::External),
        other => Err(PersistenceError::codec(format!(
            "unknown hydrology bucket tag {other:#04x}"
        ))),
    }
}

fn decode_carrier(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyCarrierKey, PersistenceError> {
    let length = read_count(dec, 64, "hydrology carrier key byte")?;
    let mut bytes = Vec::with_capacity(length);
    for _ in 0..length {
        bytes.push(dec.read_u8()?);
    }
    HydrologyCarrierKey::decode(&bytes).map_err(hydrology_codec)
}

fn decode_proposal_key(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<Option<causafera_core::provenance::CausalEventProposalKey>, PersistenceError> {
    if !decode_bool(dec)? {
        return Ok(None);
    }
    let length = read_count(dec, 256, "hydrology proposal key byte")?;
    let mut bytes = Vec::with_capacity(length);
    for _ in 0..length {
        bytes.push(dec.read_u8()?);
    }
    causafera_core::provenance::CausalEventProposalKey::from_bytes(&bytes)
        .map(Some)
        .map_err(|error| {
            PersistenceError::codec(format!("invalid hydrology proposal key: {error}"))
        })
}

fn decode_hydrology_conservation(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyConservationReceipt, PersistenceError> {
    use causafera_domains::HydrologyConservationParts;

    let tick = dec.read_u64()?;
    let batch_sequence = dec.read_u64()?;
    let mut terms = [0_i128; 12];
    for term in &mut terms {
        *term = i128::from_le_bytes(*dec.read_fixed::<16>()?);
    }
    HydrologyConservationReceipt::new(HydrologyConservationParts {
        tick,
        batch_sequence,
        surface_before: terms[0],
        soil_before: terms[1],
        groundwater_before: terms[2],
        conveyance_before: terms[3],
        surface_after: terms[4],
        soil_after: terms[5],
        groundwater_after: terms[6],
        conveyance_after: terms[7],
        accepted_precipitation: terms[8],
        accepted_external_inflow: terms[9],
        accepted_evapotranspiration: terms[10],
        boundary_exports: terms[11],
    })
    .map_err(|error| {
        PersistenceError::codec(format!("invalid hydrology conservation receipt: {error}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1, ExperimentRecipeManaSource, Runtime,
        RuntimeConfig, RuntimeState,
    };
    use causafera_core::Phase;
    use causafera_core::provenance::{
        CausalEffect, CausalEventProposal, CausalTarget, EventProposalKey, StateFingerprint,
    };
    use causafera_types::{
        CHUNK_SIZE, EventKindId, SimulationTime, StateObjectKindId, StatePropertyId, TraceId,
    };

    fn fingerprint(byte: u8) -> StateFingerprint {
        StateFingerprint::new([byte; 32])
    }

    fn effect(object_id: u64, before: u8, after: u8) -> CausalEffect {
        CausalEffect::new(
            CausalTarget::new(
                StateObjectKindId::new(4),
                object_id,
                StatePropertyId::new(9),
            ),
            fingerprint(before),
            fingerprint(after),
        )
        .unwrap()
    }

    fn populated_snapshot_data() -> crate::RuntimeSnapshotData {
        let mut config = crate::RuntimeConfig::new(55);
        config.actor_count = 1;
        config.sensor_count = 1;
        config.bootstrap_population = 4;
        let mut runtime = Runtime::new(config).unwrap();
        runtime.run_ticks(16).unwrap();
        runtime.export_snapshot().unwrap()
    }

    fn material_surface_loop_snapshot_data() -> crate::RuntimeSnapshotData {
        let mut config = crate::RuntimeConfig::new(56);
        config.actor_count = 1;
        config.sensor_count = 1;
        config.bootstrap_population = 8;
        config.mana_parameters.effect_threshold = 1;
        config.mana_parameters.effect_hysteresis = 0;
        let mut runtime = Runtime::new(config).unwrap();
        // Long enough to hold more than one gate-driven transition. With
        // terrain participating the field is already above the threshold when
        // the first contact lands, so the first gate transition of the run has
        // no plain contact before it.
        runtime.run_ticks(48).unwrap();
        runtime.export_snapshot().unwrap()
    }

    fn proposal(key: u64, causes: Vec<TraceId>, object_id: u64) -> CausalEventProposal {
        CausalEventProposal::new(
            EventProposalKey::new(2, key, 0),
            EventKindId::new(7),
            causes,
            vec![effect(object_id, key as u8, (key + 1) as u8)],
        )
        .unwrap()
    }

    #[test]
    fn trace_store_roundtrip() {
        let mut store = causafera_core::provenance::CausalTraceStore::new();
        let root = CausalEventProposal::new(
            EventProposalKey::new(0, 0, 0),
            EventKindId::new(1),
            Vec::new(),
            vec![effect(0, 0, 1)],
        )
        .unwrap();
        let root_trace = store
            .commit_batch(SimulationTime::new(0), Phase::Physics, vec![root])
            .unwrap()[0];

        let child = proposal(1, vec![root_trace], 1);
        let child_trace = store
            .commit_batch(SimulationTime::new(1), Phase::Mana, vec![child])
            .unwrap()[0];

        let grandchild = proposal(2, vec![root_trace, child_trace], 2);
        store
            .commit_batch(SimulationTime::new(2), Phase::Resolution, vec![grandchild])
            .unwrap();

        let snapshot = store.export_snapshot();
        let encoded = encode_trace_section(&snapshot);
        let decoded_snapshot = decode_trace_section(&encoded).unwrap();
        let restored =
            causafera_core::provenance::CausalTraceStore::import_snapshot(decoded_snapshot)
                .unwrap();

        assert_eq!(restored.len(), store.len());
        assert_eq!(restored.export_snapshot(), store.export_snapshot());

        // Verify child traversal is identical.
        for trace_id in store.iter_hot().map(|e| e.trace_id) {
            let original_children: Vec<TraceId> = store
                .children(
                    trace_id,
                    HistoryQuery::new(0, MAX_QUERY_PAGE_RECORDS, MAX_QUERY_PAGE_BYTES)
                        .expect("query"),
                )
                .expect("children read")
                .records()
                .to_vec();
            let restored_children: Vec<TraceId> = restored
                .children(
                    trace_id,
                    HistoryQuery::new(0, MAX_QUERY_PAGE_RECORDS, MAX_QUERY_PAGE_BYTES)
                        .expect("query"),
                )
                .expect("children read")
                .records()
                .to_vec();
            assert_eq!(
                original_children, restored_children,
                "children mismatch for {trace_id:?}"
            );
        }
    }

    #[test]
    fn legacy_trace_decoder_rejects_invalid_offsets_without_panicking() {
        let mut bytes = Vec::new();
        let mut enc = LittleEndianEncoder::new(&mut bytes);
        enc.write_u64(2);
        enc.write_u64(2);
        enc.write_u64(1);
        enc.write_u64(1);
        enc.write_u64(1);
        enc.write_u64(0);
        enc.write_u16(u16::from(Phase::Physics.id().0));
        enc.write_u64(1);
        enc.write_u32(1);
        enc.write_u32(0);
        enc.write_u32(0);
        enc.write_u32(0);
        assert!(decode_trace_section(&bytes).is_err());
    }

    #[test]
    fn legacy_trace_decoder_rejects_count_exceeding_section_bytes() {
        let mut bytes = Vec::new();
        let mut enc = LittleEndianEncoder::new(&mut bytes);
        enc.write_u64(1);
        enc.write_u64(1);
        enc.write_u64(u64::from(u32::MAX));
        assert!(decode_trace_section(&bytes).is_err());
    }

    #[test]
    fn encode_trace_store_convenience() {
        let mut store = causafera_core::provenance::CausalTraceStore::new();
        let root = CausalEventProposal::new(
            EventProposalKey::new(0, 0, 0),
            EventKindId::new(1),
            Vec::new(),
            vec![effect(0, 0, 1)],
        )
        .unwrap();
        store
            .commit_batch(SimulationTime::new(0), Phase::Physics, vec![root])
            .unwrap();

        let encoded = encode_trace_store(&store);
        let restored = decode_trace_store(&encoded).unwrap();
        assert_eq!(restored.len(), store.len());
    }

    #[test]
    fn empty_trace_store_roundtrip() {
        let store = causafera_core::provenance::CausalTraceStore::new();
        let encoded = encode_trace_store(&store);
        let restored = decode_trace_store(&encoded).unwrap();
        assert!(restored.is_empty());
    }

    #[test]
    fn stage_four_sections_roundtrip_individually() {
        let data = populated_snapshot_data();

        let recipe =
            decode_runtime_recipe_section(&encode_runtime_recipe_section(&data.recipe)).unwrap();
        assert_eq!(recipe, data.recipe);

        let spatial = decode_spatial_section(&encode_spatial_section(&data.spatial)).unwrap();
        assert_eq!(spatial, data.spatial);

        let mana = decode_mana_section(&encode_mana_section(&data.mana)).unwrap();
        assert_eq!(mana, data.mana);

        let (resolution, policy) = decode_resolution_section(&encode_resolution_section(
            &data.resolution,
            &data.resolution_policy,
        ))
        .unwrap();
        assert_eq!(resolution, data.resolution);
        assert_eq!(policy, data.resolution_policy);

        let history =
            decode_pattern_history_section(&encode_pattern_history_section(&data.pattern_history))
                .unwrap();
        assert_eq!(history, data.pattern_history);

        let counters = decode_physical_counters_section(&encode_physical_counters_section(
            &data.physical_counters,
        ))
        .unwrap();
        assert_eq!(counters, data.physical_counters);

        let material = decode_material_surface_section(&encode_material_surface_section(
            &data.material_surfaces,
        ))
        .unwrap();
        assert_eq!(material, data.material_surfaces);

        let objective =
            decode_actor_objective_section(&encode_actor_objective_section(&data.actors_objective))
                .unwrap();
        assert_eq!(objective, data.actors_objective);

        let subjective = decode_actor_subjective_section(&encode_actor_subjective_section(
            &data.actors_subjective,
        ))
        .unwrap();
        assert_eq!(subjective, data.actors_subjective);

        let (population, bootstrap) = decode_population_section(&encode_population_section(
            &data.population,
            &data.bootstrap,
        ))
        .unwrap();
        assert_eq!(population, data.population);
        assert_eq!(bootstrap, data.bootstrap);
    }

    #[test]
    fn runtime_recipe_section_roundtrips_canonical_order() {
        // Given: equivalent valid source records supplied in reverse canonical order.
        let mut first_config = RuntimeConfig::new(57);
        let make_record = |source_record_id, scheduled_tick| ExperimentRecipeManaSource {
            source_record_id,
            enabled: true,
            scheduled_tick,
            target_chunk: ChartChunkCoord::new(first_config.chart_id, ChunkCoord::new(0, 0, 0)),
            cell_index: 0,
            amount: 2,
            per_record_maximum: 4,
            policy_schema_id: EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1,
        };
        first_config.experiment_recipe_mana_sources.records =
            vec![make_record(20, 4), make_record(10, 2)];
        first_config.experiment_recipe_mana_sources.recipe_budget = 8;
        let runtime = Runtime::new(first_config).expect("recipe must validate");
        let first_data = runtime.export_snapshot().expect("snapshot must export");

        // When: the canonical current-major recipe section is encoded and decoded.
        let encoded = encode_runtime_recipe_section(&first_data.recipe);
        let decoded =
            decode_runtime_recipe_section(&encoded).expect("current recipe major must roundtrip");

        // Then: decoded configuration is canonical and re-encoding is byte-identical.
        assert_eq!(decoded, first_data.recipe);
        assert_eq!(encode_runtime_recipe_section(&decoded), encoded);
        assert_eq!(
            decoded.config.experiment_recipe_mana_sources.records[0].source_record_id,
            10
        );
    }

    #[test]
    fn every_hydrology_decode_cap_rejects_one_past_its_limit() {
        // Every count hydrology decodes goes through `read_count` before anything
        // is allocated, so this is the one place all of them are enforced. The
        // limit itself is accepted and `limit + 1` is refused — the plan's bound
        // is inclusive, and a decoder that rejected its own maximum would make a
        // legally exported state unimportable.
        use causafera_geography::{
            MAX_HYDROLOGY_BOUNDARY_RECORDS, MAX_HYDROLOGY_CAUSES_PER_EVENT,
            MAX_HYDROLOGY_CELL_OVERRIDES, MAX_HYDROLOGY_CELLS, MAX_HYDROLOGY_CHART_OVERRIDES,
            MAX_HYDROLOGY_CHARTS, MAX_HYDROLOGY_CHUNKS, MAX_HYDROLOGY_EDGES,
            MAX_HYDROLOGY_FORCING_RECORDS, MAX_HYDROLOGY_PERSISTED_TRANSFER_RECEIPTS,
            MAX_HYDROLOGY_STORED_RECEIPT_BATCHES, MAX_HYDROLOGY_TARGETS_PER_FORCING,
        };

        for cap in [
            MAX_HYDROLOGY_CHARTS,
            MAX_HYDROLOGY_CHUNKS,
            MAX_HYDROLOGY_CELLS,
            MAX_HYDROLOGY_EDGES,
            MAX_HYDROLOGY_FORCING_RECORDS,
            MAX_HYDROLOGY_TARGETS_PER_FORCING,
            MAX_HYDROLOGY_CHART_OVERRIDES,
            MAX_HYDROLOGY_CELL_OVERRIDES,
            MAX_HYDROLOGY_BOUNDARY_RECORDS,
            MAX_HYDROLOGY_STORED_RECEIPT_BATCHES,
            MAX_HYDROLOGY_PERSISTED_TRANSFER_RECEIPTS,
            MAX_HYDROLOGY_CAUSES_PER_EVENT,
        ] {
            let at_limit = (cap as u64).to_le_bytes();
            let mut decoder = LittleEndianDecoder::new(&at_limit);
            assert_eq!(
                read_count(&mut decoder, cap, "bound").expect("the limit itself is accepted"),
                cap
            );

            let past = (cap as u64 + 1).to_le_bytes();
            let mut decoder = LittleEndianDecoder::new(&past);
            assert!(
                read_count(&mut decoder, cap, "bound").is_err(),
                "a count of {} must be refused before it can reserve memory",
                cap + 1
            );
        }
    }

    #[test]
    fn runtime_recipe_section_rejects_every_major_but_the_current_one() {
        // Given: a complete current snapshot envelope, whose recipe section is
        // V6 since `active_chunk_shape` started being written.
        let data = populated_snapshot_data();
        let envelope = assemble_envelope(&data).expect("snapshot envelope must assemble");
        assert_eq!(
            envelope.sections[&u64::from(SECTION_RUNTIME_RECIPE)].section_major,
            RUNTIME_RECIPE_SECTION_MAJOR
        );

        // When: the recipe section declares any other major. V4 is called out
        // because it is the one a real older snapshot carries: it has every
        // field of V5 except the participation contract, so accepting it would
        // mean resuming a world with a silently defaulted one.
        for major in [2, 3, 4, 5, RUNTIME_RECIPE_SECTION_MAJOR + 1] {
            let mut altered = envelope.clone();
            altered
                .sections
                .get_mut(&u64::from(SECTION_RUNTIME_RECIPE))
                .expect("recipe section must exist")
                .section_major = major;

            // Then: it fails closed rather than being coerced or migrated.
            assert!(
                disassemble_envelope(&altered).is_err(),
                "recipe major {major} must be rejected"
            );
        }
    }

    #[test]
    fn authoritative_recipe_and_material_sections_are_versioned_and_fail_closed() {
        // Given: a current authoritative snapshot envelope.
        let data = populated_snapshot_data();
        let envelope = assemble_envelope(&data).unwrap();

        // When: a required section declares an incompatible major version.
        let mut incompatible_recipe_v3 = envelope.clone();
        incompatible_recipe_v3
            .sections
            .get_mut(&u64::from(SECTION_RUNTIME_RECIPE))
            .unwrap()
            .section_major = 3;
        let mut incompatible_recipe_unknown = envelope.clone();
        incompatible_recipe_unknown
            .sections
            .get_mut(&u64::from(SECTION_RUNTIME_RECIPE))
            .unwrap()
            .section_major = 8;
        let mut incompatible_material = envelope.clone();
        incompatible_material
            .sections
            .get_mut(&u64::from(MATERIAL_SURFACE_SECTION_ID))
            .unwrap()
            .section_major = 0;

        // Then: current layout versions are explicit and incompatible authoritative bytes stop.
        // Major 7 carries the hydrology configuration. The recipe describes what
        // a session was configured to be, so adding a domain to it is a contract
        // change and is versioned as one.
        assert_eq!(
            envelope.sections[&u64::from(SECTION_RUNTIME_RECIPE)].section_major,
            7
        );
        assert_eq!(
            envelope.sections[&u64::from(SECTION_PHYSICAL_COUNTERS)].section_major,
            3
        );
        assert_eq!(
            envelope.sections[&u64::from(MATERIAL_SURFACE_SECTION_ID)].section_major,
            3
        );
        assert!(disassemble_envelope(&incompatible_recipe_v3).is_err());
        assert!(disassemble_envelope(&incompatible_recipe_unknown).is_err());
        assert!(disassemble_envelope(&incompatible_material).is_err());
    }

    #[test]
    fn experiment_manifest_section_roundtrips() {
        let data = populated_snapshot_data();
        let manifest = crate::ExperimentManifestSnapshot {
            format_version: 1,
            seed_set: vec![55],
            checkpoint_interval: 8,
            bootstrap_population: 4,
            suppression_from: SimulationTime::new(0),
            suppression_through: SimulationTime::new(0),
            warm_up_ticks: 0,
            duration_ticks: data.recipe.completed_time.raw(),
            physical_digest: RuntimeState::import_snapshot(data.clone())
                .unwrap()
                .snapshot(data.recipe.completed_time)
                .physical_state_digest,
            history_digest: RuntimeState::import_snapshot(data.clone())
                .unwrap()
                .snapshot(data.recipe.completed_time)
                .history_digest,
            supporting_traces: vec![data.physical_counters.latest_physical_trace],
            evidence_sufficient: true,
        };

        let decoded =
            decode_experiment_manifest_section(&encode_experiment_manifest_section(&manifest))
                .unwrap();

        assert_eq!(decoded, manifest);
    }

    #[test]
    fn section_decoders_reject_trailing_or_truncated_corruption() {
        let data = populated_snapshot_data();
        let cases = [
            encode_runtime_recipe_section(&data.recipe),
            encode_spatial_section(&data.spatial),
            encode_mana_section(&data.mana),
            encode_resolution_section(&data.resolution, &data.resolution_policy),
            encode_pattern_history_section(&data.pattern_history),
            encode_physical_counters_section(&data.physical_counters),
            encode_material_surface_section(&data.material_surfaces),
            encode_actor_objective_section(&data.actors_objective),
            encode_actor_subjective_section(&data.actors_subjective),
            encode_population_section(&data.population, &data.bootstrap),
        ];

        for mut encoded in cases {
            encoded.pop();
            assert!(
                decode_runtime_recipe_section(&encoded).is_err()
                    || decode_spatial_section(&encoded).is_err()
                    || decode_mana_section(&encoded).is_err()
                    || decode_resolution_section(&encoded).is_err()
                    || decode_pattern_history_section(&encoded).is_err()
                    || decode_physical_counters_section(&encoded).is_err()
                    || decode_material_surface_section(&encoded).is_err()
                    || decode_actor_objective_section(&encoded).is_err()
                    || decode_actor_subjective_section(&encoded).is_err()
                    || decode_population_section(&encoded).is_err()
            );
        }

        let mut encoded = encode_spatial_section(&data.spatial);
        encoded.push(0);
        assert!(decode_spatial_section(&encoded).is_err());
    }

    #[test]
    fn section_decoders_reject_duplicate_or_unsorted_ids() {
        let mut data = populated_snapshot_data();
        data.spatial.active_chunks[1].chunk = data.spatial.active_chunks[0].chunk;
        assert!(decode_spatial_section(&encode_spatial_section(&data.spatial)).is_err());

        let mut data = populated_snapshot_data();
        data.mana.fields[1].chunk = data.mana.fields[0].chunk;
        assert!(decode_mana_section(&encode_mana_section(&data.mana)).is_err());

        let mut data = populated_snapshot_data();
        if !data.actors_objective.actors.is_empty() {
            let clone = data.actors_objective.actors.last().unwrap().clone();
            data.actors_objective.actors.push(clone);
        }
        assert!(
            decode_actor_objective_section(
                &encode_actor_objective_section(&data.actors_objective,)
            )
            .is_err()
        );

        let mut data = populated_snapshot_data();
        let duplicate = data.material_surfaces.records[0];
        data.material_surfaces.records.push(duplicate);
        assert!(
            decode_material_surface_section(&encode_material_surface_section(
                &data.material_surfaces,
            ))
            .is_err()
        );
    }

    #[test]
    fn material_surface_decoder_rejects_invalid_cell_ordinal() {
        let mut data = populated_snapshot_data();
        data.material_surfaces.records[0].id.cell_index = u16::from(CHUNK_SIZE).pow(3);

        assert!(
            decode_material_surface_section(&encode_material_surface_section(
                &data.material_surfaces,
            ))
            .is_err()
        );
    }

    #[test]
    fn material_surface_decoder_rejects_unordered_transition_history() {
        let mut data = populated_snapshot_data();
        assert!(data.material_surfaces.transitions.len() > 1);
        data.material_surfaces.transitions.swap(0, 1);

        assert!(
            decode_material_surface_section(&encode_material_surface_section(
                &data.material_surfaces,
            ))
            .is_err()
        );
    }

    #[test]
    fn material_surface_decoder_rejects_transition_history_over_its_bound() {
        let mut data = populated_snapshot_data();
        let transition = data.material_surfaces.transitions[0];
        data.material_surfaces.transitions =
            vec![transition; MAX_MATERIAL_SURFACE_TRANSITIONS.saturating_add(1)];

        assert!(
            decode_material_surface_section(&encode_material_surface_section(
                &data.material_surfaces,
            ))
            .is_err()
        );
    }

    #[test]
    fn runtime_state_import_rejects_material_transition_without_a_change() {
        let mut data = populated_snapshot_data();
        let transition = data
            .material_surfaces
            .transitions
            .first_mut()
            .expect("production snapshot retains bootstrap transition");
        transition.after_condition = transition.before_condition;

        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface transition has no state change"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_non_contact_material_anchor() {
        let mut data = populated_snapshot_data();
        let transition = data
            .material_surfaces
            .transitions
            .first_mut()
            .expect("production snapshot retains bootstrap transition");
        transition.contact_trace = Some(transition.transition_trace);

        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface contact anchor is not an actor contact"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_mana_effect_without_direct_contact_parent() {
        let mut data = material_surface_loop_snapshot_data();
        let mana_index = data
            .material_surfaces
            .transitions
            .iter()
            .position(|transition| transition.mana_effect_trace.is_some())
            .expect("production snapshot retains mana material transition");
        let original_contact = data.material_surfaces.transitions[mana_index]
            .contact_trace
            .expect("mana material transition retains contact trace");
        let unrelated_contact = data
            .material_surfaces
            .transitions
            .iter()
            .find_map(|transition| {
                transition
                    .contact_trace
                    .filter(|trace| *trace != original_contact)
            })
            .expect("production snapshot retains another contact trace");
        data.material_surfaces.transitions[mana_index].contact_trace = Some(unrelated_contact);

        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface mana anchor does not cite contact trace"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_mana_effect_with_unrelated_contact_parent() {
        // Given: a generated mana transition, an earlier direct contact, and another surface.
        // The last mana transition is taken rather than the first: the first can
        // be the earliest transition of the run, and the crafted contact parent
        // has to precede the transition it is grafted onto.
        let mut data = material_surface_loop_snapshot_data();
        let mana_index = data
            .material_surfaces
            .transitions
            .iter()
            .rposition(|transition| transition.mana_effect_trace.is_some())
            .expect("production snapshot retains mana material transition");
        let mana_transition = data.material_surfaces.transitions[mana_index];
        let original_contact = mana_transition
            .contact_trace
            .expect("mana material transition retains contact trace");
        let unrelated_index = data
            .material_surfaces
            .transitions
            .iter()
            .position(|transition| {
                transition.transition_trace < mana_transition.transition_trace
                    && transition.contact_trace == Some(transition.transition_trace)
                    && transition.transition_trace != original_contact
            })
            .expect("production snapshot retains another earlier contact transition");
        let unrelated_transition = data.material_surfaces.transitions[unrelated_index];
        let unrelated_surface = data
            .material_surfaces
            .records
            .iter()
            .map(|record| record.id)
            .find(|id| *id != mana_transition.id)
            .expect("production snapshot retains another material surface");
        let unrelated_bootstrap_trace = data
            .material_surfaces
            .transitions
            .iter()
            .find(|transition| {
                transition.id == unrelated_surface
                    && transition.contact_trace.is_none()
                    && transition.mana_effect_trace.is_none()
            })
            .expect("production snapshot retains the other surface bootstrap transition")
            .transition_trace;
        let unrelated_surface_target = data
            .traces
            .events
            .iter()
            .find(|event| event.trace_id == unrelated_bootstrap_trace)
            .and_then(|event| event.effects.last())
            .expect("surface bootstrap retains a material condition target")
            .target();

        // When: a crafted snapshot turns that direct contact into a valid contact on the other surface.
        let contact_event = data
            .traces
            .events
            .iter_mut()
            .find(|event| event.trace_id == unrelated_transition.transition_trace)
            .expect("earlier contact event is persisted");
        let actor_effect = *contact_event
            .effects
            .first()
            .expect("contact event retains actor effect");
        let source_material_effect = *contact_event
            .effects
            .last()
            .expect("contact event retains material condition effect");
        let material_effect = CausalEffect::new(
            unrelated_surface_target,
            source_material_effect.before(),
            source_material_effect.after(),
        )
        .expect("material condition effect is valid");
        contact_event.effects = vec![actor_effect, material_effect];
        data.material_surfaces.transitions[unrelated_index].id = unrelated_surface;
        data.material_surfaces.transitions[mana_index].contact_trace =
            Some(unrelated_transition.transition_trace);
        let mana_event = data
            .traces
            .events
            .iter_mut()
            .find(|event| event.trace_id == mana_transition.transition_trace)
            .expect("mana transition event is persisted");
        let contact_cause = mana_event
            .causes
            .iter_mut()
            .find(|cause| **cause == original_contact)
            .expect("mana transition directly cites its contact anchor");
        *contact_cause = unrelated_transition.transition_trace;
        mana_event.causes.sort_unstable();

        // Then: the accepted direct contact must bind to the mana transition's own surface.
        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface mana contact parent does not target declared condition"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_accepts_production_material_surface_loop_anchors() {
        // Given: a production-path snapshot with bootstrap, contact, and mana transitions.
        let data = material_surface_loop_snapshot_data();

        // When: the full authoritative state is imported.
        let imported = RuntimeState::import_snapshot(data);

        // Then: the emitted anchors bind to the generated transition history.
        assert!(imported.is_ok());
    }

    #[test]
    fn runtime_state_import_rejects_material_surface_last_transition_from_another_surface() {
        // Given: two persisted material surfaces with valid causal anchors.
        let mut data = material_surface_loop_snapshot_data();
        let record_index = data
            .material_surfaces
            .records
            .iter()
            .position(|record| {
                data.material_surfaces.transitions.iter().any(|transition| {
                    transition.id == record.id
                        && transition.transition_trace == record.surface.last_transition
                })
            })
            .expect("production snapshot retains a material surface with a transition anchor");
        let record_id = data.material_surfaces.records[record_index].id;
        let unrelated_trace = data
            .material_surfaces
            .records
            .iter()
            .find(|record| record.id != record_id)
            .expect("production snapshot retains another material surface")
            .surface
            .last_transition;

        // When: the record's anchor is replaced by another existing causal trace.
        data.material_surfaces.records[record_index]
            .surface
            .last_transition = unrelated_trace;

        // Then: existence alone is insufficient; the anchor must own this exact surface state.
        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface last transition effect target does not match surface"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_material_surface_last_transition_with_stale_state() {
        // Given: a production material record anchored to its own valid causal event.
        let mut data = material_surface_loop_snapshot_data();
        let record = data
            .material_surfaces
            .records
            .iter_mut()
            .find(|record| {
                data.material_surfaces.transitions.iter().any(|transition| {
                    transition.id == record.id
                        && transition.transition_trace == record.surface.last_transition
                })
            })
            .expect("production snapshot retains a material surface with a transition anchor");

        // When: persisted physical state no longer matches the anchor's after fingerprint.
        record.surface.contact_count = record.surface.contact_count.saturating_add(1);

        // Then: import rejects a detached authoritative material record.
        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface last transition effect does not match persisted surface"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_same_kind_contact_event_from_another_surface() {
        // Given: a contact transition and another real contact event of the same kind.
        let mut data = material_surface_loop_snapshot_data();
        let contact_index = data
            .material_surfaces
            .transitions
            .iter()
            .position(|transition| {
                transition.contact_trace.is_some() && transition.mana_effect_trace.is_none()
            })
            .expect("production snapshot retains a contact transition");
        let contact_trace = data.material_surfaces.transitions[contact_index].transition_trace;
        let contact_event = data
            .traces
            .events
            .iter()
            .find(|event| event.trace_id == contact_trace)
            .expect("contact transition trace is persisted")
            .clone();
        let unrelated_event = data
            .traces
            .events
            .iter()
            .find(|event| {
                event.trace_id != contact_trace
                    && event.kind == contact_event.kind
                    && event.effects != contact_event.effects
            })
            .expect("production snapshot retains another contact event")
            .clone();

        // When: the transition's own trace is replaced with another same-kind event payload.
        let event = data
            .traces
            .events
            .iter_mut()
            .find(|event| event.trace_id == contact_trace)
            .expect("contact transition trace is mutable in the snapshot");
        event.time = unrelated_event.time;
        event.effects = unrelated_event.effects;
        data.material_surfaces.transitions[contact_index].occurred_at = unrelated_event.time;

        // Then: matching an event kind alone cannot rebind the transition to another surface.
        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface transition effect fingerprint does not match declared condition"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_material_transition_with_unrelated_surface_id() {
        // Given: a real contact transition and a second persisted surface.
        let mut data = material_surface_loop_snapshot_data();
        let transition = data
            .material_surfaces
            .transitions
            .iter_mut()
            .find(|transition| {
                transition.contact_trace.is_some() && transition.mana_effect_trace.is_none()
            })
            .expect("production snapshot retains a contact transition");
        let unrelated_surface = data
            .material_surfaces
            .records
            .iter()
            .map(|record| record.id)
            .find(|id| *id != transition.id)
            .expect("production snapshot retains another material surface");

        // When: the transition declares a different chart-qualified surface.
        transition.id = unrelated_surface;

        // Then: the event target must still bind to the declared surface identity.
        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface transition effect target does not match surface"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_material_transition_with_unrelated_time() {
        // Given: a real contact transition with an authoritative trace time.
        let mut data = material_surface_loop_snapshot_data();
        let transition = data
            .material_surfaces
            .transitions
            .iter_mut()
            .find(|transition| {
                transition.contact_trace.is_some() && transition.mana_effect_trace.is_none()
            })
            .expect("production snapshot retains a contact transition");

        // When: the persisted transition claims a different scheduler time.
        transition.occurred_at = transition.occurred_at.tick();

        // Then: import rejects the mismatched trace anchor time.
        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface transition time does not match anchor"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_material_transition_with_wrong_effect_property() {
        // Given: a real contact transition and its committed causal event.
        let mut data = material_surface_loop_snapshot_data();
        let trace = data
            .material_surfaces
            .transitions
            .iter()
            .find(|transition| {
                transition.contact_trace.is_some() && transition.mana_effect_trace.is_none()
            })
            .expect("production snapshot retains a contact transition")
            .transition_trace;
        let event = data
            .traces
            .events
            .iter_mut()
            .find(|event| event.trace_id == trace)
            .expect("contact transition trace is persisted");
        let effect = event
            .effects
            .iter_mut()
            .find(|effect| effect.target().object_kind() == StateObjectKindId::new(8))
            .expect("contact event has a material effect");
        let target = effect.target();
        *effect = CausalEffect::new(
            CausalTarget::new(
                target.object_kind(),
                target.object_id(),
                StatePropertyId::new(99),
            ),
            effect.before(),
            effect.after(),
        )
        .unwrap();

        // When: the material effect uses a non-condition property.
        // Then: import fails rather than accepting a same-object provenance substitution.
        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface transition effect property is not condition"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_material_transition_with_wrong_condition_fingerprint() {
        // Given: a real contact transition with a persisted material effect.
        let mut data = material_surface_loop_snapshot_data();
        let transition = data
            .material_surfaces
            .transitions
            .iter_mut()
            .find(|transition| {
                transition.contact_trace.is_some() && transition.mana_effect_trace.is_none()
            })
            .expect("production snapshot retains a contact transition");

        // When: its declared condition no longer matches the causal effect fingerprint.
        transition.before_condition = transition.before_condition.saturating_sub(1);

        // Then: import fails closed instead of trusting the detached scalar history.
        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface transition effect fingerprint does not match declared condition"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_material_surface_outside_runtime_extent() {
        let mut data = populated_snapshot_data();
        data.material_surfaces.records[0].id.cell_index =
            u16::from(data.recipe.config.chunk_extent).pow(3);

        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "material surface cell ordinal outside chunk extent"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_rejects_duplicate_pending_material_surface_id() {
        let mut data = populated_snapshot_data();
        let id = data.material_surfaces.records[0].id;
        data.material_surfaces.pending_physical_changes = vec![id, id];

        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "duplicate changed material surface"
            ))
        ));
    }

    #[test]
    fn runtime_state_import_restores_physical_and_history_digest() {
        let data = populated_snapshot_data();
        let mut restored = RuntimeState::import_snapshot(data.clone()).unwrap();
        let snapshot = restored.snapshot(data.recipe.completed_time);

        let mut original = RuntimeState::import_snapshot(data).unwrap();
        let original_snapshot = original.snapshot(snapshot.time);

        assert_eq!(
            snapshot.physical_state_digest,
            original_snapshot.physical_state_digest
        );
        assert_eq!(snapshot.history_digest, original_snapshot.history_digest);
    }

    #[test]
    fn runtime_state_import_rejects_unknown_trace_reference() {
        let mut data = populated_snapshot_data();
        data.physical_counters.latest_physical_trace = TraceId::new(u64::MAX);

        assert!(matches!(
            RuntimeState::import_snapshot(data),
            Err(crate::RuntimeError::InvalidSnapshot(
                "unknown trace reference"
            ))
        ));
    }

    #[test]
    fn envelope_assemble_disassemble_roundtrip() {
        let data = populated_snapshot_data();
        let envelope = assemble_envelope(&data).unwrap();
        let encoded = envelope.encode().unwrap();
        let decoded = SnapshotEnvelope::decode(&encoded).unwrap();
        let restored = disassemble_envelope(&decoded).unwrap();

        assert_eq!(restored.recipe, data.recipe);
        assert_eq!(restored.spatial, data.spatial);
        assert_eq!(restored.mana, data.mana);
        assert_eq!(restored.resolution, data.resolution);
        assert_eq!(restored.resolution_policy, data.resolution_policy);
        assert_eq!(restored.pattern_history, data.pattern_history);
        assert_eq!(restored.physical_counters, data.physical_counters);
        assert_eq!(restored.material_surfaces, data.material_surfaces);
        assert_eq!(restored.actors_objective, data.actors_objective);
        assert_eq!(restored.actors_subjective, data.actors_subjective);
        assert_eq!(restored.population, data.population);
        assert_eq!(restored.bootstrap, data.bootstrap);
        assert_eq!(restored.traces, data.traces);
    }

    #[test]
    fn runtime_from_snapshot_resumes_at_completed_tick() {
        let mut runtime = Runtime::from_seed(42).unwrap();
        runtime.run_ticks(10).unwrap();

        let data = runtime.export_snapshot_with_full_history().unwrap();
        let completed_time = data.recipe.completed_time;

        let mut resumed = Runtime::from_snapshot(data).unwrap();
        assert_eq!(resumed.current_time(), completed_time);

        let mut original = Runtime::from_seed(42).unwrap();
        original.run_ticks(15).unwrap();

        resumed.run_ticks(5).unwrap();

        let original_snapshot = original.snapshot().unwrap();
        let resumed_snapshot = resumed.snapshot().unwrap();

        // A complete-trace import rebuilds the history from the causal records
        // it was given, so its history digest names that lineage (see
        // `a_complete_trace_import_starts_its_own_history_lineage`). What the
        // snapshot does carry, the physical state, must continue identically.
        assert_eq!(
            original_snapshot.physical_state_digest,
            resumed_snapshot.physical_state_digest
        );
        assert_eq!(
            resumed_snapshot.history_digest,
            resumed
                .lock_state()
                .unwrap()
                .history_digest_full_rescan()
                .unwrap()
        );
    }

    #[test]
    fn runtime_from_bounded_snapshot_resumes_at_completed_tick() {
        let mut runtime = Runtime::from_seed(42).unwrap();
        runtime.run_ticks(10).unwrap();
        let bytes = runtime.export_bounded_envelope().unwrap().encode().unwrap();
        let resume = runtime.into_history_resume().unwrap();

        let mut resumed = Runtime::from_bounded_snapshot_bytes(&bytes, resume).unwrap();
        assert_eq!(resumed.current_time().raw(), 10);
        resumed.run_ticks(5).unwrap();

        let mut original = Runtime::from_seed(42).unwrap();
        original.run_ticks(15).unwrap();

        let original_snapshot = original.snapshot().unwrap();
        let resumed_snapshot = resumed.snapshot().unwrap();
        assert_eq!(
            original_snapshot.physical_state_digest,
            resumed_snapshot.physical_state_digest
        );
        assert_eq!(
            original_snapshot.history_digest,
            resumed_snapshot.history_digest
        );
        assert_eq!(
            original_snapshot.canonical_state,
            resumed_snapshot.canonical_state
        );
    }

    #[test]
    fn runtime_state_import_allows_gate_anchor_outside_bounded_history() {
        let mut data = material_surface_loop_snapshot_data();
        let evict = data
            .material_surfaces
            .gate_transitions
            .iter()
            .max_by_key(|transition| transition.transition_trace)
            .copied()
            .expect("production snapshot must retain a gate transition");

        data.material_surfaces
            .gate_transitions
            .retain(|transition| transition.transition_trace != evict.transition_trace);

        assert!(
            RuntimeState::import_snapshot(data).is_ok(),
            "gate.last_transition may point to an evicted trace in the authoritative store"
        );
    }
}
