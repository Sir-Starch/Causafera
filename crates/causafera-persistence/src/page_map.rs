//! The page tree of RFC-PERSIST-003 kept up to date across page replacements.
//!
//! [`page_tree_root`](crate::page_tree_root) defines the root; this structure
//! must return the same bytes after any history of insertions, replacements and
//! removals. It rehashes only the nodes on changed paths, and each of them once
//! per [`PageMap::root`] call however many pages under it changed.

use crate::page_tree::{PageKey, empty_digest, leaf_digest, node_digest};

type Key = [u8; PageKey::ENCODED_LEN];
type Child = Option<Box<Node>>;

#[derive(Clone, Debug)]
enum Node {
    Leaf {
        key: Key,
        page: [u8; 32],
        cached: Option<[u8; 32]>,
    },
    Branch {
        /// Nibble index at which the children differ.
        depth: usize,
        /// Its first `depth` nibbles are those of every key below this node.
        prefix: Key,
        children: Box<[Child; 16]>,
        cached: Option<[u8; 32]>,
    },
}

fn nibble(key: &Key, depth: usize) -> usize {
    let byte = key[depth / 2];
    usize::from(if depth.is_multiple_of(2) {
        byte >> 4
    } else {
        byte & 0x0f
    })
}

/// The first nibble below `limit` at which the keys differ.
fn divergence(left: &Key, right: &Key, limit: usize) -> Option<usize> {
    (0..limit).find(|depth| nibble(left, *depth) != nibble(right, *depth))
}

fn leaf(key: Key, page: [u8; 32]) -> Box<Node> {
    Box::new(Node::Leaf {
        key,
        page,
        cached: None,
    })
}

/// A branch holding two subtrees whose keys first differ at `depth`.
fn fork(depth: usize, left: (&Key, Box<Node>), right: (&Key, Box<Node>)) -> Box<Node> {
    let mut children: Box<[Child; 16]> = Box::default();
    children[nibble(left.0, depth)] = Some(left.1);
    children[nibble(right.0, depth)] = Some(right.1);
    Box::new(Node::Branch {
        depth,
        prefix: *left.0,
        children,
        cached: None,
    })
}

/// Puts `page` at `key` below `node`, returning the node now in its place and
/// whether the key is new.
fn insert(mut node: Box<Node>, key: Key, page: [u8; 32]) -> (Box<Node>, bool) {
    match node.as_mut() {
        Node::Leaf {
            key: held,
            page: held_page,
            cached,
        } => {
            let held = *held;
            match divergence(&held, &key, PageKey::ENCODED_LEN * 2) {
                Some(depth) => (fork(depth, (&held, node), (&key, leaf(key, page))), true),
                None => {
                    if *held_page != page {
                        *held_page = page;
                        *cached = None;
                    }
                    (node, false)
                }
            }
        }
        Node::Branch {
            depth,
            prefix,
            children,
            cached,
        } => {
            if let Some(split) = divergence(prefix, &key, *depth) {
                let prefix = *prefix;
                return (fork(split, (&prefix, node), (&key, leaf(key, page))), true);
            }
            let slot = &mut children[nibble(&key, *depth)];
            let (child, added) = match slot.take() {
                Some(child) => insert(child, key, page),
                None => (leaf(key, page), true),
            };
            *slot = Some(child);
            *cached = None;
            (node, added)
        }
    }
}

/// Removes `key` below `node`, returning what remains and whether it was held.
fn remove(mut node: Box<Node>, key: &Key) -> (Child, bool) {
    match node.as_mut() {
        Node::Leaf { key: held, .. } => {
            if held == key {
                (None, true)
            } else {
                (Some(node), false)
            }
        }
        Node::Branch {
            depth,
            prefix,
            children,
            cached,
        } => {
            if divergence(prefix, key, *depth).is_some() {
                return (Some(node), false);
            }
            let slot = nibble(key, *depth);
            let Some(child) = children[slot].take() else {
                return (Some(node), false);
            };
            let (child, removed) = remove(child, key);
            children[slot] = child;
            if !removed {
                return (Some(node), false);
            }
            *cached = None;
            // A single child needs no branch: paths stay compressed.
            if children.iter().flatten().count() == 1 {
                return (children.iter_mut().find_map(Option::take), true);
            }
            (Some(node), true)
        }
    }
}

impl Node {
    fn digest(&mut self) -> [u8; 32] {
        match self {
            Self::Leaf { key, page, cached } => {
                *cached.get_or_insert_with(|| leaf_digest(key, page))
            }
            Self::Branch {
                depth,
                children,
                cached,
                ..
            } => {
                if let Some(digest) = *cached {
                    return digest;
                }
                let mut digests = [empty_digest(); 16];
                for (digest, child) in digests.iter_mut().zip(children.iter_mut()) {
                    if let Some(child) = child {
                        *digest = child.digest();
                    }
                }
                let digest = node_digest(*depth, &digests);
                *cached = Some(digest);
                digest
            }
        }
    }
}

/// A set of `(page key, decoded page digest)` pairs with its root cached.
#[derive(Clone, Debug, Default)]
pub struct PageMap {
    root: Child,
    len: usize,
}

impl PageMap {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Adds or replaces one page.
    pub fn insert(&mut self, key: PageKey, page: [u8; 32]) {
        let key = key.encode();
        let (root, added) = match self.root.take() {
            Some(root) => insert(root, key, page),
            None => (leaf(key, page), true),
        };
        self.root = Some(root);
        self.len += usize::from(added);
    }

    /// Removes one page; returns whether it was held.
    pub fn remove(&mut self, key: PageKey) -> bool {
        let Some(root) = self.root.take() else {
            return false;
        };
        let (root, removed) = remove(root, &key.encode());
        self.root = root;
        self.len -= usize::from(removed);
        removed
    }

    /// The page tree root, hashing only what changed since the last call.
    pub fn root(&mut self) -> [u8; 32] {
        self.root
            .as_mut()
            .map_or_else(empty_digest, |root| root.digest())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::page_tree_root;

    /// A small deterministic generator; the test must not depend on a crate.
    struct Sequence(u64);

    impl Sequence {
        fn next(&mut self, bound: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) % bound
        }
    }

    /// Keys drawn from a narrow space, so that replacements, removals of held
    /// keys and branches at every depth all happen.
    fn key(sequence: &mut Sequence) -> PageKey {
        PageKey {
            domain_schema: [1, 2, 0x0100_0000][sequence.next(3) as usize],
            chart: sequence.next(3),
            stable_partition: [0, 1, 16, u64::MAX][sequence.next(4) as usize],
            page_kind: sequence.next(2) as u16,
            page_ordinal: sequence.next(20) as u32,
        }
    }

    #[test]
    fn every_edit_history_gives_the_from_scratch_root() {
        for seed in 0..40 {
            let mut sequence = Sequence(seed);
            let mut map = PageMap::default();
            let mut held = BTreeMap::new();
            for step in 0..600 {
                let key = key(&mut sequence);
                // Removals dominate late on, so the tree also shrinks to nothing.
                if sequence.next(600) < step {
                    let present = held.remove(&key).is_some();
                    assert_eq!(map.remove(key), present, "seed {seed} step {step}");
                } else {
                    let page = [sequence.next(4) as u8; 32];
                    held.insert(key, page);
                    map.insert(key, page);
                }
                assert_eq!(map.len(), held.len());
                // Reading the root only sometimes exercises batched updates.
                if sequence.next(4) == 0 {
                    assert_eq!(map.root(), page_tree_root(&held), "seed {seed} step {step}");
                }
            }
            for key in std::mem::take(&mut held).into_keys() {
                assert!(map.remove(key));
            }
            assert!(map.is_empty());
            assert_eq!(map.root(), page_tree_root(&held));
        }
    }
}
