//! Carries a V9 bundle on as a V10 history.
//!
//! The bundle is copied and only the copy is opened, so the source is never
//! written. The V10 history begins at the bundle's last tick. What its state
//! names keeps its V9 number inside an address of its own producer, and stays
//! answerable by the bundle alone.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{DurableSession, Runtime, RuntimeError};

/// The file that records where an upgraded history came from.
const PROOF_FILE: &str = "upgrade-v10.proof";
const PROOF_MAGIC: &[u8] = b"cf/upgrade-v10/1";
const PROOF_LEN: usize = PROOF_MAGIC.len() + 32 + 8 + 8 + 32 + 32;
/// The private copy of the source, removed before the upgrade ends.
const STAGING: &str = "upgrade-staging";

/// What an upgraded V10 history was made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpgradeProof {
    /// Over every file of the source bundle, by relative path and content.
    pub source_digest: [u8; 32],
    /// The last tick of the source and the first of the V10 history.
    pub fork_tick: u64,
    /// Events of the source the carried state names.
    pub legacy_references: u64,
    /// The commit the V10 history begins at.
    pub first_commit_root: [u8; 32],
}

impl UpgradeProof {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = PROOF_MAGIC.to_vec();
        bytes.extend_from_slice(&self.source_digest);
        bytes.extend_from_slice(&self.fork_tick.to_le_bytes());
        bytes.extend_from_slice(&self.legacy_references.to_le_bytes());
        bytes.extend_from_slice(&self.first_commit_root);
        causafera_core::cost_profile::hashed(bytes.len() as u64);
        let digest = blake3::hash(&bytes);
        bytes.extend_from_slice(digest.as_bytes());
        bytes
    }

    /// The proof in a history's `directory`, `None` if it was not upgraded. A
    /// damaged proof is an error.
    pub fn read(directory: &Path) -> Result<Option<Self>, RuntimeError> {
        let bytes = match fs::read(directory.join(PROOF_FILE)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failed("read the proof", &error)),
        };
        let damaged = || RuntimeError::Upgrade("the proof is damaged".to_owned());
        if bytes.len() != PROOF_LEN || !bytes.starts_with(PROOF_MAGIC) {
            return Err(damaged());
        }
        let (body, digest) = bytes.split_at(PROOF_LEN - 32);
        causafera_core::cost_profile::hashed(body.len() as u64);
        if blake3::hash(body).as_bytes() != digest {
            return Err(damaged());
        }
        let mut fields = &body[PROOF_MAGIC.len()..];
        let mut take = |length: usize| {
            let (taken, rest) = fields.split_at(length);
            fields = rest;
            taken
        };
        let root = |bytes: &[u8]| <[u8; 32]>::try_from(bytes).map_err(|_| damaged());
        let number = |bytes: &[u8]| {
            <[u8; 8]>::try_from(bytes)
                .map(u64::from_le_bytes)
                .map_err(|_| damaged())
        };
        Ok(Some(Self {
            source_digest: root(take(32))?,
            fork_tick: number(take(8))?,
            legacy_references: number(take(8))?,
            first_commit_root: root(take(32))?,
        }))
    }
}

/// Makes a V10 history in `destination`, which must be empty, that goes on from
/// the last tick of the V9 bundle in `source`.
///
/// The bundle must open without losing anything and must not be written while
/// this runs: the upgrade fails if any of its files changes.
pub fn upgrade_bundle_to_v10(
    source: &Path,
    destination: &Path,
    checkpoint_interval: u64,
) -> Result<UpgradeProof, RuntimeError> {
    upgrade(source, destination, checkpoint_interval, &mut || {})
}

/// As [`upgrade_bundle_to_v10`]; `copied` runs once the source has been copied
/// and before it is compared again, where a test can write to it.
pub(crate) fn upgrade(
    source: &Path,
    destination: &Path,
    checkpoint_interval: u64,
    copied: &mut dyn FnMut(),
) -> Result<UpgradeProof, RuntimeError> {
    let refused = |reason: &str| Err(RuntimeError::Upgrade(reason.to_owned()));
    if !source.is_dir() {
        return refused("the source is not a bundle directory");
    }
    fs::create_dir_all(destination).map_err(|error| failed("create the destination", &error))?;
    let mut held = fs::read_dir(destination).map_err(|error| failed("list", &error))?;
    if held.next().is_some() {
        return refused("the destination is not empty");
    }
    let canonical =
        |path: &Path| fs::canonicalize(path).map_err(|error| failed("resolve a directory", &error));
    let (from, to) = (canonical(source)?, canonical(destination)?);
    if from.starts_with(&to) || to.starts_with(&from) {
        return refused("one directory is inside the other");
    }

    let staging = destination.join(STAGING);
    let outcome = carry_over(source, &staging, destination, checkpoint_interval, copied);
    // The copy is this function's own, whatever happened to it.
    let removed = fs::remove_dir_all(&staging);
    let proof = outcome?;
    removed.map_err(|error| failed("remove the copy", &error))?;
    // The history must open as any other before it is called upgraded.
    drop(DurableSession::open(destination)?);
    Ok(proof)
}

fn carry_over(
    source: &Path,
    staging: &Path,
    destination: &Path,
    checkpoint_interval: u64,
    source_copied: &mut dyn FnMut(),
) -> Result<UpgradeProof, RuntimeError> {
    let refused = |reason: &str| Err(RuntimeError::Upgrade(reason.to_owned()));
    let copied = copy_tree(source, staging)?;
    source_copied();
    let (runtime, recovery) = Runtime::open_bundle(staging)?;
    if recovery.lost.is_some() {
        return refused("the bundle lost ticks; resume it for at least one tick first");
    }
    let fork_tick = runtime.current_time().raw();
    if fork_tick == 0 {
        return refused("the bundle has no tick to go on from");
    }
    let (pages, legacy_references) = {
        let state = runtime.lock_state()?;
        let table = state
            .traces
            .legacy_table(state.named_references(), state.latest_mana_trace)?;
        (state.pages_over(&table)?, table.len() as u64)
    };
    // Reading the copy must not have been racing a writer of the source.
    if tree_digests(source)? != copied {
        return refused("the source changed during the upgrade");
    }
    let first_commit_root =
        DurableSession::start_from(destination, &runtime, &pages, checkpoint_interval)?;
    let proof = UpgradeProof {
        source_digest: combined(&copied),
        fork_tick,
        legacy_references,
        first_commit_root,
    };
    fs::write(destination.join(PROOF_FILE), proof.encode())
        .map_err(|error| failed("write the proof", &error))?;
    Ok(proof)
}

fn failed(what: &str, error: &std::io::Error) -> RuntimeError {
    RuntimeError::Upgrade(format!("could not {what}: {error}"))
}

type Digests = BTreeMap<PathBuf, [u8; 32]>;

/// The files below `root`, relative to it.
fn files(root: &Path) -> Result<Vec<PathBuf>, RuntimeError> {
    let mut found = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let entries = fs::read_dir(root.join(&relative))
            .map_err(|error| failed("list the source", &error))?;
        for entry in entries {
            let entry = entry.map_err(|error| failed("list the source", &error))?;
            let name = relative.join(entry.file_name());
            let kind = entry
                .file_type()
                .map_err(|error| failed("read the source", &error))?;
            if kind.is_dir() {
                pending.push(name);
            } else if kind.is_file() {
                found.push(name);
            } else {
                return Err(RuntimeError::Upgrade(
                    "the source holds something that is neither a file nor a directory".to_owned(),
                ));
            }
        }
    }
    Ok(found)
}

fn digest_of(path: &Path) -> Result<[u8; 32], RuntimeError> {
    let mut file = fs::File::open(path).map_err(|error| failed("read the source", &error))?;
    let mut hasher = blake3::Hasher::new();
    let read =
        std::io::copy(&mut file, &mut hasher).map_err(|error| failed("read the source", &error))?;
    causafera_core::cost_profile::hashed(read);
    Ok(*hasher.finalize().as_bytes())
}

fn tree_digests(root: &Path) -> Result<Digests, RuntimeError> {
    files(root)?
        .into_iter()
        .map(|name| {
            let digest = digest_of(&root.join(&name))?;
            Ok((name, digest))
        })
        .collect()
}

/// Copies `source` into `copy` and says what was copied.
fn copy_tree(source: &Path, copy: &Path) -> Result<Digests, RuntimeError> {
    let mut digests = Digests::new();
    for name in files(source)? {
        let target = copy.join(&name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| failed("copy the source", &error))?;
        }
        fs::copy(source.join(&name), &target).map_err(|error| failed("copy the source", &error))?;
        digests.insert(name, digest_of(&target)?);
    }
    Ok(digests)
}

fn combined(digests: &Digests) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let mut input = 0;
    for (name, digest) in digests {
        let name = name.as_os_str().as_encoded_bytes();
        hasher.update(&(name.len() as u64).to_le_bytes());
        hasher.update(name);
        hasher.update(digest);
        input += 8 + name.len() + digest.len();
    }
    causafera_core::cost_profile::hashed(input as u64);
    *hasher.finalize().as_bytes()
}
