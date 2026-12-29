//! Collision-free stable subject identifiers.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, btree_map};
use std::iter::Peekable;
use std::ops::Bound;

use super::CausalAddressError;
use super::codec::Reader;

/// Identifiers for the subjects of one domain namespace.
///
/// A domain supplies canonical key bytes; identifiers are counted, never hashed
/// from them, so two subjects cannot collide and an identifier is never reused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubjectRegistry {
    namespace: u32,
    next: u64,
    by_key: BTreeMap<Vec<u8>, u64>,
}

impl SubjectRegistry {
    /// Number the subjects present at causal bootstrap in canonical key order.
    pub fn bootstrap(
        namespace: u32,
        keys: impl IntoIterator<Item = Vec<u8>>,
    ) -> Result<Self, CausalAddressError> {
        let mut sorted: Vec<Vec<u8>> = keys.into_iter().collect();
        sorted.sort_unstable();
        let mut registry = Self {
            namespace,
            next: 0,
            by_key: BTreeMap::new(),
        };
        for key in sorted {
            registry.allocate(key)?;
        }
        Ok(registry)
    }

    pub fn namespace(&self) -> u32 {
        self.namespace
    }

    pub fn id(&self, key: &[u8]) -> Option<u64> {
        self.by_key.get(key).copied()
    }

    /// Looks up many keys in the time of one walk over the registry when they
    /// mostly arrive in ascending order.
    pub fn walk(&self) -> SubjectWalk<'_> {
        SubjectWalk {
            registry: self,
            ahead: self.by_key.range::<[u8], _>(..).peekable(),
            previous: Vec::new(),
        }
    }

    /// Give a later-created subject the next number.
    pub fn allocate(&mut self, key: Vec<u8>) -> Result<u64, CausalAddressError> {
        if self.by_key.contains_key(&key) {
            return Err(CausalAddressError::DuplicateSubject);
        }
        let id = self.next;
        self.next = id
            .checked_add(1)
            .ok_or(CausalAddressError::SubjectsExhausted)?;
        self.by_key.insert(key, id);
        Ok(id)
    }

    /// Forget a deleted subject's key. Its number stays spent.
    pub fn retire(&mut self, key: &[u8]) -> Option<u64> {
        self.by_key.remove(key)
    }

    pub fn encode(&self) -> Result<Vec<u8>, CausalAddressError> {
        let count = u32::try_from(self.by_key.len()).map_err(|_| CausalAddressError::Length)?;
        let mut entries: Vec<(u64, &[u8])> = self
            .by_key
            .iter()
            .map(|(key, &id)| (id, key.as_slice()))
            .collect();
        entries.sort_unstable();
        let mut out = Vec::new();
        out.extend_from_slice(&self.namespace.to_le_bytes());
        out.extend_from_slice(&self.next.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        for (id, key) in entries {
            let length = u16::try_from(key.len()).map_err(|_| CausalAddressError::Length)?;
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&length.to_le_bytes());
            out.extend_from_slice(key);
        }
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, CausalAddressError> {
        let mut reader = Reader::new(bytes);
        let namespace = reader.u32()?;
        let next = reader.u64()?;
        let count = reader.u32()?;
        let mut by_key = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for _ in 0..count {
            let id = reader.u64()?;
            let length = usize::from(reader.u16()?);
            let key = reader.take(length)?.to_vec();
            let ascending = ids.last().is_none_or(|last| *last < id);
            if !ascending || id >= next {
                return Err(CausalAddressError::NonCanonical);
            }
            ids.insert(id);
            if by_key.insert(key, id).is_some() {
                return Err(CausalAddressError::DuplicateSubject);
            }
        }
        reader.finish()?;
        Ok(Self {
            namespace,
            next,
            by_key,
        })
    }
}

/// Entries a walk steps over before it looks a key up from the top instead.
const WALK_STEPS: usize = 8;

/// A position in a [`SubjectRegistry`], for [`SubjectRegistry::walk`].
pub struct SubjectWalk<'a> {
    registry: &'a SubjectRegistry,
    /// Begins at the first entry not below `previous`.
    ahead: Peekable<btree_map::Range<'a, Vec<u8>, u64>>,
    previous: Vec<u8>,
}

impl SubjectWalk<'_> {
    /// What [`SubjectRegistry::id`] answers for `key`.
    pub fn id(&mut self, key: &[u8]) -> Option<u64> {
        let back = key < self.previous.as_slice();
        self.previous.clear();
        self.previous.extend_from_slice(key);
        if !back {
            for _ in 0..WALK_STEPS {
                let &(held, &id) = self.ahead.peek()?;
                match held.as_slice().cmp(key) {
                    Ordering::Less => self.ahead.next(),
                    Ordering::Equal => return Some(id),
                    Ordering::Greater => return None,
                };
            }
        }
        self.ahead = self
            .registry
            .by_key
            .range::<[u8], _>((Bound::Included(key), Bound::Unbounded))
            .peekable();
        self.ahead
            .peek()
            .filter(|(held, _)| held.as_slice() == key)
            .map(|&(_, &id)| id)
    }
}
