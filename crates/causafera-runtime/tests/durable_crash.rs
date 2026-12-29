//! A durable session stopped at every point where it writes.
//!
//! Each case runs the session in a child process that aborts, or gets an I/O
//! error, at one named failpoint, then opens the directory it left. The abort
//! keeps the operating system's cache, so these cases show that no order of
//! writes leaves a mixed state; they do not show what a power loss leaves.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use causafera_persistence::JournalError;
use causafera_runtime::{
    ActiveChunkShape, AuditTap, Durability, DurableSession, Runtime, RuntimeConfig, RuntimeError,
    hydrology_benchmark_config,
};

const DIRECTORY: &str = "CAUSAFERA_CRASH_DIRECTORY";
const FAILPOINT: &str = "CAUSAFERA_FAILPOINT";
const INTERVAL: u64 = 2;
/// Set in the child that commits in groups, with a checkpoint interval long
/// enough for a group to hold more than one tick.
const GROUPED: &str = "CAUSAFERA_CRASH_GROUPED";
const GROUPED_INTERVAL: u64 = 4;
const TICKS: u64 = 5;

const POINTS: &[&str] = &[
    "object.created",
    "object.written",
    "object.synced",
    "object.renamed",
    "objects.directory-synced",
    "manifest.created",
    "manifest.written",
    "manifest.synced",
    "manifest.renamed",
    "manifests.directory-synced",
    "journal.before-genesis",
    "journal.genesis-committed",
    "journal.before-commit",
    "journal.committed",
    "tick.computed",
    "tick.committed",
];

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("causafera-crash-{}-{name}", std::process::id()));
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

/// The roots of ticks `0..=TICKS + 1` of a session that was never stopped.
fn uninterrupted() -> Vec<[u8; 32]> {
    let mut runtime = Runtime::new_continuation(config(), AuditTap::None).unwrap();
    let mut roots = vec![runtime.continuation_root().unwrap()];
    for _ in 0..=TICKS {
        runtime.advance_tick().unwrap();
        roots.push(runtime.continuation_root().unwrap());
    }
    roots
}

/// What the child runs. Without its directory it is an empty test.
#[test]
fn child_process() {
    let Ok(directory) = std::env::var(DIRECTORY) else {
        return;
    };
    let grouped = std::env::var_os(GROUPED).is_some();
    let run = || -> Result<(), RuntimeError> {
        let interval = if grouped { GROUPED_INTERVAL } else { INTERVAL };
        let mut session = DurableSession::create(Path::new(&directory), config(), interval)?;
        if grouped {
            session.set_durability(Durability::Group)?;
        }
        println!("<ack 0>");
        for _ in 0..TICKS {
            session.advance_tick()?;
            println!("<ack {}>", session.durable_tick()?);
        }
        session.flush()?;
        println!("<ack {}>", session.durable_tick()?);
        Ok(())
    };
    match run() {
        Ok(()) => println!("<done>"),
        Err(_) => println!("<refused>"),
    }
}

struct Stopped {
    /// The last tick the child was told is committed.
    acknowledged: Option<u64>,
    /// The failpoint was not reached that many times.
    done: bool,
}

fn run_child(directory: &Path, failpoint: &str, grouped: bool) -> Stopped {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["child_process", "--exact", "--nocapture"])
        .env(DIRECTORY, directory)
        .env(FAILPOINT, failpoint);
    if grouped {
        command.env(GROUPED, "1");
    }
    let output = command.output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let acknowledged = text
        .split("<ack ")
        .skip(1)
        .filter_map(|rest| rest.split_once('>')?.0.parse().ok())
        .max();
    Stopped {
        acknowledged,
        done: text.contains("<done>"),
    }
}

/// The directory holds the last acknowledged tick or a later completed one,
/// exactly, and the session goes on from there. Committing every tick, at most
/// one tick can be recorded and not yet acknowledged.
fn check_left_behind(
    directory: &Path,
    stopped: &Stopped,
    roots: &[[u8; 32]],
    grouped: bool,
    case: &str,
) {
    let mut session = match DurableSession::open(directory) {
        Ok(session) => session,
        Err(RuntimeError::Journal(JournalError::Missing)) => {
            assert_eq!(stopped.acknowledged, None, "{case}: lost a commit");
            DurableSession::create(directory, config(), INTERVAL)
                .unwrap_or_else(|error| panic!("{case}: cannot recreate: {error}"))
        }
        Err(error) => panic!("{case}: {error}"),
    };
    let tick = session.current_time().raw();
    let acknowledged = stopped.acknowledged.unwrap_or(0);
    let latest = if grouped { TICKS } else { acknowledged + 1 };
    assert!(
        tick >= acknowledged && tick <= latest,
        "{case}: holds tick {tick}, acknowledged {acknowledged}"
    );
    let at = usize::try_from(tick).unwrap();
    assert_eq!(session.continuation_root().unwrap(), roots[at], "{case}");
    session.advance_tick().unwrap();
    assert_eq!(
        session.continuation_root().unwrap(),
        roots[at + 1],
        "{case}"
    );
}

fn every_point(action: &str, grouped: bool) {
    let roots = uninterrupted();
    for point in POINTS {
        let mut reached = false;
        // The early occurrences fall in genesis, the later ones in ticks.
        for occurrence in [1, 2, 3, 5, 8, 13, 21, 34, 55] {
            let case = format!("{point}@{occurrence}{action}");
            let directory = Directory::new(&format!("{case}-{grouped}"));
            let stopped = run_child(&directory.0, &case, grouped);
            if stopped.done {
                break;
            }
            reached = true;
            check_left_behind(&directory.0, &stopped, &roots, grouped, &case);
        }
        assert!(reached, "{point} is never reached");
    }
}

#[test]
fn a_killed_session_leaves_a_whole_tick() {
    every_point("", false);
}

#[test]
fn a_session_refused_by_the_disk_leaves_a_whole_tick() {
    every_point("!error", false);
}

#[test]
fn a_killed_grouping_session_leaves_a_whole_tick() {
    every_point("", true);
}

#[test]
fn a_grouping_session_refused_by_the_disk_leaves_a_whole_tick() {
    every_point("!error", true);
}
