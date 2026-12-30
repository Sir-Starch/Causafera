//! Deterministic hydrology evolution.
//!
//! Geography owns what water is and where it sits; this module owns how it
//! moves. It holds no canonical state: `propose` reads one frozen
//! `HydrologyFieldSet` and returns a complete proposal, and the runtime decides
//! whether that proposal ever becomes authoritative.
//!
//! Every substage reads the state the previous one produced and writes a
//! complete delta. No cell observes another cell's same-substage write, which
//! is what makes the result independent of iteration order — and therefore what
//! makes a chunk seam behave like an interior face instead of like a direction
//! the solver happens to sweep.
//!
//! See `plans/hydrology.md` §5-§8.

mod evolution;
mod numeric;
mod parameters;
mod plan_cache;
mod plan_keys;
mod projection;
mod proposal;
mod receipts;
mod records;
mod resolution;
mod workers;

pub use evolution::{HydrologyEvolutionModel, allocate_largest_remainder, groundwater_head_mm};
pub use numeric::{HydrologyForcingAccount, HydrologyNumericTick, HydrologyOrigin};
pub use parameters::{HYDROLOGY_AGGREGATION_ARITY, HydrologyEvolutionLimits, process, substage};
pub use plan_cache::HydrologyPlanCache;
pub use projection::{
    HydrologyCellProjection, HydrologyEdgeProjection, HydrologySubstageProjection,
};
pub use proposal::{
    ForcingOriginIdentity, HydrologyCoarseMember, HydrologyCoarseProcess, HydrologyEventEffect,
    HydrologyEventKind, HydrologyEventPlan, HydrologyEvolutionProposal, HydrologyEvolutionRequest,
    HydrologyProperty, HydrologyProposalParts, HydrologyRepresentationChange,
    HydrologyTerminalLeaf, absent_fingerprint, forcing_applied_fingerprint,
    forcing_settlement_fingerprint, resolution_fingerprint, volume_fingerprint,
};
pub use receipts::{
    HydrologyConservationParts, HydrologyConservationReceipt, HydrologyReceiptTotals,
    validate_boundary_transfers, validate_paired_transfers,
};
pub use records::{
    HydrologyBucket, HydrologyCellChange, HydrologyEdgeChange, HydrologyError,
    HydrologyForcingAllocation, HydrologyForcingSettlement, HydrologyTransferParts,
    HydrologyTransferReceipt,
};
pub use resolution::{
    CappedShare, HydrologyBlockKey, HydrologyConstitutiveKey, HydrologyResolutionPlan,
    HydrologyResolutionPolicy, allocate_capped, block_edge, clamp_to_allocatable,
    representation_change,
};
pub use workers::HydrologyWorkers;
