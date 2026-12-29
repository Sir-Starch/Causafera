//! Everything behind one event: its causes, their causes, and so on back to
//! the state the history began with, a page at a time.
//!
//! A cause is never later than its effect, so the walk goes from newer ticks to
//! older ones and, having finished a tick, never returns to it.

use std::collections::{BTreeMap, BTreeSet};

use causafera_core::EventAddressV1;
use causafera_persistence::{Journal, PageStore};

use super::{QueryBudget, ReplayCache, ask};
use crate::event_order::LEGACY_PRODUCER_ID;
use crate::{DurableSession, RuntimeError, Witness};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AncestryStop {
    /// Everything behind the event is in this page or an earlier one.
    Complete,
    TickBudget,
    ResultBudget,
    Cancelled,
}

/// Where a walk goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AncestryCursor {
    of: EventAddressV1,
    /// The commit of the asked event's tick, which pins every tick before it.
    commit_root: [u8; 32],
    /// Events reached and not yet returned.
    frontier: BTreeSet<EventAddressV1>,
    /// Events already returned of the newest tick in `frontier`.
    returned: BTreeSet<EventAddressV1>,
    /// Causes without a witness that a page has already named.
    named: BTreeSet<EventAddressV1>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AncestryPage {
    /// Newest tick first, in address order within a tick. No page repeats an
    /// event of an earlier one.
    pub events: Vec<Witness>,
    /// Causes in the genesis state.
    pub genesis: Vec<EventAddressV1>,
    /// Causes in the V9 history this one was upgraded from.
    pub legacy: Vec<EventAddressV1>,
    /// Causes at or before the first commit of this history, which is a state
    /// and cannot be replayed.
    pub unreachable: Vec<EventAddressV1>,
    pub stop: AncestryStop,
    /// `None` when [`Self::stop`] is [`AncestryStop::Complete`].
    pub next: Option<AncestryCursor>,
}

impl DurableSession {
    /// The first page of what lies behind the event at `of`, that event
    /// included. A tick rebuilt for a page counts against its budget.
    pub fn ancestry(
        &self,
        of: EventAddressV1,
        budget: QueryBudget,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<AncestryPage, RuntimeError> {
        self.read_history(|journal, pages| {
            let tick = of.completed_tick;
            if of.stable_producer_id == LEGACY_PRODUCER_ID || tick <= journal.first_tick()? {
                return Err(RuntimeError::NoSuchEvent { tick });
            }
            let Some(entry) = journal.entry(tick)? else {
                return Err(RuntimeError::NoSuchTick { tick });
            };
            let start = AncestryCursor {
                of,
                commit_root: entry.commit_root,
                frontier: BTreeSet::from([of]),
                returned: BTreeSet::new(),
                named: BTreeSet::new(),
            };
            walk_back(journal, pages, &self.replayed, start, budget, cancel)
        })
    }

    /// The page after the one that returned `cursor`.
    pub fn more_ancestry(
        &self,
        cursor: &AncestryCursor,
        budget: QueryBudget,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<AncestryPage, RuntimeError> {
        self.read_history(|journal, pages| {
            let pinned = journal.entry(cursor.of.completed_tick)?;
            if pinned.map(|entry| entry.commit_root) != Some(cursor.commit_root) {
                return Err(RuntimeError::IncompatibleJournal(
                    "the cursor belongs to another history",
                ));
            }
            walk_back(
                journal,
                pages,
                &self.replayed,
                cursor.clone(),
                budget,
                cancel,
            )
        })
    }
}

fn walk_back(
    journal: &Journal,
    pages: &PageStore,
    cache: &ReplayCache,
    mut cursor: AncestryCursor,
    budget: QueryBudget,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<AncestryPage, RuntimeError> {
    let first = journal.first_tick()?;
    let mut events = Vec::new();
    let (mut genesis, mut legacy, mut unreachable) = (Vec::new(), Vec::new(), Vec::new());
    let mut ticks = 0;
    let stop = loop {
        let Some(&newest) = cursor.frontier.last() else {
            break AncestryStop::Complete;
        };
        if events.len() == budget.results.get() {
            break AncestryStop::ResultBudget;
        }
        if ticks == budget.ticks.get() {
            break AncestryStop::TickBudget;
        }
        let tick = newest.completed_tick;
        let asked = ask(journal, pages, cache, tick, cancel)?;
        if asked.cancelled {
            break AncestryStop::Cancelled;
        }
        let Some((_, observed)) = asked.shown else {
            return Err(RuntimeError::NoSuchEvent { tick });
        };
        ticks += 1;

        // This tick's reached events, and everything of the tick behind them.
        let mut queue: Vec<_> = cursor
            .frontier
            .split_off(&first_address(tick))
            .into_iter()
            .collect();
        let mut found = BTreeMap::new();
        while let Some(address) = queue.pop() {
            if cursor.returned.contains(&address) || found.contains_key(&address) {
                continue;
            }
            let position = observed
                .witnesses
                .binary_search_by_key(&address, |held| held.address)
                .map_err(|_| RuntimeError::NoSuchEvent { tick })?;
            let witness = &observed.witnesses[position];
            found.insert(address, witness);
            for &cause in &witness.causes {
                let without_witness = if cause.stable_producer_id == LEGACY_PRODUCER_ID {
                    &mut legacy
                } else if cause.completed_tick == 0 {
                    &mut genesis
                } else if cause.completed_tick <= first {
                    &mut unreachable
                } else if cause.completed_tick == tick {
                    queue.push(cause);
                    continue;
                } else {
                    cursor.frontier.insert(cause);
                    continue;
                };
                if cursor.named.insert(cause) {
                    without_witness.push(cause);
                }
            }
        }

        let room = budget.results.get() - events.len();
        for (at, (address, witness)) in found.into_iter().enumerate() {
            if at < room {
                events.push(witness.clone());
                cursor.returned.insert(address);
            } else {
                cursor.frontier.insert(address);
            }
        }
        if cursor
            .frontier
            .last()
            .is_none_or(|held| held.completed_tick < tick)
        {
            cursor.returned.clear();
        }
    };
    Ok(AncestryPage {
        events,
        genesis,
        legacy,
        unreachable,
        stop,
        next: (stop != AncestryStop::Complete).then_some(cursor),
    })
}

/// The address no address of `tick` sorts before.
const fn first_address(tick: u64) -> EventAddressV1 {
    EventAddressV1 {
        completed_tick: tick,
        stable_producer_id: 0,
        operation_schema_id: 0,
        stable_subject_id: 0,
        operation_ordinal: 0,
        substage: 0,
    }
}
