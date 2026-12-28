//! Canonical range expressions standing for many causes of one kind.

use super::CausalAddressError;
use super::codec::Reader;

const RANGE_LEN: usize = 28;

/// A run of consecutive ordinals of one operation in one substage of one tick.
///
/// Subjects are not listed: the operator's canonical iteration determines them,
/// and replay expands the range on demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OrdinalRange {
    pub completed_tick: u64,
    pub stable_producer_id: u32,
    pub operation_schema_id: u32,
    pub substage: u16,
    pub first_ordinal: u32,
    pub count: u32,
}

impl OrdinalRange {
    fn family(&self) -> (u64, u32, u32, u16) {
        (
            self.completed_tick,
            self.stable_producer_id,
            self.operation_schema_id,
            self.substage,
        )
    }

    /// One past the last ordinal.
    fn end(&self) -> u64 {
        u64::from(self.first_ordinal) + u64::from(self.count)
    }
}

/// Sorted, disjoint and maximally merged ranges: one set, one encoding.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CausalSet {
    ranges: Vec<OrdinalRange>,
}

impl CausalSet {
    pub fn new(mut ranges: Vec<OrdinalRange>) -> Result<Self, CausalAddressError> {
        for range in &ranges {
            if range.count == 0 {
                return Err(CausalAddressError::EmptyRange);
            }
            if range.end() > u64::from(u32::MAX) + 1 {
                return Err(CausalAddressError::OrdinalOverflow);
            }
        }
        ranges.sort_unstable();
        let mut merged: Vec<OrdinalRange> = Vec::with_capacity(ranges.len());
        for range in ranges {
            match merged.last_mut() {
                Some(last)
                    if last.family() == range.family()
                        && u64::from(range.first_ordinal) <= last.end() =>
                {
                    let end = last.end().max(range.end());
                    last.count = u32::try_from(end - u64::from(last.first_ordinal))
                        .map_err(|_| CausalAddressError::OrdinalOverflow)?;
                }
                _ => merged.push(range),
            }
        }
        Ok(Self { ranges: merged })
    }

    pub fn ranges(&self) -> &[OrdinalRange] {
        &self.ranges
    }

    /// Number of events the set stands for.
    pub fn len(&self) -> u64 {
        self.ranges.iter().map(|range| u64::from(range.count)).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn contains(&self, wanted: &OrdinalRange) -> bool {
        self.ranges.iter().any(|range| {
            range.family() == wanted.family()
                && range.first_ordinal <= wanted.first_ordinal
                && wanted.end() <= range.end()
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + self.ranges.len() * RANGE_LEN);
        // A `u32` count cannot be exceeded by a set that fits in memory here:
        // it would take more than 100 GiB of ranges.
        out.extend_from_slice(&(self.ranges.len() as u32).to_le_bytes());
        for range in &self.ranges {
            out.extend_from_slice(&range.completed_tick.to_le_bytes());
            out.extend_from_slice(&range.stable_producer_id.to_le_bytes());
            out.extend_from_slice(&range.operation_schema_id.to_le_bytes());
            out.extend_from_slice(&range.substage.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&range.first_ordinal.to_le_bytes());
            out.extend_from_slice(&range.count.to_le_bytes());
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, CausalAddressError> {
        let mut reader = Reader::new(bytes);
        let count = usize::try_from(reader.u32()?).map_err(|_| CausalAddressError::Length)?;
        // Checked against the input before anything is allocated.
        if count.checked_mul(RANGE_LEN) != Some(reader.remaining()) {
            return Err(CausalAddressError::Length);
        }
        let mut ranges = Vec::with_capacity(count);
        for _ in 0..count {
            let completed_tick = reader.u64()?;
            let stable_producer_id = reader.u32()?;
            let operation_schema_id = reader.u32()?;
            let substage = reader.u16()?;
            if reader.u16()? != 0 {
                return Err(CausalAddressError::Reserved);
            }
            ranges.push(OrdinalRange {
                completed_tick,
                stable_producer_id,
                operation_schema_id,
                substage,
                first_ordinal: reader.u32()?,
                count: reader.u32()?,
            });
        }
        reader.finish()?;
        let set = Self::new(ranges.clone())?;
        if set.ranges != ranges {
            return Err(CausalAddressError::NonCanonical);
        }
        Ok(set)
    }
}
