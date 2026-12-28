//! Bounded little-endian reading shared by the address encodings.

use super::CausalAddressError;

pub(super) struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub(super) fn take(&mut self, count: usize) -> Result<&'a [u8], CausalAddressError> {
        let (head, tail) = self
            .bytes
            .split_at_checked(count)
            .ok_or(CausalAddressError::Length)?;
        self.bytes = tail;
        Ok(head)
    }

    pub(super) fn array<const N: usize>(&mut self) -> Result<[u8; N], CausalAddressError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(super) fn u8(&mut self) -> Result<u8, CausalAddressError> {
        Ok(self.array::<1>()?[0])
    }

    pub(super) fn u16(&mut self) -> Result<u16, CausalAddressError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub(super) fn u32(&mut self) -> Result<u32, CausalAddressError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub(super) fn u64(&mut self) -> Result<u64, CausalAddressError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub(super) fn remaining(&self) -> usize {
        self.bytes.len()
    }

    pub(super) fn finish(&self) -> Result<(), CausalAddressError> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(CausalAddressError::Length)
        }
    }
}
