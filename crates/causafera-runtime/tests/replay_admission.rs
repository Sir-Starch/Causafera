//! A replay holds a whole copy of the world, so one of them runs at a time for
//! each world: the others wait, and can be cancelled while they do.

use std::fs;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::mpsc::channel;

use causafera_core::cost_profile::Capture;
use causafera_runtime::{
    ActiveChunkShape, DurableSession, ExplanationQuery, ReplayStop, hydrology_benchmark_config,
};

const INTERVAL: u64 = 3;
const TICKS: u64 = 10;

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("causafera-admits-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn session(directory: &Directory) -> DurableSession {
    let config = hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true);
    let mut session = DurableSession::create(&directory.0, config, INTERVAL).unwrap();
    for _ in 0..TICKS {
        session.advance_tick().unwrap();
    }
    session
}

/// Answers `false` for a few askings and then `true`.
fn gives_up_after(mut askings: u32) -> impl FnMut() -> bool {
    move || {
        let cancelled = askings == 0;
        askings = askings.saturating_sub(1);
        cancelled
    }
}

#[test]
fn a_second_replay_waits_for_the_first_and_can_give_up() {
    let directory = Directory::new("waits");
    let session = session(&directory);
    let first = session.replay_job(2, 8).unwrap();
    let second = session.replay_job(2, 8).unwrap();
    let explained = session
        .explanation_job(ExplanationQuery::Thermal { batch: None })
        .unwrap();
    let (holding, held) = channel();
    let (release, released) = channel::<()>();

    let worker = std::thread::spawn(move || {
        first
            .run(&mut || false, &mut |_| {
                // Stays in the middle of its replay until it is told to go on.
                holding.send(()).ok();
                released.recv().ok();
                ControlFlow::Break(())
            })
            .unwrap()
    });
    held.recv().unwrap();

    let waited = second
        .run(&mut gives_up_after(3), &mut |_| {
            panic!("replayed beside another replay")
        })
        .unwrap();
    assert_eq!(waited.stop, ReplayStop::Cancelled);
    assert_eq!((waited.searched_through, waited.replayed_ticks), (None, 0));
    assert_eq!(explained.run(&mut gives_up_after(3)).unwrap(), None);
    let mut asked = gives_up_after(3);
    assert!(session.witnesses(5, &mut asked).unwrap().is_none());

    release.send(()).unwrap();
    worker.join().unwrap();
    // The place is free again.
    assert!(explained.run(&mut || false).unwrap().is_some());
}

#[test]
fn a_replay_asked_for_from_inside_a_replay_does_not_wait_for_it() {
    let directory = Directory::new("inside");
    let session = session(&directory);
    let mut inside = 0;
    let outcome = session
        .replay(2, 4, &mut || false, &mut |tick| {
            let told = session.witnesses(tick.tick, &mut || false).unwrap();
            inside += u64::from(told.is_some());
            ControlFlow::Continue(())
        })
        .unwrap();

    assert_eq!(outcome.stop, ReplayStop::Complete);
    assert_eq!(inside, 3);
}

/// The second of two jobs about one tick waits for the first and takes what it
/// kept, rather than replaying the tick again.
#[test]
fn a_tick_waited_for_is_not_replayed_a_second_time() {
    let directory = Directory::new("once");
    let session = session(&directory);
    let question = ExplanationQuery::Thermal { batch: None };
    let first = session.explanation_job(question).unwrap();
    let second = session.explanation_job(question).unwrap();
    let (holding, held) = channel();
    let (release, released) = channel::<()>();

    let worker = std::thread::spawn(move || {
        let mut told = false;
        first
            .run(&mut || {
                if !std::mem::replace(&mut told, true) {
                    holding.send(()).ok();
                    released.recv().ok();
                }
                false
            })
            .unwrap()
    });
    held.recv().unwrap();

    let capture = Capture::start().unwrap();
    let answered = second
        .run(&mut || {
            release.send(()).ok();
            false
        })
        .unwrap();
    let report = capture.finish().unwrap();

    assert_eq!(answered, worker.join().unwrap());
    // A replayed tick would have counted its cells here.
    assert_eq!(report.counters.get("hydrology.cells"), None);
}
