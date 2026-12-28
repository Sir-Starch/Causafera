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

/// The handles a continuation still holds, and the current mana anchor among them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CausalHandleTable {
    entries: BTreeMap<TraceId, HandleEntry>,
    issued: u64,
    anchor: Option<TraceId>,
    anchor_epoch: u64,
}

impl CausalHandleTable {
    pub fn new() -> Self {
        Self::default()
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

    pub fn anchor(&self) -> Option<TraceId> {
        self.anchor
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
            if let Some(entry) = self.entries.get_mut(parent) {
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

    /// Drops every entry that is neither listed nor the anchor. Handles are never
    /// reissued. A listed handle that is not held is refused and nothing is
    /// dropped: it means a reference outlived its entry.
    pub fn retain(
        &mut self,
        live: impl IntoIterator<Item = TraceId>,
    ) -> Result<(), CausalAddressError> {
        let mut keep = live.into_iter().collect::<BTreeSet<_>>();
        for &handle in &keep {
            self.entry(handle)?;
        }
        keep.extend(self.anchor);
        self.entries.retain(|handle, _| keep.contains(handle));
        Ok(())
    }

    fn entry(&self, handle: TraceId) -> Result<&HandleEntry, CausalAddressError> {
        self.entries
            .get(&handle)
            .ok_or(CausalAddressError::UnknownHandle(handle.raw()))
    }
}
