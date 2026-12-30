//! How many threads compute the independent parts of a field's tick. No result
//! depends on it.

use std::{num::NonZeroUsize, sync::Arc};

use causafera_domains::HydrologyWorkers;

use crate::{Runtime, RuntimeError, RuntimeState};

/// Below this many resident chunks a tick has too little to cut apart for
/// threads to pay for themselves.
const PARALLEL_CHUNKS: usize = 16;

/// The most threads a session starts with. More bought little on the measured
/// world and cost memory (plan `deterministic-simulation-performance-redesign`,
/// "P8d execution").
const MAX_DEFAULT_WORKERS: usize = 8;

impl Runtime {
    /// The number of threads computing field ticks.
    pub fn field_workers(&self) -> Result<NonZeroUsize, RuntimeError> {
        let threads = self.lock_state()?.field_workers.threads();
        Ok(NonZeroUsize::new(threads).unwrap_or(NonZeroUsize::MIN))
    }

    /// Replaces the number of threads a V10 session started with: one for a
    /// small world, several for a large one.
    pub fn set_field_workers(&mut self, workers: NonZeroUsize) -> Result<(), RuntimeError> {
        let workers = HydrologyWorkers::new(workers)
            .map_err(|error| RuntimeError::FieldWorkers(error.to_string()))?;
        self.lock_state()?.field_workers = Arc::new(workers);
        Ok(())
    }

    /// For determinism tests: see [`HydrologyWorkers::stressed`].
    #[doc(hidden)]
    pub fn stress_field_workers(
        &mut self,
        workers: NonZeroUsize,
        part: NonZeroUsize,
        reversed: bool,
    ) -> Result<(), RuntimeError> {
        let workers = HydrologyWorkers::stressed(workers, part, reversed)
            .map_err(|error| RuntimeError::FieldWorkers(error.to_string()))?;
        self.lock_state()?.field_workers = Arc::new(workers);
        Ok(())
    }
}

impl RuntimeState {
    /// Gives a large world as many threads as the machine runs at once, up to
    /// [`MAX_DEFAULT_WORKERS`]. A machine that refuses the threads computes on
    /// the calling one, to the same result.
    pub(crate) fn use_default_field_workers(&mut self) {
        if self.hydrology.fields.fields().len() < PARALLEL_CHUNKS {
            return;
        }
        let available = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
        let workers = NonZeroUsize::new(available.min(MAX_DEFAULT_WORKERS))
            .and_then(|threads| HydrologyWorkers::new(threads).ok());
        if let Some(workers) = workers {
            self.field_workers = Arc::new(workers);
        }
    }
}
