//! Substage 7 — conveyance release.

use std::collections::{BTreeMap, BTreeSet};

use causafera_core::{CausalEventDagCause, CausalEventProposalKey};
use causafera_geography::{
    HydrologyCarrierKey, HydrologyCellKey, HydrologyEdgeKey, HydrologyFieldSet,
};
use causafera_types::{ChartChunkCoord, WaterVolume, WaterVolumeError};

use super::routing::FlowTarget;
use super::{
    Apportionment, Batch, CellWork, EdgeWork, Witnessing, bucket_effect, cell_work, edge_effect,
    set_reference, share_volume,
};
use crate::hydrology::{
    HydrologyBucket, HydrologyCellChange, HydrologyEdgeChange, HydrologyError, HydrologyEventKind,
    HydrologyEventPlan, HydrologyEvolutionRequest, HydrologyOrigin, HydrologyProperty,
    HydrologyTransferParts, HydrologyTransferReceipt, process, substage,
};

/// Substage 7 — release stored conveyance water toward each edge's outlet.
///
/// Every release is computed from the complete frozen pre-release edge state, so
/// water that arrived this tick cannot leave again in the same tick and a chain
/// of edges cannot cascade. A flat or closed depression simply keeps its storage.
pub(super) fn substage_conveyance<W: Witnessing>(
    batch: &mut Batch<W>,
    work: &mut BTreeMap<ChartChunkCoord, Vec<CellWork>>,
    edges: &mut BTreeMap<HydrologyEdgeKey, EdgeWork>,
    state: &HydrologyFieldSet,
    request: &HydrologyEvolutionRequest<'_>,
) -> Result<(), HydrologyError> {
    let _cost = causafera_core::cost_profile::span("legacy.hydrology.substage_conveyance");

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

    let keys: Vec<HydrologyEdgeKey> = edges.keys().copied().collect();
    let mut slots: Vec<&mut EdgeWork> = edges.values_mut().collect();

    // Built in ascending source edge key: the plan's tie-break for equal
    // remainders when several edges compete for one downstream capacity.
    let mut releases: Vec<Release> = Vec::new();
    for (source_at, (key, edge)) in keys.iter().zip(&slots).enumerate() {
        let stored = edge.storage;
        let raw = edge.release.apply_to_volume(stored)?.min(stored);
        if raw.is_zero() {
            continue;
        }
        // The outlet's own outgoing edge continues the channel; a local minimum
        // spills onto the outlet cell's surface instead.
        let (target, target_at) = match request.conveyance.outgoing(edge.outlet) {
            Some(downstream) => {
                let at = keys
                    .binary_search(&downstream.key())
                    .expect("the work holds every edge of the graph");
                (FlowTarget::Edge(downstream.key()), at)
            }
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

    // `(target, index into releases)`, so one destination's inflows are a run.
    let mut by_target: Vec<(FlowTarget, usize)> = releases
        .iter()
        .enumerate()
        .map(|(index, release)| (release.target, index))
        .collect();
    by_target.sort_unstable();

    // Room is read before anything moves, so it is the frozen room.
    let mut demands = Vec::new();
    let mut apportionment = Apportionment::default();
    for inflows in by_target.chunk_by(|left, right| left.0 == right.0) {
        let (target, first) = inflows[0];
        let room = match target {
            FlowTarget::Edge(_) => {
                let edge = &slots[releases[first].target_at];
                u128::from(
                    edge.storage
                        .remaining_below(edge.capacity)
                        .min(edge.inlet_remaining)
                        .get(),
                )
            }
            FlowTarget::Cell(cell) => {
                let ground = state
                    .ground(cell)
                    .ok_or(HydrologyError::ForcingTargetNotResident)?;
                let entry = cell_work(work, cell).expect("an outlet is resident");
                u128::from(
                    entry
                        .storage
                        .surface
                        .remaining_below(ground.surface_capacity())
                        .get(),
                )
            }
            FlowTarget::Boundary(_) => continue,
        };
        demands.clear();
        demands.extend(inflows.iter().map(|&(_, index)| releases[index].accepted));
        let mut total = 0_u128;
        for demand in &demands {
            total = total
                .checked_add(*demand)
                .ok_or(WaterVolumeError::Overflow)?;
        }
        if total <= room {
            continue;
        }
        let shares = apportionment.apportion(room, &demands)?;
        for (&(_, index), &share) in inflows.iter().zip(shares) {
            releases[index].accepted = share;
        }
    }

    for release in releases.iter_mut() {
        let accepted = share_volume(release.accepted)?;
        let edge = &mut slots[release.source_at];
        release.source_before = edge.storage;
        release.source_after = edge.storage.checked_sub(accepted)?;
        edge.storage = release.source_after;
    }
    // The net change each receiver settles, captured as it happens: the first
    // credit's `before` and the last credit's `after`. In target order.
    let mut settled: Vec<(FlowTarget, WaterVolume, WaterVolume)> = Vec::new();
    for &(target, index) in &by_target {
        let accepted = share_volume(releases[index].accepted)?;
        let (before, after) = match target {
            FlowTarget::Edge(_) => {
                let edge = &mut slots[releases[index].target_at];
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
    drop(slots);
    let settlement_of = |target: FlowTarget| {
        settled
            .binary_search_by_key(&target, |entry| entry.0)
            .ok()
            .map(|at| (settled[at].1, settled[at].2))
    };

    for release in releases.iter().filter(|release| release.accepted != 0) {
        let edge = edges
            .get_mut(&release.source)
            .expect("the source edge exists");
        edge.origin = Some(HydrologyOrigin {
            substage: substage::CONVEYANCE_ROUTING,
            process_kind: process::CONVEYANCE_RELEASE,
        });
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
                edge.origin = Some(HydrologyOrigin {
                    substage: substage::CONVEYANCE_ROUTING,
                    process_kind: process::CONVEYANCE_SETTLEMENT,
                });
            }
            FlowTarget::Cell(cell) => {
                let entry = cell_work(work, cell).expect("an outlet is resident");
                entry.mark(
                    HydrologyBucket::Surface,
                    substage::CONVEYANCE_ROUTING,
                    process::CONVEYANCE_SETTLEMENT,
                );
            }
            FlowTarget::Boundary(_) => {}
        }
    }
    for release in &releases {
        batch.evaluate(share_volume(release.raw)?, share_volume(release.accepted)?)?;
    }
    if !W::ON {
        return Ok(());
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
