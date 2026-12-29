# Performance redesign execution evidence

The canonical [plan](../../../../plans/deterministic-simulation-performance-redesign.md) is active.
P0a is the profiling/harness checkpoint. The subsequently authorized
[full bounded matrix](p0-matrix-20261115/README.md) completed 27 samples and retained nine timeouts,
with exact agreement across 160 recorded tick projections.
[P0b1](p0b1-attribution/README.md) further attributes DAG and evidence validation and records
additional exact legacy-equivalence checks, including the timed-out probe.
[P0b2a](p0b2a-substage-oracles/README.md) pins explicit numerical values for all nine hydrology
substages and records the legacy coarse-forcing rejection as TODO-HYDRO-005.
[P0b2b](p0b2b-continuation-oracles/README.md) adds twelve-tick wet/populated typed continuation
goldens and real save/open/future equivalence.
[P0b3](p0b3-allocator-controls/README.md) adds a true System-allocator control and nine short,
exact probes with explicit unavailable metrics. **P0 is not complete** and these samples do not satisfy
its statistical, attribution or semantic-oracle exit gate. No V10 contract/default is implemented.

[P8d](p8d-scale/README.md) reads the V10 engine on up to 1,048,576 cells, its growth shape and the
cost of opening an old history.

## Reproduction

From the repository root:

```sh
cargo build --offline --release -p causafera-runtime --example simulation_cost
target/release/examples/simulation_cost baseline --case wet9 --ticks 3 --repetitions 1 --budget-seconds 45 --output target/performance-redesign-p0a-wet9
target/release/examples/simulation_cost baseline --case wet9 --ticks 3 --repetitions 1 --budget-seconds 45 --profile false --output target/performance-redesign-p0a-wet9-control
```

Output directories must be new. The default campaign uses three repetitions; this initial smoke
pair deliberately uses one. Each child receives its own 45-second **whole-process** budget,
including bootstrap, per-tick oracle extraction, save, shutdown and reopen. A budget expiration
kills and reaps the child, retains its partial NDJSON/stderr/bundle, reports `timeout`, and makes
the campaign exit unsuccessfully. `stage_start` identifies a stage interrupted before its result.
A successful status requires successful child exit. Reports never treat partial ticks as complete.
The timeout supervisor also has direct success/error/partial-output tests.

Bundle output remains under `target/` on `/data`, not tmpfs. No existing archive is opened or changed.
Canonical evidence contains reports only, not a second copy of the generated 425 MB world.
The original saved archive remains available separately at the path named by the plan.

## Initial diagnostic pair (2026-11-15)

Both workers completed with exit 0, zero residual at each tick, equal saved/reopened snapshots,
zero replayed ticks, and a 425,444,485-byte logical bundle. The timer-enabled and timer-disabled
workers produced **identical per-tick typed water values, source anchors, digests and reported
thermal/mana quantities**. This does not inventory every continuation field or prove every substage.

| Stage, seconds | Timers enabled | Timers disabled |
| --- | ---: | ---: |
| Bootstrap including genesis save | 0.111794 | 0.121390 |
| Tick 1 | 6.243884 | 6.068861 |
| Tick 2 | 8.175050 | 8.335546 |
| Tick 3 including scheduled forcing | 4.158811 | 4.160367 |
| Three tick calls combined | 18.577745 | 18.564774 |
| Explicit save | 2.055792 | 2.174199 |
| Shutdown before reopen | 0.049519 | 0.047201 |
| Saved-head reopen | 20.819501 | 20.394801 |
| Supervised whole process | 41.738844 | 41.438621 |

These are raw observations from one process per mode, not speedups, confidence intervals or tail
latencies. Both modes use the counting allocator, so the pair measures timer/counter collection
overhead under that allocator; it does **not** isolate the allocator wrapper's overhead.
A short Clippy invocation overlapped the profiled worker's start. CPU frequency, background load
and filesystem cache were uncontrolled. This pair is harness validation, not a reference benchmark.

Example attributed costs in the profiled worker:

- Tick 1: `reader.evidence` exclusive wall time 3.971 s across 384,849 calls.
- Tick 2: `store.insert_indexes` exclusive wall time 2.847 s across two invocations;
  `reader.evidence` 2.383 s across 229,227 calls.
- Tick 3: `reader.evidence` 2.296 s across 217,707 calls.

Inclusive and exclusive times are separate in every stage report. Do not sum inclusive child and
parent timings. The `legacy.hydrology.*` timers include receipt/event work still entangled with
arithmetic; they are **not** an arithmetic-only solver profile. `hydrology.commit` still has
0.801 s exclusive/unclassified time in tick 3 (>10% of that tick), so profiling closure is not
claimed. Those were P0a observations: later DAG attribution and numerical/continuation oracles are linked
above. Missing clone/hash/SQL coverage and profiling closure remain P0 work. Counts named `store.record_index_rows` cover the five record
index tables only; catalog generations/frames/segments and SELECT statements are not included.
`history.frame_hash_bytes` covers frame integrity hashes, not every hash in the engine.

## Artifacts and measurement boundaries

Each `p0a-wet9*/` directory contains:

- `metadata.json`: command, baseline SHA, working-tree status, Rust/profile/lockfile, CPU, affinity
  and filesystem. The source SHA is the pre-checkpoint `e0a35b9`, not a claimed clean build.
- `tracked.diff.gz`: losslessly compressed tracked dirty source at sample time; `source-blake3.txt`: length-prefixed hash of
  tracked and untracked file paths/content excluding canonical performance evidence. Documentation
  and test paths are included, so later progress edits change this hash without changing the binary.
- `sample-0.ndjson`: full raw stage samples, typed water arrays/anchors and correctness results.
- `sample-0.stderr`: empty for these successful workers.
- `status-0.json`: supervisor status, elapsed wall time, report BLAKE3 and original bundle location.

Stage wall time wraps the real production call. Process CPU uses `/proc/self/stat` (all threads,
quantized by `CLK_TCK`, recorded in worker metadata), not thread-self CPU. Span collection is local
to the calling thread; future parallel workers need separate captures. RSS/peak RSS use `/proc`.
Heap bytes are requested allocation/reallocation bytes, not physical memory or copied bytes.
Allocator deltas include the small CPU-probe allocations around the call. Process peak heap/RSS
also include untimed oracle extraction/cloning and output serialization. Reports do not substitute
these peaks for a final production-only memory acceptance measurement.

## P0a change inventory

| Files | Why |
| --- | --- |
| `PLANS.md`; `plans/deterministic-simulation-performance-redesign.md` | Activate execution, preserve research provenance and contract gates, record checkpoints/evidence. |
| `docs/development/todo-backlog.md` | Mark TODO-PERF-004 in progress; defer acceptance-criterion changes to P1. |
| `crates/causafera-core/src/cost_profile.rs`; `crates/causafera-core/src/lib.rs` | Opt-in thread-local diagnostic capture, nested exclusive/inclusive wall times and structural counters. |
| `crates/causafera-core/src/scheduler.rs` | Time the existing seven phases without changing registration/order/RNG. |
| `crates/causafera-domains/src/hydrology/evolution.rs` | Time existing legacy substages and count proposals/receipts/coarse processes. |
| `crates/causafera-persistence/src/history_format.rs` | Frame codec calls, decoded bytes and frame-hash bytes/timing. |
| `crates/causafera-persistence/src/history_store.rs` | Open/scan/index/publication/sync attribution; actual successful index insert row counts. |
| `crates/causafera-persistence/src/history_store_reader.rs` | Indexed evidence/event/frame lookups and catalog validation timing. |
| `crates/causafera-persistence/tests/history_store.rs` | Reconcile telemetry with real SQLite rows, frame records and existing sync counters. |
| `crates/causafera-runtime/src/benchmark_workloads.rs`; `crates/causafera-runtime/src/lib.rs` | Canonical shared production-path wet workload and validation test. |
| `crates/causafera-runtime/src/runtime.rs`; `crates/causafera-runtime/src/tick_transaction.rs` | Tick/summary/preimage/close/boundary timing. |
| `crates/causafera-runtime/src/hydrology.rs`; `crates/causafera-runtime/src/hydrology_events.rs` | Domain execution/commit/evidence/DAG timing. |
| `crates/causafera-runtime/src/history_transaction.rs`; `crates/causafera-runtime/src/bundle.rs` | Publication/checkpoint/save/open timing. |
| `crates/causafera-runtime/examples/simulation_cost.rs`; `crates/causafera-runtime/examples/simulation_cost/runner.rs`; `crates/causafera-runtime/examples/simulation_cost/allocator.rs` | Headless supervised harness, all-thread allocator/process metrics, metadata and exact per-tick projections. |
| `crates/causafera-runtime/tests/benchmark_workloads.rs` | Freeze the pre-extraction recipe/config encoding and compile the actual observer example headlessly. |
| `crates/causafera-runtime/tests/cost_profile_equivalence.rs` | Three wet ticks with forcing: typed state and complete legacy snapshot bytes equal with/without profiling; an additional step checks future execution. |
| `apps/observer/src-tauri/examples/hydrology_bench.rs` | Read the shared recipe instead of maintaining a second production benchmark recipe. |
| This README, `p0a-wet9/*`, `p0a-wet9-control/*`, validation records | Durable raw evidence and explicit limits; no maturity/scale claims. |

## Validation

Final validation results and the checkpoint are recorded in the canonical plan. The affected
core/domain/persistence suites passed 383 tests (one existing manual probe ignored); runtime
recipe/equivalence/harness/legacy/bundle checks passed another 27 tests. A combined runtime run
hit its 60-second limit during the thousand-tick bundle case; the bounded bundle rerun passed
13 tests with that long case explicitly filtered. The interrupted run is retained as such. The initial
headless command failed because the target was absent. During implementation, compilation caught
a private config-validation call and incorrect SQLite count types; Clippy caught a collapsible
conditional. These were corrected before the final focused checks. The audit-tool suite had
84 passes and 6 failures: five Task-4 tests require unavailable `omo`, while the frozen Cargo
receipt rejects the installed Cargo executable digest. No audit tooling was modified to bypass
those checks. Entry-point validation passed. Full workspace/frontend/final-campaign validation is
not claimed for P0a; it remains required at the appropriate later gates.
