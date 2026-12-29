//! Rebuilds why a committed tick happened.
//!
//! The journal keeps what was committed, not why. The reasons are recomputed by
//! replaying from a checkpoint before the tick, and are accepted only if every
//! replayed tick reproduces the continuation the journal committed.

use causafera_persistence::{Journal, PageStore};

use crate::{Runtime, RuntimeError, Witness};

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

/// `None` if `cancel` answered `true`; it is asked before each replayed tick.
pub(crate) fn witnesses(
    journal: &Journal,
    pages: &PageStore,
    tick: u64,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Option<TickWitnesses>, RuntimeError> {
    let range = journal.replay_of(tick)?;
    let (Some((checkpoint, replayed)), Some(target)) = (range.split_first(), range.last()) else {
        return Err(RuntimeError::NoSuchTick { tick });
    };
    crate::durable::require_applicable(&range)?;
    let mut runtime =
        Runtime::from_continuation_pages(&pages.read(checkpoint.record.continuation_root)?)?;
    let mut witnesses = Vec::new();
    for entry in replayed {
        if cancel() {
            return Ok(None);
        }
        if entry.record.tick == tick {
            witnesses = runtime.advance_tick_witnessed()?;
        } else {
            runtime.advance_tick()?;
        }
        if runtime.continuation_root()? != entry.record.continuation_root {
            return Err(RuntimeError::CommitReplayDiverged {
                tick: entry.record.tick,
            });
        }
    }
    Ok(Some(TickWitnesses {
        tick,
        commit_root: target.commit_root,
        replayed_ticks: replayed.len() as u64,
        witnesses,
    }))
}
