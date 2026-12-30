//! A V10 tick computes the same whatever the threads are given: how many of
//! them, how much at once, and in which order (plan P8).

use std::num::NonZeroUsize;

use causafera_runtime::{ActiveChunkShape, AuditTap, Runtime, hydrology_benchmark_config};

/// The root after every tick, and the witnesses of one more.
fn observed(schedule: Option<(usize, usize, bool)>) -> (Vec<[u8; 32]>, String) {
    let config = hydrology_benchmark_config(2, ActiveChunkShape::Area, true, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();
    if let Some((threads, part, reversed)) = schedule {
        runtime
            .stress_field_workers(
                NonZeroUsize::new(threads).unwrap(),
                NonZeroUsize::new(part).unwrap(),
                reversed,
            )
            .unwrap();
    } else {
        runtime.set_field_workers(NonZeroUsize::MIN).unwrap();
    }
    let roots = (0..6)
        .map(|_| {
            runtime.advance_tick().unwrap();
            runtime.continuation_root().unwrap()
        })
        .collect();
    let witnessed = format!("{:?}", runtime.advance_tick_witnessed().unwrap());
    (roots, witnessed)
}

#[test]
fn neither_part_size_nor_input_order_reaches_a_result() {
    let reference = observed(None);
    for schedule in [
        (1, 1 << 14, true),
        (1, 7, false),
        (4, 1, false),
        (4, 7, true),
        (8, 977, true),
        (3, 1 << 30, false),
        (2, 100, true),
        (16, 4096, false),
        (32, 64, true),
    ] {
        let seen = observed(Some(schedule));
        assert!(seen.0 == reference.0, "roots differ under {schedule:?}");
        assert!(seen.1 == reference.1, "witnesses differ under {schedule:?}");
    }
}
