//! One replay of a world at a time.
//!
//! A replay restores a whole copy of the world, so a session and the jobs taken
//! from it share one place for it. Whoever finds it taken waits, and goes on
//! asking its `cancel` meanwhile. A replay asked for from inside another on the
//! same thread goes ahead, or it would wait for itself.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};
use std::time::Duration;

/// How often a waiting replay asks whether it is still wanted.
const ASK_EVERY: Duration = Duration::from_millis(20);

#[derive(Default)]
pub(crate) struct ReplaySlot {
    /// Who replays, and how many replays deep.
    holder: Mutex<Option<(ThreadId, usize)>>,
    freed: Condvar,
}

/// The place, given up when dropped.
pub(crate) struct Held<'a>(&'a ReplaySlot);

impl ReplaySlot {
    /// Takes the place; `None` if `cancel` answered `true` while it was taken
    /// by another thread. A free place is taken without asking.
    pub(crate) fn wait(&self, cancel: &mut dyn FnMut() -> bool) -> Option<Held<'_>> {
        let me = thread::current().id();
        let mut holder = self.holder();
        loop {
            match &mut *holder {
                None => *holder = Some((me, 1)),
                Some((owner, depth)) if *owner == me => *depth += 1,
                Some(_) => {
                    // Not held while asking, which may take its time.
                    drop(holder);
                    if cancel() {
                        return None;
                    }
                    holder = self.holder();
                    if holder.is_some() {
                        holder = self
                            .freed
                            .wait_timeout(holder, ASK_EVERY)
                            .unwrap_or_else(PoisonError::into_inner)
                            .0;
                    }
                    continue;
                }
            }
            return Some(Held(self));
        }
    }

    fn holder(&self) -> MutexGuard<'_, Option<(ThreadId, usize)>> {
        // Every change under the lock is a whole one.
        self.holder.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut holder = self.0.holder();
        if let Some((_, depth)) = &mut *holder {
            *depth -= 1;
            if *depth == 0 {
                *holder = None;
                self.0.freed.notify_one();
            }
        }
    }
}
