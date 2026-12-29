//! The water of the head tick: V9's storage, forcing, conservation and
//! transfer claims. What a forcing record was granted is in no state, so the
//! tick that applied it is replayed for it.

use causafera_core::EventAddressV1;
use causafera_explanation::{
    ExplanationClaim, HYDROLOGY_TRANSFER_ACCEPTED_SCHEMA, HYDROLOGY_TRANSFER_LIMITED_SCHEMA,
    HydrologyConservationClaim, HydrologyForcingClaim, HydrologyTransferPathClaim, exact_volume,
};
use causafera_geography::HydrologyCarrierKey;
use causafera_observer_api::MAX_HYDROLOGY_TRANSFER_SUMMARIES;
use causafera_types::ChartChunkCoord;

use super::{AddressedExplanation, Cited, INVALID, Observed, conserved, invalid};
use crate::hydrology_events::HYDROLOGY_CONSERVATION_EVENT_KIND;
use crate::hydrology_history_explanation::is_evapotranspiration;
use crate::hydrology_projection::MAX_EXPLANATION_EVIDENCE_TRACES;
use crate::{DurableSession, HydrologyTransferEvidence, RuntimeError};

/// What one applied forcing record was granted by the batch that applied it.
struct Forced {
    scheduled_tick: u64,
    forcing_id: u64,
    accepted_source: u128,
    unmet_source: u64,
    accepted_evapotranspiration: u64,
    unmet_evapotranspiration: u64,
    origin: EventAddressV1,
    settlements: Vec<EventAddressV1>,
}

impl DurableSession {
    /// The storage, forcing, conservation and transfer claims V9 makes over
    /// `scope` after the head tick. `None` if `cancel` answered `true` first.
    pub fn hydrology_explanation(
        &self,
        scope: Option<ChartChunkCoord>,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let time = self.current_time().raw();
        let Some(observed) = self.replayed_tick(time, cancel)? else {
            return Ok(None);
        };
        let conservation = conserved(&observed, HYDROLOGY_CONSERVATION_EVENT_KIND)
            .zip(observed.evidence.hydrology_conservation.as_ref());

        let (world_seed, storage, mut stored, applied) = {
            let state = self.runtime().lock_state()?;
            let storage = state.hydrology.storage_claim(scope).map_err(invalid)?;
            let stored = storage
                .evidence_traces
                .iter()
                .map(|&trace| state.traces.address(trace).ok_or(INVALID))
                .collect::<Result<Vec<_>, _>>()?;
            let applied = state
                .hydrology
                .forcing
                .iter()
                .filter_map(|record| Some((record, record.applied_at()?)))
                .map(|(record, applied_at)| {
                    let origin = state.traces.address(record.origin_trace()).ok_or(INVALID)?;
                    Ok((
                        record.scheduled_tick(),
                        record.forcing_id(),
                        applied_at,
                        origin,
                    ))
                })
                .collect::<Result<Vec<_>, RuntimeError>>()?;
            (
                state.config.deterministic.world_seed,
                storage,
                stored,
                applied,
            )
        };
        stored.sort_unstable();
        stored.dedup();
        stored.truncate(MAX_EXPLANATION_EVIDENCE_TRACES);

        let transfers = first_page(&observed);

        // V9 explains no forcing before the first conserved batch.
        let mut forced = Vec::new();
        if conservation.is_some() {
            for (scheduled_tick, forcing_id, applied_at, origin) in applied {
                let earlier;
                let batch = if applied_at == time {
                    &observed
                } else {
                    let Some(replayed) = self.replayed_tick(applied_at, cancel)? else {
                        return Ok(None);
                    };
                    earlier = replayed;
                    &earlier
                };
                let carrier = HydrologyCarrierKey::ForcingRecord {
                    scheduled_tick,
                    forcing_id,
                };
                forced.push(granted(batch, carrier, origin)?);
            }
        }
        let mut settled = Vec::new();
        if let Some((conservation, _)) = conservation {
            settled.extend(
                transfers
                    .iter()
                    .map(|transfer| settlement(transfer, conservation)),
            );
            settled.sort_unstable();
            settled.dedup();
            settled.truncate(MAX_EXPLANATION_EVIDENCE_TRACES - 1);
        }

        // Every address a claim will cite, so that positions can be given out.
        let mut events = stored.clone();
        for forcing in &forced {
            events.push(forcing.origin);
            events.extend_from_slice(&forcing.settlements);
        }
        if let Some((conservation, _)) = conservation {
            events.push(conservation);
            events.extend_from_slice(&settled);
            for transfer in transfers.iter().filter(|held| touches(held, scope)) {
                events.push(settlement(transfer, conservation));
                events.extend(transfer.forcing_origin);
            }
        }
        let cited = Cited::new(events);
        let position = |address| cited.position(address);

        let mut storage = storage;
        storage.evidence_traces = stored.into_iter().map(position).collect();
        let mut claims = storage.to_explanation_claims().map_err(invalid)?;
        if forced.is_empty() {
            claims.extend(HydrologyForcingClaim::unknown().map_err(invalid)?);
        }
        for forcing in forced {
            claims.extend(
                HydrologyForcingClaim {
                    scheduled_tick: forcing.scheduled_tick,
                    forcing_id: forcing.forcing_id,
                    accepted_source: forcing.accepted_source,
                    unmet_source: forcing.unmet_source,
                    accepted_evapotranspiration: forcing.accepted_evapotranspiration,
                    unmet_evapotranspiration: forcing.unmet_evapotranspiration,
                    origin_trace: position(forcing.origin),
                    settlement_traces: forcing.settlements.into_iter().map(position).collect(),
                }
                .to_explanation_claims()
                .map_err(invalid)?,
            );
        }
        let mut scoped = 0_usize;
        if let Some((conservation, receipt)) = conservation {
            claims.extend(
                HydrologyConservationClaim {
                    residual: receipt.residual(),
                    boundary_exports: receipt.boundary_exports(),
                    conservation_trace: position(conservation),
                    transfer_traces: settled.into_iter().map(position).collect(),
                }
                .to_explanation_claims()
                .map_err(invalid)?,
            );
            for transfer in transfers.iter().filter(|held| touches(held, scope)) {
                scoped += 1;
                claims.extend(
                    HydrologyTransferPathClaim {
                        process_kind: transfer.process_kind,
                        requested_volume: transfer.requested.get(),
                        accepted_volume: transfer.accepted.get(),
                        unaccepted_volume: transfer.unaccepted.get(),
                        transfer_trace: position(settlement(transfer, conservation)),
                        conservation_trace: position(conservation),
                        forcing_origin_trace: transfer.forcing_origin.map(position),
                    }
                    .to_explanation_claims()
                    .map_err(invalid)?,
                );
            }
        } else {
            claims.extend(HydrologyConservationClaim::unknown().map_err(invalid)?);
        }
        if scoped == 0 && scope.is_none() {
            for schema in [
                HYDROLOGY_TRANSFER_ACCEPTED_SCHEMA,
                HYDROLOGY_TRANSFER_LIMITED_SCHEMA,
            ] {
                claims.push(
                    ExplanationClaim::unknown(
                        schema,
                        exact_volume(0).map_err(invalid)?,
                        causafera_explanation::ComparisonContext::None,
                    )
                    .map_err(invalid)?,
                );
            }
        }

        cited
            .report(world_seed, self.current_time(), claims)
            .map(Some)
    }
}

/// The transfers V9 reads of a batch.
fn first_page(observed: &Observed) -> Vec<&HydrologyTransferEvidence> {
    let recorded = &observed.evidence.hydrology_transfers;
    first_by_record_key(recorded.len(), MAX_HYDROLOGY_TRANSFER_SUMMARIES)
        .into_iter()
        .map(|index| &recorded[index])
        .collect()
}

/// What `batch` drew from the forcing record `carrier` and let evaporate on
/// its account, summed as V9 sums it.
fn granted(
    batch: &Observed,
    carrier: HydrologyCarrierKey,
    origin: EventAddressV1,
) -> Result<Forced, RuntimeError> {
    let conservation = conserved(batch, HYDROLOGY_CONSERVATION_EVENT_KIND).ok_or(INVALID)?;
    let HydrologyCarrierKey::ForcingRecord {
        scheduled_tick,
        forcing_id,
    } = carrier
    else {
        return Err(INVALID);
    };
    let mut forced = Forced {
        scheduled_tick,
        forcing_id,
        accepted_source: 0,
        unmet_source: 0,
        accepted_evapotranspiration: 0,
        unmet_evapotranspiration: 0,
        origin,
        settlements: Vec::new(),
    };
    for transfer in first_page(batch) {
        if transfer.source == carrier {
            forced.accepted_source = forced
                .accepted_source
                .saturating_add(u128::from(transfer.accepted.get()));
            forced.unmet_source = forced
                .unmet_source
                .saturating_add(transfer.unaccepted.get());
            forced.settlements.push(settlement(transfer, conservation));
        }
        if is_evapotranspiration(transfer.process_kind) && transfer.forcing_origin == Some(origin) {
            forced.accepted_evapotranspiration = forced
                .accepted_evapotranspiration
                .saturating_add(transfer.accepted.get());
            forced.unmet_evapotranspiration = forced
                .unmet_evapotranspiration
                .saturating_add(transfer.unaccepted.get());
            forced.settlements.push(settlement(transfer, conservation));
        }
    }
    forced.settlements.sort_unstable();
    forced.settlements.dedup();
    forced
        .settlements
        .truncate(MAX_EXPLANATION_EVIDENCE_TRACES - 1);
    Ok(forced)
}

/// The event that settled a transfer, or the tick's conservation check when the
/// transfer moved nothing.
fn settlement(
    transfer: &HydrologyTransferEvidence,
    conservation: EventAddressV1,
) -> EventAddressV1 {
    transfer
        .storage_event
        .or(transfer.transfer_event)
        .unwrap_or(conservation)
}

fn touches(transfer: &HydrologyTransferEvidence, scope: Option<ChartChunkCoord>) -> bool {
    let Some(chunk) = scope else {
        return true;
    };
    [transfer.source, transfer.target]
        .into_iter()
        .any(|carrier| match carrier {
            HydrologyCarrierKey::Cell(cell) => cell.chunk() == chunk,
            HydrologyCarrierKey::Edge(edge) => {
                edge.low().chunk() == chunk || edge.high().chunk() == chunk
            }
            HydrologyCarrierKey::ExteriorFace(face) => face.cell().chunk() == chunk,
            HydrologyCarrierKey::ResolutionChunk(coord) => coord == chunk,
            HydrologyCarrierKey::ForcingRecord { .. } | HydrologyCarrierKey::BatchNode(_) => false,
        })
}

/// Which of a batch's `len` transfers V9's first evidence page holds, in the
/// order V9 describes them. A V9 evidence key ends in the transfer's index
/// written little-endian and pages follow the key bytes, so past 256
/// transfers the first page is not the first indices.
fn first_by_record_key(len: usize, page: usize) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..len).collect();
    if len > page {
        indices.select_nth_unstable_by_key(page, |&index| (index as u64).swap_bytes());
        indices.truncate(page);
    }
    indices.sort_unstable();
    indices
}
