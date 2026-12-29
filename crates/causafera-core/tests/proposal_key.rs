//! A proposal key is its canonical bytes, however long its carrier is.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use causafera_core::CausalEventProposalKey;

fn hash(key: &CausalEventProposalKey) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

#[test]
fn keys_of_every_length_compare_hash_and_round_trip_as_their_bytes() {
    // Around the length at which a key stops being held inline.
    let lengths = [0, 1, 23, 45, 49, 50, 51, 52, 200, 4_000];
    let keys: Vec<_> = lengths
        .iter()
        .flat_map(|&length| {
            [0_u8, 7, 255].map(|fill| {
                let carrier = vec![fill; length];
                let key = CausalEventProposalKey::new(3, 9, &carrier, 5).unwrap();
                assert_eq!(key.substage_ordinal(), 3);
                assert_eq!(key.process_kind(), 9);
                assert_eq!(key.carrier_key(), carrier);
                assert_eq!(key.local_ordinal(), 5);
                assert_eq!(key.bytes().len(), 8 + length + 4);
                key
            })
        })
        .collect();
    for left in &keys {
        let rebuilt = CausalEventProposalKey::from_bytes(left.bytes()).unwrap();
        assert_eq!(&rebuilt, left);
        assert_eq!(hash(&rebuilt), hash(left));
        assert_eq!(&left.clone(), left);
        for right in &keys {
            assert_eq!(left.cmp(right), left.bytes().cmp(right.bytes()));
            assert_eq!(left == right, left.bytes() == right.bytes());
        }
    }
}
