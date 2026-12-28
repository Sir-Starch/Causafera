//! The result of a hydrology tick without any witness of how it arose.
//!
//! The solver decides water the same way whether or not it records why. What
//! remains here is what a later tick, or a replay, needs: the next state, what
//! the tick consumed, the ledger, and which operation last changed each value.

use causafera_core::StateFingerprint;
use causafera_geography::{
    HydrologyCellKey, HydrologyConveyanceGraph, HydrologyEdgeKey, HydrologyFieldSet,
};
use causafera_types::WaterVolume;

use super::{HydrologyBucket, HydrologyConservationReceipt, HydrologyForcingAllocation};

/// The operation that last changed one value: with the carrier, the same name a
/// witnessed tick gives the event that did it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HydrologyOrigin {
    pub substage: u8,
    pub process_kind: u32,
}

/// What one cell's forcing settled to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HydrologyForcingAccount {
    pub cell: HydrologyCellKey,
    pub allocations: Vec<HydrologyForcingAllocation>,
    pub accepted_source: WaterVolume,
    pub rejected_source: WaterVolume,
    pub accepted_et: WaterVolume,
    pub unmet_et: WaterVolume,
    pub fingerprint_before: StateFingerprint,
    pub fingerprint_after: StateFingerprint,
}

/// One tick's numbers, before commit.
///
/// Like a witnessed proposal, the states still carry their pre-tick anchors; the
/// origins say which of them move.
#[derive(Clone, Debug)]
pub struct HydrologyNumericTick {
    pub tick: u64,
    pub batch_sequence: u64,
    pub after_state: HydrologyFieldSet,
    pub after_conveyance: HydrologyConveyanceGraph,
    pub applied_forcing: Vec<(u64, u64)>,
    pub forcing_accounts: Vec<HydrologyForcingAccount>,
    /// In canonical cell order, then bucket order.
    pub cell_origins: Vec<(HydrologyCellKey, HydrologyBucket, HydrologyOrigin)>,
    /// In canonical edge order.
    pub edge_origins: Vec<(HydrologyEdgeKey, HydrologyOrigin)>,
    /// How many transfers the tick evaluated, which its limit bounds.
    pub transfer_count: usize,
    pub conservation: HydrologyConservationReceipt,
}
