//! Group commit: a writer thread makes completed ticks durable in batches while
//! the next tick is computed (RFC-PERSIST-003, "Commit, durability and
//! recovery").
//!
//! At most [`GROUP_TICKS`] completed ticks are ever unforced. A batch is written
//! when it is that long, [`GROUP_DELAY`] after its first tick, at once when it
//! holds a checkpoint, and when a caller asks. The delay is a request: a stalled
//! device stalls the writer, and submitting then waits.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::journal::{Journal, JournalError, JournalTick};

/// The most completed ticks that are not yet durable.
pub const GROUP_TICKS: usize = 32;
/// How long after its first tick a batch is flushed.
pub const GROUP_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
struct Queue {
    pending: Vec<(JournalTick, bool)>,
    /// When the oldest pending tick was submitted.
    since: Option<Instant>,
    /// Ticks the writer has taken and not yet made durable.
    writing: usize,
    submitted: u64,
    durable: u64,
    flushing: bool,
    stopping: bool,
    failed: Option<JournalError>,
}

impl Queue {
    fn due(&self) -> bool {
        !self.pending.is_empty()
            && (self.pending.len() >= GROUP_TICKS
                || self.flushing
                || self.stopping
                || self.pending.iter().any(|(_, checkpoint)| *checkpoint)
                || self
                    .since
                    .is_some_and(|since| since.elapsed() >= GROUP_DELAY))
    }

    fn settled(&self) -> bool {
        self.pending.is_empty() && self.writing == 0
    }

    fn check(&self) -> Result<(), JournalError> {
        self.failed.clone().map_or(Ok(()), Err)
    }
}

#[derive(Debug, Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, queue: MutexGuard<'a, Queue>) -> MutexGuard<'a, Queue> {
        self.changed
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Marks the queue failed if the writer thread leaves for any reason but being
/// told to, so that nothing waits for it for ever.
struct Departure<'a>(&'a Shared);

impl Drop for Departure<'_> {
    fn drop(&mut self) {
        let mut queue = self.0.queue();
        if !(queue.stopping && queue.settled()) {
            queue.failed.get_or_insert(JournalError::Io {
                kind: std::io::ErrorKind::Other,
                message: "the journal writer stopped".into(),
            });
        }
        self.0.changed.notify_all();
    }
}

fn write(journal: &Mutex<Journal>, shared: &Shared) {
    let _departure = Departure(shared);
    let mut queue = shared.queue();
    loop {
        while !queue.due() {
            if queue.stopping && queue.pending.is_empty() {
                return;
            }
            queue = match queue.since {
                Some(since) => {
                    let remaining = GROUP_DELAY.saturating_sub(since.elapsed());
                    shared
                        .changed
                        .wait_timeout(queue, remaining)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => shared.wait(queue),
            };
        }
        let batch = std::mem::take(&mut queue.pending);
        queue.since = None;
        queue.writing = batch.len();
        drop(queue);
        let written = journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .append_group(&batch);
        queue = shared.queue();
        queue.writing = 0;
        match written {
            Ok(head) => queue.durable = head.record.tick,
            Err(error) => {
                // Later ticks cannot follow one that was not recorded.
                queue.failed = Some(error);
                queue.pending.clear();
                return;
            }
        }
        shared.changed.notify_all();
    }
}

/// A [`Journal`] written by its own thread.
///
/// A submitted tick is not durable: [`Self::durable_tick`] says how far the
/// journal is, and [`Self::flush`] waits for all of it. Dropping writes what is
/// pending, without reporting whether that worked.
#[derive(Debug)]
pub struct GroupJournal {
    journal: Arc<Mutex<Journal>>,
    shared: Arc<Shared>,
    writer: Option<JoinHandle<()>>,
}

impl GroupJournal {
    pub fn start(journal: Journal) -> Result<Self, JournalError> {
        let head = journal.head().record.tick;
        let shared = Arc::new(Shared::default());
        {
            let mut queue = shared.queue();
            queue.submitted = head;
            queue.durable = head;
        }
        let journal = Arc::new(Mutex::new(journal));
        let writer = std::thread::Builder::new()
            .name("causafera-journal".into())
            .spawn({
                let journal = Arc::clone(&journal);
                let shared = Arc::clone(&shared);
                move || write(&journal, &shared)
            })
            .map_err(|error| JournalError::Io {
                kind: error.kind(),
                message: error.to_string(),
            })?;
        Ok(Self {
            journal,
            shared,
            writer: Some(writer),
        })
    }

    /// Queues the next tick, waiting while [`GROUP_TICKS`] are unforced. An
    /// error is that of an earlier batch.
    pub fn submit(&self, record: JournalTick, checkpoint: bool) -> Result<(), JournalError> {
        let mut queue = self.shared.queue();
        loop {
            queue.check()?;
            if queue.pending.len() + queue.writing < GROUP_TICKS {
                break;
            }
            queue = self.shared.wait(queue);
        }
        if queue.submitted.checked_add(1) != Some(record.tick) {
            return Err(JournalError::NotSuccessor {
                head: queue.submitted,
                found: record.tick,
            });
        }
        queue.submitted = record.tick;
        queue.pending.push((record, checkpoint));
        queue.since.get_or_insert_with(Instant::now);
        self.shared.changed.notify_all();
        Ok(())
    }

    /// The last tick known to be durable.
    pub fn durable_tick(&self) -> u64 {
        self.shared.queue().durable
    }

    /// Waits until every submitted tick is durable.
    pub fn flush(&self) -> Result<(), JournalError> {
        let mut queue = self.shared.queue();
        queue.flushing = true;
        self.shared.changed.notify_all();
        while queue.failed.is_none() && !queue.settled() {
            queue = self.shared.wait(queue);
        }
        queue.flushing = false;
        queue.check()
    }

    /// Flushes, then reads or changes the journal itself. `use_journal` must
    /// not append.
    pub fn with<T>(&self, use_journal: impl FnOnce(&mut Journal) -> T) -> Result<T, JournalError> {
        self.flush()?;
        let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(use_journal(&mut journal))
    }

    /// Flushes and gives the journal back.
    pub fn into_journal(mut self) -> Result<Journal, JournalError> {
        self.flush()?;
        self.stop();
        let journal = Arc::clone(&self.journal);
        drop(self);
        Arc::into_inner(journal)
            .map(|journal| journal.into_inner().unwrap_or_else(PoisonError::into_inner))
            .ok_or(JournalError::Locked)
    }

    fn stop(&mut self) {
        if let Some(writer) = self.writer.take() {
            self.shared.queue().stopping = true;
            self.shared.changed.notify_all();
            // A panic was already turned into a failure of the queue.
            let _ = writer.join();
        }
    }
}

impl Drop for GroupJournal {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::journal::JournalIdentity;

    struct Directory(PathBuf);

    impl Directory {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("causafera-group-{name}-{}", std::process::id()));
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
        checkpoint_interval: 64,
    };

    fn tick(tick: u64) -> JournalTick {
        JournalTick {
            tick,
            input_batch: [3; 32],
            continuation_root: [tick as u8; 32],
            compact_audit: [4; 32],
        }
    }

    fn started(directory: &Directory) -> GroupJournal {
        let journal = Journal::create(&directory.0, IDENTITY, tick(0)).expect("creates");
        GroupJournal::start(journal).expect("starts")
    }

    #[test]
    fn a_grouped_journal_records_the_chain_a_direct_one_does() {
        let grouped = Directory::new("grouped");
        let direct = Directory::new("direct");
        let writer = started(&grouped);
        let mut journal = Journal::create(&direct.0, IDENTITY, tick(0)).expect("creates");
        for number in 1..=100 {
            writer
                .submit(tick(number), number % 40 == 0)
                .expect("submits");
            journal
                .append(tick(number), number % 40 == 0)
                .expect("appends");
            assert!(number - writer.durable_tick() <= GROUP_TICKS as u64);
        }
        let head = writer.with(|journal| journal.head()).expect("flushes");
        assert_eq!(head, journal.head());
        assert_eq!(writer.durable_tick(), 100);
    }

    #[test]
    fn a_short_batch_is_written_without_being_asked() {
        let directory = Directory::new("delay");
        let writer = started(&directory);
        writer.submit(tick(1), false).expect("submits");
        let asked = Instant::now();
        while writer.durable_tick() < 1 {
            assert!(asked.elapsed() < Duration::from_secs(30), "never written");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_stalled_writer_holds_the_submitter_at_the_bound() {
        let directory = Directory::new("stalled");
        let writer = started(&directory);
        let bound = GROUP_TICKS as u64;
        let stalled = writer.journal.lock().expect("locks");
        for number in 1..=bound {
            writer.submit(tick(number), false).expect("submits");
        }
        std::thread::scope(|scope| {
            // Owned here, so that a failed assertion releases the writer.
            let stalled = stalled;
            let beyond = scope.spawn(|| writer.submit(tick(bound + 1), false));
            std::thread::sleep(GROUP_DELAY);
            assert!(!beyond.is_finished(), "the queue passed its bound");
            assert_eq!(writer.durable_tick(), 0);
            drop(stalled);
            beyond.join().expect("joins").expect("submits");
        });
        writer.flush().expect("flushes");
        assert_eq!(writer.durable_tick(), bound + 1);
    }

    #[test]
    fn dropping_writes_what_is_pending_and_frees_the_directory() {
        let directory = Directory::new("drop");
        let writer = started(&directory);
        for number in 1..=3 {
            writer.submit(tick(number), false).expect("submits");
        }
        drop(writer);
        let journal = Journal::open(&directory.0).expect("opens");
        assert_eq!(journal.head().record.tick, 3);
    }

    #[test]
    fn a_tick_that_does_not_follow_is_refused() {
        let directory = Directory::new("successor");
        let writer = started(&directory);
        assert_eq!(
            writer.submit(tick(2), false),
            Err(JournalError::NotSuccessor { head: 0, found: 2 })
        );
        writer.submit(tick(1), false).expect("submits");
        let journal = writer.into_journal().expect("returns");
        assert_eq!(journal.head().record.tick, 1);
    }
}
