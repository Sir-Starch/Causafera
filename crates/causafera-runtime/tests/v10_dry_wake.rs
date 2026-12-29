//! A dry world does less work, and water that reaches it is not missed.
//!
//! The full-audit session records every demand, including those on cells that
//! hold nothing; the unaudited one leaves them out. Both must keep the same
//! world on every tick, through the arrival of water and its spread.

use causafera_runtime::{ActiveChunkShape, AuditTap, Runtime, hydrology_benchmark_config};
use causafera_types::WaterVolume;

#[test]
fn water_arriving_in_a_dry_world_is_moved_the_same_with_and_without_witnesses() {
    let mut config = hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true);
    let ground = config.hydrology.bootstrap_parameters.as_mut().unwrap();
    ground.initial_surface = WaterVolume::ZERO;
    ground.initial_soil = WaterVolume::ZERO;
    ground.initial_groundwater = WaterVolume::ZERO;
    ground.conveyance_initial_storage = WaterVolume::ZERO;

    let mut audited = Runtime::new_continuation(config.clone(), AuditTap::Full).unwrap();
    let mut numeric = Runtime::new_continuation(config, AuditTap::None).unwrap();
    let mut roots = Vec::new();
    for tick in 1..=8 {
        audited.advance_tick().unwrap();
        numeric.advance_tick().unwrap();
        let root = numeric.continuation_root().unwrap();
        assert_eq!(root, audited.continuation_root().unwrap(), "tick {tick}");
        roots.push(root);
    }
    // The forcing is scheduled for tick 3, so the comparison crosses its arrival.
    assert_ne!(roots[1], roots[3]);
}

/// What a tick did is visible: how much of the world it left alone, and how
/// many transfers actually moved water.
#[test]
fn a_tick_reports_what_it_skipped_and_what_it_moved() {
    let mut config = hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true);
    let ground = config.hydrology.bootstrap_parameters.as_mut().unwrap();
    ground.initial_surface = WaterVolume::ZERO;
    ground.initial_soil = WaterVolume::ZERO;
    ground.initial_groundwater = WaterVolume::ZERO;
    ground.conveyance_initial_storage = WaterVolume::ZERO;
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();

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
