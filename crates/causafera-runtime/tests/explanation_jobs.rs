//! An explanation taken as a job: it owns what it reads, so it answers for the
//! head it was asked at while the session goes on committing ticks.

use std::fs;
use std::path::PathBuf;

use causafera_core::EventAddressV1;
use causafera_runtime::{
    ActiveChunkShape, AddressedExplanation, Durability, DurableSession, ExplanationJob,
    ExplanationQuery, HYDROLOGY_CONSERVATION_EVENT_KIND, MaterialSurfaceId, Runtime, RuntimeConfig,
    RuntimeError, THERMAL_CONSERVATION_EVENT_KIND, hydrology_benchmark_config,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId, WaterVolume};

const INTERVAL: u64 = 3;
const TICKS: u64 = 10;
const LATER: u64 = 7;

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("causafera-explains-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Water, heat and surfaces that nothing touches.
fn watered() -> RuntimeConfig {
    hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true)
}

/// Water that only the forcing moves, over one cell: a batch of few enough
/// transfers to be explained whole.
fn sparse() -> RuntimeConfig {
    let mut config = watered();
    let parameters = config.hydrology.bootstrap_parameters.as_mut().unwrap();
    parameters.initial_surface = WaterVolume::ZERO;
    parameters.initial_soil = WaterVolume::ZERO;
    parameters.initial_groundwater = WaterVolume::ZERO;
    parameters.infiltration_rate_mm_per_second = 0;
    parameters.baseflow_threshold = WaterVolume::ZERO;
    parameters.baseflow_fraction_num = 0;
    parameters.base_surface_transmissivity_mm3_per_second = 0;
    parameters.base_groundwater_transmissivity_mm3_per_second = 0;
    parameters.conveyance_initial_storage = WaterVolume::ZERO;
    parameters.conveyance_inlet_capacity_per_tick = WaterVolume::ZERO;
    config.hydrology.forcing_schedule[0].targets.truncate(1);
    config
}

/// Actors beside surfaces, so that surfaces exchange heat and gate mana.
fn touched() -> RuntimeConfig {
    let mut config = RuntimeConfig::new(981);
    config.actor_count = 1;
    config.sensor_count = 1;
    config.bootstrap_population = 8;
    config.mana_parameters.effect_threshold = 1;
    config.mana_parameters.effect_hysteresis = 0;
    config
}

fn surface(config: RuntimeConfig) -> MaterialSurfaceId {
    let legacy = Runtime::new(config).unwrap();
    legacy.export_snapshot().unwrap().material_surfaces.records[0].id
}

type Answer = Result<Option<AddressedExplanation>, RuntimeError>;

/// The newest event of `kind` in the history, if it has one.
fn newest(session: &DurableSession, kind: u64) -> Option<EventAddressV1> {
    (1..=session.current_time().raw()).rev().find_map(|tick| {
        let watched = session.witnesses(tick, &mut || false).unwrap().unwrap();
        watched
            .witnesses
            .iter()
            .find(|witness| witness.kind.raw() == kind)
            .map(|witness| witness.address)
    })
}

/// The newest exchange of `surface` in the history, if it has one.
fn exchange(session: &DurableSession, surface: MaterialSurfaceId) -> Option<EventAddressV1> {
    (1..=session.current_time().raw()).rev().find_map(|tick| {
        let told = session.evidence(tick, &mut || false).unwrap().unwrap();
        told.evidence
            .material_exchanges
            .iter()
            .find(|held| held.id == surface)
            .map(|held| held.transition)
    })
}

fn queries(session: &DurableSession, surface: MaterialSurfaceId) -> Vec<ExplanationQuery> {
    let chunk = ChartChunkCoord::new(SpatialChartId::new(1), ChunkCoord::new(0, 0, 0));
    let mut asked = vec![
        ExplanationQuery::Water {
            scope: None,
            batch: None,
        },
        ExplanationQuery::Water {
            scope: Some(chunk),
            batch: None,
        },
        ExplanationQuery::Thermal { batch: None },
        ExplanationQuery::SurfaceHeat {
            surface,
            exchange: None,
        },
        ExplanationQuery::SurfaceLoop { surface: None },
        ExplanationQuery::SurfaceLoop {
            surface: Some(surface),
        },
    ];
    if let Some(batch) = newest(session, HYDROLOGY_CONSERVATION_EVENT_KIND) {
        asked.push(ExplanationQuery::Water {
            scope: None,
            batch: Some(batch),
        });
    }
    if let Some(batch) = newest(session, THERMAL_CONSERVATION_EVENT_KIND) {
        asked.push(ExplanationQuery::Thermal { batch: Some(batch) });
    }
    if let Some(exchange) = exchange(session, surface) {
        asked.push(ExplanationQuery::SurfaceHeat {
            surface,
            exchange: Some(exchange),
        });
    }
    asked
}

/// An answer or a refusal, as text so that both compare.
fn text(answer: Answer) -> String {
    format!("{answer:?}")
}

/// The answer the session gives by itself.
fn told(session: &DurableSession, query: ExplanationQuery) -> Answer {
    let cancel = &mut || false;
    match query {
        ExplanationQuery::Water { scope, batch: None } => {
            session.hydrology_explanation(scope, cancel)
        }
        ExplanationQuery::Water {
            scope,
            batch: Some(batch),
        } => session.hydrology_explanation_for_batch(batch, scope, cancel),
        ExplanationQuery::Thermal { batch: None } => {
            session.thermal_conservation_explanation(cancel)
        }
        ExplanationQuery::Thermal { batch: Some(batch) } => {
            session.thermal_conservation_explanation_for_batch(batch, cancel)
        }
        ExplanationQuery::SurfaceHeat {
            surface,
            exchange: None,
        } => session.material_surface_thermal_explanation(surface, cancel),
        ExplanationQuery::SurfaceHeat {
            surface,
            exchange: Some(exchange),
        } => session.material_surface_thermal_explanation_for_event(surface, exchange, cancel),
        ExplanationQuery::SurfaceLoop { surface } => {
            session.material_surface_loop_explanation(surface, cancel)
        }
    }
}

/// Takes every job at one head, moves the session on, and runs them on another
/// thread while it moves further.
fn asked_at_one_head_and_answered_later(session: &mut DurableSession, config: RuntimeConfig) {
    let surface = surface(config);
    let asked = queries(session, surface);
    let expected: Vec<_> = asked
        .iter()
        .map(|&query| {
            let answer = told(session, query);
            // Only a batch of more than one evidence page is refused.
            match &answer {
                Ok(found) => assert!(found.is_some(), "{query:?}"),
                Err(error) => assert!(
                    matches!(error, RuntimeError::HistoryQueryPartial { .. })
                        && matches!(query, ExplanationQuery::Water { batch: Some(_), .. }),
                    "{query:?}: {error}"
                ),
            }
            text(answer)
        })
        .collect();
    let jobs: Vec<ExplanationJob> = asked
        .iter()
        .map(|&query| session.explanation_job(query).unwrap())
        .collect();
    let cancelled = session.explanation_job(asked[0]).unwrap();
    for _ in 0..LATER {
        session.advance_tick().unwrap();
    }

    let worker = std::thread::spawn(move || {
        jobs.iter()
            .map(|job| text(job.run(&mut || false)))
            .collect::<Vec<_>>()
    });
    for _ in 0..LATER {
        session.advance_tick().unwrap();
    }
    let answered = worker.join().unwrap();

    for ((query, expected), found) in asked.iter().zip(&expected).zip(&answered) {
        assert_eq!(found, expected, "{query:?}");
    }
    assert_eq!(cancelled.run(&mut || true).unwrap(), None);
}

#[test]
fn an_explanation_job_answers_for_the_head_it_was_taken_at() {
    for (name, config) in [
        ("watered", watered()),
        ("sparse", sparse()),
        ("touched", touched()),
    ] {
        let directory = Directory::new(name);
        let mut session = DurableSession::create(&directory.0, config.clone(), INTERVAL).unwrap();
        for _ in 0..TICKS {
            session.advance_tick().unwrap();
        }
        // A session that founded its world answers the surface loop from the
        // window it holds; a resumed one replays it.
        asked_at_one_head_and_answered_later(&mut session, config.clone());
        drop(session);
        let mut session = DurableSession::open(&directory.0).unwrap();
        asked_at_one_head_and_answered_later(&mut session, config.clone());
        session.set_durability(Durability::Group).unwrap();
        session.advance_tick().unwrap();
        asked_at_one_head_and_answered_later(&mut session, config);
    }
}

#[test]
fn a_job_about_a_surface_the_world_does_not_have_is_refused_when_taken() {
    let directory = Directory::new("unknown");
    let session = DurableSession::create(&directory.0, watered(), INTERVAL).unwrap();
    assert!(matches!(
        session.explanation_job(ExplanationQuery::SurfaceHeat {
            surface: MaterialSurfaceId::new(
                ChartChunkCoord::new(SpatialChartId::new(1), ChunkCoord::new(999, 0, 0)),
                0,
            ),
            exchange: None,
        }),
        Err(RuntimeError::InvalidSnapshot("unknown material surface"))
    ));
}
