//! V10 page keys and the identities built over continuation pages.
//!
//! These definitions precede any page store: they are frozen, with goldens, so
//! that writers and readers are built against one canonical form. Nothing in the
//! V9 path calls them. See `docs/rfc/RFC-PERSIST-003.md`, "Roots".
//!
//! [`page_tree_root`] is the defining, from-scratch computation. An incremental
//! or cached implementation is correct only if it returns the same bytes.

use std::collections::BTreeMap;

const EMPTY_DOMAIN: &[u8] = b"cf/page-tree/empty/v1";
const LEAF_DOMAIN: &[u8] = b"cf/page-tree/leaf/v1";
const NODE_DOMAIN: &[u8] = b"cf/page-tree/node/v1";
const COMMIT_DOMAIN: &[u8] = b"cf/commit/v10";
const EXPERIMENT_DOMAIN: &[u8] = b"cf/experiment/v10";

/// BLAKE3 over length-prefixed fields, the first of which is the domain.
fn framed(fields: &[&[u8]]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    for field in fields {
        // Every field here is a fixed array or a domain string.
        hasher.update(&(field.len() as u32).to_le_bytes());
        hasher.update(field);
    }
    causafera_core::cost_profile::hashed(hasher.count());
    *hasher.finalize().as_bytes()
}

/// Address of one continuation page.
///
/// Encoded big-endian, so that byte order, field order and radix order agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageKey {
    pub domain_schema: u32,
    pub chart: u64,
    pub stable_partition: u64,
    pub page_kind: u16,
    pub page_ordinal: u32,
}

impl PageKey {
    pub const ENCODED_LEN: usize = 26;

    pub fn encode(self) -> [u8; Self::ENCODED_LEN] {
        let mut out = [0; Self::ENCODED_LEN];
        out[..4].copy_from_slice(&self.domain_schema.to_be_bytes());
        out[4..12].copy_from_slice(&self.chart.to_be_bytes());
        out[12..20].copy_from_slice(&self.stable_partition.to_be_bytes());
        out[20..22].copy_from_slice(&self.page_kind.to_be_bytes());
        out[22..].copy_from_slice(&self.page_ordinal.to_be_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; Self::ENCODED_LEN] = bytes.try_into().ok()?;
        Some(Self {
            domain_schema: u32::from_be_bytes(bytes[..4].try_into().ok()?),
            chart: u64::from_be_bytes(bytes[4..12].try_into().ok()?),
            stable_partition: u64::from_be_bytes(bytes[12..20].try_into().ok()?),
            page_kind: u16::from_be_bytes(bytes[20..22].try_into().ok()?),
            page_ordinal: u32::from_be_bytes(bytes[22..].try_into().ok()?),
        })
    }
}

type Leaf = ([u8; PageKey::ENCODED_LEN], [u8; 32]);

pub(crate) fn empty_digest() -> [u8; 32] {
    framed(&[EMPTY_DOMAIN])
}

pub(crate) fn leaf_digest(key: &[u8; PageKey::ENCODED_LEN], page: &[u8; 32]) -> [u8; 32] {
    framed(&[LEAF_DOMAIN, key, page])
}

/// A branch at nibble `depth`; an absent child has the empty digest.
pub(crate) fn node_digest(depth: usize, children: &[[u8; 32]; 16]) -> [u8; 32] {
    framed(&[NODE_DOMAIN, &[depth as u8], children.as_flattened()])
}

fn nibble(key: &[u8; PageKey::ENCODED_LEN], depth: usize) -> u8 {
    let byte = key[depth / 2];
    if depth.is_multiple_of(2) {
        byte >> 4
    } else {
        byte & 0x0f
    }
}

/// `leaves` is non-empty, sorted and has unique keys.
fn subtree(leaves: &[Leaf]) -> [u8; 32] {
    let [(first, digest), rest @ ..] = leaves else {
        return empty_digest();
    };
    let Some((last, _)) = rest.last() else {
        return leaf_digest(first, digest);
    };
    // In a sorted run the first and last keys diverge no later than any pair.
    let mut depth = 0;
    while nibble(first, depth) == nibble(last, depth) {
        depth += 1;
    }
    let mut children = [empty_digest(); 16];
    let mut remaining = leaves;
    while let Some((key, _)) = remaining.first() {
        let slot = nibble(key, depth);
        let end = remaining.partition_point(|(other, _)| nibble(other, depth) == slot);
        let (group, tail) = remaining.split_at(end);
        children[usize::from(slot)] = subtree(group);
        remaining = tail;
    }
    node_digest(depth, &children)
}

/// Root of the radix tree over `(page key, decoded page digest)` pairs.
///
/// Paths with a single branch are compressed; a node records the nibble depth at
/// which it branches, and the leaves commit their whole keys.
pub fn page_tree_root(pages: &BTreeMap<PageKey, [u8; 32]>) -> [u8; 32] {
    let leaves: Vec<Leaf> = pages
        .iter()
        .map(|(key, digest)| (key.encode(), *digest))
        .collect();
    subtree(&leaves)
}

/// Everything one committed V10 tick's identity depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitDescriptorV10 {
    pub predecessor: [u8; 32],
    pub completed_tick: u64,
    pub executor_recipe: [u8; 32],
    pub input_batch: [u8; 32],
    pub continuation_root: [u8; 32],
    pub compact_audit: [u8; 32],
    pub trace_registry: [u8; 32],
}

impl CommitDescriptorV10 {
    pub fn root(&self) -> [u8; 32] {
        framed(&[
            COMMIT_DOMAIN,
            &self.predecessor,
            &self.completed_tick.to_le_bytes(),
            &self.executor_recipe,
            &self.input_batch,
            &self.continuation_root,
            &self.compact_audit,
            &self.trace_registry,
        ])
    }
}

/// The inputs of a run's reported experiment identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExperimentDescriptorV10 {
    pub lineage_genesis: [u8; 32],
    pub executor_recipe: [u8; 32],
    pub physical_root: [u8; 32],
    pub continuation_root: [u8; 32],
    pub commit_root: [u8; 32],
}

impl ExperimentDescriptorV10 {
    pub fn root(&self) -> [u8; 32] {
        framed(&[
            EXPERIMENT_DOMAIN,
            &self.lineage_genesis,
            &self.executor_recipe,
            &self.physical_root,
            &self.continuation_root,
            &self.commit_root,
        ])
    }
}
