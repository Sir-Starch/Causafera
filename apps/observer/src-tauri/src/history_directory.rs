//! The directory a session keeps its history in. The history exists so that an
//! explanation can replay it, and lives no longer than the session.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Tells apart the directories of one process.
static NEXT: AtomicU64 = AtomicU64::new(0);

pub struct HistoryDirectory(PathBuf);

impl HistoryDirectory {
    /// A new, empty directory under the system's temporary one.
    pub fn create() -> io::Result<Self> {
        loop {
            let path = std::env::temp_dir().join(format!(
                "causafera-observer-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            // `create_dir` refuses what exists, so only a directory made here
            // is ever removed.
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for HistoryDirectory {
    fn drop(&mut self) {
        // A directory left behind costs disk space and nothing else.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
