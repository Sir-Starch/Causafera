//! Lateral routing and conveyance release against a second, deliberately plain implementation, on
//! generated worlds (plan P7).
//!
//! The reference here reads only public types and keeps everything in ordered
//! maps. It shares the two published formulas the engine exposes — the
//! groundwater head and the largest-remainder rule — and no traversal, grouping
//! or storage layout.
//!
//! The pinned digests cover what the reference does not rebuild: events,
//! receipts, causal references and every other field of a proposal. They were
//! recorded from the map-based executor before its workspaces became dense.
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use causafera_domains::{
    HydrologyEvolutionModel, HydrologyResolutionPlan, HydrologySubstageProjection,
    allocate_largest_remainder, groundwater_head_mm, process,
};
use causafera_geography::{
    FaceDirection, FluxBoundary, HydraulicSubstrateCell, HydrologyActiveRegion,
    HydrologyBoundaryCondition, HydrologyBoundaryMap, HydrologyCarrierKey, HydrologyCellKey,
    HydrologyCellState, HydrologyCellStorage, HydrologyConveyanceEdge, HydrologyConveyanceGraph,
    HydrologyEdgeKey, HydrologyExteriorFaceKey, HydrologyField, HydrologyFieldSet,
    SURFACE_CELL_COUNT,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, WaterVolume};
use support::{
    BOOTSTRAP_TRACE, Forcing, Ground, Scenario, field_set, fraction, open_both, terrain_from,
};

/// A seeded counter generator. The worlds have to be the same on every run, or
/// the pinned digests would pin nothing.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn coord(x: i32, y: i32) -> ChartChunkCoord {
    ChartChunkCoord::new(support::chart(), ChunkCoord::new(x, y, 0))
}

/// An L of three chunks, so a seam exists in both directions.
const LAYOUT: [(i32, i32); 3] = [(0, 0), (0, 1), (1, 0)];

struct World {
    state: HydrologyFieldSet,
    scenario: Scenario,
}

fn world(seed: u64) -> World {
    let mut draw = Draw(seed);
    let chunks: Vec<ChartChunkCoord> = LAYOUT.iter().map(|&(x, y)| coord(x, y)).collect();

    // Small capacities beside large conductances, so donors are oversubscribed
    // and receivers fill up.
    let fields = chunks
        .iter()
        .map(|&chunk| {
            let mut cells = Vec::with_capacity(SURFACE_CELL_COUNT);
            let mut substrate = Vec::with_capacity(SURFACE_CELL_COUNT);
            for _ in 0..SURFACE_CELL_COUNT {
                let ground = Ground {
                    surface_capacity: 200_000 + draw.below(2_000_000),
                    soil_capacity: draw.below(500_000),
                    groundwater_capacity: 200_000 + draw.below(1_000_000),
                    infiltration_limit: draw.below(5_000),
                    specific_yield: (1, 2 + draw.below(6) as u32),
                    aquifer_base_mm: -(draw.below(4_000) as i64),
                    baseflow_threshold: draw.below(50_000),
                    baseflow: (draw.below(3) as u32, 3),
                    surface_conductance: draw.below(4) * 30_000,
                    groundwater_conductance: draw.below(3) * 40_000,
                    ..Ground::default()
                };
                let stored = HydrologyCellStorage::new(
                    WaterVolume::new(draw.below(3) * draw.below(100_000)),
                    WaterVolume::new(draw.below(ground.soil_capacity + 1)),
                    WaterVolume::new(draw.below(ground.groundwater_capacity + 1)),
                );
                substrate.push(ground.build());
                cells.push(HydrologyCellState::initial(
                    stored,
                    BOOTSTRAP_TRACE,
                    causafera_core::StateFingerprint::new([0; 32]),
                ));
            }
            HydrologyField::from_parts(chunk, cells, substrate).expect("a full field is valid")
        })
        .collect();
    let state = field_set(fields);

    let resident: BTreeSet<ChartChunkCoord> = chunks.iter().copied().collect();

    let mut exterior = Vec::new();
    for &chunk in &chunks {
        for ordinal in 0..SURFACE_CELL_COUNT {
            let cell = HydrologyCellKey::new(chunk, ordinal as u16).unwrap();
            for direction in FaceDirection::ALL {
                let outside = cell
                    .neighbor(direction)
                    .is_none_or(|next| !resident.contains(&next.chunk()));
                if outside {
                    let condition = if draw.below(4) == 0 {
                        open_both(-(draw.below(500) as i64), draw.below(3) * 20_000)
                    } else {
                        HydrologyBoundaryCondition::CLOSED
                    };
                    exterior.push((HydrologyExteriorFaceKey::new(cell, direction), condition));
                }
            }
        }
    }

    // One outgoing edge per chosen source, toward any resident neighbour.
    let mut edges: BTreeMap<HydrologyEdgeKey, HydrologyConveyanceEdge> = BTreeMap::new();
    let mut sources = BTreeSet::new();
    for _ in 0..600 {
        let chunk = chunks[draw.below(3) as usize];
        let source =
            HydrologyCellKey::new(chunk, draw.below(SURFACE_CELL_COUNT as u64) as u16).unwrap();
        let direction = FaceDirection::ALL[draw.below(4) as usize];
        let Some(outlet) = source.neighbor(direction) else {
            continue;
        };
        if !resident.contains(&outlet.chunk()) {
            continue;
        }
        let key = HydrologyEdgeKey::new(source, outlet).unwrap();
        if edges.contains_key(&key) || !sources.insert(source) {
            continue;
        }
        let capacity = 1_000 + draw.below(100_000);
        let stored = WaterVolume::new(draw.below(capacity));
        edges.insert(
            key,
            HydrologyConveyanceEdge::new(
                key,
                outlet,
                stored,
                WaterVolume::new(capacity),
                fraction(draw.below(5) as u32, 4),
                WaterVolume::new(draw.below(60_000)),
                BOOTSTRAP_TRACE,
                stored,
            )
            .expect("a generated edge is valid"),
        );
    }

    let forcing = (1..=3)
        .map(|id| {
            let mut record = Forcing::new(id, 1)
                .precipitation(draw.below(5_000_000))
                .potential_et(draw.below(1_000_000))
                .external_inflow(draw.below(200_000));
            let mut targets = BTreeSet::new();
            while targets.len() < 64 {
                let chunk = chunks[draw.below(3) as usize];
                targets.insert(
                    HydrologyCellKey::new(chunk, draw.below(SURFACE_CELL_COUNT as u64) as u16)
                        .unwrap(),
                );
            }
            for cell in targets {
                record = record.target(cell, 1 + draw.below(9));
            }
            record.build()
        })
        .collect();

    let heights: Vec<i32> = (0..LAYOUT.len() * SURFACE_CELL_COUNT)
        .map(|_| draw.below(60) as i32)
        .collect();
    let mut scenario = Scenario::new(&[0]).with_forcing(forcing);
    scenario.terrain = LAYOUT
        .iter()
        .enumerate()
        .map(|(index, &(x, y))| {
            let flat = terrain_from(&[x], |_, ordinal| {
                heights[index * SURFACE_CELL_COUNT + usize::from(ordinal)]
            })
            .remove(&support::chunk(x))
            .expect("one chunk was requested");
            (coord(x, y), relocate(&flat, coord(x, y)))
        })
        .collect();
    scenario.active = HydrologyActiveRegion::new(resident.clone(), resident).unwrap();
    scenario.boundaries = HydrologyBoundaryMap::new(exterior).unwrap();
    scenario.conveyance =
        HydrologyConveyanceGraph::new(edges.into_values().collect()).expect("edges are valid");
    if seed % 2 == 1 {
        scenario = scenario.at_level(&[0], 1);
        scenario.resolution = chunks
            .iter()
            .enumerate()
            .map(|(index, &chunk)| {
                let level = [1, 0, 2][index];
                let entry =
                    causafera_geography::HydrologyResolutionState::new(level, BOOTSTRAP_TRACE)
                        .expect("the level is representable");
                (chunk, entry)
            })
            .collect();
        scenario.resolution_policy =
            causafera_domains::HydrologyResolutionPolicy::enabled(2).unwrap();
    }
    World { state, scenario }
}

fn relocate(
    terrain: &causafera_geography::TerrainChunk,
    chunk: ChartChunkCoord,
) -> causafera_geography::TerrainChunk {
    causafera_geography::TerrainChunk::from_fields(
        chunk.chunk,
        terrain.provenance().clone(),
        terrain.elevations().to_vec(),
        terrain.surface_materials().to_vec(),
        terrain.roughness().to_vec(),
    )
    .expect("the fields were already valid")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Channel {
    Surface,
    Groundwater,
}

impl Channel {
    fn value(self, storage: HydrologyCellStorage) -> u64 {
        match self {
            Self::Surface => storage.surface.get(),
            Self::Groundwater => storage.groundwater.get(),
        }
    }

    fn set(self, storage: &mut HydrologyCellStorage, value: u64) {
        match self {
            Self::Surface => storage.surface = WaterVolume::new(value),
            Self::Groundwater => storage.groundwater = WaterVolume::new(value),
        }
    }

    fn capacity(self, ground: &HydraulicSubstrateCell) -> u64 {
        match self {
            Self::Surface => ground.surface_capacity().get(),
            Self::Groundwater => ground.groundwater_capacity().get(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Cell(HydrologyCellKey),
    Edge(HydrologyEdgeKey),
    Outside(HydrologyExteriorFaceKey),
}

/// One routing pass, from the stage before it to the values it must produce.
fn reference_pass(
    world: &World,
    plan: &HydrologyResolutionPlan,
    before: &HydrologySubstageProjection,
    channel: Channel,
) -> HydrologySubstageProjection {
    let World { state, scenario } = world;
    let frozen: BTreeMap<HydrologyCellKey, HydrologyCellStorage> = before
        .cells
        .iter()
        .map(|cell| (cell.key, cell.storage))
        .collect();
    let head = |cell: HydrologyCellKey| -> i128 {
        let metric = scenario.metrics.get(cell.chunk().chart).unwrap();
        let ground = state.ground(cell).unwrap();
        let stored = WaterVolume::new(channel.value(frozen[&cell]));
        match channel {
            Channel::Surface => {
                let elevation = scenario.terrain[&cell.chunk()].elevations()
                    [usize::from(cell.cell_ordinal())]
                .millimetres();
                i128::from(elevation) + metric.depth_of(stored).unwrap().as_i128()
            }
            Channel::Groundwater => groundwater_head_mm(metric, ground, stored).unwrap(),
        }
    };
    let conductance = |ground: &HydraulicSubstrateCell| -> i128 {
        i128::from(match channel {
            Channel::Surface => ground.surface_conductance_mm2_per_tick(),
            Channel::Groundwater => ground.groundwater_conductance_mm2_per_tick(),
        })
    };

    // (donor, face, process) is the order demands are reduced and applied in.
    let mut demands: BTreeMap<(HydrologyCellKey, HydrologyCarrierKey, u32), (Target, u128)> =
        BTreeMap::new();
    for &cell in frozen.keys() {
        let ground = state.ground(cell).unwrap();
        for direction in FaceDirection::ALL {
            match cell.neighbor(direction) {
                Some(next) if state.is_resident(next) => {
                    if cell > next || plan.is_internal_face(cell, next).unwrap() {
                        continue;
                    }
                    let (a, b) = (
                        conductance(ground),
                        conductance(state.ground(next).unwrap()),
                    );
                    let (here, there) = (head(cell), head(next));
                    if a == 0 || b == 0 || here == there {
                        continue;
                    }
                    let (donor, receiver) = if here > there {
                        (cell, next)
                    } else {
                        (next, cell)
                    };
                    let raw = (2 * a * b / (a + b)) * (here - there).abs();
                    if raw == 0 {
                        continue;
                    }
                    let key = HydrologyEdgeKey::new(cell, next).unwrap();
                    let into_edge = channel == Channel::Surface
                        && scenario
                            .conveyance
                            .edge(key)
                            .is_some_and(|edge| edge.source() == donor);
                    let (target, kind) = if into_edge {
                        (Target::Edge(key), process::CONVEYANCE_INFLOW)
                    } else {
                        let kind = match channel {
                            Channel::Surface => process::SURFACE_LATERAL,
                            Channel::Groundwater => process::GROUNDWATER_LATERAL,
                        };
                        (Target::Cell(receiver), kind)
                    };
                    demands.insert(
                        (donor, HydrologyCarrierKey::Edge(key), kind),
                        (target, raw as u128),
                    );
                }
                _ => {
                    let face = HydrologyExteriorFaceKey::new(cell, direction);
                    let condition = scenario.boundaries.get(face).unwrap();
                    let boundary = match channel {
                        Channel::Surface => condition.surface,
                        Channel::Groundwater => condition.groundwater,
                    };
                    let FluxBoundary::Open {
                        external_head_mm,
                        conductance_mm2_per_tick,
                    } = boundary
                    else {
                        continue;
                    };
                    let drop = head(cell) - i128::from(external_head_mm);
                    if drop <= 0 || conductance_mm2_per_tick == 0 {
                        continue;
                    }
                    let kind = match channel {
                        Channel::Surface => process::SURFACE_BOUNDARY_EXPORT,
                        Channel::Groundwater => process::GROUNDWATER_BOUNDARY_EXPORT,
                    };
                    demands.insert(
                        (cell, HydrologyCarrierKey::ExteriorFace(face), kind),
                        (
                            Target::Outside(face),
                            (i128::from(conductance_mm2_per_tick) * drop) as u128,
                        ),
                    );
                }
            }
        }
        if channel == Channel::Groundwater {
            let excess = frozen[&cell]
                .groundwater
                .get()
                .saturating_sub(ground.baseflow_threshold().get());
            let requested = ground
                .baseflow_fraction()
                .apply_to_volume(WaterVolume::new(excess))
                .unwrap();
            if let Some(edge) = scenario.conveyance.outgoing(cell)
                && !requested.is_zero()
            {
                demands.insert(
                    (
                        cell,
                        HydrologyCarrierKey::Edge(edge.key()),
                        process::BASEFLOW,
                    ),
                    (Target::Edge(edge.key()), u128::from(requested.get())),
                );
            }
        }
    }

    let demands: Vec<(HydrologyCellKey, Target, u128)> = demands
        .into_iter()
        .map(|((donor, _, _), (target, raw))| (donor, target, raw))
        .collect();
    let mut accepted: Vec<u128> = demands.iter().map(|demand| demand.2).collect();
    let mut by_donor: BTreeMap<HydrologyCellKey, Vec<usize>> = BTreeMap::new();
    let mut by_target: BTreeMap<Target, Vec<usize>> = BTreeMap::new();
    for (index, &(donor, target, _)) in demands.iter().enumerate() {
        by_donor.entry(donor).or_default().push(index);
        by_target.entry(target).or_default().push(index);
    }
    let scale = |accepted: &mut Vec<u128>, members: &[usize], room: u128| {
        let weights: Vec<u128> = members.iter().map(|&index| accepted[index]).collect();
        if weights.iter().sum::<u128>() > room {
            let shares = allocate_largest_remainder(room, &weights).unwrap();
            for (&index, share) in members.iter().zip(shares) {
                accepted[index] = share;
            }
        }
    };
    for (donor, members) in &by_donor {
        scale(
            &mut accepted,
            members,
            u128::from(channel.value(frozen[donor])),
        );
    }
    let edge_before: BTreeMap<HydrologyEdgeKey, (u64, u64)> = before
        .edges
        .iter()
        .map(|edge| (edge.key, (edge.storage.get(), edge.inlet_remaining.get())))
        .collect();
    for (target, members) in &by_target {
        let room = match target {
            Target::Cell(cell) => channel
                .capacity(state.ground(*cell).unwrap())
                .saturating_sub(channel.value(frozen[cell])),
            Target::Edge(key) => {
                let (stored, inlet) = edge_before[key];
                let capacity = scenario.conveyance.edge(*key).unwrap().capacity().get();
                capacity.saturating_sub(stored).min(inlet)
            }
            Target::Outside(_) => continue,
        };
        scale(&mut accepted, members, u128::from(room));
    }

    let mut after = before.clone();
    after.substage += 1;
    let mut cells: BTreeMap<HydrologyCellKey, HydrologyCellStorage> = frozen.clone();
    let mut edges = edge_before;
    for (index, &(donor, target, _)) in demands.iter().enumerate() {
        let amount = u64::try_from(accepted[index]).unwrap();
        let slot = cells.get_mut(&donor).unwrap();
        let left = channel.value(*slot) - amount;
        channel.set(slot, left);
        match target {
            Target::Cell(cell) => {
                let slot = cells.get_mut(&cell).unwrap();
                let total = channel.value(*slot) + amount;
                channel.set(slot, total);
            }
            Target::Edge(key) => {
                let edge = edges.get_mut(&key).unwrap();
                edge.0 += amount;
                edge.1 -= amount;
            }
            Target::Outside(_) => {
                after.boundary_exports += i128::from(amount);
                after.pending_exports.push(WaterVolume::new(amount));
            }
        }
    }
    for cell in &mut after.cells {
        cell.storage = cells[&cell.key];
    }
    for edge in &mut after.edges {
        let (stored, inlet) = edges[&edge.key];
        edge.storage = WaterVolume::new(stored);
        edge.inlet_remaining = WaterVolume::new(inlet);
    }
    after
}

/// Conveyance release, from the stage before it to the values it must produce.
fn reference_release(
    world: &World,
    before: &HydrologySubstageProjection,
) -> HydrologySubstageProjection {
    let World { state, scenario } = world;
    let graph = &scenario.conveyance;
    let mut cells: BTreeMap<HydrologyCellKey, HydrologyCellStorage> = before
        .cells
        .iter()
        .map(|cell| (cell.key, cell.storage))
        .collect();
    let mut edges: BTreeMap<HydrologyEdgeKey, (u64, u64)> = before
        .edges
        .iter()
        .map(|edge| (edge.key, (edge.storage.get(), edge.inlet_remaining.get())))
        .collect();

    // In source-edge order, which is the tie-break.
    let mut releases: Vec<(HydrologyEdgeKey, Target, u128)> = Vec::new();
    for (&key, &(stored, _)) in &edges {
        let edge = graph.edge(key).unwrap();
        let raw = edge
            .release()
            .apply_to_volume(WaterVolume::new(stored))
            .unwrap()
            .get()
            .min(stored);
        if raw == 0 {
            continue;
        }
        let target = match graph.outgoing(edge.outlet()) {
            Some(downstream) => Target::Edge(downstream.key()),
            None => Target::Cell(edge.outlet()),
        };
        releases.push((key, target, u128::from(raw)));
    }
    let mut by_target: BTreeMap<Target, Vec<usize>> = BTreeMap::new();
    for (index, release) in releases.iter().enumerate() {
        by_target.entry(release.1).or_default().push(index);
    }
    let mut accepted: Vec<u128> = releases.iter().map(|release| release.2).collect();
    for (target, members) in &by_target {
        let room = match target {
            Target::Edge(key) => {
                let (stored, inlet) = edges[key];
                graph
                    .edge(*key)
                    .unwrap()
                    .capacity()
                    .get()
                    .saturating_sub(stored)
                    .min(inlet)
            }
            Target::Cell(cell) => state
                .ground(*cell)
                .unwrap()
                .surface_capacity()
                .get()
                .saturating_sub(cells[cell].surface.get()),
            Target::Outside(_) => unreachable!("a release never leaves the world"),
        };
        let weights: Vec<u128> = members.iter().map(|&index| accepted[index]).collect();
        if weights.iter().sum::<u128>() > u128::from(room) {
            let shares = allocate_largest_remainder(u128::from(room), &weights).unwrap();
            for (&index, share) in members.iter().zip(shares) {
                accepted[index] = share;
            }
        }
    }
    for (index, &(source, target, _)) in releases.iter().enumerate() {
        let amount = u64::try_from(accepted[index]).unwrap();
        edges.get_mut(&source).unwrap().0 -= amount;
        match target {
            Target::Edge(key) => {
                let edge = edges.get_mut(&key).unwrap();
                edge.0 += amount;
                edge.1 -= amount;
            }
            Target::Cell(cell) => {
                let storage = cells.get_mut(&cell).unwrap();
                storage.surface = WaterVolume::new(storage.surface.get() + amount);
            }
            Target::Outside(_) => unreachable!("a release never leaves the world"),
        }
    }

    let mut after = before.clone();
    after.substage += 1;
    for cell in &mut after.cells {
        cell.storage = cells[&cell.key];
    }
    for edge in &mut after.edges {
        let (stored, inlet) = edges[&edge.key];
        edge.storage = WaterVolume::new(stored);
        edge.inlet_remaining = WaterVolume::new(inlet);
    }
    after
}

fn stages(world: &World) -> Vec<HydrologySubstageProjection> {
    let mut stages = Vec::new();
    HydrologyEvolutionModel::propose_observed(&world.state, world.scenario.request(1), |stage| {
        stages.push(stage)
    })
    .expect("a generated world evolves");
    stages
}

#[test]
fn routing_and_release_match_the_reference_solver() {
    for seed in 0..8 {
        let world = world(seed);
        let plan = HydrologyResolutionPlan::build(
            &world.state,
            &world.scenario.boundaries,
            &world.scenario.metrics,
            &world.scenario.resolution,
            world.scenario.resolution_policy,
        )
        .unwrap();
        let stages = stages(&world);
        for (before, channel) in [(3, Channel::Surface), (4, Channel::Groundwater)] {
            let expected = reference_pass(&world, &plan, &stages[before], channel);
            let actual = &stages[before + 1];
            assert_eq!(expected.cells, actual.cells, "seed {seed} cells");
            assert_eq!(expected, *actual, "seed {seed}");
        }
        assert_eq!(
            reference_release(&world, &stages[5]),
            stages[6],
            "seed {seed} conveyance"
        );
    }
}

/// FNV-1a over the `Debug` rendering, so a large value is never held as text.
struct Digest(u64);

impl Write for Digest {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        for byte in text.bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        Ok(())
    }
}

fn digest(value: &impl std::fmt::Debug) -> u64 {
    let mut digest = Digest(0xcbf2_9ce4_8422_2325);
    write!(digest, "{value:?}").expect("hashing cannot fail");
    digest.0
}

#[test]
fn whole_proposals_and_numeric_ticks_are_unchanged() {
    let actual: Vec<(u64, u64)> = (0..4)
        .map(|seed| {
            let world = world(seed);
            let request = || world.scenario.request(1);
            let proposal = HydrologyEvolutionModel::propose(&world.state, request()).unwrap();
            let numeric = HydrologyEvolutionModel::advance(&world.state, request()).unwrap();
            (digest(&proposal), digest(&numeric))
        })
        .collect();
    assert_eq!(actual, PINNED);
}

const PINNED: [(u64, u64); 4] = [
    (11303910277653814821, 5837403071936848834),
    (17789318193741191417, 476898292934595417),
    (10458560880117023656, 4434463896671052086),
    (8026370448267618005, 1375469391686442274),
];

/// The comparison is only worth something if the generated worlds reach the
/// reductions it is meant to compare.
#[test]
fn the_generated_worlds_exercise_every_kind_of_transfer() {
    let mut reduced = 0;
    let mut kinds = BTreeSet::new();
    for seed in 0..8 {
        let world = world(seed);
        let proposal =
            HydrologyEvolutionModel::propose(&world.state, world.scenario.request(1)).unwrap();
        for receipt in proposal.transfer_receipts() {
            kinds.insert(receipt.process_kind());
            reduced += u32::from(receipt.accepted() < receipt.requested());
        }
    }
    for kind in [
        process::SURFACE_LATERAL,
        process::GROUNDWATER_LATERAL,
        process::BASEFLOW,
        process::CONVEYANCE_INFLOW,
        process::CONVEYANCE_RELEASE,
        process::SURFACE_BOUNDARY_EXPORT,
        process::GROUNDWATER_BOUNDARY_EXPORT,
    ] {
        assert!(kinds.contains(&kind), "process {kind} never occurred");
    }
    assert!(reduced > 1_000, "only {reduced} transfers were reduced");
}
