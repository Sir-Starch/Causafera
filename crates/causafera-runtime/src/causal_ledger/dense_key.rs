//! The name of one value a numeric hydrology tick anchors.

use causafera_core::CausalEventProposalKey;

/// The longest carrier key: a conveyance edge.
const MAX_CARRIER: usize = 45;

/// What a [`CausalEventProposalKey`] says, held without the heap: a tick names
/// one for each value it anchors. The field order makes the derived order the
/// byte order of the proposal key a witnessed tick gives the same operation,
/// which is the order handles are issued in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DenseKey {
    substage: u8,
    process_kind: u32,
    carrier_length: u8,
    /// Zero past `carrier_length`, which is compared first.
    carrier: [u8; MAX_CARRIER],
    local_ordinal: u32,
}

impl DenseKey {
    /// `None` if the carrier key is longer than any hydrology carrier.
    pub(crate) fn new(
        substage: u8,
        process_kind: u32,
        carrier_key: &[u8],
        local_ordinal: u32,
    ) -> Option<Self> {
        let mut carrier = [0; MAX_CARRIER];
        carrier
            .get_mut(..carrier_key.len())?
            .copy_from_slice(carrier_key);
        Some(Self {
            substage,
            process_kind,
            carrier_length: u8::try_from(carrier_key.len()).ok()?,
            carrier,
            local_ordinal,
        })
    }

    pub(crate) fn of(key: &CausalEventProposalKey) -> Option<Self> {
        Self::new(
            key.substage_ordinal(),
            key.process_kind(),
            key.carrier_key(),
            key.local_ordinal(),
        )
    }

    /// Whether the two keys differ at most in their local ordinal.
    pub(crate) fn same_operation(&self, other: &Self) -> bool {
        self.substage == other.substage
            && self.process_kind == other.process_kind
            && self.carrier_key() == other.carrier_key()
    }

    pub(crate) fn substage(&self) -> u8 {
        self.substage
    }

    pub(crate) fn process_kind(&self) -> u32 {
        self.process_kind
    }

    pub(crate) fn carrier_key(&self) -> &[u8] {
        &self.carrier[..usize::from(self.carrier_length)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_keys_order_as_the_proposal_keys_they_stand_for() {
        let carriers: [&[u8]; 8] = [
            &[],
            &[0],
            &[0, 0],
            &[0, 1],
            &[1],
            &[255; 23],
            &[0; MAX_CARRIER],
            &[255; MAX_CARRIER],
        ];
        let mut pairs = Vec::new();
        for substage in [1, 200] {
            for process_kind in [1, 256, u32::MAX] {
                for carrier in carriers {
                    for local_ordinal in [0, 1, 256] {
                        let key = CausalEventProposalKey::new(
                            substage,
                            process_kind,
                            carrier,
                            local_ordinal,
                        )
                        .unwrap();
                        let dense = DenseKey::of(&key).unwrap();
                        assert_eq!(dense.carrier_key(), carrier);
                        pairs.push((key, dense));
                    }
                }
            }
        }
        for (left, dense_left) in &pairs {
            for (right, dense_right) in &pairs {
                assert_eq!(dense_left.cmp(dense_right), left.cmp(right));
            }
        }
        assert_eq!(DenseKey::new(1, 1, &[0; MAX_CARRIER + 1], 0), None);
    }
}
