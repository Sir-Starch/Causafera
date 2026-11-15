//! Diagnostics must not change typed state, canonical bytes, or future execution.
use causafera_core::cost_profile::Capture;
use causafera_runtime::{ActiveChunkShape, Runtime, assemble_envelope, hydrology_benchmark_config};

#[test]
fn profiling_preserves_each_tick_and_encoded_legacy_snapshot() {
    let config = hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true);
    let mut control = Runtime::new(config.clone()).unwrap();
    let mut profiled = Runtime::new(config).unwrap();
    for _ in 0..3 {
        let expected = control.tick().unwrap();
        let capture = Capture::start().unwrap();
        let actual = profiled.tick().unwrap();
        let report = capture.finish().unwrap();
        assert_eq!(actual, expected);
        assert_eq!(profiled.hydrology_state(), control.hydrology_state());
        assert!(report.counters["hydrology.proposal_events"] > 0);
        assert_eq!(report.timings["runtime.tick"].calls, 1);
        assert_eq!(report.timings["dag.commit"].calls, 1);
        assert!(report.timings["history.stage_evidence"].calls > 0);
        assert!(report.timings["history.validate_records"].calls > 0);
        let bytes = |runtime: &Runtime| {
            assemble_envelope(&runtime.export_snapshot_with_full_history().unwrap())
                .unwrap()
                .encode()
                .unwrap()
        };
        assert_eq!(bytes(&profiled), bytes(&control));
    }
    // A later unprofiled step catches accidentally consumed RNG/counters.
    assert_eq!(profiled.tick().unwrap(), control.tick().unwrap());
}
