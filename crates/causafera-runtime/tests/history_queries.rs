//! Queries over a durable session's history, checked against a run that kept
//! every witness.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::num::{NonZeroU64, NonZeroUsize};
use std::ops::ControlFlow;
use std::path::PathBuf;

use causafera_core::EventAddressV1;
use causafera_explanation::{
    ExplanationReport, MATERIAL_SURFACE_LOOP_WINDOW_SCHEMA, NumericClaimValue,
};
use causafera_observer_api::{ObserverQuery, QueryKind};
use causafera_observer_wire::{
    ConnectRequest, ProtocolHandler, encode_query, encode_scoped_explanation,
};
use causafera_runtime::{
    ActiveChunkShape, AddressedExplanation, AncestryPage, AncestryStop, AuditTap, ChildStop,
    DurableSession, EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1, EventLookup,
    ExperimentRecipeManaSource, ExperimentRecipeManaSourceRecipe,
    HYDROLOGY_CONSERVATION_EVENT_KIND, MAX_MATERIAL_SURFACE_TRANSITIONS, MaterialSurfaceId,
    QueryBudget, ReplayJob, ReplayStop, ReplayedTick, Runtime, RuntimeConfig, RuntimeError,
    THERMAL_CONSERVATION_EVENT_KIND, TerrainParticipation, Witness, hydrology_benchmark_config,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId, WaterVolume};

const INTERVAL: u64 = 3;
const TICKS: u64 = 10;

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("causafera-queries-{}-{name}", std::process::id()));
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

fn session(directory: &Directory) -> DurableSession {
    let mut session = DurableSession::create(&directory.0, config(), INTERVAL).unwrap();
    for _ in 0..TICKS {
        session.advance_tick().unwrap();
    }
    session
}

/// Every witness of every tick, from a run that was watched as it happened.
struct History(BTreeMap<EventAddressV1, Witness>);

impl History {
    fn watched() -> Self {
        let mut runtime = Runtime::new_continuation(config(), AuditTap::None).unwrap();
        let mut all = BTreeMap::new();
        for _ in 0..TICKS {
            for witness in runtime.advance_tick_witnessed().unwrap() {
                all.insert(witness.address, witness);
            }
        }
        Self(all)
    }

    fn children(&self, parent: EventAddressV1) -> Vec<Witness> {
        let mut children: Vec<_> = self
            .0
            .values()
            .filter(|witness| witness.causes.contains(&parent))
            .cloned()
            .collect();
        children.sort_by_key(|witness| (witness.address.completed_tick, witness.address));
        children
    }

    /// Parents worth asking about: the most cited, the longest cited across,
    /// one nothing cites, and one from genesis.
    fn parents_of_interest(&self) -> Vec<EventAddressV1> {
        let mut cited = BTreeMap::<EventAddressV1, (usize, u64)>::new();
        for witness in self.0.values() {
            for &cause in &witness.causes {
                let entry = cited.entry(cause).or_default();
                entry.0 += 1;
                entry.1 = entry
                    .1
                    .max(witness.address.completed_tick - cause.completed_tick);
            }
        }
        let witnessed = |address: &EventAddressV1| address.completed_tick > 0;
        let most = cited
            .iter()
            .filter(|(address, _)| witnessed(address))
            .max_by_key(|(_, (count, _))| *count)
            .unwrap();
        let farthest = cited
            .iter()
            .filter(|(address, _)| witnessed(address))
            .max_by_key(|(_, (_, span))| *span)
            .unwrap();
        let leaf = self
            .0
            .keys()
            .find(|address| !cited.contains_key(address))
            .unwrap();
        let genesis = cited.keys().find(|address| !witnessed(address)).unwrap();
        vec![*most.0, *farthest.0, *leaf, *genesis]
    }
}

fn budget(ticks: u64, results: usize) -> QueryBudget {
    QueryBudget {
        ticks: NonZeroU64::new(ticks).unwrap(),
        results: NonZeroUsize::new(results).unwrap(),
    }
}

/// Every page of a child search, checking that each claims no more than it read.
fn all_children(
    session: &DurableSession,
    parent: EventAddressV1,
    budget: QueryBudget,
) -> Vec<Witness> {
    let mut page = session.children(parent, budget, &mut || false).unwrap();
    let mut children = Vec::new();
    // A search that stops going forward must fail rather than run for ever.
    for _ in 0..1_000 {
        assert!(page.children.len() <= budget.results.get());
        assert_eq!(page.through, TICKS);
        children.extend(page.children);
        let Some(cursor) = page.next else {
            assert_eq!(page.stop, ChildStop::Complete);
            assert_eq!(page.searched_through, TICKS);
            return children;
        };
        assert_ne!(page.stop, ChildStop::Complete);
        assert!(page.searched_through < TICKS);
        page = session
            .more_children(&cursor, budget, &mut || false)
            .unwrap();
    }
    panic!("the search did not finish");
}

#[test]
fn an_event_is_found_by_its_address_at_the_commit_that_made_it() {
    let directory = Directory::new("lookup");
    let session = session(&directory);
    let history = History::watched();
    for witness in history.0.values().step_by(history.0.len() / 12) {
        let tick = witness.address.completed_tick;
        let committed = session.witnesses(tick, &mut || false).unwrap().unwrap();
        assert_eq!(
            session.event(witness.address, &mut || false).unwrap(),
            EventLookup::Found {
                witness: witness.clone(),
                commit_root: committed.commit_root,
            }
        );
    }

    let real = *history.0.keys().next().unwrap();
    let absent = EventAddressV1 {
        operation_ordinal: u32::MAX,
        ..real
    };
    assert_eq!(
        session.event(absent, &mut || false).unwrap(),
        EventLookup::Absent
    );
    for asked in [
        session
            .children(absent, budget(100, 10), &mut || false)
            .err(),
        session
            .parents(absent, budget(100, 10), &mut || false)
            .err(),
    ] {
        assert!(matches!(asked, Some(RuntimeError::NoSuchEvent { .. })));
    }
    let genesis = EventAddressV1 {
        completed_tick: 0,
        ..real
    };
    assert_eq!(
        session.event(genesis, &mut || false).unwrap(),
        EventLookup::Genesis
    );
    assert_eq!(
        session.event(real, &mut || true).unwrap(),
        EventLookup::Cancelled
    );
    let later = EventAddressV1 {
        completed_tick: TICKS + 1,
        ..real
    };
    assert!(matches!(
        session.event(later, &mut || false),
        Err(RuntimeError::NoSuchTick { .. })
    ));
}

#[test]
fn the_budget_changes_how_children_are_paged_and_not_which_they_are() {
    let directory = Directory::new("children");
    let session = session(&directory);
    let history = History::watched();
    let parents = history.parents_of_interest();
    assert!(history.children(parents[0]).len() > 3);
    assert!(history.children(parents[2]).is_empty());
    for parent in parents {
        let expected = history.children(parent);
        for budget in [budget(TICKS + 1, 100_000), budget(1, 100_000), budget(4, 3)] {
            assert_eq!(
                all_children(&session, parent, budget),
                expected,
                "{parent:?} {budget:?}"
            );
        }
    }
}

#[test]
fn a_child_search_answers_for_the_head_it_started_at() {
    let directory = Directory::new("pinned");
    let mut session = session(&directory);
    let history = History::watched();
    let parent = history.parents_of_interest()[1];
    let budget = budget(2, 100_000);
    let mut page = session.children(parent, budget, &mut || false).unwrap();
    let mut children = page.children.clone();
    for _ in 0..4 {
        session.advance_tick().unwrap();
    }
    for _ in 0..1_000 {
        let Some(cursor) = page.next else {
            break;
        };
        page = session
            .more_children(&cursor, budget, &mut || false)
            .unwrap();
        assert_eq!(page.through, TICKS);
        children.extend(page.children.clone());
    }
    assert_eq!(children, history.children(parent));
}

#[test]
fn a_cancelled_child_search_resumes_where_it_stopped() {
    let directory = Directory::new("cancel");
    let session = session(&directory);
    let history = History::watched();
    let parent = history.parents_of_interest()[1];
    let budget = budget(100, 100_000);
    let mut asked = 0;
    let first = session
        .children(parent, budget, &mut || {
            asked += 1;
            asked > 4
        })
        .unwrap();
    assert_eq!(first.stop, ChildStop::Cancelled);
    assert!(first.searched_through < TICKS);
    let rest = session
        .more_children(&first.next.unwrap(), budget, &mut || false)
        .unwrap();
    assert_eq!(rest.stop, ChildStop::Complete);
    let children: Vec<_> = first.children.into_iter().chain(rest.children).collect();
    assert_eq!(children, history.children(parent));
}

#[test]
fn a_cursor_of_another_history_is_refused() {
    let directory = Directory::new("cursor");
    let other = Directory::new("cursor-other");
    let first = session(&directory);
    let mut second = DurableSession::create(
        &other.0,
        hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true),
        INTERVAL,
    )
    .unwrap();
    for _ in 0..TICKS {
        second.advance_tick().unwrap();
    }
    let parent = History::watched().parents_of_interest()[1];
    let page = first
        .children(parent, budget(1, 10), &mut || false)
        .unwrap();
    assert!(matches!(
        second.more_children(&page.next.unwrap(), budget(1, 10), &mut || false),
        Err(RuntimeError::IncompatibleJournal(_))
    ));
}

#[test]
fn the_parents_an_answer_leaves_out_are_listed() {
    let directory = Directory::new("parents");
    let session = session(&directory);
    let history = History::watched();
    // The event whose causes span the most ticks.
    let child = history
        .0
        .values()
        .max_by_key(|witness| {
            let mut ticks: Vec<_> = witness.causes.iter().map(|c| c.completed_tick).collect();
            ticks.sort_unstable();
            ticks.dedup();
            ticks.retain(|&tick| tick > 0);
            ticks.len()
        })
        .unwrap();
    for ticks in [1, 100] {
        let parents = session
            .parents(child.address, budget(ticks, 100_000), &mut || false)
            .unwrap()
            .unwrap();
        assert_eq!(parents.event, *child);
        for witness in &parents.resolved {
            assert_eq!(history.0.get(&witness.address), Some(witness));
        }
        assert!(parents.genesis.iter().all(|a| a.completed_tick == 0));
        let mut listed: Vec<_> = parents
            .resolved
            .iter()
            .map(|witness| witness.address)
            .chain(parents.unresolved.iter().copied())
            .chain(parents.genesis.iter().copied())
            .collect();
        listed.sort_unstable();
        assert_eq!(listed, child.causes);
        if ticks > 1 {
            assert!(parents.unresolved.is_empty());
        }
    }
}

#[test]
fn history_that_cannot_be_read_is_an_error_and_not_an_empty_answer() {
    let directory = Directory::new("missing");
    let session = session(&directory);
    let parent = History::watched().parents_of_interest()[2];
    fs::remove_dir_all(directory.0.join("pages")).unwrap();
    assert!(
        session
            .children(parent, budget(100, 10), &mut || false)
            .is_err()
    );
    assert!(session.event(parent, &mut || false).is_err());
}

/// Every tick `replay` handed out, and why it stopped.
fn replayed(
    session: &DurableSession,
    from: u64,
    through: u64,
    stop_after: u64,
) -> (Vec<ReplayedTick>, ReplayStop, Option<u64>) {
    let mut ticks = Vec::new();
    let outcome = session
        .replay(from, through, &mut || false, &mut |tick| {
            let last = tick.tick;
            ticks.push(tick);
            if last == stop_after {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap();
    (ticks, outcome.stop, outcome.searched_through)
}

/// A range is replayed once from one checkpoint and says, for every tick, what
/// asking for that tick alone says.
#[test]
fn a_range_of_ticks_is_what_its_ticks_are_one_by_one() {
    let directory = Directory::new("range");
    let session = session(&directory);
    // Across every checkpoint interval, and from inside one to inside another.
    for (from, through) in [(1, TICKS), (2, 8), (TICKS, TICKS)] {
        let (ticks, stop, searched) = replayed(&session, from, through, u64::MAX);
        assert_eq!(stop, ReplayStop::Complete);
        assert_eq!(searched, Some(through));
        assert_eq!(
            ticks.iter().map(|tick| tick.tick).collect::<Vec<_>>(),
            (from..=through).collect::<Vec<_>>()
        );
        for tick in ticks {
            let witnesses = session
                .witnesses(tick.tick, &mut || false)
                .unwrap()
                .unwrap();
            let evidence = session.evidence(tick.tick, &mut || false).unwrap().unwrap();
            assert_eq!(tick.commit_root, witnesses.commit_root);
            assert_eq!(tick.witnesses, witnesses.witnesses, "tick {}", tick.tick);
            assert_eq!(tick.evidence, evidence.evidence, "tick {}", tick.tick);
        }
    }
}

#[test]
fn a_range_that_stops_early_says_how_far_it_went() {
    let directory = Directory::new("range-stops");
    let session = session(&directory);

    let (ticks, stop, searched) = replayed(&session, 2, 9, 5);
    assert_eq!(
        (ticks.len(), stop, searched),
        (4, ReplayStop::Stopped, Some(5))
    );
    // A visitor that stops at the last tick left nothing out.
    let (_, stop, _) = replayed(&session, 2, 9, 9);
    assert_eq!(stop, ReplayStop::Complete);

    let mut remaining = 5;
    let mut seen = Vec::new();
    let outcome = session
        .replay(
            4,
            TICKS,
            &mut || {
                if remaining == 0 {
                    return true;
                }
                remaining -= 1;
                false
            },
            &mut |tick| {
                seen.push(tick.tick);
                ControlFlow::Continue(())
            },
        )
        .unwrap();
    assert_eq!(outcome.stop, ReplayStop::Cancelled);
    assert_eq!(outcome.searched_through, seen.last().copied());
    assert!(!seen.is_empty() && seen.len() < 7, "{seen:?}");

    let outcome = session
        .replay(4, TICKS, &mut || true, &mut |_| ControlFlow::Continue(()))
        .unwrap();
    assert_eq!(
        (
            outcome.stop,
            outcome.searched_through,
            outcome.replayed_ticks
        ),
        (ReplayStop::Cancelled, None, 0)
    );

    for (from, through) in [(0, 3), (5, 4), (3, TICKS + 1)] {
        assert!(
            matches!(
                session.replay(from, through, &mut || false, &mut |_| {
                    ControlFlow::Continue(())
                }),
                Err(RuntimeError::NoSuchTick { .. })
            ),
            "{from}..={through}"
        );
    }
}

/// A job owns what it reads, so the session goes on committing while it runs
/// on another thread, and it answers for the range it was taken for.
#[test]
fn a_replay_job_runs_beside_a_session_that_keeps_going() {
    fn owned<T: Send + 'static>(value: T) -> T {
        value
    }
    let directory = Directory::new("job");
    let mut session = session(&directory);
    let job: ReplayJob = owned(session.replay_job(2, 8).unwrap());
    let worker = std::thread::spawn(move || {
        let mut ticks = Vec::new();
        let outcome = job
            .run(&mut || false, &mut |tick| {
                ticks.push(tick);
                ControlFlow::Continue(())
            })
            .unwrap();
        (ticks, outcome)
    });
    for _ in 0..4 {
        session.advance_tick().unwrap();
    }
    let (ticks, outcome) = worker.join().unwrap();

    assert_eq!(outcome.stop, ReplayStop::Complete);
    assert_eq!(ticks, replayed(&session, 2, 8, u64::MAX).0);
    for (from, through) in [(0, 3), (5, 4), (3, TICKS + 5)] {
        assert!(
            matches!(
                session.replay_job(from, through),
                Err(RuntimeError::NoSuchTick { .. })
            ),
            "{from}..={through}"
        );
    }
}

/// A tick that was replayed and verified once is answered from memory, with the
/// same facts.
#[test]
fn a_tick_asked_again_is_answered_without_replaying_it() {
    let directory = Directory::new("again");
    let session = session(&directory);

    let first = session.witnesses(8, &mut || false).unwrap().unwrap();
    assert!(first.replayed_ticks > 0);
    let again = session.witnesses(8, &mut || false).unwrap().unwrap();
    assert_eq!(again.replayed_ticks, 0);
    assert_eq!(again.commit_root, first.commit_root);
    assert_eq!(again.witnesses, first.witnesses);

    let evidence = session.evidence(8, &mut || false).unwrap().unwrap();
    assert_eq!(evidence.replayed_ticks, 0);
    assert_eq!(evidence.commit_root, first.commit_root);

    assert!(session.witnesses(8, &mut || true).unwrap().is_none());
    assert_eq!(
        session
            .event(first.witnesses[0].address, &mut || true)
            .unwrap(),
        EventLookup::Cancelled
    );
}

/// What is kept is bounded, the tick asked about longest ago goes first, and a
/// tick let go is replayed to the same answer.
#[test]
fn a_full_cache_lets_go_of_the_tick_asked_about_longest_ago() {
    let directory = Directory::new("bounded");
    let session = session(&directory);
    let ask = |tick| session.witnesses(tick, &mut || false).unwrap().unwrap();

    let early = ask(5);
    let late = ask(8);
    let both = session.history_cache_bytes();
    assert!(both > 0);

    ask(5);
    session.set_history_cache_limit(both - 1);
    assert!(session.history_cache_bytes() < both);
    assert_eq!(ask(5).replayed_ticks, 0);
    let again = ask(8);
    assert!(again.replayed_ticks > 0);
    assert_eq!(again.witnesses, late.witnesses);
    assert!(session.history_cache_bytes() < both);

    session.set_history_cache_limit(0);
    assert_eq!(session.history_cache_bytes(), 0);
    assert!(ask(5).replayed_ticks > 0);
    assert_eq!(ask(5).witnesses, early.witnesses);
    assert!(ask(5).replayed_ticks > 0);
}

/// Polling a durable session names the state by the root of its commit, and a
/// reopened one counts its activity from the checkpoint it replayed from.
#[test]
fn a_summary_carries_the_root_of_the_head_commit() {
    let directory = Directory::new("summary");
    let live = session(&directory);
    let mut runtime = Runtime::new_continuation(config(), AuditTap::None).unwrap();
    for _ in 0..TICKS {
        runtime.advance_tick().unwrap();
    }
    let root = runtime.continuation_root().unwrap();
    assert_eq!(live.continuation_root().unwrap(), root);
    let summary = live.observer_scoped_summary().unwrap();
    assert_eq!(summary.continuation_root, root);
    assert_eq!(summary.counted_from_tick, 0);
    drop(live);

    let opened = DurableSession::open(&directory.0).unwrap();
    let summary = opened.observer_scoped_summary().unwrap();
    assert_eq!(summary.continuation_root, root);
    assert_eq!(opened.continuation_root().unwrap(), root);
    assert_eq!(summary.counted_from_tick, TICKS / INTERVAL * INTERVAL);
}

/// The events behind `of`, itself included, and the genesis causes they reach.
fn ancestors(
    history: &History,
    of: EventAddressV1,
) -> (BTreeSet<EventAddressV1>, BTreeSet<EventAddressV1>) {
    let (mut events, mut genesis) = (BTreeSet::new(), BTreeSet::new());
    let mut wanted = vec![of];
    while let Some(address) = wanted.pop() {
        if address.completed_tick == 0 {
            genesis.insert(address);
        } else if events.insert(address) {
            wanted.extend_from_slice(&history.0[&address].causes);
        }
    }
    (events, genesis)
}

/// Every page of an ancestry, checked against the watched run.
fn walk_back(session: &DurableSession, history: &History, of: EventAddressV1, asked: QueryBudget) {
    let (events, genesis) = ancestors(history, of);
    let mut page: AncestryPage = session.ancestry(of, asked, &mut || false).unwrap();
    let (mut seen, mut ground) = (BTreeSet::new(), BTreeSet::new());
    let mut newest = of.completed_tick;
    for _ in 0..100_000 {
        assert!(page.events.len() <= asked.results.get());
        for witness in &page.events {
            assert_eq!(*witness, history.0[&witness.address]);
            assert!(seen.insert(witness.address), "an event was returned twice");
            assert!(witness.address.completed_tick <= newest, "newest first");
            newest = witness.address.completed_tick;
        }
        for &cause in &page.genesis {
            assert!(ground.insert(cause), "a genesis cause was returned twice");
        }
        assert!(page.legacy.is_empty() && page.unreachable.is_empty());
        let Some(cursor) = page.next.take() else {
            assert_eq!(page.stop, AncestryStop::Complete);
            assert_eq!(seen, events);
            assert_eq!(ground, genesis);
            return;
        };
        assert_ne!(page.stop, AncestryStop::Complete);
        page = session
            .more_ancestry(&cursor, asked, &mut || false)
            .unwrap();
    }
    panic!("the ancestry never ended");
}

#[test]
fn ancestry_pages_through_everything_behind_an_event() {
    let directory = Directory::new("ancestry");
    let session = session(&directory);
    let history = History::watched();
    // An event of the last tick with much behind it.
    let of = history
        .0
        .keys()
        .filter(|address| address.completed_tick == TICKS)
        .take(200)
        .copied()
        .max_by_key(|&address| ancestors(&history, address).0.len())
        .unwrap();
    let behind = ancestors(&history, of).0;
    let ticks: BTreeSet<_> = behind.iter().map(|held| held.completed_tick).collect();
    assert!(ticks.len() > INTERVAL as usize, "it crosses checkpoints");

    for asked in [
        budget(TICKS, 1 << 20),
        budget(1, 1 << 20),
        budget(TICKS, behind.len().div_ceil(40).max(1)),
        budget(2, 3),
    ] {
        walk_back(&session, &history, of, asked);
    }

    let cancelled = session
        .ancestry(of, budget(TICKS, 8), &mut || true)
        .unwrap();
    assert_eq!(cancelled.stop, AncestryStop::Cancelled);
    assert!(cancelled.events.is_empty());
    let resumed = cancelled.next.unwrap();
    assert!(
        !session
            .more_ancestry(&resumed, budget(TICKS, 8), &mut || false)
            .unwrap()
            .events
            .is_empty()
    );

    let elsewhere = Directory::new("ancestry-elsewhere");
    let mut other = DurableSession::create(&elsewhere.0, RuntimeConfig::new(7), INTERVAL).unwrap();
    for _ in 0..TICKS {
        other.advance_tick().unwrap();
    }
    assert!(matches!(
        other.more_ancestry(&resumed, budget(1, 1), &mut || false),
        Err(RuntimeError::IncompatibleJournal(_))
    ));
}

/// Every claim, without what it cites.
fn claimed(report: &ExplanationReport) -> Vec<String> {
    report
        .frames
        .iter()
        .flat_map(|frame| &frame.claims)
        .map(|claim| {
            format!(
                "{:?} {:?} {:?} {:?}",
                claim.schema, claim.value, claim.confidence, claim.comparison
            )
        })
        .collect()
}

/// The same claims as V9's, citing exactly the listed events, each of which
/// the history knows.
fn assert_explains(
    session: &DurableSession,
    found: &AddressedExplanation,
    expected: &ExplanationReport,
) {
    assert_eq!(claimed(&found.report), claimed(expected));
    assert!(!claimed(&found.report).is_empty());
    assert_cites(session, found);
}

/// The evidence is exactly the listed events, each of which the history knows,
/// and the protocol takes the answer as it is.
fn assert_cites(session: &DurableSession, found: &AddressedExplanation) {
    encode_scoped_explanation(&found.report, &found.event_references()).unwrap();
    assert!(found.events.windows(2).all(|pair| pair[0] < pair[1]));
    let cited: BTreeSet<u64> = found
        .report
        .frames
        .iter()
        .flat_map(|frame| &frame.claims)
        .flat_map(|claim| &claim.evidence_traces)
        .map(|trace| trace.raw())
        .collect();
    // Positions count from one and every listed event is cited.
    assert_eq!(cited, (1..=found.events.len() as u64).collect());
    for &address in &found.events {
        assert!(matches!(
            session.event(address, &mut || false).unwrap(),
            EventLookup::Found { .. } | EventLookup::Genesis
        ));
    }
}

#[test]
fn a_v10_session_explains_its_water_as_v9_does() {
    let directory = Directory::new("water");
    let session = session(&directory);
    let mut legacy = Runtime::new(config()).unwrap();
    legacy.run_ticks(TICKS).unwrap();
    let chunk = ChartChunkCoord::new(SpatialChartId::new(1), ChunkCoord::new(0, 0, 0));

    for scope in [None, Some(chunk)] {
        let expected = legacy.observer_hydrology_explanation(scope).unwrap();
        let found = session
            .hydrology_explanation(scope, &mut || false)
            .unwrap()
            .unwrap();
        assert_explains(&session, &found, &expected);
    }
    assert_eq!(
        session.hydrology_explanation(None, &mut || true).unwrap(),
        None
    );
}

#[test]
fn a_v10_session_explains_its_heat_and_its_founding_as_v9_does() {
    let directory = Directory::new("heat");
    let session = session(&directory);
    let mut legacy = Runtime::new(config()).unwrap();
    legacy.run_ticks(TICKS).unwrap();

    let heat = session
        .thermal_conservation_explanation(&mut || false)
        .unwrap()
        .unwrap();
    assert_explains(
        &session,
        &heat,
        &legacy.observer_thermal_conservation_explanation().unwrap(),
    );
    assert_eq!(
        session
            .thermal_conservation_explanation(&mut || true)
            .unwrap(),
        None
    );

    assert_explains(
        &session,
        &session.bootstrap_record_explanation().unwrap(),
        &legacy.observer_bootstrap_record_explanation().unwrap(),
    );
}

/// INV-007 for a V10 session: a client's locale has no part in what it is told
/// or in what the world does next.
#[test]
fn a_v10_session_is_the_same_under_every_observer_locale() {
    let told: Vec<_> = ["en-US", "ru-RU", "zh-Hans", "de-DE", "es-ES"]
        .into_iter()
        .map(|locale| {
            let directory = Directory::new(locale);
            let mut session = session(&directory);
            let found = session
                .hydrology_explanation(None, &mut || false)
                .unwrap()
                .unwrap();
            let mut handler = ProtocolHandler::for_continuation(session.current_time());
            handler
                .negotiate(&ConnectRequest {
                    supported_versions: vec![1],
                    locale: locale.into(),
                })
                .unwrap();
            handler
                .set_scoped_explanation(&found.report, &found.event_references())
                .unwrap();
            let query = ObserverQuery {
                kind: QueryKind::ScopedExplanation,
                ..ObserverQuery::world_chunks(1)
            };
            let answer = handler.handle_query(&encode_query(&query)).unwrap();
            session.advance_tick().unwrap();
            (answer, session.continuation_root().unwrap())
        })
        .collect();

    assert_eq!(told.len(), 5);
    assert!(told.windows(2).all(|pair| pair[0] == pair[1]));
}

/// An actor beside a surface, and a mana field that moves at the least change.
fn contact_config(seed: u64, actors: u8, population: u64) -> RuntimeConfig {
    let mut config = RuntimeConfig::new(seed);
    config.actor_count = actors;
    config.sensor_count = 1;
    config.bootstrap_population = population;
    config.mana_parameters.effect_threshold = 1;
    config.mana_parameters.effect_hysteresis = 0;
    config
}

/// One bounded mana source over a surface, with nothing else feeding the field.
fn source_config(seed: u64) -> RuntimeConfig {
    let mut config = contact_config(seed, 1, 8);
    config.mana_parameters.diffusion = 0;
    config.mana_parameters.decay = 0;
    config.terrain_participation = TerrainParticipation::Inert;
    config.experiment_recipe_mana_sources = ExperimentRecipeManaSourceRecipe {
        records: vec![ExperimentRecipeManaSource {
            source_record_id: 1,
            enabled: true,
            scheduled_tick: 2,
            target_chunk: ChartChunkCoord::new(config.chart_id, ChunkCoord::new(0, 0, 0)),
            cell_index: 0,
            amount: 3,
            per_record_maximum: 10,
            policy_schema_id: EXPERIMENT_RECIPE_MANA_SOURCE_POLICY_SCHEMA_V1,
        }],
        recipe_budget: 3,
    };
    config
}

/// Where the observation the report describes began, which is then zeroed.
fn window_start(report: &mut ExplanationReport) -> i64 {
    let mut began = None;
    for claim in report.frames.iter_mut().flat_map(|frame| &mut frame.claims) {
        if claim.schema == MATERIAL_SURFACE_LOOP_WINDOW_SCHEMA
            && let NumericClaimValue::Range { start, .. } = &mut claim.value
        {
            began = Some(std::mem::take(start));
        }
    }
    began.unwrap()
}

#[test]
fn a_v10_session_explains_its_surfaces_as_v9_does() {
    // No contact at all, a few contacts, and more than one window of them.
    for (name, config, ticks) in [
        ("untouched", config(), TICKS),
        ("touched", contact_config(981, 1, 8), 4),
        ("sourced", source_config(985), 4),
        ("crowded", contact_config(984, 16, 64), 140),
    ] {
        let directory = Directory::new(name);
        let mut session = DurableSession::create(&directory.0, config.clone(), INTERVAL).unwrap();
        for _ in 0..ticks {
            session.advance_tick().unwrap();
        }
        let mut legacy = Runtime::new(config).unwrap();
        legacy.run_ticks(ticks).unwrap();

        // The session that founded its world still holds the window V9 holds,
        // and answers as V9 does, without replaying.
        let found = session
            .material_surface_loop_explanation(None, &mut || false)
            .unwrap()
            .unwrap();
        let mut expected = legacy.observer_material_surface_loop_explanation().unwrap();
        assert_explains(&session, &found, &expected);
        // Asked for by name, the same surface.
        let surface = legacy.export_snapshot().unwrap().material_surfaces.records[0].id;
        let named_expected = legacy
            .observer_material_surface_loop_explanation_for_surface(surface)
            .unwrap();
        let named = session
            .material_surface_loop_explanation(Some(surface), &mut || false)
            .unwrap()
            .unwrap();
        assert_explains(&session, &named, &named_expected);

        // A resumed session holds no window and replays one.
        drop(session);
        let session = DurableSession::open(&directory.0).unwrap();
        let found = session
            .material_surface_loop_explanation(None, &mut || false)
            .unwrap()
            .unwrap();
        if name == "crowded" {
            // V9 still holds mana transitions older than the replayed window,
            // so only where the observation began differs.
            let began = window_start(&mut expected);
            let seen = window_start(&mut found.report.clone());
            assert!(began < seen, "{began} {seen}");
            // V10's began inside the last span of ticks.
            assert!(seen > (ticks - MAX_MATERIAL_SURFACE_TRANSITIONS as u64) as i64);
            let mut found = found.clone();
            window_start(&mut found.report);
            assert_explains(&session, &found, &expected);
        } else {
            assert_explains(&session, &found, &expected);
            let named = session
                .material_surface_loop_explanation(Some(surface), &mut || false)
                .unwrap()
                .unwrap();
            assert_explains(&session, &named, &named_expected);
        }
        assert_eq!(
            session
                .material_surface_loop_explanation(None, &mut || true)
                .unwrap(),
            None,
            "{name}"
        );
    }
}

#[test]
fn a_v10_session_explains_a_surface_s_heat_as_v9_does() {
    let directory = Directory::new("surface-heat");
    let session = session(&directory);
    let mut legacy = Runtime::new(config()).unwrap();
    legacy.run_ticks(TICKS).unwrap();
    let surfaces = legacy.export_snapshot().unwrap().material_surfaces;
    let surface = surfaces.records[0].id;

    let found = session
        .material_surface_thermal_explanation(surface, &mut || false)
        .unwrap()
        .unwrap();
    assert_explains(
        &session,
        &found,
        &legacy
            .observer_material_surface_thermal_explanation_for_surface(surface)
            .unwrap(),
    );

    // An exchange of an earlier tick, named by its own event.
    let then = surfaces
        .thermal_transitions
        .iter()
        .find(|transition| transition.id == surface && transition.occurred_at.raw() == 3)
        .unwrap();
    let address = session
        .evidence(3, &mut || false)
        .unwrap()
        .unwrap()
        .evidence
        .material_exchanges
        .iter()
        .find(|exchange| exchange.id == surface)
        .unwrap()
        .transition;
    let found = session
        .material_surface_thermal_explanation_for_event(surface, address, &mut || false)
        .unwrap()
        .unwrap();
    assert_explains(
        &session,
        &found,
        &legacy
            .observer_material_surface_thermal_explanation_for_trace(surface, then.transition_trace)
            .unwrap(),
    );

    let elsewhere = MaterialSurfaceId {
        cell_index: surface.cell_index + 1,
        ..surface
    };
    assert!(
        session
            .material_surface_thermal_explanation(elsewhere, &mut || false)
            .is_err()
    );
}

/// The event of `kind` among the witnesses of `tick`.
fn event_of(session: &DurableSession, tick: u64, kind: u64) -> EventAddressV1 {
    session
        .witnesses(tick, &mut || false)
        .unwrap()
        .unwrap()
        .witnesses
        .iter()
        .find(|witness| witness.kind.raw() == kind)
        .unwrap()
        .address
}

/// Water that only the forcing moves, over one cell: a batch of few transfers.
fn sparse_config() -> RuntimeConfig {
    let mut config = config();
    let parameters = config.hydrology.bootstrap_parameters.as_mut().unwrap();
    parameters.initial_surface = WaterVolume::ZERO;
    parameters.initial_soil = WaterVolume::ZERO;
    parameters.initial_groundwater = WaterVolume::ZERO;
    parameters.infiltration_rate_mm_per_second = 0;
    parameters.baseflow_threshold = WaterVolume::ZERO;
    parameters.baseflow_fraction_num = 0;
    parameters.base_surface_transmissivity_mm3_per_second = 0;
    parameters.base_groundwater_transmissivity_mm3_per_second = 0;
    parameters.conveyance_initial_storage = WaterVolume::ZERO;
    parameters.conveyance_inlet_capacity_per_tick = WaterVolume::ZERO;
    config.hydrology.forcing_schedule[0].targets.truncate(1);
    config
}

#[test]
fn a_v10_session_explains_an_earlier_batch_as_v9_does() {
    // Few enough transfers that V9 reads a whole batch of them.
    let small = sparse_config();
    let directory = Directory::new("batches");
    let mut session = DurableSession::create(&directory.0, small.clone(), INTERVAL).unwrap();
    for _ in 0..TICKS {
        session.advance_tick().unwrap();
    }
    let mut legacy = Runtime::new(small).unwrap();
    legacy.run_ticks(TICKS).unwrap();
    let traces = |kind: u64| {
        legacy
            .export_snapshot_with_full_history()
            .unwrap()
            .traces
            .events
            .iter()
            .filter(|event| event.kind.raw() == kind && event.time.raw() == 3)
            .map(|event| event.trace_id)
            .collect::<Vec<_>>()
    };

    let heat = session
        .thermal_conservation_explanation_for_batch(
            event_of(&session, 3, THERMAL_CONSERVATION_EVENT_KIND),
            &mut || false,
        )
        .unwrap()
        .unwrap();
    assert_explains(
        &session,
        &heat,
        &legacy
            .observer_thermal_conservation_explanation_for_trace(
                traces(THERMAL_CONSERVATION_EVENT_KIND)[0],
            )
            .unwrap(),
    );

    let water = session
        .hydrology_explanation_for_batch(
            event_of(&session, 3, HYDROLOGY_CONSERVATION_EVENT_KIND),
            None,
            &mut || false,
        )
        .unwrap()
        .unwrap();
    assert_explains(
        &session,
        &water,
        &legacy
            .observer_hydrology_explanation_for_batch(
                traces(HYDROLOGY_CONSERVATION_EVENT_KIND)[0],
                None,
            )
            .unwrap(),
    );
}

#[test]
fn a_v10_session_refuses_a_batch_it_could_only_explain_in_part() {
    let directory = Directory::new("partial-batch");
    let session = session(&directory);
    assert!(matches!(
        session.hydrology_explanation_for_batch(
            event_of(&session, 3, HYDROLOGY_CONSERVATION_EVENT_KIND),
            None,
            &mut || false,
        ),
        Err(RuntimeError::HistoryQueryPartial { .. })
    ));
}

#[test]
fn the_witnesses_of_a_tick_are_read_a_page_at_a_time() {
    let directory = Directory::new("witness-pages");
    let session = session(&directory);
    let whole = session.witnesses(3, &mut || false).unwrap().unwrap();
    let limit = NonZeroUsize::new(whole.witnesses.len() / 3).unwrap();

    let mut read = Vec::new();
    let mut after = None;
    loop {
        let page = session
            .witness_page(3, after, limit, &mut || false)
            .unwrap()
            .unwrap();
        assert_eq!(page.commit_root, whole.commit_root);
        assert_eq!(page.total, whole.witnesses.len());
        assert!(page.witnesses.len() <= limit.get());
        // The tick is kept, so no page replays it again.
        assert_eq!(page.replayed_ticks, 0);
        read.extend(page.witnesses);
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(read, whole.witnesses);

    let elsewhere = session.witnesses(4, &mut || false).unwrap().unwrap();
    assert!(
        session
            .witness_page(3, Some(elsewhere.witnesses[0].address), limit, &mut || {
                false
            })
            .is_err()
    );
    assert_eq!(
        session.witness_page(3, None, limit, &mut || true).unwrap(),
        None
    );
}
