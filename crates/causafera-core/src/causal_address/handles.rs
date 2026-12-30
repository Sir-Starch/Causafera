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

use std::collections::BTreeSet;

use causafera_types::TraceId;

use super::{CausalAddressError, EventAddressV1, marks::HandleMarks};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HandleEntry {
    address: EventAddressV1,
    /// Zero for an event that descends from no anchor.
    anchor_epoch: u64,
    /// Whether a later event cited this one, which bars it from becoming the anchor.
    cited: bool,
}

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
    /// Strictly ascending by handle: handles are issued in order and appended.
    entries: Vec<(TraceId, HandleEntry)>,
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
        let entries = entries
            .into_iter()
            .enumerate()
            .map(|(position, (address, descends))| {
                (TraceId::new(position as u64), address, descends)
            })
            .collect::<Vec<_>>();
        let next = entries.len() as u64;
        let anchor = anchor.map(|position| TraceId::new(position as u64));
        Self::restore_sparse(entries, next, anchor)
    }

    /// A table over handles issued elsewhere, which keep their numbers: entries
    /// strictly ascending by handle, and `next` past every one of them.
    pub fn restore_sparse(
        entries: impl IntoIterator<Item = (TraceId, EventAddressV1, bool)>,
        next: u64,
        anchor: Option<TraceId>,
    ) -> Result<Self, CausalAddressError> {
        let mut table = Self::new();
        let mut seen = BTreeSet::new();
        for (handle, address, descends) in entries {
            if !seen.insert(address) {
                return Err(CausalAddressError::DuplicateEntry);
            }
            if descends && anchor.is_none() {
                return Err(CausalAddressError::InvalidAnchor);
            }
            if handle.raw() < table.issued || handle.raw() >= next {
                return Err(CausalAddressError::HandleOutOfOrder(handle.raw()));
            }
            table.entries.push((
                handle,
                HandleEntry {
                    address,
                    anchor_epoch: u64::from(descends),
                    cited: false,
                },
            ));
            table.issued = handle.raw() + 1;
        }
        table.issued = next;
        if let Some(handle) = anchor {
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
        self.entry(handle).ok().map(|entry| entry.address)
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
        let kept = self
            .entries
            .partition_point(|(handle, _)| handle.raw() < journal.issued);
        self.entries.truncate(kept);
        // Only entries that survive the truncation are journalled.
        for (handle, entry) in journal.changed.into_iter().rev() {
            if let Some(held) = self.entry_mut(handle) {
                *held = entry;
            }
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
        for &parent in parents {
            let Some(position) = self.position(parent) else {
                continue;
            };
            let entry = &mut self.entries[position].1;
            if !entry.cited {
                if let Some(journal) = &mut self.journal {
                    journal.record(parent, *entry);
                }
                entry.cited = true;
            }
        }
        let handle = TraceId::new(self.issued);
        self.entries.push((
            handle,
            HandleEntry {
                address,
                anchor_epoch: if descends { self.anchor_epoch } else { 0 },
                cited: false,
            },
        ));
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
        if let Some(position) = self.position(handle) {
            let entry = &mut self.entries[position].1;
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
                .entry(handle)
                .is_ok_and(|entry| entry.anchor_epoch == self.anchor_epoch)
    }

    /// Answers [`Self::address`] and [`Self::descends_from_anchor`] for each of
    /// `ascending`, which must strictly increase, in one pass over the table.
    /// A handle that is not held, or is out of order, is reported as unknown.
    pub fn resolve_ascending(
        &self,
        ascending: &[TraceId],
        mut visit: impl FnMut(TraceId, EventAddressV1, bool),
    ) -> Result<(), CausalAddressError> {
        let mut rest = self.entries.as_slice();
        for &handle in ascending {
            // Gallop: the next handle is usually a few entries on.
            let mut bound = 1;
            while bound < rest.len() && rest[bound].0 < handle {
                bound *= 2;
            }
            let window = &rest[..rest.len().min(bound + 1)];
            let position = window
                .binary_search_by_key(&handle, |(held, _)| *held)
                .map_err(|_| CausalAddressError::UnknownHandle(handle.raw()))?;
            let entry = &rest[position].1;
            let descends = self.anchor.is_some() && entry.anchor_epoch == self.anchor_epoch;
            visit(handle, entry.address, descends);
            rest = &rest[position + 1..];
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
        let (first, last) = match (self.entries.first(), self.entries.last()) {
            (Some((first, _)), Some((last, _))) => (first.raw(), last.raw()),
            _ => (0, 0),
        };
        let mut marks = HandleMarks::between(first, last);
        let mut outside = None::<u64>;
        for handle in live {
            if !marks.mark(handle.raw()) {
                outside = Some(outside.map_or(handle.raw(), |held| held.min(handle.raw())));
            }
        }
        let held = self
            .entries
            .iter()
            .filter(|(handle, _)| marks.contains(handle.raw()))
            .count();
        if held != marks.count() || outside.is_some() {
            // Refused: the smallest handle that is named and not held.
            let within = marks
                .ascending()
                .find(|&handle| self.position(TraceId::new(handle)).is_none());
            if let Some(handle) = within.into_iter().chain(outside).min() {
                return Err(CausalAddressError::UnknownHandle(handle));
            }
        }
        let anchor = self.anchor;
        self.entries
            .retain(|(handle, _)| marks.contains(handle.raw()) || Some(*handle) == anchor);
        Ok(())
    }

    fn position(&self, handle: TraceId) -> Option<usize> {
        self.entries
            .binary_search_by_key(&handle, |(held, _)| *held)
            .ok()
    }

    fn entry(&self, handle: TraceId) -> Result<&HandleEntry, CausalAddressError> {
        self.position(handle)
            .map(|position| &self.entries[position].1)
            .ok_or(CausalAddressError::UnknownHandle(handle.raw()))
    }

    fn entry_mut(&mut self, handle: TraceId) -> Option<&mut HandleEntry> {
        self.position(handle)
            .map(|position| &mut self.entries[position].1)
    }
}
