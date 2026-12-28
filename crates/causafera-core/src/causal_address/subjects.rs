//! Collision-free stable subject identifiers.

use std::collections::{BTreeMap, BTreeSet};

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
