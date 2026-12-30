//! The V10 commit journal: one row per committed tick, chained by
//! [`CommitDescriptorV10`].
//!
//! A row is visible only through a SQLite transaction in WAL mode with full
//! synchronisation, so a tick is either wholly recorded and durable or absent.
//! A checkpoint row says that the page set named by that tick's continuation
//! root was durable before the tick was appended. One process writes a journal
//! at a time.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use thiserror::Error;

use crate::failpoint;
use crate::page_tree::CommitDescriptorV10;

const JOURNAL_FORMAT: u64 = 2;
const DATABASE: &str = "journal.sqlite";
const LOCK: &str = "journal.lock";
/// How long a reader waits for a writer that holds the database for a moment.
const READ_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum JournalError {
    #[error("journal database failed while trying to {operation}: {message}")]
    Database {
        operation: &'static str,
        message: String,
    },
    #[error("journal I/O failed: {message}")]
    Io {
        kind: std::io::ErrorKind,
        message: String,
    },
    #[error("another process is writing this journal")]
    Locked,
    #[error("a journal already exists here")]
    Exists,
    #[error("there is no journal here")]
    Missing,
    #[error("unsupported journal format {found}")]
    UnsupportedFormat { found: u64 },
    #[error("tick {found} does not follow tick {head}")]
    NotSuccessor { head: u64, found: u64 },
    #[error("the commit chain is broken at tick {tick}")]
    BrokenChain { tick: u64 },
}

/// What one tick contributes to its commit root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalTick {
    pub tick: u64,
    pub input_batch: [u8; 32],
    pub continuation_root: [u8; 32],
    pub compact_audit: [u8; 32],
}

/// A recorded tick with its place in the chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalEntry {
    pub record: JournalTick,
    pub predecessor: [u8; 32],
    pub commit_root: [u8; 32],
}

/// What every commit of one journal shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalIdentity {
    pub executor_recipe: [u8; 32],
    pub trace_registry: [u8; 32],
    /// Completed ticks between checkpoints.
    pub checkpoint_interval: u64,
}

#[derive(Debug)]
pub struct Journal {
    connection: Connection,
    identity: JournalIdentity,
    head: JournalEntry,
    /// Held for the life of the writer; the lock ends with the file handle. A
    /// [`JournalReader`] has none.
    _lease: Option<File>,
    directory: PathBuf,
}

fn database(operation: &'static str) -> impl Fn(rusqlite::Error) -> JournalError {
    move |error| JournalError::Database {
        operation,
        message: error.to_string(),
    }
}

fn io(error: std::io::Error) -> JournalError {
    JournalError::Io {
        kind: error.kind(),
        message: error.to_string(),
    }
}

fn lease(directory: &Path) -> Result<File, JournalError> {
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(directory.join(LOCK))
        .map_err(io)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(JournalError::Locked),
        Err(TryLockError::Error(error)) => Err(io(error)),
    }
}

fn tables(connection: &Connection) -> Result<i64, JournalError> {
    connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'",
            [],
            |row| row.get(0),
        )
        .map_err(database("inspect the journal"))
}

fn connect(directory: &Path) -> Result<Connection, JournalError> {
    let connection =
        Connection::open(directory.join(DATABASE)).map_err(database("open the journal"))?;
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .and_then(|()| connection.pragma_update(None, "synchronous", "FULL"))
        .map_err(database("configure the journal"))?;
    Ok(connection)
}

/// A journal as it stood when the reader was taken: everything that reads a
/// [`Journal`], with the head fixed there. It can append nothing.
#[derive(Debug)]
pub struct JournalReader(Journal);

impl Deref for JournalReader {
    type Target = Journal;

    fn deref(&self) -> &Journal {
        &self.0
    }
}

impl JournalIdentity {
    fn entry(&self, predecessor: [u8; 32], record: JournalTick) -> JournalEntry {
        let commit_root = CommitDescriptorV10 {
            predecessor,
            completed_tick: record.tick,
            executor_recipe: self.executor_recipe,
            input_batch: record.input_batch,
            continuation_root: record.continuation_root,
            compact_audit: record.compact_audit,
            trace_registry: self.trace_registry,
        }
        .root();
        JournalEntry {
            record,
            predecessor,
            commit_root,
        }
    }
}

fn insert(connection: &Connection, entry: &JournalEntry, checkpoint: bool) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO commits VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            entry.record.tick as i64,
            entry.predecessor,
            entry.record.input_batch,
            entry.record.continuation_root,
            entry.record.compact_audit,
            entry.commit_root,
            checkpoint,
        ],
    )?;
    Ok(())
}

fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<JournalEntry> {
    Ok(JournalEntry {
        record: JournalTick {
            tick: row.get::<_, i64>(0)? as u64,
            input_batch: row.get(2)?,
            continuation_root: row.get(3)?,
            compact_audit: row.get(4)?,
        },
        predecessor: row.get(1)?,
        commit_root: row.get(5)?,
    })
}

const COLUMNS: &str =
    "tick, predecessor, input_batch, continuation_root, compact_audit, commit_root";

/// A directory leased to one writer that holds no journal yet.
#[derive(Debug)]
pub struct PendingJournal {
    directory: PathBuf,
    connection: Connection,
    lease: File,
}

impl PendingJournal {
    /// Records the genesis tick, whose page set must already be durable.
    pub fn start(
        self,
        identity: JournalIdentity,
        genesis: JournalTick,
    ) -> Result<Journal, JournalError> {
        let mut connection = self.connection;
        let head = identity.entry([0; 32], genesis);
        failpoint::reach("journal.before-genesis").map_err(io)?;
        let transaction = connection
            .transaction()
            .map_err(database("start the journal"))?;
        transaction
            .execute_batch(
                "CREATE TABLE identity (
                     id INTEGER PRIMARY KEY CHECK (id = 1),
                     format INTEGER NOT NULL,
                     executor_recipe BLOB NOT NULL,
                     trace_registry BLOB NOT NULL,
                     checkpoint_interval INTEGER NOT NULL
                 );
                 CREATE TABLE commits (
                     tick INTEGER PRIMARY KEY,
                     predecessor BLOB NOT NULL,
                     input_batch BLOB NOT NULL,
                     continuation_root BLOB NOT NULL,
                     compact_audit BLOB NOT NULL,
                     commit_root BLOB NOT NULL,
                     checkpoint INTEGER NOT NULL
                 );",
            )
            .and_then(|()| {
                transaction.execute(
                    "INSERT INTO identity VALUES (1, ?1, ?2, ?3, ?4)",
                    params![
                        JOURNAL_FORMAT as i64,
                        identity.executor_recipe,
                        identity.trace_registry,
                        identity.checkpoint_interval as i64,
                    ],
                )
            })
            .and_then(|_| insert(&transaction, &head, true))
            .map_err(database("start the journal"))?;
        transaction
            .commit()
            .map_err(database("start the journal"))?;
        File::open(&self.directory)
            .and_then(|handle| handle.sync_all())
            .map_err(io)?;
        failpoint::reach("journal.genesis-committed").map_err(io)?;
        Ok(Journal {
            connection,
            identity,
            head,
            _lease: Some(self.lease),
            directory: self.directory,
        })
    }
}

impl Journal {
    /// Starts a journal at its genesis tick, whose page set must already be
    /// durable.
    pub fn create(
        directory: &Path,
        identity: JournalIdentity,
        genesis: JournalTick,
    ) -> Result<Self, JournalError> {
        Self::reserve(directory)?.start(identity, genesis)
    }

    /// Leases a directory that holds no journal, so that its writer can make the
    /// genesis page set durable before [`PendingJournal::start`].
    pub fn reserve(directory: &Path) -> Result<PendingJournal, JournalError> {
        fs::create_dir_all(directory).map_err(io)?;
        let lease = lease(directory)?;
        // A creation that stopped before its transaction leaves a database with
        // no tables, which is not yet a journal.
        let connection = connect(directory)?;
        if tables(&connection)? != 0 {
            return Err(JournalError::Exists);
        }
        Ok(PendingJournal {
            directory: directory.to_path_buf(),
            connection,
            lease,
        })
    }

    /// Whether `directory` holds a journal database, without opening it.
    pub fn present(directory: &Path) -> bool {
        directory.join(DATABASE).is_file()
    }

    /// Opens an existing journal for writing. Only the head is read and checked;
    /// [`Self::since_checkpoint`] checks the tail a resume replays.
    pub fn open(directory: &Path) -> Result<Self, JournalError> {
        if !directory.join(DATABASE).is_file() {
            return Err(JournalError::Missing);
        }
        let lease = lease(directory)?;
        let connection = connect(directory)?;
        // A creation that stopped before its transaction is no journal yet.
        if tables(&connection)? == 0 {
            return Err(JournalError::Missing);
        }
        let (format, identity) = connection
            .query_row(
                "SELECT format, executor_recipe, trace_registry, checkpoint_interval
                 FROM identity WHERE id = 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)? as u64,
                        JournalIdentity {
                            executor_recipe: row.get(1)?,
                            trace_registry: row.get(2)?,
                            checkpoint_interval: row.get::<_, i64>(3)? as u64,
                        },
                    ))
                },
            )
            .map_err(database("read the journal identity"))?;
        if format != JOURNAL_FORMAT {
            return Err(JournalError::UnsupportedFormat { found: format });
        }
        let head = connection
            .query_row(
                &format!("SELECT {COLUMNS} FROM commits ORDER BY tick DESC LIMIT 1"),
                [],
                row,
            )
            .optional()
            .map_err(database("read the head commit"))?
            .ok_or(JournalError::BrokenChain { tick: 0 })?;
        if identity.entry(head.predecessor, head.record) != head {
            return Err(JournalError::BrokenChain {
                tick: head.record.tick,
            });
        }
        Ok(Self {
            connection,
            identity,
            head,
            _lease: Some(lease),
            directory: directory.to_path_buf(),
        })
    }

    /// The history up to this head through a connection of its own, read
    /// while this writer goes on appending.
    pub fn reader(&self) -> Result<JournalReader, JournalError> {
        let connection = Connection::open_with_flags(
            self.directory.join(DATABASE),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(database("open the journal for reading"))?;
        connection
            .busy_timeout(READ_WAIT)
            .map_err(database("configure the journal for reading"))?;
        Ok(JournalReader(Self {
            connection,
            identity: self.identity,
            head: self.head,
            _lease: None,
            directory: self.directory.clone(),
        }))
    }

    pub fn identity(&self) -> JournalIdentity {
        self.identity
    }

    /// The tick the journal begins at: zero unless its history was upgraded from
    /// another.
    pub fn first_tick(&self) -> Result<u64, JournalError> {
        let first: i64 = self
            .connection
            .query_row("SELECT MIN(tick) FROM commits", [], |row| row.get(0))
            .map_err(database("read the first tick"))?;
        Ok(first as u64)
    }

    pub fn head(&self) -> JournalEntry {
        self.head
    }

    /// Appends the next tick. It is durable when this returns.
    pub fn append(
        &mut self,
        record: JournalTick,
        checkpoint: bool,
    ) -> Result<JournalEntry, JournalError> {
        self.append_group(&[(record, checkpoint)])
    }

    /// Appends consecutive ticks in one transaction, each with whether it is a
    /// checkpoint, and returns the new head. All of them are durable when this
    /// returns, or none is recorded.
    pub fn append_group(
        &mut self,
        ticks: &[(JournalTick, bool)],
    ) -> Result<JournalEntry, JournalError> {
        let mut head = self.head;
        let transaction = self
            .connection
            .transaction()
            .map_err(database("append ticks"))?;
        for &(record, checkpoint) in ticks {
            if head.record.tick.checked_add(1) != Some(record.tick) {
                return Err(JournalError::NotSuccessor {
                    head: head.record.tick,
                    found: record.tick,
                });
            }
            head = self.identity.entry(head.commit_root, record);
            insert(&transaction, &head, checkpoint).map_err(database("append ticks"))?;
        }
        failpoint::reach("journal.before-commit").map_err(io)?;
        transaction.commit().map_err(database("append ticks"))?;
        failpoint::reach("journal.committed").map_err(io)?;
        self.head = head;
        Ok(head)
    }

    /// The commits that rebuild `tick`: [`Self::replay_range`] of that tick.
    pub fn replay_of(&self, tick: u64) -> Result<Vec<JournalEntry>, JournalError> {
        self.replay_range(tick, tick)
    }

    /// The commits that rebuild the ticks `from..=through`: the newest
    /// checkpoint before `from` and every commit after that one up to
    /// `through`, with the chain between them checked. Empty if `from` has no
    /// checkpoint before it or `through` is past the head.
    pub fn replay_range(&self, from: u64, through: u64) -> Result<Vec<JournalEntry>, JournalError> {
        if through > self.head.record.tick || from > through {
            return Ok(Vec::new());
        }
        self.range(
            "tick >= (SELECT MAX(tick) FROM commits WHERE checkpoint = 1 AND tick < ?1)
             AND tick <= ?2",
            params![from as i64, through as i64],
        )
    }

    /// The commit of `tick`, if the journal holds it.
    pub fn entry(&self, tick: u64) -> Result<Option<JournalEntry>, JournalError> {
        if tick > self.head.record.tick {
            return Ok(None);
        }
        Ok(self.range("tick = ?1", params![tick as i64])?.pop())
    }

    /// Records that the head's page set is durable, so that a resume may start
    /// from it.
    pub fn checkpoint_head(&mut self) -> Result<(), JournalError> {
        self.connection
            .execute(
                "UPDATE commits SET checkpoint = 1 WHERE tick = ?1",
                params![self.head.record.tick as i64],
            )
            .map_err(database("mark a checkpoint"))?;
        Ok(())
    }

    /// Visits every commit from the first in tick order, after checking its place
    /// in the chain, with whether it is a checkpoint. `visit` returns `false` to
    /// stop.
    pub fn scan(
        &self,
        visit: &mut dyn FnMut(&JournalEntry, bool) -> bool,
    ) -> Result<(), JournalError> {
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT {COLUMNS}, checkpoint FROM commits ORDER BY tick"
            ))
            .map_err(database("scan the journal"))?;
        let mut rows = statement.query([]).map_err(database("scan the journal"))?;
        // The first commit has no predecessor, whatever its tick: a chain that
        // lost its beginning starts at one that has.
        let mut expected: Option<(u64, [u8; 32])> = None;
        while let Some(found) = rows.next().map_err(database("scan the journal"))? {
            let (entry, checkpoint) = row(found)
                .and_then(|entry| Ok((entry, found.get::<_, i64>(6)? != 0)))
                .map_err(database("scan the journal"))?;
            let (tick, predecessor) = expected.unwrap_or((entry.record.tick, [0; 32]));
            if (entry.record.tick, entry.predecessor) != (tick, predecessor)
                || self.identity.entry(entry.predecessor, entry.record) != entry
            {
                return Err(JournalError::BrokenChain {
                    tick: entry.record.tick,
                });
            }
            if !visit(&entry, checkpoint) {
                return Ok(());
            }
            expected = Some((entry.record.tick + 1, entry.commit_root));
        }
        if expected != Some((self.head.record.tick + 1, self.head.commit_root)) {
            return Err(JournalError::BrokenChain {
                tick: expected.map_or(0, |(tick, _)| tick),
            });
        }
        Ok(())
    }

    /// The newest checkpointed tick followed by every tick after it, with the
    /// chain between them checked.
    pub fn since_checkpoint(&self) -> Result<Vec<JournalEntry>, JournalError> {
        let entries = self.range(
            "tick >= (SELECT MAX(tick) FROM commits WHERE checkpoint = 1)",
            [],
        )?;
        if entries.is_empty() {
            return Err(JournalError::BrokenChain { tick: 0 });
        }
        Ok(entries)
    }

    /// The commits `condition` selects, which must be consecutive.
    fn range(
        &self,
        condition: &str,
        parameters: impl rusqlite::Params,
    ) -> Result<Vec<JournalEntry>, JournalError> {
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT {COLUMNS} FROM commits WHERE {condition} ORDER BY tick"
            ))
            .map_err(database("read commits"))?;
        let entries = statement
            .query_map(parameters, row)
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(database("read commits"))?;
        let mut previous: Option<&JournalEntry> = None;
        for entry in &entries {
            let follows = previous.is_none_or(|previous| {
                entry.record.tick == previous.record.tick + 1
                    && entry.predecessor == previous.commit_root
            });
            if !follows || self.identity.entry(entry.predecessor, entry.record) != *entry {
                return Err(JournalError::BrokenChain {
                    tick: entry.record.tick,
                });
            }
            previous = Some(entry);
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    struct Directory(PathBuf);

    impl Directory {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("causafera-journal-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const IDENTITY: JournalIdentity = JournalIdentity {
        executor_recipe: [1; 32],
        trace_registry: [2; 32],
        checkpoint_interval: 4,
    };

    fn tick(tick: u64) -> JournalTick {
        JournalTick {
            tick,
            input_batch: [3; 32],
            continuation_root: [tick as u8 + 10; 32],
            compact_audit: [4; 32],
        }
    }

    fn filled(directory: &Path, ticks: u64) -> Journal {
        let mut journal = Journal::create(directory, IDENTITY, tick(0)).expect("creates");
        for number in 1..=ticks {
            journal
                .append(tick(number), number % 4 == 0)
                .expect("appends");
        }
        journal
    }

    #[test]
    fn a_reopened_journal_returns_the_tail_of_its_last_checkpoint() {
        let directory = Directory::new("tail");
        let journal = filled(&directory.0, 6);
        let head = journal.head();
        drop(journal);
        let journal = Journal::open(&directory.0).expect("opens");
        assert_eq!(journal.identity(), IDENTITY);
        assert_eq!(journal.head(), head);
        let tail = journal.since_checkpoint().expect("tail");
        assert_eq!(
            tail.iter().map(|entry| entry.record).collect::<Vec<_>>(),
            vec![tick(4), tick(5), tick(6)]
        );
        assert_eq!(tail[2].commit_root, head.commit_root);
        assert_eq!(tail[1].predecessor, tail[0].commit_root);
    }

    #[test]
    fn a_reader_keeps_the_head_it_was_taken_at_while_the_writer_appends() {
        let directory = Directory::new("reader");
        let mut journal = filled(&directory.0, 6);
        let head = journal.head();
        let reader = journal.reader().expect("reads");
        for number in 7..=9 {
            journal.append(tick(number), false).expect("appends");
        }
        assert_eq!(reader.head(), head);
        assert_eq!(reader.first_tick(), Ok(0));
        assert_eq!(reader.entry(7), Ok(None));
        assert_eq!(reader.entry(6), Ok(Some(head)));
        assert_eq!(reader.replay_range(5, 6), journal.replay_range(5, 6));
        assert_eq!(reader.replay_range(6, 9), Ok(Vec::new()));
        // It outlives its writer and holds no lease of its own.
        drop(journal);
        let reopened = Journal::open(&directory.0).expect("opens");
        assert_eq!(reader.entry(6), Ok(Some(head)));
        assert_eq!(reopened.head().record.tick, 9);
    }

    #[test]
    fn only_the_next_tick_can_be_appended() {
        let directory = Directory::new("order");
        let mut journal = filled(&directory.0, 2);
        for wrong in [0, 2, 4] {
            assert_eq!(
                journal.append(tick(wrong), false),
                Err(JournalError::NotSuccessor {
                    head: 2,
                    found: wrong
                })
            );
        }
    }

    #[test]
    fn one_writer_holds_a_journal_and_it_is_not_recreated() {
        let directory = Directory::new("lease");
        let journal = filled(&directory.0, 1);
        assert_eq!(
            Journal::open(&directory.0).map(drop),
            Err(JournalError::Locked)
        );
        drop(journal);
        assert_eq!(
            Journal::create(&directory.0, IDENTITY, tick(0)).map(drop),
            Err(JournalError::Exists)
        );
        let empty = Directory::new("empty");
        assert_eq!(
            Journal::open(&empty.0).map(drop),
            Err(JournalError::Missing)
        );
    }

    #[test]
    fn a_creation_that_stopped_before_its_transaction_can_be_repeated() {
        let directory = Directory::new("interrupted");
        fs::create_dir_all(&directory.0).expect("creates");
        drop(connect(&directory.0).expect("connects"));
        assert_eq!(
            Journal::open(&directory.0).err(),
            Some(JournalError::Missing)
        );
        assert_eq!(filled(&directory.0, 1).head().record.tick, 1);
    }

    /// A history that goes on from another begins at that one's last tick.
    #[test]
    fn a_chain_may_begin_after_tick_zero_but_not_lose_its_beginning() {
        let directory = Directory::new("late-start");
        let mut journal = Journal::create(&directory.0, IDENTITY, tick(7)).expect("creates");
        for next in 8..=9 {
            journal.append(tick(next), false).expect("appends");
        }
        assert_eq!(journal.first_tick(), Ok(7));
        let mut walked = Vec::new();
        journal
            .scan(&mut |entry, _| {
                walked.push(entry.record.tick);
                true
            })
            .expect("an unbroken chain");
        assert_eq!(walked, [7, 8, 9]);

        connect(&directory.0)
            .expect("connects")
            .execute("DELETE FROM commits WHERE tick = 7", [])
            .expect("deletes");
        assert_eq!(
            journal.scan(&mut |_, _| true),
            Err(JournalError::BrokenChain { tick: 8 })
        );
    }

    #[test]
    fn an_edited_row_is_a_broken_chain() {
        for (column, at) in [
            ("continuation_root", 5),
            ("predecessor", 6),
            ("commit_root", 5),
            ("input_batch", 6),
        ] {
            let directory = Directory::new(column);
            drop(filled(&directory.0, 6));
            connect(&directory.0)
                .expect("connects")
                .execute(
                    &format!("UPDATE commits SET {column} = ?1 WHERE tick = ?2"),
                    params![[9_u8; 32], at],
                )
                .expect("edits");
            let outcome = Journal::open(&directory.0)
                .and_then(|journal| journal.since_checkpoint().map(drop));
            assert!(
                matches!(outcome, Err(JournalError::BrokenChain { .. })),
                "{column}: {outcome:?}"
            );
        }
    }

    #[test]
    fn a_deleted_row_is_a_broken_chain_and_another_format_is_refused() {
        let directory = Directory::new("gap");
        drop(filled(&directory.0, 6));
        let connection = connect(&directory.0).expect("connects");
        connection
            .execute("DELETE FROM commits WHERE tick = 5", [])
            .expect("deletes");
        assert_eq!(
            Journal::open(&directory.0).and_then(|journal| journal.since_checkpoint()),
            Err(JournalError::BrokenChain { tick: 6 })
        );
        connection
            .execute("UPDATE identity SET format = 3", [])
            .expect("edits");
        assert_eq!(
            Journal::open(&directory.0).map(drop),
            Err(JournalError::UnsupportedFormat { found: 3 })
        );
    }
}
