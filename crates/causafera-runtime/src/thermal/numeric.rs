//! Committing a thermal tick that was computed without witnesses (V10).
//!
//! The events are the ones a witnessed tick commits, in the same order, so every
//! value takes the same handle: reservoir transfers, surface exchanges, cell
//! changes and the conservation check.

use std::collections::{BTreeMap, BTreeSet};

use causafera_domains::{ThermalError, ThermalNumericTick};
use causafera_types::SimulationTime;

use crate::{
    MATERIAL_SURFACE_THERMAL_EXCHANGE_EVENT_KIND, MaterialSurfaceId, RuntimeError, RuntimeState,
    THERMAL_CELL_CHANGE_EVENT_KIND, THERMAL_CONSERVATION_EVENT_KIND,
    THERMAL_RESERVOIR_TRANSFER_EVENT_KIND,
};

pub(super) fn commit(
    state: &mut RuntimeState,
    time: SimulationTime,
    mut tick: ThermalNumericTick,
) -> Result<(), RuntimeError> {
    let injecting = tick
        .injecting_reservoirs
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    let kinds = std::iter::repeat_n(THERMAL_RESERVOIR_TRANSFER_EVENT_KIND, injecting.len())
        .chain(std::iter::repeat_n(
            MATERIAL_SURFACE_THERMAL_EXCHANGE_EVENT_KIND,
            tick.material_exchanges.len(),
        ))
        .chain(std::iter::repeat_n(
            THERMAL_CELL_CHANGE_EVENT_KIND,
            tick.changed_cells.len(),
        ))
        .chain(std::iter::once(THERMAL_CONSERVATION_EVENT_KIND));
    let traces = state.traces.commit_dense(time, kinds)?;
    let (reservoir_traces, traces) = traces.split_at(injecting.len());
    let (material_traces, traces) = traces.split_at(tick.material_exchanges.len());
    let (cell_traces, conservation) = traces.split_at(tick.changed_cells.len());
    let reservoir_traces = injecting
        .into_iter()
        .zip(reservoir_traces.iter().copied())
        .collect::<BTreeMap<_, _>>();
    let conservation_trace = conservation[0];

    for ((cell, _), trace) in tick.material_exchanges.iter().zip(material_traces) {
        let id = MaterialSurfaceId::new(cell.chunk, cell.cell_index);
        let retained = tick
            .material_retained_after
            .get(cell)
            .copied()
            .ok_or(RuntimeError::Thermal(ThermalError::PositionOutsideField))?;
        state.record_material_surface_before(id);
        if let Some(surface) = state.material_surfaces.get_mut(&id) {
            surface.thermal.retained_energy = retained;
            surface.thermal.last_exchange = Some(*trace);
        }
    }
    tick.install_committed_traces(cell_traces, &reservoir_traces, conservation_trace)?;

    let changed_reservoirs = state
        .thermal_reservoirs
        .keys()
        .filter(|id| {
            tick.reservoir_budgets_after.contains_key(id) || reservoir_traces.contains_key(id)
        })
        .copied()
        .collect::<Vec<_>>();
    for id in changed_reservoirs {
        state.record_thermal_reservoir_before(id);
    }
    for (id, reservoir) in &mut state.thermal_reservoirs {
        if let Some(budget) = tick.reservoir_budgets_after.get(id) {
            reservoir.budget = *budget;
        }
        if let Some(trace) = reservoir_traces.get(id) {
            reservoir.last_change = *trace;
        }
    }
    state.replace_thermal_fields(tick.after_state);
    state.replace_thermal_boundary_records(Vec::new());
    state.clear_pending_thermal_injections();
    Ok(())
}
