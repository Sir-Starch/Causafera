//! Questions about a session's history. Every answer comes from a verified
//! replay, and one that did not look everywhere says how far it looked.

use std::num::{NonZeroU64, NonZeroUsize};
use std::ops::ControlFlow;

use causafera_core::EventAddressV1;
use causafera_persistence::{Journal, PageStore};

use super::{ReplayCache, ask, walk};
use crate::event_order::LEGACY_PRODUCER_ID;
use crate::{DurableSession, RuntimeError, Witness};

/// What one answer may spend. Replaying from the checkpoint before a tick is
/// not counted: it is bounded by the checkpoint interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryBudget {
    /// Ticks whose witnesses are rebuilt.
    pub ticks: NonZeroU64,
    /// Events returned beside the one asked about.
    pub results: NonZeroUsize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventLookup {
    Found {
        witness: Witness,
        /// The commit of the event's tick.
        commit_root: [u8; 32],
    },
    /// The address is of the genesis state, whose events have no witnesses.
    /// The address is of an event of the V9 history this one was upgraded from,
    /// which only that history can show.
    Legacy {
        trace: u64,
        tick: u64,
    },
    Genesis,
    /// The tick is committed and witnessed nothing at this address.
    Absent,
    Cancelled,
}

/// An event and as many of its causes as the budget reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parents {
    pub event: Witness,
    /// Newest tick first.
    pub resolved: Vec<Witness>,
    /// Causes not looked up.
    pub unresolved: Vec<EventAddressV1>,
    /// Causes in the genesis state.
    pub genesis: Vec<EventAddressV1>,
    /// Causes in the V9 history this one was upgraded from.
    pub legacy: Vec<EventAddressV1>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildStop {
    /// Every tick through [`ChildPage::through`] was searched.
    Complete,
    TickBudget,
    ResultBudget,
    Cancelled,
}

/// Where a child search goes on. It answers for the history up to the head the
/// search started at, however far the session has advanced since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildCursor {
    parent: EventAddressV1,
    through: u64,
    through_root: [u8; 32],
    /// The first tick not yet fully searched.
    tick: u64,
    /// The last child already returned.
    after: Option<EventAddressV1>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildPage {
    /// Events that cite the parent, in address order.
    pub children: Vec<Witness>,
    pub through: u64,
    /// Every child up to this tick is in this page or an earlier one. Nothing
    /// is claimed about later ticks.
    pub searched_through: u64,
    pub stop: ChildStop,
    /// `None` when [`Self::stop`] is [`ChildStop::Complete`].
    pub next: Option<ChildCursor>,
}

impl DurableSession {
    /// The event at `address`.
    pub fn event(
        &self,
        address: EventAddressV1,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<EventLookup, RuntimeError> {
        self.read_history(|journal, pages| event(journal, pages, &self.replayed, address, cancel))
    }

    /// The event at `address` and its causes, looked up newest first. `None` if
    /// `cancel` answered `true` before the event itself was found.
    pub fn parents(
        &self,
        address: EventAddressV1,
        budget: QueryBudget,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Parents>, RuntimeError> {
        self.read_history(|journal, pages| {
            parents(journal, pages, &self.replayed, address, budget, cancel)
        })
    }

    /// The first page of the events that cite `parent`, up to the current head.
    pub fn children(
        &self,
        parent: EventAddressV1,
        budget: QueryBudget,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<ChildPage, RuntimeError> {
        self.read_history(|journal, pages| {
            let head = journal.head();
            if parent.completed_tick > head.record.tick {
                return Err(RuntimeError::NoSuchTick {
                    tick: parent.completed_tick,
                });
            }
            let start = ChildCursor {
                parent,
                through: head.record.tick,
                through_root: head.commit_root,
                // The first commit is a state and is not replayed: the children
                // of anything at or before it are in later ticks.
                tick: parent.completed_tick.max(journal.first_tick()? + 1),
                after: None,
            };
            search(journal, pages, &self.replayed, &start, budget, cancel)
        })
    }

    /// The page after the one that returned `cursor`.
    pub fn more_children(
        &self,
        cursor: &ChildCursor,
        budget: QueryBudget,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<ChildPage, RuntimeError> {
        self.read_history(|journal, pages| {
            let pinned = journal.entry(cursor.through)?;
            if pinned.map(|entry| entry.commit_root) != Some(cursor.through_root) {
                return Err(RuntimeError::IncompatibleJournal(
                    "the cursor belongs to another history",
                ));
            }
            search(journal, pages, &self.replayed, cursor, budget, cancel)
        })
    }
}

pub(super) fn event(
    journal: &Journal,
    pages: &PageStore,
    cache: &ReplayCache,
    address: EventAddressV1,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<EventLookup, RuntimeError> {
    let tick = address.completed_tick;
    if address.stable_producer_id == LEGACY_PRODUCER_ID {
        return Ok(EventLookup::Legacy {
            trace: address.stable_subject_id,
            tick,
        });
    }
    if tick == 0 {
        return Ok(EventLookup::Genesis);
    }
    let asked = ask(journal, pages, cache, tick, cancel)?;
    if asked.cancelled {
        return Ok(EventLookup::Cancelled);
    }
    Ok(match asked.shown {
        Some((commit_root, observed)) => observed
            .witnesses
            .binary_search_by_key(&address, |held| held.address)
            .map_or(EventLookup::Absent, |position| EventLookup::Found {
                witness: observed.witnesses[position].clone(),
                commit_root,
            }),
        None => EventLookup::Absent,
    })
}

fn parents(
    journal: &Journal,
    pages: &PageStore,
    cache: &ReplayCache,
    address: EventAddressV1,
    budget: QueryBudget,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Option<Parents>, RuntimeError> {
    let event = match event(journal, pages, cache, address, cancel)? {
        EventLookup::Found { witness, .. } => witness,
        EventLookup::Cancelled => return Ok(None),
        EventLookup::Genesis | EventLookup::Absent | EventLookup::Legacy { .. } => {
            return Err(RuntimeError::NoSuchEvent {
                tick: address.completed_tick,
            });
        }
    };
    // Causes are in address order, so each tick's are adjacent.
    let (legacy, causes): (Vec<_>, Vec<_>) = event
        .causes
        .iter()
        .copied()
        .partition(|cause| cause.stable_producer_id == LEGACY_PRODUCER_ID);
    let (genesis, witnessed): (Vec<_>, Vec<_>) = causes
        .into_iter()
        .partition(|cause| cause.completed_tick == 0);
    let mut resolved = Vec::new();
    let mut unresolved = Vec::new();
    // The event's own tick has been rebuilt once already.
    let mut ticks_left = budget.ticks.get() - 1;
    let mut cancelled = false;
    for wanted in witnessed
        .chunk_by(|a, b| a.completed_tick == b.completed_tick)
        .rev()
    {
        let tick = wanted[0].completed_tick;
        let own = tick == address.completed_tick;
        if cancelled || resolved.len() == budget.results.get() || (!own && ticks_left == 0) {
            unresolved.extend_from_slice(wanted);
            continue;
        }
        ticks_left -= u64::from(!own);
        let room = budget.results.get() - resolved.len();
        let asked = ask(journal, pages, cache, tick, cancel)?;
        cancelled = asked.cancelled;
        let Some((_, observed)) = asked.shown else {
            unresolved.extend_from_slice(wanted);
            continue;
        };
        let (taken, left) = wanted.split_at(room.min(wanted.len()));
        resolved.extend(
            observed
                .witnesses
                .iter()
                .filter(|held| taken.binary_search(&held.address).is_ok())
                .cloned(),
        );
        unresolved.extend_from_slice(left);
    }
    Ok(Some(Parents {
        event,
        resolved,
        unresolved,
        genesis,
        legacy,
    }))
}

fn search(
    journal: &Journal,
    pages: &PageStore,
    cache: &ReplayCache,
    from: &ChildCursor,
    budget: QueryBudget,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<ChildPage, RuntimeError> {
    let parent = from.parent;
    let mut children: Vec<Witness> = Vec::new();
    let mut searched_through = from.tick - 1;
    let mut full = false;
    let mut absent = false;
    let mut cancelled = false;
    if from.tick <= from.through {
        let end = from
            .through
            .min(from.tick.saturating_add(budget.ticks.get() - 1));
        cancelled = walk(
            journal,
            pages,
            &cache.slot,
            (from.tick, end),
            cancel,
            &mut |entry, observed| {
                let witnesses = observed.witnesses;
                let tick = entry.record.tick;
                if tick == parent.completed_tick
                    && witnesses
                        .binary_search_by_key(&parent, |held| held.address)
                        .is_err()
                {
                    absent = true;
                    return ControlFlow::Break(());
                }
                for witness in witnesses {
                    if from.after.is_some_and(|after| witness.address <= after)
                        || witness.causes.binary_search(&parent).is_err()
                    {
                        continue;
                    }
                    if children.len() == budget.results.get() {
                        full = true;
                        return ControlFlow::Break(());
                    }
                    children.push(witness);
                }
                searched_through = tick;
                ControlFlow::Continue(())
            },
        )?;
    }
    if absent {
        return Err(RuntimeError::NoSuchEvent {
            tick: parent.completed_tick,
        });
    }
    let stop = if cancelled {
        ChildStop::Cancelled
    } else if full {
        ChildStop::ResultBudget
    } else if searched_through >= from.through {
        ChildStop::Complete
    } else {
        ChildStop::TickBudget
    };
    let next = (stop != ChildStop::Complete).then(|| ChildCursor {
        tick: searched_through + 1,
        after: children.last().map(|held| held.address).or(from.after),
        ..*from
    });
    Ok(ChildPage {
        children,
        through: from.through,
        searched_through: searched_through.min(from.through),
        stop,
        next,
    })
}
