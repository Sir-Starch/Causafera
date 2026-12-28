# P0b4 attribution closure

Short, bounded diagnostics for the last open P0 gates of the
[performance redesign plan](../../../../../plans/deterministic-simulation-performance-redesign.md):
SQL, digest and deep-copy attribution, unexplained wall time, and instrumentation overhead.
No simulation equation, identity, digest, persistence or protocol contract changed.

## Checkpoints

| Commit | Content |
| --- | --- |
| `c03c5ed` | SQL statement/row counters, digest counters, named deep copies, per-span heap bytes |
| `2655857` | published checkpoint count |
| `1384644` | bootstrap, save and teardown phase spans |
| `4b9dc12` | checkpoint and snapshot publication spans; source of the final matrix |
| `32ba51d` | open import and replay spans (its cache-construction span was misplaced) |
| `73177e4` | cache-construction span moved to the open path; source of the phase probe |

## Method

`measure.sh` runs one release child at a time, each under a 45-second budget. `native-before` is
built from the tree before P0b4 (`1aec63f` sources), `native-after` uses the System allocator with
the new hooks disabled, `counted` adds the counting allocator. The `source_sha` that
`native-before` reports is the working tree it ran in, not the source it was built from.

Unexplained time is the exclusive time of the container spans (`stage`, `runtime.tick`,
`hydrology.commit`, `bundle.open`, `bundle.save`) divided by the stage's wall time.

## Unexplained wall time (worst instrumented sample per stage)

| Stage | First pass `c03c5ed` | Second pass `1384644` | Final `4b9dc12` |
| --- | ---: | ---: | ---: |
| bootstrap | 87.6% | 12.31% | 0.29% |
| tick | 4.88% | 4.89% | 4.90% |
| save | 17.83% | 12.58% | 3.86% |
| open | 2.89% | 2.96% | 2.96% |
| shutdown | 100% | 0.01% | 0.01% |

The first two passes did not meet the 10% gate on short stages and are retained as such.

## Overhead, wet9, one tick, median of three (seconds)

| Mode | tick | save | open |
| --- | ---: | ---: | ---: |
| before P0b4 hooks, System | 5.838 | 1.752 | 6.122 |
| new hooks disabled, System | 5.908 | 1.804 | 6.254 |
| counting allocator, timers off | 5.884 | 1.799 | 6.265 |
| counting allocator, timers on | 5.983 | 1.822 | 6.423 |

Three samples on an uncontrolled CPU frequency are not a statistical overhead estimate. The disabled
hooks, including the always-registered SQLite trace callback, appear to cost about 1-3%.

## Observed costs (final matrix, wet9, three ticks)

| Stage | Seconds | Heap requested | SQL statements / rows | Digests / input |
| --- | ---: | ---: | ---: | ---: |
| tick 1 | 6.05 | 1.57 GB | 513,232 / 128,338 | 925,044 / 288 MB |
| tick 2 | 7.76 | 2.56 GB | 1,605,542 / 76,442 | 907,728 / 607 MB |
| tick 3 | 4.10 | 1.69 GB | 290,527 / 108,168 | 755,834 / 395 MB |
| save | 1.93 | 0.89 GB | 645,720 / 23 | 481,979 / 427 MB |
| open | 21.13 | 4.07 GB | 5,001,895 / 7,199,147 | 3,736,599 / 2,217 MB |

`reader.evidence` is 57-66% of ticks 1 and 3; tick 2 is led by `store.insert_indexes` and
`reader.evidence`; `reader.validate_indexed_frame` is 83% of open. Named deep copies are about
0.5% of tick time and 108-167 MB per tick. Off-CPU time (wall minus process CPU ticks) was at most
about 0.12 s in any stage longer than 0.5 s.

## Equivalence

Each case/tick has one distinct typed projection and digest set across every mode, including the
pre-hook binary. The three wet9 tick projections equal the P0b1 archive exactly.

## Limits

- Deep-copy attribution covers the named clone sites, not every `memcpy`; per-span heap bytes bound
  the rest of the heap traffic and include the collector's own small allocations.
- SQL counters cover statements and returned rows on the two catalog connections. SQLite's internal
  file I/O and WAL `fsync` stay inside the `store.*` spans.
- Saved-head reopen replays zero ticks, so `open.replay` is named but its cost is not sampled here;
  replayed work is ordinary tick execution.
- `perf` and `samply` are not installed; no sampling profile was taken.
- These probes do not replace the 36-process P0 matrix; its wet9/dry9 twelve-tick timeouts remain
  the failing performance receipt.

## Files

`summary.json`, `raw-reports.tar.gz`, `raw-SHA256SUMS.json` and `binaries.sha256` are the final
matrix; `first-pass-*` and `second-pass-*` are the earlier ones. `open-phase-probe*` is the
`73177e4` probe. `*.log.gz` are test, lint and audit logs.

## Validation

Recorded in the plan's Progress section. The audit source suite has 84 passes and 6 failures
(five need the unavailable `omo`, one rejects the installed Cargo digest), unchanged from P0a.
