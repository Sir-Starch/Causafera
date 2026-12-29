//! What a V10 session shows about its last tick, in the claims V9 makes, built
//! from that tick's state and replayed evidence.
//!
//! The claims cite events by position in a listed table of addresses, counted
//! from one; a position is not a trace number and means nothing outside its
//! answer.

mod bootstrap;
mod material;
mod thermal;
mod water;

use std::sync::Arc;

use causafera_core::EventAddressV1;
use causafera_explanation::{
    ExplanationClaim, ExplanationFrame, ExplanationIrError, ExplanationReport,
};
use causafera_types::{ExperimentId, SimulationTime, TraceId};

use super::{Observed, ask};
use crate::{DurableSession, RuntimeError};

/// A report whose evidence traces are positions in `events`, counted from one.
#[derive(Clone, Debug, PartialEq)]
pub struct AddressedExplanation {
    pub report: ExplanationReport,
    /// The events cited, ascending and without repeats.
    pub events: Vec<EventAddressV1>,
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

impl DurableSession {
    /// What `tick` showed, replayed; `None` if `cancel` answered `true` first.
    fn replayed_tick(
        &self,
        tick: u64,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Arc<Observed>>, RuntimeError> {
        let asked =
            self.read_history(|journal, pages| ask(journal, pages, &self.replayed, tick, cancel))?;
        if asked.cancelled {
            return Ok(None);
        }
        let Some((_, observed)) = asked.shown else {
            return Err(RuntimeError::NoSuchTick { tick });
        };
        Ok(Some(observed))
    }
}
