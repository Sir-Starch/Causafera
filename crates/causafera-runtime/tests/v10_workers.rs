//! How many threads compute a tick is not part of what it computes.

use std::num::NonZeroUsize;

use causafera_runtime::{
    ActiveChunkShape, AuditTap, ChunkRectangle, Runtime, hydrology_benchmark_config,
};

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

#[test]
fn a_large_world_starts_with_several_field_workers_and_a_small_one_with_one() {
    let large = ActiveChunkShape::Rectangle(ChunkRectangle::new(-2, -2, 4, 4).unwrap());
    let available = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    for (shape, expected) in [(ActiveChunkShape::Line, 1), (large, available.min(8))] {
        let config = hydrology_benchmark_config(0, shape, true, true);
        let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();
        assert_eq!(runtime.field_workers().unwrap().get(), expected, "new");
        runtime.advance_tick().unwrap();
        let pages = runtime.continuation_pages().unwrap();
        let resumed = Runtime::from_continuation_pages(&pages).unwrap();
        assert_eq!(resumed.field_workers().unwrap().get(), expected, "resumed");
    }
}
