//! Contract goldens for V10 page keys, the continuation root and commit roots.
//!
//! The preimages are spelled out here rather than produced by the code under
//! test. See `docs/rfc/RFC-PERSIST-003.md`, "Roots".

use std::collections::BTreeMap;

use causafera_persistence::{
    CommitDescriptorV10, ExperimentDescriptorV10, PageKey, page_tree_root,
};

/// Every field is preceded by its length as a little-endian `u32`.
fn framed(fields: &[&[u8]]) -> [u8; 32] {
    let mut bytes = Vec::new();
    for field in fields {
        bytes.extend_from_slice(&u32::try_from(field.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(field);
    }
    *blake3::hash(&bytes).as_bytes()
}

fn hex(digest: [u8; 32]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

const fn key(domain_schema: u32, stable_partition: u64, page_ordinal: u32) -> PageKey {
    PageKey {
        domain_schema,
        chart: 1,
        stable_partition,
        page_kind: 2,
        page_ordinal,
    }
}

fn pages(entries: &[(PageKey, u8)]) -> BTreeMap<PageKey, [u8; 32]> {
    entries
        .iter()
        .map(|&(key, fill)| (key, [fill; 32]))
        .collect()
}

fn leaf(key: PageKey, fill: u8) -> [u8; 32] {
    framed(&[b"cf/page-tree/leaf/v1", &key.encode(), &[fill; 32]])
}

fn empty() -> [u8; 32] {
    framed(&[b"cf/page-tree/empty/v1"])
}

fn node(depth: u8, children: &[(usize, [u8; 32])]) -> [u8; 32] {
    let mut slots = [empty(); 16];
    for &(nibble, digest) in children {
        slots[nibble] = digest;
    }
    framed(&[b"cf/page-tree/node/v1", &[depth], &slots.concat()])
}

#[test]
fn page_keys_encode_big_endian_so_byte_order_is_key_order() {
    let sample = PageKey {
        domain_schema: 0x0102_0304,
        chart: 0x1112_1314_1516_1718,
        stable_partition: 0x2122_2324_2526_2728,
        page_kind: 0x3132,
        page_ordinal: 0x4142_4344,
    };
    assert_eq!(
        sample.encode(),
        [
            0x01, 0x02, 0x03, 0x04, // domain schema
            0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, // chart
            0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, // partition
            0x31, 0x32, // kind
            0x41, 0x42, 0x43, 0x44, // ordinal
        ]
    );
    assert_eq!(PageKey::decode(&sample.encode()), Some(sample));
    assert_eq!(PageKey::decode(&sample.encode()[1..]), None);

    let low = key(1, 0x00ff, 0);
    let high = key(1, 0x0100, 0);
    assert!(low < high && low.encode() < high.encode());
}

#[test]
fn small_trees_have_the_documented_preimages() {
    assert_eq!(page_tree_root(&BTreeMap::new()), empty());

    let first = key(1, 5, 0);
    assert_eq!(page_tree_root(&pages(&[(first, 7)])), leaf(first, 7));

    // These differ only in the last of the 52 nibbles.
    let second = key(1, 5, 1);
    assert_eq!(
        page_tree_root(&pages(&[(first, 7), (second, 8)])),
        node(51, &[(0, leaf(first, 7)), (1, leaf(second, 8))])
    );

    // A third page that leaves them in the partition's last nibble branches
    // above them.
    let third = key(1, 6, 0);
    let pair = node(51, &[(0, leaf(first, 7)), (1, leaf(second, 8))]);
    assert_eq!(
        page_tree_root(&pages(&[(first, 7), (second, 8), (third, 9)])),
        node(39, &[(5, pair), (6, leaf(third, 9))])
    );
}

#[test]
fn the_root_is_a_function_of_the_page_set_alone() {
    let entries = [
        (key(1, 0, 0), 1),
        (key(1, 0, 1), 2),
        (key(1, 900, 0), 3),
        (key(2, 0, 0), 4),
        (key(u32::MAX, u64::MAX, u32::MAX), 5),
    ];
    let complete = page_tree_root(&pages(&entries));
    let mut reversed = BTreeMap::new();
    for &(key, fill) in entries.iter().rev() {
        reversed.insert(key, [fill; 32]);
    }
    assert_eq!(page_tree_root(&reversed), complete);

    // Insertion then deletion returns to the earlier root; every page matters.
    for &(removed, fill) in &entries {
        let mut without = pages(&entries);
        without.remove(&removed);
        assert_ne!(page_tree_root(&without), complete);
        without.insert(removed, [fill; 32]);
        assert_eq!(page_tree_root(&without), complete);
        without.insert(removed, [fill + 100; 32]);
        assert_ne!(page_tree_root(&without), complete);
    }
    assert_eq!(
        hex(complete),
        "62194abae6d6a9b9501d355dd50e425432eaf1baeff2460692a51ef1cd467426"
    );
}

#[test]
fn commit_and_experiment_roots_have_the_documented_preimages() {
    let commit = CommitDescriptorV10 {
        predecessor: [1; 32],
        completed_tick: 0x0102_0304_0506_0708,
        executor_recipe: [2; 32],
        input_batch: [3; 32],
        continuation_root: [4; 32],
        compact_audit: [5; 32],
        trace_registry: [6; 32],
    };
    let expected = framed(&[
        b"cf/commit/v10",
        &[1; 32],
        &[8, 7, 6, 5, 4, 3, 2, 1],
        &[2; 32],
        &[3; 32],
        &[4; 32],
        &[5; 32],
        &[6; 32],
    ]);
    assert_eq!(commit.root(), expected);

    let experiment = ExperimentDescriptorV10 {
        lineage_genesis: [7; 32],
        executor_recipe: [2; 32],
        physical_root: [8; 32],
        continuation_root: [4; 32],
        commit_root: expected,
    };
    assert_eq!(
        experiment.root(),
        framed(&[
            b"cf/experiment/v10",
            &[7; 32],
            &[2; 32],
            &[8; 32],
            &[4; 32],
            &expected,
        ])
    );
}
