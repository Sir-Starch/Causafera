//! The evidence of one replayed V10 tick.
//!
//! A witness names events by address, so it is the same whichever session
//! built it. Nothing here is committed to any store, and no later tick reads it.

use std::collections::BTreeMap;
use std::mem::{replace, take};

use causafera_core::{CausalEffect, CausalHandleTable, EventAddressV1, Phase};
use causafera_domains::{
    HydrologyConservationReceipt, HydrologyTransferReceipt, ThermalBoundaryRecord,
    ThermalCellTransferReceipt, ThermalConservationReceipt,
};
use causafera_types::{EventKindId, TraceId};

use super::DERIVED_EVENT_KINDS;
use crate::{
    MaterialSurfaceGateTransition, MaterialSurfaceThermalTransition, MaterialSurfaceTransition,
    RuntimeError, RuntimeState,
};

/// One committed event and why it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Witness {
    pub address: EventAddressV1,
    pub phase: Phase,
    pub kind: EventKindId,
    /// In address order, without repeats.
    pub causes: Vec<EventAddressV1>,
    pub effects: Vec<CausalEffect>,
}

/// The aggregation node number of a state that has built none.
const FIRST_NODE_ID: u64 = 1;

/// What one event of a batch says about itself.
pub(super) struct Recorded {
    pub phase: Phase,
    pub kind: EventKindId,
    pub causes: Vec<TraceId>,
    pub effects: Vec<CausalEffect>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Capture {
    witnesses: Vec<Witness>,
    /// V9 aggregation events are no V10 event: whoever cites one cites its
    /// causes instead.
    derived: BTreeMap<TraceId, Vec<EventAddressV1>>,
}

impl Capture {
    /// Adds the event `handle` names. `table` must still hold every cause.
    pub(super) fn record(
        &mut self,
        table: &CausalHandleTable,
        handle: TraceId,
        event: Recorded,
    ) -> Result<(), RuntimeError> {
        let address = |held| {
            table.address(held).ok_or(RuntimeError::InvalidSnapshot(
                "a witness cites an event with no address",
            ))
        };
        let mut causes = Vec::with_capacity(event.causes.len());
        for cause in event.causes {
            match self.derived.get(&cause) {
                Some(behind) => causes.extend_from_slice(behind),
                None => causes.push(address(cause)?),
            }
        }
        causes.sort_unstable();
        causes.dedup();
        if DERIVED_EVENT_KINDS.contains(&event.kind.raw()) {
            self.derived.insert(handle, causes);
            return Ok(());
        }
        self.witnesses.push(Witness {
            address: address(handle)?,
            phase: event.phase,
            kind: event.kind,
            causes,
            effects: event.effects,
        });
        Ok(())
    }

    /// The tick's witnesses in address order.
    pub(super) fn finish(mut self) -> Vec<Witness> {
        self.witnesses.sort_by_key(|witness| witness.address);
        self.witnesses
    }
}

/// The evidence a state holds beside its continuation. A witnessed tick starts
/// without it, as a resumed session does, and puts it back afterwards, so that
/// neither the next tick nor the next witness can tell that one was looked at.
pub(crate) struct HeldEvidence {
    hydrology_receipts: BTreeMap<TraceId, Vec<HydrologyTransferReceipt>>,
    hydrology_conservation: BTreeMap<TraceId, HydrologyConservationReceipt>,
    hydrology_batches: Vec<TraceId>,
    hydrology_next_node_id: u64,
    thermal_boundary_records: Vec<ThermalBoundaryRecord>,
    thermal_receipts: BTreeMap<TraceId, Vec<ThermalCellTransferReceipt>>,
    thermal_conservation: BTreeMap<TraceId, ThermalConservationReceipt>,
    material_transitions: Vec<MaterialSurfaceTransition>,
    material_gate_transitions: Vec<MaterialSurfaceGateTransition>,
    material_thermal_transitions: Vec<MaterialSurfaceThermalTransition>,
}

impl RuntimeState {
    pub(crate) fn hold_evidence(&mut self) -> HeldEvidence {
        HeldEvidence {
            hydrology_receipts: take(&mut self.hydrology.receipts),
            hydrology_conservation: take(&mut self.hydrology.conservation_receipts),
            hydrology_batches: take(&mut self.hydrology.retained_batches),
            // Numbers aggregation nodes, which only evidence names.
            hydrology_next_node_id: replace(&mut self.hydrology.next_node_id, FIRST_NODE_ID),
            thermal_boundary_records: take(&mut self.thermal_boundary_records),
            thermal_receipts: take(&mut self.thermal_receipts),
            thermal_conservation: take(&mut self.thermal_conservation_receipts),
            material_transitions: take(&mut self.material_surface_transitions),
            material_gate_transitions: take(&mut self.material_surface_gate_transitions),
            material_thermal_transitions: take(&mut self.material_surface_thermal_transitions),
        }
    }
    pub(crate) fn put_back_evidence(&mut self, held: HeldEvidence) {
        self.hydrology.receipts = held.hydrology_receipts;
        self.hydrology.conservation_receipts = held.hydrology_conservation;
        self.hydrology.retained_batches = held.hydrology_batches;
        self.hydrology.next_node_id = held.hydrology_next_node_id;
        self.thermal_boundary_records = held.thermal_boundary_records;
        self.thermal_receipts = held.thermal_receipts;
        self.thermal_conservation_receipts = held.thermal_conservation;
        self.material_surface_transitions = held.material_transitions;
        self.material_surface_gate_transitions = held.material_gate_transitions;
        self.material_surface_thermal_transitions = held.material_thermal_transitions;
    }
}
