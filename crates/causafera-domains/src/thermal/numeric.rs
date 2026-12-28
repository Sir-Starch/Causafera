//! The result of a thermal tick without any witness of how it arose.

use std::collections::BTreeMap;

use causafera_types::{ThermalEnergy, TraceId};

use super::{
    ThermalCellKey, ThermalConservationReceipt, ThermalError, ThermalFieldSet,
    ThermalMaterialTransferRecord, ThermalReservoirId,
};

/// A cell an injection went through without changing what it holds. It takes
/// the injection's anchor all the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThermalPassedCell {
    pub cell: ThermalCellKey,
    /// The energy after injection and before exchange.
    pub pre_state: ThermalEnergy,
    /// In the order they injected.
    pub reservoirs: Vec<ThermalReservoirId>,
}

/// One tick's numbers, before commit. The fields still carry their pre-tick
/// anchors; the lists say which of them move and because of what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThermalNumericTick {
    pub after_state: ThermalFieldSet,
    /// Cells whose energy differs, with what they held, in canonical order.
    pub changed_cells: Vec<(ThermalCellKey, ThermalEnergy)>,
    /// Unchanged cells an injection went through, in canonical order.
    pub passed_through: Vec<ThermalPassedCell>,
    /// Reservoirs that gave something up, in identity order.
    pub injecting_reservoirs: Vec<ThermalReservoirId>,
    pub reservoir_budgets_after: BTreeMap<ThermalReservoirId, ThermalEnergy>,
    /// Cell-to-material exchanges that moved energy, in canonical cell order.
    pub material_exchanges: Vec<(ThermalCellKey, ThermalMaterialTransferRecord)>,
    pub material_retained_after: BTreeMap<ThermalCellKey, ThermalEnergy>,
    pub conservation: ThermalConservationReceipt,
}

impl ThermalNumericTick {
    /// Moves the anchors of `after_state` as
    /// [`ThermalFieldSet::install_committed_traces`] does for a witnessed tick.
    /// `cell_traces` names the changed cells in their order.
    pub fn install_committed_traces(
        &mut self,
        cell_traces: &[TraceId],
        reservoir_traces: &BTreeMap<ThermalReservoirId, TraceId>,
        conservation_trace: TraceId,
    ) -> Result<(), ThermalError> {
        if cell_traces.len() != self.changed_cells.len() {
            return Err(ThermalError::InvalidFieldSet);
        }
        for (&(cell, before), &trace) in self.changed_cells.iter().zip(cell_traces) {
            self.after_state.anchor_cell(cell, trace, before)?;
        }
        for passed in &self.passed_through {
            let latest = passed
                .reservoirs
                .iter()
                .filter_map(|id| reservoir_traces.get(id).copied())
                .max();
            if let Some(trace) = latest {
                self.after_state
                    .anchor_cell(passed.cell, trace, passed.pre_state)?;
            }
        }
        self.after_state.anchor_conservation(conservation_trace);
        Ok(())
    }
}
