//! Read models of a V10 session, whose events have addresses instead of trace
//! numbers. Each is the legacy projection with its trace fields renamed to
//! positions in a table of the events it cites.

use causafera_core::EventAddressV1;
use causafera_core::StateFingerprint;
use causafera_observer_api::{EventReference, ScopedRuntimeSummary, ScopedWorldSnapshot};
use causafera_types::{SimulationTime, TraceId};

use crate::{
    DigestSchemaVersion, HistoryDigest, PhysicalStateDigest, Runtime, RuntimeError, RuntimeState,
};

/// An address as the observer protocol carries it.
pub(crate) fn event_reference(address: EventAddressV1) -> EventReference {
    EventReference {
        completed_tick: address.completed_tick,
        stable_producer_id: address.stable_producer_id,
        operation_schema_id: address.operation_schema_id,
        stable_subject_id: address.stable_subject_id,
        operation_ordinal: address.operation_ordinal,
        substage: address.substage,
    }
}

impl RuntimeState {
    pub(crate) fn observer_scoped_world_snapshot(
        &self,
        time: SimulationTime,
    ) -> Result<ScopedWorldSnapshot, RuntimeError> {
        if !self.traces.is_continuation() {
            return Err(RuntimeError::InvalidSnapshot(
                "only a V10 session names events by address",
            ));
        }
        let mut world = self.observer_world_snapshot(time);
        let events = self.cite(world.event_fields_mut())?;
        Ok(ScopedWorldSnapshot {
            world,
            events,
            audited: !self.traces.unaudited(),
        })
    }

    pub(crate) fn observer_scoped_summary(
        &mut self,
        time: SimulationTime,
        continuation_root: [u8; 32],
        counted_from_tick: u64,
    ) -> Result<ScopedRuntimeSummary, RuntimeError> {
        // The legacy digests identify a V9 state and its trace store. A V10
        // state is identified by its continuation root, so none is computed.
        let schema_version = DigestSchemaVersion::new(0);
        let fingerprint = StateFingerprint::new([0; 32]);
        let mut summary = self
            .snapshot_with(
                time,
                PhysicalStateDigest {
                    schema_version,
                    fingerprint,
                },
                HistoryDigest {
                    schema_version,
                    fingerprint,
                },
            )
            .observer_snapshot();
        summary.causal_trace_count = 0;
        summary.latest_trace = TraceId::new(0);
        let events = self.cite(summary.event_fields_mut())?;
        // Positions follow addresses, not the order the handles were given in,
        // and the wire takes dependencies ascending only.
        let bootstrap = &mut summary.bootstrap;
        for receipt in bootstrap
            .receipts
            .iter_mut()
            .chain(&mut bootstrap.stage_seven)
        {
            receipt.dependency_traces.sort_unstable();
        }
        Ok(ScopedRuntimeSummary {
            summary,
            continuation_root,
            counted_from_tick,
            events,
        })
    }

    /// The reference of the event a V10 handle stands for.
    pub(crate) fn event_reference(&self, trace: TraceId) -> Result<EventReference, RuntimeError> {
        let address = self
            .traces
            .address(trace)
            .ok_or(RuntimeError::InvalidSnapshot(
                "a read model names an event with no address",
            ))?;
        Ok(event_reference(address))
    }

    /// The events the fields name, ascending, and each field renamed to its
    /// position among them, counted from one.
    fn cite(&self, fields: Vec<&mut TraceId>) -> Result<Vec<EventReference>, RuntimeError> {
        let named = fields
            .iter()
            .map(|field| self.event_reference(**field))
            .collect::<Result<Vec<_>, _>>()?;
        let mut events = named.clone();
        events.sort_unstable();
        events.dedup();
        for (field, event) in fields.into_iter().zip(&named) {
            let below = events.partition_point(|listed| listed < event);
            *field = TraceId::new(below as u64 + 1);
        }
        Ok(events)
    }
}

impl Runtime {
    /// The runtime summary of a V10 session. It encodes the whole state to name
    /// it; a durable session has that name already.
    pub fn observer_scoped_summary(&self) -> Result<ScopedRuntimeSummary, RuntimeError> {
        let root = self.continuation_root()?;
        self.scoped_summary_named(root)
    }

    /// As [`Self::observer_scoped_summary`], for the root the caller knows the
    /// state by.
    pub(crate) fn scoped_summary_named(
        &self,
        continuation_root: [u8; 32],
    ) -> Result<ScopedRuntimeSummary, RuntimeError> {
        let mut state = self.lock_state()?;
        if let Some(error) = state.failure.clone() {
            return Err(error);
        }
        if !state.traces.is_continuation() {
            return Err(RuntimeError::InvalidSnapshot(
                "only a V10 session names events by address",
            ));
        }
        state.observer_scoped_summary(
            self.current_time(),
            continuation_root,
            self.counted_from_tick,
        )
    }
}
