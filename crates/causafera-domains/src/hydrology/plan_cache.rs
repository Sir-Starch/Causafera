//! Keeping a tick's resolution plan for the next one.
//!
//! A plan is a pure function of the resident substrate, the exterior boundary
//! records, the metrics, the levels and the policy. The cache holds a copy of
//! all of them and reuses the plan only while every one compares equal, so
//! there is no invalidation to forget.

use std::sync::Arc;

use causafera_geography::{HydraulicSubstrateCell, HydrologyBoundaryMap, HydrologyGridMetrics};
use causafera_types::ChartChunkCoord;

use super::{
    HydrologyError, HydrologyEvolutionRequest, HydrologyResolutionPlan, HydrologyResolutionPolicy,
    HydrologyWorkers,
};
use causafera_geography::HydrologyFieldSet;

struct Inputs {
    /// Each resident chunk with its substrate and its requested level.
    chunks: Vec<(ChartChunkCoord, Option<u8>, Arc<[HydraulicSubstrateCell]>)>,
    boundaries: HydrologyBoundaryMap,
    metrics: HydrologyGridMetrics,
    policy: HydrologyResolutionPolicy,
}

impl Inputs {
    fn of(state: &HydrologyFieldSet, request: &HydrologyEvolutionRequest<'_>) -> Self {
        Self {
            chunks: state
                .fields()
                .iter()
                .map(|(chunk, field)| (*chunk, level(request, *chunk), field.shared_substrate()))
                .collect(),
            boundaries: request.boundaries.clone(),
            metrics: request.metrics.clone(),
            policy: request.resolution_policy,
        }
    }

    fn still_hold(
        &self,
        state: &HydrologyFieldSet,
        request: &HydrologyEvolutionRequest<'_>,
    ) -> bool {
        self.policy == request.resolution_policy
            && self.chunks.len() == state.fields().len()
            && self.chunks.iter().zip(state.fields()).all(
                |((chunk, held_level, substrate), (resident, field))| {
                    chunk == resident
                        && *held_level == level(request, *resident)
                        && substrate[..] == *field.substrate()
                },
            )
            && self.boundaries == *request.boundaries
            && self.metrics == *request.metrics
    }
}

fn level(request: &HydrologyEvolutionRequest<'_>, chunk: ChartChunkCoord) -> Option<u8> {
    request.resolution.get(&chunk).map(|state| state.level())
}

/// The last resolution plan built and what it was built from.
///
/// Derived data: it is never persisted, and dropping it changes nothing but the
/// time the next tick takes.
#[derive(Default)]
pub struct HydrologyPlanCache {
    held: Option<(Inputs, HydrologyResolutionPlan)>,
    builds: u64,
}

impl HydrologyPlanCache {
    /// How many plans this cache has built.
    pub fn builds(&self) -> u64 {
        self.builds
    }

    pub(super) fn plan(
        &mut self,
        state: &HydrologyFieldSet,
        request: &HydrologyEvolutionRequest<'_>,
        workers: &HydrologyWorkers,
    ) -> Result<&HydrologyResolutionPlan, HydrologyError> {
        // A plan that no longer holds is dropped here, before its replacement is
        // built: in a large world each is hundreds of megabytes.
        let kept = self
            .held
            .take()
            .filter(|held| held.0.still_hold(state, request));
        let held = match kept {
            Some(held) => held,
            None => {
                let plan = HydrologyResolutionPlan::build_with(
                    state,
                    request.boundaries,
                    request.metrics,
                    request.resolution,
                    request.resolution_policy,
                    workers,
                )?;
                self.builds += 1;
                (Inputs::of(state, request), plan)
            }
        };
        Ok(&self.held.insert(held).1)
    }
}
