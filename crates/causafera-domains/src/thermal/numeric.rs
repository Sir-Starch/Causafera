//! The result of a thermal tick without any witness of how it arose.

use std::collections::BTreeMap;

use causafera_types::ThermalEnergy;

use super::{
    ThermalCellKey, ThermalConservationReceipt, ThermalFieldSet, ThermalMaterialTransferRecord,
    ThermalReservoirId,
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
