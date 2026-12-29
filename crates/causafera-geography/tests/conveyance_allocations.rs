//! A tick settles the conveyance graph into a new one. What that costs the
//! allocator must not depend on how many edges there are.

use std::alloc::{GlobalAlloc, Layout, System};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};

use causafera_geography::{
    HydraulicFraction, HydrologyCellKey, HydrologyConveyanceEdge, HydrologyConveyanceGraph,
    HydrologyEdgeKey,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId, TraceId, WaterVolume};

struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call goes to `System` unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// `rows` rows of one chunk, each a line of edges draining east, and their
/// faces in key order.
fn graph(rows: u8) -> (HydrologyConveyanceGraph, Vec<HydrologyEdgeKey>) {
    let chart = SpatialChartId::new(1);
    let chunk = ChartChunkCoord::new(chart, ChunkCoord::new(0, 0, 0));
    let mut edges = Vec::new();
    let mut keys = Vec::new();
    for y in 0..rows {
        for x in 0..31 {
            let from = HydrologyCellKey::from_local(chunk, x, y).unwrap();
            let to = HydrologyCellKey::from_local(chunk, x + 1, y).unwrap();
            let key = HydrologyEdgeKey::new(from, to).unwrap();
            let edge = HydrologyConveyanceEdge::new(
                key,
                to,
                WaterVolume::new(1),
                WaterVolume::new(100),
                HydraulicFraction::new(1, NonZeroU32::new(2).unwrap()).unwrap(),
                WaterVolume::new(50),
                TraceId::new(1),
                WaterVolume::ZERO,
            );
            edges.push(edge.unwrap());
            keys.push(key);
        }
    }
    keys.sort_unstable();
    (HydrologyConveyanceGraph::new(edges).unwrap(), keys)
}

#[test]
fn settling_a_graph_costs_the_same_allocations_at_any_size() {
    let cost = |rows| {
        let (graph, keys) = graph(rows);
        let before = ALLOCATIONS.load(Ordering::Relaxed);
        let settled = graph
            .settled(
                keys.iter()
                    .map(|key| (*key, WaterVolume::new(2), WaterVolume::new(1))),
            )
            .unwrap();
        let cost = ALLOCATIONS.load(Ordering::Relaxed) - before;
        assert_eq!(settled.len(), keys.len());
        cost
    };
    assert_eq!(cost(1), cost(32));
}
