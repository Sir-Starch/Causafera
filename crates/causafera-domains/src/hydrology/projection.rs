//! Optional downstream diagnostics of the legacy numeric path.
//!
//! These values are never installed, persisted, hashed, or read by evolution.
//! They deliberately omit causal identities: source-anchor mapping is a separate oracle.

use causafera_geography::{HydrologyCellKey, HydrologyCellStorage, HydrologyEdgeKey};
use causafera_types::WaterVolume;

/// One cell at a completed substage, in canonical key order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HydrologyCellProjection {
    pub key: HydrologyCellKey,
    pub storage: HydrologyCellStorage,
    /// Accumulated forcing demand; the legacy executor retains it after ET is settled.
    pub forcing_et_demand: WaterVolume,
}

/// One conveyance edge, including its unspent per-tick inlet budget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HydrologyEdgeProjection {
    pub key: HydrologyEdgeKey,
    pub storage: WaterVolume,
    pub inlet_remaining: WaterVolume,
}

/// Numerical values after one of the nine legacy substages.
///
/// Source/sink accumulators use the same signed water unit as conservation receipts.
/// Pending exports have already left cell storage and are included in `boundary_exports`.
/// Their receipts are finalized at substage eight. Accepted volumes are listed in executor order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HydrologySubstageProjection {
    pub substage: u8,
    pub cells: Vec<HydrologyCellProjection>,
    pub edges: Vec<HydrologyEdgeProjection>,
    pub accepted_precipitation: i128,
    pub accepted_external_inflow: i128,
    pub accepted_evapotranspiration: i128,
    pub boundary_exports: i128,
    pub pending_exports: Vec<WaterVolume>,
}
