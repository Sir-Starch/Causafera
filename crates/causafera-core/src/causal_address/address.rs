//! The fixed 32-byte event address and the reference that stores it.

use causafera_types::TraceId;

use super::codec::Reader;
use super::{CausalAddressError, LineageId};

/// Identity of one evaluated operation, unique within a lineage.
///
/// The field order is the encoding order. It is *not* the causal order: see
/// [`OrderingTable`](super::OrderingTable).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventAddressV1 {
    pub completed_tick: u64,
    pub stable_producer_id: u32,
    pub operation_schema_id: u32,
    pub stable_subject_id: u64,
    pub operation_ordinal: u32,
    pub substage: u16,
}

impl EventAddressV1 {
    pub const ENCODED_LEN: usize = 32;

    pub fn encode(self) -> [u8; Self::ENCODED_LEN] {
        let mut out = [0; Self::ENCODED_LEN];
        out[..8].copy_from_slice(&self.completed_tick.to_le_bytes());
        out[8..12].copy_from_slice(&self.stable_producer_id.to_le_bytes());
        out[12..16].copy_from_slice(&self.operation_schema_id.to_le_bytes());
        out[16..24].copy_from_slice(&self.stable_subject_id.to_le_bytes());
        out[24..28].copy_from_slice(&self.operation_ordinal.to_le_bytes());
        out[28..30].copy_from_slice(&self.substage.to_le_bytes());
        // Bytes 30..32 are reserved and stay zero.
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, CausalAddressError> {
        let mut reader = Reader::new(bytes);
        let address = Self::read(&mut reader)?;
        reader.finish()?;
        Ok(address)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self, CausalAddressError> {
        let address = Self {
            completed_tick: reader.u64()?,
            stable_producer_id: reader.u32()?,
            operation_schema_id: reader.u32()?,
            stable_subject_id: reader.u64()?,
            operation_ordinal: reader.u32()?,
            substage: reader.u16()?,
        };
        if reader.u16()? != 0 {
            return Err(CausalAddressError::Reserved);
        }
        Ok(address)
    }
}

const TAG_CURRENT: u8 = 1;
const TAG_LEGACY: u8 = 2;
const TAG_FOREIGN: u8 = 3;

/// A reference inside one lineage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LocalRef {
    Current(EventAddressV1),
    /// A V9 trace in the immutable legacy prefix.
    Legacy(TraceId),
}

/// A stored causal reference.
///
/// The resident size of this enum is larger than the 32-byte address; memory
/// budgets must measure it rather than assume the wire size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CausalRef {
    Current(EventAddressV1),
    Legacy(TraceId),
    /// A reference carried across worlds, naming the lineage that owns it.
    Foreign {
        lineage: LineageId,
        target: LocalRef,
    },
}

impl CausalRef {
    /// Qualify a local reference with the lineage it came from.
    pub fn in_lineage(self, lineage: LineageId) -> Result<Self, CausalAddressError> {
        let target = match self {
            Self::Current(address) => LocalRef::Current(address),
            Self::Legacy(trace) => LocalRef::Legacy(trace),
            Self::Foreign { .. } => return Err(CausalAddressError::NestedLineage),
        };
        Ok(Self::Foreign { lineage, target })
    }

    pub fn encode(self) -> Vec<u8> {
        let mut out = Vec::new();
        let local = match self {
            Self::Current(address) => LocalRef::Current(address),
            Self::Legacy(trace) => LocalRef::Legacy(trace),
            Self::Foreign { lineage, target } => {
                out.push(TAG_FOREIGN);
                out.extend_from_slice(&lineage.0);
                target
            }
        };
        match local {
            LocalRef::Current(address) => {
                out.push(TAG_CURRENT);
                out.extend_from_slice(&address.encode());
            }
            LocalRef::Legacy(trace) => {
                out.push(TAG_LEGACY);
                out.extend_from_slice(&trace.raw().to_le_bytes());
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, CausalAddressError> {
        let mut reader = Reader::new(bytes);
        let tag = reader.u8()?;
        let reference = if tag == TAG_FOREIGN {
            let lineage = LineageId(reader.array()?);
            let inner = reader.u8()?;
            Self::read_local(inner, &mut reader)?.in_lineage(lineage)?
        } else {
            Self::read_local(tag, &mut reader)?
        };
        reader.finish()?;
        Ok(reference)
    }

    fn read_local(tag: u8, reader: &mut Reader<'_>) -> Result<Self, CausalAddressError> {
        match tag {
            TAG_CURRENT => Ok(Self::Current(EventAddressV1::read(reader)?)),
            TAG_LEGACY => Ok(Self::Legacy(TraceId::new(reader.u64()?))),
            TAG_FOREIGN => Err(CausalAddressError::NestedLineage),
            other => Err(CausalAddressError::Tag(other)),
        }
    }
}
