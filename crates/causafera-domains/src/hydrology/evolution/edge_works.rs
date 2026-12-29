//! Each edge's running state, found by its key.

use std::ops::Index;

use causafera_geography::HydrologyEdgeKey;

use super::EdgeWork;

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

    pub(super) fn keys(&self) -> impl Iterator<Item = &HydrologyEdgeKey> {
        self.0.iter().map(|(key, _)| key)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &EdgeWork> {
        self.0.iter().map(|(_, work)| work)
    }

    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut EdgeWork> {
        self.0.iter_mut().map(|(_, work)| work)
    }
}

impl Index<&HydrologyEdgeKey> for EdgeWorks {
    type Output = EdgeWork;

    fn index(&self, key: &HydrologyEdgeKey) -> &EdgeWork {
        self.get(key).expect("the edge is in the tick")
    }
}
