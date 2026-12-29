//! The heat a material surface exchanged with the cell under it: V9's exchange
//! claim.

use causafera_core::EventAddressV1;
use causafera_explanation::MaterialSurfaceThermalExchangeClaim;

use super::{AddressedExplanation, Cited, invalid};
use crate::{
    DurableSession, MAX_MATERIAL_SURFACE_TRANSITIONS, MaterialExchangeEvidence, MaterialSurfaceId,
    RuntimeError,
};

impl DurableSession {
    /// The latest exchange of `surface` that V9's bounded window would still
    /// hold, or unknown. `None` if `cancel` answered `true` first.
    pub fn material_surface_thermal_explanation(
        &self,
        surface: MaterialSurfaceId,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let retained = self.retained_heat(surface)?;
        let walked = self.walk_back(
            cancel,
            |held: &mut Vec<MaterialExchangeEvidence>, evidence| {
                held.extend(evidence.material_exchanges);
            },
            |older, mut newer| older.append(&mut newer),
            |held| {
                held.len() >= MAX_MATERIAL_SURFACE_TRANSITIONS
                    || held.iter().any(|exchange| exchange.id == surface)
            },
        )?;
        let Some((held, _)) = walked else {
            return Ok(None);
        };
        // The window drops its oldest exchange, whichever surface's it is.
        let latest = held
            .iter()
            .rev()
            .take(MAX_MATERIAL_SURFACE_TRANSITIONS)
            .find(|exchange| exchange.id == surface);
        self.exchange_report(latest, retained).map(Some)
    }

    /// The exchange of `surface` recorded by the event `exchange`, or unknown.
    pub fn material_surface_thermal_explanation_for_event(
        &self,
        surface: MaterialSurfaceId,
        exchange: EventAddressV1,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let retained = self.retained_heat(surface)?;
        let Some(tick) = self.tick_of(exchange, cancel)? else {
            return Ok(None);
        };
        let found = tick.as_ref().and_then(|observed| {
            observed
                .evidence
                .material_exchanges
                .iter()
                .find(|held| held.id == surface && held.transition == exchange)
        });
        self.exchange_report(found, retained).map(Some)
    }

    /// What `surface` holds now; refuses a surface the world does not have.
    fn retained_heat(&self, surface: MaterialSurfaceId) -> Result<i64, RuntimeError> {
        self.runtime()
            .lock_state()?
            .material_surfaces
            .get(&surface)
            .map(|held| held.thermal.retained_energy.get())
            .ok_or(RuntimeError::InvalidSnapshot("unknown material surface"))
    }

    fn exchange_report(
        &self,
        exchange: Option<&MaterialExchangeEvidence>,
        retained: i64,
    ) -> Result<AddressedExplanation, RuntimeError> {
        let cited = Cited::new(
            exchange
                .map(|held| vec![held.transition, held.cell])
                .unwrap_or_default(),
        );
        let claim = match exchange {
            Some(held) => MaterialSurfaceThermalExchangeClaim {
                before_retained: held.before_retained,
                after_retained: held.after_retained,
                transition_trace: cited.position(held.transition),
                cell_trace: cited.position(held.cell),
            }
            .to_explanation_claim(),
            None => MaterialSurfaceThermalExchangeClaim::unknown(retained),
        }
        .map_err(invalid)?;
        cited.report(self.world_seed()?, self.current_time(), vec![claim])
    }
}
