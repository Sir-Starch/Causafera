mod influence;

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::digest_inventory::support_hydrology;
use crate::{Runtime, RuntimeConfig, RuntimeSnapshotData, RuntimeState};

fn source(file: &str) -> String {
    let path = format!("{}/{file}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// Field names of `struct name`, in declaration order.
fn declared_fields(file: &str, name: &str) -> BTreeSet<String> {
    let source = source(file);
    let header = format!("struct {name} {{\n");
    let body = source
        .split_once(&header)
        .unwrap_or_else(|| panic!("{name} in {file}"))
        .1
        .split_once("\n}")
        .expect("closing brace")
        .0;
    body.lines()
        .filter_map(|line| {
            let line = line.strip_prefix("    ")?;
            if line.starts_with([' ', '/', '#']) {
                return None;
            }
            let (head, _) = line.split_once(':')?;
            Some(head.rsplit(' ').next()?.to_owned())
        })
        .collect()
}

fn assert_classified(file: &str, name: &str, table: &[Field]) {
    let listed: BTreeSet<String> = table.iter().map(|field| field.0.to_owned()).collect();
    assert_eq!(listed.len(), table.len(), "{name} repeats a field");
    assert_eq!(declared_fields(file, name), listed, "{name}");
}

#[test]
fn every_field_has_one_class() {
    assert_classified("src/runtime.rs", "RuntimeState", RUNTIME_STATE);
    assert_classified("src/runtime.rs", "Runtime", RUNTIME);
    assert_classified("src/hydrology.rs", "HydrologyRuntimeState", HYDROLOGY_STATE);
    assert_classified(
        "src/pattern_history.rs",
        "PhysicalPatternHistory",
        PATTERN_HISTORY,
    );
    assert_classified("src/bootstrap.rs", "BootstrapRuntimeState", BOOTSTRAP_STATE);
    assert_classified("../causafera-core/src/scheduler.rs", "Scheduler", SCHEDULER);
    for (file, name, extra) in SYSTEMS {
        let mut table = vec![SYSTEM_HANDLE, SYSTEM_TIME];
        table.extend_from_slice(extra);
        assert_classified(&format!("src/{file}"), name, &table);
    }
}

#[test]
fn every_system_is_listed() {
    let mut found = BTreeSet::new();
    for_each_source(|_, text| {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("impl System for ") {
                found.insert(rest.trim_end_matches(" {").to_owned());
            }
        }
    });
    let listed: BTreeSet<String> = SYSTEMS.iter().map(|entry| entry.1.to_owned()).collect();
    assert_eq!(found, listed);
}

/// Each production source file, without its trailing test module.
fn for_each_source(mut visit: impl FnMut(&str, &str)) {
    let root = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
    let mut directories = vec![root.clone()];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).expect("sources") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                directories.push(path);
                continue;
            }
            let name = path
                .strip_prefix(&root)
                .expect("under src")
                .to_string_lossy()
                .into_owned();
            let is_test = name.ends_with("tests.rs") || name.ends_with("_test.rs");
            if is_test || !name.ends_with(".rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source");
            let production = text
                .split_once("\n#[cfg(test)]\nmod ")
                .map_or(text.as_str(), |(before, _)| before);
            visit(&name, production);
        }
    }
}

/// Calls that answer from the causal trace store. `traces` as the receiver
/// distinguishes these from the many ordinary collections with the same verbs.
const READS: [&str; 7] = [
    "traces.event(",
    "traces.next_trace_id(",
    "traces.iter_hot(",
    "traces.export_snapshot(",
    "traces.export_snapshot_durable(",
    ".latest_matching_event_before(",
    "trace_descends_from(",
];

/// Files whose history reads serve queries, imports, migration or persistence.
/// Some of their code runs inside a tick (`history_transaction.rs` writes the
/// records), but no read in them selects what the world does next.
/// `causal_shadow.rs` is compiled for tests only and only compares answers.
const OUTSIDE_THE_TICK: [&str; 8] = [
    "causal_shadow.rs",
    "runtime.rs",
    "history_reader.rs",
    "history_transaction.rs",
    "hydrology_history_explanation.rs",
    "hydrology_validation.rs",
    "bounded_snapshot.rs",
    "snapshot_sections.rs",
];

/// Functions of `material_surface.rs` that validate imported or recorded state.
const MATERIAL_SURFACE_CHECKS: [&str; 2] = ["validate_", "prior_material_surface_"];

fn function_of(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let line = line.strip_prefix("pub(crate) ").unwrap_or(line);
    let line = line.strip_prefix("pub(super) ").unwrap_or(line);
    let line = line.strip_prefix("pub ").unwrap_or(line);
    let rest = line.strip_prefix("fn ")?;
    rest.split(['(', '<']).next()
}

#[test]
fn every_history_read_beside_the_tick_is_declared() {
    let mut found = BTreeSet::new();
    for_each_source(|file, text| {
        if OUTSIDE_THE_TICK.contains(&file) || file.starts_with("legacy_migration") {
            return;
        }
        let mut function = "";
        // `traces` and its method are sometimes split across lines.
        let joined = text.replace("traces\n", "traces");
        for line in joined.lines() {
            if let Some(name) = function_of(line) {
                function = name;
            }
            let compact: String = line.split_whitespace().collect();
            let defines = function_of(line) == Some("trace_descends_from");
            if READS.iter().any(|read| compact.contains(read)) || defines {
                found.insert((file.to_owned(), function.to_owned()));
            }
        }
    });

    // The material-surface checks share their file with tick code, so they are
    // separated by name; `stage_material_surface_evidence` only builds evidence.
    let other: BTreeMap<(&str, &str), Reader> = found
        .iter()
        .filter(|(file, _)| file == "material_surface.rs")
        .map(|(file, function)| {
            let reader = if MATERIAL_SURFACE_CHECKS
                .iter()
                .any(|prefix| function.starts_with(prefix))
            {
                ImportValidation
            } else if function.contains("evidence") {
                Evidence
            } else {
                panic!("undeclared history read in {file}::{function}")
            };
            ((file.as_str(), function.as_str()), reader)
        })
        .collect();

    let declared: BTreeSet<(String, String)> = HISTORY_READERS
        .iter()
        .map(|(file, function, _)| ((*file).to_owned(), (*function).to_owned()))
        .collect();
    let undeclared: BTreeSet<_> = found
        .iter()
        .filter(|(file, function)| !other.contains_key(&(file.as_str(), function.as_str())))
        .cloned()
        .collect();
    assert_eq!(undeclared, declared);
    assert!(
        HISTORY_READERS.iter().all(|reader| match reader.2 {
            Execution(rule) => !rule.is_empty(),
            ImportValidation => true,
            Evidence => false,
        }),
        "every execution read names the replacement V10 owes"
    );
}

fn worlds() -> Vec<(&'static str, RuntimeConfig, u64)> {
    vec![
        ("loop", crate::benchmark::production_loop_config(1_705), 20),
        ("wet", support_hydrology::wet_runtime_config(), 6),
    ]
}

/// The part of a run that the table calls state, with evidence and telemetry
/// removed.
fn continuation(state: &RuntimeState) -> RuntimeSnapshotData {
    let mut data = state.export_snapshot();
    erase_snapshot(&mut data);
    data
}

fn erase_snapshot(data: &mut RuntimeSnapshotData) {
    data.traces.events.clear();
    data.thermal.boundary_records.clear();
    data.thermal.receipt_batches.clear();
    data.thermal.transfer_receipts.clear();
    data.thermal.conservation_receipts.clear();
    data.material_surfaces.transitions.clear();
    data.material_surfaces.gate_transitions.clear();
    data.material_surfaces.thermal_transitions.clear();
    data.hydrology.next_node_id = 0;
    data.hydrology.receipts.clear();
    data.hydrology.conservation_receipts.clear();
    data.hydrology.retained_batches.clear();
    let counters = &mut data.physical_counters;
    counters.physical_events = 0;
    counters.mana_cell_changes = 0;
    counters.mana_physical_effects = 0;
    counters.resolution_changes = 0;
    counters.resolution_transitions = 0;
    counters.perceived_actor_features = 0;
    counters.subjective_actor_objects = 0;
    counters.actor_actions_committed = 0;
    counters.actor_actions_rejected = 0;
    counters.population_births = 0;
    counters.population_deaths = 0;
    counters.population_movements = 0;
    counters.actor_promotions = 0;
    counters.actor_demotions = 0;
    counters.material_activity_events = 0;
    counters.last_mana_changes = 0;
}

/// Drop, in the live state, what the table says no execution path reads.
/// `traces` and `history` stay: the declared readers still need them.
fn erase_evidence_and_telemetry(state: &mut RuntimeState) {
    state.thermal_boundary_records.clear();
    state.thermal_receipts.clear();
    state.thermal_conservation_receipts.clear();
    state.material_surface_transitions.clear();
    state.material_surface_gate_transitions.clear();
    state.material_surface_thermal_transitions.clear();
    state.hydrology.receipts.clear();
    state.hydrology.conservation_receipts.clear();
    state.hydrology.retained_batches.clear();
    state.physical_events = 0;
    state.mana_cell_changes = 0;
    state.mana_physical_effects = 0;
    state.resolution_changes = 0;
    state.resolution_transitions = 0;
    state.perceived_actor_features = 0;
    state.subjective_actor_objects = 0;
    state.actor_actions_committed = 0;
    state.actor_actions_rejected = 0;
    state.population_births = 0;
    state.population_deaths = 0;
    state.population_movements = 0;
    state.actor_promotions = 0;
    state.actor_demotions = 0;
    state.material_activity_events = 0;
    state.last_mana_changes = 0;
    state.physical_scan_count = 0;
}

fn assert_same(name: &str, tick: u64, expected: &RuntimeSnapshotData, found: &RuntimeSnapshotData) {
    macro_rules! section {
        ($($field:ident),+) => {$(
            assert!(
                expected.$field == found.$field,
                "{name}: tick {tick}: `{}` diverged", stringify!($field)
            );
        )+};
    }
    section!(
        recipe,
        spatial,
        mana,
        thermal,
        hydrology,
        resolution,
        resolution_policy,
        pattern_history,
        physical_counters,
        material_surfaces,
        actors_objective,
        actors_subjective,
        population,
        bootstrap,
        traces,
        experiment_recipe_mana_source_receipts,
        experiment_manifest
    );
}

#[test]
fn erasing_evidence_and_telemetry_leaves_the_future_unchanged() {
    for (name, config, ticks) in worlds() {
        let mut control = Runtime::new(config.clone()).expect("control");
        let mut erased = Runtime::new(config).expect("erased");
        for tick in 1..=ticks {
            erase_evidence_and_telemetry(&mut erased.lock_state().expect("state"));
            control.run_ticks(1).expect("control tick");
            erased
                .run_ticks(1)
                .unwrap_or_else(|error| panic!("{name}: tick {tick}: {error}"));
            let expected = continuation(&control.lock_state().expect("state"));
            let found = continuation(&erased.lock_state().expect("state"));
            assert_same(name, tick, &expected, &found);
        }
    }
}

#[test]
fn scratch_is_empty_at_every_completed_tick() {
    for (name, config, ticks) in worlds() {
        let mut runtime = Runtime::new(config).expect("construction");
        for tick in 0..=ticks {
            {
                let state = runtime.lock_state().expect("state");
                assert!(state.tick_history.is_none(), "{name}: tick {tick}");
                assert!(
                    state.pending_thermal_injections.is_empty(),
                    "{name}: tick {tick}"
                );
                assert!(state.pending_samples.is_empty(), "{name}: tick {tick}");
                assert!(state.failure.is_none(), "{name}: tick {tick}");
            }
            runtime.run_ticks(1).expect("tick");
        }
    }
}

#[test]
fn a_resumed_run_has_the_same_continuation_as_an_uninterrupted_one() {
    for (name, config, ticks) in worlds() {
        let mut control = Runtime::new(config).expect("control");
        control.run_ticks(ticks / 2).expect("prefix");
        let data = control.export_snapshot_with_full_history().expect("export");
        let mut resumed = Runtime::from_snapshot(data).expect("resume");
        for tick in ticks / 2 + 1..=ticks {
            control.run_ticks(1).expect("control tick");
            resumed.run_ticks(1).expect("resumed tick");
            let expected = continuation(&control.lock_state().expect("state"));
            let found = continuation(&resumed.lock_state().expect("state"));
            assert_same(name, tick, &expected, &found);
        }
    }
}
