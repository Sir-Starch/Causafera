//! A durable V10 world can be closed after any tick and go on as if it had not
//! been: the frontiers on both sides of the checkpoint intervals and of the
//! sizes a tick count is cut at, and a few picked from a fixed seed, in both
//! durability modes.

use std::collections::BTreeSet;
use std::fs;

use causafera_runtime::{
    ActiveChunkShape, AuditTap, Durability, DurableSession, Runtime, RuntimeConfig,
    hydrology_benchmark_config,
};

const INTERVAL: u64 = 8;
const LAST: u64 = 100;
const NAMED: [u64; 15] = [0, 1, 2, 3, 7, 8, 9, 31, 32, 33, 63, 64, 65, 99, LAST];
const PICKED: usize = 8;

fn config() -> RuntimeConfig {
    hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true)
}

/// The named frontiers and [`PICKED`] more drawn from a fixed linear
/// congruential sequence.
fn frontiers() -> BTreeSet<u64> {
    let mut frontiers = BTreeSet::from(NAMED);
    let mut state = 20_260_731_u64;
    while frontiers.len() < NAMED.len() + PICKED {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        frontiers.insert((state >> 33) % LAST);
    }
    frontiers
}

/// The continuation root after each tick of a world that was never closed.
fn uninterrupted() -> Vec<[u8; 32]> {
    let mut runtime = Runtime::new_continuation(config(), AuditTap::None).unwrap();
    let mut roots = vec![runtime.continuation_root().unwrap()];
    for _ in 0..LAST + 1 {
        runtime.advance_tick().unwrap();
        roots.push(runtime.continuation_root().unwrap());
    }
    roots
}

fn closed_at_every_frontier(durability: Durability, name: &str) {
    let roots = uninterrupted();
    let directory =
        std::env::temp_dir().join(format!("causafera-frontiers-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);

    let mut session = DurableSession::create(&directory, config(), INTERVAL).unwrap();
    session.set_durability(durability).unwrap();
    let mut at = 0;
    for frontier in frontiers() {
        for _ in at..frontier {
            session.advance_tick().unwrap();
        }
        at = frontier;
        session.flush().unwrap();
        drop(session);

        session = DurableSession::open(&directory).unwrap();
        session.set_durability(durability).unwrap();
        assert_eq!(session.current_time().raw(), frontier);
        assert_eq!(
            session.continuation_root().unwrap(),
            roots[frontier as usize],
            "reopened at {frontier}"
        );
    }
    session.advance_tick().unwrap();
    assert_eq!(
        session.continuation_root().unwrap(),
        roots[(LAST + 1) as usize],
        "advanced past every frontier"
    );
    drop(session);
    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_world_closed_at_each_frontier_goes_on_exactly() {
    closed_at_every_frontier(Durability::EveryTick, "every");
}

#[test]
fn a_grouping_world_closed_at_each_frontier_goes_on_exactly() {
    closed_at_every_frontier(Durability::Group, "group");
}
