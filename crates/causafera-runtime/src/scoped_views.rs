//! Read models of a V10 session, whose events have addresses instead of trace
//! numbers. Each is the legacy projection with its trace fields renamed to
//! positions in a table of the events it cites.

use causafera_observer_api::{EventReference, ScopedWorldSnapshot};
use causafera_types::{SimulationTime, TraceId};

use crate::{RuntimeError, RuntimeState};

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

    /// The reference of the event a V10 handle stands for.
    pub(crate) fn event_reference(&self, trace: TraceId) -> Result<EventReference, RuntimeError> {
        let address = self
            .traces
            .address(trace)
            .ok_or(RuntimeError::InvalidSnapshot(
                "a read model names an event with no address",
            ))?;
        Ok(EventReference {
            completed_tick: address.completed_tick,
            stable_producer_id: address.stable_producer_id,
            operation_schema_id: address.operation_schema_id,
            stable_subject_id: address.stable_subject_id,
            operation_ordinal: address.operation_ordinal,
            substage: address.substage,
        })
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
