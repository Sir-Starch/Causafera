//! A V10 session whose committed ticks are made durable.
//!
//! The directory holds the commit journal and the page store. A tick is
//! committed when its journal row is, and a checkpoint's page set is made
//! durable before that row. Opening restores the newest checkpoint and replays
//! the ticks after it, comparing each continuation root with the journal's.
//!
//! By default a tick is durable before it is reported. [`Durability::Group`]
//! reports it once it is queued for the journal's writer thread.

use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;

use causafera_persistence::group_commit::GroupJournal;
use causafera_persistence::{
    Journal, JournalEntry, JournalError, JournalIdentity, JournalTick, Page, PageStore,
    PageStoreError, PageWrite, ScrubError, ScrubReport, failpoint,
};

use crate::historical_replay::ReplayCache;
use crate::{AuditTap, PhysicalRoots, Runtime, RuntimeConfig, RuntimeError, TickCommitSummary};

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

/// What one [`DurableSession::advance_tick`] or [`DurableSession::save`]
/// wrote. Under [`Durability::Group`] its row may still be queued.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteReport {
    pub journal_rows: u64,
    pub pages_written: u64,
    /// Pages the store already held with these bytes.
    pub pages_reused: u64,
    /// Encoded page objects and manifest.
    pub page_bytes: u64,
}

impl WriteReport {
    fn pages(written: PageWrite, journal_rows: u64) -> Self {
        Self {
            journal_rows,
            pages_written: written.written_pages as u64,
            pages_reused: written.reused_pages as u64,
            page_bytes: written.written_bytes,
        }
    }
}

/// When a completed tick is made durable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Durability {
    /// [`DurableSession::advance_tick`] returns once its tick is durable.
    #[default]
    EveryTick,
    /// It returns once its tick is queued. At most
    /// [`GROUP_TICKS`](causafera_persistence::group_commit::GROUP_TICKS) are
    /// unforced, and [`DurableSession::durable_tick`] says how far the journal
    /// is.
    Group,
}

enum Commits {
    Direct(Box<Journal>),
    Grouped(GroupJournal),
}

impl Commits {
    /// Reads the journal once everything submitted to it is durable.
    fn read<T>(&self, read: impl FnOnce(&Journal) -> T) -> Result<T, JournalError> {
        match self {
            Self::Direct(journal) => Ok(read(journal)),
            Self::Grouped(group) => group.with(|journal| read(journal)),
        }
    }
}

pub struct DurableSession {
    runtime: Runtime,
    /// Absent only after a change of [`Durability`] failed.
    commits: Option<Commits>,
    checkpoint_interval: u64,
    pages: PageStore,
    /// The continuation root of the last committed tick.
    root: [u8; 32],
    /// Replayed ticks kept for repeated queries.
    pub(crate) replayed: Arc<ReplayCache>,
    opened: Option<OpenReport>,
    /// Set when the session founded its world, so that its state has held every
    /// window of surface changes from the start. No saved state holds them.
    founded_here: bool,
    last_write: WriteReport,
    /// Set when memory is ahead of the journal.
    lost: bool,
}

impl DurableSession {
    pub(crate) fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// Whether the state's windows of surface changes are the whole ones.
    pub(crate) fn holds_whole_windows(&self) -> bool {
        self.founded_here
    }

    /// Starts a journal in `directory` at a state already encoded, whose tick is
    /// its genesis. Returns that commit's root.
    pub(crate) fn start_from(
        directory: &Path,
        identity_runtime: &Runtime,
        pages: &[Page],
        checkpoint_interval: u64,
    ) -> Result<[u8; 32], RuntimeError> {
        if checkpoint_interval == 0 {
            return Err(RuntimeError::IncompatibleJournal(
                "the checkpoint interval is zero",
            ));
        }
        let pending = Journal::reserve(directory)?;
        let written = PageStore::open(directory)?.write(pages)?;
        let journal = pending.start(
            JournalIdentity {
                executor_recipe: executor_recipe(identity_runtime)?,
                trace_registry: crate::event_order::v10_trace_registry_digest(),
                checkpoint_interval,
            },
            record(identity_runtime.current_time().raw(), written.root),
        )?;
        Ok(journal.head().commit_root)
    }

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
        let genesis = pages.write(&runtime.continuation_pages()?)?;
        let journal = pending.start(
            JournalIdentity {
                executor_recipe: executor_recipe(&runtime)?,
                trace_registry: crate::event_order::v10_trace_registry_digest(),
                checkpoint_interval,
            },
            record(runtime.current_time().raw(), genesis.root),
        )?;
        Ok(Self {
            runtime,
            checkpoint_interval,
            commits: Some(Commits::Direct(Box::new(journal))),
            pages,
            root: genesis.root,
            opened: None,
            founded_here: true,
            last_write: WriteReport::pages(genesis, 1),
            lost: false,
            replayed: Arc::default(),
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
        let root = tail.last().unwrap_or(checkpoint).record.continuation_root;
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
            checkpoint_interval: journal.identity().checkpoint_interval,
            commits: Some(Commits::Direct(Box::new(journal))),
            pages,
            root,
            opened: Some(opened),
            founded_here: false,
            last_write: WriteReport::default(),
            lost: false,
            replayed: Arc::default(),
        })
    }

    /// What [`Self::open`] read; `None` for a created session.
    pub fn open_report(&self) -> Option<OpenReport> {
        self.opened
    }

    /// What the last tick or save wrote; nothing for a session just opened.
    pub fn last_write(&self) -> WriteReport {
        self.last_write
    }

    /// Changes when later ticks are made durable. Leaving
    /// [`Durability::Group`] first waits for everything queued.
    pub fn set_durability(&mut self, durability: Durability) -> Result<(), RuntimeError> {
        self.check()?;
        let commits = match (self.commits.take(), durability) {
            (Some(Commits::Direct(journal)), Durability::Group) => {
                GroupJournal::start(*journal).map(Commits::Grouped)
            }
            (Some(Commits::Grouped(group)), Durability::EveryTick) => group
                .into_journal()
                .map(|journal| Commits::Direct(Box::new(journal))),
            (Some(commits), _) => Ok(commits),
            (None, _) => return Err(RuntimeError::DurabilityLost),
        };
        match commits {
            Ok(commits) => {
                self.commits = Some(commits);
                Ok(())
            }
            Err(error) => {
                self.lost = true;
                Err(error.into())
            }
        }
    }

    /// The last tick known to be durable.
    pub fn durable_tick(&self) -> Result<u64, RuntimeError> {
        match self.commits()? {
            Commits::Direct(journal) => Ok(journal.head().record.tick),
            Commits::Grouped(group) => Ok(group.durable_tick()),
        }
    }

    /// Waits until every committed tick is durable.
    pub fn flush(&mut self) -> Result<(), RuntimeError> {
        self.check()?;
        let flushed = match self.commits()? {
            Commits::Direct(_) => Ok(()),
            Commits::Grouped(group) => group.flush(),
        };
        if let Err(error) = flushed {
            self.lost = true;
            return Err(error.into());
        }
        Ok(())
    }

    /// Makes the last committed tick a durable checkpoint, so that opening
    /// replays nothing.
    pub fn save(&mut self) -> Result<(), RuntimeError> {
        self.flush()?;
        let head = self.commits()?.read(Journal::head)?.record;
        let written = self.pages.write(&self.runtime.continuation_pages()?)?;
        if written.root != head.continuation_root {
            return Err(RuntimeError::CommitReplayDiverged { tick: head.tick });
        }
        match self.commits.as_mut() {
            Some(Commits::Direct(journal)) => journal.checkpoint_head()?,
            Some(Commits::Grouped(group)) => group.with(Journal::checkpoint_head)??,
            None => return Err(RuntimeError::DurabilityLost),
        }
        self.last_write = WriteReport::pages(written, 0);
        Ok(())
    }

    /// Checks everything this directory's commits can reach.
    pub fn scrub(&self, cancel: &mut dyn FnMut() -> bool) -> Result<ScrubReport, ScrubError> {
        let Some(commits) = &self.commits else {
            return Err(ScrubError::Journal(JournalError::Missing));
        };
        commits.read(|journal| causafera_persistence::scrub(journal, &self.pages, cancel))?
    }

    /// Commits one tick. When this returns it is durable, or queued under
    /// [`Durability::Group`].
    ///
    /// A tick that ran but could not be recorded ends the session: memory holds
    /// a state the directory does not, and only [`Self::open`] can go on. Under
    /// [`Durability::Group`] a failure to write an earlier tick is reported by
    /// a later call.
    pub fn advance_tick(&mut self) -> Result<TickCommitSummary, RuntimeError> {
        self.check()?;
        let summary = self.runtime.advance_tick()?;
        self.record_tick(summary.completed.raw())?;
        Ok(summary)
    }

    /// As [`Self::advance_tick`], answering with the world view of that tick and
    /// what it moved, as [`Runtime::advance_tick_observed`] does.
    pub fn advance_tick_observed(
        &mut self,
    ) -> Result<causafera_observer_api::ScopedWorldSnapshot, RuntimeError> {
        self.check()?;
        let view = self.runtime.advance_tick_observed()?;
        self.record_tick(self.runtime.current_time().raw())?;
        Ok(view)
    }

    /// Commits the tick the runtime has just completed. A session that cannot is
    /// ahead of its history, and goes no further.
    fn record_tick(&mut self, completed: u64) -> Result<(), RuntimeError> {
        let recorded = self
            .commit(completed)
            .and_then(|()| Ok(failpoint::reach("tick.committed").map_err(PageStoreError::from)?));
        if recorded.is_err() {
            self.lost = true;
        }
        recorded
    }

    pub fn current_time(&self) -> causafera_types::SimulationTime {
        self.runtime.current_time()
    }

    /// The lattice of the last committed tick, its events named by address.
    pub fn observer_scoped_field_raster(
        &self,
        request: &causafera_observer_api::FieldRasterRequest,
    ) -> Result<Option<causafera_observer_api::ScopedFieldRaster>, RuntimeError> {
        self.check()?;
        self.runtime.observer_scoped_field_raster(request)
    }

    /// The world at the last committed tick, its events named by address.
    pub fn observer_scoped_world_snapshot(
        &self,
    ) -> Result<causafera_observer_api::ScopedWorldSnapshot, RuntimeError> {
        self.check()?;
        self.runtime.observer_scoped_world_snapshot()
    }

    /// How many threads compute a tick, and encode its pages.
    pub fn field_workers(&self) -> Result<NonZeroUsize, RuntimeError> {
        self.runtime.field_workers()
    }

    /// As [`Runtime::set_field_workers`].
    pub fn set_field_workers(&mut self, workers: NonZeroUsize) -> Result<(), RuntimeError> {
        self.runtime.set_field_workers(workers)
    }

    /// The physical identity of the state at the last completed tick. Unlike
    /// the continuation root it is computed when asked for.
    pub fn physical_roots(&self) -> Result<PhysicalRoots, RuntimeError> {
        self.check()?;
        self.runtime.physical_roots()
    }

    /// The identity of the continuation at the last committed tick.
    pub fn continuation_root(&self) -> Result<[u8; 32], RuntimeError> {
        self.check()?;
        Ok(self.root)
    }

    /// The summary at the last committed tick, under the root already computed
    /// for its commit.
    pub fn observer_scoped_summary(
        &self,
    ) -> Result<causafera_observer_api::ScopedRuntimeSummary, RuntimeError> {
        self.check()?;
        self.runtime.scoped_summary_named(self.root)
    }

    pub(crate) fn pages(&self) -> &PageStore {
        &self.pages
    }

    /// Reads the directory once everything committed is durable.
    pub(crate) fn read_history<T>(
        &self,
        read: impl FnOnce(&Journal, &PageStore) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        self.commits()?.read(|journal| read(journal, &self.pages))?
    }

    fn commits(&self) -> Result<&Commits, RuntimeError> {
        self.commits.as_ref().ok_or(RuntimeError::DurabilityLost)
    }

    fn check(&self) -> Result<(), RuntimeError> {
        if self.lost {
            return Err(RuntimeError::DurabilityLost);
        }
        Ok(())
    }

    fn commit(&mut self, tick: u64) -> Result<(), RuntimeError> {
        failpoint::reach("tick.computed").map_err(PageStoreError::from)?;
        let checkpoint = tick.is_multiple_of(self.checkpoint_interval);
        let (root, written) = if checkpoint {
            let written = self.runtime.write_continuation(&self.pages)?;
            (written.root, WriteReport::pages(written, 1))
        } else {
            let row_only = WriteReport {
                journal_rows: 1,
                ..WriteReport::default()
            };
            (self.runtime.continuation_root()?, row_only)
        };
        let _cost = causafera_core::cost_profile::span("durable.journal");
        match self.commits.as_mut() {
            Some(Commits::Direct(journal)) => {
                journal.append(record(tick, root), checkpoint)?;
            }
            Some(Commits::Grouped(group)) => group.submit(record(tick, root), checkpoint)?,
            None => return Err(RuntimeError::DurabilityLost),
        }
        self.last_write = written;
        self.root = root;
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
