//! A session may name the chunks it simulates as a rectangle of its chart.

use causafera_persistence::Page;
use causafera_runtime::{
    ActiveChunkShape, AuditTap, ChunkRectangle, Runtime, RuntimeConfig, RuntimeError,
    SECTION_RUNTIME_RECIPE, hydrology_benchmark_config,
};

fn wet(shape: ActiveChunkShape, radius: u8) -> RuntimeConfig {
    hydrology_benchmark_config(radius, shape, true, true)
}

fn rectangle(min_x: i32, min_y: i32, width: u16, height: u16) -> ActiveChunkShape {
    ActiveChunkShape::Rectangle(ChunkRectangle::new(min_x, min_y, width, height).unwrap())
}

fn advanced(config: RuntimeConfig, ticks: u64) -> Runtime {
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();
    for _ in 0..ticks {
        runtime.advance_tick().unwrap();
    }
    runtime
}

/// Every page but the recipe's, which names how the chunks were asked for.
fn state_pages(runtime: &Runtime) -> Vec<Page> {
    runtime
        .continuation_pages()
        .unwrap()
        .into_iter()
        .filter(|page| page.key.domain_schema != u32::from(SECTION_RUNTIME_RECIPE))
        .collect()
}

#[test]
fn a_centred_rectangle_is_the_area_it_describes() {
    let area = advanced(wet(ActiveChunkShape::Area, 1), 5);
    let named = advanced(wet(rectangle(-1, -1, 3, 3), 0), 5);
    assert!(state_pages(&area) == state_pages(&named));
    // Not because pages ignore the chunk set.
    let shorter = advanced(wet(rectangle(-1, -1, 3, 2), 0), 5);
    assert!(state_pages(&area) != state_pages(&shorter));
}

#[test]
fn an_off_centre_rectangle_across_negative_coordinates_resumes_to_the_same_root() {
    let config = wet(rectangle(-3, -1, 4, 2), 0);
    let mut runtime = advanced(config, 4);
    let pages = runtime.continuation_pages().unwrap();
    let mut resumed = Runtime::from_continuation_pages(&pages).unwrap();
    runtime.advance_tick().unwrap();
    resumed.advance_tick().unwrap();
    assert_eq!(
        resumed.continuation_root().unwrap(),
        runtime.continuation_root().unwrap()
    );
}

/// The legacy envelope is 128 hydrology chunks and 256 bootstrap targets.
#[test]
fn a_rectangle_may_be_larger_than_a_legacy_history_can_hold() {
    let mut runtime = advanced(wet(rectangle(-10, -7, 20, 15), 0), 1);
    let pages = runtime.continuation_pages().unwrap();
    let mut resumed = Runtime::from_continuation_pages(&pages).unwrap();
    runtime.advance_tick().unwrap();
    resumed.advance_tick().unwrap();
    assert_eq!(
        resumed.continuation_root().unwrap(),
        runtime.continuation_root().unwrap()
    );
}

#[test]
fn a_rectangle_is_refused_where_it_cannot_be_honoured() {
    assert!(ChunkRectangle::new(0, 0, 0, 4).is_err());
    assert!(ChunkRectangle::new(0, 0, 33, 32).is_err());
    assert!(ChunkRectangle::new(i32::MAX, 0, 1, 1).is_err());
    assert!(ChunkRectangle::new(0, i32::MIN, 1, 1).is_err());

    // The radius describes a centred shape; beside a rectangle it says nothing.
    let with_radius = Runtime::new_continuation(wet(rectangle(0, 0, 2, 2), 1), AuditTap::None);
    assert!(matches!(
        with_radius.err(),
        Some(RuntimeError::InvalidActiveRegion(_))
    ));
    // No legacy format records one.
    assert!(matches!(
        Runtime::new(wet(rectangle(0, 0, 2, 2), 0)).err(),
        Some(RuntimeError::InvalidActiveRegion(_))
    ));
}
