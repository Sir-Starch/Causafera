//! The handle table must answer the mana anchor question exactly as a walk over
//! the whole causal history would, while keeping no parents at all.

use std::collections::{BTreeMap, BTreeSet};

use causafera_core::causal_address::{CausalAddressError, CausalHandleTable, EventAddressV1};
use causafera_types::TraceId;

fn address(ordinal: u32) -> EventAddressV1 {
    EventAddressV1 {
        completed_tick: 1,
        stable_producer_id: 1,
        operation_schema_id: 1,
        stable_subject_id: 1,
        operation_ordinal: ordinal,
        substage: 0,
    }
}

/// The reference answer: what V9 reads out of its retained history.
fn walks_to(parents: &BTreeMap<TraceId, Vec<TraceId>>, from: TraceId, anchor: TraceId) -> bool {
    let mut pending = vec![from];
    let mut visited = BTreeSet::new();
    while let Some(candidate) = pending.pop() {
        if candidate == anchor {
            return true;
        }
        if visited.insert(candidate) {
            pending.extend(parents[&candidate].iter().copied());
        }
    }
    false
}

struct Draws(u64);

impl Draws {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

#[test]
fn a_handle_resolves_to_its_address_and_follows_commit_order() {
    let mut table = CausalHandleTable::new();
    let first = table.commit(address(0), &[]).unwrap();
    let second = table.commit(address(1), &[first]).unwrap();
    // The history store numbers from zero; handles must match it.
    assert_eq!(first, TraceId::new(0));
    assert_eq!(second, TraceId::new(1));
    assert_eq!(table.address(first), Some(address(0)));
    assert_eq!(table.address(second), Some(address(1)));
    assert_eq!(table.address(TraceId::new(2)), None);
    assert_eq!(table.anchor(), None);
    assert!(!table.descends_from_anchor(second));
}

#[test]
fn anchor_descent_equals_the_walk_over_the_whole_history() {
    let mut descended = 0;
    let mut unrelated = 0;
    let mut moves = 0;
    for seed in 1..=200u64 {
        let mut draws = Draws(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut table = CausalHandleTable::new();
        let mut parents = BTreeMap::new();
        let mut handles = Vec::new();
        for ordinal in 0..120u32 {
            let mut causes = Vec::new();
            if !handles.is_empty() {
                for _ in 0..draws.below(3) {
                    // Mostly recent parents, so that chains through the anchor form.
                    let window = handles.len().min(8);
                    causes.push(handles[handles.len() - 1 - draws.below(window)]);
                }
            }
            let handle = table.commit(address(ordinal), &causes).unwrap();
            parents.insert(handle, causes);
            handles.push(handle);
            if draws.below(10) == 0 {
                table.move_anchor(handle).unwrap();
                moves += 1;
            }
            if let Some(anchor) = table.anchor() {
                for &candidate in &handles {
                    let expected = walks_to(&parents, candidate, anchor);
                    assert_eq!(
                        table.descends_from_anchor(candidate),
                        expected,
                        "seed {seed}, candidate {candidate:?}, anchor {anchor:?}"
                    );
                    if expected {
                        descended += 1;
                    } else {
                        unrelated += 1;
                    }
                }
            }
        }
    }
    assert!(moves > 100 && descended > 10_000 && unrelated > 10_000);
}

#[test]
fn an_anchor_that_already_has_a_child_is_refused() {
    // The child would not be marked, and the table has no parents to find it by.
    let mut table = CausalHandleTable::new();
    let first = table.commit(address(0), &[]).unwrap();
    let second = table.commit(address(1), &[first]).unwrap();
    assert_eq!(
        table.move_anchor(first),
        Err(CausalAddressError::AnchorHasDescendants)
    );
    assert_eq!(
        table.move_anchor(TraceId::new(9)),
        Err(CausalAddressError::UnknownHandle(9))
    );
    assert_eq!(table.anchor(), None);
    table.move_anchor(second).unwrap();
    assert_eq!(table.anchor(), Some(second));
}

#[test]
fn an_unknown_parent_is_refused_and_changes_nothing() {
    let mut table = CausalHandleTable::new();
    let first = table.commit(address(0), &[]).unwrap();
    assert_eq!(
        table.commit(address(1), &[first, TraceId::new(7)]),
        Err(CausalAddressError::UnknownHandle(7))
    );
    assert_eq!(table.len(), 1);
    // The refused event left no child behind, and did not use up a handle.
    table.move_anchor(first).unwrap();
    assert_eq!(table.commit(address(1), &[first]), Ok(TraceId::new(1)));
}

#[test]
fn retaining_the_live_handles_bounds_the_table() {
    let mut table = CausalHandleTable::new();
    let root = table.commit(address(0), &[]).unwrap();
    table.move_anchor(root).unwrap();
    let mut last = root;
    for ordinal in 1..1000 {
        last = table.commit(address(ordinal), &[last]).unwrap();
    }
    assert_eq!(
        table.retain([last, TraceId::new(5000)]),
        Err(CausalAddressError::UnknownHandle(5000))
    );
    assert_eq!(table.len(), 1000);

    table.retain([last]).unwrap();
    // The anchor is state of the table itself and survives unlisted.
    assert_eq!(table.len(), 2);
    assert_eq!(table.address(root), Some(address(0)));
    assert!(table.descends_from_anchor(last));
    let next = table.commit(address(1000), &[last]).unwrap();
    assert_eq!(next, TraceId::new(1000));
    assert!(table.descends_from_anchor(next));
    assert_eq!(
        table.commit(address(1001), &[TraceId::new(2)]),
        Err(CausalAddressError::UnknownHandle(2))
    );
}

#[test]
fn a_refused_tick_leaves_the_table_as_it_found_it() {
    let mut table = CausalHandleTable::new();
    let anchor = table.commit(address(0), &[]).unwrap();
    table.move_anchor(anchor).unwrap();
    let kept = table.commit(address(1), &[]).unwrap();
    let before = table.clone();

    table.begin().unwrap();
    // Everything a tick can do: cite an older entry, move the anchor to a new
    // one, and move it to an older one that nothing has cited.
    let child = table.commit(address(2), &[anchor]).unwrap();
    let next = table.commit(address(3), &[child]).unwrap();
    table.move_anchor(next).unwrap();
    table.move_anchor(kept).unwrap();
    assert_eq!(table.retain([next]), Err(CausalAddressError::Transaction));
    assert_eq!(table.begin(), Err(CausalAddressError::Transaction));
    table.rollback().unwrap();

    assert_eq!(table, before);
    // The refused handles are issued again, to whatever the retried tick commits.
    assert_eq!(table.commit(address(4), &[]), Ok(child));
    assert_eq!(table.rollback(), Err(CausalAddressError::Transaction));
}

#[test]
fn an_accepted_tick_keeps_what_it_did() {
    let mut table = CausalHandleTable::new();
    table.begin().unwrap();
    let first = table.commit(address(0), &[]).unwrap();
    table.move_anchor(first).unwrap();
    table.finish().unwrap();
    assert_eq!(table.anchor(), Some(first));
    assert_eq!(table.finish(), Err(CausalAddressError::Transaction));
}

#[test]
fn a_table_rebuilt_from_its_live_entries_answers_and_grows_the_same() {
    let mut table = CausalHandleTable::new();
    let root = table.commit(address(0), &[]).unwrap();
    let anchor = table.commit(address(1), &[root]).unwrap();
    table.move_anchor(anchor).unwrap();
    let child = table.commit(address(2), &[anchor]).unwrap();
    let outside = table.commit(address(3), &[root]).unwrap();

    // Only what is still referred to is persisted: `root` is dropped.
    let live = [anchor, child, outside];
    let entries = live.map(|handle| {
        (
            table.address(handle).unwrap(),
            table.descends_from_anchor(handle),
        )
    });
    let mut restored = CausalHandleTable::restore(entries, Some(0)).unwrap();
    assert_eq!(restored.len(), 3);
    assert_eq!(restored.anchor(), Some(TraceId::new(0)));
    for (new, old) in live.into_iter().enumerate() {
        let new = TraceId::new(new as u64);
        assert_eq!(restored.address(new), table.address(old));
        assert_eq!(
            restored.descends_from_anchor(new),
            table.descends_from_anchor(old)
        );
    }
    let from_child = restored.commit(address(4), &[TraceId::new(1)]).unwrap();
    let from_outside = restored.commit(address(5), &[TraceId::new(2)]).unwrap();
    assert_eq!(from_child, TraceId::new(3));
    assert!(restored.descends_from_anchor(from_child));
    assert!(!restored.descends_from_anchor(from_outside));
}

#[test]
fn a_table_is_not_rebuilt_from_entries_that_contradict_each_other() {
    assert_eq!(
        CausalHandleTable::restore([(address(0), false), (address(0), false)], None),
        Err(CausalAddressError::DuplicateEntry)
    );
    assert_eq!(
        CausalHandleTable::restore([(address(0), true)], None),
        Err(CausalAddressError::InvalidAnchor)
    );
    assert_eq!(
        CausalHandleTable::restore([(address(0), false)], Some(0)),
        Err(CausalAddressError::InvalidAnchor)
    );
    assert_eq!(
        CausalHandleTable::restore([(address(0), true)], Some(1)),
        Err(CausalAddressError::InvalidAnchor)
    );
}

#[test]
fn resolving_in_one_pass_answers_as_resolving_one_at_a_time() {
    let mut table = CausalHandleTable::new();
    let mut handles = vec![table.commit(address(0), &[]).unwrap()];
    for ordinal in 1..600 {
        // Two interleaved chains, so only one can descend from the anchor.
        let parents = match handles.len() {
            1 => Vec::new(),
            held => vec![handles[held - 2]],
        };
        handles.push(table.commit(address(ordinal), &parents).unwrap());
        if ordinal == 300 {
            table.move_anchor(handles[handles.len() - 1]).unwrap();
        }
    }
    // Gaps both shorter and longer than a walk steps over.
    let held: Vec<TraceId> = handles
        .iter()
        .copied()
        .filter(|handle| handle.raw() % 5 != 0 && !(200..260).contains(&handle.raw()))
        .collect();
    table.retain(held.iter().copied().rev()).unwrap();

    let sparse: Vec<TraceId> = held.iter().copied().step_by(37).collect();
    let ends = vec![held[0], held[held.len() - 2]];
    for asked in [held.clone(), sparse, ends, Vec::new()] {
        let mut answered = Vec::new();
        table
            .resolve_ascending(&asked, |handle, address, descends| {
                answered.push((handle, Some(address), descends));
            })
            .unwrap();
        let one_at_a_time: Vec<_> = asked
            .iter()
            .map(|&handle| {
                (
                    handle,
                    table.address(handle),
                    table.descends_from_anchor(handle),
                )
            })
            .collect();
        assert_eq!(answered, one_at_a_time);
        assert!(asked.len() < 2 || answered.iter().any(|(_, _, descends)| *descends));
    }

    for unknown in [0, 220, 5000] {
        assert_eq!(
            table.resolve_ascending(&[held[0], TraceId::new(unknown)], |_, _, _| {}),
            Err(CausalAddressError::UnknownHandle(unknown))
        );
    }
}

/// A table over handles issued elsewhere keeps their numbers and goes on after
/// them.
#[test]
fn a_sparse_table_keeps_the_handles_it_is_given() {
    let held = |raw| TraceId::new(raw);
    let mut table = CausalHandleTable::restore_sparse(
        [
            (held(3), address(0), false),
            (held(8), address(1), true),
            (held(9), address(2), false),
        ],
        20,
        Some(held(8)),
    )
    .unwrap();
    assert_eq!(table.len(), 3);
    assert_eq!(table.address(held(8)), Some(address(1)));
    assert_eq!(table.address(held(4)), None);
    assert_eq!(table.anchor(), Some(held(8)));
    assert!(table.descends_from_anchor(held(8)));
    assert!(!table.descends_from_anchor(held(9)));
    assert_eq!(table.next_handle(), 20);
    let next = table.commit(address(3), &[held(8)]).unwrap();
    assert_eq!(next, held(20));
    assert!(table.descends_from_anchor(next));

    let entry = |raw, ordinal| (held(raw), address(ordinal), false);
    for (entries, next, anchor) in [
        (vec![entry(5, 0), entry(5, 1)], 9, None),
        (vec![entry(5, 0), entry(4, 1)], 9, None),
        (vec![entry(5, 0)], 5, None),
        (vec![entry(5, 0), entry(6, 0)], 9, None),
        // An anchor must be held and marked as its own descendant.
        (vec![entry(5, 0)], 9, Some(held(5))),
        (vec![(held(5), address(0), true)], 9, Some(held(6))),
        (vec![(held(5), address(0), true)], 9, None),
    ] {
        assert!(
            CausalHandleTable::restore_sparse(entries.clone(), next, anchor).is_err(),
            "{entries:?} {next} {anchor:?}"
        );
    }
}

#[test]
fn retention_holds_across_widely_spread_handles() {
    let mut table = CausalHandleTable::new();
    let handles = (0..200_000_u32)
        .map(|ordinal| table.commit(address(ordinal), &[]).unwrap())
        .collect::<Vec<_>>();
    let kept = [199_999, 3, 65_536, 65_535, 140_000, 3].map(|at| handles[at]);
    table.retain(kept).unwrap();
    assert_eq!(table.len(), 5);
    for handle in kept {
        assert!(table.address(handle).is_some());
    }

    // Dropped, between and beyond: the smallest of them is named and nothing
    // is dropped. The first kept handle is not the first issued.
    for (absent, smallest) in [
        (vec![handles[150_000], handles[70_000]], 70_000),
        (vec![TraceId::new(900_000), handles[0]], 0),
        (vec![TraceId::new(900_000)], 900_000),
        (vec![handles[131_072]], 131_072),
    ] {
        let live = absent.into_iter().chain([handles[3]]);
        assert_eq!(
            table.retain(live),
            Err(CausalAddressError::UnknownHandle(smallest))
        );
        assert_eq!(table.len(), 5);
    }

    table.retain([]).unwrap();
    assert!(table.is_empty());
    table.retain([]).unwrap();
}

/// A mixed address: several producers, operations and ticks, and subjects whose
/// upper half differs.
fn mixed(number: u64) -> EventAddressV1 {
    EventAddressV1 {
        completed_tick: 1 + number / 50_000,
        stable_producer_id: 1 + (number % 3) as u32,
        operation_schema_id: 7 + (number % 5) as u32,
        stable_subject_id: ((number % 4) << 32) | number,
        operation_ordinal: (number % 11) as u32,
        substage: (number % 2) as u16,
    }
}

/// A million-cell world holds millions of handles, so what one costs is bounded
/// (plan D55).
#[test]
fn a_held_handle_costs_sixteen_bytes() {
    let mut table = CausalHandleTable::new();
    let handles: Vec<_> = (0..300_000_u64)
        .map(|number| table.commit(mixed(number), &[]).unwrap())
        .collect();
    let bound = |held: usize| held * 16 + (1 << 20) + (1 << 16);
    assert!(
        table.resident_bytes() <= bound(table.len()),
        "{} B for {} handles",
        table.resident_bytes(),
        table.len()
    );

    table.retain(handles.iter().copied().step_by(3)).unwrap();
    assert_eq!(table.len(), 100_000);
    assert!(
        table.resident_bytes() <= bound(table.len()),
        "{} B for {} handles",
        table.resident_bytes(),
        table.len()
    );
}

/// Commits, moves of the anchor, refused ticks and collections over far more
/// handles than any one piece of the table holds answer as a plain map does.
#[test]
fn a_large_table_answers_as_a_map_does() {
    let mut table = CausalHandleTable::new();
    let mut model = BTreeMap::<TraceId, EventAddressV1>::new();
    let mut parents = BTreeMap::<TraceId, Vec<TraceId>>::new();
    let mut draws = Draws(0x9E37_79B9);
    let mut anchor = None;
    let mut number = 0_u64;
    for round in 0..12 {
        let refused = round % 4 == 3;
        let before = table.clone();
        table.begin().unwrap();
        let mut made = Vec::new();
        let held: Vec<_> = model.keys().copied().collect();
        for step in 0..30_000 {
            let mut cited = Vec::new();
            if !held.is_empty() && draws.below(4) == 0 {
                cited.push(held[draws.below(held.len())]);
            }
            let handle = table.commit(mixed(number), &cited).unwrap();
            made.push((handle, mixed(number), cited));
            number += 1;
            if step == 20_000 {
                table.move_anchor(handle).unwrap();
                made.push((handle, mixed(number - 1), Vec::new()));
            }
        }
        if refused {
            table.rollback().unwrap();
            assert!(table == before, "round {round}");
            continue;
        }
        table.finish().unwrap();
        for (position, (handle, address, cited)) in made.into_iter().enumerate() {
            model.insert(handle, address);
            parents.entry(handle).or_insert(cited);
            if position == 20_000 {
                anchor = Some(handle);
            }
        }
        if round % 2 == 1 {
            let live: Vec<_> = model
                .keys()
                .copied()
                .filter(|_| draws.below(3) != 0)
                .collect();
            table.retain(live.iter().copied()).unwrap();
            let kept: BTreeSet<_> = live.into_iter().chain(anchor).collect();
            model.retain(|handle, _| kept.contains(handle));
        }
        assert_eq!(table.len(), model.len(), "round {round}");
        assert_eq!(table.anchor(), anchor, "round {round}");
        let ascending: Vec<_> = model.keys().copied().step_by(7).collect();
        let mut seen = 0;
        table
            .resolve_ascending(&ascending, |handle, address, descends| {
                assert_eq!(address, model[&handle]);
                assert_eq!(descends, table.descends_from_anchor(handle));
                seen += 1;
            })
            .unwrap();
        assert_eq!(seen, ascending.len());
        for (&handle, &address) in model.iter().step_by(997) {
            assert_eq!(table.address(handle), Some(address));
            assert_eq!(
                table.descends_from_anchor(handle),
                anchor.is_some_and(|anchor| walks_to(&parents, handle, anchor)),
                "round {round}"
            );
        }
    }
}
