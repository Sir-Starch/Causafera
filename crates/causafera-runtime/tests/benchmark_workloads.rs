//! Pre-extraction observer recipe oracle.
//! This is measurement configuration, not a production bootstrap default.

// Compile the actual observer example against runtime's headless dependencies.
// Its main is never executed by this test binary.
#[allow(dead_code)]
#[path = "../../../apps/observer/src-tauri/examples/hydrology_bench.rs"]
mod observer_benchmark;

use causafera_geography::{HydrologyBoundaryCondition, HydrologyCellKey, HydrologyGridMetric};
use causafera_runtime::{
    ActiveChunkShape, HYDROLOGY_BOOTSTRAP_PARAMETERS_SCHEMA_V1, HYDROLOGY_LIMITS_SCHEMA_V1,
    HydrologyBootstrapParameters, HydrologyConfig, HydrologyForcingSpec, RuntimeConfig,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId, WaterVolume};
use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroU64};

fn nz32(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("the value is positive")
}

fn nz64(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).expect("the value is positive")
}

fn chart() -> SpatialChartId {
    SpatialChartId::new(1)
}

fn cell(ordinal: u16) -> HydrologyCellKey {
    HydrologyCellKey::new(
        ChartChunkCoord::new(chart(), ChunkCoord::new(0, 0, 0)),
        ordinal,
    )
    .expect("the ordinal is in range")
}

/// Substrate and initial storage that actually move water.
///
/// The transmissivities matter: `floor(transmissivity * millis / (1000 * edge))`
/// is zero for a small one, and a workload whose every conductance floors to
/// zero measures a solver that had nothing to do.
fn parameters(conductive: bool) -> HydrologyBootstrapParameters {
    HydrologyBootstrapParameters {
        schema_version: HYDROLOGY_BOOTSTRAP_PARAMETERS_SCHEMA_V1,
        default_surface_capacity: WaterVolume::new(4_000_000_000),
        default_soil_capacity: WaterVolume::new(4_000_000_000),
        default_groundwater_capacity: WaterVolume::new(4_000_000_000),
        initial_surface: WaterVolume::new(20_000_000),
        initial_soil: WaterVolume::new(100_000),
        initial_groundwater: WaterVolume::new(50_000),
        infiltration_rate_mm_per_second: 200,
        percolation_fraction_num: 1,
        percolation_fraction_den: nz32(4),
        specific_yield_num: 1,
        specific_yield_den: nz32(5),
        aquifer_base_offset_mm: -2_500,
        baseflow_threshold: WaterVolume::new(500),
        baseflow_fraction_num: 1,
        baseflow_fraction_den: nz32(8),
        // Zero transmissivity is the honest way to ask for a vertical-only
        // workload: no conductance means no lateral face is ever evaluated.
        base_surface_transmissivity_mm3_per_second: if conductive { 5_000_000 } else { 0 },
        base_groundwater_transmissivity_mm3_per_second: if conductive { 1_000_000 } else { 0 },
        roughness_reference_mm: nz64(50),
        conveyance_capacity: WaterVolume::new(100_000),
        conveyance_initial_storage: WaterVolume::new(1_000),
        conveyance_inlet_capacity_per_tick: WaterVolume::new(10_000),
        conveyance_release_fraction_num: 1,
        conveyance_release_fraction_den: nz32(4),
        default_boundary: HydrologyBoundaryCondition::CLOSED,
        chart_overrides: BTreeMap::new(),
        cell_overrides: BTreeMap::new(),
    }
}

fn config(radius: u8, shape: ActiveChunkShape, conductive: bool, forcing: bool) -> RuntimeConfig {
    let mut config = RuntimeConfig::new(WORLD_SEED);
    config.active_chunk_radius = radius;
    config.active_chunk_shape = shape;
    config.hydrology = HydrologyConfig {
        enabled: true,
        grid_metrics: [(
            chart(),
            HydrologyGridMetric::new(nz64(1_000_000), nz64(1_000), nz64(1_000)),
        )]
        .into_iter()
        .collect(),
        bootstrap_parameters: Some(parameters(conductive)),
        forcing_schedule: if forcing {
            vec![HydrologyForcingSpec {
                forcing_id: 1,
                scheduled_tick: 3,
                targets: vec![(cell(0), nz64(1)), (cell(1), nz64(3))],
                precipitation_volume: WaterVolume::new(900_000),
                potential_et_volume: WaterVolume::new(120_000),
                external_inflow_volume: WaterVolume::ZERO,
            }]
        } else {
            Vec::new()
        },
        resolution_policy: causafera_domains::HydrologyResolutionPolicy::enabled(4)
            .expect("level four is the maximum"),
        limits_schema: HYDROLOGY_LIMITS_SCHEMA_V1,
    };
    config
}

const WORLD_SEED: u64 = 20_260_731;

#[test]
fn shared_workload_matches_original_observer_recipe_and_encoding() {
    for radius in [0, 1] {
        for shape in [ActiveChunkShape::Line, ActiveChunkShape::Area] {
            for conductive in [false, true] {
                for forcing in [false, true] {
                    let old = config(radius, shape, conductive, forcing);
                    let shared = causafera_runtime::hydrology_benchmark_config(
                        radius, shape, conductive, forcing,
                    );
                    assert_eq!(old, shared);
                    assert_eq!(
                        causafera_runtime::runtime_recipe_fingerprint(&old),
                        causafera_runtime::runtime_recipe_fingerprint(&shared)
                    );
                }
            }
        }
    }
}
