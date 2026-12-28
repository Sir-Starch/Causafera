//! Which lineage produced the event a reference points at.

use std::collections::BTreeMap;

use super::{CausalAddressError, CausalRef, LocalRef};

/// Identity of one immutable history lineage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineageId(pub [u8; 32]);

/// Fork points: each child shares its parent's history up to a tick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineageForks {
    parents: BTreeMap<LineageId, (LineageId, u64)>,
}

impl LineageForks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn fork(
        &mut self,
        child: LineageId,
        parent: LineageId,
        fork_tick: u64,
    ) -> Result<(), CausalAddressError> {
        let mut ancestor = parent;
        loop {
            if ancestor == child {
                return Err(CausalAddressError::LineageCycle);
            }
            match self.parents.get(&ancestor) {
                Some(&(next, _)) => ancestor = next,
                None => break,
            }
        }
        if self.parents.contains_key(&child) {
            return Err(CausalAddressError::DuplicateLineage);
        }
        if self
            .parents
            .get(&parent)
            .is_some_and(|&(_, earlier)| fork_tick < earlier)
        {
            return Err(CausalAddressError::ForkBeforeParent);
        }
        self.parents.insert(child, (parent, fork_tick));
        Ok(())
    }

    /// The lineage whose records answer `reference` when read from `reader`.
    pub fn owner(&self, reader: LineageId, reference: CausalRef) -> LineageId {
        let (mut lineage, target) = match reference {
            CausalRef::Current(address) => (reader, LocalRef::Current(address)),
            CausalRef::Legacy(trace) => (reader, LocalRef::Legacy(trace)),
            CausalRef::Foreign { lineage, target } => (lineage, target),
        };
        while let Some(&(parent, fork_tick)) = self.parents.get(&lineage) {
            let inherited = match target {
                LocalRef::Current(address) => address.completed_tick <= fork_tick,
                // The legacy prefix predates every V10 fork.
                LocalRef::Legacy(_) => true,
            };
            if !inherited {
                break;
            }
            lineage = parent;
        }
        lineage
    }
}
