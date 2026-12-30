//! What the historical queries of a long history cost (plan P11's query
//! workloads). One wet nine-chunk durable world of `ticks` ticks.
//!
//! `history_mix <empty directory> <ticks>`
//! `history_mix <directory> acknowledge`: over a history it already made, how
//! long taking a job from the session takes, which is what the owner waits for.
//!
//! Cold answers are taken with no replayed tick kept, so each rebuilds what it
//! needs from a checkpoint; a cached answer asks the same again with the cache
//! on. One JSON object per query, its samples in milliseconds.

use std::num::{NonZeroU64, NonZeroUsize};
use std::path::Path;
use std::time::Instant;

use causafera_core::EventAddressV1;
use causafera_runtime::{
    ActiveChunkShape, Durability, DurableSession, ExplanationQuery,
    HYDROLOGY_CONSERVATION_EVENT_KIND, QueryBudget, THERMAL_CONSERVATION_EVENT_KIND, Witness,
    hydrology_benchmark_config,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const CHECKPOINT_INTERVAL: u64 = 64;
const SAMPLES: u64 = 9;
const ACKNOWLEDGEMENTS: usize = 101;
/// The bytes of replayed ticks a session keeps unless told otherwise.
const CACHE: usize = 256 << 20;

fn budget(ticks: u64) -> QueryBudget {
    QueryBudget {
        ticks: NonZeroU64::new(ticks).expect("a positive budget"),
        results: NonZeroUsize::new(4_096).expect("a positive budget"),
    }
}

fn milliseconds(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1_000.0
}

fn witnesses(session: &DurableSession, tick: u64) -> Result<Vec<Witness>> {
    Ok(session
        .witnesses(tick, &mut || false)?
        .ok_or("cancelled")?
        .witnesses)
}

/// The last event of `tick` with causes, of `kind` if one is named.
fn event_at(session: &DurableSession, tick: u64, kind: Option<u64>) -> Result<EventAddressV1> {
    witnesses(session, tick)?
        .into_iter()
        .rev()
        .find(|held| !held.causes.is_empty() && kind.is_none_or(|kind| held.kind.raw() == kind))
        .map(|held| held.address)
        .ok_or_else(|| "no such event".into())
}

/// Times `ask` cold at each of [`SAMPLES`] ticks and then cached at the last.
/// `ask` says what it got, for the reader to see that it got something.
fn measure(
    session: &DurableSession,
    name: &str,
    at: impl Fn(u64) -> u64,
    mut ask: impl FnMut(&DurableSession, u64) -> Result<u64>,
) -> Result<()> {
    let mut cold = Vec::new();
    let mut got = 0;
    for sample in 0..SAMPLES {
        session.set_history_cache_limit(0);
        let tick = at(sample);
        let started = Instant::now();
        got = ask(session, tick)?;
        cold.push(milliseconds(started));
    }
    session.set_history_cache_limit(CACHE);
    let tick = at(SAMPLES - 1);
    ask(session, tick)?;
    let started = Instant::now();
    ask(session, tick)?;
    let cached = milliseconds(started);
    cold.sort_by(f64::total_cmp);
    println!(
        "{{\"query\":\"{name}\",\"got\":{got},\"cold_median_ms\":{:.1},\"cold_max_ms\":{:.1},\
         \"cached_ms\":{cached:.3}}}",
        cold[cold.len() / 2],
        cold[cold.len() - 1]
    );
    Ok(())
}

/// Takes each kind of job [`ACKNOWLEDGEMENTS`] times and reports the slowest.
fn acknowledge(directory: &Path) -> Result<()> {
    let session = DurableSession::open(directory)?;
    let head = session.current_time().raw();
    let report = |name: &str, take: &dyn Fn() -> Result<()>| -> Result<()> {
        let mut taken = Vec::new();
        for _ in 0..ACKNOWLEDGEMENTS {
            let started = Instant::now();
            take()?;
            taken.push(milliseconds(started));
        }
        taken.sort_by(f64::total_cmp);
        println!(
            "{{\"job\":\"{name}\",\"median_ms\":{:.3},\"max_ms\":{:.3}}}",
            taken[taken.len() / 2],
            taken[taken.len() - 1]
        );
        Ok(())
    };
    report("replay of a tick", &|| {
        session.replay_job(head, head)?;
        Ok(())
    })?;
    let explanations = [
        (
            "water explanation",
            ExplanationQuery::Water {
                scope: None,
                batch: None,
            },
        ),
        (
            "thermal explanation",
            ExplanationQuery::Thermal { batch: None },
        ),
    ];
    for (name, query) in explanations {
        report(name, &|| {
            session.explanation_job(query)?;
            Ok(())
        })?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [directory, ticks] = args.as_slice() else {
        return Err("usage: history_mix <directory> <ticks>".into());
    };
    if ticks == "acknowledge" {
        return acknowledge(Path::new(directory));
    }
    let ticks: u64 = ticks.parse()?;
    if ticks < 40 * CHECKPOINT_INTERVAL {
        return Err("a history this short has no far and early ticks".into());
    }
    let config = hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true);
    let mut session = DurableSession::create(Path::new(directory), config, CHECKPOINT_INTERVAL)?;
    session.set_durability(Durability::Group)?;
    for _ in 0..ticks {
        session.advance_tick()?;
    }
    session.flush()?;
    let session = session;

    // Checkpoints spread over the recent history.
    let checkpoint = |sample: u64| (ticks / CHECKPOINT_INTERVAL - 2 - sample) * CHECKPOINT_INTERVAL;
    let near = |sample| checkpoint(sample) + 1;
    let far = |sample| checkpoint(sample) + CHECKPOINT_INTERVAL - 1;
    let early = |sample| sample * CHECKPOINT_INTERVAL + 5;
    let whole = |session: &DurableSession, tick| Ok(witnesses(session, tick)?.len() as u64);

    measure(&session, "head tick", |_| ticks, whole)?;
    measure(&session, "one tick past a checkpoint", near, whole)?;
    measure(&session, "63 ticks past a checkpoint", far, whole)?;
    measure(&session, "early tick of the history", early, whole)?;
    for hops in [10, 100] {
        let name = format!("ancestry over {hops} ticks");
        measure(&session, &name, far, |session, tick| {
            let of = event_at(session, tick, None)?;
            let page = session.ancestry(of, budget(hops), &mut || false)?;
            Ok(page.events.len() as u64)
        })?;
    }
    for (name, kind) in [
        (
            "ancestry of a water balance",
            HYDROLOGY_CONSERVATION_EVENT_KIND,
        ),
        (
            "ancestry of a heat balance",
            THERMAL_CONSERVATION_EVENT_KIND,
        ),
    ] {
        measure(&session, name, far, |session, tick| {
            let of = event_at(session, tick, Some(kind))?;
            let page = session.ancestry(of, budget(10), &mut || false)?;
            Ok(page.events.len() as u64)
        })?;
    }
    measure(
        &session,
        "refused transfers of a tick",
        far,
        |session, tick| {
            let told = session.evidence(tick, &mut || false)?.ok_or("cancelled")?;
            let refused = told.evidence.hydrology_transfers.iter();
            Ok(refused.filter(|held| held.unaccepted.get() > 0).count() as u64)
        },
    )?;
    measure(
        &session,
        "water explanation at the head",
        |_| ticks,
        |session, _| {
            let asked = ExplanationQuery::Water {
                scope: None,
                batch: None,
            };
            let found = session.explanation_job(asked)?.run(&mut || false);
            // A batch of more than one evidence page is refused, after the replay.
            Ok(found.map_or(0, |report| u64::from(report.is_some())))
        },
    )?;
    // The descendants of an early event, asked over the whole history at once:
    // the budget decides how far one page gets.
    measure(
        &session,
        "descendant search, 64 ticks a page",
        early,
        |session, tick| {
            let of = event_at(session, tick, None)?;
            let page = session.children(of, budget(64), &mut || false)?;
            Ok(page.searched_through - of.completed_tick)
        },
    )?;
    Ok(())
}
