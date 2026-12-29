//! Rebuilds why a committed tick happened.
//!
//! The journal keeps what was committed, not why. The reasons are recomputed by
//! replaying from a checkpoint before the tick, and are accepted only if every
//! replayed tick reproduces the continuation the journal committed.

use std::ops::ControlFlow;

use causafera_persistence::{Journal, JournalEntry, PageStore};

use crate::{DurableSession, Runtime, RuntimeError, Witness};

mod query;

pub use query::{ChildCursor, ChildPage, ChildStop, EventLookup, Parents, QueryBudget};

/// The events of one committed tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TickWitnesses {
    pub tick: u64,
    /// The commit these witnesses reproduce.
    pub commit_root: [u8; 32],
    /// Ticks that had to be recomputed, the tick itself included.
    pub replayed_ticks: u64,
    pub witnesses: Vec<Witness>,
}

/// Replays up to `through` and hands `visit` the witnesses of every tick from
/// `from` on, in address order. `true` if `cancel`, asked before each replayed
/// tick, answered `true`.
fn walk(
    journal: &Journal,
    pages: &PageStore,
    (from, through): (u64, u64),
    cancel: &mut dyn FnMut() -> bool,
    visit: &mut dyn FnMut(&JournalEntry, Vec<Witness>) -> ControlFlow<()>,
) -> Result<bool, RuntimeError> {
    let range = journal.replay_range(from, through)?;
    let Some((checkpoint, replayed)) = range.split_first() else {
        return Err(RuntimeError::NoSuchTick { tick: through });
    };
    crate::durable::require_applicable(&range)?;
    let mut runtime =
        Runtime::from_continuation_pages(&pages.read(checkpoint.record.continuation_root)?)?;
    for entry in replayed {
        if cancel() {
            return Ok(true);
        }
        let witnesses = if entry.record.tick >= from {
            Some(runtime.advance_tick_witnessed()?)
        } else {
            runtime.advance_tick()?;
            None
        };
        if runtime.continuation_root()? != entry.record.continuation_root {
            return Err(RuntimeError::CommitReplayDiverged {
                tick: entry.record.tick,
            });
        }
        if let Some(witnesses) = witnesses
            && visit(entry, witnesses).is_break()
        {
            break;
        }
    }
    Ok(false)
}

impl DurableSession {
    /// Why the committed `tick` happened. The live session is not touched.
    /// `None` if `cancel` answered `true`.
    pub fn witnesses(
        &self,
        tick: u64,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<TickWitnesses>, RuntimeError> {
        self.read_history(|journal, pages| {
            let mut answer = None;
            let mut replayed_ticks = 0;
            let mut counted = || {
                let cancelled = cancel();
                replayed_ticks += u64::from(!cancelled);
                cancelled
            };
            walk(
                journal,
                pages,
                (tick, tick),
                &mut counted,
                &mut |entry, witnesses| {
                    answer = Some((entry.commit_root, witnesses));
                    ControlFlow::Break(())
                },
            )?;
            Ok(answer.map(|(commit_root, witnesses)| TickWitnesses {
                tick,
                commit_root,
                replayed_ticks,
                witnesses,
            }))
        })
    }
}
