//! The stored form of one continuation page.
//!
//! A page is a schema version and a payload, at most [`MAX_PAGE_PAYLOAD`] bytes.
//! Its identity is [`page_digest`] over those two, so nothing about how the
//! object is stored can move a page-tree root. Every length is checked against
//! the bytes present before anything is allocated.

use thiserror::Error;

use crate::page_tree::PageKey;

const MAGIC: [u8; 4] = *b"CFPG";
const FORMAT_MAJOR: u16 = 1;
const PAGE_DOMAIN: &[u8] = b"cf/page/v1";
/// The payload as it is.
const CODEC_RAW: u8 = 0;
/// The payload as one zstd frame, chosen when that is smaller.
const CODEC_ZSTD: u8 = 1;
/// Cheap to write; page columns repeat enough that higher levels buy little.
const ZSTD_LEVEL: i32 = 1;

/// Magic, format, key, schema version, codec, length, digest.
const HEADER_LEN: usize = 4 + 2 + PageKey::ENCODED_LEN + 2 + 1 + 4 + 32;

/// The largest payload one page may carry. A larger value spans several pages.
pub const MAX_PAGE_PAYLOAD: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub key: PageKey,
    pub schema_version: u16,
    pub payload: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum PageError {
    #[error("not a continuation page")]
    BadMagic,
    #[error("unsupported page format major {found}")]
    UnsupportedFormat { found: u16 },
    #[error("unsupported page codec {found}")]
    UnsupportedCodec { found: u8 },
    #[error("page payload of {length} bytes exceeds the page bound")]
    TooLarge { length: usize },
    #[error("page is truncated")]
    Truncated,
    #[error("page has bytes after its payload")]
    TrailingBytes,
    #[error("page payload does not decompress within the page bound")]
    BadCompression,
    #[error("page payload does not match its digest")]
    DigestMismatch,
    #[error("page is stored under another key")]
    KeyMismatch,
}

/// The identity of a page's content: the value the page tree commits.
pub fn page_digest(schema_version: u16, payload: &[u8]) -> [u8; 32] {
    let (digest, hashed) = page_digest_uncounted(schema_version, payload);
    causafera_core::cost_profile::hashed(hashed);
    digest
}

/// [`page_digest`] and the bytes it hashed, for a thread whose cost counters
/// nobody reads: the caller counts them on its own.
pub fn page_digest_uncounted(schema_version: u16, payload: &[u8]) -> ([u8; 32], u64) {
    let mut hasher = blake3::Hasher::new();
    for field in [PAGE_DOMAIN, &schema_version.to_le_bytes(), payload] {
        // A page payload is bounded, so its length fits.
        hasher.update(&(field.len() as u32).to_le_bytes());
        hasher.update(field);
    }
    (*hasher.finalize().as_bytes(), hasher.count())
}

impl Page {
    pub fn digest(&self) -> [u8; 32] {
        page_digest(self.schema_version, &self.payload)
    }

    pub fn encode(&self) -> Result<Vec<u8>, PageError> {
        let length = self.payload.len();
        if length > MAX_PAGE_PAYLOAD {
            return Err(PageError::TooLarge { length });
        }
        let compressed = zstd::bulk::compress(&self.payload, ZSTD_LEVEL)
            .map_err(|_| PageError::BadCompression)?;
        let (codec, body) = if compressed.len() < length {
            (CODEC_ZSTD, &compressed)
        } else {
            (CODEC_RAW, &self.payload)
        };
        let mut out = Vec::with_capacity(HEADER_LEN + body.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&FORMAT_MAJOR.to_le_bytes());
        out.extend_from_slice(&self.key.encode());
        out.extend_from_slice(&self.schema_version.to_le_bytes());
        out.push(codec);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.digest());
        out.extend_from_slice(body);
        Ok(out)
    }

    /// Reads the object stored under `key`, whose content must have `digest`.
    ///
    /// Both come from the manifest that named the object, so an object that is
    /// well formed but is not the one named is refused too.
    pub fn decode(bytes: &[u8], key: PageKey, digest: [u8; 32]) -> Result<Self, PageError> {
        let mut rest = bytes;
        if take::<4>(&mut rest)? != MAGIC {
            return Err(PageError::BadMagic);
        }
        let format = u16::from_le_bytes(take(&mut rest)?);
        if format != FORMAT_MAJOR {
            return Err(PageError::UnsupportedFormat { found: format });
        }
        let stored_key = take::<{ PageKey::ENCODED_LEN }>(&mut rest)?;
        let schema_version = u16::from_le_bytes(take(&mut rest)?);
        let [codec] = take(&mut rest)?;
        if codec != CODEC_RAW && codec != CODEC_ZSTD {
            return Err(PageError::UnsupportedCodec { found: codec });
        }
        let length = u32::from_le_bytes(take(&mut rest)?) as usize;
        if length > MAX_PAGE_PAYLOAD {
            return Err(PageError::TooLarge { length });
        }
        let stored_digest = take::<32>(&mut rest)?;
        match rest.len().cmp(&length) {
            std::cmp::Ordering::Less => return Err(PageError::Truncated),
            std::cmp::Ordering::Greater => return Err(PageError::TrailingBytes),
            std::cmp::Ordering::Equal => {}
        }
        if stored_key != key.encode() {
            return Err(PageError::KeyMismatch);
        }
        let payload = if codec == CODEC_ZSTD {
            let mut payload = zstd::bulk::decompress(rest, MAX_PAGE_PAYLOAD)
                .map_err(|_| PageError::BadCompression)?;
            payload.shrink_to_fit();
            payload
        } else {
            rest.to_vec()
        };
        // The digest is of what was stored, not of how it was stored.
        if stored_digest != digest || page_digest(schema_version, &payload) != digest {
            return Err(PageError::DigestMismatch);
        }
        Ok(Self {
            key,
            schema_version,
            payload,
        })
    }
}

fn take<const N: usize>(rest: &mut &[u8]) -> Result<[u8; N], PageError> {
    let (head, tail) = rest.split_first_chunk::<N>().ok_or(PageError::Truncated)?;
    *rest = tail;
    Ok(*head)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        Page {
            key: PageKey {
                domain_schema: 3,
                chart: 1,
                stable_partition: 9,
                page_kind: 2,
                page_ordinal: 4,
            },
            schema_version: 1,
            payload: (0..=200).collect(),
        }
    }

    #[test]
    fn a_page_round_trips_and_its_identity_ignores_its_key() {
        let page = page();
        let bytes = page.encode().expect("encodes");
        assert_eq!(
            Page::decode(&bytes, page.key, page.digest()),
            Ok(page.clone())
        );
        let mut moved = page.clone();
        moved.key.page_ordinal += 1;
        assert_eq!(moved.digest(), page.digest());
        let mut revised = page.clone();
        revised.schema_version += 1;
        assert_ne!(revised.digest(), page.digest());
    }

    #[test]
    fn every_truncation_and_every_flipped_byte_is_refused() {
        let page = page();
        let bytes = page.encode().expect("encodes");
        for length in 0..bytes.len() {
            assert!(
                Page::decode(&bytes[..length], page.key, page.digest()).is_err(),
                "truncated to {length}"
            );
        }
        for index in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[index] ^= 1;
            assert!(
                Page::decode(&damaged, page.key, page.digest()).is_err(),
                "byte {index} flipped"
            );
        }
    }

    /// A page whose payload repeats, as the columns of a chunk do.
    fn compressible() -> Page {
        Page {
            payload: (0..64_u32)
                .flat_map(|row| [row.to_le_bytes(); 256])
                .flatten()
                .collect(),
            ..page()
        }
    }

    #[test]
    fn a_compressible_page_is_stored_smaller_and_keeps_its_identity() {
        let page = compressible();
        let bytes = page.encode().expect("encodes");
        assert!(bytes.len() < page.payload.len() / 4, "{}", bytes.len());
        assert_eq!(
            Page::decode(&bytes, page.key, page.digest()),
            Ok(page.clone())
        );
        assert_eq!(
            page.digest(),
            page_digest(page.schema_version, &page.payload)
        );
    }

    #[test]
    fn no_damage_to_a_compressed_page_yields_another_page() {
        let page = compressible();
        let bytes = page.encode().expect("encodes");
        let decode = |bytes: &[u8]| Page::decode(bytes, page.key, page.digest());
        for length in 0..bytes.len() {
            assert!(decode(&bytes[..length]).is_err(), "truncated to {length}");
        }
        for index in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[index] ^= 1;
            // A bit the frame format does not read may change nothing.
            if let Ok(read) = decode(&damaged) {
                assert_eq!(read, page, "byte {index} flipped");
            }
        }
    }

    #[test]
    fn a_frame_that_expands_past_the_page_bound_is_refused() {
        let page = page();
        let raw = page.encode().expect("encodes");
        let bomb = zstd::bulk::compress(&vec![0; MAX_PAGE_PAYLOAD + 1], 1).expect("compresses");
        // The codec byte, the stored length, then the digest and the frame.
        let codec_at = HEADER_LEN - 32 - 4 - 1;
        let mut bytes = raw[..codec_at].to_vec();
        bytes.push(CODEC_ZSTD);
        bytes.extend_from_slice(&(bomb.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&page.digest());
        bytes.extend_from_slice(&bomb);
        assert_eq!(
            Page::decode(&bytes, page.key, page.digest()),
            Err(PageError::BadCompression)
        );
    }

    #[test]
    fn malformed_pages_are_refused_by_name() {
        let page = page();
        let bytes = page.encode().expect("encodes");
        let decode = |bytes: &[u8]| Page::decode(bytes, page.key, page.digest());

        let mut trailing = bytes.clone();
        trailing.push(0);
        assert_eq!(decode(&trailing), Err(PageError::TrailingBytes));

        let mut format = bytes.clone();
        format[4] = 2;
        assert_eq!(
            decode(&format),
            Err(PageError::UnsupportedFormat { found: 2 })
        );

        let codec_at = 4 + 2 + PageKey::ENCODED_LEN + 2;
        let mut codec = bytes.clone();
        codec[codec_at] = 9;
        assert_eq!(
            decode(&codec),
            Err(PageError::UnsupportedCodec { found: 9 })
        );

        // A declared length far past the bytes present allocates nothing.
        let mut enormous = bytes.clone();
        enormous[codec_at + 1..codec_at + 5].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            decode(&enormous),
            Err(PageError::TooLarge {
                length: u32::MAX as usize
            })
        );

        let mut other = page.key;
        other.chart += 1;
        assert_eq!(
            Page::decode(&bytes, other, page.digest()),
            Err(PageError::KeyMismatch)
        );
        assert_eq!(
            Page::decode(&bytes, page.key, [0; 32]),
            Err(PageError::DigestMismatch)
        );

        let oversized = Page {
            payload: vec![0; MAX_PAGE_PAYLOAD + 1],
            ..page.clone()
        };
        assert_eq!(
            oversized.encode(),
            Err(PageError::TooLarge {
                length: MAX_PAGE_PAYLOAD + 1
            })
        );
    }
}
