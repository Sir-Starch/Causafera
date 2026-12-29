//! What watching a durable V10 session costs: the nine-chunk conductive wet
//! recipe run for 100 ticks with nobody asking, and again with one runtime
//! summary queried and encoded after every tick.
//!
//! `v10_observer_overhead <empty directory> <rounds>`
//!
//! Each run is a new session below the directory, which should be on the disk
//! whose cost is meant to be counted. The two cases alternate which goes first.

use std::{error::Error, hint::black_box, path::Path, time::Instant};

use causafera_observer_api::{ObserverQuery, QueryKind};
use causafera_observer_wire::{ProtocolHandler, encode_query};
use causafera_runtime::{ActiveChunkShape, DurableSession, hydrology_benchmark_config};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const TICKS: u64 = 100;
/// The checkpoint interval of the command line.
const INTERVAL: u64 = 64;

/// Milliseconds for the ticks, the root they end at, and the answered bytes.
fn run(directory: &Path, watched: bool) -> Result<(f64, [u8; 32], usize)> {
    let config = hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true);
    let mut session = DurableSession::create(directory, config, INTERVAL)?;
    let mut answered = 0;
    let started = Instant::now();
    for tick in 0..TICKS {
        session.advance_tick()?;
        if watched {
            let summary = session.observer_scoped_summary()?;
            let mut handler = ProtocolHandler::new(session.current_time());
            handler.set_scoped_runtime_summary(&summary);
            let query = ObserverQuery {
                kind: QueryKind::ScopedRuntimeSummary,
                ..ObserverQuery::runtime_summary(tick)
            };
            let response = handler.handle_query(&encode_query(&query))?;
            answered += response.len();
            black_box(response);
        }
    }
    session.flush()?;
    let elapsed = started.elapsed().as_secs_f64() * 1_000.0;
    Ok((elapsed, session.continuation_root()?, answered))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [directory, rounds] = args.as_slice() else {
        return Err("usage: v10_observer_overhead <empty directory> <rounds>".into());
    };
    let rounds: usize = rounds.parse()?;
    if rounds == 0 {
        return Err("at least one round must run".into());
    }
    let mut samples = [Vec::new(), Vec::new()];
    let mut expected = None;
    let mut answered = 0;
    for round in 0..rounds {
        for turn in 0..2 {
            let watched = (round + turn) % 2 == 1;
            let path = Path::new(directory).join(format!("{round}-{turn}"));
            let (elapsed, root, bytes) = run(&path, watched)?;
            if *expected.get_or_insert(root) != root {
                return Err("watching changed the continuation root".into());
            }
            answered += bytes;
            samples[usize::from(watched)].push(elapsed);
        }
    }
    let medians = samples.map(|mut values| {
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    });
    println!(
        "{TICKS} ticks, {rounds} rounds: unwatched median {:.1} ms, watched median {:.1} ms, \
         overhead {:.1}%, {} bytes answered per watched run, roots equal",
        medians[0],
        medians[1],
        (medians[1] / medians[0] - 1.0) * 100.0,
        answered / rounds,
    );
    Ok(())
}
