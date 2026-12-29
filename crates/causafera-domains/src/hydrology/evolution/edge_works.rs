//! Each edge's running state, found by its key.

use std::ops::Index;

use causafera_geography::HydrologyEdgeKey;

use super::EdgeWork;
use crate::hydrology::{HydrologyError, HydrologyWorkers};

/// How many entries one thread takes at a time in [`EdgeWorks::map_runs`].
const RUN_PART: usize = 1 << 14;

/// The edges of one tick, in edge-key order. They are the conveyance graph's
/// edges, so none is added or removed while the tick runs and a vector holds
/// them.
#[derive(Clone, Debug)]
pub(super) struct EdgeWorks(Vec<(HydrologyEdgeKey, EdgeWork)>);

impl EdgeWorks {
    /// `ascending` names every edge once, in key order.
    pub(super) fn new(ascending: impl Iterator<Item = (HydrologyEdgeKey, EdgeWork)>) -> Self {
        let works: Vec<_> = ascending.collect();
        debug_assert!(works.is_sorted_by(|left, right| left.0 < right.0));
        Self(works)
    }

    fn position(&self, key: &HydrologyEdgeKey) -> Option<usize> {
        self.0.binary_search_by_key(key, |(held, _)| *held).ok()
    }

    pub(super) fn get(&self, key: &HydrologyEdgeKey) -> Option<&EdgeWork> {
        self.position(key).map(|at| &self.0[at].1)
    }

    pub(super) fn get_mut(&mut self, key: &HydrologyEdgeKey) -> Option<&mut EdgeWork> {
        self.position(key).map(|at| &mut self.0[at].1)
    }

    /// The edge at a position in key order.
    pub(super) fn at_mut(&mut self, at: usize) -> &mut EdgeWork {
        &mut self.0[at].1
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&HydrologyEdgeKey, &EdgeWork)> {
        self.0.iter().map(|(key, work)| (key, work))
    }

    pub(super) fn entries(&self) -> &[(HydrologyEdgeKey, EdgeWork)] {
        &self.0
    }

    pub(super) fn entries_mut(&mut self) -> &mut [(HydrologyEdgeKey, EdgeWork)] {
        &mut self.0
    }

    /// `work` on every edge `entries` names, with the entries that name it, the
    /// results in key order. `key` must ascend over `entries` and name held
    /// edges. Stretches of the keys run apart from one another.
    pub(super) fn map_runs<T: Sync, R: Send>(
        &mut self,
        workers: &HydrologyWorkers,
        entries: &[T],
        key: impl Fn(&T) -> HydrologyEdgeKey + Send + Sync,
        work: impl Fn(HydrologyEdgeKey, &mut EdgeWork, &[T]) -> Result<Option<R>, HydrologyError>
        + Send
        + Sync,
    ) -> Result<Vec<R>, HydrologyError> {
        let mut parts = Vec::new();
        let mut rest = entries;
        let mut edges = self.0.as_mut_slice();
        while !rest.is_empty() {
            let mut end = rest.len().min(RUN_PART);
            while end < rest.len() && key(&rest[end]) == key(&rest[end - 1]) {
                end += 1;
            }
            let (part, tail) = rest.split_at(end);
            let last = key(&part[end - 1]);
            let held = edges.partition_point(|(edge, _)| *edge <= last);
            let (own, others) = edges.split_at_mut(held);
            parts.push((own, part));
            rest = tail;
            edges = others;
        }
        let results = workers.map_owned(parts, |(own, part)| {
            let mut results = Vec::new();
            let mut at = 0;
            for run in part.chunk_by(|left, right| key(left) == key(right)) {
                let named = key(&run[0]);
                // Both ascend, so the edge is at or after the last one found.
                at += own[at..]
                    .iter()
                    .position(|(edge, _)| *edge == named)
                    .expect("the edge is in the tick");
                results.extend(work(named, &mut own[at].1, run)?);
            }
            Ok::<_, HydrologyError>(results)
        })?;
        Ok(results.into_iter().flatten().collect())
    }
}

impl Index<&HydrologyEdgeKey> for EdgeWorks {
    type Output = EdgeWork;

    fn index(&self, key: &HydrologyEdgeKey) -> &EdgeWork {
        self.get(key).expect("the edge is in the tick")
    }
}
