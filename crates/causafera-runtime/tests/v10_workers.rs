//! How many threads compute a tick is not part of what it computes.

use std::num::NonZeroUsize;

use causafera_runtime::{ActiveChunkShape, AuditTap, Runtime, hydrology_benchmark_config};

fn roots(radius: u8, wet: bool, workers: usize) -> Vec<[u8; 32]> {
    let config = hydrology_benchmark_config(radius, ActiveChunkShape::Area, wet, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();
    runtime
        .set_field_workers(NonZeroUsize::new(workers).unwrap())
        .unwrap();
    (0..12)
        .map(|_| {
            runtime.advance_tick().unwrap();
            runtime.continuation_root().unwrap()
        })
        .collect()
}

#[test]
fn the_number_of_field_workers_does_not_change_a_run() {
    for (radius, wet) in [(1, true), (1, false), (2, true)] {
        let expected = roots(radius, wet, 1);
        for workers in [2, 3, 4, 8, 16, 32] {
            assert_eq!(
                roots(radius, wet, workers),
                expected,
                "radius {radius}, wet {wet}, {workers} workers"
            );
        }
    }
}
