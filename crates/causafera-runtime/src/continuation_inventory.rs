//! What determines the future of a run, field by field and read by read.
//!
//! Every field of the runtime, its hydrology state, its systems and its
//! scheduler has exactly one class, and every place authoritative code reads
//! causal history is declared. An unclassified field or an undeclared read fails
//! this target. See `docs/rfc/RFC-PERSIST-003.md`, "Continuation state".
//!
//! The classes are claims, so the tests also check them: erasing everything
//! declared to be evidence or telemetry must leave the future unchanged, and
//! everything declared to be scratch must be empty at a completed tick.
//!
//! Domain types held by a field are classified as one unit; their own fields are
//! covered by the domain's snapshot codec, not by this table.

/// The classes of RFC-PERSIST-003.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// Persisted as state and part of continuation identity.
    Continuation,
    /// Fixed by the execution recipe; persisted once by reference.
    Recipe,
    /// Rebuilt from persisted state by a stated rule.
    DerivedCache,
    /// Holds nothing at a completed tick.
    Scratch,
    /// Reconstructable by replay; no execution reader.
    DerivedEvidence,
    /// Counted for observation; no execution reader.
    Telemetry,
    /// How this process computes. No result depends on it, and a resumed
    /// session starts at the default.
    ProcessSetting,
}

use Class::{
    Continuation, DerivedCache, DerivedEvidence, ProcessSetting, Recipe, Scratch, Telemetry,
};

/// `(field, class, where it lives today or how it is rebuilt)`.
type Field = (&'static str, Class, &'static str);

const RUNTIME_STATE: &[Field] = &[
    ("config", Recipe, "recipe section"),
    ("traces", DerivedEvidence, "traces section; V9 record store"),
    ("history", DerivedEvidence, "causal-history store"),
    ("tick_history", Scratch, "open tick transaction"),
    ("tick_undo", Scratch, "rollback log"),
    ("mana", Continuation, "mana section"),
    ("thermal_fields", Continuation, "thermal section"),
    ("thermal_active_region", Continuation, "thermal section"),
    (
        "thermal_boundary_records",
        DerivedEvidence,
        "thermal section",
    ),
    ("thermal_reservoirs", Continuation, "thermal section"),
    ("thermal_parameters", Recipe, "thermal section"),
    (
        "pending_thermal_injections",
        Scratch,
        "intake to evolution, one tick",
    ),
    (
        "hydrology",
        Continuation,
        "hydrology section; see HYDROLOGY_STATE",
    ),
    ("thermal_receipts", DerivedEvidence, "thermal section"),
    (
        "thermal_conservation_receipts",
        DerivedEvidence,
        "thermal section",
    ),
    ("resolution", Continuation, "resolution section"),
    ("resolution_policy", Recipe, "resolution policy section"),
    ("carrier_adapters", Continuation, "spatial section"),
    ("active_chunks", Continuation, "spatial section"),
    (
        "actors",
        Continuation,
        "actor objective and subjective sections",
    ),
    (
        "actor_ancestry",
        Continuation,
        "actor objective section; causal origins",
    ),
    ("actor_objects", Continuation, "actor objective section"),
    ("population_aggregates", Continuation, "population section"),
    // Persisted and digested, but no production path ever inserts into it.
    ("aggregate_actor_pool", Continuation, "population section"),
    (
        "bootstrap",
        Continuation,
        "bootstrap section; causal origins",
    ),
    (
        "actor_action_bounds",
        Recipe,
        "copy of config.action_bounds",
    ),
    ("pending_samples", Scratch, "pattern to mana, one tick"),
    ("pattern_history", Continuation, "pattern history section"),
    (
        "material_surfaces",
        Continuation,
        "material surface section",
    ),
    (
        "pending_material_surface_changes",
        Continuation,
        "material surface section",
    ),
    (
        "material_surface_transitions",
        DerivedEvidence,
        "material surface section",
    ),
    (
        "material_surface_gate_transitions",
        DerivedEvidence,
        "material surface section",
    ),
    (
        "material_surface_thermal_transitions",
        DerivedEvidence,
        "material surface section",
    ),
    (
        "latest_physical_trace",
        Continuation,
        "physical counters; causal origin",
    ),
    (
        "latest_mana_trace",
        Continuation,
        "physical counters; causal origin",
    ),
    (
        "executed_experiment_recipe_mana_sources",
        Continuation,
        "applied-input markers",
    ),
    ("advanced_through", Continuation, "recipe completed time"),
    ("physical_events", Telemetry, "physical counters"),
    ("mana_cell_changes", Telemetry, "physical counters"),
    ("mana_physical_effects", Telemetry, "physical counters"),
    ("resolution_changes", Telemetry, "physical counters"),
    ("resolution_transitions", Telemetry, "physical counters"),
    ("perceived_actor_features", Telemetry, "physical counters"),
    ("subjective_actor_objects", Telemetry, "physical counters"),
    ("actor_actions_committed", Telemetry, "physical counters"),
    ("actor_actions_rejected", Telemetry, "physical counters"),
    ("population_births", Telemetry, "physical counters"),
    ("population_deaths", Telemetry, "physical counters"),
    ("population_movements", Telemetry, "physical counters"),
    ("actor_promotions", Telemetry, "physical counters"),
    ("actor_demotions", Telemetry, "physical counters"),
    ("material_activity_events", Telemetry, "physical counters"),
    (
        "next_actor_id",
        Continuation,
        "physical counters; identity allocator",
    ),
    ("last_mana_changes", Telemetry, "physical counters"),
    (
        "physical_scan_count",
        Telemetry,
        "not persisted; restarts at zero",
    ),
    ("failure", Scratch, "a failed tick rolls back"),
    (
        "field_workers",
        ProcessSetting,
        "the process's thread pool; `v10_workers` compares runs",
    ),
    (
        "kept_digests",
        DerivedCache,
        "digests of the pages of a shared registry and ground, rebuilt by the next root",
    ),
];

const HYDROLOGY_STATE: &[Field] = &[
    ("enabled", Recipe, "config"),
    ("fields", Continuation, "hydrology section"),
    ("conveyance", Continuation, "hydrology section"),
    ("boundaries", Continuation, "hydrology section"),
    ("metrics", Continuation, "hydrology section"),
    ("active", Continuation, "hydrology section"),
    ("resolution", Continuation, "hydrology section"),
    ("resolution_policy", Recipe, "config"),
    (
        "forcing",
        Continuation,
        "hydrology section; applied markers",
    ),
    (
        "registry",
        Continuation,
        "hydrology section; subject identities",
    ),
    // Numbers aggregation nodes, which V10 does not create.
    ("next_node_id", DerivedEvidence, "hydrology section"),
    ("receipts", DerivedEvidence, "hydrology section"),
    (
        "conservation_receipts",
        DerivedEvidence,
        "hydrology section",
    ),
    ("retained_batches", DerivedEvidence, "hydrology section"),
];

/// Every system holds the shared state handle and its next execution time.
const SYSTEM_HANDLE: Field = ("state", DerivedCache, "Runtime::assemble");
const SYSTEM_TIME: Field = ("next_time", DerivedCache, "restore_time(completed tick)");

const SYSTEMS: &[(&str, &str, &[Field])] = &[
    ("actors/action.rs", "ActorActionSystem", &[]),
    ("actors/cognition.rs", "ActorCognitionSystem", &[]),
    ("actors/perception.rs", "ActorPerceptionSystem", &[]),
    ("experiment.rs", "ExperimentRecipeManaSourceSystem", &[]),
    (
        "hydrology.rs",
        "HydrologyRuntimeSystem",
        &[
            ("terrain", DerivedCache, "world seed and resident chunks"),
            (
                "plan",
                DerivedCache,
                "compared with substrate, boundaries, metrics, levels and policy",
            ),
        ],
    ),
    (
        "mana.rs",
        "ManaEffectsSystem",
        &[("parameters", Recipe, "config")],
    ),
    (
        "mana.rs",
        "ManaRuntimeSystem",
        &[("parameters", Recipe, "config")],
    ),
    (
        "pattern_history.rs",
        "PhysicalPatternSystem",
        &[("schedule", Recipe, "config")],
    ),
    ("population.rs", "PopulationLifecycleSystem", &[]),
    ("resolution.rs", "ResolutionRuntimeSystem", &[]),
    ("thermal.rs", "ThermalEvolutionSystem", &[]),
    ("thermal.rs", "ThermalReservoirSystem", &[]),
];

const PATTERN_HISTORY: &[Field] = &[
    ("per_pattern", Continuation, "pattern history section"),
    ("insertion_order", Continuation, "pattern history section"),
    ("per_pattern_cap", Recipe, "config"),
    ("global_cap", Recipe, "config"),
];

const BOOTSTRAP_STATE: &[Field] = &[
    ("record", Continuation, "bootstrap section"),
    ("stage_results", Continuation, "bootstrap section"),
];

const SCHEDULER: &[Field] = &[
    ("config", Recipe, "recipe section"),
    ("current_time", DerivedCache, "completed tick"),
    ("phases", Recipe, "Runtime::assemble registrations"),
    (
        "next_system_id",
        DerivedCache,
        "Runtime::assemble registrations",
    ),
];

const RUNTIME: &[Field] = &[
    ("scheduler", DerivedCache, "see SCHEDULER"),
    ("state", Continuation, "see RUNTIME_STATE"),
    ("scheduler_registrations", Recipe, "Runtime::assemble"),
    ("snapshot_budget", Recipe, "fixed refusal limit"),
    ("hydrology_section_budget", Recipe, "fixed refusal limit"),
    ("counted_from_tick", Telemetry, "where this process resumed"),
];

/// Why authoritative code, or anything beside it, reads causal history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reader {
    /// The read changes what the world does next. V10 must replace it with the
    /// named typed continuation rule before the history store can go.
    Execution(&'static str),
    /// Checks imported state. V10 validates typed origins instead.
    ImportValidation,
    /// Builds evidence or checks it; replay reconstructs it.
    Evidence,
}

use Reader::{Evidence, Execution, ImportValidation};

/// `(file, function, why)` for every call that reads causal history.
const HISTORY_READERS: &[(&str, &str, Reader)] = &[
    // Genesis, not a tick: the fingerprint it computes is persisted state.
    (
        "bootstrap.rs",
        "stage_result_fingerprint",
        Execution("fingerprint the effects while genesis commits them"),
    ),
    (
        "bootstrap.rs",
        "execute",
        Execution("collect each stage's effects as genesis commits them"),
    ),
    ("bootstrap.rs", "replay_stage_effects", ImportValidation),
    (
        "bootstrap.rs",
        "replay_stage_effects_bounded",
        ImportValidation,
    ),
    (
        "experiment.rs",
        "execute",
        Execution("derive the source event's address before commit"),
    ),
    (
        "causal_ledger.rs",
        "descends_from_anchor",
        Execution("V9 only; V10 answers from the handle table's anchor epoch"),
    ),
    (
        "pattern_history.rs",
        "trace_descends_from",
        Execution("the ancestry walk behind the mana anchor; removed with it"),
    ),
];

#[cfg(test)]
mod tests;
