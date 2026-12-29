//! The founding of the world: V9's claims about the bootstrap record.

use std::collections::BTreeSet;

use causafera_explanation::HistoricalBootstrapRecordClaim;
use causafera_types::{SimulationTime, TraceId};
use causafera_world::HistoricalStage;

use super::{AddressedExplanation, Cited, INVALID, invalid};
use crate::{DurableSession, RuntimeError};

impl DurableSession {
    /// What the world's founding stages were and what they stand on. Nothing is
    /// replayed for it.
    pub fn bootstrap_record_explanation(&self) -> Result<AddressedExplanation, RuntimeError> {
        let (world_seed, stage_count, window, completions, dependencies) = {
            let state = self.runtime().lock_state()?;
            let plan = state.bootstrap.plan();
            let receipts = state.bootstrap.receipts();
            let address = |trace: TraceId| state.traces.address(trace).ok_or(INVALID);
            let completions = receipts
                .iter()
                .map(|receipt| address(receipt.trace()))
                .collect::<Result<Vec<_>, _>>()?;
            let dependencies = receipts
                .iter()
                .flat_map(|receipt| receipt.causes())
                .map(|&trace| address(trace))
                .collect::<Result<BTreeSet<_>, _>>()?;
            let window = (
                plan.and_then(|plan| plan.stages().first())
                    .map_or(SimulationTime::new(0), HistoricalStage::starts_at),
                plan.and_then(|plan| plan.stages().last())
                    .map_or(SimulationTime::new(0), HistoricalStage::ends_at),
            );
            (
                state.config.deterministic.world_seed,
                plan.map_or(0, |plan| plan.stages().len() as u32),
                window,
                completions,
                dependencies,
            )
        };
        let cited = Cited::new(completions.iter().chain(&dependencies).copied().collect());
        let claim = HistoricalBootstrapRecordClaim {
            stage_count,
            receipt_count: completions.len() as u32,
            observation_start: window.0,
            observation_end: window.1,
            completion_traces: completions
                .into_iter()
                .map(|address| cited.position(address))
                .collect(),
            dependency_traces: dependencies
                .into_iter()
                .map(|address| cited.position(address))
                .collect(),
        };
        let claims = vec![
            claim.to_explanation_claim().map_err(invalid)?,
            claim.to_window_claim().map_err(invalid)?,
        ];
        cited.report(world_seed, self.current_time(), claims)
    }
}
