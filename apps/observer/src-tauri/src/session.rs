use causafera_domains::HydrologyResolutionPolicy;
use causafera_geography::{HydrologyBoundaryCondition, HydrologyCellKey, HydrologyGridMetric};
use causafera_observer_api::{
    DeliveryPolicy, ObserverStreamHub, QueryKind, QueryStatus, ScopedWorldSnapshot, StreamError,
    StreamKind, StreamScope,
};
use causafera_observer_wire::{
    ProtocolHandler, WireError, decode_connect_request, decode_field_raster_request, decode_query,
    encode_connect_response, encode_query_response, encode_scoped_field_raster,
    encode_scoped_runtime_summary, encode_stream_envelope,
};
use causafera_runtime::{
    ActiveChunkShape, AddressedExplanation, Durability, DurableSession, ExplanationJob,
    ExplanationQuery, HYDROLOGY_BOOTSTRAP_PARAMETERS_SCHEMA_V1, HYDROLOGY_LIMITS_SCHEMA_V1,
    HydrologyBootstrapParameters, HydrologyConfig, HydrologyForcingSpec, RuntimeConfig,
    RuntimeError,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SimulationTime, SpatialChartId, WaterVolume};
use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroU64};
use std::sync::Arc;
use thiserror::Error;

use crate::history_directory::HistoryDirectory;

const RUNTIME_STREAM_ID: u64 = 1;
const MAX_ADVANCE_TICKS: u64 = 64;
const DEFAULT_ACTORS: u8 = 8;
const DEFAULT_SENSORS: u8 = 2;
const DEFAULT_POPULATION: u64 = 512;
/// How many ticks lie between the checkpoints an explanation replays from. A
/// replayed tick costs far more than a live one, so this bounds the wait.
const CHECKPOINT_INTERVAL: u64 = 16;

/// The chart the session's one chunk block belongs to.
const SESSION_CHART: u64 = 1;
/// Cells in one chunk of the hydrology lattice, which is terrain's 32 x 32.
const HYDROLOGY_CELLS_PER_CHUNK: u16 = 1_024;
/// How often the session's rainfall recurs, and how many events it schedules.
///
/// Close enough together that a viewer sees a second fall without waiting for
/// one, far enough apart that each one's runoff is a distinct thing to watch
/// rather than a permanently wet chart.
const RAIN_INTERVAL_TICKS: u64 = 5;
const RAIN_EVENTS: u64 = 64;

pub struct ObserverSession {
    // Declared before its directory, so that it is closed before the directory
    // is removed.
    runtime: DurableSession,
    protocol: ProtocolHandler,
    streams: ObserverStreamHub,
    /// The world as the last advance saw it. An unaudited session shows what a
    /// tick moved only while the tick runs.
    world: ScopedWorldSnapshot,
    /// Tells the analyses of this session from those of one it replaced.
    identity: Arc<()>,
    _history: Arc<HistoryDirectory>,
}

/// An analysis asked of a session and not yet answered. It answers for the tick
/// it was asked at and needs nothing from the session meanwhile.
pub struct AnalysisJob {
    // Declared before the directory, so that it is closed before the directory
    // is removed.
    job: ExplanationJob,
    session: Arc<()>,
    /// Kept until the job is done, though its session may be reset before.
    _history: Arc<HistoryDirectory>,
}

/// An answered analysis, waiting to be presented by the session it came from.
pub struct Analysis {
    explanation: AddressedExplanation,
    session: Arc<()>,
}

impl AnalysisJob {
    pub fn run(self) -> Result<Analysis, SessionError> {
        let explanation = self
            .job
            .run(&mut || false)?
            .ok_or(SessionError::ExplanationStopped)?;
        Ok(Analysis {
            explanation,
            session: self.session,
        })
    }
}

impl ObserverSession {
    pub fn new(seed: u64) -> Result<Self, SessionError> {
        let history = HistoryDirectory::create()?;
        let mut runtime =
            DurableSession::create(history.path(), session_config(seed), CHECKPOINT_INTERVAL)?;
        // The history goes with the session, so no tick waits for the disk.
        runtime.set_durability(Durability::Group)?;
        let world = runtime.observer_scoped_world_snapshot()?;
        let mut session = Self {
            world,
            runtime,
            protocol: ProtocolHandler::for_continuation(SimulationTime::new(0)),
            streams: ObserverStreamHub::default(),
            identity: Arc::default(),
            _history: Arc::new(history),
        };
        session.refresh_protocol()?;
        Ok(session)
    }

    pub fn connect(&mut self, request: &[u8]) -> Result<Vec<u8>, SessionError> {
        self.refresh_protocol()?;
        let request = decode_connect_request(request)?;
        let response = self.protocol.negotiate(&request)?;
        Ok(encode_connect_response(&response))
    }

    pub fn query(&mut self, request: &[u8]) -> Result<Vec<u8>, SessionError> {
        self.refresh_protocol()?;
        // A raster answer depends on what was asked rather than on when, so it
        // cannot come from the payload cache the other kinds share.
        let query = decode_query(request)?;
        if query.kind == QueryKind::ScopedFieldRaster {
            return self.field_raster(query.request_id, &query.payload);
        }
        Ok(self.protocol.handle_query(request)?)
    }

    /// One chunk of one measured lattice.
    ///
    /// A malformed request is refused as invalid and a chunk outside the active
    /// set as unavailable: the session states which of the two happened rather
    /// than answering an unbounded read.
    fn field_raster(&mut self, request_id: u64, payload: &[u8]) -> Result<Vec<u8>, SessionError> {
        let request = match decode_field_raster_request(payload) {
            Ok(request) => request,
            Err(_) => {
                return Ok(encode_query_response(
                    request_id,
                    QueryStatus::InvalidRequest,
                    Vec::new(),
                )?);
            }
        };
        // A raster that outgrew the response cap is refused here rather than
        // sent: the encoder now checks its own budget, and a lattice that cannot
        // fit is a producer error the client must not have to discover.
        Ok(match self.runtime.observer_scoped_field_raster(&request)? {
            Some(raster) => encode_query_response(
                request_id,
                QueryStatus::Ok,
                encode_scoped_field_raster(&raster),
            )?,
            None => encode_query_response(request_id, QueryStatus::NotAvailable, Vec::new())?,
        })
    }

    pub fn open_runtime_stream(&mut self) -> Result<Vec<u8>, SessionError> {
        self.streams = ObserverStreamHub::default();
        self.streams.subscribe(
            RUNTIME_STREAM_ID,
            StreamScope {
                kind: StreamKind::RuntimeSummary,
                chunk: None,
            },
            DeliveryPolicy::LatestStateWins,
            1,
        )?;
        self.publish_runtime(true)
    }

    pub fn advance(&mut self, ticks: u64) -> Result<Vec<u8>, SessionError> {
        if ticks == 0 || ticks > MAX_ADVANCE_TICKS {
            return Err(SessionError::InvalidAdvance(ticks));
        }
        // Only the last tick is shown, so only it pays for being looked at.
        for _ in 1..ticks {
            self.runtime.advance_tick()?;
        }
        self.world = self.runtime.advance_tick_observed()?;
        self.refresh_protocol()?;
        self.publish_runtime(false)
    }

    pub fn analysis_job(&self) -> Result<AnalysisJob, SessionError> {
        let query = ExplanationQuery::SurfaceLoop { surface: None };
        Ok(AnalysisJob {
            job: self.runtime.explanation_job(query)?,
            session: Arc::clone(&self.identity),
            _history: Arc::clone(&self._history),
        })
    }

    /// Answers `request` with an analysis of this session.
    pub fn present(&mut self, analysis: Analysis, request: &[u8]) -> Result<Vec<u8>, SessionError> {
        if !Arc::ptr_eq(&analysis.session, &self.identity) {
            return Err(SessionError::SessionReplaced);
        }
        let explanation = analysis.explanation;
        self.protocol
            .set_scoped_explanation(&explanation.report, &explanation.event_references())?;
        Ok(self.protocol.handle_query(request)?)
    }

    /// An analysis asked, answered and presented in one call.
    #[cfg(test)]
    fn analyze(&mut self, request: &[u8]) -> Result<Vec<u8>, SessionError> {
        let analysis = self.analysis_job()?.run()?;
        self.present(analysis, request)
    }

    pub fn reset(&mut self, seed: u64) -> Result<Vec<u8>, SessionError> {
        *self = Self::new(seed)?;
        self.open_runtime_stream()
    }

    fn refresh_protocol(&mut self) -> Result<(), SessionError> {
        self.protocol
            .set_scoped_runtime_summary(&self.runtime.observer_scoped_summary()?);
        self.protocol.set_scoped_world_snapshot(&self.world);
        Ok(())
    }

    fn publish_runtime(&mut self, is_snapshot: bool) -> Result<Vec<u8>, SessionError> {
        let summary = self.runtime.observer_scoped_summary()?;
        // A V10 state has neither legacy digest. The payload names it by its
        // continuation root.
        self.streams.publish(
            RUNTIME_STREAM_ID,
            summary.summary.time,
            summary.summary.physical_digest,
            summary.summary.history_digest,
            is_snapshot,
            encode_scoped_runtime_summary(&summary),
        )?;
        let envelope = self
            .streams
            .pop(RUNTIME_STREAM_ID)?
            .ok_or(SessionError::MissingStreamEnvelope)?;
        Ok(encode_stream_envelope(&envelope))
    }
}

fn session_config(seed: u64) -> RuntimeConfig {
    let mut config = RuntimeConfig::new(seed);
    config.actor_count = DEFAULT_ACTORS;
    config.sensor_count = DEFAULT_SENSORS;
    config.bootstrap_population = DEFAULT_POPULATION;
    config.mana_parameters.effect_threshold = 1;
    config.mana_parameters.effect_hysteresis = 0;
    // A chart with one dimension is a strip, not a map. The observer opts into
    // the square block; the default stays a line so no recorded fixture moves.
    config.active_chunk_shape = ActiveChunkShape::Area;
    config.hydrology = session_hydrology();
    config
}

/// The session's water, as declared physical parameters and scheduled forcing.
///
/// This is configuration, not a fixture: every number below is a parameter the
/// bootstrap derives coefficients from, and the rain is the explicit persisted
/// forcing record the domain takes as its only input. Nothing here is a
/// pre-built state, a named body of water, or an authored landscape — the
/// session declares a substrate and a rainfall, and where the water ends up is
/// the solver's answer against the terrain the generator produced.
///
/// The runtime default stays disabled (`RuntimeConfig::new`); this is the
/// desktop shell opting its own session in, so the instrument has a domain to
/// point at. A headless run is unaffected.
fn session_hydrology() -> HydrologyConfig {
    HydrologyConfig {
        enabled: true,
        grid_metrics: [(
            SpatialChartId::new(SESSION_CHART),
            // One square metre of ground per cell, one metre across, one second
            // per tick. A hydrology length is declared here and never inferred
            // from `chunk_extent`, which sizes the mana volume and is not a
            // distance (INV-036, INV-043).
            HydrologyGridMetric::new(nz64(1_000_000), nz64(1_000), nz64(1_000)),
        )]
        .into_iter()
        .collect(),
        bootstrap_parameters: Some(session_hydrology_parameters()),
        forcing_schedule: session_rainfall(),
        // The engine's own resolution field decides the level; the policy states
        // the deepest this session will accept. A level above it refuses the
        // tick rather than clamping, so the ceiling admits what the engine's
        // default policy can actually promote to.
        resolution_policy: HydrologyResolutionPolicy::enabled(4)
            .expect("level four is within the policy range"),
        limits_schema: HYDROLOGY_LIMITS_SCHEMA_V1,
    }
}

/// Substrate parameters, chosen for what the chart should show.
///
/// The surface starts with a thin sheet everywhere, which drains into the
/// low ground of the measured relief within the first few ticks — the opening a
/// viewer sees is water finding its basins rather than an empty chart. Surface
/// head is ground elevation plus ponding depth, so that descent is the solver
/// reading the terrain, not an animation. The subsurface starts above its
/// baseflow threshold so the slow store participates from the beginning, and
/// the transmissivities are set high enough that a tick visibly moves water
/// rather than nudging it. Every rate here is a rate; none of them changes what
/// is conserved.
fn session_hydrology_parameters() -> HydrologyBootstrapParameters {
    HydrologyBootstrapParameters {
        schema_version: HYDROLOGY_BOOTSTRAP_PARAMETERS_SCHEMA_V1,
        // One metre of head over one square metre, in cubic millimetres.
        default_surface_capacity: WaterVolume::new(1_000_000_000),
        default_soil_capacity: WaterVolume::new(400_000_000),
        default_groundwater_capacity: WaterVolume::new(600_000_000),
        // 12 mm standing, 60 mm held in the unsaturated zone, 150 mm below it.
        initial_surface: WaterVolume::new(12_000_000),
        initial_soil: WaterVolume::new(60_000_000),
        initial_groundwater: WaterVolume::new(150_000_000),
        infiltration_rate_mm_per_second: 2,
        percolation_fraction_num: 1,
        percolation_fraction_den: nz32(64),
        specific_yield_num: 1,
        specific_yield_den: nz32(5),
        aquifer_base_offset_mm: -2_500,
        // Below the initial groundwater, so baseflow runs from the first tick
        // and the saturated zone is a store that visibly drains rather than a
        // number that sits still.
        baseflow_threshold: WaterVolume::new(80_000_000),
        baseflow_fraction_num: 1,
        baseflow_fraction_den: nz32(48),
        base_surface_transmissivity_mm3_per_second: 6_000_000,
        base_groundwater_transmissivity_mm3_per_second: 300_000,
        roughness_reference_mm: nz64(50),
        conveyance_capacity: WaterVolume::new(200_000_000),
        conveyance_initial_storage: WaterVolume::ZERO,
        conveyance_inlet_capacity_per_tick: WaterVolume::new(20_000_000),
        conveyance_release_fraction_num: 1,
        conveyance_release_fraction_den: nz32(4),
        // Closed, so the charted extent conserves its own water rather than
        // exporting it across an edge the observer cannot see.
        default_boundary: HydrologyBoundaryCondition::CLOSED,
        chart_overrides: BTreeMap::new(),
        cell_overrides: BTreeMap::new(),
    }
}

/// Recurring rainfall over the origin chunk.
///
/// One chunk rather than the whole block on purpose: water that arrives in one
/// place and then runs out across the chunk seams is the reading that shows the
/// seam behaving like an interior face. Weights are uniform, so allocation is
/// the domain's canonical largest-remainder split and the parts sum to the whole
/// exactly.
fn session_rainfall() -> Vec<HydrologyForcingSpec> {
    let chunk = ChartChunkCoord::new(SpatialChartId::new(SESSION_CHART), ChunkCoord::new(0, 0, 0));
    let targets: Vec<_> = (0..HYDROLOGY_CELLS_PER_CHUNK)
        .map(|ordinal| {
            (
                HydrologyCellKey::new(chunk, ordinal).expect("the ordinal is inside the lattice"),
                nz64(1),
            )
        })
        .collect();
    (0..RAIN_EVENTS)
        .map(|event| HydrologyForcingSpec {
            forcing_id: event,
            // Strictly after the bootstrap tick, which is zero, and the first
            // one soon enough that a session shows water before a viewer has to
            // go looking for the run control.
            scheduled_tick: 2 + event * RAIN_INTERVAL_TICKS,
            targets: targets.clone(),
            // 40 mm of rain over the chunk against 6 mm of demand: enough that
            // the fall itself is visible on the chart as it lands, and enough
            // to run out across the seams into the neighbouring chunks.
            precipitation_volume: WaterVolume::new(
                40_000_000 * u64::from(HYDROLOGY_CELLS_PER_CHUNK),
            ),
            potential_et_volume: WaterVolume::new(6_000_000 * u64::from(HYDROLOGY_CELLS_PER_CHUNK)),
            external_inflow_volume: WaterVolume::ZERO,
        })
        .collect()
}

fn nz32(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("the value is positive")
}

fn nz64(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).expect("the value is positive")
}

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("advance tick count must be between 1 and {MAX_ADVANCE_TICKS}, got {0}")]
    InvalidAdvance(u64),
    #[error("runtime stream produced no envelope")]
    MissingStreamEnvelope,
    #[error(transparent)]
    Runtime(#[from] RuntimeError),
    #[error("the session history directory could not be made: {0}")]
    History(#[from] std::io::Error),
    #[error("the explanation was stopped before it answered")]
    ExplanationStopped,
    #[error("the run was reset while it was being analyzed")]
    SessionReplaced,
    #[error(transparent)]
    Wire(#[from] WireError),
    #[error(transparent)]
    Stream(#[from] StreamError),
}

#[cfg(test)]
mod tests {
    use causafera_explanation::{
        ClaimEvidenceState, HISTORICAL_BOOTSTRAP_RECORD_SCHEMA, HISTORICAL_BOOTSTRAP_WINDOW_SCHEMA,
        NumericClaimValue,
    };
    use causafera_runtime::BOOTSTRAP_STAGE_COUNT;

    use causafera_observer_api::{
        BOOTSTRAP_SUMMARY_SCHEMA_V1, FieldRasterKind, FieldRasterRequest,
        MATERIAL_SURFACE_DELTA_SCHEMA_V4, MAX_MATERIAL_SURFACE_DELTAS, OBSERVER_PROTOCOL_V1,
        ObserverQuery, QueryKind, QueryStatus,
    };
    use causafera_observer_wire::{
        ConnectRequest, decode_connect_response, decode_response, decode_scoped_explanation,
        decode_scoped_field_raster, decode_scoped_runtime_summary, decode_scoped_world_snapshot,
        decode_stream_envelope, encode_connect_request, encode_field_raster_request, encode_query,
    };
    use causafera_types::SimulationTime;

    use super::*;

    /// The session runs the continuation runtime: it offers only what names
    /// events by address (plan P11).
    #[test]
    fn a_session_offers_only_the_views_that_name_events_by_address() {
        let mut session = ObserverSession::new(9).unwrap();
        let connect = session
            .connect(&encode_connect_request(&ConnectRequest {
                supported_versions: vec![1],
                locale: "en-US".into(),
            }))
            .unwrap();
        assert_eq!(
            decode_connect_response(&connect).unwrap().capabilities,
            [
                QueryKind::ScopedFieldRaster as u32,
                QueryKind::ScopedWorldChunks as u32,
                QueryKind::ScopedRuntimeSummary as u32,
                QueryKind::ScopedExplanation as u32,
            ]
        );
    }

    /// The world of the last tick of an advance is shown with what it moved, and
    /// a query between advances does not lose it.
    #[test]
    fn an_advance_shows_what_its_last_tick_moved() {
        let mut session = ObserverSession::new(10).unwrap();
        session.open_runtime_stream().unwrap();
        session.advance(4).unwrap();
        for _ in 0..2 {
            let response =
                decode_response(&session.query(&encode_query(&world_chunks(2))).unwrap()).unwrap();
            let view = decode_scoped_world_snapshot(&response.payload).unwrap();
            assert!(view.audited);
            assert!(!view.world.hydrology_transfer_summaries.is_empty());
        }
    }

    #[test]
    fn session_negotiates_and_streams_real_runtime_snapshots() {
        let mut session = ObserverSession::new(9).unwrap();
        let connect = session
            .connect(&encode_connect_request(&ConnectRequest {
                supported_versions: vec![1],
                locale: "ru-RU".into(),
            }))
            .unwrap();
        let connect = decode_connect_response(&connect).unwrap();
        assert_eq!(connect.selected_version, 1);

        let initial = decode_stream_envelope(&session.open_runtime_stream().unwrap()).unwrap();
        assert!(initial.header.is_snapshot);
        let initial_summary = decode_scoped_runtime_summary(&initial.payload)
            .unwrap()
            .summary;
        assert_eq!(initial_summary.actor_count, u32::from(DEFAULT_ACTORS));
        assert_eq!(
            initial_summary.population_total + u64::from(initial_summary.actor_count),
            DEFAULT_POPULATION
        );

        let delta = decode_stream_envelope(&session.advance(4).unwrap()).unwrap();
        assert!(!delta.header.is_snapshot);
        assert_eq!(delta.header.sequence_number, 1);
        assert_eq!(delta.header.simulation_time, SimulationTime::new(4));
    }

    #[test]
    fn session_exposes_six_bootstrap_receipts() {
        // Given: a real observer session over a production runtime.
        let mut session = ObserverSession::new(9).unwrap();
        let initial = decode_stream_envelope(&session.open_runtime_stream().unwrap()).unwrap();
        let summary = decode_scoped_runtime_summary(&initial.payload)
            .unwrap()
            .summary;
        let bootstrap = &summary.bootstrap;

        // Then: it reports a validated six-stage record, bounded at six.
        assert_eq!(bootstrap.schema_version, BOOTSTRAP_SUMMARY_SCHEMA_V1);
        assert!(bootstrap.complete);
        assert_eq!(bootstrap.stage_count, 6);
        // Compared against the stage count the bootstrap actually runs, not
        // against the cap that produced the list — the cap would agree with a
        // truncated list.
        assert_eq!(bootstrap.receipts.len(), BOOTSTRAP_STAGE_COUNT);
        // The six-summary surface is frozen V1 contract, and this session does
        // run the appended hydrology stage — so the assertion that matters is
        // that the seventh arrives in the separately bounded optional field and
        // leaves the frozen six exactly as a pre-hydrology consumer reads them.
        assert_eq!(bootstrap.stage_count as usize, BOOTSTRAP_STAGE_COUNT);
        let seventh = bootstrap
            .stage_seven
            .as_ref()
            .expect("a hydrology-enabled session runs the appended stage");
        assert_eq!(seventh.stage, BOOTSTRAP_STAGE_COUNT as u64 + 1);
        assert_eq!(bootstrap.world_seed, 9);
        assert_eq!(bootstrap.configured_population, DEFAULT_POPULATION);
        assert_eq!(
            bootstrap.configured_promotion_limit,
            u32::from(DEFAULT_ACTORS)
        );

        // And: the receipts are strictly ordered and chained through the
        // previous stage's completion trace.
        let mut previous: Option<causafera_types::TraceId> = None;
        for (ordinal, receipt) in bootstrap.receipts.iter().enumerate() {
            assert_eq!(receipt.stage, ordinal as u64 + 1);
            assert_eq!(
                receipt.completed_at,
                SimulationTime::new(ordinal as u64 + 1)
            );
            assert_eq!(
                receipt.dependency_traces,
                previous.into_iter().collect::<Vec<_>>()
            );
            previous = Some(receipt.completion_trace);
        }

        // And: every completion trace names an event of the table sent with it.
        let scoped = decode_scoped_runtime_summary(&initial.payload).unwrap();
        for receipt in &bootstrap.receipts {
            assert!(
                scoped.event(receipt.completion_trace).is_some(),
                "receipt trace {:?} must name an event",
                receipt.completion_trace
            );
        }

        // And: the existing population/actor conservation still holds.
        assert_eq!(
            summary.population_total + u64::from(summary.actor_count),
            DEFAULT_POPULATION
        );
    }

    #[test]
    fn session_reset_and_headless_runtime_agree_on_the_bootstrap_record() {
        // Given: a session and a headless runtime over the same configuration.
        let mut session = ObserverSession::new(12).unwrap();
        let headless = causafera_runtime::Runtime::new(session_config(12)).unwrap();
        let record = headless.export_snapshot().unwrap().bootstrap;
        let physical = headless.physical_roots().unwrap().root;
        let observed = |session: &ObserverSession| {
            let summary = session.runtime.observer_scoped_summary().unwrap();
            (
                summary.summary.bootstrap.plan_id,
                session.runtime.physical_roots().unwrap().root,
            )
        };

        // Then: the session is not a separate bootstrap path.
        assert_eq!(observed(&session), (record.plan.id.raw(), physical));

        // And: a reset reproduces the same world rather than a new one, and a
        // different seed produces a different plan identity.
        session.open_runtime_stream().unwrap();
        session.advance(3).unwrap();
        session.reset(12).unwrap();
        assert_eq!(observed(&session), (record.plan.id.raw(), physical));
        session.reset(13).unwrap();
        assert_ne!(observed(&session).0, record.plan.id.raw());
    }

    #[test]
    fn session_bootstrap_explanation_is_supported_and_carries_trace_anchors() {
        // Given: a real observer session over a production runtime.
        let session = ObserverSession::new(11).unwrap();

        // When: the bootstrap record is explained.
        let report = session
            .runtime
            .bootstrap_record_explanation()
            .expect("a validated record must explain")
            .report;

        // Then: it carries typed completeness and window claims backed by the
        // completion traces, with no rendered process name anywhere in the IR.
        // The counts are stated against the plan this session actually runs —
        // the six canonical stages plus the appended hydrology one — rather than
        // as literals that would silently mean something else if a stage moved.
        let stages = BOOTSTRAP_STAGE_COUNT as u64 + 1;
        let claims = &report.frames[0].claims;
        assert_eq!(claims.len(), 2);
        assert_eq!(claims[0].schema, HISTORICAL_BOOTSTRAP_RECORD_SCHEMA);
        assert_eq!(claims[0].evidence_state, ClaimEvidenceState::Supported);
        assert_eq!(claims[0].value, NumericClaimValue::scalar(stages as i64));
        assert_eq!(claims[1].schema, HISTORICAL_BOOTSTRAP_WINDOW_SCHEMA);
        assert_eq!(
            claims[1].value,
            NumericClaimValue::range(0, stages as i64).expect("a canonical stage window")
        );
        assert!(claims[0].evidence_traces.len() >= stages as usize);
        assert!(
            claims[0]
                .evidence_traces
                .windows(2)
                .all(|pair| pair[0] < pair[1])
        );
    }

    #[test]
    fn world_query_contains_real_bounded_chunk_projection() {
        let mut session = ObserverSession::new(10).unwrap();
        let summary = decode_stream_envelope(&session.open_runtime_stream().unwrap()).unwrap();
        let summary = decode_scoped_runtime_summary(&summary.payload)
            .unwrap()
            .summary;
        let response =
            decode_response(&session.query(&encode_query(&world_chunks(2))).unwrap()).unwrap();
        assert_eq!(response.status, QueryStatus::Ok);
        let world = decode_scoped_world_snapshot(&response.payload)
            .unwrap()
            .world;
        assert!(!world.chunks.is_empty());
        assert!(world.chunks.len() <= 9);
        assert_eq!(
            world
                .chunks
                .iter()
                .map(|chunk| chunk.population_total)
                .sum::<u64>(),
            summary.population_total
        );
        assert_eq!(
            summary.population_total + u64::from(summary.actor_count),
            DEFAULT_POPULATION
        );
        assert_eq!(
            world.material_surface_delta_schema_version,
            MATERIAL_SURFACE_DELTA_SCHEMA_V4
        );
        assert!(!world.material_surface_deltas.is_empty());
        assert!(
            world.material_surface_deltas.len() <= MAX_MATERIAL_SURFACE_DELTAS,
            "material-surface observer deltas must remain bounded"
        );
        assert!(
            world
                .material_surface_deltas
                .iter()
                .all(|delta| delta.after_condition >= delta.before_condition)
        );
        assert!(
            world
                .material_surface_deltas
                .iter()
                .all(|delta| delta.contact_trace.is_none())
        );
        session.advance(1).unwrap();
        let contacted =
            decode_response(&session.query(&encode_query(&world_chunks(2))).unwrap()).unwrap();
        let contacted = decode_scoped_world_snapshot(&contacted.payload)
            .unwrap()
            .world;
        assert!(
            contacted
                .material_surface_deltas
                .iter()
                .any(|delta| delta.contact_trace.is_some())
        );
    }

    /// INV-007 across every locale the observer offers, not only the first two it shipped with.
    ///
    /// The payload is compared as well as the digests: a locale must not change the bytes the
    /// session emits, or presentation would have leaked into the observer projection itself.
    #[test]
    fn locale_does_not_change_session_digests() {
        const LOCALES: [&str; 5] = ["en-US", "ru-RU", "zh-Hans", "de-DE", "es-ES"];

        // Given: one session per locale, all from the same seed.
        let mut envelopes = Vec::new();
        for locale in LOCALES {
            let mut session = ObserverSession::new(11).unwrap();
            session
                .connect(&encode_connect_request(&ConnectRequest {
                    supported_versions: vec![1],
                    locale: locale.into(),
                }))
                .unwrap();
            session.open_runtime_stream().unwrap();

            // When: each advances the same number of ticks.
            envelopes.push((
                locale,
                decode_stream_envelope(&session.advance(8).unwrap()).unwrap(),
            ));
        }

        // Then: digests and payload bytes are identical across all of them.
        let (first_locale, first) = &envelopes[0];
        let root = |payload: &[u8]| {
            decode_scoped_runtime_summary(payload)
                .unwrap()
                .continuation_root
        };
        assert_ne!(root(&first.payload), [0; 32]);
        for (locale, envelope) in envelopes.iter().skip(1) {
            assert_eq!(
                root(&first.payload),
                root(&envelope.payload),
                "continuation diverged between {first_locale} and {locale}"
            );
            assert_eq!(
                first.payload, envelope.payload,
                "payload diverged between {first_locale} and {locale}"
            );
        }
    }

    fn world_chunks(request_id: u64) -> ObserverQuery {
        ObserverQuery {
            kind: QueryKind::ScopedWorldChunks,
            ..ObserverQuery::world_chunks(request_id)
        }
    }

    fn raster_query(
        session: &mut ObserverSession,
        request_id: u64,
        request: FieldRasterRequest,
    ) -> causafera_observer_api::ObserverResponse {
        decode_response(
            &session
                .query(&encode_query(&ObserverQuery {
                    kind: QueryKind::ScopedFieldRaster,
                    ..ObserverQuery::field_raster(request_id, encode_field_raster_request(&request))
                }))
                .unwrap(),
        )
        .unwrap()
    }

    fn terrain_request(chunk_x: i32, chunk_y: i32, detail_level: u8) -> FieldRasterRequest {
        FieldRasterRequest {
            chart_id: 1,
            chunk_x,
            chunk_y,
            chunk_z: 0,
            field: FieldRasterKind::TerrainElevation,
            detail_level,
        }
    }

    /// The map's own claim: what it draws is the carrier's lattice, unreduced.
    #[test]
    fn terrain_raster_projects_the_carrier_lattice_and_its_block_means() {
        // Given: a live session with a two-dimensional chart.
        let mut session = ObserverSession::new(21).unwrap();
        session.open_runtime_stream().unwrap();

        // When: the same chunk is requested at every detail level.
        let full = raster_query(&mut session, 1, terrain_request(0, 0, 0));
        let half = raster_query(&mut session, 2, terrain_request(0, 0, 1));
        let quarter = raster_query(&mut session, 3, terrain_request(0, 0, 2));

        // Then: level 0 is the carrier's own 32 x 32 field, and each further
        // level is the block mean of the one above it.
        assert_eq!(full.status, QueryStatus::Ok);
        let full = decode_scoped_field_raster(&full.payload).unwrap();
        assert!(full.generation_event.is_some());
        let full = full.raster;
        assert_eq!((full.edge, full.depth), (32, 1));
        assert_eq!(full.values.len(), 1_024);
        assert_eq!(full.auxiliary.len(), 1_024);

        let half = decode_scoped_field_raster(&half.payload).unwrap().raster;
        assert_eq!((half.edge, half.values.len()), (16, 256));
        for row in 0..16 {
            for column in 0..16 {
                let block = [
                    full.values[row * 2 * 32 + column * 2],
                    full.values[row * 2 * 32 + column * 2 + 1],
                    full.values[(row * 2 + 1) * 32 + column * 2],
                    full.values[(row * 2 + 1) * 32 + column * 2 + 1],
                ];
                assert_eq!(
                    half.values[row * 16 + column],
                    block.iter().sum::<i64>() / 4
                );
            }
        }

        let quarter = decode_scoped_field_raster(&quarter.payload).unwrap().raster;
        assert_eq!((quarter.edge, quarter.values.len()), (8, 64));
    }

    #[test]
    fn mana_raster_projects_the_volume_with_per_cell_provenance() {
        let mut session = ObserverSession::new(22).unwrap();
        session.open_runtime_stream().unwrap();
        session.advance(8).unwrap();

        let response = raster_query(
            &mut session,
            4,
            FieldRasterRequest {
                field: FieldRasterKind::ManaIntensity,
                ..terrain_request(0, 0, 0)
            },
        );

        assert_eq!(response.status, QueryStatus::Ok);
        let scoped = decode_scoped_field_raster(&response.payload).unwrap();
        let raster = &scoped.raster;
        // The configured lattice, projected whole rather than reduced.
        assert_eq!(raster.edge, raster.depth);
        let cells = raster
            .cell_count()
            .expect("a real raster declares a describable lattice");
        assert_eq!(raster.values.len(), cells);
        assert_eq!(scoped.cell_events.len(), cells);
        assert!(raster.values.iter().any(|value| *value > 0));
        assert!(scoped.cell_events.iter().any(Option::is_some));
    }

    #[test]
    fn raster_requests_are_bounded_by_the_active_set_and_the_detail_range() {
        let mut session = ObserverSession::new(23).unwrap();
        session.open_runtime_stream().unwrap();

        // Ground the session never activated is unavailable, not fabricated.
        assert_eq!(
            raster_query(&mut session, 5, terrain_request(48, 0, 0)).status,
            QueryStatus::NotAvailable
        );
        // A detail level outside the contract is a malformed request.
        assert_eq!(
            raster_query(&mut session, 6, terrain_request(0, 0, 7)).status,
            QueryStatus::InvalidRequest
        );
    }

    /// Two dimensions are what makes the chart a map; the shape is the session's
    /// choice, so the session is where it is asserted.
    #[test]
    fn the_observer_session_charts_an_area_rather_than_a_strip() {
        let mut session = ObserverSession::new(24).unwrap();
        session.open_runtime_stream().unwrap();

        let world = decode_scoped_world_snapshot(
            &decode_response(&session.query(&encode_query(&world_chunks(7))).unwrap())
                .unwrap()
                .payload,
        )
        .unwrap()
        .world;

        assert_eq!(world.chunks.len(), 9);
        assert!(world.chunks.iter().any(|chunk| chunk.chunk_y != 0));
        assert!(world.chunks.iter().all(|chunk| chunk.chunk_z == 0));
    }

    #[test]
    fn advance_is_explicitly_bounded() {
        let mut session = ObserverSession::new(12).unwrap();
        session.open_runtime_stream().unwrap();
        assert!(matches!(
            session.advance(MAX_ADVANCE_TICKS + 1),
            Err(SessionError::InvalidAdvance(_))
        ));
    }

    #[test]
    fn live_runtime_material_loop_explanation_distinguishes_absent_and_present_contact() {
        // Given: an observer session backed by the causally bootstrapped production runtime.
        let mut session = ObserverSession::new(13).unwrap();
        session.open_runtime_stream().unwrap();
        let query = ObserverQuery {
            request_id: 9,
            protocol_version: OBSERVER_PROTOCOL_V1,
            kind: QueryKind::ScopedExplanation,
            scope: None,
            payload: Vec::new(),
        };

        // When: the read-only Explanation query runs before and after actor contact.
        let before = decode_response(&session.analyze(&encode_query(&query)).unwrap()).unwrap();
        session.advance(4).unwrap();
        let after = decode_response(&session.analyze(&encode_query(&query)).unwrap()).unwrap();

        // Then: bootstrap claims no actor-contact evidence, while a later live query does.
        assert_eq!(before.status, QueryStatus::Ok);
        let before = decode_scoped_explanation(&before.payload).unwrap().0;
        assert!(
            before.frames[0]
                .claims
                .iter()
                .all(|claim| claim.evidence_traces.is_empty())
        );
        assert_eq!(after.status, QueryStatus::Ok);
        let after = decode_scoped_explanation(&after.payload).unwrap().0;
        assert_eq!(after.frames.len(), 1);
        assert_eq!(after.frames[0].checkpoint_time.raw(), 4);
        assert!(
            after.frames[0]
                .claims
                .iter()
                .any(|claim| claim.schema.raw() == 10 && claim.evidence_traces.len() >= 2)
        );
    }
    #[test]
    fn an_analysis_describes_the_tick_it_was_asked_at_however_far_the_run_has_gone() {
        let mut session = ObserverSession::new(13).unwrap();
        session.open_runtime_stream().unwrap();
        session.advance(4).unwrap();
        let query = encode_query(&ObserverQuery {
            request_id: 9,
            protocol_version: OBSERVER_PROTOCOL_V1,
            kind: QueryKind::ScopedExplanation,
            scope: None,
            payload: Vec::new(),
        });

        let job = session.analysis_job().unwrap();
        session.advance(2).unwrap();
        let analysis = job.run().unwrap();
        let answer = decode_response(&session.present(analysis, &query).unwrap()).unwrap();

        assert_eq!(answer.status, QueryStatus::Ok);
        let report = decode_scoped_explanation(&answer.payload).unwrap().0;
        assert_eq!(report.frames[0].checkpoint_time.raw(), 4);

        let job = session.analysis_job().unwrap();
        session.reset(14).unwrap();
        assert!(matches!(
            session.present(job.run().unwrap(), &query),
            Err(SessionError::SessionReplaced)
        ));
    }
}
