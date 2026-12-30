//! What a V10 session shows about its ticks, in the claims V9 makes, built from
//! the head state and replayed evidence.
//!
//! The claims cite events by position in a listed table of addresses, counted
//! from one; a position is not a trace number and means nothing outside its
//! answer.

mod bootstrap;
mod job;
mod material;
mod surface_heat;
mod thermal;
mod water;

use std::ops::ControlFlow;
use std::sync::Arc;

use causafera_core::EventAddressV1;
use causafera_explanation::{
    ExplanationClaim, ExplanationFrame, ExplanationIrError, ExplanationReport,
};
use causafera_observer_api::EventReference;
use causafera_persistence::{JournalReader, PageStore};
use causafera_types::{ExperimentId, SimulationTime, TraceId};

use super::{Observed, ReplayCache, ask, query, walk};
use crate::scoped_views::event_reference;
use crate::{EventLookup, MAX_MATERIAL_SURFACE_TRANSITIONS, RuntimeError, TickEvidence};

pub use job::{ExplanationJob, ExplanationQuery};

/// A report whose evidence traces are positions in `events`, counted from one.
#[derive(Clone, Debug, PartialEq)]
pub struct AddressedExplanation {
    pub report: ExplanationReport,
    /// The events cited, ascending and without repeats.
    pub events: Vec<EventAddressV1>,
}

impl AddressedExplanation {
    /// The events as the observer protocol names them, in the same order.
    pub fn event_references(&self) -> Vec<EventReference> {
        self.events.iter().copied().map(event_reference).collect()
    }
}

const INVALID: RuntimeError = RuntimeError::InvalidSnapshot("invalid V10 Explanation");

fn invalid(_: ExplanationIrError) -> RuntimeError {
    INVALID
}

/// The events an answer cites, ascending.
struct Cited(Vec<EventAddressV1>);

impl Cited {
    fn new(mut events: Vec<EventAddressV1>) -> Self {
        events.sort_unstable();
        events.dedup();
        Self(events)
    }

    /// The number a claim cites `address` by. It has to be one of the events.
    fn position(&self, address: EventAddressV1) -> TraceId {
        TraceId::new(self.0.partition_point(|&listed| listed < address) as u64 + 1)
    }

    /// The claims as one frame at `time`, with the events they number.
    fn report(
        self,
        world_seed: u64,
        time: SimulationTime,
        claims: Vec<ExplanationClaim>,
    ) -> Result<AddressedExplanation, RuntimeError> {
        let frame = ExplanationFrame::new(time, claims).map_err(invalid)?;
        let report =
            ExplanationReport::new(ExperimentId::new(world_seed), vec![frame]).map_err(invalid)?;
        debug_assert_eq!(
            report.frames[0]
                .claims
                .iter()
                .flat_map(|claim| &claim.evidence_traces)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            self.0.len(),
        );
        Ok(AddressedExplanation {
            report,
            events: self.0,
        })
    }
}

/// The event of `kind` that closed a tick's accounts, if there was one.
fn conserved(observed: &Observed, kind: u64) -> Option<EventAddressV1> {
    observed
        .witnesses
        .iter()
        .find(|witness| witness.kind.raw() == kind)
        .map(|witness| witness.address)
}

/// What a job reads of the committed history, up to the head it was taken at.
struct Reading {
    journal: JournalReader,
    pages: PageStore,
    cache: Arc<ReplayCache>,
    time: SimulationTime,
    world_seed: u64,
}

impl Reading {
    /// What the committed `tick` showed, if the history up to the head holds it.
    fn replayed_tick(
        &self,
        tick: u64,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Arc<Observed>>, RuntimeError> {
        let asked = ask(&self.journal, &self.pages, &self.cache, tick, cancel)?;
        if asked.cancelled {
            return Ok(None);
        }
        let Some((_, observed)) = asked.shown else {
            return Err(RuntimeError::NoSuchTick { tick });
        };
        Ok(Some(observed))
    }

    /// The replay of the tick `address` names: `None` inside if the history has
    /// no such tick to replay, `None` outside if `cancel` answered `true`.
    fn tick_of(
        &self,
        address: EventAddressV1,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Option<Arc<Observed>>>, RuntimeError> {
        let tick = address.completed_tick;
        if tick <= self.journal.first_tick()? || tick > self.time.raw() {
            return Ok(Some(None));
        }
        Ok(self.replayed_tick(tick, cancel)?.map(Some))
    }

    fn event(
        &self,
        address: EventAddressV1,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<EventLookup, RuntimeError> {
        query::event(&self.journal, &self.pages, &self.cache, address, cancel)
    }

    /// Replays back from the head in spans of as many ticks as a material
    /// window holds, until what was collected is `enough` or the history ends.
    /// `take` collects a tick's evidence and `follow` puts a newer span behind
    /// an older one. Also answers whether the first tick of a history that
    /// began at its founding was reached. `None` if `cancel` answered `true`.
    fn walk_back<S: Default>(
        &self,
        cancel: &mut dyn FnMut() -> bool,
        take: impl Fn(&mut S, TickEvidence),
        follow: impl Fn(&mut S, S),
        enough: impl Fn(&S) -> bool,
    ) -> Result<Option<(S, bool)>, RuntimeError> {
        // The oldest commit is a state, not a tick that can be replayed.
        let first = self.journal.first_tick()?;
        let oldest = first + 1;
        let mut collected = S::default();
        let mut through = self.time.raw();
        while through >= oldest {
            let from = through
                .saturating_sub(MAX_MATERIAL_SURFACE_TRANSITIONS as u64 - 1)
                .max(oldest);
            let mut older = S::default();
            let cancelled = walk(
                &self.journal,
                &self.pages,
                &self.cache.slot,
                (from, through),
                cancel,
                &mut |_, observed| {
                    take(&mut older, observed.evidence);
                    ControlFlow::Continue(())
                },
            )?;
            if cancelled {
                return Ok(None);
            }
            follow(&mut older, collected);
            collected = older;
            if from > oldest && enough(&collected) {
                return Ok(Some((collected, false)));
            }
            through = from - 1;
        }
        Ok(Some((collected, first == 0)))
    }
}
