//! A cheap hash for the ledger's ordinal scopes.

use std::hash::{BuildHasherDefault, Hasher};

/// Hashes the few integers of one scope by rotating and multiplying. The map it
/// serves is looked up and cleared and never iterated, and its keys are numbers
/// the engine issues, so neither its order nor collision attacks matter.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ScopeHasher(u64);

pub(super) type ScopeHashing = BuildHasherDefault<ScopeHasher>;

impl ScopeHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for ScopeHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.add(u64::from(byte));
        }
    }

    fn write_u16(&mut self, word: u16) {
        self.add(u64::from(word));
    }

    fn write_u32(&mut self, word: u32) {
        self.add(u64::from(word));
    }

    fn write_u64(&mut self, word: u64) {
        self.add(word);
    }
}
