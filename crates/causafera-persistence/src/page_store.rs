//! Continuation pages on disk: immutable objects and the manifests that name
//! them.
//!
//! An object is one encoded [`Page`], named by its key and content digest, so a
//! page that did not change between two manifests is stored once. A manifest
//! lists `(key, digest)` pairs and is named by the page-tree root over them. Both
//! are written whole, synced and renamed into place, objects first, so a
//! manifest that can be read names only objects that were durable before it.
//! Which manifest is current is not recorded here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::failpoint;
use crate::page_codec::{MAX_PAGE_PAYLOAD, Page, PageError};
use crate::page_tree::{PageKey, page_tree_root};

const MANIFEST_MAGIC: [u8; 4] = *b"CFPM";
const MANIFEST_MAJOR: u16 = 1;
const ENTRY_LEN: usize = PageKey::ENCODED_LEN + 32;
const HEADER_LEN: usize = 4 + 2 + 4;
/// Bounds what one manifest read allocates. A flat list this long covers well
/// over the pages of the worlds the plan targets; a tree of manifests replaces
/// it if that stops being true.
const MAX_MANIFEST_ENTRIES: usize = 1 << 20;
/// Header, key, digest and lengths around a payload, generously.
const MAX_OBJECT_LEN: u64 = (MAX_PAGE_PAYLOAD + 256) as u64;

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum PageStoreError {
    #[error("page store I/O failed: {message}")]
    Io {
        kind: std::io::ErrorKind,
        message: String,
    },
    #[error(transparent)]
    Page(#[from] PageError),
    #[error("two pages have the same key")]
    DuplicateKey,
    #[error("the manifest is missing")]
    MissingManifest,
    #[error("a page named by the manifest is missing")]
    MissingPage,
    #[error("an object is larger than any page")]
    OversizedObject,
    #[error("the manifest is malformed or does not match its root")]
    BadManifest,
    #[error("unsupported manifest major {found}")]
    UnsupportedManifest { found: u16 },
}

impl From<std::io::Error> for PageStoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Io {
            kind: error.kind(),
            message: error.to_string(),
        }
    }
}

/// What one [`PageStore::write`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageWrite {
    /// The page-tree root, which names the manifest.
    pub root: [u8; 32],
    pub written_pages: usize,
    pub reused_pages: usize,
    pub written_bytes: u64,
}

/// A clone reads and writes the same directories.
#[derive(Clone, Debug)]
pub struct PageStore {
    pages: PathBuf,
    manifests: PathBuf,
    staging: PathBuf,
}

const OBJECT_STAGES: [&str; 4] = [
    "object.created",
    "object.written",
    "object.synced",
    "object.renamed",
];
const MANIFEST_STAGES: [&str; 4] = [
    "manifest.created",
    "manifest.written",
    "manifest.synced",
    "manifest.renamed",
];

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn object_name(key: PageKey, digest: &[u8; 32]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cf/page-object/v1");
    hasher.update(&key.encode());
    hasher.update(digest);
    causafera_core::cost_profile::hashed(hasher.count());
    hex(hasher.finalize().as_bytes())
}

fn sync_directory(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
}

/// Reads a file no longer than `limit`.
fn read_bounded(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, PageStoreError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(PageStoreError::OversizedObject);
    }
    Ok(Some(bytes))
}

/// A page set being written. Nothing names it until [`PageWriter::finish`].
pub struct PageWriter<'a> {
    store: &'a PageStore,
    digests: BTreeMap<PageKey, [u8; 32]>,
    written_pages: usize,
    reused_pages: usize,
    written_bytes: u64,
}

impl PageWriter<'_> {
    /// Adds one page of the set and makes its object, unless it is held.
    pub fn put(&mut self, page: &Page) -> Result<(), PageStoreError> {
        let digest = page.digest();
        if self.digests.insert(page.key, digest).is_some() {
            return Err(PageStoreError::DuplicateKey);
        }
        if self.digests.len() > MAX_MANIFEST_ENTRIES {
            return Err(PageStoreError::BadManifest);
        }
        let name = object_name(page.key, &digest);
        let target = self.store.pages.join(&name);
        let encoded = page.encode()?;
        // A held object is trusted only if it is the bytes we would write.
        if read_bounded(&target, MAX_OBJECT_LEN)?.as_deref() == Some(&encoded) {
            self.reused_pages += 1;
            return Ok(());
        }
        self.store
            .publish(&OBJECT_STAGES, &target, &name, &encoded)?;
        self.written_pages += 1;
        self.written_bytes += encoded.len() as u64;
        Ok(())
    }

    /// Writes the manifest of the pages put, which makes the set durable.
    pub fn finish(self) -> Result<PageWrite, PageStoreError> {
        let Self {
            store,
            digests,
            written_pages,
            reused_pages,
            written_bytes,
        } = self;
        let mut outcome = PageWrite {
            root: page_tree_root(&digests),
            written_pages,
            reused_pages,
            written_bytes,
        };
        sync_directory(&store.pages)?;
        failpoint::reach("objects.directory-synced")?;

        let mut manifest = Vec::with_capacity(HEADER_LEN + digests.len() * ENTRY_LEN);
        manifest.extend_from_slice(&MANIFEST_MAGIC);
        manifest.extend_from_slice(&MANIFEST_MAJOR.to_le_bytes());
        manifest.extend_from_slice(&(digests.len() as u32).to_le_bytes());
        for (key, digest) in &digests {
            manifest.extend_from_slice(&key.encode());
            manifest.extend_from_slice(digest);
        }
        let name = hex(&outcome.root);
        let target = store.manifests.join(&name);
        store.publish(&MANIFEST_STAGES, &target, &name, &manifest)?;
        sync_directory(&store.manifests)?;
        failpoint::reach("manifests.directory-synced")?;
        outcome.written_bytes += manifest.len() as u64;
        Ok(outcome)
    }
}

impl PageStore {
    /// Opens the store under `root`, creating its directories.
    pub fn open(root: &Path) -> Result<Self, PageStoreError> {
        let store = Self {
            pages: root.join("pages"),
            manifests: root.join("manifests"),
            staging: root.join("staging"),
        };
        for directory in [&store.pages, &store.manifests, &store.staging] {
            fs::create_dir_all(directory)?;
        }
        sync_directory(root)?;
        Ok(store)
    }

    /// Writes `bytes` to `target` so that it is either absent or complete.
    fn publish(
        &self,
        stages: &[&str; 4],
        target: &Path,
        name: &str,
        bytes: &[u8],
    ) -> Result<(), PageStoreError> {
        let [created, written, synced, renamed] = stages;
        let staged = self.staging.join(name);
        let mut file = File::create(&staged)?;
        failpoint::reach(created)?;
        file.write_all(bytes)?;
        failpoint::reach(written)?;
        file.sync_all()?;
        failpoint::reach(synced)?;
        fs::rename(&staged, target)?;
        failpoint::reach(renamed)?;
        Ok(())
    }

    /// Makes the set of pages durable. Objects already held are not rewritten.
    pub fn write(&self, pages: &[Page]) -> Result<PageWrite, PageStoreError> {
        let mut writer = self.writer();
        for page in pages {
            writer.put(page)?;
        }
        writer.finish()
    }

    /// Takes a set of pages one at a time, so that the caller need not hold it.
    pub fn writer(&self) -> PageWriter<'_> {
        PageWriter {
            store: self,
            digests: BTreeMap::new(),
            written_pages: 0,
            reused_pages: 0,
            written_bytes: 0,
        }
    }

    /// The `(key, digest)` pairs of the manifest named `root`.
    fn manifest(&self, root: [u8; 32]) -> Result<BTreeMap<PageKey, [u8; 32]>, PageStoreError> {
        let limit = (HEADER_LEN + MAX_MANIFEST_ENTRIES * ENTRY_LEN) as u64;
        let bytes = read_bounded(&self.manifests.join(hex(&root)), limit)?
            .ok_or(PageStoreError::MissingManifest)?;
        let (header, body) = bytes
            .split_first_chunk::<HEADER_LEN>()
            .ok_or(PageStoreError::BadManifest)?;
        if header[..4] != MANIFEST_MAGIC {
            return Err(PageStoreError::BadManifest);
        }
        let major = u16::from_le_bytes([header[4], header[5]]);
        if major != MANIFEST_MAJOR {
            return Err(PageStoreError::UnsupportedManifest { found: major });
        }
        let count = u32::from_le_bytes([header[6], header[7], header[8], header[9]]) as usize;
        if count > MAX_MANIFEST_ENTRIES || body.len() != count * ENTRY_LEN {
            return Err(PageStoreError::BadManifest);
        }
        let mut digests = BTreeMap::new();
        for entry in body.chunks_exact(ENTRY_LEN) {
            let (key, digest) = entry.split_at(PageKey::ENCODED_LEN);
            let key = PageKey::decode(key).ok_or(PageStoreError::BadManifest)?;
            let digest = <[u8; 32]>::try_from(digest).map_err(|_| PageStoreError::BadManifest)?;
            // Strictly ascending keys: one form per set of pages.
            if digests
                .last_key_value()
                .is_some_and(|(last, _)| *last >= key)
            {
                return Err(PageStoreError::BadManifest);
            }
            digests.insert(key, digest);
        }
        if page_tree_root(&digests) != root {
            return Err(PageStoreError::BadManifest);
        }
        Ok(digests)
    }

    /// Reads and checks every page of the manifest named `root`, in key order.
    pub fn read(&self, root: [u8; 32]) -> Result<Vec<Page>, PageStoreError> {
        self.manifest(root)?
            .into_iter()
            .map(|(key, digest)| {
                let path = self.pages.join(object_name(key, &digest));
                let bytes =
                    read_bounded(&path, MAX_OBJECT_LEN)?.ok_or(PageStoreError::MissingPage)?;
                Ok(Page::decode(&bytes, key, digest)?)
            })
            .collect()
    }

    /// Reads and checks every page of the manifest named `root` that is not in
    /// `verified`, adding it there. Returns how many pages and bytes that was.
    pub fn verify(
        &self,
        root: [u8; 32],
        verified: &mut BTreeSet<String>,
    ) -> Result<(u64, u64), PageStoreError> {
        let (mut pages, mut total) = (0, 0);
        for (key, digest) in self.manifest(root)? {
            let name = object_name(key, &digest);
            if verified.contains(&name) {
                continue;
            }
            let bytes = read_bounded(&self.pages.join(&name), MAX_OBJECT_LEN)?
                .ok_or(PageStoreError::MissingPage)?;
            Page::decode(&bytes, key, digest)?;
            pages += 1;
            total += bytes.len() as u64;
            verified.insert(name);
        }
        Ok((pages, total))
    }

    /// Every object name the manifests in `roots` reach.
    pub fn reachable(
        &self,
        roots: impl IntoIterator<Item = [u8; 32]>,
    ) -> Result<BTreeSet<String>, PageStoreError> {
        let mut names = BTreeSet::new();
        for root in roots {
            names.extend(
                self.manifest(root)?
                    .into_iter()
                    .map(|(key, digest)| object_name(key, &digest)),
            );
        }
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Directory(PathBuf);

    impl Directory {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "causafera-page-store-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("creates");
            Self(path)
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn page(ordinal: u32, fill: u8) -> Page {
        Page {
            key: PageKey {
                domain_schema: 1,
                chart: 0,
                stable_partition: 0,
                page_kind: 0,
                page_ordinal: ordinal,
            },
            schema_version: 1,
            payload: vec![fill; 100],
        }
    }

    #[test]
    fn what_was_written_reads_back_and_unchanged_pages_are_stored_once() {
        let directory = Directory::new("roundtrip");
        let store = PageStore::open(&directory.0).expect("opens");
        let first = vec![page(0, 1), page(1, 2), page(2, 3)];
        let written = store.write(&first).expect("writes");
        assert_eq!((written.written_pages, written.reused_pages), (3, 0));
        assert_eq!(store.read(written.root).expect("reads"), first);

        let second = vec![page(0, 1), page(1, 9), page(2, 3)];
        let next = store.write(&second).expect("writes");
        assert_eq!((next.written_pages, next.reused_pages), (1, 2));
        assert_ne!(next.root, written.root);
        assert_eq!(store.read(next.root).expect("reads"), second);
        // The earlier manifest still names a complete set.
        assert_eq!(store.read(written.root).expect("reads"), first);
        assert_eq!(
            store
                .reachable([written.root, next.root])
                .expect("reaches")
                .len(),
            4
        );
    }

    #[test]
    fn the_root_is_that_of_the_pages_in_any_order() {
        let directory = Directory::new("order");
        let store = PageStore::open(&directory.0).expect("opens");
        let forward = store.write(&[page(0, 1), page(1, 2)]).expect("writes");
        let backward = store.write(&[page(1, 2), page(0, 1)]).expect("writes");
        assert_eq!(forward.root, backward.root);
        assert!(matches!(
            store.write(&[page(0, 1), page(0, 2)]),
            Err(PageStoreError::DuplicateKey)
        ));
    }

    #[test]
    fn damage_and_loss_are_reported_and_a_damaged_object_is_rewritten() {
        let directory = Directory::new("damage");
        let store = PageStore::open(&directory.0).expect("opens");
        let pages = vec![page(0, 1), page(1, 2)];
        let root = store.write(&pages).expect("writes").root;
        let object = store
            .pages
            .join(object_name(pages[0].key, &pages[0].digest()));
        let intact = fs::read(&object).expect("reads");

        let mut damaged = intact.clone();
        *damaged.last_mut().expect("bytes") ^= 1;
        fs::write(&object, &damaged).expect("damages");
        // The last byte belongs to the compressed frame, which may notice
        // first.
        assert!(matches!(
            store.read(root),
            Err(PageStoreError::Page(
                PageError::DigestMismatch | PageError::BadCompression
            ))
        ));
        let repaired = store.write(&pages).expect("writes");
        assert_eq!((repaired.written_pages, repaired.reused_pages), (1, 1));
        assert_eq!(store.read(root).expect("reads"), pages);

        fs::remove_file(&object).expect("removes");
        assert!(matches!(store.read(root), Err(PageStoreError::MissingPage)));
        assert!(matches!(
            store.read([0; 32]),
            Err(PageStoreError::MissingManifest)
        ));
        fs::write(&object, vec![0; MAX_OBJECT_LEN as usize + 1]).expect("grows");
        assert!(matches!(
            store.read(root),
            Err(PageStoreError::OversizedObject)
        ));
    }

    #[test]
    fn every_flipped_byte_of_a_manifest_is_refused() {
        let directory = Directory::new("manifest");
        let store = PageStore::open(&directory.0).expect("opens");
        let root = store.write(&[page(0, 1), page(1, 2)]).expect("writes").root;
        let path = store.manifests.join(hex(&root));
        let intact = fs::read(&path).expect("reads");
        for index in 0..intact.len() {
            let mut damaged = intact.clone();
            damaged[index] ^= 1;
            fs::write(&path, &damaged).expect("damages");
            assert!(store.read(root).is_err(), "byte {index}");
        }
        for length in 0..intact.len() {
            fs::write(&path, &intact[..length]).expect("truncates");
            assert!(store.read(root).is_err(), "length {length}");
        }
        // A well formed manifest that lists less than the root commits to.
        let mut shorter = intact[..intact.len() - ENTRY_LEN].to_vec();
        shorter[6..10].copy_from_slice(&1_u32.to_le_bytes());
        fs::write(&path, &shorter).expect("drops an entry");
        assert!(matches!(store.read(root), Err(PageStoreError::BadManifest)));
    }
}
