//! V10 event identity: stable addresses, their canonical order, collision-free
//! subjects and lineage resolution.
//!
//! Nothing here is consulted by the V9 executor. The types exist so that the
//! encodings and ordering rules are frozen, with goldens, before any producer
//! emits an address. See `docs/rfc/RFC-PERSIST-003.md`.

mod address;
mod codec;
mod handles;
mod lineage;
mod marks;
mod order;
mod rows;
mod set;
mod subjects;

pub use address::*;
pub use handles::*;
pub use lineage::*;
pub use order::*;
pub use set::*;
pub use subjects::*;

use thiserror::Error;

/// Why an address, reference, set or registry was refused.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum CausalAddressError {
    #[error("encoded length does not match the contents")]
    Length,
    #[error("reserved bytes are not zero")]
    Reserved,
    #[error("unknown reference tag {0}")]
    Tag(u8),
    #[error("a cross-lineage reference cannot contain another")]
    NestedLineage,
    #[error("encoding is not the canonical form")]
    NonCanonical,
    #[error("producer {0} is already registered")]
    DuplicateProducer(u32),
    #[error("producer {0} shares an execution rank with another producer")]
    DuplicateProducerRank(u32),
    #[error("producer {0} is not registered")]
    UnknownProducer(u32),
    #[error("operation {1} of producer {0} is already registered")]
    DuplicateOperation(u32, u32),
    #[error("operation {1} of producer {0} is not registered")]
    UnknownOperation(u32, u32),
    #[error("handle {0} is out of order or past the next one")]
    HandleOutOfOrder(u64),
    #[error("two events share one place in the canonical order")]
    DuplicateAddress,
    #[error("an event belongs to a different tick than its batch")]
    WrongTick,
    #[error("a parent does not precede its child")]
    FutureParent,
    #[error("a same-tick parent is not part of the batch")]
    UnknownParent,
    #[error("a causal range is empty")]
    EmptyRange,
    #[error("operation ordinals overflow")]
    OrdinalOverflow,
    #[error("a subject key or identifier is already taken")]
    DuplicateSubject,
    #[error("subject identifiers are exhausted")]
    SubjectsExhausted,
    #[error("a lineage cannot descend from itself")]
    LineageCycle,
    #[error("a lineage is already forked")]
    DuplicateLineage,
    #[error("a fork cannot precede its parent's own fork")]
    ForkBeforeParent,
    #[error("causal handle {0} is not held")]
    UnknownHandle(u64),
    #[error("an event that already has a child cannot become the anchor")]
    AnchorHasDescendants,
    #[error("causal handles are exhausted")]
    HandlesExhausted,
    #[error("the handle table is not in the transaction state this needs")]
    Transaction,
    #[error("two persisted handle entries have the same address")]
    DuplicateEntry,
    #[error("the persisted anchor does not agree with its entries")]
    InvalidAnchor,
}
