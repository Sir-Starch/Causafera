//! The coarse vertical passes of a tick that keeps no receipts. A constitutive
//! group lies in one chunk and touches no cell outside its members, so chunks
//! are computed apart from one another.

use std::collections::BTreeMap;

use causafera_geography::{HydrologyCellKey, HydrologyFieldSet};
use causafera_types::{ChartChunkCoord, WaterVolume};

use super::{
    Batch, CellWork, CoarseVertical, GroupBuffers, Witnessing, bucket_slot, bucket_value,
    grant_group,
};
use crate::hydrology::resolution::HydrologyResolutionPlan;
use crate::hydrology::{HydrologyError, HydrologyWorkers};

#[derive(Default)]
struct Moved {
    evaluated: usize,
    moved: u64,
    skipped: u64,
}

pub(super) fn move_coarse_apart<W: Witnessing>(
    batch: &mut Batch<W>,
    work: &mut BTreeMap<ChartChunkCoord, Vec<CellWork>>,
    state: &HydrologyFieldSet,
    plan: &HydrologyResolutionPlan,
    spec: &CoarseVertical,
    workers: &HydrologyWorkers,
) -> Result<(), HydrologyError> {
    let mut groups: BTreeMap<ChartChunkCoord, Vec<&[HydrologyCellKey]>> = BTreeMap::new();
    for members in plan.group_members() {
        let chunk = members
            .first()
            .ok_or(HydrologyError::ForcingTargetNotResident)?
            .chunk();
        groups.entry(chunk).or_default().push(members);
    }
    let parts: Vec<_> = work
        .iter_mut()
        .filter_map(|(chunk, entries)| groups.remove(chunk).map(|held| (*chunk, entries, held)))
        .collect();
    if !groups.is_empty() {
        return Err(HydrologyError::ForcingTargetNotResident);
    }
    let moved = workers.map_owned(parts, |(chunk, entries, groups)| {
        let field = state
            .fields()
            .get(&chunk)
            .ok_or(HydrologyError::ForcingTargetNotResident)?;
        let mut buffers = GroupBuffers::default();
        let mut moved = Moved::default();
        for members in groups {
            // A block holding nothing to move grants nothing and evaluates
            // nothing.
            if members.iter().all(|member| {
                let entry = &entries[usize::from(member.cell_ordinal())];
                bucket_value(&entry.storage, spec.from).is_zero()
            }) {
                moved.skipped += 1;
                continue;
            }
            let (_, _, allocated) = grant_group(field, entries, members, spec, &mut buffers)?;
            for (member, share) in members.iter().zip(allocated) {
                let granted = WaterVolume::from_i128(share.granted)?;
                let requested = WaterVolume::from_i128(share.weight)?;
                if requested.is_zero() && granted.is_zero() {
                    continue;
                }
                requested
                    .checked_sub(granted)
                    .map_err(|_| HydrologyError::AcceptedExceedsRequested)?;
                moved.evaluated += 1;
                if granted.is_zero() {
                    continue;
                }
                moved.moved += 1;
                let entry = &mut entries[usize::from(member.cell_ordinal())];
                let from = bucket_value(&entry.storage, spec.from).checked_sub(granted)?;
                let to = bucket_value(&entry.storage, spec.to).checked_add(granted)?;
                *bucket_slot(&mut entry.storage, spec.from) = from;
                *bucket_slot(&mut entry.storage, spec.to) = to;
                for bucket in [spec.from.bucket(), spec.to.bucket()] {
                    entry.mark(bucket, spec.substage_ordinal, spec.process_kind);
                }
            }
        }
        Ok::<_, HydrologyError>(moved)
    })?;
    let mut total = Moved::default();
    for part in moved {
        total.evaluated += part.evaluated;
        total.moved += part.moved;
        total.skipped += part.skipped;
    }
    batch.transfers += total.evaluated;
    if total.skipped != 0 {
        causafera_core::cost_profile::count("hydrology.blocks_skipped_empty", total.skipped);
    }
    if total.evaluated != 0 {
        causafera_core::cost_profile::count("hydrology.transfers_moved", total.moved);
    }
    Ok(())
}
