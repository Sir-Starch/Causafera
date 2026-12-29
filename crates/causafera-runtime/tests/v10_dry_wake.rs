//! Dry ground costs less, and water that reaches it is not missed.
//!
//! The full-audit session records every demand, including those on cells that
//! hold nothing; the unaudited one leaves them out. Both must keep the same
//! world on every tick, through the arrival of water and its spread.

use causafera_geography::HydrologyCellKey;
use causafera_runtime::{
    ActiveChunkShape, AuditTap, HydrologyBootstrapOverride, Runtime, RuntimeConfig,
    hydrology_benchmark_config,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId, WaterVolume};

fn nine_chunks() -> RuntimeConfig {
    hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true)
}

fn dry() -> RuntimeConfig {
    let mut config = nine_chunks();
    let ground = config.hydrology.bootstrap_parameters.as_mut().unwrap();
    ground.initial_surface = WaterVolume::ZERO;
    ground.initial_soil = WaterVolume::ZERO;
    ground.initial_groundwater = WaterVolume::ZERO;
    ground.conveyance_initial_storage = WaterVolume::ZERO;
    config
}

/// Wet ground in which every fifth cell starts dry and passes nothing sideways.
fn patchy(mut config: RuntimeConfig) -> RuntimeConfig {
    let ground = config.hydrology.bootstrap_parameters.as_mut().unwrap();
    for x in -1..=1 {
        for y in -1..=1 {
            let chunk = ChartChunkCoord::new(SpatialChartId::new(1), ChunkCoord::new(x, y, 0));
            for ordinal in (0..1024).step_by(5) {
                ground.cell_overrides.insert(
                    HydrologyCellKey::new(chunk, ordinal).unwrap(),
                    HydrologyBootstrapOverride {
                        initial_surface: Some(WaterVolume::ZERO),
                        initial_soil: Some(WaterVolume::ZERO),
                        initial_groundwater: Some(WaterVolume::ZERO),
                        base_surface_transmissivity_mm3_per_second: Some(0),
                        ..HydrologyBootstrapOverride::default()
                    },
                );
            }
        }
    }
    config
}

#[test]
fn every_workload_is_moved_the_same_with_and_without_witnesses() {
    for (name, config) in [
        ("wet", nine_chunks()),
        ("patchy", patchy(nine_chunks())),
        // Dry until the forcing of tick 3, then a front spreading from it.
        ("front", dry()),
    ] {
        let mut audited = Runtime::new_continuation(config.clone(), AuditTap::Full).unwrap();
        let mut numeric = Runtime::new_continuation(config, AuditTap::None).unwrap();
        let mut roots = Vec::new();
        for tick in 1..=6 {
            audited.advance_tick().unwrap();
            numeric.advance_tick().unwrap();
            let root = numeric.continuation_root().unwrap();
            assert_eq!(
                root,
                audited.continuation_root().unwrap(),
                "{name}, tick {tick}"
            );
            roots.push(root);
        }
        assert_ne!(roots[1], roots[3], "{name}");
    }
}

/// What a tick did is visible: how much of the world it left alone, and how
/// many transfers actually moved water.
#[test]
fn a_tick_reports_what_it_skipped_and_what_it_moved() {
    let mut runtime = Runtime::new_continuation(dry(), AuditTap::None).unwrap();

    let mut ticks = Vec::new();
    for _ in 1..=4 {
        let capture = causafera_core::cost_profile::Capture::start().unwrap();
        runtime.advance_tick().unwrap();
        ticks.push(capture.finish().unwrap().counters);
    }
    let count = |tick: usize, name: &str| ticks[tick - 1].get(name).copied().unwrap_or(0);

    // Nine chunks of 1024 cells.
    assert_eq!(count(1, "hydrology.cells"), 9 * 1024);
    assert!(count(1, "hydrology.demands_on_empty_donors") > 0);
    // Blocks are grouped from the second tick on, and none of these holds water.
    assert!(count(2, "hydrology.blocks_skipped_empty") > 0);
    assert_eq!(count(2, "hydrology.transfers_moved"), 0);
    // The forcing of tick 3 puts water on two cells, and it starts to move.
    assert!(count(3, "hydrology.transfers_moved") > 0);
}
