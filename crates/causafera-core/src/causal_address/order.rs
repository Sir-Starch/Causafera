//! The canonical causal order of one tick.

use std::collections::{BTreeMap, BTreeSet};

use crate::phases::Phase;

use super::{CausalAddressError, CausalRef, EventAddressV1};

/// Position of an address in causal order. Fields compare in declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CausalOrderKey {
    tick: u64,
    phase_rank: usize,
    producer_rank: u32,
    substage: u16,
    operation_rank: u32,
    ordinal: u32,
    subject: u64,
}

/// Execution ranks of every producer and of every operation it may emit.
///
/// Ranks are declared rather than derived from schema numbers, which say what a
/// thing is and not when it runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrderingTable {
    producers: BTreeMap<u32, (usize, u32)>,
    operations: BTreeMap<(u32, u32), u32>,
}

impl OrderingTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declare a producer, its phase and its rank among that phase's producers.
    pub fn producer(
        &mut self,
        producer: u32,
        phase: Phase,
        rank: u32,
    ) -> Result<(), CausalAddressError> {
        if self.producers.contains_key(&producer) {
            return Err(CausalAddressError::DuplicateProducer(producer));
        }
        // `Phase::ALL` holds every phase, so the position always exists.
        let phase_rank = Phase::ALL
            .iter()
            .position(|candidate| *candidate == phase)
            .unwrap_or(Phase::COUNT);
        if self
            .producers
            .values()
            .any(|used| *used == (phase_rank, rank))
        {
            return Err(CausalAddressError::DuplicateProducerRank(producer));
        }
        self.producers.insert(producer, (phase_rank, rank));
        Ok(())
    }

    /// Declare an operation and its microstage rank within its producer.
    ///
    /// Operations whose instances may cause one another in any combination share
    /// a rank, and are ordered by ordinal alone.
    pub fn operation(
        &mut self,
        producer: u32,
        operation: u32,
        rank: u32,
    ) -> Result<(), CausalAddressError> {
        if !self.producers.contains_key(&producer) {
            return Err(CausalAddressError::UnknownProducer(producer));
        }
        if self
            .operations
            .insert((producer, operation), rank)
            .is_some()
        {
            return Err(CausalAddressError::DuplicateOperation(producer, operation));
        }
        Ok(())
    }

    pub fn order_key(&self, address: EventAddressV1) -> Result<CausalOrderKey, CausalAddressError> {
        let producer = address.stable_producer_id;
        let operation = address.operation_schema_id;
        let &(phase_rank, producer_rank) = self
            .producers
            .get(&producer)
            .ok_or(CausalAddressError::UnknownProducer(producer))?;
        let &operation_rank = self
            .operations
            .get(&(producer, operation))
            .ok_or(CausalAddressError::UnknownOperation(producer, operation))?;
        Ok(CausalOrderKey {
            tick: address.completed_tick,
            phase_rank,
            producer_rank,
            substage: address.substage,
            operation_rank,
            ordinal: address.operation_ordinal,
            subject: address.stable_subject_id,
        })
    }

    /// Check one tick's events and return their indices in canonical order.
    ///
    /// The batch is the whole tick: a parent from the same tick must be in it
    /// and must precede its child. Parents from earlier ticks, the legacy
    /// prefix or another lineage are resolved elsewhere.
    pub fn validate_tick(
        &self,
        tick: u64,
        events: &[(EventAddressV1, Vec<CausalRef>)],
    ) -> Result<Vec<usize>, CausalAddressError> {
        let mut ordered = BTreeMap::new();
        let mut present = BTreeSet::new();
        for (index, (address, _)) in events.iter().enumerate() {
            if address.completed_tick != tick {
                return Err(CausalAddressError::WrongTick);
            }
            if ordered.insert(self.order_key(*address)?, index).is_some() {
                return Err(CausalAddressError::DuplicateAddress);
            }
            present.insert(*address);
        }
        for (address, parents) in events {
            let child = self.order_key(*address)?;
            for parent in parents {
                let CausalRef::Current(parent) = parent else {
                    continue;
                };
                if parent.completed_tick < tick {
                    continue;
                }
                if parent.completed_tick > tick || self.order_key(*parent)? >= child {
                    return Err(CausalAddressError::FutureParent);
                }
                if !present.contains(parent) {
                    return Err(CausalAddressError::UnknownParent);
                }
            }
        }
        Ok(ordered.into_values().collect())
    }
}
