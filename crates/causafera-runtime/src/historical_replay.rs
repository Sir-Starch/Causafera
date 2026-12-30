//! Rebuilds why a committed tick happened.
//!
//! The journal keeps what was committed, not why. The reasons are recomputed by
//! replaying from a checkpoint before the tick, and are accepted only if every
//! replayed tick reproduces the continuation the journal committed.

use std::ops::ControlFlow;
use std::sync::Arc;

use causafera_persistence::{Journal, JournalEntry, PageStore};
use slot::ReplaySlot;

use crate::{DurableSession, Runtime, RuntimeError, TickEvidence, Witness};

mod ancestry;
mod cache;
mod explanation;
mod query;
mod slot;
mod witness_page;

pub use ancestry::{AncestryCursor, AncestryPage, AncestryStop};
pub(crate) use cache::ReplayCache;
pub use explanation::{AddressedExplanation, ExplanationJob, ExplanationQuery};
pub use query::{ChildCursor, ChildPage, ChildStop, EventLookup, Parents, QueryBudget};
pub use witness_page::WitnessPage;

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

/// The typed evidence of one committed tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalEvidence {
    pub tick: u64,
    /// The commit this evidence belongs to.
    pub commit_root: [u8; 32],
    /// Ticks that had to be recomputed, the tick itself included.
    pub replayed_ticks: u64,
    pub evidence: TickEvidence,
}

/// One tick of a replayed range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayedTick {
    pub tick: u64,
    /// The commit this tick reproduces.
    pub commit_root: [u8; 32],
    /// In address order.
    pub witnesses: Vec<Witness>,
    pub evidence: TickEvidence,
}

/// Why a range replay ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayStop {
    /// Every tick of the range was handed out.
    Complete,
    /// The visitor asked to stop before the end of the range.
    Stopped,
    Cancelled,
}

/// How far a range replay got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayOutcome {
    /// The last tick handed out. Nothing is claimed about later ones.
    pub searched_through: Option<u64>,
    pub stop: ReplayStop,
    /// Ticks recomputed, those before the range included.
    pub replayed_ticks: u64,
}

/// A range of committed ticks waiting to be replayed. It holds the journal
/// entries it was taken with, so it answers for that history whatever is
/// committed later.
pub struct ReplayJob {
    /// The checkpoint first, then every tick up to `through`.
    range: Vec<JournalEntry>,
    pages: PageStore,
    cache: Arc<ReplayCache>,
    from: u64,
    through: u64,
}

impl ReplayJob {
    /// As [`DurableSession::replay`].
    pub fn run(
        &self,
        cancel: &mut dyn FnMut() -> bool,
        visit: &mut dyn FnMut(ReplayedTick) -> ControlFlow<()>,
    ) -> Result<ReplayOutcome, RuntimeError> {
        // Waited for here, so that no asking counts as a replayed tick.
        let Some(_held) = self.cache.slot.wait(cancel) else {
            return Ok(ReplayOutcome {
                searched_through: None,
                stop: ReplayStop::Cancelled,
                replayed_ticks: 0,
            });
        };
        let mut replayed_ticks = 0;
        let mut counted = || {
            let cancelled = cancel();
            replayed_ticks += u64::from(!cancelled);
            cancelled
        };
        let mut searched_through = None;
        let cancelled = walk_entries(
            &self.range,
            &self.pages,
            &self.cache.slot,
            (self.from, self.through),
            &mut counted,
            &mut |entry, observed| {
                searched_through = Some(entry.record.tick);
                visit(ReplayedTick {
                    tick: entry.record.tick,
                    commit_root: entry.commit_root,
                    witnesses: observed.witnesses,
                    evidence: observed.evidence,
                })
            },
        )?;
        Ok(ReplayOutcome {
            searched_through,
            stop: if cancelled {
                ReplayStop::Cancelled
            } else if searched_through == Some(self.through) {
                ReplayStop::Complete
            } else {
                ReplayStop::Stopped
            },
            replayed_ticks,
        })
    }
}

/// What a replayed tick showed.
struct Observed {
    witnesses: Vec<Witness>,
    evidence: TickEvidence,
}

/// Replays up to `through` and hands `visit` what every tick from `from` on
/// showed, witnesses in address order. `true` if `cancel`, asked before each replayed
/// tick, answered `true`.
fn walk(
    journal: &Journal,
    pages: &PageStore,
    slot: &ReplaySlot,
    (from, through): (u64, u64),
    cancel: &mut dyn FnMut() -> bool,
    visit: &mut dyn FnMut(&JournalEntry, Observed) -> ControlFlow<()>,
) -> Result<bool, RuntimeError> {
    let range = journal.replay_range(from, through)?;
    walk_entries(&range, pages, slot, (from, through), cancel, visit)
}

/// As [`walk`], over entries already read: the checkpoint first.
fn walk_entries(
    range: &[JournalEntry],
    pages: &PageStore,
    slot: &ReplaySlot,
    (from, through): (u64, u64),
    cancel: &mut dyn FnMut() -> bool,
    visit: &mut dyn FnMut(&JournalEntry, Observed) -> ControlFlow<()>,
) -> Result<bool, RuntimeError> {
    let Some((checkpoint, replayed)) = range.split_first() else {
        return Err(RuntimeError::NoSuchTick { tick: through });
    };
    crate::durable::require_applicable(range)?;
    let Some(_held) = slot.wait(cancel) else {
        return Ok(true);
    };
    let mut runtime =
        Runtime::from_continuation_pages(&pages.read(checkpoint.record.continuation_root)?)?;
    for entry in replayed {
        if cancel() {
            return Ok(true);
        }
        let observed = if entry.record.tick >= from {
            let (witnesses, evidence) = runtime.advance_tick_evidenced()?;
            Some(Observed {
                witnesses,
                evidence,
            })
        } else {
            runtime.advance_tick()?;
            None
        };
        if runtime.continuation_root()? != entry.record.continuation_root {
            return Err(RuntimeError::CommitReplayDiverged {
                tick: entry.record.tick,
            });
        }
        if let Some(observed) = observed
            && visit(entry, observed).is_break()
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
        Ok(self
            .observed(tick, cancel)?
            .map(|((commit_root, observed), replayed_ticks)| TickWitnesses {
                tick,
                commit_root,
                replayed_ticks,
                witnesses: observed.witnesses.clone(),
            }))
    }

    /// What the committed `tick` moved, refused and measured. The live session
    /// is not touched. `None` if `cancel` answered `true`.
    pub fn evidence(
        &self,
        tick: u64,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<HistoricalEvidence>, RuntimeError> {
        Ok(self
            .observed(tick, cancel)?
            .map(
                |((commit_root, observed), replayed_ticks)| HistoricalEvidence {
                    tick,
                    commit_root,
                    replayed_ticks,
                    evidence: observed.evidence.clone(),
                },
            ))
    }

    /// Hands `visit` the ticks `from..=through` in order, restoring one
    /// checkpoint for all of them. `cancel` is asked before each replayed
    /// tick. The journal is not held while `visit` runs, so it may query this
    /// session.
    pub fn replay(
        &self,
        from: u64,
        through: u64,
        cancel: &mut dyn FnMut() -> bool,
        visit: &mut dyn FnMut(ReplayedTick) -> ControlFlow<()>,
    ) -> Result<ReplayOutcome, RuntimeError> {
        self.replay_job(from, through)?.run(cancel, visit)
    }

    /// The same range as work that owns what it reads, so that it can run on
    /// another thread while this session goes on committing ticks.
    ///
    /// A replay holds a whole copy of the world, so this session and its jobs
    /// replay one at a time: a later one waits, asking its `cancel`. `visit`
    /// may query the session on the same thread, but must not wait for another
    /// thread that replays this world.
    pub fn replay_job(&self, from: u64, through: u64) -> Result<ReplayJob, RuntimeError> {
        self.read_history(|journal, pages| {
            let range = journal.replay_range(from, through)?;
            if range.is_empty() {
                return Err(RuntimeError::NoSuchTick { tick: through });
            }
            Ok(ReplayJob {
                range,
                pages: pages.clone(),
                cache: Arc::clone(&self.replayed),
                from,
                through,
            })
        })
    }

    /// One tick with the commit it reproduces and what answering cost.
    fn observed(
        &self,
        tick: u64,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<(Shown, u64)>, RuntimeError> {
        self.read_history(|journal, pages| {
            let asked = ask(journal, pages, &self.replayed, tick, cancel)?;
            Ok(asked.shown.map(|shown| (shown, asked.replayed_ticks)))
        })
    }
}

/// A tick's commit and what replaying it showed.
type Shown = ([u8; 32], Arc<Observed>);

/// What one asked tick showed.
struct Asked {
    /// The commit and its tick; `None` if it was not reached.
    shown: Option<Shown>,
    cancelled: bool,
    /// Ticks recomputed to answer, none for a tick that was kept.
    replayed_ticks: u64,
}

/// The answer for `entry` if it is kept. `cancel` is asked before it is handed
/// out.
fn kept(
    entry: Option<JournalEntry>,
    cache: &ReplayCache,
    cancel: &mut dyn FnMut() -> bool,
) -> Option<Asked> {
    let commit_root = entry?.commit_root;
    let observed = cache.get(&commit_root)?;
    let cancelled = cancel();
    Some(Asked {
        shown: (!cancelled).then_some((commit_root, observed)),
        cancelled,
        replayed_ticks: 0,
    })
}

/// The single tick `tick`, kept from an earlier question or replayed and then
/// kept. `cancel` is asked before each replayed tick, and once before a kept
/// one is handed out.
fn ask(
    journal: &Journal,
    pages: &PageStore,
    cache: &ReplayCache,
    tick: u64,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Asked, RuntimeError> {
    let entry = journal.entry(tick)?;
    if let Some(asked) = kept(entry, cache, cancel) {
        return Ok(asked);
    }
    let Some(_held) = cache.slot.wait(cancel) else {
        return Ok(Asked {
            shown: None,
            cancelled: true,
            replayed_ticks: 0,
        });
    };
    // Whoever had the place may have replayed this very tick.
    if let Some(asked) = kept(entry, cache, cancel) {
        return Ok(asked);
    }
    let mut shown = None;
    let mut replayed_ticks = 0;
    let mut counted = || {
        let cancelled = cancel();
        replayed_ticks += u64::from(!cancelled);
        cancelled
    };
    let cancelled = walk(
        journal,
        pages,
        &cache.slot,
        (tick, tick),
        &mut counted,
        &mut |entry, observed| {
            let observed = Arc::new(observed);
            cache.keep(entry.commit_root, Arc::clone(&observed));
            shown = Some((entry.commit_root, observed));
            ControlFlow::Break(())
        },
    )?;
    Ok(Asked {
        shown,
        cancelled,
        replayed_ticks,
    })
}
