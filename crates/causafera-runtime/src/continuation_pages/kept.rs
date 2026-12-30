//! Digests of pages whose source is replaced and never changed in place.
//!
//! The object registry and each chunk's ground are shared behind an `Arc`.
//! While the `Arc` a page was made from is held here nothing can write through
//! it, so the page's bytes cannot differ and a root takes its digest over
//! without encoding it. Only digests are kept: saving writes every page.

use std::collections::BTreeMap;
use std::sync::Arc;

use causafera_geography::HydraulicSubstrateCell;
use causafera_persistence::PageKey;
use causafera_types::ChartChunkCoord;

use crate::HydrologyObjectRegistry;

type Named = (PageKey, [u8; 32]);
type Ground = Arc<[HydraulicSubstrateCell]>;

/// What the last root left for the next one.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeptDigests {
    registry: Option<(Arc<HydrologyObjectRegistry>, Vec<Named>)>,
    ground: BTreeMap<ChartChunkCoord, (Ground, Named)>,
}

/// One root's use of [`KeptDigests`]: what it takes over and what it leaves.
pub(crate) struct Keeping<'a> {
    kept: &'a mut KeptDigests,
    /// Pages taken over, which the root's sink never sees.
    pub(super) taken: Vec<Named>,
}

impl<'a> Keeping<'a> {
    pub(super) fn new(kept: &'a mut KeptDigests) -> Self {
        Self {
            kept,
            taken: Vec::new(),
        }
    }

    /// `true` if the pages of this very registry are known and now taken.
    pub(super) fn take_registry(&mut self, registry: &Arc<HydrologyObjectRegistry>) -> bool {
        let Some((made_from, pages)) = &self.kept.registry else {
            return false;
        };
        let same = Arc::ptr_eq(made_from, registry);
        if same {
            self.taken.extend_from_slice(pages);
        }
        same
    }

    pub(super) fn keep_registry(
        &mut self,
        registry: &Arc<HydrologyObjectRegistry>,
        pages: Vec<Named>,
    ) {
        self.kept.registry = Some((Arc::clone(registry), pages));
    }

    /// `true` if the page of this very ground of `chunk` is known and now taken.
    pub(super) fn take_ground(&mut self, chunk: ChartChunkCoord, ground: &Ground) -> bool {
        match self.kept.ground.get(&chunk) {
            Some((made_from, page)) if Arc::ptr_eq(made_from, ground) => {
                self.taken.push(*page);
                true
            }
            _ => false,
        }
    }

    pub(super) fn keep_ground(&mut self, chunk: ChartChunkCoord, ground: Ground, page: Named) {
        self.kept.ground.insert(chunk, (ground, page));
    }
}
