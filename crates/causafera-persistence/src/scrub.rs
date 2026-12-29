//! A check of everything a journal's commits can reach, which opening a session
//! does not do.

use std::collections::BTreeSet;

use thiserror::Error;

use crate::journal::{Journal, JournalError};
use crate::page_store::{PageStore, PageStoreError};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrubReport {
    pub commits: u64,
    pub checkpoints: u64,
    /// Objects read and checked; one held by several checkpoints counts once.
    pub pages_verified: u64,
    pub bytes_verified: u64,
    /// Whether the scan reached the head rather than being cancelled.
    pub completed: bool,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ScrubError {
    #[error(transparent)]
    Journal(#[from] JournalError),
    #[error("the checkpoint of tick {tick} is damaged: {source}")]
    Pages { tick: u64, source: PageStoreError },
}

/// Verifies the commit chain from genesis and every page of every checkpoint.
/// `cancel` is asked before each commit.
pub fn scrub(
    journal: &Journal,
    pages: &PageStore,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<ScrubReport, ScrubError> {
    let mut report = ScrubReport {
        completed: true,
        ..ScrubReport::default()
    };
    let mut verified = BTreeSet::new();
    let mut damaged = None;
    journal.scan(&mut |entry, checkpoint| {
        if cancel() {
            report.completed = false;
            return false;
        }
        report.commits += 1;
        if !checkpoint {
            return true;
        }
        report.checkpoints += 1;
        match pages.verify(entry.record.continuation_root, &mut verified) {
            Ok((count, bytes)) => {
                report.pages_verified += count;
                report.bytes_verified += bytes;
                true
            }
            Err(source) => {
                damaged = Some(ScrubError::Pages {
                    tick: entry.record.tick,
                    source,
                });
                false
            }
        }
    })?;
    match damaged {
        Some(error) => Err(error),
        None => Ok(report),
    }
}
