//! A V10 session whose ticks are durable: what reopening its directory gives.

use std::fs;
use std::path::PathBuf;

use causafera_persistence::group_commit::GROUP_TICKS;
use causafera_persistence::{
    Journal, JournalEntry, JournalError, JournalIdentity, JournalTick, PageStore, ScrubError,
};
use causafera_runtime::{
    ActiveChunkShape, AuditTap, Durability, DurableSession, Runtime, RuntimeConfig, RuntimeError,
    WriteReport, hydrology_benchmark_config,
};

const INTERVAL: u64 = 3;

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("causafera-durable-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn config() -> RuntimeConfig {
    hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true)
}

fn uninterrupted(ticks: u64) -> [u8; 32] {
    let mut runtime = Runtime::new_continuation(config(), AuditTap::None).unwrap();
    for _ in 0..ticks {
        runtime.advance_tick().unwrap();
    }
    runtime.continuation_root().unwrap()
}

fn created(directory: &Directory, ticks: u64) -> DurableSession {
    let mut session = DurableSession::create(&directory.0, config(), INTERVAL).unwrap();
    for _ in 0..ticks {
        session.advance_tick().unwrap();
    }
    session
}

fn refusal(directory: &Directory) -> RuntimeError {
    match DurableSession::open(&directory.0) {
        Ok(_) => panic!("the directory opened"),
        Err(error) => error,
    }
}

/// A row one past the head, as a writer that computed something else would
/// have left it.
fn append_foreign_tick(directory: &Directory, edit: impl FnOnce(&mut JournalTick)) {
    let mut journal = Journal::open(&directory.0).unwrap();
    let mut record = journal.head().record;
    record.tick += 1;
    edit(&mut record);
    journal.append(record, false).unwrap();
}

#[test]
fn reopening_gives_the_last_committed_tick_and_continues_exactly() {
    let directory = Directory::new("reopen");
    // Two ticks past a checkpoint, so opening has a tail to replay.
    drop(created(&directory, 8));

    let mut session = DurableSession::open(&directory.0).unwrap();
    assert_eq!(session.current_time().raw(), 8);
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(8));
    session.advance_tick().unwrap();
    session.advance_tick().unwrap();
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(10));
}

#[test]
fn genesis_and_a_checkpoint_at_the_head_reopen() {
    for ticks in [0, INTERVAL] {
        let directory = Directory::new(&format!("head-{ticks}"));
        drop(created(&directory, ticks));
        let session = DurableSession::open(&directory.0).unwrap();
        assert_eq!(session.current_time().raw(), ticks);
        assert_eq!(session.continuation_root().unwrap(), uninterrupted(ticks));
    }
}

#[test]
fn pages_written_without_a_commit_change_nothing() {
    let directory = Directory::new("orphan");
    drop(created(&directory, 4));
    let mut ahead = Runtime::new_continuation(config(), AuditTap::None).unwrap();
    for _ in 0..6 {
        ahead.advance_tick().unwrap();
    }
    // What a process that died between the checkpoint pages and the row leaves.
    ahead.save_continuation(&directory.0).unwrap();

    let session = DurableSession::open(&directory.0).unwrap();
    assert_eq!(session.current_time().raw(), 4);
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(4));
}

#[test]
fn a_tick_that_cannot_be_made_durable_ends_the_session() {
    let directory = Directory::new("lost");
    let mut session = created(&directory, INTERVAL - 1);
    let staging = directory.0.join("staging");
    fs::remove_dir_all(&staging).unwrap();
    fs::write(&staging, b"not a directory").unwrap();

    assert!(matches!(
        session.advance_tick(),
        Err(RuntimeError::PageStore(_))
    ));
    assert!(matches!(
        session.advance_tick(),
        Err(RuntimeError::DurabilityLost)
    ));
    assert!(matches!(
        session.continuation_root(),
        Err(RuntimeError::DurabilityLost)
    ));
    drop(session);

    fs::remove_file(&staging).unwrap();
    let mut session = DurableSession::open(&directory.0).unwrap();
    assert_eq!(session.current_time().raw(), INTERVAL - 1);
    session.advance_tick().unwrap();
    assert_eq!(
        session.continuation_root().unwrap(),
        uninterrupted(INTERVAL)
    );
}

#[test]
fn one_writer_holds_a_directory_and_it_is_not_recreated() {
    let directory = Directory::new("writer");
    let session = created(&directory, 1);
    assert!(matches!(
        refusal(&directory),
        RuntimeError::Journal(JournalError::Locked)
    ));
    drop(session);
    assert!(matches!(
        DurableSession::create(&directory.0, config(), INTERVAL),
        Err(RuntimeError::Journal(JournalError::Exists))
    ));
    assert!(DurableSession::create(&Directory::new("zero").0, config(), 0).is_err());
}

/// A journal names the executor that wrote it: under another event registry or
/// another world's recipe the directory does not open.
#[test]
fn a_journal_of_another_executor_is_refused() {
    let original = Directory::new("executor");
    drop(created(&original, 0));
    let journal = Journal::open(&original.0).unwrap();
    let genesis = journal.head().record;
    let pages = PageStore::open(&original.0)
        .unwrap()
        .read(genesis.continuation_root)
        .unwrap();
    let rebuilt = |name: &str, edit: fn(&mut JournalIdentity)| {
        let directory = Directory::new(name);
        let pending = Journal::reserve(&directory.0).unwrap();
        PageStore::open(&directory.0)
            .unwrap()
            .write(&pages)
            .unwrap();
        let mut identity = journal.identity();
        edit(&mut identity);
        pending.start(identity, genesis).unwrap();
        directory
    };

    // The control: the same pages and identity written again do open.
    DurableSession::open(&rebuilt("executor-same", |_| {}).0).unwrap();
    for directory in [
        rebuilt("executor-registry", |identity| {
            identity.trace_registry = [7; 32];
        }),
        rebuilt("executor-recipe", |identity| {
            identity.executor_recipe = [7; 32];
        }),
    ] {
        assert!(matches!(
            refusal(&directory),
            RuntimeError::IncompatibleJournal(_)
        ));
    }
}

/// A host chooses how many threads compute; what they compute stays.
#[test]
fn a_session_told_its_workers_computes_the_same() {
    let directory = Directory::new("workers");
    let mut session = DurableSession::create(&directory.0, config(), INTERVAL).unwrap();
    session
        .set_field_workers(std::num::NonZeroUsize::new(3).unwrap())
        .unwrap();
    assert_eq!(session.field_workers().unwrap().get(), 3);
    for _ in 0..5 {
        session.advance_tick().unwrap();
    }
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(5));
}

#[test]
fn a_replay_that_disagrees_with_the_journal_is_refused() {
    let directory = Directory::new("diverged");
    drop(created(&directory, 4));
    append_foreign_tick(&directory, |record| record.continuation_root = [7; 32]);
    assert!(matches!(
        refusal(&directory),
        RuntimeError::CommitReplayDiverged { tick: 5 }
    ));
}

#[test]
fn a_commit_with_inputs_this_build_does_not_apply_is_refused() {
    let directory = Directory::new("inputs");
    drop(created(&directory, 1));
    append_foreign_tick(&directory, |record| record.input_batch = [7; 32]);
    assert!(matches!(
        refusal(&directory),
        RuntimeError::IncompatibleJournal(_)
    ));
}

#[test]
fn a_lost_checkpoint_page_is_reported() {
    let directory = Directory::new("page");
    drop(created(&directory, INTERVAL));
    fs::remove_dir_all(directory.0.join("pages")).unwrap();
    assert!(matches!(refusal(&directory), RuntimeError::PageStore(_)));
}

/// The continuation root each checkpoint of the directory names.
fn checkpoint_roots(directory: &Directory) -> Vec<(u64, [u8; 32])> {
    let journal = Journal::open(&directory.0).unwrap();
    let mut roots = Vec::new();
    journal
        .scan(&mut |entry, checkpoint| {
            if checkpoint {
                roots.push((entry.record.tick, entry.record.continuation_root));
            }
            true
        })
        .unwrap();
    roots
}

#[test]
fn a_saved_tick_opens_without_replay() {
    let directory = Directory::new("saved");
    let mut session = DurableSession::create(&directory.0, config(), 64).unwrap();
    for _ in 0..5 {
        session.advance_tick().unwrap();
    }
    drop(session);

    let mut session = DurableSession::open(&directory.0).unwrap();
    let report = session.open_report().unwrap();
    assert_eq!((report.checkpoint_tick, report.replayed_ticks), (0, 5));
    session.save().unwrap();
    session.save().unwrap();
    drop(session);

    let session = DurableSession::open(&directory.0).unwrap();
    let report = session.open_report().unwrap();
    assert_eq!((report.checkpoint_tick, report.replayed_ticks), (5, 0));
    assert!(report.pages_read > 0 && report.bytes_read > 0);
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(5));
    drop(session);
    assert_eq!(
        checkpoint_roots(&directory)
            .iter()
            .map(|(tick, _)| *tick)
            .collect::<Vec<_>>(),
        vec![0, 5]
    );
}

/// Opening reads the newest checkpoint only; a scrub reads everything a commit
/// can reach.
#[test]
fn a_scrub_finds_damage_to_an_old_checkpoint() {
    let directory = Directory::new("scrub");
    let session = created(&directory, 7);
    let report = session.scrub(&mut || false).unwrap();
    assert!(report.completed);
    assert_eq!((report.commits, report.checkpoints), (8, 3));
    assert!(report.pages_verified > 0);
    assert!(!session.scrub(&mut || true).unwrap().completed);
    drop(session);

    let roots = checkpoint_roots(&directory);
    let store = PageStore::open(&directory.0).unwrap();
    let newest = store.reachable([roots.last().unwrap().1]).unwrap();
    let only_old = store
        .reachable([roots[0].1])
        .unwrap()
        .difference(&newest)
        .next()
        .unwrap()
        .clone();
    let object = directory.0.join("pages").join(only_old);
    let mut bytes = fs::read(&object).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&object, bytes).unwrap();

    let session = DurableSession::open(&directory.0).unwrap();
    assert!(matches!(
        session.scrub(&mut || false),
        Err(ScrubError::Pages { tick: 0, .. })
    ));
}

/// Why a committed tick happened is rebuilt from the nearest checkpoint, and
/// is what a session watching that tick live would have seen.
#[test]
fn a_committed_tick_can_be_explained_from_the_archive() {
    let directory = Directory::new("explain");
    let mut session = created(&directory, 8);
    let mut live = Runtime::new_continuation(config(), AuditTap::None).unwrap();
    for tick in 1..=8 {
        let expected = live.advance_tick_witnessed().unwrap();
        let answer = session.witnesses(tick, &mut || false).unwrap().unwrap();
        assert_eq!(answer.tick, tick);
        assert_eq!(answer.witnesses, expected, "tick {tick}");
        assert!(answer.replayed_ticks <= INTERVAL, "tick {tick}");
    }
    for tick in [0, 9] {
        assert!(matches!(
            session.witnesses(tick, &mut || false),
            Err(RuntimeError::NoSuchTick { .. })
        ));
    }
    assert!(session.witnesses(8, &mut || true).unwrap().is_none());

    // Looking back moved nothing.
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(8));
    session.advance_tick().unwrap();
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(9));
}

/// What a committed tick moved and refused is rebuilt the same way, and is what
/// a session watching that tick live would have been told.
#[test]
fn the_evidence_of_a_committed_tick_comes_from_the_archive() {
    let directory = Directory::new("evidence");
    let session = created(&directory, 8);
    let mut live = Runtime::new_continuation(config(), AuditTap::None).unwrap();
    for tick in 1..=8 {
        let (_, expected) = live.advance_tick_evidenced().unwrap();
        assert!(!expected.hydrology_transfers.is_empty(), "tick {tick}");
        let answer = session.evidence(tick, &mut || false).unwrap().unwrap();
        assert_eq!(answer.tick, tick);
        assert_eq!(answer.evidence, expected, "tick {tick}");
        assert!(answer.replayed_ticks <= INTERVAL, "tick {tick}");
        assert_eq!(
            answer.commit_root,
            session
                .witnesses(tick, &mut || false)
                .unwrap()
                .unwrap()
                .commit_root
        );
    }
    assert!(matches!(
        session.evidence(9, &mut || false),
        Err(RuntimeError::NoSuchTick { tick: 9 })
    ));
    assert!(session.evidence(8, &mut || true).unwrap().is_none());
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(8));
}

/// A session whose ticks are durable in batches. The interval is long, so that
/// checkpoints do not close every batch early.
fn grouping(directory: &Directory, interval: u64) -> DurableSession {
    let mut session = DurableSession::create(&directory.0, config(), interval).unwrap();
    session.set_durability(Durability::Group).unwrap();
    session
}

/// Every commit in the journal and whether it is a checkpoint.
fn chain(directory: &Directory) -> Vec<(JournalEntry, bool)> {
    let journal = Journal::open(&directory.0).unwrap();
    let mut entries = Vec::new();
    journal
        .scan(&mut |entry, checkpoint| {
            entries.push((*entry, checkpoint));
            true
        })
        .unwrap();
    entries
}

#[test]
fn grouping_records_the_chain_that_forcing_every_tick_records() {
    let bound = GROUP_TICKS as u64;
    let ticks = 2 * bound + 5;
    let forced = Directory::new("forced");
    let mut session = DurableSession::create(&forced.0, config(), 40).unwrap();
    for _ in 0..ticks {
        session.advance_tick().unwrap();
        assert_eq!(
            session.durable_tick().unwrap(),
            session.current_time().raw()
        );
    }
    drop(session);

    let grouped = Directory::new("grouped");
    let mut session = grouping(&grouped, 40);
    for _ in 0..ticks {
        session.advance_tick().unwrap();
        assert!(session.current_time().raw() - session.durable_tick().unwrap() <= bound);
    }
    // Dropping writes what is still queued.
    drop(session);

    assert_eq!(chain(&grouped), chain(&forced));
    let session = DurableSession::open(&grouped.0).unwrap();
    assert_eq!(session.current_time().raw(), ticks);
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(ticks));
}

#[test]
fn a_grouping_session_saves_scrubs_and_explains_what_it_has_queued() {
    let directory = Directory::new("grouped-reads");
    let mut session = grouping(&directory, 1_000);
    for _ in 0..5 {
        session.advance_tick().unwrap();
    }
    let witnesses = session.witnesses(5, &mut || false).unwrap();
    assert!(witnesses.is_some());
    assert_eq!(session.durable_tick().unwrap(), 5);

    session.advance_tick().unwrap();
    session.scrub(&mut || false).unwrap();
    assert_eq!(session.durable_tick().unwrap(), 6);

    session.advance_tick().unwrap();
    session.save().unwrap();
    assert_eq!(session.durable_tick().unwrap(), 7);
    drop(session);

    let session = DurableSession::open(&directory.0).unwrap();
    assert_eq!(session.open_report().unwrap().replayed_ticks, 0);
    assert_eq!(session.continuation_root().unwrap(), uninterrupted(7));
}

#[test]
fn leaving_the_grouping_mode_forces_what_was_queued() {
    let directory = Directory::new("grouped-leave");
    let mut session = grouping(&directory, 1_000);
    for _ in 0..4 {
        session.advance_tick().unwrap();
    }
    session.set_durability(Durability::EveryTick).unwrap();
    assert_eq!(session.durable_tick().unwrap(), 4);
    session.advance_tick().unwrap();
    assert_eq!(session.durable_tick().unwrap(), 5);
    session.set_durability(Durability::Group).unwrap();
    session.advance_tick().unwrap();
    session.flush().unwrap();
    assert_eq!(session.durable_tick().unwrap(), 6);
}

#[test]
fn a_session_reports_what_each_tick_wrote() {
    let directory = Directory::new("writes");
    let mut session = DurableSession::create(&directory.0, config(), INTERVAL).unwrap();
    for tick in 1..=2 * INTERVAL {
        session.advance_tick().unwrap();
        let written = session.last_write();
        assert_eq!(written.journal_rows, 1);
        if tick % INTERVAL == 0 {
            assert!(written.pages_written > 0);
            assert!(written.page_bytes > 0);
        } else {
            assert_eq!(
                written,
                WriteReport {
                    journal_rows: 1,
                    ..WriteReport::default()
                }
            );
        }
    }
    session.advance_tick().unwrap();
    session.save().unwrap();
    let saved = session.last_write();
    assert_eq!(saved.journal_rows, 0);
    assert!(saved.pages_written > 0);
    // Saving the same head again finds every page already there.
    session.save().unwrap();
    let again = session.last_write();
    assert_eq!(again.pages_written, 0);
    assert_eq!(again.pages_reused, saved.pages_written + saved.pages_reused);
}
