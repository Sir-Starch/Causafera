//! Substage 7 — conveyance release.

use std::collections::{BTreeMap, BTreeSet};

use causafera_core::{CausalEventDagCause, CausalEventProposalKey};
use causafera_geography::{
    HydrologyCarrierKey, HydrologyCellKey, HydrologyEdgeKey, HydrologyFieldSet,
};
use causafera_types::{ChartChunkCoord, WaterVolume};

use super::routing::{FlowTarget, apportion_runs, target_edge};
use super::{
    Batch, CellWork, EdgeWorks, Witnessing, bucket_effect, cell_work, edge_effect, set_reference,
    share_volume,
};
use crate::hydrology::{
    HydrologyBucket, HydrologyCellChange, HydrologyEdgeChange, HydrologyError, HydrologyEventKind,
    HydrologyEventPlan, HydrologyEvolutionRequest, HydrologyOrigin, HydrologyProperty,
    HydrologyTransferParts, HydrologyTransferReceipt, HydrologyWorkers, process, substage,
};

/// How many edges or releases one thread takes at a time.
const PART: usize = 1 << 14;

/// The process a target's settlement is recorded under.
const SETTLED: HydrologyOrigin = HydrologyOrigin {
    substage: substage::CONVEYANCE_ROUTING,
    process_kind: process::CONVEYANCE_SETTLEMENT,
};

/// One edge's release through a tick.
struct Release {
    source: HydrologyEdgeKey,
    /// Positions in key order of the source edge and, for an edge target,
    /// of the target.
    source_at: usize,
    target_at: usize,
    target: FlowTarget,
    raw: u128,
    accepted: u128,
    source_before: WaterVolume,
    source_after: WaterVolume,
    target_before: WaterVolume,
    target_after: WaterVolume,
}

/// Substage 7 — release stored conveyance water toward each edge's outlet.
///
/// Every release is computed from the complete frozen pre-release edge state, so
/// water that arrived this tick cannot leave again in the same tick and a chain
/// of edges cannot cascade. A flat or closed depression simply keeps its storage.
pub(super) fn substage_conveyance<W: Witnessing>(
    batch: &mut Batch<W>,
    work: &mut BTreeMap<ChartChunkCoord, Vec<CellWork>>,
    edges: &mut EdgeWorks,
    state: &HydrologyFieldSet,
    request: &HydrologyEvolutionRequest<'_>,
    workers: &HydrologyWorkers,
) -> Result<(), HydrologyError> {
    let _cost = causafera_core::cost_profile::span("legacy.hydrology.substage_conveyance");

    // Built in ascending source edge key: the plan's tie-break for equal
    // remainders when several edges compete for one downstream capacity.
    // The work holds the graph's edges in the graph's order.
    let held = edges.entries();
    let parts: Vec<_> = held.chunks(PART).collect();
    let releases = workers.map(&parts, |part_at, part| {
        let mut releases = Vec::new();
        for (source_at, (key, edge)) in (part_at * PART..).zip(part.iter()) {
            let stored = edge.storage;
            let raw = edge.release.apply_to_volume(stored)?.min(stored);
            if raw.is_zero() {
                continue;
            }
            // The outlet's own outgoing edge continues the channel; a local
            // minimum spills onto the outlet cell's surface instead.
            let (target, target_at) = match request.conveyance.downstream(source_at) {
                Some(at) => (FlowTarget::Edge(held[at].0), at),
                None => (FlowTarget::Cell(edge.outlet), 0),
            };
            releases.push(Release {
                source: *key,
                source_at,
                target_at,
                target,
                raw: u128::from(raw.get()),
                accepted: u128::from(raw.get()),
                source_before: WaterVolume::ZERO,
                source_after: WaterVolume::ZERO,
                target_before: WaterVolume::ZERO,
                target_after: WaterVolume::ZERO,
            });
        }
        Ok::<_, HydrologyError>(releases)
    })?;
    let mut releases: Vec<Release> = releases.into_iter().flatten().collect();

    // `(target, index into releases)`, so one destination's inflows are a run.
    let mut by_target: Vec<(FlowTarget, usize)> = releases
        .iter()
        .enumerate()
        .map(|(index, release)| (release.target, index))
        .collect();
    // No two entries are equal, so the sort has one possible result.
    workers.sort_unstable_by(&mut by_target, Ord::cmp);

    // Room is read before anything moves, so it is the frozen room.
    let asked = releases.as_slice();
    let scaled = {
        let cells: &BTreeMap<ChartChunkCoord, Vec<CellWork>> = work;
        let held = edges.entries();
        apportion_runs(
            workers,
            &by_target,
            |target, first| {
                Ok(match target {
                    FlowTarget::Edge(_) => {
                        let edge = &held[asked[first].target_at].1;
                        Some(u128::from(
                            edge.storage
                                .remaining_below(edge.capacity)
                                .min(edge.inlet_remaining)
                                .get(),
                        ))
                    }
                    FlowTarget::Cell(cell) => {
                        let ground = state
                            .ground(cell)
                            .ok_or(HydrologyError::ForcingTargetNotResident)?;
                        let entry = &cells[&cell.chunk()][usize::from(cell.cell_ordinal())];
                        Some(u128::from(
                            entry
                                .storage
                                .surface
                                .remaining_below(ground.surface_capacity())
                                .get(),
                        ))
                    }
                    FlowTarget::Boundary(_) => None,
                })
            },
            |index| asked[index].accepted,
        )?
    };
    for (index, share) in scaled {
        releases[index].accepted = share;
    }

    debit_sources(edges, workers, &mut releases)?;
    if !W::ON {
        credit_apart(work, edges, workers, &releases, &by_target)?;
        for release in &releases {
            batch.evaluate(share_volume(release.raw)?, share_volume(release.accepted)?)?;
        }
        return Ok(());
    }

    // The net change each receiver settles, captured as it happens: the first
    // credit's `before` and the last credit's `after`. In target order.
    let mut settled: Vec<(FlowTarget, WaterVolume, WaterVolume)> = Vec::new();
    for &(target, index) in &by_target {
        let accepted = share_volume(releases[index].accepted)?;
        let (before, after) = match target {
            FlowTarget::Edge(_) => {
                let edge = edges.at_mut(releases[index].target_at);
                let before = edge.storage;
                edge.storage = before.checked_add(accepted)?;
                edge.inlet_remaining = edge.inlet_remaining.checked_sub(accepted)?;
                (before, edge.storage)
            }
            FlowTarget::Cell(cell) => {
                let entry = cell_work(work, cell).expect("an outlet is resident");
                let before = entry.storage.surface;
                entry.storage.surface = before.checked_add(accepted)?;
                (before, entry.storage.surface)
            }
            FlowTarget::Boundary(_) => continue,
        };
        releases[index].target_before = before;
        releases[index].target_after = after;
        match settled.last_mut() {
            Some(last) if last.0 == target => last.2 = after,
            _ => settled.push((target, before, after)),
        }
    }
    // A target that ends where it began has nothing to anchor, which includes
    // one every competitor was refused by.
    for &(target, before, after) in &settled {
        if before == after {
            continue;
        }
        match target {
            FlowTarget::Edge(key) => {
                let edge = edges.get_mut(&key).expect("the edge exists");
                edge.origin = Some(SETTLED);
            }
            FlowTarget::Cell(cell) => {
                let entry = cell_work(work, cell).expect("an outlet is resident");
                entry.mark(
                    HydrologyBucket::Surface,
                    SETTLED.substage,
                    SETTLED.process_kind,
                );
            }
            FlowTarget::Boundary(_) => {}
        }
    }
    for release in &releases {
        batch.evaluate(share_volume(release.raw)?, share_volume(release.accepted)?)?;
    }

    // Causes come from the pre-release snapshot for the same reason the lateral
    // passes snapshot theirs: the allocation depended on what every competitor
    // was holding before any of them released.
    let pre_release_edge_refs: BTreeMap<HydrologyEdgeKey, CausalEventDagCause> = edges
        .iter()
        .map(|(key, edge)| (*key, edge.reference.clone()))
        .collect();
    let mut pre_release_cell_refs: BTreeMap<HydrologyCellKey, CausalEventDagCause> =
        BTreeMap::new();
    for (chunk, entries) in work.iter() {
        for (ordinal, entry) in entries.iter().enumerate() {
            let cell = HydrologyCellKey::new(*chunk, ordinal as u16)?;
            pre_release_cell_refs.insert(cell, entry.surface_ref.clone());
        }
    }

    let mut allocation_events: BTreeMap<FlowTarget, Vec<CausalEventProposalKey>> = BTreeMap::new();
    for release in &releases {
        if release.accepted == 0 {
            continue;
        }
        let key = CausalEventProposalKey::new(
            substage::CONVEYANCE_ROUTING,
            process::CONVEYANCE_RELEASE,
            &HydrologyCarrierKey::Edge(release.source).encode(),
            0,
        )?;
        let mut causes: BTreeSet<CausalEventDagCause> = BTreeSet::new();
        causes.insert(pre_release_edge_refs[&release.source].clone());
        match release.target {
            FlowTarget::Edge(downstream) => {
                causes.insert(pre_release_edge_refs[&downstream].clone());
            }
            FlowTarget::Cell(cell) => {
                causes.insert(pre_release_cell_refs[&cell].clone());
            }
            FlowTarget::Boundary(_) => {}
        }
        // At most three competitors: a receiver has at most four faces, so at
        // most four edges can name it as their outlet.
        let first = by_target.partition_point(|entry| entry.0 < release.target);
        for &(_, index) in by_target[first..]
            .iter()
            .take_while(|entry| entry.0 == release.target)
        {
            let competitor = releases[index].source;
            if competitor != release.source {
                causes.insert(pre_release_edge_refs[&competitor].clone());
            }
        }
        batch.events.push(HydrologyEventPlan {
            key: key.clone(),
            kind: HydrologyEventKind::EdgeTransfer,
            coarse_process: None,
            causes: causes.into_iter().collect(),
            effects: vec![edge_effect(
                release.source,
                release.source_before,
                release.source_after,
            )],
        });
        batch.edge_changes.push(HydrologyEdgeChange {
            edge: release.source,
            before: release.source_before,
            after: release.source_after,
            settlement_event: key.clone(),
        });
        let edge = edges
            .get_mut(&release.source)
            .expect("the source edge exists");
        edge.reference = CausalEventDagCause::Local(key.clone());
        edge.terminal = Some(key.clone());
        allocation_events
            .entry(release.target)
            .or_default()
            .push(key);
    }

    let settlement_of = |target: FlowTarget| {
        settled
            .binary_search_by(|entry| entry.0.cmp(&target))
            .ok()
            .map(|at| (settled[at].1, settled[at].2))
    };
    for (target, allocations) in allocation_events {
        let carrier = match target {
            FlowTarget::Edge(key) => HydrologyCarrierKey::Edge(key),
            FlowTarget::Cell(cell) => HydrologyCarrierKey::Cell(cell),
            FlowTarget::Boundary(_) => continue,
        };
        let Some((before, after)) = settlement_of(target) else {
            continue;
        };
        if before == after {
            continue;
        }
        let key = CausalEventProposalKey::new(
            substage::CONVEYANCE_ROUTING,
            process::CONVEYANCE_SETTLEMENT,
            &carrier.encode(),
            0,
        )?;
        let mut causes: BTreeSet<CausalEventDagCause> = BTreeSet::new();
        match target {
            FlowTarget::Edge(edge_key) => {
                causes.insert(edges[&edge_key].reference.clone());
            }
            FlowTarget::Cell(cell) => {
                let entry = cell_work(work, cell).expect("an outlet is resident");
                causes.insert(entry.surface_ref.clone());
            }
            FlowTarget::Boundary(_) => {}
        }
        for allocation in &allocations {
            causes.insert(CausalEventDagCause::Local(allocation.clone()));
        }
        let effects = match target {
            FlowTarget::Edge(edge_key) => vec![edge_effect(edge_key, before, after)],
            FlowTarget::Cell(cell) => {
                vec![bucket_effect(
                    cell,
                    HydrologyProperty::Surface,
                    before,
                    after,
                )]
            }
            FlowTarget::Boundary(_) => Vec::new(),
        };
        batch.events.push(HydrologyEventPlan {
            key: key.clone(),
            kind: HydrologyEventKind::EdgeTransfer,
            coarse_process: None,
            causes: causes.into_iter().collect(),
            effects,
        });
        match target {
            FlowTarget::Edge(edge_key) => {
                batch.edge_changes.push(HydrologyEdgeChange {
                    edge: edge_key,
                    before,
                    after,
                    settlement_event: key.clone(),
                });
                let edge = edges.get_mut(&edge_key).expect("the edge exists");
                edge.reference = CausalEventDagCause::Local(key.clone());
                edge.terminal = Some(key);
            }
            FlowTarget::Cell(cell) => {
                batch.cell_changes.push(HydrologyCellChange {
                    cell,
                    bucket: HydrologyBucket::Surface,
                    before,
                    after,
                    settlement_event: key.clone(),
                });
                let entry = cell_work(work, cell).expect("an outlet is resident");
                set_reference(entry, HydrologyProperty::Surface, key);
            }
            FlowTarget::Boundary(_) => {}
        }
    }

    for release in &releases {
        let (target_carrier, target_bucket) = match release.target {
            FlowTarget::Edge(key) => (HydrologyCarrierKey::Edge(key), HydrologyBucket::Conveyance),
            FlowTarget::Cell(cell) => (HydrologyCarrierKey::Cell(cell), HydrologyBucket::Surface),
            FlowTarget::Boundary(face) => (
                HydrologyCarrierKey::ExteriorFace(face),
                HydrologyBucket::External,
            ),
        };
        batch
            .receipts
            .push(HydrologyTransferReceipt::new(HydrologyTransferParts {
                batch_sequence: batch.batch_sequence,
                tick: batch.tick,
                process_kind: process::CONVEYANCE_RELEASE,
                source: HydrologyCarrierKey::Edge(release.source),
                source_bucket: HydrologyBucket::Conveyance,
                target: target_carrier,
                target_bucket,
                requested: share_volume(release.raw)?,
                accepted: share_volume(release.accepted)?,
                source_before: release.source_before,
                source_after: release.source_after,
                target_before: release.target_before,
                target_after: release.target_after,
                causal_parents: Vec::new(),
                forcing_origin: None,
                transfer_event: edges[&release.source].terminal.clone(),
                storage_event: None,
            })?);
    }
    Ok(())
}

/// Takes every release out of its source edge. `releases` are in source order,
/// so a stretch of them touches one stretch of the edges.
fn debit_sources(
    edges: &mut EdgeWorks,
    workers: &HydrologyWorkers,
    releases: &mut [Release],
) -> Result<(), HydrologyError> {
    let mut parts = Vec::new();
    let mut rest = edges.entries_mut();
    let mut taken = 0;
    for part in releases.chunks_mut(PART) {
        let first = part[0].source_at;
        let end = part[part.len() - 1].source_at + 1;
        let (own, others) = rest.split_at_mut(end - taken);
        parts.push((&mut own[first - taken..], first, part));
        rest = others;
        taken = end;
    }
    workers.map_owned(parts, |(own, first, part)| {
        for release in part {
            let accepted = share_volume(release.accepted)?;
            let edge = &mut own[release.source_at - first].1;
            release.source_before = edge.storage;
            release.source_after = edge.storage.checked_sub(accepted)?;
            edge.storage = release.source_after;
            if release.accepted != 0 {
                edge.origin = Some(HydrologyOrigin {
                    substage: substage::CONVEYANCE_ROUTING,
                    process_kind: process::CONVEYANCE_RELEASE,
                });
            }
        }
        Ok::<_, HydrologyError>(())
    })?;
    Ok(())
}

/// Credits every target when no receipt records the step each release took:
/// targets then take their inflows apart from one another.
fn credit_apart(
    work: &mut BTreeMap<ChartChunkCoord, Vec<CellWork>>,
    edges: &mut EdgeWorks,
    workers: &HydrologyWorkers,
    releases: &[Release],
    by_target: &[(FlowTarget, usize)],
) -> Result<(), HydrologyError> {
    // Cell targets sort before edge targets, each in key order.
    let in_cells = by_target.partition_point(|(target, _)| matches!(target, FlowTarget::Cell(_)));
    let (to_cells, to_edges) = by_target.split_at(in_cells);
    let outlet = |&(target, _): &(FlowTarget, usize)| match target {
        FlowTarget::Cell(cell) => cell,
        _ => unreachable!("the entries were cut to those that land in cells"),
    };
    let mut parts = Vec::new();
    let mut rest = to_cells;
    for (chunk, cells) in work.iter_mut() {
        let end = rest.partition_point(|entry| outlet(entry).chunk() <= *chunk);
        let (own, tail) = rest.split_at(end);
        if !own.is_empty() {
            parts.push((cells, own));
        }
        rest = tail;
    }
    workers.map_owned(parts, |(cells, inflows)| {
        for run in inflows.chunk_by(|left, right| left.0 == right.0) {
            let entry = &mut cells[usize::from(outlet(&run[0]).cell_ordinal())];
            let before = entry.storage.surface;
            for &(_, index) in run {
                let accepted = share_volume(releases[index].accepted)?;
                entry.storage.surface = entry.storage.surface.checked_add(accepted)?;
            }
            if entry.storage.surface != before {
                entry.mark(
                    HydrologyBucket::Surface,
                    SETTLED.substage,
                    SETTLED.process_kind,
                );
            }
        }
        Ok::<_, HydrologyError>(())
    })?;
    edges.map_runs(workers, to_edges, target_edge, |_, edge, inflows| {
        let before = edge.storage;
        for &(_, index) in inflows {
            let accepted = share_volume(releases[index].accepted)?;
            edge.storage = edge.storage.checked_add(accepted)?;
            edge.inlet_remaining = edge.inlet_remaining.checked_sub(accepted)?;
        }
        if edge.storage != before {
            edge.origin = Some(SETTLED);
        }
        Ok(None::<()>)
    })?;
    Ok(())
}
