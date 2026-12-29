//! Run-local handles for continuation-held causal references.
//!
//! A handle is an in-memory number that stands for an [`EventAddressV1`]. It is
//! issued in commit order from zero, as V9 issues its trace identifiers, so
//! comparing two handles compares their commit order. It never enters a persisted form or a root: those carry the address.
//!
//! The table also answers the one question V9 answers by walking its history,
//! whether an event descends from the mana anchor, without keeping any parent.
//! Each entry carries the epoch of the anchor it descends from. Moving the anchor
//! opens a new epoch holding only the new anchor, which is exact because nothing
//! committed before an event can descend from it. See
//! `docs/rfc/RFC-PERSIST-003.md`, "Continuation state".

use std::collections::{BTreeMap, BTreeSet};

use causafera_types::TraceId;

use super::{CausalAddressError, EventAddressV1};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HandleEntry {
    address: EventAddressV1,
    /// Zero for an event that descends from no anchor.
    anchor_epoch: u64,
    /// Whether a later event cited this one, which bars it from becoming the anchor.
    cited: bool,
}

/// How many entries a walk steps over before it searches for the next handle.
const SEEK_AFTER: u32 = 8;

/// What a tick in flight has to undo if it is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Journal {
    issued: u64,
    anchor: Option<TraceId>,
    anchor_epoch: u64,
    /// Entries older than the tick, as they were before it changed them.
    changed: Vec<(TraceId, HandleEntry)>,
}

impl Journal {
    fn record(&mut self, handle: TraceId, entry: HandleEntry) {
        if handle.raw() < self.issued {
            self.changed.push((handle, entry));
        }
    }
}

/// The handles a continuation still holds, and the current mana anchor among them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CausalHandleTable {
    entries: BTreeMap<TraceId, HandleEntry>,
    issued: u64,
    anchor: Option<TraceId>,
    anchor_epoch: u64,
    journal: Option<Journal>,
}

impl CausalHandleTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds a table from its persisted entries, `(address, descends from
    /// the anchor)`. Handles are issued in the order given and `anchor` is a
    /// position in it.
    ///
    /// Whether an entry was already cited is not persisted: the anchor only ever
    /// moves to an event of the tick in progress.
    pub fn restore(
        entries: impl IntoIterator<Item = (EventAddressV1, bool)>,
        anchor: Option<usize>,
    ) -> Result<Self, CausalAddressError> {
        let mut table = Self::new();
        let mut seen = BTreeSet::new();
        for (address, descends) in entries {
            if !seen.insert(address) {
                return Err(CausalAddressError::DuplicateEntry);
            }
            if descends && anchor.is_none() {
                return Err(CausalAddressError::InvalidAnchor);
            }
            table.entries.insert(
                TraceId::new(table.issued),
                HandleEntry {
                    address,
                    anchor_epoch: u64::from(descends),
                    cited: false,
                },
            );
            table.issued = table
                .issued
                .checked_add(1)
                .ok_or(CausalAddressError::HandlesExhausted)?;
        }
        if let Some(position) = anchor {
            let handle = TraceId::new(position as u64);
            // The anchor is its own descendant.
            if table
                .entry(handle)
                .map_or(true, |entry| entry.anchor_epoch != 1)
            {
                return Err(CausalAddressError::InvalidAnchor);
            }
            table.anchor = Some(handle);
            table.anchor_epoch = 1;
        }
        Ok(table)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn address(&self, handle: TraceId) -> Option<EventAddressV1> {
        self.entries.get(&handle).map(|entry| entry.address)
    }

    /// The number the next committed event will take.
    pub fn next_handle(&self) -> u64 {
        self.issued
    }

    pub fn anchor(&self) -> Option<TraceId> {
        self.anchor
    }

    /// Opens a tick. [`Self::rollback`] then returns the table to this moment.
    pub fn begin(&mut self) -> Result<(), CausalAddressError> {
        if self.journal.is_some() {
            return Err(CausalAddressError::Transaction);
        }
        self.journal = Some(Journal {
            issued: self.issued,
            anchor: self.anchor,
            anchor_epoch: self.anchor_epoch,
            changed: Vec::new(),
        });
        Ok(())
    }

    /// Keeps what the open tick did.
    pub fn finish(&mut self) -> Result<(), CausalAddressError> {
        self.journal
            .take()
            .map(drop)
            .ok_or(CausalAddressError::Transaction)
    }

    /// Undoes the open tick, including the handles it issued.
    pub fn rollback(&mut self) -> Result<(), CausalAddressError> {
        let journal = self.journal.take().ok_or(CausalAddressError::Transaction)?;
        self.entries.split_off(&TraceId::new(journal.issued));
        for (handle, entry) in journal.changed.into_iter().rev() {
            self.entries.insert(handle, entry);
        }
        self.issued = journal.issued;
        self.anchor = journal.anchor;
        self.anchor_epoch = journal.anchor_epoch;
        Ok(())
    }

    /// Records an event and issues its handle. Every parent must still be held;
    /// a refusal changes nothing.
    pub fn commit(
        &mut self,
        address: EventAddressV1,
        parents: &[TraceId],
    ) -> Result<TraceId, CausalAddressError> {
        let next = self
            .issued
            .checked_add(1)
            .ok_or(CausalAddressError::HandlesExhausted)?;
        let mut descends = false;
        for &parent in parents {
            let entry = self.entry(parent)?;
            descends |= self.anchor.is_some() && entry.anchor_epoch == self.anchor_epoch;
        }
        for parent in parents {
            if let Some(entry) = self.entries.get_mut(parent)
                && !entry.cited
            {
                if let Some(journal) = &mut self.journal {
                    journal.record(*parent, *entry);
                }
                entry.cited = true;
            }
        }
        let handle = TraceId::new(self.issued);
        self.entries.insert(
            handle,
            HandleEntry {
                address,
                anchor_epoch: if descends { self.anchor_epoch } else { 0 },
                cited: false,
            },
        );
        self.issued = next;
        Ok(handle)
    }

    /// Makes `handle` the anchor. It must not have been cited yet, because a
    /// child committed earlier cannot be found without its parent list.
    pub fn move_anchor(&mut self, handle: TraceId) -> Result<(), CausalAddressError> {
        if self.entry(handle)?.cited {
            return Err(CausalAddressError::AnchorHasDescendants);
        }
        // One epoch per move, and there are no more moves than issued handles.
        self.anchor_epoch += 1;
        if let Some(entry) = self.entries.get_mut(&handle) {
            if let Some(journal) = &mut self.journal {
                journal.record(handle, *entry);
            }
            entry.anchor_epoch = self.anchor_epoch;
        }
        self.anchor = Some(handle);
        Ok(())
    }

    /// Whether `handle` is the anchor or descends from it. A handle that is no
    /// longer held answers no.
    pub fn descends_from_anchor(&self, handle: TraceId) -> bool {
        self.anchor.is_some()
            && self
                .entries
                .get(&handle)
                .is_some_and(|entry| entry.anchor_epoch == self.anchor_epoch)
    }

    /// Answers [`Self::address`] and [`Self::descends_from_anchor`] for each of
    /// `ascending`, which must strictly increase, in one pass over the table.
    /// A handle that is not held, or is out of order, is reported as unknown.
    pub fn resolve_ascending(
        &self,
        ascending: &[TraceId],
        mut visit: impl FnMut(TraceId, EventAddressV1, bool),
    ) -> Result<(), CausalAddressError> {
        let Some(&first) = ascending.first() else {
            return Ok(());
        };
        let mut walk = self.entries.range(first..).peekable();
        for &handle in ascending {
            let mut steps = 0;
            while walk.next_if(|(held, _)| **held < handle).is_some() {
                steps += 1;
                if steps == SEEK_AFTER {
                    walk = self.entries.range(handle..).peekable();
                }
            }
            let Some((_, entry)) = walk.next_if(|(held, _)| **held == handle) else {
                return Err(CausalAddressError::UnknownHandle(handle.raw()));
            };
            let descends = self.anchor.is_some() && entry.anchor_epoch == self.anchor_epoch;
            visit(handle, entry.address, descends);
        }
        Ok(())
    }

    /// Drops every entry that is neither listed nor the anchor. Handles are never
    /// reissued. A listed handle that is not held is refused and nothing is
    /// dropped: it means a reference outlived its entry.
    pub fn retain(
        &mut self,
        live: impl IntoIterator<Item = TraceId>,
    ) -> Result<(), CausalAddressError> {
        if self.journal.is_some() {
            return Err(CausalAddressError::Transaction);
        }
        let mut keep = live.into_iter().collect::<Vec<_>>();
        keep.sort_unstable();
        keep.dedup();
        self.resolve_ascending(&keep, |_, _, _| {})?;
        if let Some(anchor) = self.anchor
            && let Err(position) = keep.binary_search(&anchor)
        {
            keep.insert(position, anchor);
        }
        // `BTreeMap::retain` visits in ascending order.
        let mut keep = keep.into_iter().peekable();
        self.entries
            .retain(|handle, _| keep.next_if_eq(handle).is_some());
        Ok(())
    }

    fn entry(&self, handle: TraceId) -> Result<&HandleEntry, CausalAddressError> {
        self.entries
            .get(&handle)
            .ok_or(CausalAddressError::UnknownHandle(handle.raw()))
    }
}
