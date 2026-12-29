//! The witnesses of one tick, read a page at a time.

use std::num::NonZeroUsize;

use causafera_core::EventAddressV1;

use crate::{DurableSession, RuntimeError, Witness};

/// Some of a tick's witnesses, in address order.
#[derive(Clone, Debug, PartialEq)]
pub struct WitnessPage {
    pub tick: u64,
    /// The commit these witnesses reproduce.
    pub commit_root: [u8; 32],
    /// Ticks that had to be recomputed, the tick itself included.
    pub replayed_ticks: u64,
    /// How many witnesses the whole tick has.
    pub total: usize,
    pub witnesses: Vec<Witness>,
    /// Where the next page starts from; `None` on the last. A committed tick
    /// does not change, so the address stays a valid place to continue.
    pub next: Option<EventAddressV1>,
}

impl DurableSession {
    /// Up to `limit` witnesses of the committed `tick` that follow `after`.
    /// `after` must be an event of that tick. `None` if `cancel` answered
    /// `true`.
    pub fn witness_page(
        &self,
        tick: u64,
        after: Option<EventAddressV1>,
        limit: NonZeroUsize,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<WitnessPage>, RuntimeError> {
        let Some(((commit_root, observed), replayed_ticks)) = self.observed(tick, cancel)? else {
            return Ok(None);
        };
        let held = &observed.witnesses;
        let start = match after {
            None => 0,
            Some(address) => {
                held.binary_search_by_key(&address, |witness| witness.address)
                    .map_err(|_| RuntimeError::NoSuchEvent { tick })?
                    + 1
            }
        };
        let end = held.len().min(start.saturating_add(limit.get()));
        let witnesses = held[start..end].to_vec();
        let next = (end < held.len())
            .then(|| witnesses.last().map(|witness| witness.address))
            .flatten();
        Ok(Some(WitnessPage {
            tick,
            commit_root,
            replayed_ticks,
            total: held.len(),
            witnesses,
            next,
        }))
    }
}
