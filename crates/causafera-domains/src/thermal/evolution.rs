use std::collections::{BTreeMap, BTreeSet};

use causafera_types::{ChartChunkCoord, ThermalEnergy, TraceId};

use super::{
    ThermalBoundaryRecord, ThermalCellKey, ThermalConservationReceipt, ThermalError,
    ThermalEvolutionProposal, ThermalEvolutionRequest, ThermalFaceRecord, ThermalFieldSet,
    ThermalMaterialTransferRecord, ThermalNumericTick, ThermalPassedCell, ThermalReservoir,
    ThermalReservoirId, ThermalReservoirTransferRecord,
    arithmetic::energy_from_i128,
    diffusion::preflight_faces,
    injection::{accept_injections, index_reservoirs},
    receipts::{conservation_receipt, records_for_cells},
};

type CellEnergy = BTreeMap<ThermalCellKey, i128>;
type CellTraces = BTreeMap<ThermalCellKey, TraceId>;

/// Everything one tick computes before anything is recorded about it.
struct Solved {
    committed: CellEnergy,
    prior_traces: CellTraces,
    reservoirs: BTreeMap<ThermalReservoirId, ThermalReservoir>,
    pre_state: CellEnergy,
    budgets_after: BTreeMap<ThermalReservoirId, ThermalEnergy>,
    reservoir_records: BTreeMap<ThermalCellKey, Vec<ThermalReservoirTransferRecord>>,
    after_energy: BTreeMap<ThermalCellKey, ThermalEnergy>,
    faces: BTreeMap<ThermalCellKey, Vec<ThermalFaceRecord>>,
    boundary_records: Vec<ThermalBoundaryRecord>,
    materials_after: BTreeMap<ThermalCellKey, ThermalEnergy>,
    material_records: BTreeMap<ThermalCellKey, ThermalMaterialTransferRecord>,
    after_state: ThermalFieldSet,
}

impl ThermalFieldSet {
    pub fn propose_evolution(
        &self,
        request: ThermalEvolutionRequest<'_>,
    ) -> Result<ThermalEvolutionProposal, ThermalError> {
        let solved = self.solve::<true>(request)?;
        let (cell_changes, transfer_receipts) = records_for_cells(
            &solved.committed,
            &solved.pre_state,
            &solved.after_energy,
            &solved.prior_traces,
            &solved.reservoirs,
            &solved.faces,
            &solved.reservoir_records,
            request.materials,
            &solved.material_records,
        )?;
        let conservation_receipt = solved.conservation(&request)?;
        Ok(ThermalEvolutionProposal::new(
            solved.after_state,
            cell_changes,
            conservation_receipt,
            transfer_receipts,
            solved.budgets_after,
            solved.boundary_records,
            solved.materials_after,
        ))
    }

    /// Evolve one tick's numbers without face records, boundary records,
    /// receipts or parent lists. The same arithmetic and refusals as
    /// [`Self::propose_evolution`].
    pub fn advance_evolution(
        &self,
        request: ThermalEvolutionRequest<'_>,
    ) -> Result<ThermalNumericTick, ThermalError> {
        let solved = self.solve::<false>(request)?;
        let conservation = solved.conservation(&request)?;

        let mut changed_cells = Vec::new();
        for (cell, committed) in &solved.committed {
            let after = solved
                .after_energy
                .get(cell)
                .ok_or(ThermalError::PositionOutsideField)?;
            if i128::from(after.get()) != *committed {
                changed_cells.push((*cell, energy_from_i128(*committed)?));
            }
        }

        let mut injecting_reservoirs = Vec::new();
        let mut passed_through = Vec::new();
        for (cell, records) in &solved.reservoir_records {
            let reservoirs: Vec<_> = records
                .iter()
                .filter(|record| record.accepted_injection != ThermalEnergy::ZERO)
                .map(|record| record.id)
                .collect();
            if reservoirs.is_empty() {
                continue;
            }
            injecting_reservoirs.extend_from_slice(&reservoirs);
            if changed_cells
                .binary_search_by_key(cell, |(changed, _)| *changed)
                .is_err()
            {
                let pre_state = solved
                    .pre_state
                    .get(cell)
                    .ok_or(ThermalError::PositionOutsideField)?;
                passed_through.push(ThermalPassedCell {
                    cell: *cell,
                    pre_state: energy_from_i128(*pre_state)?,
                    reservoirs,
                });
            }
        }
        injecting_reservoirs.sort_unstable();

        Ok(ThermalNumericTick {
            after_state: solved.after_state,
            changed_cells,
            passed_through,
            injecting_reservoirs,
            reservoir_budgets_after: solved.budgets_after,
            material_exchanges: solved.material_records.into_iter().collect(),
            material_retained_after: solved.materials_after,
            conservation,
        })
    }

    fn solve<const WITNESS: bool>(
        &self,
        request: ThermalEvolutionRequest<'_>,
    ) -> Result<Solved, ThermalError> {
        let parameters = request.parameters.validate()?;
        validate_region(
            self,
            request.active_region.active_chunks(),
            request.active_region.resident_chunks(),
        )?;
        let (committed, prior_traces) = collect_cell_state(self)?;
        let reservoirs = index_reservoirs(request.reservoirs)?;
        let (pre_state, budgets_after, reservoir_records) =
            accept_injections(&committed, &reservoirs, request.injections)?;
        let (after_energy, faces, boundary_records, materials_after, material_records) =
            preflight_faces::<WITNESS>(
                self,
                request.active_region,
                &pre_state,
                parameters,
                request.materials,
            )?;
        let after_state = self.with_energy(&after_energy)?;
        Ok(Solved {
            committed,
            prior_traces,
            reservoirs,
            pre_state,
            budgets_after,
            reservoir_records,
            after_energy,
            faces,
            boundary_records,
            materials_after,
            material_records,
            after_state,
        })
    }
}

impl Solved {
    fn conservation(
        &self,
        request: &ThermalEvolutionRequest<'_>,
    ) -> Result<ThermalConservationReceipt, ThermalError> {
        conservation_receipt(
            request.tick,
            &self.committed,
            &self.after_energy,
            request.reservoirs,
            &self.budgets_after,
            request.materials,
            &self.materials_after,
        )
    }
}

fn validate_region(
    fields: &ThermalFieldSet,
    active: &BTreeSet<ChartChunkCoord>,
    resident: &BTreeSet<ChartChunkCoord>,
) -> Result<(), ThermalError> {
    for chunk in fields.fields().keys() {
        if !active.contains(chunk) {
            return Err(ThermalError::FieldOutsideActiveRegion(*chunk));
        }
    }
    for chunk in active {
        if !resident.contains(chunk) || fields.field(*chunk).is_none() {
            return Err(ThermalError::ActiveRegionIncomplete(*chunk));
        }
    }
    Ok(())
}

fn collect_cell_state(fields: &ThermalFieldSet) -> Result<(CellEnergy, CellTraces), ThermalError> {
    let mut energy = BTreeMap::new();
    let mut traces = BTreeMap::new();
    for (chunk, field) in fields.fields() {
        for (index, value) in field.energy().iter().enumerate() {
            let cell_index =
                u16::try_from(index).map_err(|_| ThermalError::PositionOutsideField)?;
            let key = ThermalCellKey::new(*chunk, cell_index);
            energy.insert(key, i128::from(value.get()));
            let trace = field
                .last_change()
                .get(index)
                .copied()
                .ok_or(ThermalError::PositionOutsideField)?;
            traces.insert(key, trace);
        }
    }
    Ok((energy, traces))
}
