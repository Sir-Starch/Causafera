//! The typed evidence of one replayed V10 tick.
//!
//! The same claims a session keeps beside its state, with every reference to an
//! event turned into its address, so that nothing run-local leaves the replay.
//! A tick's evidence is complete: what it does not list did not happen in it.

use causafera_core::{CausalEventProposalKey, EventAddressV1};
use causafera_domains::{
    HydrologyBucket, HydrologyConservationReceipt, HydrologyTransferReceipt, ThermalBoundaryRecord,
    ThermalCellKey, ThermalConservationReceipt, ThermalEnergy, ThermalFaceRecord,
    ThermalMaterialTransferRecord, ThermalReservoirId,
};
use causafera_geography::HydrologyCarrierKey;
use causafera_types::WaterVolume;
use causafera_types::{SimulationTime, TraceId};

use crate::{MaterialSurfaceId, RuntimeError, RuntimeState};

/// Everything one tick moved and why, as the producers recorded it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickEvidence {
    /// In the executor's order.
    pub hydrology_transfers: Vec<HydrologyTransferEvidence>,
    pub hydrology_conservation: Option<HydrologyConservationReceipt>,
    pub thermal_transfers: Vec<ThermalTransferEvidence>,
    pub thermal_conservation: Option<ThermalConservationReceipt>,
    pub thermal_boundaries: Vec<ThermalBoundaryRecord>,
    pub material_contacts: Vec<MaterialContactEvidence>,
    pub material_gates: Vec<MaterialGateEvidence>,
    pub material_exchanges: Vec<MaterialExchangeEvidence>,
}

/// One movement of water, asked for and granted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HydrologyTransferEvidence {
    pub process_kind: u32,
    pub source: HydrologyCarrierKey,
    pub source_bucket: HydrologyBucket,
    pub target: HydrologyCarrierKey,
    pub target_bucket: HydrologyBucket,
    pub requested: WaterVolume,
    pub accepted: WaterVolume,
    /// What was asked for and refused.
    pub unaccepted: WaterVolume,
    pub source_before: WaterVolume,
    pub source_after: WaterVolume,
    pub target_before: WaterVolume,
    pub target_after: WaterVolume,
    /// In address order, without repeats.
    pub causes: Vec<EventAddressV1>,
    pub forcing_origin: Option<EventAddressV1>,
    /// `None` when nothing moved.
    pub transfer_event: Option<EventAddressV1>,
    pub storage_event: Option<EventAddressV1>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThermalTransferEvidence {
    pub cell: ThermalCellKey,
    pub pre_state: ThermalEnergy,
    pub post_state: ThermalEnergy,
    pub cell_change: Option<EventAddressV1>,
    pub faces: Vec<ThermalFaceRecord>,
    pub reservoirs: Vec<ThermalReservoirEvidence>,
    pub material: Option<ThermalMaterialTransferRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThermalReservoirEvidence {
    pub id: ThermalReservoirId,
    pub scheduled_injection: ThermalEnergy,
    pub accepted_injection: ThermalEnergy,
    pub rejected_injection: ThermalEnergy,
    pub transfer_event: Option<EventAddressV1>,
}

/// A surface's condition under contact and mana.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterialContactEvidence {
    pub id: MaterialSurfaceId,
    pub occurred_at: SimulationTime,
    pub before_condition: i64,
    pub after_condition: i64,
    pub mana_total: i64,
    pub contact: Option<EventAddressV1>,
    pub mana_effect: Option<EventAddressV1>,
    pub transition: EventAddressV1,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterialGateEvidence {
    pub id: MaterialSurfaceId,
    pub occurred_at: SimulationTime,
    pub before_active: bool,
    pub after_active: bool,
    pub local_mana_before: i64,
    pub local_mana_after: i64,
    pub local_mana: EventAddressV1,
    pub contact: Option<EventAddressV1>,
    pub transition: EventAddressV1,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterialExchangeEvidence {
    pub id: MaterialSurfaceId,
    pub occurred_at: SimulationTime,
    pub before_retained: i64,
    pub after_retained: i64,
    pub cell_pre_state: i64,
    pub signed_flux: i64,
    pub cell: EventAddressV1,
    pub transition: EventAddressV1,
}

/// Which events moved one receipt's water. Hydrology says so while the tick is
/// open; the receipt itself only names proposals.
pub(super) type TransferEvents = (Option<TraceId>, Option<TraceId>);

pub(super) fn transfer_events(
    receipts: &[HydrologyTransferReceipt],
    mut committed: impl FnMut(&CausalEventProposalKey) -> Option<TraceId>,
) -> Result<Vec<TransferEvents>, RuntimeError> {
    let mut handle = |key: Option<&CausalEventProposalKey>| {
        key.map(|key| committed(key).ok_or(RuntimeError::HydrologyAnchorNotCommitted))
            .transpose()
    };
    receipts
        .iter()
        .map(|receipt| {
            Ok((
                handle(receipt.transfer_event())?,
                handle(receipt.storage_event())?,
            ))
        })
        .collect()
}

impl RuntimeState {
    /// The material transitions the state holds, by address.
    pub(crate) fn material_window(
        &self,
        address: impl Fn(TraceId) -> Result<EventAddressV1, RuntimeError>,
    ) -> Result<(Vec<MaterialContactEvidence>, Vec<MaterialGateEvidence>), RuntimeError> {
        let optional = |trace: Option<TraceId>| trace.map(&address).transpose();
        let material_contacts = self
            .material_surface_transitions
            .iter()
            .map(|transition| {
                Ok(MaterialContactEvidence {
                    id: transition.id,
                    occurred_at: transition.occurred_at,
                    before_condition: transition.before_condition,
                    after_condition: transition.after_condition,
                    mana_total: transition.mana_total,
                    contact: optional(transition.contact_trace)?,
                    mana_effect: optional(transition.mana_effect_trace)?,
                    transition: address(transition.transition_trace)?,
                })
            })
            .collect::<Result<_, RuntimeError>>()?;
        let material_gates = self
            .material_surface_gate_transitions
            .iter()
            .map(|transition| {
                Ok(MaterialGateEvidence {
                    id: transition.id,
                    occurred_at: transition.occurred_at,
                    before_active: transition.before_active,
                    after_active: transition.after_active,
                    local_mana_before: transition.local_mana_before,
                    local_mana_after: transition.local_mana_after,
                    local_mana: address(transition.local_mana_trace)?,
                    contact: optional(transition.contact_trace)?,
                    transition: address(transition.transition_trace)?,
                })
            })
            .collect::<Result<_, RuntimeError>>()?;
        Ok((material_contacts, material_gates))
    }

    /// The evidence this state holds, which in a witnessed tick is that tick's.
    /// `causes` resolves a parent list and `address` a single reference.
    pub(super) fn typed_evidence(
        &self,
        events: &[TransferEvents],
        causes: impl Fn(&[TraceId]) -> Result<Vec<EventAddressV1>, RuntimeError>,
        address: impl Fn(TraceId) -> Result<EventAddressV1, RuntimeError>,
    ) -> Result<TickEvidence, RuntimeError> {
        let optional = |trace: Option<TraceId>| trace.map(&address).transpose();
        let batch = self.hydrology.receipts.last_key_value();
        let receipts = batch.map_or(&[][..], |(_, receipts)| receipts);
        if receipts.len() != events.len() {
            return Err(RuntimeError::InvalidSnapshot(
                "a transfer receipt has no events",
            ));
        }
        let mut hydrology_transfers = Vec::with_capacity(receipts.len());
        for (receipt, &(transfer, storage)) in receipts.iter().zip(events) {
            hydrology_transfers.push(HydrologyTransferEvidence {
                process_kind: receipt.process_kind(),
                source: receipt.source(),
                source_bucket: receipt.source_bucket(),
                target: receipt.target(),
                target_bucket: receipt.target_bucket(),
                requested: receipt.requested(),
                accepted: receipt.accepted(),
                unaccepted: receipt.unaccepted(),
                source_before: receipt.source_before(),
                source_after: receipt.source_after(),
                target_before: receipt.target_before(),
                target_after: receipt.target_after(),
                causes: causes(receipt.causal_parents())?,
                forcing_origin: optional(receipt.forcing_origin())?,
                transfer_event: optional(transfer)?,
                storage_event: optional(storage)?,
            });
        }

        let mut thermal_transfers = Vec::new();
        for receipt in self.thermal_receipts.values().flatten() {
            let mut reservoirs = Vec::with_capacity(receipt.reservoirs.len());
            for record in &receipt.reservoirs {
                reservoirs.push(ThermalReservoirEvidence {
                    id: record.id,
                    scheduled_injection: record.scheduled_injection,
                    accepted_injection: record.accepted_injection,
                    rejected_injection: record.rejected_injection,
                    transfer_event: optional(record.transfer_trace_id)?,
                });
            }
            thermal_transfers.push(ThermalTransferEvidence {
                cell: receipt.cell,
                pre_state: receipt.pre_state,
                post_state: receipt.post_state,
                cell_change: optional(receipt.cell_change_trace_id)?,
                faces: receipt.faces.clone(),
                reservoirs,
                material: receipt.material,
            });
        }

        let (material_contacts, material_gates) = self.material_window(&address)?;
        let material_exchanges = self
            .material_surface_thermal_transitions
            .iter()
            .map(|transition| {
                Ok(MaterialExchangeEvidence {
                    id: transition.id,
                    occurred_at: transition.occurred_at,
                    before_retained: transition.before_retained,
                    after_retained: transition.after_retained,
                    cell_pre_state: transition.cell_pre_state,
                    signed_flux: transition.signed_flux,
                    cell: address(transition.cell_trace)?,
                    transition: address(transition.transition_trace)?,
                })
            })
            .collect::<Result<_, RuntimeError>>()?;

        Ok(TickEvidence {
            hydrology_transfers,
            hydrology_conservation: self
                .hydrology
                .conservation_receipts
                .last_key_value()
                .map(|(_, receipt)| *receipt),
            thermal_transfers,
            thermal_conservation: self
                .thermal_conservation_receipts
                .last_key_value()
                .map(|(_, receipt)| *receipt),
            thermal_boundaries: self.thermal_boundary_records.clone(),
            material_contacts,
            material_gates,
            material_exchanges,
        })
    }
}
