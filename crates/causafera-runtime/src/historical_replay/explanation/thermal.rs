//! The heat of the head tick: V9's carrier-conservation claim.

use std::collections::BTreeSet;

use causafera_explanation::ThermalCarrierConservationClaim;
use causafera_types::SimulationTime;

use super::{AddressedExplanation, Cited, conserved, invalid};
use crate::{DurableSession, RuntimeError, THERMAL_CONSERVATION_EVENT_KIND};

impl DurableSession {
    /// The claim that the head tick conserved heat. `None` if `cancel`
    /// answered `true` first.
    pub fn thermal_conservation_explanation(
        &self,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let time = self.current_time();
        let Some(observed) = self.replayed_tick(time.raw(), cancel)? else {
            return Ok(None);
        };
        let (Some(conservation), Some(receipt)) = (
            conserved(&observed, THERMAL_CONSERVATION_EVENT_KIND),
            observed.evidence.thermal_conservation,
        ) else {
            return Err(RuntimeError::InvalidSnapshot(
                "missing thermal conservation receipt",
            ));
        };
        let transfers = &observed.evidence.thermal_transfers;
        let neighbors: BTreeSet<_> = transfers
            .iter()
            .filter_map(|transfer| transfer.cell_change)
            .collect();
        let reservoirs: BTreeSet<_> = transfers
            .iter()
            .flat_map(|transfer| &transfer.reservoirs)
            .filter_map(|reservoir| reservoir.transfer_event)
            .collect();
        let cited = Cited::new(
            neighbors
                .iter()
                .chain(&reservoirs)
                .copied()
                .chain([conservation])
                .collect(),
        );
        let claim = ThermalCarrierConservationClaim {
            receipt,
            observation_start: SimulationTime::new(receipt.tick),
            observation_end: time,
            conservation_trace: cited.position(conservation),
            reservoir_transfer_traces: reservoirs
                .into_iter()
                .map(|address| cited.position(address))
                .collect(),
            neighbor_transfer_traces: neighbors
                .into_iter()
                .map(|address| cited.position(address))
                .collect(),
        }
        .to_explanation_claim()
        .map_err(invalid)?;
        let world_seed = self.runtime().lock_state()?.config.deterministic.world_seed;
        cited.report(world_seed, time, vec![claim]).map(Some)
    }
}
