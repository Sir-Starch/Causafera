//! The V10 canonical order of every event this engine emits.
//!
//! Producers keep the identifiers the V9 scheduler assigned them, which also key
//! their random streams. Operations keep their V9 event kind numbers, except
//! hydrology's: its event kinds are too coarse to order, so its operations are
//! its V9 process kinds. Ranks are declared here and checked against the causal
//! edges V9 actually records, so that the new order cannot silently reverse an
//! existing dependency.
//!
//! No V9 code path reads this table. See `docs/rfc/RFC-PERSIST-003.md`.

use causafera_core::{CausalAddressError, OrderingTable, Phase};
use causafera_domains::process;

/// Causal bootstrap. Never assigned by the scheduler's counter.
pub const GENESIS_PRODUCER_ID: u32 = u32::MAX;
/// Admission of external inputs, before Physics reads. Uses no random stream.
pub const ADMISSION_PRODUCER_ID: u32 = 12;
/// Reserved operation recording one admission decision.
pub const ADMISSION_OPERATION: u32 = 45;

/// V9 event kinds that are aggregation scaffolding. V10 expresses them as
/// canonical cause sets rather than as events.
pub const DERIVED_EVENT_KINDS: [u64; 3] = [
    crate::HYDROLOGY_BATCH_AGGREGATE_EVENT_KIND,
    crate::HYDROLOGY_COARSE_INPUT_LEAF_EVENT_KIND,
    crate::HYDROLOGY_COARSE_INPUT_AGGREGATE_EVENT_KIND,
];

/// Events of the V9 history an upgraded session inherited. No V10 tick commits
/// one, so it is in no ordering registry: its address is its V9 tick and kind,
/// with the V9 trace number as the subject.
pub const LEGACY_PRODUCER_ID: u32 = u32::MAX - 1;

/// Hydrology's producer identifier.
pub(crate) const HYDROLOGY_PRODUCER_ID: u32 = 11;

/// V9 event kinds whose V10 operation is the process kind instead.
pub const HYDROLOGY_PROCESS_RANKED_EVENT_KINDS: [u64; 6] = [
    crate::HYDROLOGY_FORCING_EVENT_KIND,
    crate::HYDROLOGY_CELL_CHANGE_EVENT_KIND,
    crate::HYDROLOGY_EDGE_TRANSFER_EVENT_KIND,
    crate::HYDROLOGY_CONSERVATION_EVENT_KIND,
    crate::HYDROLOGY_REPRESENTATION_EVENT_KIND,
    crate::HYDROLOGY_COARSE_PROCESS_EVENT_KIND,
];

/// Within one substage: the coarse process that decides a group's amount, then
/// the events applying it, then the transfers that read an applied settlement.
const HYDROLOGY_OPERATIONS: &[(u32, u32)] = &[
    (process::COARSE_PROCESS, 0),
    (process::FORCING_APPLICATION, 1),
    (process::FORCING_SETTLEMENT, 1),
    (process::INFILTRATION, 1),
    (process::PERCOLATION, 1),
    (process::EVAPOTRANSPIRATION, 1),
    (process::SURFACE_ROUTING, 1),
    (process::GROUNDWATER_ROUTING, 1),
    (process::CONVEYANCE_RELEASE, 1),
    (process::REPRESENTATION, 1),
    (process::CONSERVATION, 1),
    (process::CONVEYANCE_INFLOW, 2),
    (process::BASEFLOW, 2),
    (process::CONVEYANCE_SETTLEMENT, 2),
];

/// `(producer, phase, rank within the phase, operations)`; each operation is
/// `(operation schema, microstage rank)`.
///
/// Producers that commit one event at a time may cause an event of any of their
/// operations from any other, so those operations share rank zero and order by
/// ordinal.
type Producer = (u32, Phase, u32, &'static [(u32, u32)]);

const PRODUCERS: &[Producer] = &[
    (
        GENESIS_PRODUCER_ID,
        Phase::Physics,
        0,
        &[
            (1, 0),
            (8, 0),
            (10, 0),
            (12, 0),
            (13, 0),
            (28, 0),
            (29, 0),
            (34, 0),
            (39, 0),
        ],
    ),
    (
        ADMISSION_PRODUCER_ID,
        Phase::Physics,
        1,
        &[(ADMISSION_OPERATION, 0)],
    ),
    // Physical pattern sampling.
    (0, Phase::Physics, 2, &[]),
    // Thermal reservoir intake.
    (9, Phase::Physics, 3, &[]),
    // Thermal evolution: reservoir transfer, surface exchange, cell change,
    // conservation.
    (10, Phase::Physics, 4, &[(30, 0), (33, 1), (31, 2), (32, 3)]),
    // Hydrology.
    (
        HYDROLOGY_PRODUCER_ID,
        Phase::Physics,
        5,
        HYDROLOGY_OPERATIONS,
    ),
    // Experiment recipe mana sources.
    (1, Phase::Mana, 0, &[(17, 0)]),
    // Mana evolution.
    (2, Phase::Mana, 1, &[(3, 0)]),
    // Mana material effects.
    (3, Phase::Mana, 2, &[(15, 0)]),
    // Resolution.
    (4, Phase::Resolution, 0, &[(4, 0)]),
    // Perception and cognition emit no events.
    (5, Phase::Perception, 0, &[]),
    (6, Phase::Cognition, 0, &[]),
    // Actor action: contact and rejection.
    (7, Phase::Action, 0, &[(7, 0), (14, 0)]),
    // Population lifecycle.
    (8, Phase::Lifecycle, 0, &[(9, 0), (10, 0), (11, 0), (12, 0)]),
];

/// The producer of an event kind committed after genesis. Hydrology is not
/// found here: its operations are process kinds, not event kinds.
pub(crate) fn v10_producer_of(operation: u32) -> Option<u32> {
    PRODUCERS
        .iter()
        .filter(|(producer, ..)| !matches!(*producer, GENESIS_PRODUCER_ID | HYDROLOGY_PRODUCER_ID))
        .find(|(.., operations)| operations.iter().any(|&(id, _)| id == operation))
        .map(|&(producer, ..)| producer)
}

/// The registry addresses are ordered and validated by.
pub fn v10_ordering_table() -> Result<OrderingTable, CausalAddressError> {
    let mut table = OrderingTable::new();
    for &(producer, phase, rank, operations) in PRODUCERS {
        table.producer(producer, phase, rank)?;
        for &(operation, microstage) in operations {
            table.operation(producer, operation, microstage)?;
        }
    }
    Ok(table)
}

/// The identity of the ordering registry, which a journal pins: under another
/// registry the same events would be addressed or ordered differently.
pub fn v10_trace_registry_digest() -> [u8; 32] {
    let mut producers: Vec<&Producer> = PRODUCERS.iter().collect();
    producers.sort_by_key(|producer| producer.0);
    let mut bytes = b"cf/trace-registry/v10".to_vec();
    for &(producer, phase, rank, operations) in producers {
        // `Phase::ALL` holds every phase, so the position always exists.
        let phase_rank = Phase::ALL
            .iter()
            .take_while(|other| **other != phase)
            .count();
        let mut operations = operations.to_vec();
        operations.sort_unstable();
        for value in [producer, phase_rank as u32, rank, operations.len() as u32] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for (operation, microstage) in operations {
            bytes.extend_from_slice(&operation.to_le_bytes());
            bytes.extend_from_slice(&microstage.to_le_bytes());
        }
    }
    causafera_core::cost_profile::hashed(bytes.len() as u64);
    *blake3::hash(&bytes).as_bytes()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::capture_hydrology_batch;
