//! The evidence of one replayed V10 tick.
//!
//! A witness names events by address, so it is the same whichever session
//! built it. Nothing here is committed to any store, and no later tick reads it.

use std::collections::BTreeMap;
use std::mem::take;

use causafera_core::{CausalEffect, CausalHandleTable, EventAddressV1, Phase};
use causafera_domains::{
    HydrologyConservationReceipt, HydrologyTransferReceipt, ThermalBoundaryRecord,
    ThermalCellTransferReceipt, ThermalConservationReceipt,
};
use causafera_types::{EventKindId, TraceId};

use super::DERIVED_EVENT_KINDS;
use super::evidence::{TickEvidence, TransferEvents};
use crate::material_surface::{
    expendable_gate_transition, expendable_transition, push_into_window,
};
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
    pub(super) transfer_events: Vec<TransferEvents>,
    pub(super) evidence: TickEvidence,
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
        let causes = self.causes(table, &event.causes)?;
        if DERIVED_EVENT_KINDS.contains(&event.kind.raw()) {
            self.derived.insert(handle, causes);
            return Ok(());
        }
        self.witnesses.push(Witness {
            address: address(table, handle)?,
            phase: event.phase,
            kind: event.kind,
            causes,
            effects: event.effects,
        });
        Ok(())
    }

    /// The addresses behind `parents`, in order and without repeats.
    pub(super) fn causes(
        &self,
        table: &CausalHandleTable,
        parents: &[TraceId],
    ) -> Result<Vec<EventAddressV1>, RuntimeError> {
        let mut causes = Vec::with_capacity(parents.len());
        for &cause in parents {
            match self.derived.get(&cause) {
                Some(behind) => causes.extend_from_slice(behind),
                None => causes.push(address(table, cause)?),
            }
        }
        causes.sort_unstable();
        causes.dedup();
        Ok(causes)
    }

    /// The tick's witnesses in address order, and its evidence.
    pub(super) fn finish(mut self) -> (Vec<Witness>, TickEvidence) {
        self.witnesses.sort_by_key(|witness| witness.address);
        (self.witnesses, self.evidence)
    }
}

pub(super) fn address(
    table: &CausalHandleTable,
    held: TraceId,
) -> Result<EventAddressV1, RuntimeError> {
    table.address(held).ok_or(RuntimeError::InvalidSnapshot(
        "a witness cites an event with no address",
    ))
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
            hydrology_next_node_id: self.hydrology.next_node_id,
            thermal_boundary_records: take(&mut self.thermal_boundary_records),
            thermal_receipts: take(&mut self.thermal_receipts),
            thermal_conservation: take(&mut self.thermal_conservation_receipts),
            material_transitions: take(&mut self.material_surface_transitions),
            material_gate_transitions: take(&mut self.material_surface_gate_transitions),
            material_thermal_transitions: take(&mut self.material_surface_thermal_transitions),
        }
    }
    /// Turns the evidence of an open witnessed tick into claims while every
    /// event it names is still held. Does nothing outside one.
    pub(crate) fn witness_evidence(&mut self) -> Result<(), RuntimeError> {
        let Some(state) = self.traces.continuation.as_deref() else {
            return Ok(());
        };
        let Some(capture) = state.capture.as_ref() else {
            return Ok(());
        };
        let evidence = self.typed_evidence(
            &capture.transfer_events,
            |parents| capture.causes(&state.table, parents),
            |held| address(&state.table, held),
        )?;
        if let Some(capture) = self
            .traces
            .continuation
            .as_deref_mut()
            .and_then(|state| state.capture.as_mut())
        {
            capture.evidence = evidence;
        }
        Ok(())
    }

    /// Puts the surface changes of the windows set aside before those of the
    /// tick since, within the bound of a window, in the state and in `held`.
    /// No saved state holds them.
    pub(crate) fn join_surface_windows(&mut self, held: &mut HeldEvidence) {
        join_window(
            &mut held.material_transitions,
            &mut self.material_surface_transitions,
            expendable_transition,
        );
        join_window(
            &mut held.material_gate_transitions,
            &mut self.material_surface_gate_transitions,
            expendable_gate_transition,
        );
        join_window(
            &mut held.material_thermal_transitions,
            &mut self.material_surface_thermal_transitions,
            |_| true,
        );
    }

    /// Every event the windows of surface changes name. No saved state holds
    /// the windows, so a collection of handles has to be told of them.
    pub(crate) fn surface_window_references(&self) -> impl Iterator<Item = TraceId> + '_ {
        let changes = self.material_surface_transitions.iter().flat_map(|change| {
            [
                change.contact_trace,
                change.mana_effect_trace,
                Some(change.transition_trace),
            ]
        });
        let gates = self
            .material_surface_gate_transitions
            .iter()
            .flat_map(|change| {
                [
                    Some(change.local_mana_trace),
                    change.contact_trace,
                    Some(change.transition_trace),
                ]
            });
        let exchanges = self
            .material_surface_thermal_transitions
            .iter()
            .flat_map(|change| [Some(change.cell_trace), Some(change.transition_trace)]);
        changes
            .flatten()
            .chain(gates.flatten())
            .chain(exchanges.flatten())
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

/// Puts `later` behind `earlier` as recording them one by one would, and leaves
/// both holding the result.
fn join_window<T: Clone>(
    earlier: &mut Vec<T>,
    later: &mut Vec<T>,
    expendable: impl Fn(&T) -> bool,
) {
    for entry in later.drain(..) {
        push_into_window(earlier, entry, &expendable);
    }
    later.clone_from(earlier);
}
