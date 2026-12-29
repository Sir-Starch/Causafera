//! A V10 session whose ticks are durable: what reopening its directory gives.

use std::fs;
use std::path::PathBuf;

use causafera_persistence::{Journal, JournalError, JournalTick};
use causafera_runtime::{
    ActiveChunkShape, AuditTap, DurableSession, Runtime, RuntimeConfig, RuntimeError,
    hydrology_benchmark_config,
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
