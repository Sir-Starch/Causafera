//! Contract tests and codec goldens for V10 event addresses.
//!
//! See `docs/rfc/RFC-PERSIST-003.md`, "Event addresses".

use causafera_core::{
    CausalAddressError, CausalRef, CausalSet, EventAddressV1, LineageForks, LineageId,
    OrderingTable, OrdinalRange, Phase, SubjectRegistry,
};
use causafera_types::TraceId;

const SAMPLE: EventAddressV1 = EventAddressV1 {
    completed_tick: 0x0102_0304_0506_0708,
    stable_producer_id: 0x1112_1314,
    operation_schema_id: 0x2122_2324,
    stable_subject_id: 0x3132_3334_3536_3738,
    operation_ordinal: 0x4142_4344,
    substage: 0x5152,
};

const SAMPLE_BYTES: [u8; 32] = [
    0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, // completed_tick
    0x14, 0x13, 0x12, 0x11, // stable_producer_id
    0x24, 0x23, 0x22, 0x21, // operation_schema_id
    0x38, 0x37, 0x36, 0x35, 0x34, 0x33, 0x32, 0x31, // stable_subject_id
    0x44, 0x43, 0x42, 0x41, // operation_ordinal
    0x52, 0x51, // substage
    0x00, 0x00, // reserved
];

fn address(producer: u32, operation: u32, ordinal: u32, subject: u64) -> EventAddressV1 {
    EventAddressV1 {
        completed_tick: 7,
        stable_producer_id: producer,
        operation_schema_id: operation,
        stable_subject_id: subject,
        operation_ordinal: ordinal,
        substage: 0,
    }
}

/// Producer 5 runs in Physics before producer 2, which runs in Mana. Within
/// producer 5, operation 90 is ranked before operation 80.
fn table() -> OrderingTable {
    let mut table = OrderingTable::new();
    table.producer(5, Phase::Physics, 0).unwrap();
    table.producer(2, Phase::Mana, 0).unwrap();
    table.operation(5, 90, 0).unwrap();
    table.operation(5, 80, 1).unwrap();
    table.operation(2, 3, 0).unwrap();
    table
}

#[test]
fn address_encoding_is_frozen() {
    assert_eq!(EventAddressV1::ENCODED_LEN, 32);
    assert_eq!(SAMPLE.encode(), SAMPLE_BYTES);
    assert_eq!(EventAddressV1::decode(&SAMPLE_BYTES), Ok(SAMPLE));
}

#[test]
fn address_decoding_fails_closed() {
    assert_eq!(
        EventAddressV1::decode(&SAMPLE_BYTES[..31]),
        Err(CausalAddressError::Length)
    );
    let mut long = SAMPLE_BYTES.to_vec();
    long.push(0);
    assert_eq!(
        EventAddressV1::decode(&long),
        Err(CausalAddressError::Length)
    );
    for reserved in [30, 31] {
        let mut bytes = SAMPLE_BYTES;
        bytes[reserved] = 1;
        assert_eq!(
            EventAddressV1::decode(&bytes),
            Err(CausalAddressError::Reserved)
        );
    }
}

#[test]
fn causal_reference_encodings_are_frozen() {
    let current = CausalRef::Current(SAMPLE);
    let legacy = CausalRef::Legacy(TraceId::new(0x0a0b));
    let lineage = LineageId([0x5a; 32]);
    let foreign = current.in_lineage(lineage).unwrap();

    let mut expected = vec![1];
    expected.extend_from_slice(&SAMPLE_BYTES);
    assert_eq!(current.encode(), expected);
    assert_eq!(legacy.encode(), [2, 0x0b, 0x0a, 0, 0, 0, 0, 0, 0]);
    let mut wrapped = vec![3];
    wrapped.extend_from_slice(&[0x5a; 32]);
    wrapped.extend_from_slice(&expected);
    assert_eq!(foreign.encode(), wrapped);

    for reference in [current, legacy, foreign] {
        assert_eq!(CausalRef::decode(&reference.encode()), Ok(reference));
    }
    assert_eq!(
        foreign.in_lineage(lineage),
        Err(CausalAddressError::NestedLineage)
    );
    assert_eq!(CausalRef::decode(&[]), Err(CausalAddressError::Length));
    assert_eq!(CausalRef::decode(&[9]), Err(CausalAddressError::Tag(9)));
    let mut nested = vec![3];
    nested.extend_from_slice(&[0x5a; 32]);
    nested.extend_from_slice(&wrapped);
    assert_eq!(
        CausalRef::decode(&nested),
        Err(CausalAddressError::NestedLineage)
    );
}

#[test]
fn canonical_order_follows_ranks_rather_than_numbers() {
    let table = table();
    // Each step raises one component of the order while a later component or a
    // raw schema number falls.
    let ordered = [
        address(5, 90, 1, 9),
        address(5, 90, 2, 1),
        address(5, 80, 0, 0),
        address(2, 3, 0, 0),
    ];
    for pair in ordered.windows(2) {
        assert!(table.order_key(pair[0]).unwrap() < table.order_key(pair[1]).unwrap());
    }

    let mut later_substage = address(5, 90, 0, 0);
    later_substage.substage = 1;
    assert!(
        table.order_key(address(5, 80, 9, 9)).unwrap() < table.order_key(later_substage).unwrap(),
        "substage outranks operation rank"
    );
    let mut next_tick = address(5, 90, 0, 0);
    next_tick.completed_tick = 8;
    assert!(table.order_key(address(2, 3, 9, 9)).unwrap() < table.order_key(next_tick).unwrap());
}

#[test]
fn ordering_table_rejects_ambiguity() {
    let mut table = table();
    assert_eq!(
        table.producer(5, Phase::Mana, 1),
        Err(CausalAddressError::DuplicateProducer(5))
    );
    assert_eq!(
        table.producer(6, Phase::Physics, 0),
        Err(CausalAddressError::DuplicateProducerRank(6))
    );
    assert_eq!(
        table.operation(5, 90, 3),
        Err(CausalAddressError::DuplicateOperation(5, 90))
    );
    assert_eq!(
        table.operation(77, 1, 0),
        Err(CausalAddressError::UnknownProducer(77))
    );
    assert_eq!(
        table.order_key(address(5, 81, 0, 0)),
        Err(CausalAddressError::UnknownOperation(5, 81))
    );
}

#[test]
fn a_tick_batch_rejects_duplicates_and_parents_that_do_not_precede() {
    let table = table();
    let first = address(5, 90, 0, 0);
    let second = address(5, 80, 0, 0);
    let good = [
        (second, vec![CausalRef::Current(first)]),
        (first, Vec::new()),
    ];
    assert_eq!(table.validate_tick(7, &good), Ok(vec![1, 0]));

    assert_eq!(
        table.validate_tick(7, &[(first, Vec::new()), (first, Vec::new())]),
        Err(CausalAddressError::DuplicateAddress)
    );
    assert_eq!(
        table.validate_tick(7, &[(first, vec![CausalRef::Current(second)])]),
        Err(CausalAddressError::FutureParent)
    );
    assert_eq!(
        table.validate_tick(7, &[(first, vec![CausalRef::Current(first)])]),
        Err(CausalAddressError::FutureParent),
        "an event is not its own parent"
    );
    assert_eq!(
        table.validate_tick(8, &[(first, Vec::new())]),
        Err(CausalAddressError::WrongTick)
    );

    // Operations of equal rank are separated by ordinal; an exact tie has no
    // order and is rejected.
    let mut tied = OrderingTable::new();
    tied.producer(1, Phase::Action, 0).unwrap();
    tied.operation(1, 14, 0).unwrap();
    tied.operation(1, 7, 0).unwrap();
    assert_eq!(
        tied.validate_tick(
            7,
            &[
                (address(1, 14, 0, 0), Vec::new()),
                (address(1, 7, 0, 0), Vec::new())
            ]
        ),
        Err(CausalAddressError::DuplicateAddress)
    );
}

fn range(ordinal: u32, count: u32) -> OrdinalRange {
    OrdinalRange {
        completed_tick: 7,
        stable_producer_id: 11,
        operation_schema_id: 36,
        substage: 2,
        first_ordinal: ordinal,
        count,
    }
}

#[test]
fn causal_sets_have_one_canonical_form_and_encoding() {
    let set = CausalSet::new(vec![range(10, 2), range(0, 3), range(3, 1), range(11, 4)]).unwrap();
    assert_eq!(set.ranges(), [range(0, 4), range(10, 5)]);
    assert_eq!(set.len(), 9);
    assert!(set.contains(&range(12, 1)));
    assert!(!set.contains(&range(9, 1)));

    let bytes = set.encode();
    assert_eq!(bytes.len(), 4 + 2 * 28);
    assert_eq!(
        &bytes[..32],
        [
            2, 0, 0, 0, // range count
            7, 0, 0, 0, 0, 0, 0, 0, // tick
            11, 0, 0, 0, // producer
            36, 0, 0, 0, // operation
            2, 0, // substage
            0, 0, // reserved
            0, 0, 0, 0, // first ordinal
            4, 0, 0, 0, // count
        ]
    );
    assert_eq!(CausalSet::decode(&bytes), Ok(set));
}

#[test]
fn causal_sets_reject_overflow_and_noncanonical_bytes() {
    assert_eq!(
        CausalSet::new(vec![range(0, 0)]),
        Err(CausalAddressError::EmptyRange)
    );
    assert_eq!(
        CausalSet::new(vec![range(u32::MAX, 2)]),
        Err(CausalAddressError::OrdinalOverflow)
    );
    let last = CausalSet::new(vec![range(u32::MAX, 1)]).unwrap();
    assert_eq!(CausalSet::decode(&last.encode()), Ok(last));

    let canonical = CausalSet::new(vec![range(0, 1), range(5, 1)]).unwrap();
    let mut bytes = canonical.encode();
    let swapped: Vec<u8> = [&bytes[..4], &bytes[32..], &bytes[4..32]].concat();
    assert_eq!(
        CausalSet::decode(&swapped),
        Err(CausalAddressError::NonCanonical)
    );
    // Second range made adjacent to the first: decodable, but not the one form.
    bytes[52..56].copy_from_slice(&1_u32.to_le_bytes());
    assert_eq!(
        CausalSet::decode(&bytes),
        Err(CausalAddressError::NonCanonical)
    );
    // A count that the input cannot hold must not allocate.
    assert_eq!(
        CausalSet::decode(&u32::MAX.to_le_bytes()),
        Err(CausalAddressError::Length)
    );
}

#[test]
fn subjects_are_assigned_in_key_order_and_never_renumbered() {
    let keys = [b"cell/2".to_vec(), b"cell/0".to_vec(), b"cell/1".to_vec()];
    let mut registry = SubjectRegistry::bootstrap(4, keys.clone()).unwrap();
    let mut reversed = keys.to_vec();
    reversed.reverse();
    assert_eq!(registry, SubjectRegistry::bootstrap(4, reversed).unwrap());
    assert_eq!(registry.id(b"cell/0"), Some(0));
    assert_eq!(registry.id(b"cell/2"), Some(2));

    assert_eq!(registry.allocate(b"a-later-key".to_vec()), Ok(3));
    assert_eq!(registry.id(b"cell/0"), Some(0));
    assert_eq!(
        registry.allocate(b"cell/1".to_vec()),
        Err(CausalAddressError::DuplicateSubject)
    );
    assert_eq!(
        SubjectRegistry::bootstrap(4, [b"x".to_vec(), b"x".to_vec()]),
        Err(CausalAddressError::DuplicateSubject)
    );

    // Retiring a subject must not free its number for reuse.
    assert_eq!(registry.retire(b"a-later-key"), Some(3));
    assert_eq!(registry.allocate(b"another".to_vec()), Ok(4));
}

#[test]
fn subject_registry_encoding_is_frozen_and_checked() {
    let registry = SubjectRegistry::bootstrap(4, [b"b".to_vec(), b"a".to_vec()]).unwrap();
    let bytes = registry.encode().unwrap();
    assert_eq!(
        bytes,
        [
            4, 0, 0, 0, // namespace
            2, 0, 0, 0, 0, 0, 0, 0, // next id
            2, 0, 0, 0, // entry count
            0, 0, 0, 0, 0, 0, 0, 0, 1, 0, b'a', //
            1, 0, 0, 0, 0, 0, 0, 0, 1, 0, b'b',
        ]
    );
    assert_eq!(SubjectRegistry::decode(&bytes), Ok(registry));

    let mut reused_id = bytes.clone();
    reused_id[27] = 0;
    assert_eq!(
        SubjectRegistry::decode(&reused_id),
        Err(CausalAddressError::NonCanonical)
    );
    let mut id_past_counter = bytes.clone();
    id_past_counter[4] = 1;
    assert_eq!(
        SubjectRegistry::decode(&id_past_counter),
        Err(CausalAddressError::NonCanonical)
    );
    let mut same_key = bytes.clone();
    *same_key.last_mut().unwrap() = b'a';
    assert_eq!(
        SubjectRegistry::decode(&same_key),
        Err(CausalAddressError::DuplicateSubject)
    );
    assert_eq!(
        SubjectRegistry::decode(&bytes[..bytes.len() - 1]),
        Err(CausalAddressError::Length)
    );
}

#[test]
fn references_resolve_to_the_lineage_that_produced_the_tick() {
    let root = LineageId([1; 32]);
    let child = LineageId([2; 32]);
    let grandchild = LineageId([3; 32]);
    let mut forks = LineageForks::new();
    forks.fork(child, root, 10).unwrap();
    forks.fork(grandchild, child, 20).unwrap();

    let at = |tick| {
        let mut current = SAMPLE;
        current.completed_tick = tick;
        CausalRef::Current(current)
    };
    assert_eq!(forks.owner(grandchild, at(10)), root);
    assert_eq!(forks.owner(grandchild, at(11)), child);
    assert_eq!(forks.owner(grandchild, at(20)), child);
    assert_eq!(forks.owner(grandchild, at(21)), grandchild);
    assert_eq!(forks.owner(child, at(11)), child);
    // A legacy trace predates every V10 fork.
    assert_eq!(
        forks.owner(grandchild, CausalRef::Legacy(TraceId::new(1))),
        root
    );
    // An explicit source lineage is not reinterpreted through the reader's.
    let other = LineageId([9; 32]);
    assert_eq!(
        forks.owner(grandchild, at(30).in_lineage(other).unwrap()),
        other
    );

    assert_eq!(
        forks.fork(child, grandchild, 30),
        Err(CausalAddressError::LineageCycle)
    );
    assert_eq!(
        forks.fork(LineageId([4; 32]), grandchild, 5),
        Err(CausalAddressError::ForkBeforeParent)
    );
}
