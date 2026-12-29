//! The heat moved between carriers: V9's carrier-conservation claim.

use std::collections::BTreeSet;

use causafera_core::EventAddressV1;
use causafera_explanation::{
    ComparisonContext, ExplanationClaim, NumericClaimValue, THERMAL_CARRIER_CONSERVATION_SCHEMA,
    ThermalCarrierConservationClaim,
};
use causafera_types::SimulationTime;

use super::{AddressedExplanation, Cited, Observed, conserved, invalid};
use crate::{DurableSession, RuntimeError, THERMAL_CONSERVATION_EVENT_KIND};

const MISSING: RuntimeError = RuntimeError::InvalidSnapshot("missing thermal conservation receipt");

impl DurableSession {
    /// The claim that the head tick conserved heat. `None` if `cancel`
    /// answered `true` first.
    pub fn thermal_conservation_explanation(
        &self,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let Some(observed) = self.replayed_tick(self.current_time().raw(), cancel)? else {
            return Ok(None);
        };
        self.heat(&observed)?.ok_or(MISSING).map(Some)
    }

    /// The same claim for the tick whose conservation check is `batch`,
    /// unknown if the history holds no such event.
    pub fn thermal_conservation_explanation_for_batch(
        &self,
        batch: EventAddressV1,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let Some(tick) = self.tick_of(batch, cancel)? else {
            return Ok(None);
        };
        if let Some(observed) = tick
            && conserved(&observed, THERMAL_CONSERVATION_EVENT_KIND) == Some(batch)
            && let Some(report) = self.heat(&observed)?
        {
            return Ok(Some(report));
        }
        let claim = ExplanationClaim::unknown(
            THERMAL_CARRIER_CONSERVATION_SCHEMA,
            NumericClaimValue::scalar(0),
            ComparisonContext::None,
        )
        .map_err(invalid)?;
        Cited::new(Vec::new())
            .report(self.world_seed()?, self.current_time(), vec![claim])
            .map(Some)
    }

    /// The claim from one replayed tick, if it checked its heat.
    fn heat(&self, observed: &Observed) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let (Some(conservation), Some(receipt)) = (
            conserved(observed, THERMAL_CONSERVATION_EVENT_KIND),
            observed.evidence.thermal_conservation,
        ) else {
            return Ok(None);
        };
        let time = self.current_time();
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
        cited
            .report(self.world_seed()?, time, vec![claim])
            .map(Some)
    }
}
