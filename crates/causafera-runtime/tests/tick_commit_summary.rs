//! Committing a tick and building its read model are separate costs.
use causafera_core::cost_profile::Capture;
use causafera_runtime::{ActiveChunkShape, AuditTap, Runtime, hydrology_benchmark_config};

#[test]
fn run_ticks_builds_only_the_requested_read_model() {
    let config = hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true);
    let mut runtime = Runtime::new(config).unwrap();
    let capture = Capture::start().unwrap();
    runtime.run_ticks(3).unwrap();
    let report = capture.finish().unwrap();
    assert_eq!(report.timings["runtime.summary"].calls, 1);
}

/// A V10 session has no versioned read model or persisted form yet. Handing
/// out a V9-shaped one would name events that its history never recorded.
#[test]
fn a_continuation_session_refuses_legacy_read_models_before_committing() {
    for tap in [AuditTap::None, AuditTap::Full] {
        let config = hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true);
        let mut runtime = Runtime::new_continuation(config, tap).unwrap();
        let start = runtime.current_time();
        assert!(runtime.tick().is_err(), "tick");
        assert!(runtime.run_ticks(2).is_err(), "run_ticks");
        assert_eq!(runtime.current_time(), start, "nothing was committed");
        assert!(runtime.snapshot().is_err(), "snapshot");
        assert!(runtime.export_snapshot().is_err(), "export");
        assert!(
            runtime.export_snapshot_with_full_history().is_err(),
            "full export"
        );
        assert!(runtime.export_bounded_envelope().is_err(), "envelope");
        assert!(runtime.history_reader().is_err(), "history");
        assert!(runtime.observer_world_snapshot().is_err(), "observer");
        assert!(
            runtime.observer_hydrology_explanation(None).is_err(),
            "explanation"
        );
    }
}
