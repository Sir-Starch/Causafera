//! Substages 5 and 6 — lateral routing of surface water and groundwater.
//!
//! Per-cell values live in flat arrays addressed by a cell's position in
//! canonical order: chunks in key order, then ordinals. Position order is
//! therefore key order, and every "lower key first" rule is a comparison of two
//! positions.

use std::collections::{BTreeMap, BTreeSet};

use causafera_core::{CausalEventDagCause, CausalEventProposalKey};
use causafera_geography::{
    FaceDirection, FluxBoundary, HydraulicSubstrateCell, HydrologyBoundaryCondition,
    HydrologyCarrierKey, HydrologyCellKey, HydrologyEdgeKey, HydrologyExteriorFaceKey,
    HydrologyField, HydrologyFieldSet, HydrologyGridMetric, SURFACE_CELL_COUNT,
};
use causafera_types::{
    ChartChunkCoord, WaterAccumulator, WaterVolume, WaterVolumeError, checked_water_mul,
};

use super::{
    Apportionment, Batch, CellWork, EdgeWorks, PendingExport, Witnessing, bucket_capacity,
    bucket_effect, bucket_slot, bucket_value, cell_bucket_reference, cell_work, edge_effect,
    groundwater_head_mm, set_reference, share_volume, vertical_key,
};
use crate::hydrology::{
    HydrologyBucket, HydrologyCellChange, HydrologyEdgeChange, HydrologyError, HydrologyEventKind,
    HydrologyEventPlan, HydrologyEvolutionRequest, HydrologyOrigin, HydrologyProperty,
    HydrologyResolutionPlan, HydrologyTransferParts, HydrologyTransferReceipt, HydrologyWorkers,
    process, substage,
};

/// How many inflows or transfers one thread takes at a time.
const RECEIVER_PART: usize = 1 << 14;
const FLOW_PART: usize = 1 << 14;

/// Where an accepted lateral transfer lands.
///
/// Ordered, because the receiver reduction groups by destination and the plan's
/// tie-break is `(receiver_key, donor_key, edge_key)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum FlowTarget {
    /// The neighbour's own bucket of the same kind.
    Cell(HydrologyCellKey),
    /// A conveyance edge's storage.
    Edge(HydrologyEdgeKey),
    /// Outside the modelled world, through an open boundary channel.
    Boundary(HydrologyExteriorFaceKey),
}

/// One directed demand across one face, from raw demand to applied transfer.
#[derive(Clone, Debug)]
struct Outflow {
    donor: HydrologyCellKey,
    donor_at: usize,
    /// The face crossed. Interior faces sort before exterior ones because the
    /// carrier variants do, and within each group the order is the plan's
    /// ascending canonical key.
    face: HydrologyCarrierKey,
    target: FlowTarget,
    /// The receiving cell's position. Meaningful only for [`FlowTarget::Cell`].
    receiver_at: usize,
    process_kind: u32,
    raw: u128,
    accepted: u128,
    source_before: WaterVolume,
    source_after: WaterVolume,
    target_before: WaterVolume,
    target_after: WaterVolume,
}

impl Outflow {
    fn new(
        donor: (HydrologyCellKey, usize),
        face: HydrologyCarrierKey,
        target: (FlowTarget, usize),
        process_kind: u32,
        raw: u128,
    ) -> Self {
        Self {
            donor: donor.0,
            donor_at: donor.1,
            face,
            target: target.0,
            receiver_at: target.1,
            process_kind,
            raw,
            accepted: 0,
            source_before: WaterVolume::ZERO,
            source_after: WaterVolume::ZERO,
            target_before: WaterVolume::ZERO,
            target_after: WaterVolume::ZERO,
        }
    }

    /// The canonical order competing demands are reduced and applied in.
    ///
    /// `(donor, face)` is the plan's rule. `process_kind` breaks the one tie it
    /// leaves open: a cell's groundwater lateral outflow and its baseflow can
    /// cross the same face, and two demands with one name would make their
    /// reduction order an accident of insertion.
    fn order(&self) -> (usize, HydrologyCarrierKey, u32) {
        (self.donor_at, self.face, self.process_kind)
    }
}

/// Which of the two lateral channels one routing pass moves.
pub(super) struct RoutingChannel {
    substage_ordinal: u8,
    /// The per-cell settlement event's process identity.
    settlement_process: u32,
    /// A cell-to-cell transfer of this channel's bucket.
    lateral_process: u32,
    /// A transfer of this channel's bucket into a conveyance edge.
    edge_process: u32,
    /// An export through this channel of an open boundary face.
    boundary_process: u32,
    property: HydrologyProperty,
    /// Whether this channel also offers water to a cell's outgoing edge
    /// independently of head, which is what baseflow is.
    baseflow: bool,
}

pub(super) const SURFACE_CHANNEL: RoutingChannel = RoutingChannel {
    substage_ordinal: substage::SURFACE_ROUTING,
    settlement_process: process::SURFACE_ROUTING,
    lateral_process: process::SURFACE_LATERAL,
    edge_process: process::CONVEYANCE_INFLOW,
    boundary_process: process::SURFACE_BOUNDARY_EXPORT,
    property: HydrologyProperty::Surface,
    baseflow: false,
};

pub(super) const GROUNDWATER_CHANNEL: RoutingChannel = RoutingChannel {
    substage_ordinal: substage::GROUNDWATER_ROUTING,
    settlement_process: process::GROUNDWATER_ROUTING,
    lateral_process: process::GROUNDWATER_LATERAL,
    edge_process: process::BASEFLOW,
    boundary_process: process::GROUNDWATER_BOUNDARY_EXPORT,
    property: HydrologyProperty::Groundwater,
    baseflow: true,
};

impl RoutingChannel {
    const fn bucket(&self) -> HydrologyBucket {
        self.property.bucket()
    }

    const fn conductance(&self, ground: &HydraulicSubstrateCell) -> u64 {
        match self.property {
            HydrologyProperty::Groundwater => ground.groundwater_conductance_mm2_per_tick(),
            _ => ground.surface_conductance_mm2_per_tick(),
        }
    }

    const fn boundary(&self, condition: &HydrologyBoundaryCondition) -> FluxBoundary {
        match self.property {
            HydrologyProperty::Groundwater => condition.groundwater,
            _ => condition.surface,
        }
    }

    /// The head this channel drives flow with, in millimetres.
    ///
    /// Surface head is the ponded water's own top surface; groundwater head is
    /// the water table implied by the stored volume and the specific yield. Both
    /// are measured against the same absolute reference as terrain, so a face
    /// between them is a comparison of two elevations and not of two volumes.
    fn head(
        &self,
        metric: HydrologyGridMetric,
        ground: &HydraulicSubstrateCell,
        elevation_mm: i32,
        value: WaterVolume,
    ) -> Result<i128, HydrologyError> {
        match self.property {
            HydrologyProperty::Groundwater => groundwater_head_mm(metric, ground, value),
            _ => Ok(WaterAccumulator::new(i128::from(elevation_mm))
                .add(metric.depth_of(value)?.as_i128())?
                .get()),
        }
    }
}

/// `floor(2 * a * b / (a + b))`, and zero when either endpoint cannot conduct.
///
/// Symmetric, so a face has one conductance whichever side asks. A zero endpoint
/// gives zero rather than the harmonic limit, because ground that cannot pass
/// water does not become passable by being next to ground that can.
fn harmonic_face_conductance(a: u64, b: u64) -> Result<i128, HydrologyError> {
    if a == 0 || b == 0 {
        return Ok(0);
    }
    let product = checked_water_mul(2, checked_water_mul(i128::from(a), i128::from(b))?)?;
    let sum = WaterAccumulator::new(i128::from(a))
        .add(i128::from(b))?
        .get();
    Ok(causafera_types::checked_water_div_floor(product, sum)?)
}

/// How many of the entries that do not land in cells land in edges; they sort
/// before those that leave the world.
fn edge_entries(entries: &[(FlowTarget, usize)]) -> usize {
    entries.partition_point(|(target, _)| matches!(target, FlowTarget::Edge(_)))
}

pub(super) fn target_edge(&(target, _): &(FlowTarget, usize)) -> HydrologyEdgeKey {
    match target {
        FlowTarget::Edge(key) => key,
        _ => unreachable!("the entries were cut to those that land in edges"),
    }
}

/// The resident chunks in key order, which fixes every cell's position.
struct Lattice<'a> {
    chunks: Vec<ChartChunkCoord>,
    fields: Vec<&'a HydrologyField>,
}

impl<'a> Lattice<'a> {
    fn new(state: &'a HydrologyFieldSet) -> Self {
        Self {
            chunks: state.fields().keys().copied().collect(),
            fields: state.fields().values().collect(),
        }
    }

    fn cells(&self) -> usize {
        self.chunks.len() * SURFACE_CELL_COUNT
    }

    /// `None` when the cell's chunk is not resident.
    fn position(&self, cell: HydrologyCellKey) -> Option<usize> {
        let chunk = self.chunks.binary_search(&cell.chunk()).ok()?;
        Some(chunk * SURFACE_CELL_COUNT + usize::from(cell.cell_ordinal()))
    }

    /// [`Self::position`], without the search for a cell of the chunk at
    /// `chunk_at` — which all but the seam neighbours of its cells are.
    fn position_near(&self, chunk_at: usize, cell: HydrologyCellKey) -> Option<usize> {
        if cell.chunk() == self.chunks[chunk_at] {
            Some(chunk_at * SURFACE_CELL_COUNT + usize::from(cell.cell_ordinal()))
        } else {
            self.position(cell)
        }
    }

    fn ground(&self, at: usize) -> &'a HydraulicSubstrateCell {
        &self.fields[at / SURFACE_CELL_COUNT].substrate()[at % SURFACE_CELL_COUNT]
    }
}

/// The buffers one tick's routing passes share, so that neither pass allocates
/// for a cell.
#[derive(Default)]
pub(super) struct RoutingWorkspace {
    /// Each resident cell's volume in this channel, before the pass.
    frozen: Vec<WaterVolume>,
    heads: Vec<i128>,
    /// Whether a conveyance edge leaves the cell.
    drains: Vec<bool>,
    outflows: Vec<Outflow>,
    /// `(target, index into outflows)`, sorted, so one destination's inflows
    /// are a run and runs come in destination order.
    by_target: Vec<(FlowTarget, usize)>,
    weights: Vec<u128>,
    apportionment: Apportionment,
}

/// One lateral routing pass: substage 5 for surface water, substage 6 for
/// groundwater and baseflow.
///
/// Every demand is computed from one frozen state before any of it is applied,
/// so no cell observes another cell's write within the pass. That single property
/// is what makes a chunk seam an ordinary face, a three-cell chain unable to move
/// one unit through two faces, and the result independent of the order the cells
/// happen to be visited in.
#[allow(clippy::too_many_arguments)]
pub(super) fn route<W: Witnessing>(
    batch: &mut Batch<W>,
    work: &mut BTreeMap<ChartChunkCoord, Vec<CellWork>>,
    edges: &mut EdgeWorks,
    state: &HydrologyFieldSet,
    request: &HydrologyEvolutionRequest<'_>,
    plan: &HydrologyResolutionPlan,
    workers: &HydrologyWorkers,
    channel: &RoutingChannel,
    workspace: &mut RoutingWorkspace,
) -> Result<(), HydrologyError> {
    let _cost = causafera_core::cost_profile::span("legacy.hydrology.route");

    let lattice = Lattice::new(state);
    freeze(&lattice, work, request, workers, channel, workspace)?;
    workspace.drains.clear();
    workspace.drains.resize(lattice.cells(), false);
    let parts: Vec<_> = edges.entries().chunks(FLOW_PART).collect();
    let sources = workers.map(&parts, |_, part| {
        Ok::<_, HydrologyError>(
            part.iter()
                .filter_map(|(_, edge)| lattice.position(edge.source))
                .collect::<Vec<_>>(),
        )
    })?;
    for at in sources.into_iter().flatten() {
        workspace.drains[at] = true;
    }

    let refused =
        collect_demands::<W>(&lattice, request, plan, workers, channel, edges, workspace)?;
    batch.transfers += refused;
    causafera_core::cost_profile::count("hydrology.demands_on_empty_donors", refused as u64);
    // The key is unique, so an unstable sort has one possible result.
    workers.sort_unstable_by(&mut workspace.outflows, |left, right| {
        left.order().cmp(&right.order())
    });
    reduce_donors(workspace)?;
    workspace.by_target.clear();
    workspace.by_target.extend(
        workspace
            .outflows
            .iter()
            .enumerate()
            .map(|(index, flow)| (flow.target, index)),
    );
    workers.sort_unstable_by(&mut workspace.by_target, Ord::cmp);
    reduce_receivers(&lattice, edges, workers, channel, workspace)?;
    apply_transfers(batch, work, edges, workers, channel, workspace)?;
    let moved = workspace.outflows.iter().filter(|flow| flow.accepted > 0);
    causafera_core::cost_profile::count("hydrology.transfers_moved", moved.count() as u64);
    emit_routing_events(
        batch, work, edges, request, workers, channel, &lattice, workspace,
    )?;
    Ok(())
}

/// Each resident cell's volume and head in this channel, before anything moves.
fn freeze(
    lattice: &Lattice<'_>,
    work: &BTreeMap<ChartChunkCoord, Vec<CellWork>>,
    request: &HydrologyEvolutionRequest<'_>,
    workers: &HydrologyWorkers,
    channel: &RoutingChannel,
    workspace: &mut RoutingWorkspace,
) -> Result<(), HydrologyError> {
    debug_assert!(work.keys().eq(&lattice.chunks));
    workspace.frozen.clear();
    workspace.frozen.resize(lattice.cells(), WaterVolume::ZERO);
    workspace.heads.clear();
    workspace.heads.resize(lattice.cells(), 0);
    let parts: Vec<_> = work
        .iter()
        .zip(&lattice.fields)
        .zip(workspace.frozen.chunks_mut(SURFACE_CELL_COUNT))
        .zip(workspace.heads.chunks_mut(SURFACE_CELL_COUNT))
        .collect();
    workers.map_owned(parts, |((((chunk, entries), field), frozen), heads)| {
        let metric = request.metrics.get(chunk.chart)?;
        let terrain = request
            .terrain
            .get(chunk)
            .ok_or(HydrologyError::TerrainMissing)?;
        for (ordinal, ground) in field.substrate().iter().enumerate() {
            let value = bucket_value(&entries[ordinal].storage, channel.property);
            frozen[ordinal] = value;
            heads[ordinal] = channel.head(
                metric,
                ground,
                terrain.elevations()[ordinal].millimetres(),
                value,
            )?;
        }
        Ok::<_, HydrologyError>(())
    })?;
    Ok(())
}

/// Every raw demand of one channel, computed from the frozen state.
///
/// A donor holding nothing can give nothing, so its demands on its neighbours
/// move no water and change no one else's share. The witnessed tick records each as a refused
/// transfer; without witnesses only their number is returned, and they are
/// neither listed nor sorted. This is read from the frozen state of this very
/// pass, so water that arrives is seen by the next one.
fn collect_demands<W: Witnessing>(
    lattice: &Lattice<'_>,
    request: &HydrologyEvolutionRequest<'_>,
    plan: &HydrologyResolutionPlan,
    workers: &HydrologyWorkers,
    channel: &RoutingChannel,
    edges: &EdgeWorks,
    workspace: &mut RoutingWorkspace,
) -> Result<usize, HydrologyError> {
    let RoutingWorkspace {
        frozen,
        heads,
        drains,
        outflows,
        ..
    } = workspace;
    let pass = DemandPass {
        lattice,
        request,
        plan,
        channel,
        edges,
        frozen,
        heads,
        drains,
        list_empty_donors: W::ON,
    };
    outflows.clear();
    let mut refused = 0;
    // A chunk reads the frozen state and writes nothing but its own list, so
    // the lists are independent and taken back in chunk order.
    if workers.is_sequential() {
        for chunk_at in 0..lattice.chunks.len() {
            refused += pass.chunk(chunk_at, outflows)?;
        }
    } else {
        let parts = workers.map(&lattice.chunks, |chunk_at, _| {
            let mut part = Vec::new();
            let refused = pass.chunk(chunk_at, &mut part)?;
            Ok::<_, HydrologyError>((part, refused))
        })?;
        for (mut part, part_refused) in parts {
            outflows.append(&mut part);
            refused += part_refused;
        }
    }
    Ok(refused)
}

/// What the demands of a pass are computed from.
struct DemandPass<'a> {
    lattice: &'a Lattice<'a>,
    request: &'a HydrologyEvolutionRequest<'a>,
    plan: &'a HydrologyResolutionPlan,
    channel: &'a RoutingChannel,
    edges: &'a EdgeWorks,
    frozen: &'a [WaterVolume],
    heads: &'a [i128],
    drains: &'a [bool],
    list_empty_donors: bool,
}

impl DemandPass<'_> {
    /// Appends the demands of one chunk's cells, in cell order, and returns how
    /// many demands on empty donors it left out.
    fn chunk(&self, chunk_at: usize, outflows: &mut Vec<Outflow>) -> Result<usize, HydrologyError> {
        let &Self {
            lattice,
            request,
            plan,
            channel,
            edges,
            frozen,
            heads,
            drains,
            list_empty_donors,
        } = self;
        let mut refused = 0;
        let chunk = lattice.chunks[chunk_at];
        let field = lattice.fields[chunk_at];
        let coarse = plan.level(chunk) != 0;
        for (ordinal, ground) in field.substrate().iter().enumerate() {
            let cell = HydrologyCellKey::new(chunk, ordinal as u16)?;
            let here = chunk_at * SURFACE_CELL_COUNT + ordinal;
            let head = heads[here];
            for direction in FaceDirection::ALL {
                let resident = cell.neighbor(direction).and_then(|neighbor| {
                    lattice
                        .position_near(chunk_at, neighbor)
                        .map(|there| (neighbor, there))
                });
                match resident {
                    Some((neighbor, there)) => {
                        // The canonical pair is processed exactly once, from its
                        // low endpoint. Visiting it from both sides would give
                        // one face two demands and move the water twice.
                        if here > there {
                            continue;
                        }
                        // A face internal to one coarse block is not evaluated:
                        // that is where the work reduction comes from. Every
                        // other face — including every block boundary and every
                        // face touching a level-zero cell — stays authoritative
                        // and is computed from its own fine endpoints, so
                        // heterogeneous boundary conductance is never averaged.
                        if coarse && plan.is_internal_face(cell, neighbor)? {
                            continue;
                        }
                        let neighbor_head = heads[there];
                        if neighbor_head == head {
                            continue;
                        }
                        let (donor, receiver) = if head > neighbor_head {
                            ((cell, here), (neighbor, there))
                        } else {
                            ((neighbor, there), (cell, here))
                        };
                        let conductance = harmonic_face_conductance(
                            channel.conductance(ground),
                            channel.conductance(lattice.ground(there)),
                        )?;
                        if conductance == 0 {
                            continue;
                        }
                        let drop = WaterAccumulator::new(heads[donor.1])
                            .sub(heads[receiver.1])?
                            .get();
                        let raw = u128::try_from(checked_water_mul(conductance, drop)?)
                            .map_err(|_| WaterVolumeError::Overflow)?;
                        if raw == 0 {
                            continue;
                        }
                        if !list_empty_donors && frozen[donor.1].is_zero() {
                            // The same refusal of an unrepresentable volume.
                            share_volume(raw)?;
                            refused += 1;
                            continue;
                        }
                        let edge_key = HydrologyEdgeKey::new(cell, neighbor)?;
                        // Surface water enters the face's conveyance edge only
                        // when that edge is directed the way the head already
                        // points. A reverse-head transfer takes the ordinary
                        // surface path rather than reversing a directed channel.
                        let into_edge = !channel.baseflow
                            && drains[donor.1]
                            && edges
                                .get(&edge_key)
                                .is_some_and(|edge| edge.source == donor.0);
                        let (target, process_kind) = if into_edge {
                            (FlowTarget::Edge(edge_key), channel.edge_process)
                        } else {
                            (FlowTarget::Cell(receiver.0), channel.lateral_process)
                        };
                        outflows.push(Outflow::new(
                            donor,
                            HydrologyCarrierKey::Edge(edge_key),
                            (target, receiver.1),
                            process_kind,
                            raw,
                        ));
                    }
                    // No resident neighbour: an exterior face, which must carry
                    // an explicit boundary record. Neither exporting nor
                    // blocking may be assumed here (V13).
                    None => {
                        let face = HydrologyExteriorFaceKey::new(cell, direction);
                        let condition = request
                            .boundaries
                            .get(face)
                            .ok_or(HydrologyError::UnspecifiedBoundaryFace)?;
                        let FluxBoundary::Open {
                            external_head_mm,
                            conductance_mm2_per_tick,
                        } = channel.boundary(&condition)
                        else {
                            continue;
                        };
                        if conductance_mm2_per_tick == 0 {
                            continue;
                        }
                        let drop = WaterAccumulator::new(head)
                            .sub(i128::from(external_head_mm))?
                            .get();
                        if drop <= 0 {
                            continue;
                        }
                        let raw = u128::try_from(checked_water_mul(
                            i128::from(conductance_mm2_per_tick),
                            drop,
                        )?)
                        .map_err(|_| WaterVolumeError::Overflow)?;
                        if raw == 0 {
                            continue;
                        }
                        outflows.push(Outflow::new(
                            (cell, here),
                            HydrologyCarrierKey::ExteriorFace(face),
                            (FlowTarget::Boundary(face), here),
                            channel.boundary_process,
                            raw,
                        ));
                    }
                }
            }

            if !channel.baseflow {
                continue;
            }
            // Baseflow does not read head: it is the aquifer draining into the
            // one channel that leaves the cell. A cell with no outgoing edge
            // retains its groundwater.
            let stored = frozen[here];
            let threshold = ground.baseflow_threshold();
            let excess = if stored > threshold {
                stored.checked_sub(threshold)?
            } else {
                WaterVolume::ZERO
            };
            let requested = ground.baseflow_fraction().apply_to_volume(excess)?;
            if requested.is_zero() {
                continue;
            }
            let Some(edge) = request.conveyance.outgoing(cell) else {
                continue;
            };
            outflows.push(Outflow::new(
                (cell, here),
                HydrologyCarrierKey::Edge(edge.key()),
                (FlowTarget::Edge(edge.key()), here),
                channel.edge_process,
                u128::from(requested.get()),
            ));
        }
        Ok(refused)
    }
}

/// Scale every donor's demands down to what the donor actually owns.
///
/// A donor whose faces jointly ask for more than it holds cannot pay them all.
/// Reducing them proportionally by the largest-remainder rule makes the accepted
/// total exactly the available volume — not one unit more, which would be a
/// source, and not one less, which would be a quantisation sink.
fn reduce_donors(workspace: &mut RoutingWorkspace) -> Result<(), HydrologyError> {
    let RoutingWorkspace {
        frozen,
        outflows,
        weights,
        apportionment,
        ..
    } = workspace;
    for flows in outflows.chunk_by_mut(|left, right| left.donor_at == right.donor_at) {
        let available = u128::from(frozen[flows[0].donor_at].get());
        weights.clear();
        weights.extend(flows.iter().map(|flow| flow.raw));
        let mut total = 0_u128;
        for raw in weights.iter() {
            total = total.checked_add(*raw).ok_or(WaterVolumeError::Overflow)?;
        }
        if total > available {
            let shares = apportionment.apportion(available, weights)?;
            for (flow, &share) in flows.iter_mut().zip(shares) {
                flow.accepted = share;
            }
        } else {
            for flow in flows.iter_mut() {
                flow.accepted = flow.raw;
            }
        }
    }
    Ok(())
}

/// Scale every receiver's already donor-limited inflows down to what it can hold.
///
/// Receiver capacity is read from the frozen state, not from the receiver's
/// post-outflow volume: a receiver that also donates would otherwise accept more
/// or less depending on whether its own outflow had been applied yet, which is
/// exactly the order dependence the frozen substage exists to prevent. Because
/// this pass only lowers already-bounded numbers, one donor pass and one receiver
/// pass satisfy both constraints without iterating.
fn reduce_receivers(
    lattice: &Lattice<'_>,
    edges: &EdgeWorks,
    workers: &HydrologyWorkers,
    channel: &RoutingChannel,
    workspace: &mut RoutingWorkspace,
) -> Result<(), HydrologyError> {
    let RoutingWorkspace {
        frozen,
        outflows,
        by_target,
        ..
    } = workspace;
    let lands = outflows.as_slice();
    let scaled = apportion_runs(
        workers,
        by_target,
        |target, first| {
            Ok(match target {
                FlowTarget::Cell(_) => {
                    let at = lands[first].receiver_at;
                    Some(u128::from(
                        frozen[at]
                            .remaining_below(bucket_capacity(lattice.ground(at), channel.property))
                            .get(),
                    ))
                }
                FlowTarget::Edge(key) => {
                    let edge = &edges[&key];
                    Some(u128::from(
                        edge.storage
                            .remaining_below(edge.capacity)
                            .min(edge.inlet_remaining)
                            .get(),
                    ))
                }
                FlowTarget::Boundary(_) => None,
            })
        },
        |index| lands[index].accepted,
    )?;
    for (index, share) in scaled {
        outflows[index].accepted = share;
    }
    Ok(())
}

/// What each run of inflows to one destination is scaled down to when it asks
/// for more than the destination has room for: `(index, share)` for the
/// entries of those runs. `room` answers `None` for a destination without a
/// bound. No entry is in two runs, so runs are independent.
pub(super) fn apportion_runs(
    workers: &HydrologyWorkers,
    by_target: &[(FlowTarget, usize)],
    room: impl Fn(FlowTarget, usize) -> Result<Option<u128>, HydrologyError> + Sync,
    demand: impl Fn(usize) -> u128 + Sync,
) -> Result<Vec<(usize, u128)>, HydrologyError> {
    let mut parts = Vec::new();
    let mut rest = by_target;
    while !rest.is_empty() {
        let mut end = rest.len().min(RECEIVER_PART);
        while end < rest.len() && rest[end].0 == rest[end - 1].0 {
            end += 1;
        }
        let (part, tail) = rest.split_at(end);
        parts.push(part);
        rest = tail;
    }
    let scaled = workers.map(&parts, |_, part| {
        let mut scaled = Vec::new();
        let mut weights = Vec::new();
        let mut apportionment = Apportionment::default();
        for inflows in part.chunk_by(|left, right| left.0 == right.0) {
            let (target, first) = inflows[0];
            let Some(room) = room(target, first)? else {
                continue;
            };
            weights.clear();
            weights.extend(inflows.iter().map(|&(_, index)| demand(index)));
            let mut total = 0_u128;
            for asked in weights.iter() {
                total = total
                    .checked_add(*asked)
                    .ok_or(WaterVolumeError::Overflow)?;
            }
            if total <= room {
                continue;
            }
            let shares = apportionment.apportion(room, &weights)?;
            scaled.extend(inflows.iter().zip(shares).map(|(&(_, at), &to)| (at, to)));
        }
        Ok::<_, HydrologyError>(scaled)
    })?;
    Ok(scaled.into_iter().flatten().collect())
}

/// Debit every donor, credit every receiver, and record what each transfer did.
///
/// The two passes run in different canonical orders — donors in `(donor, face,
/// process)` order, receivers grouped by destination — so each receipt's
/// before/after pair is the exact step that transfer took, and a receipt whose
/// withdrawal and deposit disagree cannot be produced.
fn apply_transfers<W: Witnessing>(
    batch: &mut Batch<W>,
    work: &mut BTreeMap<ChartChunkCoord, Vec<CellWork>>,
    edges: &mut EdgeWorks,
    workers: &HydrologyWorkers,
    channel: &RoutingChannel,
    workspace: &mut RoutingWorkspace,
) -> Result<(), HydrologyError> {
    let RoutingWorkspace {
        outflows,
        by_target,
        ..
    } = workspace;
    // A chunk's cells give only what its own run of outflows says.
    let mut parts = Vec::with_capacity(work.len());
    let mut rest = outflows.as_mut_slice();
    for (chunk_at, cells) in work.values_mut().enumerate() {
        let end = rest.partition_point(|flow| flow.donor_at < (chunk_at + 1) * SURFACE_CELL_COUNT);
        let (own, tail) = rest.split_at_mut(end);
        parts.push((cells, own));
        rest = tail;
    }
    workers.map_owned(parts, |(cells, flows)| {
        for flow in flows {
            let accepted = share_volume(flow.accepted)?;
            let entry = &mut cells[flow.donor_at % SURFACE_CELL_COUNT];
            let slot = bucket_slot(&mut entry.storage, channel.property);
            flow.source_before = *slot;
            flow.source_after = slot.checked_sub(accepted)?;
            *slot = flow.source_after;
        }
        Ok::<_, HydrologyError>(())
    })?;

    // Cell targets sort before every other and in cell order. Without receipts
    // nothing reads the step each transfer took, so each chunk's cells can take
    // their own inflows apart from the others.
    let in_cells = by_target.partition_point(|(target, _)| matches!(target, FlowTarget::Cell(_)));
    let (to_cells, elsewhere) = by_target.split_at(in_cells);
    let mut recorded = to_cells;
    if !W::ON {
        let flows = outflows.as_slice();
        let mut parts = Vec::with_capacity(work.len());
        let mut rest = to_cells;
        for (chunk_at, cells) in work.values_mut().enumerate() {
            let end = rest.partition_point(|&(_, index)| {
                flows[index].receiver_at < (chunk_at + 1) * SURFACE_CELL_COUNT
            });
            let (own, tail) = rest.split_at(end);
            parts.push((cells, own));
            rest = tail;
        }
        workers.map_owned(parts, |(cells, inflows)| {
            for &(_, index) in inflows {
                let accepted = share_volume(flows[index].accepted)?;
                let entry = &mut cells[flows[index].receiver_at % SURFACE_CELL_COUNT];
                let slot = bucket_slot(&mut entry.storage, channel.property);
                *slot = slot.checked_add(accepted)?;
            }
            Ok::<_, HydrologyError>(())
        })?;
        recorded = &[];
    }
    // So can each edge; only what leaves the world is left to sum in order.
    let mut rest = elsewhere;
    if !W::ON {
        let flows = outflows.as_slice();
        let (to_edges, outside) = elsewhere.split_at(edge_entries(elsewhere));
        edges.map_runs(workers, to_edges, target_edge, |_, edge, inflows| {
            for &(_, index) in inflows {
                let accepted = share_volume(flows[index].accepted)?;
                edge.storage = edge.storage.checked_add(accepted)?;
                edge.inlet_remaining = edge.inlet_remaining.checked_sub(accepted)?;
            }
            Ok(None::<()>)
        })?;
        rest = outside;
    }
    for &(target, index) in recorded.iter().chain(rest) {
        let accepted = share_volume(outflows[index].accepted)?;
        let (before, after) = match target {
            FlowTarget::Cell(cell) => {
                let entry = cell_work(work, cell).expect("a receiver is resident");
                let slot = bucket_slot(&mut entry.storage, channel.property);
                let before = *slot;
                *slot = before.checked_add(accepted)?;
                (before, *slot)
            }
            FlowTarget::Edge(key) => {
                let edge = edges.get_mut(&key).expect("the edge was found by key");
                let before = edge.storage;
                edge.storage = before.checked_add(accepted)?;
                edge.inlet_remaining = edge.inlet_remaining.checked_sub(accepted)?;
                (before, edge.storage)
            }
            // An export leaves the world. Its sink receipt is materialized in
            // substage 8; nothing further is removed there.
            FlowTarget::Boundary(_) => (WaterVolume::ZERO, WaterVolume::ZERO),
        };
        outflows[index].target_before = before;
        outflows[index].target_after = after;
        if matches!(target, FlowTarget::Boundary(_)) {
            batch.boundary_exports = batch.boundary_exports.add_volume(accepted)?;
        }
    }
    Ok(())
}

/// Emit one settlement event per changed cell, one inflow event per receiving
/// edge, and every transfer receipt of one routing pass.
#[allow(clippy::too_many_arguments)]
fn emit_routing_events<W: Witnessing>(
    batch: &mut Batch<W>,
    work: &mut BTreeMap<ChartChunkCoord, Vec<CellWork>>,
    edges: &mut EdgeWorks,
    request: &HydrologyEvolutionRequest<'_>,
    workers: &HydrologyWorkers,
    channel: &RoutingChannel,
    lattice: &Lattice<'_>,
    workspace: &RoutingWorkspace,
) -> Result<(), HydrologyError> {
    let RoutingWorkspace {
        frozen,
        outflows,
        by_target,
        ..
    } = workspace;

    // Every cause is taken from this snapshot, so a sibling settlement in the
    // same substage is never cited: each of them was computed from the frozen
    // state, and citing one another would claim a dependency that the frozen
    // substage specifically does not have.
    let references: Vec<CausalEventDagCause> = work
        .values()
        .filter(|_| W::ON)
        .flatten()
        .map(|entry| cell_bucket_reference(entry, channel.property))
        .collect();
    let edge_references: BTreeMap<HydrologyEdgeKey, CausalEventDagCause> = edges
        .iter()
        .filter(|_| W::ON)
        .map(|(key, edge)| (*key, edge.reference.clone()))
        .collect();

    // Only cells whose bucket actually moved settle. A cell that passed ten units
    // through — ten in, ten out — holds what it started with, so it has no state
    // change to anchor and `CausalEffect` refuses an effect that claims one. Its
    // two transfers are still attributable: the inbound one names the donor's
    // event and the outbound one names the receiver's, so neither is an orphan,
    // and the cell's `last_change` correctly still points at whenever its stored
    // volume last differed.
    let parts: Vec<_> = work
        .iter_mut()
        .zip(frozen.chunks(SURFACE_CELL_COUNT))
        .collect();
    let changed = workers.map_owned(parts, |((chunk, entries), before)| {
        let mut changed = Vec::new();
        for (ordinal, (entry, &before)) in entries.iter_mut().zip(before).enumerate() {
            let after = bucket_value(&entry.storage, channel.property);
            if before != after {
                entry.mark(
                    channel.bucket(),
                    channel.substage_ordinal,
                    channel.settlement_process,
                );
                if W::ON {
                    let cell = HydrologyCellKey::new(*chunk, ordinal as u16)?;
                    changed.push((cell, before, after));
                }
            }
        }
        Ok::<_, HydrologyError>(changed)
    })?;

    // One inflow per edge that actually received, in edge-key order.
    let in_cells = by_target.partition_point(|(target, _)| matches!(target, FlowTarget::Cell(_)));
    let elsewhere = &by_target[in_cells..];
    let edge_inflows = edges.map_runs(
        workers,
        &elsewhere[..edge_entries(elsewhere)],
        target_edge,
        |key, edge, inflows| {
            let mut total = WaterVolume::ZERO;
            for &(_, index) in inflows {
                total = total.checked_add(share_volume(outflows[index].accepted)?)?;
            }
            if total.is_zero() {
                return Ok(None);
            }
            edge.origin = Some(HydrologyOrigin {
                substage: channel.substage_ordinal,
                process_kind: channel.edge_process,
            });
            Ok(Some((key, total)))
        },
    )?;

    let parts: Vec<_> = outflows.chunks(FLOW_PART).collect();
    let counted = workers.map(&parts, |_, part| {
        let mut evaluated = 0_usize;
        let mut exports = Vec::new();
        for flow in *part {
            let requested = share_volume(flow.raw)?;
            let accepted = share_volume(flow.accepted)?;
            if let FlowTarget::Boundary(face) = flow.target {
                // Counted when substage 8 records the sink.
                exports.push(PendingExport {
                    donor: flow.donor,
                    face,
                    bucket: channel.bucket(),
                    process_kind: flow.process_kind,
                    requested,
                    accepted,
                    source_before: flow.source_before,
                    source_after: flow.source_after,
                    event: W::ON
                        .then(|| {
                            vertical_key(
                                channel.substage_ordinal,
                                channel.settlement_process,
                                flow.donor,
                            )
                        })
                        .transpose()?,
                });
            } else {
                requested
                    .checked_sub(accepted)
                    .map_err(|_| HydrologyError::AcceptedExceedsRequested)?;
                evaluated += 1;
            }
        }
        Ok::<_, HydrologyError>((evaluated, exports))
    })?;
    for (evaluated, exports) in counted {
        batch.transfers += evaluated;
        batch.pending_exports.extend(exports);
    }
    if !W::ON {
        return Ok(());
    }

    let mut emitted: BTreeMap<HydrologyCellKey, CausalEventProposalKey> = BTreeMap::new();
    for &(cell, before, after) in changed.iter().flatten() {
        let key = vertical_key(channel.substage_ordinal, channel.settlement_process, cell)?;
        let mut causes: BTreeSet<CausalEventDagCause> = BTreeSet::new();
        let at = lattice.position(cell).expect("a changed cell is resident");
        causes.insert(references[at].clone());
        for direction in FaceDirection::ALL {
            if let Some(neighbor) = cell.neighbor(direction)
                && let Some(there) = lattice.position(neighbor)
            {
                causes.insert(references[there].clone());
            }
        }
        if let Some(edge) = request.conveyance.outgoing(cell) {
            causes.insert(CausalEventDagCause::Existing(edge.last_change()));
        }
        batch.events.push(HydrologyEventPlan {
            key: key.clone(),
            kind: HydrologyEventKind::CellChange,
            coarse_process: None,
            causes: causes.into_iter().collect(),
            effects: vec![bucket_effect(cell, channel.property, before, after)],
        });
        batch.cell_changes.push(HydrologyCellChange {
            cell,
            bucket: channel.bucket(),
            before,
            after,
            settlement_event: key.clone(),
        });
        let entry = cell_work(work, cell).expect("a changed cell is resident");
        set_reference(entry, channel.property, key.clone());
        emitted.insert(cell, key);
    }

    // Each inflow cites the edge's own reference plus the local routing event
    // of the cell the water came from.
    for (edge_key, total) in edge_inflows {
        let edge = edges.get_mut(&edge_key).expect("the edge received water");
        let before = edge.storage.checked_sub(total)?;
        let after = edge.storage;
        let key = CausalEventProposalKey::new(
            channel.substage_ordinal,
            channel.edge_process,
            &HydrologyCarrierKey::Edge(edge_key).encode(),
            0,
        )?;
        let mut causes: BTreeSet<CausalEventDagCause> = BTreeSet::new();
        causes.insert(edge_references[&edge_key].clone());
        if let Some(source_event) = emitted.get(&edge.source) {
            causes.insert(CausalEventDagCause::Local(source_event.clone()));
        }
        batch.events.push(HydrologyEventPlan {
            key: key.clone(),
            kind: HydrologyEventKind::EdgeTransfer,
            coarse_process: None,
            causes: causes.into_iter().collect(),
            effects: vec![edge_effect(edge_key, before, after)],
        });
        batch.edge_changes.push(HydrologyEdgeChange {
            edge: edge_key,
            before,
            after,
            settlement_event: key.clone(),
        });
        edge.reference = CausalEventDagCause::Local(key.clone());
        edge.terminal = Some(key);
    }

    for flow in outflows {
        let requested = share_volume(flow.raw)?;
        let accepted = share_volume(flow.accepted)?;
        let donor_event = emitted.get(&flow.donor).cloned();
        let (target, target_bucket, storage_event) = match flow.target {
            FlowTarget::Boundary(_) => continue,
            FlowTarget::Cell(receiver) => (
                HydrologyCarrierKey::Cell(receiver),
                channel.bucket(),
                emitted.get(&receiver).cloned(),
            ),
            FlowTarget::Edge(edge_key) => (
                HydrologyCarrierKey::Edge(edge_key),
                HydrologyBucket::Conveyance,
                edges[&edge_key].terminal.clone(),
            ),
        };
        batch
            .receipts
            .push(HydrologyTransferReceipt::new(HydrologyTransferParts {
                batch_sequence: batch.batch_sequence,
                tick: batch.tick,
                process_kind: flow.process_kind,
                source: HydrologyCarrierKey::Cell(flow.donor),
                source_bucket: channel.bucket(),
                target,
                target_bucket,
                requested,
                accepted,
                source_before: flow.source_before,
                source_after: flow.source_after,
                target_before: flow.target_before,
                target_after: flow.target_after,
                causal_parents: Vec::new(),
                forcing_origin: None,
                transfer_event: donor_event,
                storage_event,
            })?);
    }
    Ok(())
}
