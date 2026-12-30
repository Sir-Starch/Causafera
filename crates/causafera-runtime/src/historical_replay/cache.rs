//! Replayed ticks kept for the next question about them.
//!
//! Only a tick that reproduced its commit is kept, under that commit's root,
//! which names one tick of one history. Nothing here is written to disk, and an
//! answer never depends on what is held: a tick that was let go is replayed
//! again.
//!
//! Beside them is the one place this world is replayed in.

use std::collections::BTreeMap;
use std::mem::size_of;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::Observed;
use super::slot::ReplaySlot;
use crate::DurableSession;

const DEFAULT_LIMIT: usize = 256 << 20;

/// What the replays of one world share.
pub(crate) struct ReplayCache {
    kept: Mutex<Kept>,
    pub(super) slot: ReplaySlot,
}

struct Kept {
    limit: usize,
    bytes: usize,
    /// Counts uses, to tell which tick was asked about longest ago.
    uses: u64,
    ticks: BTreeMap<[u8; 32], Tick>,
}

struct Tick {
    observed: Arc<Observed>,
    bytes: usize,
    used: u64,
}

impl Default for ReplayCache {
    fn default() -> Self {
        Self {
            kept: Mutex::new(Kept {
                limit: DEFAULT_LIMIT,
                bytes: 0,
                uses: 0,
                ticks: BTreeMap::new(),
            }),
            slot: ReplaySlot::default(),
        }
    }
}

impl ReplayCache {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        // Nothing that holds the lock can leave the count and the map apart.
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn get(&self, commit_root: &[u8; 32]) -> Option<Arc<Observed>> {
        let mut kept = self.kept();
        kept.uses += 1;
        let uses = kept.uses;
        let tick = kept.ticks.get_mut(commit_root)?;
        tick.used = uses;
        Some(Arc::clone(&tick.observed))
    }

    pub(super) fn keep(&self, commit_root: [u8; 32], observed: Arc<Observed>) {
        let bytes = size(&observed);
        let mut kept = self.kept();
        kept.uses += 1;
        let tick = Tick {
            observed,
            bytes,
            used: kept.uses,
        };
        kept.bytes += bytes;
        if let Some(replaced) = kept.ticks.insert(commit_root, tick) {
            kept.bytes -= replaced.bytes;
        }
        kept.trim();
    }
}

impl Kept {
    fn trim(&mut self) {
        while self.bytes > self.limit {
            let Some(oldest) = self
                .ticks
                .iter()
                .min_by_key(|(_, tick)| tick.used)
                .map(|(root, _)| *root)
            else {
                break;
            };
            if let Some(tick) = self.ticks.remove(&oldest) {
                self.bytes -= tick.bytes;
            }
        }
    }
}

fn held<T>(vector: &Vec<T>) -> usize {
    vector.capacity() * size_of::<T>()
}

/// The bytes of a replayed tick: itself and the vectors it owns.
fn size(observed: &Observed) -> usize {
    let evidence = &observed.evidence;
    let witnesses: usize = observed
        .witnesses
        .iter()
        .map(|witness| held(&witness.causes) + held(&witness.effects))
        .sum();
    let water: usize = evidence
        .hydrology_transfers
        .iter()
        .map(|transfer| held(&transfer.causes))
        .sum();
    let heat: usize = evidence
        .thermal_transfers
        .iter()
        .map(|transfer| held(&transfer.faces) + held(&transfer.reservoirs))
        .sum();
    size_of::<Observed>()
        + held(&observed.witnesses)
        + witnesses
        + held(&evidence.hydrology_transfers)
        + water
        + held(&evidence.thermal_transfers)
        + heat
        + held(&evidence.thermal_boundaries)
        + held(&evidence.material_contacts)
        + held(&evidence.material_gates)
        + held(&evidence.material_exchanges)
}

impl DurableSession {
    /// Bounds the replayed ticks kept to answer repeated queries, in the bytes
    /// of what they hold: 256 MiB unless set, and nothing is kept at zero.
    /// The ticks asked about longest ago are let go first.
    pub fn set_history_cache_limit(&self, bytes: usize) {
        let mut kept = self.replayed.kept();
        kept.limit = bytes;
        kept.trim();
    }

    /// The bytes of the replayed ticks kept now.
    pub fn history_cache_bytes(&self) -> usize {
        self.replayed.kept().bytes
    }
}
