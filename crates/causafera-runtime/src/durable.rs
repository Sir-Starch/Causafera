//! A V10 session whose every committed tick is durable before it is reported.
//!
//! The directory holds the commit journal and the page store. A tick is
//! committed when its journal row is, and a checkpoint's page set is made
//! durable before that row. Opening restores the newest checkpoint and replays
//! the ticks after it, comparing each continuation root with the journal's.

use std::path::Path;

use causafera_persistence::{
    Journal, JournalEntry, JournalIdentity, JournalTick, Page, PageStore, PageStoreError,
    ScrubError, ScrubReport, failpoint, page_tree_root,
};

use crate::{AuditTap, Runtime, RuntimeConfig, RuntimeError, TickCommitSummary, TickWitnesses};

/// Ticks between checkpoints unless the creator chooses otherwise.
pub const DEFAULT_CHECKPOINT_INTERVAL: u64 = 64;

/// No session accepts external input yet, so every tick commits this batch.
const EMPTY_INPUT_BATCH: &[u8] = b"cf/input-batch/v10/empty";
/// A durable session builds no witnesses, so every tick commits this digest.
const NO_AUDIT: &[u8] = b"cf/compact-audit/v10/none";

/// What opening a directory had to read and recompute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenReport {
    pub checkpoint_tick: u64,
    pub replayed_ticks: u64,
    pub pages_read: u64,
    /// Page payload bytes.
    pub bytes_read: u64,
}

pub struct DurableSession {
    runtime: Runtime,
    journal: Journal,
    pages: PageStore,
    opened: Option<OpenReport>,
    /// Set when memory is ahead of the journal.
    lost: bool,
}

impl DurableSession {
    /// A new world in a directory that holds no journal.
    pub fn create(
        directory: &Path,
        config: RuntimeConfig,
        checkpoint_interval: u64,
    ) -> Result<Self, RuntimeError> {
        if checkpoint_interval == 0 {
            return Err(RuntimeError::IncompatibleJournal(
                "the checkpoint interval is zero",
            ));
        }
        let runtime = Runtime::new_continuation(config, AuditTap::None)?;
        let pending = Journal::reserve(directory)?;
        let pages = PageStore::open(directory)?;
        let genesis = pages.write(&runtime.continuation_pages()?)?.root;
        let journal = pending.start(
            JournalIdentity {
                executor_recipe: executor_recipe(&runtime)?,
                trace_registry: crate::event_order::v10_trace_registry_digest(),
                checkpoint_interval,
            },
            record(runtime.current_time().raw(), genesis),
        )?;
        Ok(Self {
            runtime,
            journal,
            pages,
            opened: None,
            lost: false,
        })
    }

    /// The session at the last tick the journal in `directory` committed.
    pub fn open(directory: &Path) -> Result<Self, RuntimeError> {
        let journal = Journal::open(directory)?;
        if journal.identity().trace_registry != crate::event_order::v10_trace_registry_digest() {
            return Err(RuntimeError::IncompatibleJournal(
                "it was written under another event ordering registry",
            ));
        }
        let tail = journal.since_checkpoint()?;
        require_applicable(&tail)?;
        let Some((checkpoint, replayed)) = tail.split_first() else {
            return Err(RuntimeError::IncompatibleJournal("it has no checkpoint"));
        };
        let pages = PageStore::open(directory)?;
        let held = pages.read(checkpoint.record.continuation_root)?;
        let opened = OpenReport {
            checkpoint_tick: checkpoint.record.tick,
            replayed_ticks: replayed.len() as u64,
            pages_read: held.len() as u64,
            bytes_read: held.iter().map(|page| page.payload.len() as u64).sum(),
        };
        let mut runtime = Runtime::from_continuation_pages(&held)?;
        if runtime.current_time().raw() != checkpoint.record.tick {
            return Err(RuntimeError::IncompatibleJournal(
                "the checkpoint holds another tick",
            ));
        }
        if executor_recipe(&runtime)? != journal.identity().executor_recipe {
            return Err(RuntimeError::IncompatibleJournal(
                "the checkpoint holds another world's recipe",
            ));
        }
        for entry in replayed {
            runtime.advance_tick()?;
            if runtime.continuation_root()? != entry.record.continuation_root {
                return Err(RuntimeError::CommitReplayDiverged {
                    tick: entry.record.tick,
                });
            }
        }
        Ok(Self {
            runtime,
            journal,
            pages,
            opened: Some(opened),
            lost: false,
        })
    }

    /// What [`Self::open`] read; `None` for a created session.
    pub fn open_report(&self) -> Option<OpenReport> {
        self.opened
    }

    /// Makes the last committed tick a checkpoint, so that opening replays
    /// nothing.
    pub fn save(&mut self) -> Result<(), RuntimeError> {
        self.check()?;
        let head = self.journal.head().record;
        let written = self.pages.write(&self.runtime.continuation_pages()?)?;
        if written.root != head.continuation_root {
            return Err(RuntimeError::CommitReplayDiverged { tick: head.tick });
        }
        self.journal.checkpoint_head()?;
        Ok(())
    }

    /// Why the committed `tick` happened, rebuilt by replaying it. The live
    /// session is not touched. `None` if `cancel` answered `true`.
    pub fn witnesses(
        &self,
        tick: u64,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<TickWitnesses>, RuntimeError> {
        crate::historical_replay::witnesses(&self.journal, &self.pages, tick, cancel)
    }

    /// Checks everything this directory's commits can reach.
    pub fn scrub(&self, cancel: &mut dyn FnMut() -> bool) -> Result<ScrubReport, ScrubError> {
        causafera_persistence::scrub(&self.journal, &self.pages, cancel)
    }

    /// Commits one tick. When this returns it is durable.
    ///
    /// A tick that ran but could not be recorded ends the session: memory holds
    /// a state the directory does not, and only [`Self::open`] can go on.
    pub fn advance_tick(&mut self) -> Result<TickCommitSummary, RuntimeError> {
        self.check()?;
        let summary = self.runtime.advance_tick()?;
        let recorded = self
            .commit(summary.completed.raw())
            .and_then(|()| Ok(failpoint::reach("tick.committed").map_err(PageStoreError::from)?));
        if let Err(error) = recorded {
            self.lost = true;
            return Err(error);
        }
        Ok(summary)
    }

    pub fn current_time(&self) -> causafera_types::SimulationTime {
        self.runtime.current_time()
    }

    /// The identity of the continuation at the last committed tick.
    pub fn continuation_root(&self) -> Result<[u8; 32], RuntimeError> {
        self.check()?;
        self.runtime.continuation_root()
    }

    fn check(&self) -> Result<(), RuntimeError> {
        if self.lost {
            return Err(RuntimeError::DurabilityLost);
        }
        Ok(())
    }

    fn commit(&mut self, tick: u64) -> Result<(), RuntimeError> {
        failpoint::reach("tick.computed").map_err(PageStoreError::from)?;
        let pages: Vec<Page> = self.runtime.continuation_pages()?;
        let checkpoint = tick.is_multiple_of(self.journal.identity().checkpoint_interval);
        let root = if checkpoint {
            self.pages.write(&pages)?.root
        } else {
            page_tree_root(&pages.iter().map(|page| (page.key, page.digest())).collect())
        };
        self.journal.append(record(tick, root), checkpoint)?;
        Ok(())
    }
}

/// Refuses commits that this build cannot recompute.
pub(crate) fn require_applicable(entries: &[JournalEntry]) -> Result<(), RuntimeError> {
    let applies = |held: &JournalTick| *held == record(held.tick, held.continuation_root);
    if entries.iter().all(|entry| applies(&entry.record)) {
        Ok(())
    } else {
        Err(RuntimeError::IncompatibleJournal(
            "a commit has inputs or audit this build does not apply",
        ))
    }
}

fn record(tick: u64, continuation_root: [u8; 32]) -> JournalTick {
    JournalTick {
        tick,
        input_batch: constant(EMPTY_INPUT_BATCH),
        continuation_root,
        compact_audit: constant(NO_AUDIT),
    }
}

fn constant(domain: &[u8]) -> [u8; 32] {
    causafera_core::cost_profile::hashed(domain.len() as u64);
    *blake3::hash(domain).as_bytes()
}

/// Names the world and the systems that advance it.
fn executor_recipe(runtime: &Runtime) -> Result<[u8; 32], RuntimeError> {
    let state = runtime.lock_state()?;
    Ok(crate::runtime_recipe_fingerprint(&state.config))
}
