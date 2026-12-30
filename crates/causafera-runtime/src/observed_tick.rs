//! A tick looked at while it runs (plan P11).
//!
//! An unaudited session keeps no evidence, so its world view says nothing about
//! what its ticks moved. A host that shows that runs the tick it will show this
//! way: it costs what a replayed tick costs.

use causafera_observer_api::ScopedWorldSnapshot;

use crate::{Runtime, RuntimeError};

impl Runtime {
    /// Runs one tick with its evidence and returns the world view of it. The
    /// state it leaves is the one [`Self::advance_tick`] leaves, except that the
    /// windows of surface changes, which no saved state holds, gain this tick's.
    /// Only an unaudited V10 session is observed this way.
    pub fn advance_tick_observed(&mut self) -> Result<ScopedWorldSnapshot, RuntimeError> {
        let mut held = {
            let mut state = self.lock_state()?;
            // The windows are set aside for the tick, and a collection inside it
            // must still keep what they name.
            let mut shown = state.observer_world_snapshot(self.current_time());
            let pinned = shown
                .event_fields_mut()
                .into_iter()
                .map(|field| *field)
                .filter(|trace| state.traces.address(*trace).is_some())
                .chain(state.surface_window_references())
                .collect();
            state.traces.capture_witnesses()?;
            state.traces.pin_handles(pinned);
            state.hold_evidence()
        };
        let committed = self.advance_tick();
        let mut state = self.lock_state()?;
        let view = committed.and_then(|_| {
            state.join_surface_windows(&mut held);
            state.observer_scoped_world_snapshot(self.current_time())
        });
        state.put_back_evidence(held);
        state.traces.pin_handles(Vec::new());
        state.traces.take_witnesses();
        view
    }
}
