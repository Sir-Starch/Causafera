// The inventory test includes an integration-test fixture by path; that file names
// this crate the way an integration test does.
#[cfg(test)]
extern crate self as causafera_runtime;

mod active_region_recipe;
mod actors;
mod benchmark;
mod benchmark_validation;
mod benchmark_workloads;
mod bootstrap;
mod bounded_snapshot;
mod bundle;
mod carrier;
mod causal_ledger;
#[cfg(test)]
mod causal_shadow;
mod checkpoint_view;
mod config;
#[cfg(test)]
mod continuation_inventory;
#[cfg(test)]
mod digest_inventory;
mod digests;
mod durable;
mod event_order;
mod experiment;
mod field_raster;
mod field_workers;
mod historical_replay;
#[cfg(test)]
mod history_digest_tests;
mod history_reader;
mod history_transaction;
mod hydrology;
mod hydrology_config;
mod hydrology_events;
mod hydrology_history_explanation;
mod hydrology_projection;
mod hydrology_undo;
mod hydrology_validation;
mod legacy_migration;
mod mana;
mod material_surface;
mod observed_tick;
mod pattern_history;
mod physical_roots;
mod population;
mod recipe_identity;
mod resolution;
pub mod runtime;
mod scoped_views;
pub mod snapshot_sections;
mod snapshots;
mod terrain_regions;
mod thermal;
mod thermal_conservation_validation;
mod thermal_events;
mod tick_preimage;
mod tick_transaction;
mod tick_undo;

pub use actors::*;
pub use benchmark::*;
pub use benchmark_validation::MaterialSurfaceLoopBenchmarkError;
pub use benchmark_workloads::*;
pub use bootstrap::*;
pub use bounded_snapshot::*;
pub use bundle::{BundleOptions, BundleRecovery, BundleSave, CheckpointCadence, LostLogicalRange};
pub use carrier::*;
pub use causal_ledger::{
    AuditTap, HydrologyTransferEvidence, MaterialContactEvidence, MaterialExchangeEvidence,
    MaterialGateEvidence, ThermalReservoirEvidence, ThermalTransferEvidence, TickEvidence, Witness,
};
mod continuation_pages;
mod upgrade;
pub use active_region_recipe::{ChunkRectangle, MAX_RECTANGLE_CHUNKS};
pub use checkpoint_view::{CONTINUATION_DIGEST_SCHEMA_VERSION, RecordCursor};
pub use config::*;
pub use digests::*;
pub use durable::*;
pub use event_order::{
    ADMISSION_OPERATION, ADMISSION_PRODUCER_ID, DERIVED_EVENT_KINDS, GENESIS_PRODUCER_ID,
    HYDROLOGY_PROCESS_RANKED_EVENT_KINDS, v10_ordering_table,
};
pub use experiment::*;
pub use historical_replay::{
    AddressedExplanation, AncestryCursor, AncestryPage, AncestryStop, ChildCursor, ChildPage,
    ChildStop, EventLookup, ExplanationJob, ExplanationQuery, HistoricalEvidence, Parents,
    QueryBudget, ReplayJob, ReplayOutcome, ReplayStop, ReplayedTick, TickWitnesses, WitnessPage,
};
pub use history_transaction::{HistoryCommitPhase, RuntimeHistoryResume};
pub use hydrology::*;
pub use hydrology_config::*;
pub use hydrology_events::*;
pub use legacy_migration::{LegacyMigrationProof, SourceCompleteness};
pub(crate) use mana::*;
pub use material_surface::*;
pub use pattern_history::*;
pub use physical_roots::{PhysicalDomain, PhysicalRoots};
pub use population::*;
pub use recipe_identity::runtime_recipe_fingerprint;
pub(crate) use resolution::*;
pub use runtime::*;
pub use snapshot_sections::*;
pub use snapshots::*;
pub(crate) use thermal::*;
pub(crate) use tick_transaction::*;
pub use upgrade::{UpgradeProof, upgrade_bundle_to_v10};
