//! P0 legacy numerical and persisted-continuation oracles, independent of digest distance.
//! Golden envelopes are bounded snapshots and require the matching causal history for resume.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use causafera_persistence::SnapshotEnvelope;
use causafera_runtime::snapshot_sections::*;
use causafera_runtime::{
    ActiveChunkShape, BundleOptions, Runtime, RuntimeConfig, RuntimeSnapshotData,
    history_anchor_from_bounded_envelope, hydrology_benchmark_config,
};
use flate2::read::GzDecoder;
use serde_json::{Value, json};

const TICKS: u64 = 12;

fn config(populated: bool) -> RuntimeConfig {
    let mut config = hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true);
    if populated {
        config.actor_count = 2;
        config.sensor_count = 1;
        config.bootstrap_population = 16;
        config.mana_parameters.effect_threshold = 1;
        config.mana_parameters.effect_hysteresis = 0;
    }
    config
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/performance-continuation")
}

fn read_golden(path: &Path) -> Vec<u8> {
    let compressed = fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut bytes = Vec::new();
    GzDecoder::new(compressed.as_slice())
        .take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .unwrap();
    assert!(bytes.len() <= 64 * 1024 * 1024, "bounded golden decode");
    bytes
}

fn assert_typed_sections(envelope: &SnapshotEnvelope, data: &RuntimeSnapshotData) {
    let section = |id| {
        envelope
            .sections
            .get(&u64::from(id))
            .expect("continuation section")
            .bytes
            .as_slice()
    };
    macro_rules! check {
        ($decoder:ident, $id:ident, $field:ident) => {
            assert!(
                $decoder(section($id)).unwrap() == data.$field,
                "typed {}",
                stringify!($field)
            );
        };
    }
    check!(
        decode_runtime_recipe_section,
        SECTION_RUNTIME_RECIPE,
        recipe
    );
    check!(decode_spatial_section, SECTION_SPATIAL_CHUNKS, spatial);
    check!(decode_mana_section, SECTION_MANA_FIELDS, mana);
    check!(decode_thermal_section, THERMAL_SECTION_ID, thermal);
    check!(decode_hydrology_section, HYDROLOGY_SECTION_ID, hydrology);
    check!(
        decode_pattern_history_section,
        SECTION_PATTERN_HISTORY,
        pattern_history
    );
    check!(
        decode_physical_counters_section,
        SECTION_PHYSICAL_COUNTERS,
        physical_counters
    );
    check!(
        decode_material_surface_section,
        MATERIAL_SURFACE_SECTION_ID,
        material_surfaces
    );
    check!(
        decode_actor_objective_section,
        SECTION_ACTOR_OBJECTIVE,
        actors_objective
    );
    check!(
        decode_actor_subjective_section,
        SECTION_ACTOR_SUBJECTIVE,
        actors_subjective
    );
    check!(
        decode_experiment_recipe_mana_source_receipts_section,
        SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS,
        experiment_recipe_mana_source_receipts
    );
    let (resolution, policy) =
        decode_resolution_section(section(SECTION_RESOLUTION_FIELD)).unwrap();
    assert_eq!(resolution, data.resolution);
    assert_eq!(policy, data.resolution_policy);
    let (population, bootstrap) =
        decode_population_section(section(SECTION_POPULATION_BOOTSTRAP)).unwrap();
    assert_eq!(population, data.population);
    assert_eq!(bootstrap, data.bootstrap);
    assert!(data.experiment_manifest.is_none());
    assert!(
        !envelope
            .sections
            .contains_key(&u64::from(SECTION_EXPERIMENT_MANIFEST))
    );
    assert!(
        !envelope
            .sections
            .contains_key(&u64::from(SECTION_CAUSAL_TRACES))
    );
}

/// Source anchors are a separate projection from measurable numerical state.
fn projection(data: &RuntimeSnapshotData) -> Value {
    let chunk = |c: causafera_types::ChartChunkCoord| {
        json!([c.chart.raw(), c.chunk.x, c.chunk.y, c.chunk.z])
    };
    json!({
        "tick": data.recipe.completed_time.raw(),
        "numeric": {
            "water": data.hydrology.fields.fields().iter().map(|(c,f)|json!({"chunk":chunk(*c),"storage":f.cells().iter().map(|c| {
                let s=c.storage(); [s.surface.get(),s.soil.get(),s.groundwater.get()]
            }).collect::<Vec<_>>() })).collect::<Vec<_>>(),
            "conveyance": data.hydrology.conveyance.edges().iter().map(|(key,e)|json!({"key":format!("{key:?}"),"storage":e.storage().get()})).collect::<Vec<_>>(),
            "mana": data.mana.fields.iter().map(|f|json!({"chunk":chunk(f.chunk),"intensity":f.intensity})).collect::<Vec<_>>(),
            "thermal": data.thermal.field_set.fields.iter().map(|f|json!({"chunk":chunk(f.chunk),"energy":f.energy})).collect::<Vec<_>>(),
            "reservoirs": data.thermal.reservoirs.iter().map(|r|json!([r.id.raw(),r.budget])).collect::<Vec<_>>(),
            "material": data.material_surfaces.records.iter().map(|r|json!({"id":format!("{:?}",r.id),"condition":r.surface.condition,"contacts":r.surface.contact_count,"heat":r.surface.thermal.retained_energy.get(),"gate":r.surface.gate.active})).collect::<Vec<_>>(),
            "actors": data.actors_objective.actors.iter().map(|(id,a)|json!({"id":id.raw(),"position":[a.body.position.x,a.body.position.y,a.body.position.z],"energy":a.body.energy})).collect::<Vec<_>>(),
            "population": data.population.aggregates.iter().map(|a|json!({"chunk":chunk(a.chart),"count":a.count,"births":a.births,"deaths":a.deaths,"material_inflow":a.material_inflow,"material_outflow":a.material_outflow})).collect::<Vec<_>>(),
            "counters": {"physical_events":data.physical_counters.physical_events,"mana_cell_changes":data.physical_counters.mana_cell_changes,"mana_physical_effects":data.physical_counters.mana_physical_effects,"material_activity_events":data.physical_counters.material_activity_events,"actions":data.physical_counters.actor_actions_committed,"features":data.physical_counters.perceived_actor_features},
        },
        "anchors": {
            "water": data.hydrology.fields.fields().values().flat_map(|f|f.cells().iter().map(|c| [c.surface_last_change().raw(),c.soil_last_change().raw(),c.groundwater_last_change().raw(),c.forcing_last_change().raw()])).collect::<Vec<_>>(),
            "mana": data.mana.fields.iter().map(|f|f.last_change.iter().map(|t|t.map(|t|t.raw())).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "thermal": data.thermal.field_set.fields.iter().map(|f|f.last_change.iter().map(|t|t.raw()).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "population": data.population.aggregates.iter().map(|a|a.causal_ancestry.iter().map(|t|t.raw()).collect::<Vec<_>>()).collect::<Vec<_>>(),
        }
    })
}

fn assert_activity(data: &RuntimeSnapshotData, populated: bool) {
    assert!(
        data.hydrology
            .fields
            .fields()
            .values()
            .flat_map(|f| f.cells())
            .any(|c| c.surface_water().get() > 0)
    );
    assert!(
        data.hydrology
            .forcing
            .iter()
            .any(|r| r.applied_at().is_some())
    );
    assert!(
        data.hydrology
            .conservation_receipts
            .values()
            .all(|r| r.residual() == 0)
    );
    assert!(
        data.thermal
            .conservation_receipts
            .iter()
            .all(|r| r.residual == 0)
    );
    assert!(
        data.thermal
            .conservation_receipts
            .iter()
            .any(|r| r.total_cell_energy_after != r.total_cell_energy_before)
    );
    assert!(
        data.mana
            .fields
            .iter()
            .any(|f| f.intensity.iter().any(|v| *v > 0))
    );
    assert_eq!(data.actors_objective.actors.is_empty(), !populated);
    if populated {
        assert!(data.physical_counters.actor_actions_committed > 0);
        assert!(data.physical_counters.perceived_actor_features > 0);
        assert!(
            data.actors_subjective
                .actors
                .iter()
                .any(|(_, a)| a.subjective_scene.is_some())
        );
        assert!(
            data.material_surfaces
                .records
                .iter()
                .any(|r| r.surface.contact_count > 0)
        );
        assert!(
            data.material_surfaces
                .records
                .iter()
                .any(|r| r.surface.condition > i64::try_from(r.surface.contact_count).unwrap() + 1),
            "mana affects contacted material"
        );
    }
}

fn check_case(name: &str, populated: bool) {
    let expected: Vec<Value> = read_golden(&fixtures().join(format!("{name}.ndjson.gz")))
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect();
    assert_eq!(expected.len(), TICKS as usize);
    let mut runtime = Runtime::new(config(populated)).unwrap();
    for tick in 1..=TICKS {
        runtime.tick().unwrap();
        let data = runtime.export_snapshot().unwrap();
        assert!(
            projection(&data) == expected[tick as usize - 1],
            "{name} tick {tick} typed projection"
        );
        let bytes = read_golden(&fixtures().join(format!("{name}-{tick:02}.snap.gz")));
        let golden = SnapshotEnvelope::decode(&bytes).unwrap();
        assert_typed_sections(&golden, &data);
        let actual = runtime.export_bounded_envelope().unwrap();
        assert_eq!(
            history_anchor_from_bounded_envelope(&actual).unwrap(),
            history_anchor_from_bounded_envelope(&golden).unwrap()
        );
        assert!(
            actual.encode().unwrap() == bytes,
            "{name} tick {tick}: all continuation bytes, header and anchor"
        );
    }
    assert_activity(&runtime.export_snapshot().unwrap(), populated);
}

#[test]
fn wet_twelve_tick_continuation_matches_typed_legacy_goldens() {
    check_case("wet1", false);
}

#[test]
fn populated_contact_mana_thermal_continuation_matches_typed_legacy_goldens() {
    check_case("populated-wet1", true);
}

#[test]
fn populated_wet_bundle_preserves_its_uninterrupted_future() {
    // Retain only this test's fresh bundle under target; never remove or overwrite another run.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/p0b2b-resume")
        .join(format!("p{}", std::process::id()));
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    assert!(!root.exists(), "fresh test-owned bundle path");
    let mut continuous = Runtime::new(config(true)).unwrap();
    let mut durable =
        Runtime::create_bundle(config(true), &root, BundleOptions::default()).unwrap();
    for _ in 0..6 {
        assert_eq!(continuous.tick().unwrap(), durable.tick().unwrap());
    }
    durable.save_bundle().unwrap();
    let before = durable.snapshot().unwrap();
    drop(durable);
    let (mut resumed, recovery) = Runtime::open_bundle(&root).unwrap();
    assert_eq!(recovery.replayed_ticks, 0);
    assert!(recovery.lost.is_none());
    assert_eq!(resumed.snapshot().unwrap(), before);
    assert_typed_sections(
        &resumed.export_bounded_envelope().unwrap(),
        &continuous.export_snapshot().unwrap(),
    );
    // Continue beyond the golden horizon too: a saved boundary must preserve the next transition.
    for tick in 7..=13 {
        assert_eq!(
            continuous.tick().unwrap(),
            resumed.tick().unwrap(),
            "future tick {tick}"
        );
        assert_typed_sections(
            &resumed.export_bounded_envelope().unwrap(),
            &continuous.export_snapshot().unwrap(),
        );
    }
    assert_activity(&resumed.export_snapshot().unwrap(), true);
    assert!(resumed.last_checkpoint_error().is_none());
    println!(
        "MARKER:p0b2b_bundle={} saved=6 continued=13 replayed=0",
        root.display()
    );
}
