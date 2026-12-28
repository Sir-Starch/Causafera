//! Diagnostics must not change typed state, canonical bytes, or future execution.
use causafera_core::cost_profile::Capture;
use causafera_runtime::{
    ActiveChunkShape, BundleOptions, Runtime, assemble_envelope, hydrology_benchmark_config,
};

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
        for copy in [
            "clone.hydrology.proposal_events",
            "clone.hydrology.after_state",
            "clone.hydrology.forcing",
            "clone.hydrology.resolution",
        ] {
            assert_eq!(report.timings[copy].calls, 1, "{copy}");
        }
        assert!(report.counters["hash.digests"] > 0);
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

#[test]
fn profiling_a_durable_session_counts_storage_work_without_changing_it() {
    let root = std::env::temp_dir().join(format!("causafera-cost-profile-{}", std::process::id()));
    let config = hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true);
    let mut control = Runtime::new(config.clone()).unwrap();
    let capture = Capture::start().unwrap();
    let mut profiled = Runtime::create_bundle(config, &root, BundleOptions::default()).unwrap();
    let actual = profiled.tick().unwrap();
    profiled.save_bundle().unwrap();
    drop(profiled);
    let report = capture.finish().unwrap();
    let capture = Capture::start().unwrap();
    let (resumed, _) = Runtime::open_bundle(&root).unwrap();
    let opened = capture.finish().unwrap();
    // Opening is split into its own phases, none borrowed from construction.
    for phase in [
        "open.current_import",
        "open.replay",
        "open.cache_construction",
    ] {
        assert!(opened.timings.contains_key(phase), "{phase}");
    }
    assert_eq!(actual, control.tick().unwrap());
    assert_eq!(resumed.hydrology_state(), control.hydrology_state());
    for counter in [
        "sql.statements",
        "sql.returned_rows",
        "hash.digests",
        "hash.input_bytes",
        "store.appended_bytes",
        "store.checkpoints",
        "store.checkpoint_bytes",
        "store.snapshot_bytes",
    ] {
        assert!(
            report.counters.get(counter).is_some_and(|value| *value > 0),
            "{counter}"
        );
    }
    assert!(report.timings["clone.history.frame_records"].calls > 0);
    // Construction and save are split into named phases, so neither hides time.
    for phase in [
        "bootstrap.world_state",
        "bootstrap.history",
        "bootstrap.stages",
        "bootstrap.history_commit",
        "bootstrap.exportable_check",
        "save.physical_digest",
        "save.encode_snapshot",
        "store.publish_checkpoint",
        "store.publish_snapshot",
    ] {
        assert!(report.timings.contains_key(phase), "{phase}");
    }
    drop(resumed);
    std::fs::remove_dir_all(&root).unwrap();
}
